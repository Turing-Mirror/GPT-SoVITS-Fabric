use super::*;
use std::io::{Read, Write};

const URL: &str = "https://api.turingmirror.com/v1/community/assets/cover-local-test/cover";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\ncover fixture";

fn pack(root: &Path, cfg: Value, cover: Option<(&str, &[u8])>) -> PathBuf {
    fs::create_dir_all(root).unwrap();
    let path = root.join("role.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    for (name, bytes) in [
        ("config.json", serde_json::to_vec(&cfg).unwrap()),
        ("models/sovits.pth", b"sovits".to_vec()),
        ("models/gpt.ckpt", b"gpt".to_vec()),
        (
            "dataset/role.list",
            b"audios/a.wav|Voice|ZH|hello\n".to_vec(),
        ),
        ("dataset/audios/a.wav", b"reference audio".to_vec()),
    ] {
        zip.start_file(name, opts).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    if let Some((name, bytes)) = cover {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    path
}

fn role(root: &Path, id: &str, url: &str) -> PathBuf {
    let dir = crate::synth::characters_dir(root).join(id);
    fs::create_dir_all(&dir).unwrap();
    crate::characters::write_cfg(&dir, &json!({"id":id,"name":id,"cover":url})).unwrap();
    dir
}

fn cache(root: &Path, url: &str, bytes: &[u8]) -> PathBuf {
    let dest = cover_cache_path(root, url);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(&dest, bytes).unwrap();
    dest
}

#[test]
fn install_downloads_catalog_cover_with_the_real_image_extension() {
    for (bytes, ext) in [
        (b"\xff\xd8\xffjpeg".as_slice(), "jpg"),
        (PNG, "png"),
        (b"GIF89a image".as_slice(), "gif"),
        (b"RIFF1234WEBPimage".as_slice(), "webp"),
    ] {
        let root = crate::testutil::scratch("install-local-cover");
        let zip = pack(
            &root,
            json!({"id":"voice","name":"Voice","cover":"missing.jpg"}),
            None,
        );
        let mut calls = 0;
        let info = install_voice_pack_zip_with(
            &root,
            &zip,
            "catalog",
            "Catalog voice",
            false,
            Some(&json!({"cover_url":URL})),
            |dir, cfg| {
                localize_role_cover_with(&root, dir, cfg, |url| {
                    resolve_cover_with(&root, url, |_| {
                        calls += 1;
                        Ok(bytes.to_vec())
                    })
                })
                .unwrap();
            },
        )
        .unwrap();
        let dir = PathBuf::from(info["dir"].as_str().unwrap());
        let cfg = crate::characters::read_cfg(&dir).unwrap();
        assert_eq!(calls, 1);
        assert_eq!(cfg["cover"], format!("cover.{ext}"));
        assert!(cfg.get("cover_source").is_none());
        assert_eq!(info["name"], "Catalog voice");
        assert_eq!(
            fs::read(dir.join(cfg["cover"].as_str().unwrap())).unwrap(),
            bytes
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn failed_install_still_publishes_the_role_and_next_start_retries_once() {
    let root = crate::testutil::scratch("offline-cover-install");
    let zip = pack(
        &root,
        json!({"id":"voice","name":"Voice","cover":URL}),
        None,
    );
    let mut calls = 0;
    // Use the same preparation hook as local ZIP import; no catalog is needed.
    let info = crate::characters::install_zip_prepared(&root, &zip, None, |dir, _, cfg| {
        assert!(localize_role_cover_with(&root, dir, cfg, |_| {
            calls += 1;
            Err("offline".into())
        })
        .is_err());
    })
    .unwrap();
    let dir = PathBuf::from(info["dir"].as_str().unwrap());
    assert!(dir.join("models/gpt.ckpt").is_file());
    assert_eq!(crate::characters::read_cfg(&dir).unwrap()["cover"], URL);
    assert_eq!(
        migrate_role_covers_with(&root, |_| {
            calls += 1;
            Err("offline".into())
        }),
        0
    );
    assert_eq!(calls, 2);
    let source = root.join("download.png");
    fs::write(&source, PNG).unwrap();
    assert_eq!(
        migrate_role_covers_with(&root, |_| {
            calls += 1;
            Ok(source.to_string_lossy().into_owned())
        }),
        1
    );
    assert_eq!(calls, 3);
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["cover"],
        "cover.png"
    );
    assert_eq!(
        migrate_role_covers_with(&root, |_| panic!("already local")),
        0
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn catalog_install_succeeds_offline_and_reset_localizes_an_original_remote_cover() {
    let root = crate::testutil::scratch("catalog-offline-cover");
    let zip = pack(&root, json!({"id":"voice","name":"Voice"}), None);
    let mut calls = 0;
    let info = install_voice_pack_zip_with(
        &root,
        &zip,
        "voice",
        "",
        false,
        Some(&json!({"cover_url":URL})),
        |dir, cfg| {
            assert!(localize_role_cover_with(&root, dir, cfg, |_| {
                calls += 1;
                Err("offline".into())
            })
            .is_err());
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    let dir = PathBuf::from(info["dir"].as_str().unwrap());
    let mut cfg = crate::characters::read_cfg(&dir).unwrap();
    assert_eq!(cfg["cover"], URL);
    cache(&root, URL, PNG);
    cfg["cover"] = json!("cover-custom-picked.png");
    cfg["original_cover"] = json!(URL);
    fs::write(dir.join("cover-custom-picked.png"), PNG).unwrap();
    crate::characters::write_cfg(&dir, &cfg).unwrap();
    assert_eq!(
        crate::characters::reset_cover(&root, "voice").unwrap()["cover"],
        "cover.png"
    );
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["cover"],
        "cover.png"
    );
    assert!(!dir.join("cover-custom-picked.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn offline_install_preserves_a_bundled_cover_and_import_localizes_from_cache() {
    let root = crate::testutil::scratch("bundled-cover-install");
    let zip = pack(
        &root,
        json!({"id":"voice","name":"Voice","cover":URL}),
        Some(("cover.png", PNG)),
    );
    let info = install_voice_pack_zip(
        &root,
        &zip,
        "voice",
        "",
        "",
        false,
        Some(&json!({"cover_url":URL})),
    )
    .unwrap();
    let dir = PathBuf::from(info["dir"].as_str().unwrap());
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["cover"],
        "cover.png"
    );
    let zip = pack(
        &root,
        json!({"id":"cached","name":"Cached","cover":URL}),
        None,
    );
    cache(&root, URL, PNG);
    let info = crate::characters::install_zip(&root, &zip).unwrap();
    let dir = PathBuf::from(info["dir"].as_str().unwrap());
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["cover"],
        "cover.png"
    );
    assert_eq!(fs::read(dir.join("cover.png")).unwrap(), PNG);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn migration_prefers_the_exact_url_cache_and_keeps_other_config_fields() {
    let root = crate::testutil::scratch("migrate-cached-cover");
    let dir = role(&root, "voice", URL);
    cache(&root, URL, PNG);
    cache(&root, &format!("{URL}?other"), b"GIF89a other");
    assert_eq!(
        migrate_role_covers_with(&root, |_| panic!("cache must work offline")),
        1
    );
    assert_eq!(fs::read(dir.join("cover.png")).unwrap(), PNG);
    let cfg = crate::characters::read_cfg(&dir).unwrap();
    assert_eq!(cfg["name"], "voice");
    assert_eq!(cfg["cover"], "cover.png");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn migration_downloads_through_the_existing_image_checked_cache() {
    let root = crate::testutil::scratch("migrate-download-cover");
    let dir = role(&root, "voice", URL);
    let mut calls = 0;
    assert_eq!(
        migrate_role_covers_with(&root, |url| resolve_cover_with(&root, url, |_| {
            calls += 1;
            Ok(PNG.to_vec())
        })),
        1
    );
    assert_eq!(calls, 1);
    assert_eq!(fs::read(dir.join("cover.png")).unwrap(), PNG);
    assert_eq!(fs::read(cover_cache_path(&root, URL)).unwrap(), PNG);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn install_and_migration_clear_rejected_urls_without_reading_cache_or_network() {
    for url in [
        "http://cnb.cool/cover",
        "https://evil.invalid/cover",
        "https://127.0.0.1/cover",
        "https://192.168.1.1/cover",
        "https://user:secret@cnb.cool/cover",
    ] {
        let root = crate::testutil::scratch("reject-local-cover");
        cache(&root, url, PNG);
        let zip = pack(
            &root,
            json!({"id":"voice","name":"Voice","cover":url}),
            None,
        );
        let info = crate::characters::install_zip(&root, &zip).unwrap();
        assert_eq!(
            crate::characters::read_cfg(Path::new(info["dir"].as_str().unwrap())).unwrap()["cover"],
            ""
        );
        let dir = role(&root, "existing", url);
        assert_eq!(
            migrate_role_covers_with(&root, |_| panic!("rejected host")),
            1
        );
        assert_eq!(crate::characters::read_cfg(&dir).unwrap()["cover"], "");
        assert!(!dir.join("cover.png").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn invalid_cached_body_is_replaced_and_failed_download_keeps_the_url() {
    let root = crate::testutil::scratch("invalid-migrated-cover");
    let dir = role(&root, "voice", URL);
    cache(&root, URL, b"<html>no image</html>");
    assert_eq!(
        migrate_role_covers_with(&root, |url| resolve_cover_with(&root, url, |_| Ok(
            b"<html>error</html>".to_vec()
        ))),
        0
    );
    assert_eq!(crate::characters::read_cfg(&dir).unwrap()["cover"], URL);
    assert!(!dir.join("cover.png").exists());
    assert_eq!(
        migrate_role_covers_with(&root, |url| resolve_cover_with(&root, url, |_| Ok(
            PNG.to_vec()
        ))),
        1
    );
    assert_eq!(fs::read(dir.join("cover.png")).unwrap(), PNG);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn migration_preserves_edits_made_during_download() {
    let root = crate::testutil::scratch("cover-migration-edits");
    let dir = role(&root, "voice", URL);
    let source = root.join("download.png");
    fs::write(&source, PNG).unwrap();
    assert_eq!(
        migrate_role_covers_with(&root, |_| {
            let mut cfg = crate::characters::read_cfg(&dir).unwrap();
            cfg["name"] = json!("Renamed");
            crate::characters::write_cfg(&dir, &cfg).unwrap();
            Ok(source.to_string_lossy().into_owned())
        }),
        1
    );
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["name"],
        "Renamed"
    );
    let dir = role(&root, "changed", URL);
    assert_eq!(
        migrate_role_covers_with(&root, |_| {
            let mut cfg = crate::characters::read_cfg(&dir).unwrap();
            cfg["cover"] = json!("cover-custom-picked.png");
            crate::characters::write_cfg(&dir, &cfg).unwrap();
            Ok(source.to_string_lossy().into_owned())
        }),
        0
    );
    assert_eq!(
        crate::characters::read_cfg(&dir).unwrap()["cover"],
        "cover-custom-picked.png"
    );
    fs::remove_dir_all(root).unwrap();
}

fn check_export(root: &Path, id: &str, output: &Path) {
    let dir = crate::characters::role_dir(root, id).unwrap();
    let cfg = crate::characters::read_cfg(&dir).unwrap();
    let cover = cfg["cover"].as_str().unwrap();
    assert!(!is_remote_cover(cover));
    let original = fs::read(dir.join(cover)).unwrap();
    crate::characters::export_zip(root, id, output).unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let mut bytes = Vec::new();
    zip.by_name(cover).unwrap().read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, original);
    let exported: Value = serde_json::from_reader(zip.by_name("config.json").unwrap()).unwrap();
    assert_eq!(exported["cover"], cover);
    assert!(zip.by_name("models/sovits.pth").is_ok());
    assert!(zip.by_name("models/gpt.ckpt").is_ok());
}

#[test]
fn exported_role_contains_the_localized_cover_and_round_trips_offline() {
    let root = crate::testutil::scratch("export-local-cover");
    cache(&root, URL, PNG);
    let zip = pack(
        &root,
        json!({"id":"voice","name":"Voice","cover":URL}),
        None,
    );
    crate::characters::install_zip(&root, &zip).unwrap();
    let output = root.join("exported.zip");
    check_export(&root, "voice", &output);
    let restored = root.join("restored");
    crate::characters::install_zip(&restored, &output).unwrap();
    let dir = crate::characters::role_dir(&restored, "voice").unwrap();
    assert_eq!(fs::read(dir.join("cover.png")).unwrap(), PNG);
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires explicit dev-root, role and export destination"]
fn real_dev_root_cover_export() {
    let root =
        PathBuf::from(std::env::var_os("GSV_COVER_CHECK_ROOT").expect("GSV_COVER_CHECK_ROOT"));
    let id = std::env::var("GSV_COVER_CHECK_ROLE").expect("GSV_COVER_CHECK_ROLE");
    let output =
        PathBuf::from(std::env::var_os("GSV_COVER_CHECK_EXPORT").expect("GSV_COVER_CHECK_EXPORT"));
    check_export(&root, &id, &output);
    println!("verified exported role {id}: {}", output.display());
}
