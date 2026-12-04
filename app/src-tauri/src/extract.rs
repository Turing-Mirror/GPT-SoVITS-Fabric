//! Path-safe Runtime tar extract (mirrors launcher.runtime_provision._extract_tar).

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use flate2::read::GzDecoder;
use tar::Archive;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ArchiveLimits {
    pub total_bytes: u64,
    pub entry_bytes: u64,
    pub entries: usize,
}

use crate::config::positive_limit as configured_limit;

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            total_bytes: configured_limit("TM_ARCHIVE_MAX_TOTAL_BYTES", 8 * 1024 * 1024 * 1024),
            entry_bytes: configured_limit("TM_ARCHIVE_MAX_ENTRY_BYTES", 4 * 1024 * 1024 * 1024),
            entries: configured_limit("TM_ARCHIVE_MAX_ENTRIES", 10_000).min(usize::MAX as u64)
                as usize,
        }
    }
}

pub(crate) fn metadata_limit() -> u64 {
    configured_limit("TM_ARCHIVE_MAX_METADATA_BYTES", 4 * 1024 * 1024)
}

pub(crate) fn limit_error() -> String {
    crate::i18n::t("s.archiveLimitExceeded")
}

pub(crate) struct ArchiveBudget {
    pub limits: ArchiveLimits,
    expanded: u64,
    entries: usize,
}

impl ArchiveBudget {
    pub fn new(limits: ArchiveLimits) -> Self {
        Self {
            limits,
            expanded: 0,
            entries: 0,
        }
    }
    pub fn entry(&mut self, declared: u64) -> Result<(), String> {
        self.entries = self.entries.saturating_add(1);
        if self.entries > self.limits.entries
            || declared > self.limits.entry_bytes
            || declared > self.limits.total_bytes.saturating_sub(self.expanded)
        {
            return Err(limit_error());
        }
        Ok(())
    }
    /// The extra byte detects an overrun even when the archive understates its size.
    pub fn copy(
        &mut self,
        reader: impl Read,
        writer: &mut impl Write,
        cap: u64,
    ) -> Result<u64, String> {
        let limit = cap
            .min(self.limits.entry_bytes)
            .min(self.limits.total_bytes.saturating_sub(self.expanded));
        let bytes = std::io::copy(&mut reader.take(limit.saturating_add(1)), writer)
            .map_err(|e| e.to_string())?;
        if bytes > limit {
            return Err(limit_error());
        }
        self.expanded += bytes;
        Ok(bytes)
    }
    pub fn bytes(&mut self, reader: impl Read, cap: u64) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        self.copy(reader, &mut bytes, cap)?;
        Ok(bytes)
    }
}

