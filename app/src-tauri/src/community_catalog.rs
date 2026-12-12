//! Adapter from the published model catalog to the existing store cards and installer.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::{blocking::Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use trm_app_protocol::{ApiError, ApiResult};

pub(crate) const PRODUCT_ID: &str = "com.turingmirror.gpt-sovits-fabric";
pub(crate) const FAMILY: &str = "gpt-sovits";
const DEFAULT_API: &str = "https://api.turingmirror.com/v1/community";
const DEFAULT_ACCOUNT: &str = "https://account.turingmirror.com";
/// Sent with every Community and Account request, so the service can tell releases apart.
pub(crate) const USER_AGENT: &str = concat!("GPT-SoVITS-Fabric/", env!("CARGO_PKG_VERSION"));

fn setting(root: &Path, env: &str, key: &str) -> Option<String> {
    std::env::var(env)
        .ok()
        .or_else(|| {
            crate::config::read(root)
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .map(|value| value.trim().to_owned())
}

fn public_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|e| e.to_string())?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (url.scheme() != "https" && !(url.scheme() == "http" && local))
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Invalid Community URL".into());
    }
    Ok(url)
}

/// Release builds always use the official service; other addresses are for development.
fn api_setting(root: &Path) -> String {
    cfg!(debug_assertions)
        .then(|| setting(root, "TRM_COMMUNITY_API_URL", "community_api_url"))
        .flatten()
        .unwrap_or_else(|| DEFAULT_API.to_owned())
}

/// The TRM Account address, fixed to the official one in release builds.
pub(crate) fn account_setting() -> String {
    cfg!(debug_assertions)
        .then(|| std::env::var("TRM_ACCOUNT_URL").ok())
        .flatten()
        .unwrap_or_else(|| DEFAULT_ACCOUNT.to_owned())
}

pub(crate) fn endpoint(api: &Url, segments: &[&str]) -> Url {
    let mut url = api.clone();
    url.set_query(None);
    url.set_fragment(None);
    let mut path = url.path_segments_mut().expect("HTTP URL");
    path.pop_if_empty();
    for part in segments {
        path.push(part);
    }
    drop(path);
    url
}

pub fn links(root: &Path) -> Value {
    let account = account_setting();
    json!({
        "enabled": publication_base(root).is_ok(),
        "accountUrl": public_url(&account).ok().as_ref().map(Url::as_str),
    })
}

pub(crate) fn publication_base(root: &Path) -> ApiResult<Url> {
    let base = public_url(&api_setting(root)).map_err(ApiError::invalid)?;
    let production = base.as_str().trim_end_matches('/') == DEFAULT_API;
    let local = cfg!(debug_assertions)
        && matches!(base.host_str(), Some("localhost" | "127.0.0.1"))
        && Url::parse(&account_setting())
            .ok()
            .is_some_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1")));
    if !(production || local) {
        return Err(ApiError::new(
            "unavailable",
            "Publishing is unavailable for this catalog.",
        ));
    }
    Ok(base)
}

