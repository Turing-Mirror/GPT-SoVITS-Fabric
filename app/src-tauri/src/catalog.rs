//! Resolve Runtime download specs from the website index or the embedded copy.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

const RUNTIME_MIRROR: &str = "https://modelscope.cn/models/Kara251/kara-gsv-model/resolve";
const DEFAULT_RELEASE_TAG: &str = "GSV-runtime";

/// Read the website catalog.
const MANIFEST_URLS: &[&str] = &[
    "https://www.turingmirror.com/releases/gpt-sovits-fabric/index.json",
];

const UA: &str = concat!("GPTSoVITSFabric-Shell/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RuntimePart {
    pub name: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub urls: Vec<String>,
    pub channel: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RuntimeSpec {
    pub variant: String,
    pub label: String,
    pub version: String,
    pub size_bytes: u64,
    pub part: RuntimePart,
    pub channel: String,
}

fn normalize_hex_sha(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// 运行时变体收敛（DECISIONS.md D3）：只认 nvidia + cpu 两个。
///
/// 老客户端可能还缓存着已删除的变体 id（50 系专用包等）：那些本来就是 CUDA
/// 包，归回 nvidia；其余一切输入折到 cpu —— 折到 nvidia 会把没有 N 卡的人指到
/// 一个装完也起不来的 6GB 包，而 cpu 谁都能跑。「没有 N 卡的人要有可选项」，
/// 所以兜底方向选 cpu。
pub(crate) fn normalize_variant(raw: &str) -> String {
    let v = raw.trim().to_ascii_lowercase();
    if v.starts_with("nvidia") {
        "nvidia".into()
    } else {
        "cpu".into()
    }
}

fn default_channel() -> &'static str {
    // 全部挂 Release 标签。以前的 A 卡包走 LFS 特例，那批对象清仓后特例一并删除。
    "release"
}

/// 官网清单连不上时的内置兜底。
///
/// **两个变体的 sha 都是空的，这是有意的。** Runtime 由 `scripts/build_runtime.py`
/// 构建，真值只写进发布仓 `catalog/sources.json` 编译出的清单；这里的兜底只
/// 保证 spec 结构合法、ModelScope 地址可解析，供状态页显示。下载走
/// `resolve_runtime_spec_for_download`，官网清单读不到时直接报网络错误。
/// **带着一个真 sha 的兜底一旦和发布仓不同步，校验照样通过，装进来的却可能是旧包。**
fn fallback_blob(variant: &str) -> Value {
    let (label, version, size, sha, name, channel, revision) = match variant {
        "cpu" => (
            "CPU".to_string(),
            "2026.10.31",
            0u64,
            "",
            "runtime-cpu-2026.10.31.tar.gz",
            "release",
            "ba30c8ae2d8a533926d664f1691e3b757a6c3902",
        ),
        _ => (
            "NVIDIA CUDA".to_string(),
            "2026.10.31",
            0u64,
            "",
            "runtime-nvidia-2026.10.31.tar.gz",
            "release",
            "ba30c8ae2d8a533926d664f1691e3b757a6c3902",
        ),
    };
    let urls = vec![format!("{RUNTIME_MIRROR}/{revision}/fabric/runtime/{name}")];
    serde_json::json!({
        "variant": variant,
        "label": label,
        "version": version,
        "format": "tar.gz",
        "size_bytes": size,
        "channel": channel,
        "release_tag": DEFAULT_RELEASE_TAG,
        "parts": [{
            "name": name,
            "size_bytes": size,
            "sha256": sha,
            "urls": urls,
        }]
    })
}

pub(crate) fn http_get_json(url: &str, timeout_secs: u64) -> Result<Value, String> {
    http_get_json_ex(url, timeout_secs, false)
}

fn http_get_json_ex(url: &str, timeout_secs: u64, no_cache: bool) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .user_agent(UA)
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client
        .get(url)
        .header("Accept", "application/json,text/plain,*/*");
    if no_cache {
        // 官网清单前面有 CDN。用户点「刷新」时必须绕过，否则新上架的音色
        // 要等缓存过期才看得见。
        req = req
            .header("Cache-Control", "no-cache")
            .header("Pragma", "no-cache");
    }
    let resp = req.send().map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    let text = resp.text().map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("JSON {url}: {e}"))
}

