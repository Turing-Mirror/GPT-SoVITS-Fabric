//! Community voice store: catalog fetch + zip/files install.
//! Mirrors launcher/online/catalog.py + voice_install.py (subset for stage 4).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Map, Value};
use sha2::Digest;
use tauri::{AppHandle, Emitter};

use crate::download::{self, DownloadKind, DownloadRequest};
use crate::paths;

const CNB_RAW_MAIN: &str =
    "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/git/raw/main";

#[cfg(test)]
#[path = "store_cover_tests.rs"]
mod role_cover_tests;

fn progress_message(phase: &str) -> String {
    download::parse_retry_attempt(phase)
        .map(|n| crate::i18n::te("s.dlReconnect", &n))
        .unwrap_or_else(|| phase.to_string())
}

fn store_progress_payload(id: &str, phase: &str, done: u64, total: u64, message: &str) -> Value {
    let total = total.max(1);
    json!({
        "voice_id": id,
        "phase": phase,
        "done": done,
        "total": total,
        "percent": download::progress_percent(done, total),
        "message": message,
    })
}

/// Expand a catalog URL to the download list. HF links become the domestic
/// mirror chain. Official CNB packs also get a sha256 LFS fallback so a
/// hanging `/-/releases/download/` endpoint can fail over.
///
/// 镜像顺序由 `mirrors::hf_endpoints` 解出来（用户指定 → 上次成功 → 清单
/// 下发 → 编译进来的兜底），不再是写死在 `hf.rs` 里的那一串。
fn voice_download_urls(root: &Path, url: &str, sha: &str) -> Vec<String> {
    let mut urls = crate::hf::download_urls_with(url, &crate::mirrors::hf_endpoints(root));
    let sha: String = sha
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_lowercase();
    let is_cnb = reqwest::Url::parse(url).ok().is_some_and(|url| {
        url.host_str()
            .is_some_and(|host| host == "cnb.cool" || host.ends_with(".cnb.cool"))
    });
    if sha.len() == 64 && is_cnb {
        for base in crate::mirrors::lfs_bases(root) {
            let lfs = format!("{base}/-/lfs/{sha}");
            if !urls.iter().any(|u| u == &lfs) {
                urls.push(lfs);
            }
        }
    }
    urls
}

/// Per-voice cancel flags. A single global flag meant that cancelling one
/// download killed every other in-flight one, and that starting a second
/// install reset the first one's cancel state — so concurrent installs were
/// unsafe and the UI had to serialise them.
static STORE_CANCELS: std::sync::Mutex<Option<HashMap<String, Arc<AtomicBool>>>> =
    std::sync::Mutex::new(None);

fn cancel_flag_for(id: &str) -> Arc<AtomicBool> {
    let mut g = STORE_CANCELS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    let flag = map
        .entry(id.to_string())
        .or_insert_with(|| Arc::new(AtomicBool::new(false)))
        .clone();
    flag.store(false, Ordering::SeqCst);
    flag
}

fn drop_cancel_flag(id: &str) {
    let mut g = STORE_CANCELS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = g.as_mut() {
        map.remove(id);
    }
}

pub(crate) fn bundled_catalog_path(root: &Path) -> PathBuf {
    root.join("configs").join("online_catalog.json")
}

pub(crate) fn cache_catalog_path(root: &Path) -> PathBuf {
    paths::user_data(root).join("catalog_cache.json")
}

