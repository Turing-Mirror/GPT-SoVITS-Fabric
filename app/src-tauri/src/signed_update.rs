//! Publisher-authenticated metadata and payloads, using the embedded updater key.
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::Read, path::Path};

pub const RECEIPT: &str = "tm_signed_release.json";

const ACCEPTED_PRODUCTS: [&str; 3] = [
    "com.turingmirror.gptsovitsfabric",
    "com.mirafuwa.gptsovitsfabric",
    "com.mirafuwa.gpt-sovits-fabric",
];
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub product: String,
    pub version: String,
    pub package_type: String,
    pub sha256: String,
    pub min_app_version: String,
}
fn policy_error(key: &str) -> String {
    let mut evidence =
        crate::diagnostics::evidence(crate::diagnostics::feature_for("update_apply"), false);
    evidence.source_code = Some(key.into());
    evidence.text = crate::i18n::t(key);
    crate::diagnostics::encode(&crate::diagnostics::finish(&evidence))
}
pub fn invalid() -> String {
    policy_error("s.updateSignatureInvalid")
}
fn decode(value: &str) -> Result<String, String> {
    String::from_utf8(STANDARD.decode(value.trim()).map_err(|_| invalid())?).map_err(|_| invalid())
}
fn key(encoded: &str) -> Result<PublicKey, String> {
    PublicKey::decode(&decode(encoded)?).map_err(|_| invalid())
}
fn signature(encoded: &str) -> Result<Signature, String> {
    Signature::decode(&decode(encoded)?).map_err(|_| invalid())
}
pub fn embedded_key() -> String {
    let config: Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("Tauri config");
    config["plugins"]["updater"]["pubkey"]
        .as_str()
        .expect("updater key")
        .into()
}
pub fn verify(entry: &Value) -> Result<Manifest, String> {
    verify_with_key(entry, &embedded_key(), &ACCEPTED_PRODUCTS)
}
fn validate_manifest(
    manifest: &Manifest,
    entry: &Value,
    accepted_products: &[&str],
) -> Result<(), String> {
    if !accepted_products.contains(&manifest.product.as_str())
        || !matches!(manifest.package_type.as_str(), "gui_patch" | "full_package")
        || manifest.sha256.len() != 64
        || !manifest.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        || !crate::update::valid_version(&manifest.version)
        || !crate::update::valid_version(&manifest.min_app_version)
    {
        return Err(invalid());
    }
    for (name, expected) in [
        ("version", manifest.version.as_str()),
        ("package_type", manifest.package_type.as_str()),
        ("sha256", manifest.sha256.as_str()),
        ("min_app_version", manifest.min_app_version.as_str()),
    ] {
        if entry[name].as_str() != Some(expected) {
            return Err(invalid());
        }
    }
    Ok(())
}
fn verify_with_key(
    entry: &Value,
    public_key: &str,
    accepted_products: &[&str],
) -> Result<Manifest, String> {
    let public = key(public_key)?;
    let text = entry["signed_manifest"].as_str().ok_or_else(invalid)?;
    let manifest_sig = signature(entry["manifest_signature"].as_str().ok_or_else(invalid)?)?;
    public
        .verify(text.as_bytes(), &manifest_sig, false)
        .map_err(|_| invalid())?;

    let payload_sig = signature(entry["signature"].as_str().ok_or_else(invalid)?)?;
    public.verify_stream(&payload_sig).map_err(|_| invalid())?;

    let manifest: Manifest = serde_json::from_str(text).map_err(|_| invalid())?;
    validate_manifest(&manifest, entry, accepted_products)?;
    Ok(manifest)
}
pub fn require_newer(manifest: &Manifest, local: &str, exe: &str) -> Result<(), String> {
    if !crate::update::valid_version(local)
        || crate::update::compare_versions(local, &manifest.version) >= 0
    {
        return Err(policy_error("s.updateDowngrade"));
    }
    if crate::update::compare_versions(exe, &manifest.min_app_version) < 0 {
        return Err(policy_error("s.updateMinimumVersion"));
    }
    Ok(())
}
pub fn verify_file(path: &Path, entry: &Value) -> Result<(), String> {
    verify_file_with_key(path, entry, &embedded_key())
}
fn verify_file_with_key(path: &Path, entry: &Value, encoded_key: &str) -> Result<(), String> {
    let public = key(encoded_key)?;
    let signed = signature(entry["signature"].as_str().ok_or_else(invalid)?)?;
    let mut verifier = public.verify_stream(&signed).map_err(|_| invalid())?;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buffer = [0; 8192];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        verifier.update(&buffer[..n]);
    }
    verifier.finalize().map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_errors_show_the_specific_cause_in_the_error_panel() {
        let error = crate::diagnostics::decode(&invalid()).unwrap();
        assert_eq!(error.cause.unwrap().key, "s.updateSignatureInvalid");
    }
    #[test]
    fn accepted_products_allow_listed_ids_and_reject_others() {
        let sha = "a".repeat(64);
        let entry = serde_json::json!({
            "version": "2.0.0",
            "package_type": "gui_patch",
            "sha256": &sha,
            "min_app_version": "1.0.0",
        });
        let make_manifest = |product: &str| Manifest {
            product: product.into(),
            version: "2.0.0".into(),
            package_type: "gui_patch".into(),
            sha256: sha.clone(),
            min_app_version: "1.0.0".into(),
        };

        for product in [
            "com.turingmirror.gptsovitsfabric",
            "com.mirafuwa.gptsovitsfabric",
            "com.mirafuwa.gpt-sovits-fabric",
        ] {
            let manifest = make_manifest(product);
            validate_manifest(&manifest, &entry, &ACCEPTED_PRODUCTS)
                .unwrap_or_else(|e| panic!("{product} should be accepted: {e}"));
        }

        for product in [
            "com.turingmirror.gpt-sovits-fabric",
            "com.turingmirror.rvcfabric",
            "rvc-fabric",
            "",
        ] {
            let manifest = make_manifest(product);
            assert!(
                validate_manifest(&manifest, &entry, &ACCEPTED_PRODUCTS).is_err(),
                "{product} should be rejected"
            );
        }
    }
    #[test]
    fn publisher_signature_binds_metadata_and_payload() {
        let f: Value = serde_json::from_str(include_str!("fixtures/signed-update.json")).unwrap();
        let entry = &f["entry"];
        let public = f["public_key"].as_str().unwrap();
        let fixture_products = ["com.turingmirror.gpt-sovits-fabric"];
        let manifest = verify_with_key(entry, public, &fixture_products).unwrap();
        require_newer(&manifest, "1.0.0", "1.0.0").unwrap();
        assert!(require_newer(&manifest, "2.0.0", "1.0.0").is_err());
        assert!(require_newer(&manifest, "1.0.0", "0.9.0").is_err());
        for field in [
            "product",
            "version",
            "package_type",
            "sha256",
            "min_app_version",
        ] {
            let mut changed = entry.clone();
            let mut body: Value =
                serde_json::from_str(changed["signed_manifest"].as_str().unwrap()).unwrap();
            body[field] = serde_json::json!("changed");
            changed["signed_manifest"] = serde_json::json!(body.to_string());
            assert!(
                verify_with_key(&changed, public, &fixture_products).is_err(),
                "{field}"
            );
        }
        for field in [
            "version",
            "package_type",
            "sha256",
            "min_app_version",
            "manifest_signature",
            "signature",
        ] {
            let mut changed = entry.clone();
            changed[field] = serde_json::json!("changed");
            assert!(
                verify_with_key(&changed, public, &fixture_products).is_err(),
                "{field}"
            );
        }
        let mut unsigned = entry.clone();
        unsigned.as_object_mut().unwrap().remove("signature");
        assert!(verify_with_key(&unsigned, public, &fixture_products).is_err());
        assert!(verify_with_key(entry, public, &ACCEPTED_PRODUCTS).is_err());
        assert!(verify(entry).is_err());
        let dir = crate::testutil::scratch("signed-update");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("patch.zip");
        std::fs::write(&path, b"signed-test-patch").unwrap();
        verify_file_with_key(&path, entry, public).unwrap();
        std::fs::write(&path, b"modified-test-patch").unwrap();
        assert!(verify_file_with_key(&path, entry, public).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