/// A private, unique staging directory; every early return removes partial output.
pub(crate) struct StagingDir(pub PathBuf);
impl StagingDir {
    pub fn new(parent: &Path) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let path = parent.join(format!(
            ".extract-{}",
            crate::lan::random_id().map_err(|e| e.to_string())?
        ));
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
    pub fn keep(mut self) -> PathBuf {
        std::mem::take(&mut self.0)
    }
}
impl Drop for StagingDir {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Counts bytes pulled off the archive so the caller can show progress.
///
/// The Runtime tar is several GB and the gate used to sit on a single
/// 「解压 Runtime…」 line for minutes with a bar that never moved — from the
/// user's side indistinguishable from a hang. Counting the *archive* bytes is
/// the right measure: it is exact for a plain tar and still monotonic for a
/// gzip one, where it tracks how far into the file we have read.
struct CountingReader<R> {
    inner: R,
    read: Arc<AtomicU64>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Reject a member whose path would land outside `dest_root`.
///
/// Traversal safety only — it says nothing about whether the entry is *wanted*.
/// Those two questions used to be one function, and the answer for "not wanted"
/// (`Ok(false)`) was read by `extract_zip` as "unsafe", so every zip whose paths
/// did not mention `runtime/` was refused outright. That broke the engine-core
/// pack, the VB-Cable pack and every UI patch — three unrelated features, one
/// overloaded return value.
fn check_path_safety(name: &str) -> Result<(), String> {
    let name = name.replace('\\', "/");
    if name.is_empty() || name.starts_with('/') {
        return Err(crate::i18n::t("s.70f6a74f68"));
    }
    if name.contains(':') {
        return Err(crate::i18n::te("s.099b711760", &(name)));
    }
    for c in Path::new(&name).components() {
        use std::path::Component;
        match c {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir => return Err(crate::i18n::te("s.7801d82550", &(name))),
            _ => return Err(crate::i18n::te("s.38ad9afc9b", &(name))),
        }
    }
    Ok(())
}

/// Is this tar member part of the Runtime tree we actually want?
///
/// The Runtime tarballs carry build scratch alongside `Runtime/`; anything
/// outside it is skipped rather than treated as an error.
fn is_runtime_member(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let name = name.trim_start_matches('/');
    let lower = name.to_ascii_lowercase();
    let top = lower.split('/').next().unwrap_or("");
    if top == "runtime" || top == "." {
        return true;
    }
    // A single wrapper folder, or a loose top-level file, may hold the tree.
    if !name.contains('/') {
        return true;
    }
    lower.split('/').any(|p| p == "runtime")
}

fn open_archive(
    path: &Path,
    counter: Arc<AtomicU64>,
) -> Result<Archive<Box<dyn Read + Send>>, String> {
    let f = fs::File::open(path).map_err(|e| crate::i18n::te("s.9f44b201ee", &(e)))?;
    let f = CountingReader {
        inner: f,
        read: counter,
    };
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let dec = GzDecoder::new(f);
        Ok(Archive::new(Box::new(dec) as Box<dyn Read + Send>))
    } else {
        Ok(Archive::new(Box::new(f) as Box<dyn Read + Send>))
    }
}

fn find_python_exe(dir: &Path) -> Option<PathBuf> {
    fn walk(d: &Path, depth: u32) -> Option<PathBuf> {
        if depth > 6 {
            return None;
        }
        let rd = fs::read_dir(d).ok()?;
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_file() {
                if p.file_name().and_then(|s| s.to_str()) == Some("python.exe") {
                    return Some(p);
                }
            } else if p.is_dir() {
                if let Some(f) = walk(&p, depth + 1) {
                    return Some(f);
                }
            }
        }
        None
    }
    walk(dir, 0)
}

/// Extract so that *dest_root*/Runtime/python.exe exists, calling
/// `on_progress(done_bytes, total_bytes)` as it goes.
///
/// Throttled to ~5 Hz: a multi-GB tar reads in 8 KB chunks, and an unthrottled
/// callback would emit hundreds of thousands of IPC events.
pub fn extract_runtime_tar_with_progress(
    archive: &Path,
    dest_root: &Path,
    on_progress: &dyn Fn(u64, u64),
) -> Result<(), String> {
    let defaults = ArchiveLimits::default();
    // The shipped NVIDIA Runtime contains over 60,000 files. Its file-count
    // policy is separate from model ZIPs; byte defaults remain the same.
    let limits = ArchiveLimits {
        entries: configured_limit("TM_RUNTIME_ARCHIVE_MAX_ENTRIES", 100_000).min(usize::MAX as u64)
            as usize,
        total_bytes: configured_limit("TM_RUNTIME_ARCHIVE_MAX_TOTAL_BYTES", defaults.total_bytes),
        entry_bytes: configured_limit("TM_RUNTIME_ARCHIVE_MAX_ENTRY_BYTES", defaults.entry_bytes),
    };
    extract_runtime_tar(archive, dest_root, on_progress, limits)
}

