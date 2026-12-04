use super::{
    resources,
    transport::{text, HttpState},
    Error, Result,
};
use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use serde_json::json;
use std::path::{Path as FsPath, PathBuf};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

pub const MEDIA_LIMIT: u64 = 512 * 1024 * 1024;
pub const PACK_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
pub const DATASET_LIMIT: u64 = 8 * 1024 * 1024 * 1024;
const UPLOAD_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "flac", "m4a", "ogg", "aac", "wma", "png", "jpg", "jpeg", "webp", "bmp", "zip",
    "list", "txt", "pth", "ckpt",
];

pub async fn frontend(State(state): State<HttpState>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if path.starts_with("/lan/") {
        return Error::code("not_found").into_response();
    }
    let fingerprinted = path.starts_with("/assets/")
        && FsPath::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| {
                // Vite's URL-safe fingerprint can itself contain a hyphen.
                stem.rmatch_indices('-').any(|(index, _)| {
                    let hash = &stem[index + 1..];
                    hash.len() >= 8
                        && hash
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                })
            });
    let service = ServeDir::new(&state.lan.frontend)
        .not_found_service(ServeFile::new(state.lan.frontend.join("index.html")));
    let mut response = service
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {})
        .into_response();
    let html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"text/html"));
    let cache = fingerprinted && !html && response.status().is_success();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if cache {
            "public, max-age=31536000, immutable"
        } else {
            "no-store"
        }),
    );
    response
}

pub async fn file(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    request: Request,
) -> Result<Response> {
    serve_file(state, path, request, false).await
}
pub async fn download(
    State(state): State<HttpState>,
    Path(path): Path<String>,
    request: Request,
) -> Result<Response> {
    serve_file(state, path, request, true).await
}
async fn serve_file(
    state: HttpState,
    path: String,
    request: Request,
    attachment: bool,
) -> Result<Response> {
    let session = state.auth(request.headers())?;
    let file = state
        .lan
        .resources
        .decode(&path, &session.holder.device_id)?;
    if !file.is_file() {
        return Err(Error::code("not_found"));
    }
    let mut response = ServeFile::new(&file)
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {})
        .into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // A role pack can contain arbitrary attachments. Never give it the origin's script privileges.
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    if attachment {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let encoded =
            percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{encoded}"))
                .map_err(|_| Error::code("invalid_path"))?,
        );
    }
    Ok(response)
}

struct PartialUpload(PathBuf);
impl Drop for PartialUpload {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub async fn upload(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<serde_json::Value>> {
    let session = state.auth(&headers)?;
    state.write(&headers, &session)?;
    state
        .lan
        .uploads
        .check(&session.holder.device_id)
        .map_err(|_| Error::code("rate_limited"))?;
    let name = percent_encoding::percent_decode_str(text(&headers, "x-trm-filename").unwrap_or(""))
        .decode_utf8()
        .map_err(|_| Error::code("invalid_path"))?
        .into_owned();
    let rel = resources::relative(&name)?;
    if rel.components().count() != 1 || name.len() > 240 {
        return Err(Error::code("invalid_path"));
    }
    let ext = rel
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !UPLOAD_EXTENSIONS.contains(&ext.as_str()) {
        return Err(Error::code("unsupported_file"));
    }
    let limit = if ext == "zip" && text(&headers, "x-trm-upload-kind") == Some("dataset") {
        DATASET_LIMIT
    } else if matches!(ext.as_str(), "zip" | "pth" | "ckpt") {
        PACK_LIMIT
    } else {
        MEDIA_LIMIT
    };
    if text(&headers, "content-length")
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|s| s > limit)
    {
        return Err(Error::code("upload_too_large"));
    }
    let dir = state
        .lan
        .resources
        .upload_dir(&session.holder.device_id)
        .join(super::random_id()?);
    tokio::fs::create_dir_all(&dir).await.map_err(Error::io)?;
    let dest = dir.join(&rel);
    let partial = PartialUpload(dir.join(".upload"));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial.0)
        .await
        .map_err(Error::io)?;
    let mut stream = body.into_data_stream();
    let mut size = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| Error::code("invalid_request"))?;
        size = size.saturating_add(chunk.len() as u64);
        if size > limit {
            return Err(Error::code("upload_too_large"));
        }
        if *state.stop.borrow() {
            return Err(Error::code("server_stopped"));
        }
        file.write_all(&chunk).await.map_err(Error::io)?;
    }
    if size == 0 {
        return Err(Error::code("invalid_request"));
    }
    file.flush().await.map_err(Error::io)?;
    drop(file);
    state.auth(&headers)?;
    tokio::fs::rename(&partial.0, &dest)
        .await
        .map_err(Error::io)?;
    let path = state
        .lan
        .resources
        .encode(&dest, &session.holder.device_id)?;
    Ok(Json(json!({"path":path.trim_start_matches("res:")})))
}