/// `http_get_json_ex` 的报错里，只有请求没发出去或没收到回应时才不带 `HTTP ` 和 `JSON `。
fn is_transport_error(e: &str) -> bool {
    !e.contains(": HTTP ") && !e.starts_with("JSON ")
}

/// 给 URL 加时间戳，避免 CDN 把 `index.json` 钉死在旧版本。
fn with_cache_bust(url: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{url}{sep}_={ms}")
}

/// 连接层的失败（断线、握手超时）多是一时抖动，同一地址再试一次；
/// 服务器已经回了状态码或内容解析不了的，不再重试。
pub(crate) fn get_json_retry(
    url: &str,
    timeout_secs: u64,
    no_cache: bool,
) -> Result<Value, String> {
    let fetch = || {
        let u = if no_cache {
            with_cache_bust(url)
        } else {
            url.to_string()
        };
        http_get_json_ex(&u, timeout_secs, no_cache)
    };
    match fetch() {
        Err(e) if is_transport_error(&e) => {
            std::thread::sleep(Duration::from_millis(800));
            fetch()
        }
        other => other,
    }
}

/// Short-lived memo of the remote catalog.
///
/// `provision_status` resolves a runtime spec, which fetches this. That command
/// runs on app start and again every time the provision gate opens, so without
/// a memo an offline or slow host meant repeating a 20-second request. Explicit
/// user actions ("检查更新") deliberately bypass it — see `fetch_remote_catalog`.
static CATALOG_MEMO: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
const CATALOG_TTL: Duration = Duration::from_secs(300);

/// Cached variant for background/status callers.
pub fn fetch_remote_catalog_cached(timeout_secs: u64) -> Result<Value, String> {
    if let Some((at, v)) = CATALOG_MEMO
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        if at.elapsed() < CATALOG_TTL {
            return Ok(v);
        }
    }
    let fresh = fetch_remote_catalog(timeout_secs)?;
    *CATALOG_MEMO.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), fresh.clone()));
    Ok(fresh)
}

/// Always hits the network. Use for actions the user explicitly asked for
/// (商店刷新、「检查更新」)。顺带绕过 CDN 缓存。
pub fn fetch_remote_catalog(timeout_secs: u64) -> Result<Value, String> {
    let mut errors = Vec::new();
    for url in MANIFEST_URLS {
        match get_json_retry(url, timeout_secs, true) {
            Ok(v) if v.is_object() => {
                #[cfg(test)]
                crate::logging::shell_log!(format!("catalog source {url}"));
                *CATALOG_MEMO.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((Instant::now(), v.clone()));
                return Ok(v);
            }
            Ok(_) => errors.push(format!("{url}: not an object")),
            Err(e) => errors.push(e),
        }
    }
    Err(crate::download::plain_error(&errors.join(" | ")))
}

/// Preserve catalog priority and append built-in addresses only as fallbacks.
pub(crate) fn download_urls(blob: &Value, fallback: Vec<String>) -> Vec<String> {
    let mut urls = Vec::new();
    match blob.get("urls").or_else(|| blob.get("url")) {
        Some(Value::String(url)) => urls.push(url.trim().to_string()),
        Some(Value::Array(values)) => urls.extend(
            values
                .iter()
                .filter_map(Value::as_str)
                .map(|url| url.trim().to_string()),
        ),
        _ => {}
    }
    urls.retain(|url| !url.is_empty());
    for url in fallback {
        if !url.is_empty() && !urls.contains(&url) {
            urls.push(url);
        }
    }
    urls
}

/// Resolve a file by content hash, regardless of its section in index.json.
/// Catalog order wins; fallback addresses are appended only if provided.
pub(crate) fn file_download_urls(
    data: Option<&Value>,
    sha256: &str,
    fallback: Vec<String>,
) -> Vec<String> {
    fn collect(value: &Value, sha256: &str, urls: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                if fields
                    .get("sha256")
                    .and_then(Value::as_str)
                    .is_some_and(|sha| sha.trim().eq_ignore_ascii_case(sha256))
                {
                    urls.extend(download_urls(value, Vec::new()));
                }
                for child in fields.values() {
                    collect(child, sha256, urls);
                }
            }
            Value::Array(entries) => {
                for entry in entries {
                    collect(entry, sha256, urls);
                }
            }
            _ => {}
        }
    }

    let sha256 = sha256.trim();
    let mut candidates = Vec::new();
    if sha256.len() == 64 && sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
        if let Some(data) = data {
            collect(data, sha256, &mut candidates);
        }
    }
    candidates.extend(fallback);
    let mut urls = Vec::new();
    for candidate in candidates {
        let url = candidate.trim();
        // Same scheme rule as extra_assets: catalog files must use HTTPS.
        if url.starts_with("https://") && !urls.iter().any(|item| item == url) {
            urls.push(url.to_string());
        }
    }
    urls
}

