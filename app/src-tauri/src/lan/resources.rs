//! Opaque, instance-stable directory handles. No filesystem path is an authority.
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use super::{Error, Result};

// Deliberately excludes configuration, credentials, runtime, logs and update caches.
pub const SHARED_DIRS: &[&str] = &[
    "characters",
    "synth",
    "datasets",
    "train",
    "separated",
    "exports",
    "cover_cache",
    "api/outputs",
    "lan_jobs",
];

pub struct Resources {
    key: Vec<u8>,
    shared: Vec<PathBuf>,
    uploads: PathBuf,
    root: PathBuf,
}

fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text
        .strip_prefix("//?/UNC/")
        .map(|s| format!("//{s}"))
        .unwrap_or_else(|| text.strip_prefix("//?/").unwrap_or(&text).to_owned());
    #[cfg(windows)]
    let text = text.to_lowercase();
    text.trim_end_matches('/').to_owned()
}

pub fn absolute(text: &str) -> bool {
    let s = text.trim();
    s.starts_with(['/', '\\'])
        || (s.as_bytes().get(1) == Some(&b':') && matches!(s.as_bytes().get(2), Some(b'/' | b'\\')))
        || s.to_ascii_lowercase().starts_with("file:")
}

pub fn relative(text: &str) -> Result<PathBuf> {
    if absolute(text) || text.contains(['\\', ':', '\0']) {
        return Err(Error::code("invalid_path"));
    }
    let mut path = PathBuf::new();
    for component in text.split('/') {
        if component.is_empty() {
            continue;
        }
        if component == "." || component == ".." || component.ends_with(['.', ' ']) {
            return Err(Error::code("invalid_path"));
        }
        path.push(component);
    }
    Ok(path)
}

/// Canonicalize the nearest existing parent too, so a junction cannot escape a root.
pub fn resolve_existing(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return path.canonicalize().map_err(Error::io);
    }
    let parent = path.parent().ok_or_else(|| Error::code("invalid_path"))?;
    let file = path
        .file_name()
        .ok_or_else(|| Error::code("invalid_path"))?;
    Ok(resolve_existing(parent)?.join(file))
}