/// Uploaded .list files never get to resolve a sender's machine paths. References
/// are rebuilt from files in that device's uploads, with ambiguous names rejected.
pub fn safe_annotation(
    lan: &super::Lan,
    session: &super::Session,
    path: &FsPath,
) -> Result<PathBuf> {
    let bytes = std::fs::read(path).map_err(Error::io)?;
    let source = std::str::from_utf8(&bytes).map_err(|_| Error::code("invalid_dataset"))?;
    let base = path.parent().ok_or_else(|| Error::code("invalid_path"))?;
    let private =
        resources::resolve_existing(&lan.resources.upload_dir(&session.holder.device_id))?;
    let uploaded = resources::resolve_existing(path)?.starts_with(&private);
    let mut files = Vec::new();
    if uploaded {
        collect_files(&private, &mut files)?;
    }
    let mut normalized = String::new();
    for line in source
        .lines()
        .filter(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
    {
        let mut parts = line.splitn(4, '|');
        let raw = parts.next().unwrap_or("").trim();
        let fields = parts.collect::<Vec<_>>();
        if fields.len() != 3 {
            return Err(Error::code("invalid_dataset"));
        }
        let candidate = if uploaded {
            let portable = raw.replace('\\', "/");
            let basename = portable.rsplit('/').next().unwrap_or("");
            let relative = resources::relative(&portable).ok().map(|r| base.join(r));
            if let Some(p) = relative.filter(|p| p.is_file()) {
                p
            } else if !basename.is_empty() && base.join(basename).is_file() {
                // An assembled dataset takes precedence over duplicate source uploads.
                base.join(basename)
            } else {
                let candidates = files
                    .iter()
                    .filter(|p| {
                        p.file_name()
                            .is_some_and(|n| n.to_string_lossy() == basename)
                    })
                    .collect::<Vec<_>>();
                if candidates.len() != 1 {
                    return Err(Error::code("invalid_dataset"));
                }
                candidates[0].clone()
            }
        } else if resources::absolute(raw) {
            PathBuf::from(raw)
        } else {
            base.join(resources::relative(&raw.replace('\\', "/"))?)
        };
        let token = lan
            .resources
            .encode(&candidate, &session.holder.device_id)?;
        let candidate = lan.resources.decode(&token, &session.holder.device_id)?;
        if !candidate.is_file() {
            return Err(Error::code("invalid_dataset"));
        }
        normalized.push_str(&format!("{}|{}\n", candidate.display(), fields.join("|")));
    }
    if normalized.is_empty() {
        return Err(Error::code("invalid_dataset"));
    }
    if uploaded && normalized != source {
        let temp = path.with_extension("lan-normalize");
        std::fs::write(&temp, normalized).map_err(Error::io)?;
        std::fs::rename(&temp, path).map_err(Error::io)?;
    }
    Ok(path.to_path_buf())
}

fn collect_files(dir: &FsPath, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).map_err(Error::io)? {
        let entry = entry.map_err(Error::io)?;
        if entry.file_type().map_err(Error::io)?.is_symlink() {
            return Err(Error::code("invalid_path"));
        }
        if entry.path().is_dir() {
            collect_files(&entry.path(), files)?;
        } else {
            files.push(entry.path());
        }
    }
    Ok(())
}

pub fn snapshot_dataset(
    lan: &super::Lan,
    session: &super::Session,
    source: &FsPath,
) -> Result<PathBuf> {
    let source = safe_annotation(lan, session, source)?;
    let rows =
        crate::annot::read_rows(&source).map_err(|e| Error::command("train_queue_add", e))?;
    let dest = crate::paths::user_data(&lan.root)
        .join("lan_jobs")
        .join(super::random_id()?);
    std::fs::create_dir_all(dest.join("audio")).map_err(Error::io)?;
    let mut body = String::new();
    for (index, row) in rows.iter().enumerate() {
        let token = lan
            .resources
            .encode(FsPath::new(&row.abs), &session.holder.device_id)?;
        let audio = lan.resources.decode(&token, &session.holder.device_id)?;
        let name = audio
            .file_name()
            .ok_or_else(|| Error::code("invalid_dataset"))?
            .to_string_lossy();
        let rel = format!("audio/{index}-{name}");
        std::fs::copy(audio, dest.join(&rel)).map_err(Error::io)?;
        body.push_str(&format!(
            "{rel}|{}|{}|{}\n",
            row.speaker, row.lang, row.text
        ));
    }
    let list = dest.join("annotations.list");
    std::fs::write(&list, body).map_err(Error::io)?;
    Ok(list)
}