fn parse_voice_entry(d: &Value, force_official: Option<bool>) -> Option<Value> {
    if !d.is_object() {
        return None;
    }
    let id = d
        .get("id")
        .or_else(|| d.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if id.is_empty() {
        return None;
    }
    let mut cover = d
        .get("cover_url")
        .or_else(|| d.get("cover"))
        .or_else(|| d.get("banner"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !cover.is_empty()
        && !cover.to_ascii_lowercase().starts_with("http://")
        && !cover.to_ascii_lowercase().starts_with("https://")
    {
        cover = format!(
            "{CNB_RAW_MAIN}/{}",
            cover.replace('\\', "/").trim_start_matches('/')
        );
    }
    let urls = crate::catalog::download_urls(d, Vec::new());
    let pack_url = d
        .get("pack_url")
        .or_else(|| d.get("zip_url"))
        .or_else(|| d.get("pack"))
        .and_then(|v| v.as_str())
        .filter(|url| !url.is_empty())
        .or_else(|| urls.first().map(String::as_str))
        .unwrap_or("")
        .to_string();
    let pth_url = d
        .get("pth_url")
        .or_else(|| d.get("pth"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if pack_url.is_empty() && pth_url.is_empty() {
        return None;
    }
    let mut official = true;
    if let Some(f) = force_official {
        official = f;
    } else if let Some(v) = d.get("official").or_else(|| d.get("fabric_official")) {
        if let Some(b) = v.as_bool() {
            official = b;
        } else if let Some(s) = v.as_str() {
            official = !matches!(
                s.to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "n" | ""
            );
        }
    }
    let author = d
        .get("author")
        .or_else(|| d.get("creator"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let size = d
        .get("size_bytes")
        .or_else(|| d.get("size"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    // Multilingual labels (optional). Frontend picks by ui_locale; English UI
    // shows "name_ja name_en" when both exist.
    let name_ja = d
        .get("name_ja")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name_en = d
        .get("name_en")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name_zh_hant = d
        .get("name_zh_Hant")
        .or_else(|| d.get("name_zh_hant"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let series = d
        .get("series")
        .or_else(|| d.get("series_name"))
        .or_else(|| d.get("collection"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let series_ja = d
        .get("series_ja")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let series_en = d
        .get("series_en")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let series_zh_hant = d
        .get("series_zh_Hant")
        .or_else(|| d.get("series_zh_hant"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut out = json!({
        "id": id,
        "name": d.get("name").and_then(|v| v.as_str()).unwrap_or(&id),
        "name_ja": name_ja,
        "name_en": name_en,
        "name_zh_Hant": name_zh_hant,
        "tag": d.get("tag").and_then(|v| v.as_str()).unwrap_or(&crate::i18n::t("s.c4301894a2")),
        "version": d.get("version").and_then(|v| v.as_str()).unwrap_or("1"),
        "package_type": d.get("package_type").or_else(|| d.get("type")).and_then(|v| v.as_str()).unwrap_or(""),
        "pack_url": pack_url,
        "urls": urls,
        "pth_url": pth_url,
        "index_url": d.get("index_url").and_then(|v| v.as_str()).unwrap_or(""),
        "index_sha256": d.get("index_sha256").and_then(|v| v.as_str()).unwrap_or(""),
        "cover_url": cover,
        "size_bytes": size,
        "sha256": d.get("sha256").and_then(|v| v.as_str()).unwrap_or(""),
        "description": d.get("description").or_else(|| d.get("desc")).and_then(|v| v.as_str()).unwrap_or(""),
        "author": author,
        "authors": d.get("authors").filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([])),
        "author_url": d.get("author_url").or_else(|| d.get("author_link")).and_then(|v| v.as_str()).unwrap_or(""),
        "date": d.get("date").or_else(|| d.get("released")).and_then(|v| v.as_str()).unwrap_or(""),
        "series": series,
        "series_ja": series_ja,
        "series_en": series_en,
        "series_zh_Hant": series_zh_hant,
        "group": d.get("group").and_then(|v| v.as_str()).unwrap_or(""),
        "origin": d.get("origin").and_then(|v| v.as_str()).unwrap_or(""),
        "source_url": d.get("source_url").or_else(|| d.get("repo_url")).and_then(|v| v.as_str()).unwrap_or(""),
        "official": official,
    });
    // 上面那张表是**白名单**：没列的字段一律丢掉。清单里的 `name_i18n` /
    // `tag_i18n` / `description_i18n` 就是这么被吃掉的 —— 广场页拿不到译名，
    // 装到本地的 config.json 里更没有，于是英文界面下载 Chihaya Anon，
    // 模型页显示的还是「千早爱音」。
    //
    // ko / es / fr / ru 也一样：上面只单挑了 ja / en / zh_Hant 三个扁平别名，
    // 剩下四种语言压根没往下传。
    //
    // 这里把所有多语言字段整段搬过去，不再一个个列。
    if let Some(obj) = out.as_object_mut() {
        let mut extra = Map::new();
        copy_i18n_fields(d, &mut extra);
        for (k, v) in extra {
            obj.entry(k).or_insert(v);
        }
    }
    Some(out)
}

fn parse_voice_list(raw: &Value, force_official: Option<bool>) -> Vec<Value> {
    let Some(arr) = raw.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| parse_voice_entry(item, force_official))
        .collect()
}

fn catalog_from_data(data: &Value, source: &str) -> Value {
    let voices = parse_voice_list(
        data.get("roles")
            .or_else(|| data.get("voices"))
            .or_else(|| data.get("models"))
            .unwrap_or(&json!([])),
        None,
    );
    let thirdparty = parse_voice_list(
        data.get("thirdparty_voices")
            .or_else(|| data.get("third_party_voices"))
            .unwrap_or(&json!([])),
        Some(false),
    );
    json!({
        "source": source,
        "voices": voices,
        "thirdparty_voices": thirdparty,
        "fetch_error": "",
    })
}

/// 暂存目录 / 缓存目录用的目录名。
///
/// 和 `characters::safe_id` 同一套清洗，只是包一层 Result —— 这里的输入
/// 来自线上清单，会被拼进路径，洗不出东西就该报错而不是退到某个默认名。
///
/// 原来这个函数在 `voices.rs`（RVC 的音色子系统）里，用的是另一套规则
/// （保留中文、`\w` 之外折成下划线）。两套清洗并存意味着同一个 id 在
/// 暂存目录和角色目录下会得到两个不同的名字。
fn safe_model_dir_name(name: &str) -> Result<String, String> {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('-');
        }
    }
    let cleaned = out.trim_matches('-').to_string();
    // 洗完啥也不剩就报错，不退到 `characters::safe_id` 的 "role" 兜底 ——
    // 那个兜底是给「用户手里的一个包」用的（总得装到某处），而这里的输入
    // 是线上清单里的 id，洗成空说明这条条目本身有问题，该拒绝。
    if cleaned.is_empty() {
        return Err(format!("invalid model name: {name:?}"));
    }
    Ok(cleaned.chars().take(80).collect())
}

/// 这个角色装没装。
///
/// 判据必须和安装落点、以及合成台的扫描目录三者一致 —— 这里以前查的是
/// `User_Data/models/<id>/` 下有没有 `.pth`，那是 RVC 音色的位置。装进
/// characters 之后 models 下什么都没有，于是广场上每一张卡片都永远显示
/// 「未安装」，用户会把同一个包反复装下来。
///
/// 「装上了」的定义跟着 `characters::install_zip` 的硬校验走：两份权重齐全。
/// 只有目录、或者只有其中一份，在合成台点下去照样报错，不该算装好。
fn is_voice_installed(root: &Path, voice_id: &str) -> bool {
    let id = crate::characters::safe_id(voice_id);
    if id.is_empty() {
        return false;
    }
    let dir = paths::user_data(root).join("characters").join(id);
    dir.join("models").join("sovits.pth").is_file() && dir.join("models").join("gpt.ckpt").is_file()
}

/// Fetch / merge online catalog; annotate installed flags.
pub fn fetch_store_catalog(root: &Path, prefer_remote: bool) -> Value {
    let _ = paths::ensure_user_dirs(root);
    if let Some(catalog) = crate::community_catalog::catalog(root, prefer_remote) {
        return catalog;
    }
    let mut data = json!({});
    let mut source = "empty";
    let mut fetch_error = String::new();

    // bundled
    let bundled = bundled_catalog_path(root);
    if bundled.is_file() {
        if let Ok(s) = fs::read_to_string(&bundled) {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                data = v;
                source = "bundled";
            }
        }
    }
    // Last successful remote snapshot. Prefer it over the catalog baked into
    // the exe: that one is frozen at build time, so a later store publish
    // would never show up after install (refresh(false) used to reload
    // bundled and wipe the just-fetched list).
    let cache_p = cache_catalog_path(root);
    let cached = if cache_p.is_file() {
        fs::read_to_string(&cache_p)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    } else {
        None
    };
    if let Some(v) = cached.clone() {
        data = v;
        source = "cache";
    }

    if prefer_remote {
        // 用户点了刷新：必须走不带 5 分钟内存缓存、并绕过 CDN 的那条。
        // 以前用 fetch_remote_catalog_cached，启动时 provision 先拉一次旧清单，
        // 五分钟内再点刷新还是那份，新上架的音色出不来。
        match crate::catalog::fetch_remote_catalog(25) {
            Ok(remote) => {
                data = remote;
                source = "remote";
                if let Ok(text) = serde_json::to_string_pretty(&data) {
                    let _ = fs::write(&cache_p, text);
                }
            }
            Err(e) => {
                fetch_error = e;
                if let Some(v) = cached {
                    data = v;
                    source = "cache";
                } else if source == "empty" {
                    source = "error";
                }
            }
        }
    }

    let mut cat = catalog_from_data(&data, source);
    if let Some(obj) = cat.as_object_mut() {
        obj.insert("fetch_error".into(), json!(fetch_error));
        if !fetch_error.is_empty() {
            obj.insert(
                "diagnostic".into(),
                json!(crate::diagnostics::from_error(
                    fabric_diagnostics::Feature::Store,
                    &fetch_error,
                    false
                )),
            );
        }
    }

    // annotate installed
    for key in ["voices", "thirdparty_voices"] {
        if let Some(arr) = cat.get_mut(key).and_then(|v| v.as_array_mut()) {
            for v in arr.iter_mut() {
                if let Some(obj) = v.as_object_mut() {
                    let id = obj
                        .get("id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    obj.insert("installed".into(), json!(is_voice_installed(root, &id)));
                    let origin = obj
                        .get("origin")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let official = obj
                        .get("official")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(true);
                    let origin_label = origin_label_for(&origin, official);
                    obj.insert("origin_label".into(), json!(origin_label));
                    let size = obj.get("size_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
                    obj.insert("size_label".into(), json!(format_size(size)));
                    let cover_hint = obj
                        .get("cover_url")
                        .and_then(|x| x.as_str())
                        .or_else(|| obj.get("cover").and_then(|x| x.as_str()))
                        .unwrap_or("");
                    if let Some(local) = local_banner_for_hint(root, cover_hint) {
                        obj.insert("cover_local".into(), json!(local));
                    }
                }
            }
        }
    }
    cat
}

/// 清单 `origin` 是站点代号（huggingface），不能直接给人看。
/// `te()` 只替换 `{e}`/`{a0}`/`{}`，旧代码拿它填 `{origin}`，卡片上就印着
/// 「第三方 · {origin}」。
fn origin_display_name(origin: &str) -> String {
    let trimmed = origin.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "huggingface" | "hf" | "hugging-face" => "Hugging Face".into(),
        "cnb" => "CNB".into(),
        other if !other.is_empty() => trimmed.to_string(),
        _ => String::new(),
    }
}

fn origin_label_for(origin: &str, official: bool) -> String {
    if official {
        return if origin.trim().is_empty() {
            crate::i18n::t("s.7c134b6e64")
        } else {
            origin_display_name(origin)
        };
    }
    let shown = origin_display_name(origin);
    if shown.is_empty() {
        return crate::i18n::t("s.4500b5dfc7");
    }
    let mut vars = std::collections::HashMap::new();
    vars.insert("origin".into(), shown);
    crate::i18n::t_vars("s.d03c6cb553", &vars)
}

/// 封面本地化缓存：批量把远程封面 URL 下载到 `User_Data/cover_cache/`，
/// 键 = URL 的 sha256 前缀。一次成功永久可用 —— WebView 不再每次打开商店
/// 全量重拉远程封面，国内访问 CNB 间歇失败导致的随机缺图在这里根治。
/// 返回 url → 本地缓存路径；下载失败的条目是空串，前端回退远程直连。
pub fn resolve_covers(root: &Path, urls: &[String]) -> Map<String, Value> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let out: Mutex<Map<String, Value>> = Mutex::new(Map::new());
    let next = AtomicUsize::new(0);
    let lanes = urls.len().clamp(1, 8); // 封面是小图，8 路并行加快批次返回，少拖后腿
    std::thread::scope(|s| {
        for _ in 0..lanes {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= urls.len() {
                    break;
                }
                let r = resolve_cover_url(root, &urls[i]);
                out.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(urls[i].clone(), json!(r.unwrap_or_default()));
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

fn resolve_cover_url(root: &Path, url: &str) -> Result<String, String> {
    let mut client = None;
    resolve_cover_with(root, url, |candidate| {
        if client.is_none() {
            client = Some(cover_client()?);
        }
        fetch_cover_bytes(
            client.as_ref().expect("initialized cover client"),
            candidate,
        )
    })
}

fn resolve_cover_with(
    root: &Path,
    url: &str,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let scheme = url.split(':').next().unwrap_or_default();
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Ok(url.to_string()); // 非 http（如 asset://）原样返回
    }
    crate::config::remote_cover_url(url).ok_or("Remote cover URL is not allowed")?;
    // 本机有图就先用：远程 404 / 国内访问 CNB 挂掉时，优香这类条目不再空白。
    if let Some(local) = local_banner_for_hint(root, url) {
        return Ok(local);
    }
    let dest = cover_cache_path(root, url);
    let dir = dest.parent().expect("cover cache directory");
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let key = hex::encode(sha2::Sha256::digest(url.as_bytes()));
    if cached_cover_is_image(&dest) {
        return Ok(dest.to_string_lossy().into_owned());
    }
    let mut last_err = String::new();
    for cand in cover_download_candidates(url) {
        crate::config::remote_cover_url(&cand).ok_or("Remote cover URL is not allowed")?;
        match fetch(&cand).and_then(|bytes| {
            if bytes.len() as u64 > crate::config::cover_max_bytes() || !cover_image_magic(&bytes) {
                Err("Invalid cover image".into())
            } else {
                Ok(bytes)
            }
        }) {
            Ok(bytes) => {
                let tmp = dir.join(format!("{}.tmp", &key[..24]));
                fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
                fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
                return Ok(dest.to_string_lossy().into_owned());
            }
            Err(e) => last_err = e,
        }
    }
    local_banner_for_hint(root, url).ok_or(last_err)
}

fn fetch_cover_bytes(client: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, String> {
    crate::config::remote_cover_url(url).ok_or("Remote cover URL is not allowed")?;
    let resp = client.get(url).send().map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    read_cover_bytes(resp, crate::config::cover_max_bytes())
}

fn cover_client() -> Result<reqwest::blocking::Client, String> {
    let redirects = reqwest::redirect::Policy::limited(crate::config::cover_max_redirects());
    reqwest::blocking::Client::builder()
        .connect_timeout(crate::config::cover_connect_timeout())
        .timeout(crate::config::cover_request_timeout())
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if crate::config::remote_cover_url(attempt.url().as_str()).is_none() {
                attempt.error("Remote cover redirect is not allowed")
            } else {
                redirects.redirect(attempt)
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}

fn read_cover_bytes(reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Cover exceeds configured byte limit".into());
    }
    Ok(bytes)
}

fn cover_image_magic(bytes: &[u8]) -> bool {
    cover_image_extension(bytes).is_some()
}

fn cover_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

fn cover_cache_path(root: &Path, url: &str) -> PathBuf {
    let key = hex::encode(sha2::Sha256::digest(url.as_bytes()));
    paths::user_data(root)
        .join("cover_cache")
        .join(format!("{}.jpg", &key[..24]))
}

fn is_remote_cover(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

/// Install and startup share the cache, URL policy, bounded reader and image types.
/// On failure the caller keeps the URL, so cache retries and the next start still work.
pub(crate) fn localize_role_cover(
    root: &Path,
    dir: &Path,
    cfg: &mut Value,
) -> Result<bool, String> {
    localize_role_cover_with(root, dir, cfg, |url| resolve_cover_url(root, url))
}

fn localize_role_cover_with(
    root: &Path,
    dir: &Path,
    cfg: &mut Value,
    mut resolve: impl FnMut(&str) -> Result<String, String>,
) -> Result<bool, String> {
    let cover = cfg["cover"].as_str().unwrap_or_default().to_string();
    if !is_remote_cover(cover.trim()) {
        return Ok(false);
    }
    if crate::config::remote_cover_url(&cover).is_none() {
        cfg["cover"] = json!("");
        return Ok(true);
    }
    // A package's own file wins over a remote catalog value.
    if let Some(name) = crate::characters::bundled_cover(dir, cfg) {
        cfg["cover"] = json!(name);
        return Ok(true);
    }
    // Migration must prefer the exact URL key, before filename-based banner hints.
    let cached = cover_cache_path(root, &cover);
    let source = if cached_cover_is_image(&cached) {
        cached
    } else {
        PathBuf::from(resolve(&cover)?)
    };
    let bytes = read_cover_bytes(
        fs::File::open(source).map_err(|e| e.to_string())?,
        crate::config::cover_max_bytes(),
    )?;
    let ext = cover_image_extension(&bytes).ok_or("Invalid cover image")?;
    let name = format!("cover.{ext}");
    let temp = dir.join(format!(".cover-{}.tmp", crate::role_assets::unique()));
    let saved = fs::write(&temp, &bytes).and_then(|_| fs::rename(&temp, dir.join(&name)));
    if saved.is_err() {
        let _ = fs::remove_file(&temp);
    }
    saved.map_err(|e| e.to_string())?;
    cfg["cover"] = json!(name);
    Ok(true)
}

fn migrate_role_covers_with(
    root: &Path,
    mut resolve: impl FnMut(&str) -> Result<String, String>,
) -> usize {
    let mut changed = 0;
    for entry in fs::read_dir(crate::synth::characters_dir(root))
        .into_iter()
        .flatten()
        .flatten()
    {
        let dir = entry.path();
        let Ok(mut cfg) = crate::characters::read_cfg(&dir) else {
            continue;
        };
        let original = cfg["cover"].clone();
        if !matches!(
            localize_role_cover_with(root, &dir, &mut cfg, &mut resolve),
            Ok(true)
        ) {
            continue;
        }
        // A download may take time. Preserve edits made while it was in flight.
        let Ok(mut latest) = crate::characters::read_cfg(&dir) else {
            continue;
        };
        if latest["cover"] != original {
            continue;
        }
        latest["cover"] = cfg["cover"].clone();
        if crate::characters::write_cfg(&dir, &latest).is_ok() {
            changed += 1;
        }
    }
    changed
}

pub(crate) fn start_role_cover_migration(app: &AppHandle, root: PathBuf) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let changed = migrate_role_covers_with(&root, |url| resolve_cover_url(&root, url));
        crate::logging::shell_log!("role cover migration: {changed} updated");
        if changed > 0 {
            let _ = app.emit("roles-changed", ());
        }
    });
}

fn cached_cover_is_image(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.len() <= crate::config::cover_max_bytes())
    {
        return false;
    }
    let mut header = Vec::new();
    file.take(12).read_to_end(&mut header).is_ok() && cover_image_magic(&header)
}

/// 发布附件 404 时再试 git-raw（ch-banner 进仓、covers 标签可能漏传）。
fn cover_download_candidates(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    if let Some(name) = banner_file_name(url) {
        let raw = format!("{CNB_RAW_MAIN}/ch-banner/{name}");
        if raw != url {
            out.push(raw);
        }
    }
    out
}

fn banner_file_name(hint: &str) -> Option<String> {
    let name = hint.rsplit(['/', '\\']).next()?.split('?').next()?.trim();
    if name.is_empty() || name.contains("..") {
        return None;
    }
    Some(name.to_string())
}

/// 远程封面挂了时，用文件名去本机 ch-banner 里找（开发仓 / 已缓存的封面）。
fn local_banner_for_hint(root: &Path, hint: &str) -> Option<String> {
    let name = banner_file_name(hint)?;
    let dirs = [
        paths::ch_banner_dir(root),
        root.join("ch-banner"),
        root.join("CNB-GIT-RELEASE").join("ch-banner"),
    ];
    for base in dirs {
        let p = base.join(&name);
        if p.is_file() && p.metadata().map(|m| m.len()).unwrap_or(0) > 100 {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

pub(crate) fn format_size(n: u64) -> String {
    if n == 0 {
        return String::new();
    }
    if n >= 1024 * 1024 * 1024 {
        return format!("{:.1} GB", n as f64 / (1024.0 * 1024.0 * 1024.0));
    }
    if n >= 1024 * 1024 {
        return format!("{:.0} MB", n as f64 / (1024.0 * 1024.0));
    }
    if n >= 1024 {
        return format!("{:.0} KB", n as f64 / 1024.0);
    }
    format!("{n} B")
}

// ---------------------------------------------------------------------------
// safe zip extract
// ---------------------------------------------------------------------------

/// 清单条目里所有多语言字段，原样搬进本地音色的 `config.json`。
///
/// 清单里 `name` 是中文主名（千早爱音），`name_i18n` 才是各语言的写法。装的时候
/// 只留下 `name`，模型页就只能显示中文 —— 用户在英文环境下下载 Chihaya Anon，
/// 装完看到的是「千早爱音」。
///
/// 存整张表而不是「按下载时的语言挑一个存下来」：用户之后换语言，模型页要跟着
/// 变。挑一个存等于把当时的语言焊死在磁盘上。
///
/// `pick_str` 除了 `x_i18n` 这种表，还认 `name_en` / `name_zh_Hant` 这类扁平写法
/// （第三方源手写 YAML 常用），所以这里两种都搬。
/// 清单封面（`cover_url` / `cover`）：包内没有图片时用于本地化下载，
/// 下载失败才保留 URL，供缓存重试和下次启动迁移。
fn entry_cover(entry: &Value) -> Option<Value> {
    let v = entry.get("cover_url").or_else(|| entry.get("cover"))?;
    let s = v.as_str().unwrap_or("").trim();
    if s.is_empty() {
        return None;
    }
    Some(v.clone())
}

fn copy_i18n_fields(entry: &Value, extra: &mut Map<String, Value>) {
    let Some(obj) = entry.as_object() else { return };
    const FIELDS: [&str; 6] = ["name", "tag", "series", "author", "description", "group"];
    for (k, v) in obj {
        let Some((field, rest)) = k.split_once('_') else {
            continue;
        };
        if rest.is_empty() || !FIELDS.contains(&field) {
            continue;
        }
        // `author_url` 是地址不是译名，上面那个循环已经单独搬过了。
        if k == "author_url" {
            continue;
        }
        extra.entry(k.clone()).or_insert_with(|| v.clone());
    }
}

/// `entry` 是清单里那条（广场下载时有，本地导入 zip 时没有）。它带着
/// `name_i18n` 之类的多语言字段，装进本地 `config.json` 才能让模型页按当前
/// 语言显示名字。
#[allow(clippy::too_many_arguments)]
/// 装一个角色包 zip。
///
/// **这里以前装的是 RVC 的音色**：从 zip 里翻出第一个 `.pth`、可选的
/// `.index`，写一份 `config.json`，落到 `User_Data/models/<id>/`。而这个
/// 产品的合成台读的是 `User_Data/characters/<id>/`（`synth::list_characters`），
/// 单位也不是一份权重而是一整个角色（`config.json` + `models/sovits.pth` +
/// `models/gpt.ckpt` + `dataset/<id>.list` + `audios/`）。
///
/// 后果是：用户在广场点安装、进度跑完、卡片显示「已安装」，回到合成台角色
/// 下拉依然是空的 —— 装是真装了，装进了一个引擎从来不看的目录。
///
/// 现在统一走 `characters::install_zip`：那条路径的 zip-slip 防护、单条目与
/// 整包体积上限、「两份权重缺一不可」的校验都已经有测试钉着，没有理由在这里
/// 再写第二份。**不做「不是角色包就退回旧行为」的兜底** —— 退回去等于把包
/// 装到没人读的地方，报错反而是对的。
///
/// 清单里才有的那几样（作者主页、来源仓库、封面 URL、多语言名）在装完之后
/// 合并进角色自己的 `config.json`：第三方打的包里那份通常只有名字，不补的话
/// 装完就再也查不到它是从哪来的。
pub fn install_voice_pack_zip(
    root: &Path,
    zip_path: &Path,
    voice_id: &str,
    display_name: &str,
    _tag: &str,
    official: bool,
    entry: Option<&Value>,
) -> Result<Value, String> {
    install_voice_pack_zip_with(
        root,
        zip_path,
        voice_id,
        display_name,
        official,
        entry,
        |dir, cfg| {
            let _ = localize_role_cover(root, dir, cfg);
        },
    )
}

fn install_voice_pack_zip_with(
    root: &Path,
    zip_path: &Path,
    voice_id: &str,
    display_name: &str,
    official: bool,
    entry: Option<&Value>,
    localize: impl FnOnce(&Path, &mut Value),
) -> Result<Value, String> {
    if !zip_path.is_file() {
        return Err(crate::i18n::te("s.760364197e", &(zip_path.display())));
    }
    let role_id = entry.and_then(crate::community_catalog::version_role_id);
    crate::characters::install_zip_prepared(
        root,
        zip_path,
        role_id.as_deref(),
        |dir, id, config| {
            let bundled = crate::characters::bundled_cover(dir, config);
            let cfg = config.as_object_mut().expect("validated role config");
            if let Some(ref name) = bundled {
                cfg.insert("cover".into(), json!(name));
            }

            if !display_name.is_empty() {
                cfg.insert("name".into(), json!(display_name));
            }
            if !voice_id.is_empty() {
                cfg.insert("catalog_id".into(), json!(voice_id));
            }
            if let Some(version) = entry.and_then(|e| e.get("community_version_id")) {
                cfg.insert("community_version_id".into(), version.clone());
            }
            cfg.insert("id".into(), json!(id));
            cfg.insert(
                "source".into(),
                json!(if official {
                    "online_pack"
                } else {
                    "thirdparty_pack"
                }),
            );
            cfg.insert("fabric_official".into(), json!(official));

            if let Some(e) = entry {
                for k in [
                    "author",
                    "author_url",
                    "source_url",
                    "released",
                    "date",
                    "series",
                    "group",
                    "name_en",
                    "name_ja",
                    "name_zh_hant",
                    "series_en",
                    "series_ja",
                    "series_zh_hant",
                ] {
                    // 包里已经写了的不覆盖：作者自己填的比清单里我们转录的更可信。
                    if cfg.get(k).and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                        if let Some(v) = e.get(k).filter(|v| !v.as_str().unwrap_or("").is_empty()) {
                            cfg.insert(k.to_string(), v.clone());
                        }
                    }
                }
                let cover = cfg.get("cover").and_then(Value::as_str).unwrap_or_default();
                if bundled.is_none() && !is_remote_cover(cover.trim()) {
                    if let Some(v) = entry_cover(e) {
                        cfg.insert("cover".into(), v);
                    }
                }
            }

            localize(dir, config);
        },
    )
}

/// Download + install one catalog voice entry.
pub fn install_voice_entry(app: AppHandle, root: PathBuf, entry: Value) -> Result<Value, String> {
    let id = entry
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name = entry
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_string();
    let tag = entry
        .get("tag")
        .and_then(|v| v.as_str())
        .unwrap_or(&crate::i18n::t("s.c4301894a2"))
        .to_string();
    let official = entry
        .get("official")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let community = entry
        .get("community_file_id")
        .and_then(Value::as_str)
        .is_some();
    let pack_url = if community {
        crate::community_catalog::download_url(&root, &entry)
            .inspect_err(|_| crate::community_catalog::report_failure(&root, &entry))?
    } else {
        entry
            .get("pack_url")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                crate::catalog::download_urls(&entry, Vec::new())
                    .into_iter()
                    .next()
            })
            .unwrap_or_default()
    };
    let sha = entry
        .get("sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let size = entry
        .get("size_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    // download_request skips verification when the expected hash is empty.
    // A .pth is an untrusted pickle — it must never be installed unverified,
    // whatever the catalog happens to contain.
    if sha.chars().filter(|c| c.is_ascii_hexdigit()).count() != 64 {
        crate::logging::shell_log!(format!("store install reject id={id}: missing sha256"));
        return Err(crate::i18n::te("s.40dc667415", &(id)));
    }

    crate::logging::shell_log!(format!(
        "store install start id={id} official={official} form={} size={size}",
        if !pack_url.is_empty() {
            "pack"
        } else {
            "files"
        }
    ));

    let emit = |phase: &str, done: u64, total: u64, message: &str| {
        let _ = app.emit(
            "store-progress",
            store_progress_payload(&id, phase, done, total, message),
        );
    };

    emit(
        "start",
        0,
        size.max(1),
        &crate::i18n::te("s.1cf582864a", &(name)),
    );

    // 第三方一律先落暂存区，下完不装 —— .pth 是 pickle，加载即执行代码，
    // 而它来自社区站点不是我们的仓库。哈希只能证明「下到的就是清单里那个」，
    // 证明不了那个文件本身干净。让用户自己先看一眼。
    let stage_only = !official;

    // HF 清单写规范域；下载时扩成镜像列表 —— 见 `voice_download_urls`。
    if !pack_url.is_empty() {
        let vid = safe_model_dir_name(if id.is_empty() { &name } else { &id })?;
        let community_stage = crate::community_catalog::version_role_id(&entry);
        let cache = if stage_only {
            staged_dir(
                &root,
                community_stage
                    .as_deref()
                    .unwrap_or(if id.is_empty() { &name } else { &id }),
            )?
        } else {
            paths::update_cache(&root).join("voice_packs")
        };
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let zpath = cache.join(format!("{vid}.zip"));
        // This download's own flag — cancelling another voice must not touch it.
        let cancel = cancel_flag_for(&id);
        let cancel_flag = cancel.clone();

        let app2 = app.clone();
        let id2 = id.clone();
        let progress: download::ProgressFn = Arc::new(move |done, total, msg| {
            let _ = app2.emit(
                "store-progress",
                store_progress_payload(&id2, "download", done, total, &progress_message(msg)),
            );
        });

        let fallback = voice_download_urls(&root, &pack_url, &sha);
        let urls = if community {
            fallback
        } else {
            crate::catalog::download_urls(&entry, fallback)
        };
        let res = download::download_request(
            DownloadRequest {
                urls,
                root: Some(root.clone()),
                dest: zpath.clone(),
                expected_sha256: sha,
                size_hint: size,
                connections: None,
                kind: DownloadKind::VoicePack,
            },
            cancel_flag,
            Some(progress),
        );
        drop_cancel_flag(&id);
        if community && res.is_err() && !cancel.load(std::sync::atomic::Ordering::Relaxed) {
            crate::community_catalog::report_failure(&root, &entry);
        }
        res?;
        if stage_only {
            emit("staged", 1, 1, &crate::i18n::t("s.1245a7db42"));
            return Ok(json!({
                "staged": true,
                "voice_id": id,
                "dir": cache.to_string_lossy(),
                "file": zpath.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            }));
        }
        emit("extract", 0, 1, &crate::i18n::t("s.6b42cff431"));
        let info = install_voice_pack_zip(&root, &zpath, &id, &name, &tag, official, Some(&entry))?;
        emit("done", 1, 1, &crate::i18n::t("s.f423573349"));
        return Ok(info);
    }

    // 到这儿说明这条清单条目没有 pack_url。
    //
    // 这后面原来是 RVC 的「多文件安装」：下一个单独的 `.pth`（可选再带一个
    // `.index` 检索库），装进 `User_Data/models/<id>/`。**这个产品没有那种
    // 包形态** —— 单位是角色包（config.json + 两份权重 + 数据集），
    // `build_catalog.py` 也只会生成 `pack_url`，一条 `pth_url` 都不会出。
    //
    // 那 178 行删掉，不是因为用不上，是因为它**装到了引擎不看的目录** ——
    // 和刚修好的那个毛病一模一样，只是换了一扇门进来。留着它，哪天有人手写
    // 一条带 pth_url 的条目，用户又会得到一个「装好了但合成台看不见」的东西。
    Err(crate::i18n::t("s.5ca65185f2"))
}

/// 暂存区：`User_Data/downloads/<voice_id>/`。
///
/// 放在 User_Data 而不是缓存目录，因为用户要能用资源管理器找到它、能自己删。
/// 缓存目录是我们随时会清的地方，把用户要审查的东西放那儿是不负责任的。
pub fn staged_dir(root: &Path, voice_id: &str) -> Result<PathBuf, String> {
    let vid = safe_model_dir_name(voice_id)?;
    Ok(paths::user_data(root).join("downloads").join(vid))
}

/// 暂存区里的角色包 zip。别的不算可安装的东西。
fn staged_payload(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        p.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|x| x == "zip")
            .map(|_| p)
    })
}

/// 每个音色的暂存状态，给商店界面决定按钮显示什么。
pub fn staged_status(root: &Path) -> Value {
    let base = paths::user_data(root).join("downloads");
    let mut out = Map::new();
    if let Ok(rd) = fs::read_dir(&base) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let Some(id) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(f) = staged_payload(&p) {
                let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                out.insert(
                    id.to_string(),
                    json!({
                        "dir": p.to_string_lossy(),
                        "file": f.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                        "size_bytes": size,
                    }),
                );
            }
        }
    }
    Value::Object(out)
}

/// 在资源管理器里打开某个音色的暂存目录。
pub fn reveal_staged(root: &Path, voice_id: &str) -> Result<(), String> {
    let dir = staged_dir(root, voice_id)?;
    if !dir.is_dir() {
        return Err(crate::i18n::t("s.0c6c58c683"));
    }
    crate::shell_extras::reveal(&dir.join("x"))
}

/// 丢掉暂存的文件（用户看完决定不装）。
pub fn discard_staged(root: &Path, voice_id: &str) -> Result<(), String> {
    let dir = staged_dir(root, voice_id)?;
    if dir.is_dir() {
        fs::remove_dir_all(&dir).map_err(|e| crate::i18n::te("s.80b25fdbcd", &(e)))?;
    }
    Ok(())
}

/// 把暂存的文件真正装进音色库。
///
/// `entry` 还是清单里那一条 —— 名字、标签、index 地址都在里面，装的时候要用。
pub fn install_staged(app: AppHandle, root: PathBuf, entry: Value) -> Result<Value, String> {
    let id = entry
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name = entry
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_string();
    let tag = entry
        .get("tag")
        .and_then(|v| v.as_str())
        .unwrap_or(&crate::i18n::t("s.c4301894a2"))
        .to_string();
    let official = entry
        .get("official")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let community_stage = crate::community_catalog::version_role_id(&entry);
    let dir = staged_dir(
        &root,
        community_stage
            .as_deref()
            .unwrap_or(if id.is_empty() { &name } else { &id }),
    )?;
    let payload = match staged_payload(&dir) {
        Some(p) => p,
        // 目录不是空的但找不到 zip：用户丢进来的是裸权重或别的文件，
        // 不是这个角色包生态里的东西，直说而不是报「没文件」。
        None if fs::read_dir(&dir)
            .map(|mut r| r.next().is_some())
            .unwrap_or(false) =>
        {
            return Err(crate::i18n::t("s.stagedNotRolePack"));
        }
        None => return Err(crate::i18n::t("s.361cb27e7b")),
    };

    let emit = |phase: &str, message: &str| {
        let _ = app.emit(
            "store-progress",
            json!({ "voice_id": id, "phase": phase, "done": 1, "total": 1,
                    "percent": 100, "message": message }),
        );
    };
    emit("extract", &crate::i18n::t("s.e0ce99ef5b"));
    if community_stage.is_some() {
        let expected = entry
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or_default();
        download::verify_sha256(&payload, expected)?;
    }

    let info = install_voice_pack_zip(&root, &payload, &id, &name, &tag, official, Some(&entry))?;
    // 装完就把暂存清掉，不然用户的 User_Data 会慢慢堆满几百 MB 的重复文件。
    let _ = fs::remove_dir_all(&dir);
    emit("done", &crate::i18n::t("s.f423573349"));
    Ok(info)
}

/// Cancel one voice's download, or every in-flight one when `id` is empty.
pub fn cancel_store_download(id: &str) {
    let g = STORE_CANCELS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = g.as_ref() else { return };
    if id.is_empty() {
        for f in map.values() {
            f.store(true, Ordering::SeqCst);
        }
    } else if let Some(f) = map.get(id) {
        f.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modelscope_pack_keeps_its_url_without_cnb_rewriting() {
        let root = crate::testutil::scratch("modelscope-voice");
        let url = "https://modelscope.cn/models/Kara251/kara-gsv-model/resolve/commit/voice.zip";
        assert_eq!(voice_download_urls(&root, url, &"a".repeat(64)), vec![url]);
        let fallback = "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/GSV-roles/voice.zip";
        let entry = parse_voice_entry(&json!({"id": "mirror-role", "urls": [url, fallback]}), None)
            .unwrap();
        assert_eq!(entry["pack_url"], url);
        assert_eq!(entry["urls"], json!([url, fallback]));
        let urls = crate::catalog::download_urls(
            &entry,
            voice_download_urls(&root, fallback, &"a".repeat(64)),
        );
        assert_eq!(&urls[..2], &[url, fallback]);
        assert_eq!(urls.len(), 3);
    }

    /// 清单条目里的多语言字段必须一路走到本地 `config.json`。
    ///
    /// 英文环境下载 Chihaya Anon，模型页显示「千早爱音」就是因为这里断了。
    #[test]
    fn install_keeps_every_translated_name() {
        let entry = json!({
            "id": "Anon",
            "name": "千早爱音",
            "name_i18n": { "en-US": "Chihaya Anon", "ko-KR": "치하야 아논" },
            "name_en": "Chihaya Anon",
            "tag_i18n": { "en-US": "Young Girl Voice" },
            "author": "望月星逸",
            "author_url": "https://example.invalid/u",
            "sha256": "deadbeef",
        });
        let mut extra = Map::new();
        copy_i18n_fields(&entry, &mut extra);

        assert!(extra.contains_key("name_i18n"), "少了 name_i18n：{extra:?}");
        assert!(extra.contains_key("name_en"));
        assert!(extra.contains_key("tag_i18n"));
        // 地址不是译名，`author_url` 不该被当成 author 的一个语言变体带走。
        assert!(!extra.contains_key("author_url"));
        // 白名单外的字段一个都不许混进来。
        assert!(!extra.contains_key("sha256"));
    }

    /// 作者主页和来源仓库都要从清单原样传下来。
    ///
    /// 第三方音色是别人的东西：装完之后「这是谁做的、从哪来的」必须还查得到，
    /// 否则用户想去提个 issue、想看看作者别的作品，一条路都没有。清单解析那张
    /// json! 表是白名单，少列一个字段这两条链接就永远到不了界面上。
    #[test]
    fn a_thirdparty_entry_keeps_both_of_its_links() {
        let v = parse_voice_entry(
            &json!({
                "id": "tp-x",
                "name": "某某",
                "authors": [{ "name": "First", "url": "https://example.invalid/first" }, { "name": "Second" }],
                "pth_url": "https://example.invalid/a.pth",
                "author_url": "https://example.invalid/u/someone",
                "repo_url": "https://example.invalid/someone/voices",
            }),
            Some(false),
        )
        .expect("entry should parse");
        assert_eq!(
            v.get("author_url").and_then(|x| x.as_str()),
            Some("https://example.invalid/u/someone"),
        );
        assert_eq!(v["authors"].as_array().unwrap().len(), 2);
        assert_eq!(v["authors"][0]["url"], "https://example.invalid/first");
        // `repo_url` 是第三方手写 YAML 里的常见叫法，得认成 source_url。
        assert_eq!(
            v.get("source_url").and_then(|x| x.as_str()),
            Some("https://example.invalid/someone/voices"),
        );
    }

    /// 第三方条目的封面 URL 必须落进 sidecar 的 `cover` —— 漏掉这条，
    /// 装完的模型页/首页永远没有封面（第三方 zip 里没有 cover 文件，
    /// 官方包自带 cover 走的是另一条路）。曾整条漏写（1.4.6 起修的回归）。
    #[test]
    fn install_writes_catalog_cover() {
        let entry = json!({
            "id": "tp-miku",
            "name": "初音未来",
            "cover_url": "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/covers/tp-miku.jpg",
        });
        let mut extra = Map::new();
        if let Some(v) = entry_cover(&entry) {
            extra.insert("cover".into(), v);
        }
        assert_eq!(
            extra.get("cover").and_then(|v| v.as_str()).unwrap_or(""),
            "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/covers/tp-miku.jpg"
        );

        // 清单没有封面字段时不得产出空 cover。
        let mut none = Map::new();
        if let Some(v) = entry_cover(&json!({"id": "tp-x"})) {
            none.insert("cover".into(), v);
        }
        assert!(!none.contains_key("cover"), "空封面不该写进 sidecar");
    }

    /// 清单解析那张 json! 表是白名单，多语言字段以前全被它吃掉。
    #[test]
    fn catalog_entry_carries_all_locales_through() {
        let raw = json!({
            "id": "Anon",
            "name": "千早爱音",
            "pth_url": "https://example.invalid/a.pth",
            "group": "研讨会",
            "group_i18n": { "en-US": "Seminar" },
            "name_i18n": { "en-US": "Chihaya Anon", "ru-RU": "Тихая Анон" },
            "description_i18n": { "en-US": "From the official download" },
        });
        let out = parse_voice_entry(&raw, None).expect("条目应该解析得出来");
        assert_eq!(out.get("group").and_then(|v| v.as_str()), Some("研讨会"));
        assert_eq!(
            crate::i18n::pick_str_locale(&out, "group", "en-US"),
            "Seminar"
        );

        assert_eq!(
            crate::i18n::pick_str_locale(&out, "name", "en-US"),
            "Chihaya Anon"
        );
        // ru / ko / es / fr 以前根本没往下传 —— 只挑了 ja / en / zh_Hant 三个。
        assert_eq!(
            crate::i18n::pick_str_locale(&out, "name", "ru-RU"),
            "Тихая Анон"
        );
        // 没有译文的语言落回中文主名，不是空字符串。
        assert_eq!(
            crate::i18n::pick_str_locale(&out, "name", "zh-CN"),
            "千早爱音"
        );
        assert_eq!(
            crate::i18n::pick_str_locale(&out, "description", "en-US"),
            "From the official download"
        );
    }

    #[test]
    fn official_cnb_pack_gets_lfs_fallback() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let url = "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/characters/pkg-v1.zip";
        let root = crate::testutil::scratch("store-lfs");
        let _ = std::fs::remove_dir_all(&root);
        let list = voice_download_urls(&root, url, sha);
        assert_eq!(list[0], url);
        assert_eq!(
            list[1],
            format!("https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/lfs/{sha}")
        );
    }

    #[test]
    fn hf_pack_does_not_get_cnb_lfs() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let url = "https://huggingface.co/org/repo/resolve/main/a.zip";
        let root = crate::testutil::scratch("store-hf");
        let _ = std::fs::remove_dir_all(&root);
        let list = voice_download_urls(&root, url, sha);
        assert!(list.iter().all(|u| !u.contains("/-/lfs/")), "{list:?}");
        assert!(list[0].contains("hf-cdn.sufy.com"));
    }

    #[test]
    fn store_progress_percent_is_float() {
        let p = store_progress_payload("tp-alice", "download", 100 * 1024, 80 * 1024 * 1024, "x");
        let pct = p.get("percent").and_then(|v| v.as_f64()).unwrap();
        assert!(pct > 0.1 && pct < 0.2, "{pct}");
    }

    #[test]
    fn cancelling_one_voice_leaves_the_others_running() {
        // A single global flag used to mean one cancel killed every in-flight
        // download, and that starting a second install reset the first one's
        // cancel state. Per-voice flags are what make 2-at-a-time safe.
        let a = cancel_flag_for("anon");
        let b = cancel_flag_for("soyo");
        assert!(!a.load(Ordering::SeqCst) && !b.load(Ordering::SeqCst));

        cancel_store_download("anon");
        assert!(a.load(Ordering::SeqCst), "target cancelled");
        assert!(!b.load(Ordering::SeqCst), "bystander untouched");

        cancel_store_download("");
        assert!(b.load(Ordering::SeqCst), "empty id cancels all");

        drop_cancel_flag("anon");
        drop_cancel_flag("soyo");
    }

    #[test]
    fn starting_a_second_install_does_not_reset_the_first() {
        let a = cancel_flag_for("v1");
        cancel_store_download("v1");
        assert!(a.load(Ordering::SeqCst));
        let _b = cancel_flag_for("v2"); // second install starts
        assert!(a.load(Ordering::SeqCst), "v1 stays cancelled");
        drop_cancel_flag("v1");
        drop_cancel_flag("v2");
    }

    #[test]
    fn staged_dir_lives_under_user_data_not_the_cache() {
        // 用户要能用资源管理器找到它、自己删。缓存目录是我们随时会清的地方，
        // 把等待用户审查的东西放那儿是不负责任的。
        let d = staged_dir(Path::new("C:\\App"), "abc").unwrap();
        let s = d.to_string_lossy().to_string();
        assert!(s.contains("User_Data"), "{s}");
        assert!(s.contains("downloads"), "{s}");
        assert!(s.ends_with("abc"), "{s}");
    }

    #[test]
    fn a_hostile_voice_id_cannot_escape_the_downloads_dir() {
        // 语言是进程级全局状态，cargo 默认多线程跑测试。不钉住的话，
        // 断言里两次取文案可能落在不同语言上（实测到过法语 vs 韩语）。
        let _g = crate::i18n::testing::pin("zh-CN");
        // voice_id 来自线上清单，会被拼进路径。safe_model_dir_name 是「洗干净」
        // 而不是「拒绝」，所以这里断言的是结果性质：必须还在 downloads 下面，
        // 且不含任何能往上跳的成分。
        let root = Path::new("C:\\App");
        for bad in ["../../evil", "a/b", "..\\..\\evil", "./x"] {
            let d = staged_dir(root, bad).expect("should be sanitized, not rejected");
            let s = d.to_string_lossy().to_string();
            assert!(s.contains("downloads"), "{bad:?} -> {s}");
            assert!(!s.contains(".."));
            assert!(d.starts_with(root), "{bad:?} -> {s}");
        }
        // 洗完啥也不剩的必须报错，否则会建一个空名字的目录。
        for bad in ["", "..", "   ", "..."] {
            assert!(staged_dir(root, bad).is_err());
        }
    }

    #[test]
    fn staged_payload_prefers_the_zip_and_ignores_junk() {
        let base = crate::testutil::scratch("staged-payload");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(staged_payload(&base).is_none());

        std::fs::write(base.join("readme.txt"), b"x").unwrap();
        std::fs::write(base.join("m.index"), b"x").unwrap();
        assert!(staged_payload(&base).is_none());

        // 裸 .pth 不算：它是 RVC 的音色形态，装进 User_Data/models/ 合成台
        // 永远看不见。可安装的只有角色包 zip。
        std::fs::write(base.join("m.pth"), b"x").unwrap();
        assert!(staged_payload(&base).is_none());

        std::fs::write(base.join("m.zip"), b"x").unwrap();
        assert!(staged_payload(&base).unwrap().ends_with("m.zip"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn staged_status_only_lists_dirs_that_have_something_installable() {
        let base = crate::testutil::scratch("staged-status");
        let _ = std::fs::remove_dir_all(&base);
        let dl = base.join("User_Data").join("downloads");
        std::fs::create_dir_all(dl.join("ready")).unwrap();
        std::fs::create_dir_all(dl.join("empty")).unwrap();
        std::fs::write(dl.join("ready").join("a.zip"), b"1234").unwrap();

        let st = staged_status(&base);
        let o = st.as_object().unwrap();
        assert!(o.contains_key("ready"));
        assert!(!o.contains_key("empty"));
        assert_eq!(st["ready"]["file"], json!("a.zip"));
        assert_eq!(st["ready"]["size_bytes"], json!(4));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn discarding_staged_files_is_idempotent() {
        // 用户连点两下「删除」不该报错。
        let base = crate::testutil::scratch("staged-discard");
        let _ = std::fs::remove_dir_all(&base);
        let d = staged_dir(&base, "v1").unwrap();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.pth"), b"x").unwrap();
        assert!(discard_staged(&base, "v1").is_ok());
        assert!(!d.exists());
        assert!(discard_staged(&base, "v1").is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn origin_label_fills_origin_not_the_placeholder() {
        // 语言是进程级全局状态，cargo 默认多线程跑测试。不钉住的话，
        // 断言里两次取文案可能落在不同语言上（实测到过法语 vs 韩语）。
        let _g = crate::i18n::testing::pin("zh-CN");
        let s = origin_label_for("huggingface", false);
        assert!(!s.contains("{origin}"), "{s}");
        assert!(s.contains("Hugging Face"), "{s}");
        assert_eq!(origin_label_for("", false), crate::i18n::t("s.4500b5dfc7"));
        assert_eq!(origin_label_for("", true), crate::i18n::t("s.7c134b6e64"));
        assert!(origin_label_for("GitHub", false).contains("GitHub"));
        assert!(!origin_label_for("GitHub", false).contains("github"));
    }

    #[test]
    fn cover_url_falls_back_to_local_banner_file() {
        let root = crate::testutil::scratch("cover-fb");
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("CNB-GIT-RELEASE").join("ch-banner");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tp-yuuka.jpg"), vec![0u8; 200]).unwrap();
        let url = "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/covers/tp-yuuka.jpg";
        let got = local_banner_for_hint(&root, url).expect("should find local yuuka");
        assert!(got.ends_with("tp-yuuka.jpg"), "{got}");
        assert!(local_banner_for_hint(&root, "https://x/covers/..").is_none());
        // 相对路径 cover 字段也能对上本机文件。
        let rel = local_banner_for_hint(&root, "ch-banner/tp-yuuka.jpg");
        assert!(rel.unwrap().ends_with("tp-yuuka.jpg"));
        // 本机有图时不再去网上撞 404。
        let resolved = resolve_cover_url(&root, url).expect("local first");
        assert!(resolved.ends_with("tp-yuuka.jpg"), "{resolved}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 广场装下来的角色，必须落在合成台扫的那个目录里。
    ///
    /// 这条以前是不成立的：`install_voice_pack_zip` 装到
    /// `User_Data/models/<id>/`，而 `synth::list_characters` 扫的是
    /// `User_Data/characters/<id>/`。进度跑完、卡片显示「已安装」、
    /// 合成台角色下拉依然是空的 —— 而且 `is_voice_installed` 查的也是
    /// models，所以卡片其实连「已安装」都显示不出来，用户会反复重装。
    #[test]
    fn a_pack_from_the_plaza_lands_where_the_synth_page_looks() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let _g = crate::i18n::testing::pin("zh-CN");
        let root = crate::testutil::scratch("store-role");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let zip_path = root.join("Yuzu_voice.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let o =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            w.start_file("config.json", o).unwrap();
            w.write_all(r#"{"id":"Yuzu","name":"柚子","version":"v2ProPlus"}"#.as_bytes())
                .unwrap();
            w.start_file("models/sovits.pth", o).unwrap();
            w.write_all(b"sovits").unwrap();
            w.start_file("models/gpt.ckpt", o).unwrap();
            w.write_all(b"gpt").unwrap();
            w.finish().unwrap();
        }

        // 清单条目里才有的那几样：作者主页、来源仓库。包里没写。
        let entry = json!({
            "id": "Yuzu",
            "author_url": "https://example.invalid/someone",
            "source_url": "https://example.invalid/repo",
        });
        let info =
            install_voice_pack_zip(&root, &zip_path, "Yuzu", "", "", true, Some(&entry)).unwrap();
        assert_eq!(info["id"], json!("yuzu"));

        let dir = crate::synth::characters_dir(&root).join("yuzu");
        assert!(
            dir.join("models/sovits.pth").is_file(),
            "落点必须是 characters"
        );
        assert!(dir.join("models/gpt.ckpt").is_file());
        assert!(
            !paths::user_data(&root).join("models").join("yuzu").exists(),
            "不该再往 RVC 那个 models 目录里写"
        );

        // 清单里的补充信息合并进了角色自己的 config.json。
        let cfg: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(cfg["author_url"], json!("https://example.invalid/someone"));
        assert_eq!(cfg["source_url"], json!("https://example.invalid/repo"));
        assert_eq!(cfg["name"], json!("柚子"), "包里写了名字就不该被清单覆盖");
        assert_eq!(cfg["fabric_official"], json!(true));

        // 「已安装」的判据跟着落点走，否则卡片永远显示未安装。
        assert!(is_voice_installed(&root, "Yuzu"));
        assert!(!is_voice_installed(&root, "nobody"));

        // 只有一份权重不算装好 —— 合成台点下去照样报错。
        std::fs::remove_file(dir.join("models/gpt.ckpt")).unwrap();
        assert!(!is_voice_installed(&root, "Yuzu"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cover_download_adds_git_raw_fallback() {
        let url = "https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/releases/download/covers/tp-yuuka.jpg";
        let c = cover_download_candidates(url);
        assert_eq!(c[0], url);
        assert!(
            c.iter().any(|u| u.ends_with("/ch-banner/tp-yuuka.jpg")),
            "{c:?}"
        );
    }

    #[test]
    fn remote_covers_only_load_shared_catalog_https_hosts() {
        let policy: Value =
            serde_json::from_str(include_str!("../../config/cover-policy.json")).unwrap();
        let root = crate::testutil::scratch("allowed-role-covers");
        fs::create_dir_all(&root).unwrap();
        for host in policy["allowedHosts"].as_array().unwrap() {
            let url = format!("https://{}/image.gif", host.as_str().unwrap());
            let mut calls = 0;
            let path = resolve_cover_with(&root, &url, |_| {
                calls += 1;
                Ok(b"GIF89a fixture".to_vec())
            })
            .unwrap();
            assert_eq!(calls, 1);
            assert_eq!(fs::read(&path).unwrap(), b"GIF89a fixture");
            assert_eq!(
                resolve_cover_with(&root, &url, |_| panic!("must use cached image")).unwrap(),
                path
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn remote_cover_guards_reject_before_fetch_or_cache_lookup() {
        let root = crate::testutil::scratch("rejected-role-covers");
        fs::create_dir_all(&root).unwrap();
        for url in [
            "https://tracker.example/x",
            "https://api.turingmirror.com.evil.test/x",
            "http://api.turingmirror.com/x",
            "https://localhost/x",
            "https://localhost.localdomain/x",
            "https://127.0.0.1/x",
            "https://127.2.3.4/x",
            "https://2130706433/x",
            "https://0x7f000001/x",
            "https://10.0.0.1/x",
            "https://172.16.0.1/x",
            "https://192.168.0.1/x",
            "https://169.254.1.1/x",
            "https://100.64.0.1/x",
            "https://[::1]/x",
            "https://[fc00::1]/x",
            "https://[fe80::1]/x",
            "https://8.8.8.8/x",
            "https://user:pass@api.turingmirror.com/x",
            "https://@api.turingmirror.com/x",
            "https://api.turingmirror.com@127.0.0.1/x",
            "https://api.turingmirror.com\\@tracker.example/x",
            "https://api.turingmirror.com\n.evil.test/x",
        ] {
            assert!(crate::config::remote_cover_url(url).is_none(), "{url}");
            assert!(
                resolve_cover_with(&root, url, |_| panic!("rejected URL reached fetch")).is_err(),
                "{url}"
            );
        }
        assert!(crate::config::remote_cover_url("ftp://cnb.cool/x").is_none());
        assert!(crate::config::remote_cover_url("not a URL").is_none());
        assert!(!paths::user_data(&root).join("cover_cache").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_cover_stream_stops_after_the_configured_limit_plus_one() {
        use std::{cell::Cell, io::Read};
        struct Stream<'a>(&'a Cell<usize>);
        impl Read for Stream<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                buffer.fill(b'x');
                self.0.set(self.0.get() + buffer.len());
                Ok(buffer.len())
            }
        }
        let consumed = Cell::new(0);
        let limit = 64;
        assert!(read_cover_bytes(Stream(&consumed), limit).is_err());
        assert_eq!(consumed.get() as u64, limit + 1);
        assert_eq!(
            read_cover_bytes(std::io::Cursor::new(b"GIF89a"), 6).unwrap(),
            b"GIF89a"
        );
    }

    #[test]
    fn cover_redirects_cannot_escape_to_untrusted_hosts_http_or_credentials() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        for target in [
            "http://127.0.0.1:9/private",
            "https://tracker.example/cover.png",
            "https://user:pass@api.turingmirror.com/cover",
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                // Only the request's arrival matters; its contents are not checked.
                let mut request = [0; 4096];
                let _ = stream.read(&mut request).unwrap();
                write!(stream, "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            });
            // Exercise the client's redirect policy via a local fixture; production
            // fetch_cover_bytes separately rejects an HTTP initial URL before send.
            let error = cover_client()
                .unwrap()
                .get(format!("http://{address}/start"))
                .send()
                .unwrap_err();
            assert!(error.is_redirect(), "{error}");
            server.join().unwrap();
        }
    }

    #[test]
    fn cover_cache_rejects_non_images_and_replaces_old_invalid_entries() {
        let root = crate::testutil::scratch("cover-magic");
        fs::create_dir_all(&root).unwrap();
        let url = "https://api.turingmirror.com/v1/community/assets/test/cover";
        for body in [
            b"<html>not an image</html>".as_slice(),
            b"{\"image\":false}",
            b"<svg></svg>",
            b"RIFF1234WAVE",
        ] {
            assert!(resolve_cover_with(&root, url, |_| Ok(body.to_vec())).is_err());
            assert_eq!(
                fs::read_dir(paths::user_data(&root).join("cover_cache"))
                    .unwrap()
                    .count(),
                0
            );
        }
        let key = hex::encode(sha2::Sha256::digest(url.as_bytes()));
        let dest = paths::user_data(&root)
            .join("cover_cache")
            .join(format!("{}.jpg", &key[..24]));
        fs::write(&dest, vec![b'x'; 120]).unwrap();
        let path =
            resolve_cover_with(&root, url, |_| Ok(b"\x89PNG\r\n\x1a\nfixture".to_vec())).unwrap();
        assert_eq!(Path::new(&path), dest);
        assert!(cached_cover_is_image(&dest));
        for signature in [
            b"\xff\xd8\xff".as_slice(),
            b"\x89PNG\r\n\x1a\n",
            b"GIF87a",
            b"GIF89a",
            b"RIFF1234WEBP",
        ] {
            assert!(cover_image_magic(signature));
        }
        let _ = fs::remove_dir_all(root);
    }
}