impl Resources {
    pub fn open(root: &Path) -> Result<Self> {
        let data = crate::paths::user_data(root);
        let private = data.join("lan");
        fs::create_dir_all(&private).map_err(Error::io)?;
        let key_path = private.join("resource.key");
        let key = match fs::read(&key_path) {
            Ok(key) if key.len() == 32 => key,
            Ok(_) => return Err(Error::code("storage_failed")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut key = vec![0; 32];
                getrandom::fill(&mut key).map_err(|_| Error::code("storage_failed"))?;
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&key_path)
                    .map_err(Error::io)?;
                file.write_all(&key).map_err(Error::io)?;
                file.sync_all().map_err(Error::io)?;
                key
            }
            Err(e) => return Err(Error::io(e)),
        };
        let mut shared = SHARED_DIRS
            .iter()
            .map(|dir| data.join(dir))
            .collect::<Vec<_>>();
        shared = shared
            .into_iter()
            .map(|p| resolve_existing(&p))
            .collect::<Result<_>>()?;
        shared.sort();
        shared.dedup();
        Ok(Self {
            key,
            shared,
            uploads: data.join("lan_uploads"),
            root: root.into(),
        })
    }

    pub fn upload_dir(&self, device: &str) -> PathBuf {
        self.uploads.join(device)
    }

    fn token(&self, path: &Path) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("HMAC accepts 32 bytes");
        mac.update(path_text(path).as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    fn roots(&self, device: &str) -> Result<BTreeMap<String, PathBuf>> {
        let mut roots = self
            .shared
            .iter()
            .map(|p| (self.token(p), p.clone()))
            .collect::<BTreeMap<_, _>>();
        // Refresh local output settings without changing instance-stable tokens.
        let data = resolve_existing(&crate::paths::user_data(&self.root))?;
        let uploads = resolve_existing(&self.uploads)?;
        let custom = [
            crate::synth::out_dir(&self.root),
            PathBuf::from(crate::config::train_output_dir(&self.root)),
        ];
        for dir in custom {
            if !dir.is_absolute() {
                continue;
            }
            let dir = resolve_existing(&dir)?;
            // Choosing a broad parent as an output location must not expose private app state.
            if data.starts_with(&dir)
                || dir.starts_with(data.join("lan"))
                || dir.starts_with(&uploads)
            {
                continue;
            }
            roots.insert(self.token(&dir), dir);
        }
        let private = resolve_existing(&self.upload_dir(device))?;
        roots.insert(self.token(&private), private);
        Ok(roots)
    }

    pub fn encode(&self, path: &Path, device: &str) -> Result<String> {
        let path = resolve_existing(path)?;
        let normalized = path_text(&path);
        // Prefer the most specific allowed directory.
        let roots = self.roots(device)?;
        let (token, base) = roots
            .iter()
            .filter(|(_, p)| {
                let base = path_text(p);
                normalized == base || normalized.starts_with(&(base + "/"))
            })
            .max_by_key(|(_, p)| p.as_os_str().len())
            .ok_or_else(|| Error::code("invalid_path"))?;
        let rel: PathBuf = path.components().skip(base.components().count()).collect();
        let rel = rel.to_string_lossy().replace('\\', "/");
        Ok(format!("res:{token}/{rel}"))
    }

    pub fn decode(&self, token_path: &str, device: &str) -> Result<PathBuf> {
        let raw = token_path.strip_prefix("res:").unwrap_or(token_path);
        let (token, rel) = raw.split_once('/').unwrap_or((raw, ""));
        let roots = self.roots(device)?;
        let base = roots
            .get(token)
            .ok_or_else(|| Error::code("invalid_path"))?;
        let target = resolve_existing(&base.join(relative(rel)?))?;
        let root_text = path_text(base);
        let target_text = path_text(&target);
        if target_text != root_text && !target_text.starts_with(&(root_text + "/")) {
            return Err(Error::code("invalid_path"));
        }
        Ok(target)
    }

    pub fn decode_value(&self, value: &mut Value, device: &str) -> Result<()> {
        match value {
            Value::String(s) => {
                let token = s.split('/').next().unwrap_or("");
                let bare = token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit());
                if s.starts_with("res:") || bare {
                    *s = self.decode(s, device)?.to_string_lossy().into_owned();
                } else if absolute(s) {
                    return Err(Error::code("invalid_path"));
                }
            }
            Value::Array(a) => {
                for v in a {
                    self.decode_value(v, device)?;
                }
            }
            Value::Object(o) => {
                for v in o.values_mut() {
                    self.decode_value(v, device)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn encode_value(&self, value: &mut Value, device: &str) {
        match value {
            Value::String(s) if absolute(s) => {
                *s = self.encode(Path::new(s), device).unwrap_or_else(|_| {
                    crate::logging::shell_log!("LAN: redacted path outside managed directories");
                    String::new()
                });
            }
            Value::String(s) if embedded_path(s) => {
                // Diagnostic details can contain paths inside prose/JSON. Keep the diagnostic
                // schema and identifiers, but never send a host filesystem trace to a browser.
                crate::logging::shell_log!("LAN: redacted embedded filesystem path");
                s.clear();
            }
            Value::Array(a) => {
                for v in a {
                    self.encode_value(v, device);
                }
            }
            Value::Object(o) => {
                for v in o.values_mut() {
                    self.encode_value(v, device);
                }
            }
            _ => {}
        }
    }
}

fn embedded_path(text: &str) -> bool {
    static PATH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    PATH.get_or_init(|| regex::Regex::new(r#"(?i)(?:\b[a-z]:[\\/]|\\\\|file://|(?:^|[\s\"'(])/(?:home|users|tmp|var|etc|opt|mnt)/)"#).unwrap()).is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_roundtrip_are_stable_and_device_scoped() {
        let root = crate::testutil::scratch("lan-resources");
        fs::create_dir_all(root.join("User_Data/characters/role")).unwrap();
        let path = root.join("User_Data/characters/role/audio.wav");
        fs::write(&path, b"audio").unwrap();
        let res = Resources::open(&root).unwrap();
        let token = res.encode(&path, "a").unwrap();
        assert_eq!(
            res.decode(&token, "a").unwrap(),
            path.canonicalize().unwrap()
        );
        assert_eq!(
            Resources::open(&root).unwrap().encode(&path, "a").unwrap(),
            token
        );
        for tail in [
            "../secret",
            "C:/secret",
            "/secret",
            "//server/file",
            "a/../../secret",
            "a\\b",
            "a:stream",
        ] {
            let invalid = format!("{}/{tail}", token.split('/').next().unwrap());
            assert!(res.decode(&invalid, "a").is_err(), "{invalid}");
        }
        let private = res
            .encode(&res.upload_dir("a").join("voice.wav"), "a")
            .unwrap();
        assert!(res.decode(&private, "b").is_err());
        let mut result =
            serde_json::json!({"path":path,"outside":root.join("secret"),"nested":[{"path":path}]});
        res.encode_value(&mut result, "a");
        assert_eq!(result["path"], token);
        assert_eq!(result["outside"], "");
        for path in [
            "C:\\secret",
            "/etc/passwd",
            "\\\\server\\file",
            "file:///secret",
        ] {
            assert!(res
                .decode_value(&mut serde_json::json!({"nested":[path]}), "a")
                .is_err());
        }
        let mut prose = serde_json::json!({"text":"A: hello", "url":"https://example.com/audio"});
        res.decode_value(&mut prose, "a").unwrap();
        res.encode_value(&mut prose, "a");
        assert_eq!(prose["text"], "A: hello");
        assert_eq!(prose["url"], "https://example.com/audio");
        fs::remove_dir_all(root).unwrap();
    }
}