fn normalize_part(part: &Value, channel: &str) -> Option<RuntimePart> {
    let name = part
        .get("name")
        .or_else(|| part.get("file"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let sha = normalize_hex_sha(part.get("sha256").and_then(|v| v.as_str()).unwrap_or(""));
    let size = part.get("size_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut ch = part
        .get("channel")
        .and_then(|v| v.as_str())
        .unwrap_or(channel)
        .trim()
        .to_ascii_lowercase();
    if ch != "lfs" && ch != "release" {
        ch = default_channel().into();
    }

    let urls = download_urls(part, Vec::new());

    if urls.is_empty() {
        return None;
    }
    Some(RuntimePart {
        name: if name.is_empty() {
            format!("runtime-{}.tar", &sha[..12.min(sha.len())])
        } else {
            name
        },
        sha256: sha,
        size_bytes: size,
        urls,
        channel: ch,
    })
}

pub fn parse_spec(variant: &str, data: &Value) -> RuntimeSpec {
    let var = normalize_variant(variant);
    let runtimes = data.get("runtimes").and_then(|v| v.as_object());
    let mut blob = runtimes
        .and_then(|m| m.get(&var).cloned())
        .unwrap_or_else(|| fallback_blob(&var));

    // Ensure fallback fields if remote blob is sparse
    if blob.get("parts").is_none() && blob.get("sha256").is_none() {
        blob = fallback_blob(&var);
    }

    let channel = blob
        .get("channel")
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| default_channel())
        .to_ascii_lowercase();

    let mut part = None;
    if let Some(arr) = blob.get("parts").and_then(|v| v.as_array()) {
        for p in arr {
            if let Some(rp) = normalize_part(p, &channel) {
                part = Some(rp);
                break;
            }
        }
    }
    if part.is_none() {
        if let Some(sha) = blob.get("sha256") {
            let p = serde_json::json!({
                "name": blob.get("name").and_then(|v| v.as_str()).unwrap_or(&format!("runtime-{var}.tar")),
                "sha256": sha,
                "size_bytes": blob.get("size_bytes").cloned().unwrap_or(Value::Null),
            });
            part = normalize_part(&p, &channel);
        }
    }
    if part.is_none() {
        let fb = fallback_blob(&var);
        part = fb
            .get("parts")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|p| normalize_part(p, &channel));
        blob = fb;
    }
    let part = match part {
        Some(p) => p,
        None => {
            // Last-resort: synthesize from hardcoded nvidia fallback. 这条
            // expect 是「任何输入都必须产出一个合法 part」的最终保证。
            let fb = fallback_blob("nvidia");
            normalize_part(
                fb.get("parts")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .unwrap_or(&fb),
                "release",
            )
            .expect("embedded nvidia fallback is valid")
        }
    };
    let size = blob
        .get("size_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(part.size_bytes);

    RuntimeSpec {
        variant: var.clone(),
        label: blob
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or(&var)
            .to_string(),
        version: blob
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        size_bytes: size,
        channel: blob
            .get("channel")
            .and_then(|v| v.as_str())
            .unwrap_or(&channel)
            .to_string(),
        part,
    }
}

/// Remote catalog wins; embedded fallback if offline.
pub fn resolve_runtime_spec(variant: &str, prefer_remote: bool) -> Result<RuntimeSpec, String> {
    let remote = if prefer_remote {
        fetch_remote_catalog_cached(20).ok()
    } else {
        None
    };
    Ok(merge_runtime_spec(variant, remote.as_ref()))
}

/// The embedded fallback has no sha256 and cannot be downloaded, so a download
/// reports the catalog's network error instead of falling back.
pub fn resolve_runtime_spec_for_download(variant: &str) -> Result<RuntimeSpec, String> {
    let remote = fetch_remote_catalog_cached(20)?;
    Ok(merge_runtime_spec(variant, Some(&remote)))
}

fn merge_runtime_spec(variant: &str, remote: Option<&Value>) -> RuntimeSpec {
    let mut data = serde_json::json!({
        "runtimes": {
            "nvidia": fallback_blob("nvidia"),
            "cpu": fallback_blob("cpu"),
        }
    });
    if let Some(remote) = remote {
        if let Some(rem_rt) = remote.get("runtimes").and_then(|v| v.as_object()) {
            let mut merged = data
                .get("runtimes")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(m) = merged.as_object_mut() {
                for (k, rem_blob) in rem_rt {
                    if !rem_blob.is_object() {
                        continue;
                    }
                    let base = m.get(k).cloned().unwrap_or_else(|| fallback_blob(k));
                    let mut out = base;
                    if let (Some(bo), Some(ro)) = (out.as_object_mut(), rem_blob.as_object()) {
                        for (rk, rv) in ro {
                            if rv.is_null() {
                                continue;
                            }
                            if rk == "parts" {
                                if rv.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                                    bo.insert(rk.clone(), rv.clone());
                                }
                            } else if !(rv.is_string() && rv.as_str() == Some("")) {
                                bo.insert(rk.clone(), rv.clone());
                            }
                        }
                    }
                    m.insert(k.clone(), out);
                }
            }
            data["runtimes"] = merged;
        }
        if let Some(tag) = remote.get("runtime_release_tag") {
            data["runtime_release_tag"] = tag.clone();
        }
    }
    parse_spec(variant, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_preserve_catalog_order_and_append_unique_fallbacks() {
        let sha = "a".repeat(64);
        let mirror = "https://modelscope.cn/models/test/resolve/main/pack.zip";
        let backup = "https://cdn.example/pack.zip";
        let release = "https://backup.example/tag/pack.zip";
        let data = serde_json::json!({"engine_core": {
            "sha256": sha.to_uppercase(),
            "urls": [format!(" {mirror} "), backup, release, mirror]
        }});
        assert_eq!(
            file_download_urls(Some(&data), &sha, vec![release.into(), "https://backup.example/other.zip".into()]),
            vec![
                mirror.to_string(),
                backup.into(),
                release.into(),
                "https://backup.example/other.zip".into()
            ]
        );
    }

    #[test]
    fn file_urls_accept_only_https_and_match_nested_entries() {
        let sha = "b".repeat(64);
        let mirror = "https://modelscope.cn/models/test/resolve/main/pack.zip";
        let data = serde_json::json!({"engine_core": {"pack": {
            "sha256": sha,
            "urls": ["http://example.com/pack.zip", "file:///pack.zip", "", mirror, format!(" {mirror} ")]
        }}});
        assert_eq!(file_download_urls(Some(&data), &sha, vec![]), vec![mirror]);
    }

    #[test]
    fn runtime_mirrors_keep_catalog_order_for_both_channels() {
        let mirror = "https://modelscope.cn/models/Kara251/runtime/resolve/commit/runtime.tar";
        let cdn = "https://cdn.modelscope.cn/runtime.tar";
        for channel in ["release", "lfs"] {
            let sha = "a".repeat(64);
            let data = serde_json::json!({"runtimes": {"nvidia": {
                "channel": channel, "release_tag": DEFAULT_RELEASE_TAG,
                "parts": [{"name": "runtime.tar", "sha256": sha, "size_bytes": 12,
                           "urls": [mirror, cdn]}]
            }}});
            let part = parse_spec("nvidia", &data).part;
            assert_eq!(part.urls, vec![mirror, cdn]);
            assert_eq!(part.sha256, sha);
            assert_eq!(part.size_bytes, 12);
        }
    }

    #[test]
    fn runtime_sha_comes_only_from_the_remote_catalog() {
        let sha = "c".repeat(64);
        let remote = serde_json::json!({"runtimes": {"nvidia": {
            "parts": [{"name": "runtime.tar", "sha256": sha, "urls": [RUNTIME_MIRROR]}]
        }}});
        assert_eq!(merge_runtime_spec("nvidia", Some(&remote)).part.sha256, sha);
        assert!(merge_runtime_spec("nvidia", None).part.sha256.is_empty());
    }

    #[test]
    fn embedded_runtimes_download_from_modelscope() {
        for variant in ["nvidia", "cpu"] {
            let part = parse_spec(variant, &serde_json::json!({})).part;
            assert_eq!(part.urls.len(), 1, "{variant}");
            assert!(part.urls[0].starts_with(RUNTIME_MIRROR), "{}", part.urls[0]);
            assert!(part.urls[0].ends_with(&part.name), "{}", part.urls[0]);
        }
    }

    #[test]
    fn a_runtime_part_without_urls_falls_back_to_the_embedded_copy() {
        for variant in ["nvidia", "cpu"] {
            let data = serde_json::json!({"runtimes": {variant: {
                "parts": [{"name": "runtime.tar", "sha256": "a".repeat(64)}]
            }}});
            let part = parse_spec(variant, &data).part;
            assert_eq!(part.urls.len(), 1, "{variant}");
            assert!(part.urls[0].starts_with(RUNTIME_MIRROR), "{}", part.urls[0]);
            assert!(part.urls[0].ends_with(&part.name), "{}", part.urls[0]);
        }
    }

    /// 内置兜底不许带 sha。
    ///
    /// 这里曾经放着 RVC 的运行时（同名同 sha，6.07 GB），URL 却拼在 GSV 仓
    /// 那个空标签下。带真 sha 的假兜底会让 `run_provision` 的校验**通过**，
    /// 于是用户在 CNB 抖一下的时候装进来的是另一个产品的 Python 环境。
    /// 这个产品自己的 Runtime 构建出来之前，两个变体的 sha 都必须是空的。
    #[test]
    fn the_embedded_fallback_never_carries_a_checksum() {
        for variant in ["nvidia", "cpu"] {
            let blob = fallback_blob(variant);
            let sha = blob["parts"][0]["sha256"].as_str().unwrap_or("x");
            assert!(
                sha.is_empty(),
                "{variant} 的兜底带了 sha（{sha}）—— 回填之前必须先确认它是这个产品自己的包"
            );
        }
    }

    #[test]
    fn only_transport_failures_are_retried() {
        assert!(is_transport_error(
            "https://x/index.json: error sending request for url"
        ));
        assert!(!is_transport_error(
            "https://x/index.json: HTTP 404 Not Found"
        ));
        assert!(!is_transport_error(
            "JSON https://x/index.json: expected value"
        ));
    }

    #[test]
    fn cache_bust_adds_a_timestamp_query() {
        let u = with_cache_bust("https://example.invalid/index.json");
        assert!(u.starts_with("https://example.invalid/index.json?_="));
        assert!(u.len() > "https://example.invalid/index.json?_=".len());
    }

    #[test]
    fn cache_bust_appends_when_the_url_already_has_a_query() {
        let u = with_cache_bust("https://example.invalid/index.json?x=1");
        assert!(u.contains("&_="));
        assert!(u.starts_with("https://example.invalid/index.json?x=1&_="));
    }

    /// D3：变体收敛成 nvidia + cpu。旧 id 与垃圾输入都要落到合法变体上。
    #[test]
    fn variants_converge_to_nvidia_and_cpu() {
        assert_eq!(normalize_variant("nvidia"), "nvidia");
        assert_eq!(normalize_variant(" NVIDIA "), "nvidia");
        // 旧的 50 系专用包本来就是 CUDA，归回 nvidia（回归：老客户端可能还传它）。
        assert_eq!(normalize_variant("NVIDIA50"), "nvidia");
        // 其余一律折到 cpu：没有 N 卡的人必须始终有一个能跑的选项。
        assert_eq!(normalize_variant(""), "cpu");
        assert_eq!(normalize_variant("garbage"), "cpu");
    }

    /// 兜底约束：任何输入都得产出一个带 URL 的 part —— parse_spec 末尾那条
    /// expect 依赖它，离线时 provision_status 也靠这个画出体积。
    #[test]
    fn fallback_always_yields_a_part_with_urls() {
        let empty = serde_json::json!({});
        for v in ["nvidia", "cpu", "legacy-id", "garbage"] {
            let spec = parse_spec(v, &empty);
            assert!(!spec.part.urls.is_empty(), "{v}");
        }
    }

    /// CPU 包还没构建、兜底 sha 为空：结构必须合法（URL 可拼），但不能拿
    /// N 卡的包冒充 —— sha 校验那一关要能把它拦下来。
    #[test]
    fn cpu_fallback_stays_honest_until_the_build_lands() {
        let spec = parse_spec("cpu", &serde_json::json!({}));
        assert_eq!(spec.variant, "cpu");
        assert_eq!(spec.part.sha256.len(), 0);
        assert!(spec.part.name.starts_with("runtime-cpu"));
        assert!(spec.part.urls.iter().all(|u| u.starts_with(RUNTIME_MIRROR)));
    }
}