/// Streaming archive rewrite confines paths and normalizes foreign .list references
/// before the shared role installer examines any model or reference recording.
pub fn safe_pack(lan: &super::Lan, session: &super::Session, path: &FsPath) -> Result<PathBuf> {
    rewrite_pack(
        path,
        &lan.resources.upload_dir(&session.holder.device_id),
        crate::extract::ArchiveLimits::default(),
    )
}

fn rewrite_pack(
    path: &FsPath,
    parent: &FsPath,
    limits: crate::extract::ArchiveLimits,
) -> Result<PathBuf> {
    use std::io::Write;
    let file = std::fs::File::open(path).map_err(Error::io)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| Error::code("invalid_pack"))?;
    if archive.len() > limits.entries {
        return Err(Error::code("upload_too_large"));
    }
    let mut names = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|_| Error::code("invalid_pack"))?;
        resources::relative(entry.name())?;
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(Error::code("invalid_path"));
        }
        total = total.saturating_add(entry.size());
        if entry.size() > limits.entry_bytes || total > limits.total_bytes {
            return Err(Error::code("upload_too_large"));
        }
        names.push(entry.name().to_owned());
    }
    let stage =
        crate::extract::StagingDir::new(parent).map_err(|_| Error::code("storage_failed"))?;
    let dest = stage.0.join(
        path.file_name()
            .ok_or_else(|| Error::code("invalid_path"))?,
    );
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&dest).map_err(Error::io)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut budget = crate::extract::ArchiveBudget::new(limits);
    let metadata_limit = crate::extract::metadata_limit();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|_| Error::code("invalid_pack"))?;
        let name = entry.name().to_owned();
        budget
            .entry(entry.size())
            .map_err(|_| Error::code("upload_too_large"))?;
        if entry.is_dir() {
            writer
                .add_directory(name, options)
                .map_err(|_| Error::code("invalid_pack"))?;
            continue;
        }
        writer
            .start_file(&name, options)
            .map_err(|_| Error::code("invalid_pack"))?;
        if name.ends_with(".list") || name.ends_with("config.json") {
            let bytes = budget
                .bytes(entry, metadata_limit)
                .map_err(|_| Error::code("invalid_pack"))?;
            let mut data = String::from_utf8(bytes).map_err(|_| Error::code("invalid_pack"))?;
            if name.ends_with("config.json") {
                let mut cfg: serde_json::Value =
                    serde_json::from_str(&data).map_err(|_| Error::code("invalid_pack"))?;
                // Reject sender absolute paths rather than minting authority for them.
                reject_config_paths(&mut cfg)?;
                data = cfg.to_string();
            } else {
                let mut body = String::new();
                for line in data
                    .lines()
                    .filter(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
                {
                    let (raw, rest) = line
                        .split_once('|')
                        .ok_or_else(|| Error::code("invalid_dataset"))?;
                    let portable = raw.replace('\\', "/");
                    let base = FsPath::new(&name).parent().unwrap_or(FsPath::new(""));
                    let relative = resources::relative(&portable).ok();
                    let joined = relative
                        .as_ref()
                        .map(|r| base.join(r).to_string_lossy().replace('\\', "/"));
                    let selected = if let Some(joined) = joined.filter(|p| names.contains(p)) {
                        joined
                    } else {
                        let basename = portable.rsplit('/').next().unwrap_or("");
                        let found = names
                            .iter()
                            .filter(|p| p.rsplit('/').next() == Some(basename))
                            .collect::<Vec<_>>();
                        if found.len() != 1 {
                            return Err(Error::code("invalid_dataset"));
                        }
                        found[0].clone()
                    };
                    let selected = FsPath::new(&selected)
                        .strip_prefix(base)
                        .map_err(|_| Error::code("invalid_dataset"))?
                        .to_string_lossy()
                        .replace('\\', "/");
                    if (body.len() as u64)
                        .saturating_add(selected.len() as u64)
                        .saturating_add(rest.len() as u64)
                        .saturating_add(2)
                        > metadata_limit
                    {
                        return Err(Error::code("invalid_pack"));
                    }
                    body.push_str(&format!("{selected}|{rest}\n"));
                }
                data = body;
            }
            writer.write_all(data.as_bytes()).map_err(Error::io)?;
        } else {
            budget
                .copy(entry, &mut writer, limits.entry_bytes)
                .map_err(|_| Error::code("upload_too_large"))?;
        }
    }
    writer.finish().map_err(|_| Error::code("invalid_pack"))?;
    stage.keep();
    Ok(dest)
}
fn reject_config_paths(value: &mut serde_json::Value) -> Result<()> {
    match value {
        serde_json::Value::String(s) if resources::absolute(s) || s.starts_with("res:") => {
            return Err(Error::code("invalid_path"))
        }
        serde_json::Value::Array(a) => {
            for v in a {
                reject_config_paths(v)?;
            }
        }
        serde_json::Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                if matches!(
                    key.as_str(),
                    "file" | "cover" | "original_cover" | "weights_dir"
                ) {
                    if let Some(path) = v.as_str().filter(|s| !s.is_empty()) {
                        resources::relative(&path.replace('\\', "/"))?;
                    }
                }
                reject_config_paths(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn import_dataset(
    lan: &super::Lan,
    session: &super::Session,
    args: &serde_json::Value,
) -> Result<serde_json::Value> {
    let files = args["files"]
        .as_array()
        .ok_or_else(|| Error::code("invalid_request"))?;
    let dest = lan
        .resources
        .upload_dir(&session.holder.device_id)
        .join(super::random_id()?);
    std::fs::create_dir_all(&dest).map_err(Error::io)?;
    let mut list = None;
    let mut size = 0u64;
    for file in files {
        let raw = file.as_str().ok_or_else(|| Error::code("invalid_path"))?;
        let token = lan
            .resources
            .encode(FsPath::new(raw), &session.holder.device_id)?;
        let source = lan.resources.decode(&token, &session.holder.device_id)?;
        let private =
            resources::resolve_existing(&lan.resources.upload_dir(&session.holder.device_id))?;
        if !source.starts_with(private) {
            return Err(Error::code("invalid_path"));
        }
        size = size.saturating_add(source.metadata().map_err(Error::io)?.len());
        if size > DATASET_LIMIT {
            return Err(Error::code("upload_too_large"));
        }
        let target = dest.join(
            source
                .file_name()
                .ok_or_else(|| Error::code("invalid_path"))?,
        );
        if target.exists() {
            return Err(Error::code("invalid_dataset"));
        }
        std::fs::copy(&source, &target).map_err(Error::io)?;
        if target.extension().is_some_and(|s| s == "list") {
            if list.is_some() {
                return Err(Error::code("invalid_dataset"));
            }
            list = Some(target);
        }
    }
    // Without a .list the upload is a plain audio folder (annotation source or relocation target).
    if let Some(list) = &list {
        safe_annotation(lan, session, list)?;
    } else if files.is_empty() {
        return Err(Error::code("invalid_dataset"));
    }
    Ok(json!({"path":list,"dir":dest}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repack_streams_with_budgets_and_removes_partial_output() {
        use std::io::{Read, Write};
        let root = crate::testutil::scratch("lan-repack-budget");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("voice.zip");
        let output = root.join("uploads");
        let make = |entries: &[(&str, &[u8])]| {
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, bytes) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        };
        let limits = crate::extract::ArchiveLimits {
            total_bytes: 128,
            entry_bytes: 100,
            entries: 3,
        };
        make(&[
            ("models/gpt.ckpt", b"weight"),
            ("config.json", b"invalid-json"),
        ]);
        assert!(rewrite_pack(&path, &output, limits).is_err());
        assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
        make(&[("bomb", &[0; 4096])]);
        assert_eq!(
            rewrite_pack(&path, &output, limits).unwrap_err().code,
            "upload_too_large"
        );
        make(&[("a", b"1"), ("b", b"2"), ("c", b"3"), ("d", b"4")]);
        assert_eq!(
            rewrite_pack(&path, &output, limits).unwrap_err().code,
            "upload_too_large"
        );
        make(&[
            ("models/gpt.ckpt", b"weight"),
            ("config.json", b"{\"name\":\"Test\"}"),
        ]);
        let result = rewrite_pack(&path, &output, limits).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(result).unwrap()).unwrap();
        let mut bytes = Vec::new();
        archive
            .by_name("models/gpt.ckpt")
            .unwrap()
            .take(101)
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, b"weight");
        drop(archive);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pack_config_references_stay_inside_the_archive() {
        for value in [
            json!({"lists":[{"file":"../../lan/devices.json"}]}),
            json!({"cover":"C:private.png"}),
            json!({"training":{"weights_dir":"../outside"}}),
        ] {
            assert_eq!(
                reject_config_paths(&mut value.clone()).unwrap_err().code,
                "invalid_path"
            );
        }
        let mut valid = json!({"name":"A: voice", "lists":[{"file":"dataset/voice.list"}], "cover":"cover.png"});
        reject_config_paths(&mut valid).unwrap();
    }
}