fn extract_runtime_tar(
    archive: &Path,
    dest_root: &Path,
    on_progress: &dyn Fn(u64, u64),
    limits: ArchiveLimits,
) -> Result<(), String> {
    let total = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
    let counter = Arc::new(AtomicU64::new(0));
    let mut last_emit = std::time::Instant::now();
    dest_root
        .canonicalize()
        .or_else(|_| {
            fs::create_dir_all(dest_root).ok();
            dest_root.canonicalize()
        })
        .map_err(|e| e.to_string())?;

    let stage = StagingDir::new(dest_root)?;
    let staging = &stage.0;
    let mut budget = ArchiveBudget::new(limits);

    let mut archive = open_archive(archive, counter.clone())?;
    let entries = archive
        .entries()
        .map_err(|e| crate::i18n::te("s.79a3d2ebab", &(e)))?;

    for entry in entries {
        let mut entry = entry.map_err(|e| crate::i18n::te("s.f456299616", &(e)))?;
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .to_string();
        check_path_safety(&path).map_err(|e| format!("tar {e}"))?;
        budget.entry(entry.size())?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(crate::i18n::t("s.archiveEntryInvalid"));
        }
        if is_runtime_member(&path) {
            let out = staging.join(&path);
            if kind.is_dir() {
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            } else {
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                budget
                    .copy(
                        &mut entry,
                        &mut fs::File::create(out).map_err(|e| e.to_string())?,
                        limits.entry_bytes,
                    )
                    .map_err(|e| crate::i18n::t2("s.646bbce5a0", &path, &e))?;
            }
        } else {
            // Drain skipped tar entries through the same budget; otherwise gzip
            // decompression while seeking the next header would be unbounded.
            budget.copy(&mut entry, &mut std::io::sink(), limits.entry_bytes)?;
        }
        if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
            last_emit = std::time::Instant::now();
            on_progress(counter.load(Ordering::Relaxed).min(total), total);
        }
    }
    on_progress(total, total);

    let mut candidate = staging.join("Runtime");
    if !(candidate.join("python.exe")).is_file() {
        if let Some(py) = find_python_exe(staging) {
            if let Some(parent) = py.parent().map(|p| p.to_path_buf()) {
                if parent
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("runtime"))
                    .unwrap_or(false)
                    || parent.join("Lib").join("site-packages").is_dir()
                {
                    candidate = parent;
                }
            }
        }
    }
    if !(candidate.join("python.exe")).is_file() {
        return Err(crate::i18n::t("s.b4817b7fdf"));
    }

    let final_rt = dest_root.join("Runtime");
    // Keep a failed-to-restore backup outside the disposable extraction stage.
    let backup = staging.with_extension("previous");
    if final_rt.exists() {
        fs::rename(&final_rt, &backup).map_err(|e| e.to_string())?;
    }
    if let Err(e) = fs::rename(&candidate, &final_rt) {
        if backup.exists() {
            fs::rename(&backup, &final_rt).map_err(|restore| format!("{e}; {restore}"))?;
        }
        return Err(crate::i18n::te("s.90e6bba99d", &e));
    }
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }

    if !(final_rt.join("python.exe")).is_file() {
        return Err(crate::i18n::t("s.101fd24d34"));
    }
    Ok(())
}

/// Extract a zip into `dest_root`, reusing the same traversal guard as the tar
/// path (equivalent of the Python shell's `safe_zip`).
pub fn extract_zip(archive: &Path, dest_root: &Path) -> Result<(), String> {
    extract_zip_selected(archive, dest_root, ArchiveLimits::default(), &|_| true)
}

pub(crate) fn extract_zip_selected(
    archive: &Path,
    dest_root: &Path,
    limits: ArchiveLimits,
    keep: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|e| crate::i18n::te("s.e32a4f9295", &(e)))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| crate::i18n::te("s.c9aafa74d7", &(e)))?;
    if zip.len() > limits.entries {
        return Err(limit_error());
    }
    let stage = StagingDir::new(dest_root.parent().unwrap_or(Path::new(".")))?;
    let mut budget = ArchiveBudget::new(limits);
    let mut names = std::collections::HashSet::new();

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().replace('\\', "/");
        check_path_safety(&name).map_err(|e| crate::i18n::te("s.242a3a8640", &(e)))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
            || !names.insert(name.trim_end_matches('/').to_ascii_lowercase())
        {
            return Err(crate::i18n::t("s.archiveEntryInvalid"));
        }
        budget.entry(entry.size())?;
        // Second, independent check: the zip crate refuses anything it cannot
        // prove stays inside the destination.
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| crate::i18n::te("s.4a02ebe151", &(name)))?;
        if !keep(&name) {
            continue;
        }
        let out = stage.0.join(&rel);
        if entry.is_dir() || name.ends_with('/') {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut dst = std::fs::File::create(&out)
            .map_err(|e| crate::i18n::t2("s.a4462e4266", &out.display(), &e))?;
        budget.copy(&mut entry, &mut dst, limits.entry_bytes)?;
    }
    merge_extracted(&stage.0, dest_root)?;
    Ok(())
}