/// 社区服务要几秒才开始回应，慢网络下读到一半可能断开；连接或读取出错时再试一次，
/// 服务明确拒绝（HTTP 状态码）时不重试。
fn request(client: &Client, url: Url) -> Result<Value, String> {
    let once = || {
        client
            .get(url.clone())
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
    };
    let body = match once() {
        Err(e) if e.status().is_none() => once(),
        other => other,
    }
    .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// Anonymous GET of a public Community list for this product.
pub(crate) fn public_list(root: &Path, segment: &str) -> Result<Value, String> {
    let mut url = endpoint(&public_url(&api_setting(root))?, &[segment]);
    url.query_pairs_mut().append_pair("productId", PRODUCT_ID);
    request(&client()?, url)
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// IDs become URL path segments and folder names, so path separators are refused.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && !matches!(id, "." | "..") && !id.contains(['/', '\\'])
}

fn good_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn entry(asset: &Value, api: &Url) -> Option<Value> {
    let id = field(asset, "id");
    let version = &asset["compatibleVersion"];
    let version_id = field(version, "id");
    let package = &version["package"];
    let file_id = field(package, "id");
    let sha = field(package, "sha256");
    let size = package["sizeBytes"].as_u64()?;
    if ![id, version_id, file_id].into_iter().all(valid_id) || !good_hash(sha) || size == 0 {
        return None;
    }
    let meta = &asset["metadata"];
    let family_version = version["metadata"]["familyVersion"]
        .as_str()
        .or_else(|| meta["familyVersion"].as_str())
        .unwrap_or_default();
    let cover = if let Some(upload) = asset["coverUploadId"].as_str() {
        let mut url = endpoint(api, &["assets", id, "cover"]);
        url.query_pairs_mut().append_pair("v", upload);
        url.to_string()
    } else if field(asset, "previewMimeType").starts_with("image/") {
        asset["previewFileId"]
            .as_str()
            .map(|file| endpoint(api, &["files", file, "content"]).to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mut entry = json!({
        "id": id,
        "name": field(asset, "title"),
        "name_i18n": meta["nameI18n"],
        "name_aliases": meta["nameAliases"],
        "tag": family_version,
        "version": family_version,
        "community_release": field(version, "label"),
        "community_version_id": version_id,
        "community_file_id": file_id,
        "legacy_catalog_id": field(meta, "fabricModelId"),
        "size_bytes": size,
        "size_label": crate::store::format_size(size),
        "sha256": sha,
        "cover_url": cover,
        "description": field(asset, "description"),
        "author": field(asset, "originalAuthor"),
        "community_author_id": field(asset, "communityAuthorId"),
        "author_url": public_url(field(asset, "authorUrl")).ok().filter(|url| url.scheme() == "https").map(|url| url.to_string()),
        "author_url_label": field(asset, "authorUrlLabel"),
        "series": field(meta, "series"),
        "series_i18n": meta["seriesI18n"],
        "series_aliases": meta["seriesAliases"],
        "group": field(meta, "group"),
        "group_i18n": meta["groupI18n"],
        "group_aliases": meta["groupAliases"],
        "date": version["createdAt"].as_str().filter(|date| !date.is_empty()).unwrap_or(field(asset, "createdAt")),
        "source_url": field(asset, "upstreamUrl"),
        "license": asset["license"],
        "official": false,
    });
    entry["community_staging_id"] = json!(version_role_id(&entry));
    Some(entry)
}

fn load_entries(api: &Url) -> Result<Vec<Value>, String> {
    let client = client()?;
    let mut entries = Vec::new();
    let mut cursors = HashSet::new();
    let mut cursor = String::new();
    loop {
        let mut url = endpoint(api, &["assets"]);
        url.query_pairs_mut()
            .append_pair("productId", PRODUCT_ID)
            .append_pair("limit", "100");
        if !cursor.is_empty() {
            url.query_pairs_mut().append_pair("cursor", &cursor);
        }
        let page = request(&client, url)?;
        let items = page["items"]
            .as_array()
            .ok_or("Invalid Community catalog")?;
        entries.extend(items.iter().filter_map(|asset| entry(asset, api)));
        let next = field(&page, "nextCursor");
        if next.is_empty() {
            return Ok(entries);
        }
        if !cursors.insert(next.to_owned()) {
            return Err("Invalid Community catalog cursor".into());
        }
        cursor = next.to_owned();
    }
}

fn annotate_installed(root: &Path, entries: &mut [Value]) {
    let base = crate::paths::user_data(root).join("characters");
    let installed: Vec<(String, Value)> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|dir| {
            let path = dir.path();
            if !path.join("models/gpt.ckpt").is_file() || !path.join("models/sovits.pth").is_file()
            {
                return None;
            }
            let cfg = fs::read_to_string(path.join("config.json")).ok()?;
            Some((
                dir.file_name().to_string_lossy().into_owned(),
                serde_json::from_str(&cfg).ok()?,
            ))
        })
        .collect();
    for entry in entries {
        let asset = field(entry, "id");
        let legacy = field(entry, "legacy_catalog_id");
        let version = field(entry, "community_version_id");
        let is_same_asset = |id: &str, cfg: &Value| {
            field(cfg, "catalog_id") == asset
                || !legacy.is_empty() && (id == legacy || field(cfg, "catalog_id") == legacy)
        };
        let exact = installed.iter().find(|(id, cfg)| {
            is_same_asset(id, cfg) && field(cfg, "community_version_id") == version
        });
        let any = exact.or_else(|| installed.iter().find(|(id, cfg)| is_same_asset(id, cfg)));
        if let Some((id, _)) = any {
            entry["installed"] = json!(true);
            entry["installed_role_id"] = json!(id);
            entry["update_available"] = json!(exact.is_none());
        }
    }
}

fn cache_path(root: &Path) -> PathBuf {
    crate::paths::user_data(root).join("community_catalog_cache.json")
}

pub fn catalog(root: &Path, prefer_remote: bool) -> Option<Value> {
    let configured = api_setting(root);
    if configured.is_empty() {
        return None;
    }
    let cache = cache_path(root);
    let cached = fs::read_to_string(&cache)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(|data| field(data, "url") == configured)
        .and_then(|data| data["entries"].as_array().cloned());
    let (mut entries, source, error) = if !prefer_remote && cached.is_some() {
        (cached.unwrap_or_default(), "cache", String::new())
    } else {
        match public_url(&configured).and_then(|url| load_entries(&url)) {
            Ok(entries) => {
                let _ = trm_app_protocol::discovery::write_json(
                    &cache,
                    &json!({ "url": configured, "entries": entries }),
                );
                (entries, "remote", String::new())
            }
            Err(error) => {
                crate::logging::shell_log!(format!("community catalog: {error}"));
                let source = if cached.is_some() { "cache" } else { "error" };
                (
                    cached.unwrap_or_default(),
                    source,
                    crate::i18n::t("community.catalogUnavailable"),
                )
            }
        }
    };
    annotate_installed(root, &mut entries);
    for entry in &mut entries {
        entry["origin_label"] = json!(crate::i18n::t("nav.community"));
    }
    Some(
        json!({"source": source, "voices": [], "thirdparty_voices": entries, "fetch_error": error}),
    )
}

/// Tells the service a download failed, so it rechecks the source within the hour.
/// Runs in the background and never affects the install result.
/// Reports need a signed-in account; without one nothing is sent.
pub fn report_failure(root: &Path, entry: &Value) {
    let Ok(api) = public_url(&api_setting(root)) else {
        return;
    };
    let url = endpoint(
        &api,
        &["files", field(entry, "community_file_id"), "report"],
    );
    std::thread::spawn(move || {
        let token = tauri::async_runtime::block_on(crate::community_account::signed_in_token());
        if let (Some(token), Ok(client)) = (token, client()) {
            let _ = client.post(url).bearer_auth(token).send();
        }
    });
}

/// Errors are shown to the user: the service's own message when it gives one.
pub fn download_url(root: &Path, entry: &Value) -> Result<String, String> {
    let refresh = |error: String| {
        crate::logging::shell_log!(format!("community download: {error}"));
        crate::i18n::t("community.refreshBeforeDownload")
    };
    let api = public_url(&api_setting(root)).map_err(refresh)?;
    let url = endpoint(
        &api,
        &["files", field(entry, "community_file_id"), "download"],
    );
    let reply = client()
        .and_then(|client| client.get(url).send().map_err(|e| e.to_string()))
        .map_err(refresh)?;
    let status = reply.status();
    let response: Value =
        serde_json::from_str(&reply.text().unwrap_or_default()).unwrap_or_default();
    if !status.is_success() {
        let message = field(&response["error"], "message");
        crate::logging::shell_log!(format!("community download: HTTP {status} {message}"));
        return Err(if message.is_empty() {
            crate::i18n::t("community.refreshBeforeDownload")
        } else {
            message.to_owned()
        });
    }
    if response["origin"]["assetId"] != entry["id"]
        || response["origin"]["versionId"] != entry["community_version_id"]
        || response["sha256"] != entry["sha256"]
        || response["sizeBytes"] != entry["size_bytes"]
    {
        return Err(crate::i18n::t("community.refreshBeforeDownload"));
    }
    Ok(public_url(field(&response, "url"))?.to_string())
}

pub fn version_role_id(entry: &Value) -> Option<String> {
    let asset = field(entry, "id");
    let version = field(entry, "community_version_id");
    if asset.is_empty() || version.is_empty() {
        return None;
    }
    let digest = format!("{:x}", Sha256::digest(format!("{asset}/{version}")));
    Some(format!("community-{}", &digest[..24]))
}