fn merge_extracted(source: &Path, dest: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dest).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(crate::i18n::t("s.archiveEntryInvalid"));
    }
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = dest.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            merge_extracted(&entry.path(), &target)?;
        } else {
            if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(crate::i18n::t("s.archiveEntryInvalid"));
            }
            if target.exists() {
                fs::remove_file(&target).map_err(|e| e.to_string())?;
            }
            fs::rename(entry.path(), target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tiny_limits() -> ArchiveLimits {
        ArchiveLimits {
            total_bytes: 32,
            entry_bytes: 20,
            entries: 3,
        }
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn streaming_caps_detect_understated_sizes_and_read_at_most_limit_plus_one() {
        let mut budget = ArchiveBudget::new(tiny_limits());
        budget.entry(1).unwrap(); // A lying header cannot relax the runtime cap.
        let input = [0u8; 100];
        let mut reader = input.as_slice();
        assert!(budget.copy(&mut reader, &mut std::io::sink(), 20).is_err());
        assert_eq!(reader.len(), 79);
        let mut budget = ArchiveBudget::new(tiny_limits());
        assert_eq!(budget.bytes(&[0; 20][..], 20).unwrap().len(), 20);
        assert!(budget.bytes(&[0; 13][..], 20).is_err()); // remaining total = 12
        let mut budget = ArchiveBudget::new(tiny_limits());
        assert!(budget.bytes(&[0; 5][..], 4).is_err()); // metadata cap
    }

    #[test]
    fn high_ratio_total_entry_count_and_path_failures_clean_staging_and_preserve_destination() {
        let root = crate::testutil::scratch("zip-budgets");
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/existing.txt"), b"keep").unwrap();
        let archive = root.join("pack.zip");
        let large = vec![0; 64 * 1024];
        for entries in [
            vec![("large.pth", large.as_slice())],
            vec![("one", &[1u8; 20][..]), ("two", &[2u8; 20][..])],
            vec![
                ("one", &b"1"[..]),
                ("two", &b"2"[..]),
                ("three", &b"3"[..]),
                ("four", &b"4"[..]),
            ],
            vec![("good", &b"ok"[..]), ("../escape", &b"bad"[..])],
        ] {
            make_zip(&archive, &entries);
            assert!(
                extract_zip_selected(&archive, &root.join("out"), tiny_limits(), &|_| true)
                    .is_err()
            );
            assert_eq!(fs::read(root.join("out/existing.txt")).unwrap(), b"keep");
            assert_eq!(fs::read_dir(root.join("out")).unwrap().count(), 1);
            assert!(!fs::read_dir(&root).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".extract-")));
        }
        make_zip(
            &archive,
            &[("wanted.pth", b"keep"), ("unwanted.txt", b"skip")],
        );
        extract_zip_selected(&archive, &root.join("out"), tiny_limits(), &|name| {
            name.ends_with(".pth")
        })
        .unwrap();
        assert!(root.join("out/wanted.pth").is_file());
        assert!(!root.join("out/unwanted.txt").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_forged_zip_size_cannot_bypass_streaming_limits() {
        let root = crate::testutil::scratch("zip-forged-size");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("forged.zip");
        make_zip(&path, &[("bomb.pth", &[0; 16 * 1024])]);
        let mut bytes = fs::read(&path).unwrap();
        for (signature, offset) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
            let index = bytes.windows(4).position(|v| v == signature).unwrap();
            bytes[index + offset..index + offset + 4].copy_from_slice(&1u32.to_le_bytes());
        }
        fs::write(&path, bytes).unwrap();
        assert!(extract_zip_selected(&path, &root.join("out"), tiny_limits(), &|_| true).is_err());
        assert!(!root.join("out").exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".extract-")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tar_caps_skipped_data_and_cleans_up_without_removing_previous_runtime() {
        let root = crate::testutil::scratch("tar-budgets");
        fs::create_dir_all(root.join("Runtime")).unwrap();
        fs::write(root.join("Runtime/python.exe"), b"previous").unwrap();
        let path = root.join("runtime.tar.gz");
        let encoder = flate2::write::GzEncoder::new(
            fs::File::create(&path).unwrap(),
            flate2::Compression::default(),
        );
        let mut tar = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(100);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "scratch/bomb", &[0u8; 100][..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        assert!(extract_runtime_tar(&path, &root, &|_, _| {}, tiny_limits()).is_err());
        assert_eq!(
            fs::read(root.join("Runtime/python.exe")).unwrap(),
            b"previous"
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".extract-")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_valid_runtime_tar_replaces_the_previous_tree_after_validation() {
        let root = crate::testutil::scratch("tar-normal");
        fs::create_dir_all(root.join("Runtime")).unwrap();
        fs::write(root.join("Runtime/old.txt"), b"old").unwrap();
        let path = root.join("runtime.tar");
        let mut tar = tar::Builder::new(fs::File::create(&path).unwrap());
        for name in [
            "wrapper/Runtime/python.exe",
            "wrapper/Runtime/Lib/site-packages/test.py",
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(3);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, &b"new"[..]).unwrap();
        }
        tar.finish().unwrap();
        drop(tar);
        extract_runtime_tar(&path, &root, &|_, _| {}, tiny_limits()).unwrap();
        assert_eq!(fs::read(root.join("Runtime/python.exe")).unwrap(), b"new");
        assert!(root.join("Runtime/Lib/site-packages/test.py").is_file());
        assert!(!root.join("Runtime/old.txt").exists());
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".extract-")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn traversal_and_absolute_are_refused() {
        for bad in [
            "../etc/passwd",
            "a/../../b",
            "C:/windows/system32/x.dll",
            "",
        ] {
            assert!(check_path_safety(bad).is_err(), "should refuse {bad:?}");
        }
    }

    #[test]
    fn ordinary_nested_paths_are_allowed() {
        // The regression: these are exactly the shapes a gui_patch, the
        // engine-core pack and the VB-Cable pack are made of, and the old
        // combined check reported every one of them as "unsafe".
        for ok in [
            "index.html",
            "assets/index-Bs5dQX0_.js",
            "assets/rmvpe/rmvpe.pt",
            "VBCABLE/VBCABLE_Setup_x64.exe",
            "./assets/a.css",
        ] {
            assert!(check_path_safety(ok).is_ok(), "should allow {ok:?}");
        }
    }

    #[test]
    fn runtime_filter_keeps_the_tree_and_drops_the_rest() {
        assert!(is_runtime_member("Runtime/python.exe"));
        assert!(is_runtime_member("wrapper/Runtime/python.exe"));
        assert!(is_runtime_member("readme.txt")); // loose top-level
        assert!(!is_runtime_member("build_scratch/obj/foo.o"));
    }

    #[test]
    fn a_normal_zip_round_trips() {
        let dir = crate::testutil::scratch("extract-zip-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("ui.zip");

        {
            let f = fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default();
            z.start_file("index.html", opts).unwrap();
            z.write_all(b"<!doctype html>").unwrap();
            z.start_file("assets/app.js", opts).unwrap();
            z.write_all(b"console.log(1)").unwrap();
            z.finish().unwrap();
        }

        let out = dir.join("out");
        extract_zip(&zip_path, &out).expect("a plain UI zip must extract");
        assert!(out.join("index.html").is_file());
        assert!(out.join("assets").join("app.js").is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
