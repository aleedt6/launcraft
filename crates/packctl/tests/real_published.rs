//! Verifies the live manifest published to GitHub Releases with the production key.
//!
//! Run with: `cargo test -p launcraft-packctl --test real_published -- --ignored --nocapture`

use launcraft_pack_format::{TrustedKey, verify_and_parse};

#[tokio::test]
#[ignore = "needs the live modpack release published on GitHub"]
async fn verifies_the_live_release_manifest() {
    let base = std::env::var("PACK_MANIFEST_URL").unwrap_or_else(|_| {
        "https://github.com/aleedt6/launcraft-pack/releases/latest/download".to_owned()
    });
    let http = reqwest::Client::builder()
        .user_agent("Launcraft-packctl-verify")
        .build()
        .expect("client");
    let manifest_bytes = http
        .get(format!("{base}/pack.json"))
        .send()
        .await
        .expect("manifest request")
        .error_for_status()
        .expect("manifest status")
        .bytes()
        .await
        .expect("manifest bytes");
    let signature = http
        .get(format!("{base}/pack.json.minisig"))
        .send()
        .await
        .expect("signature request")
        .error_for_status()
        .expect("signature status")
        .text()
        .await
        .expect("signature text");

    let key = TrustedKey::pack().expect("production public key");
    let manifest = verify_and_parse(&key, &manifest_bytes, &signature)
        .expect("live manifest must verify with the production key");

    println!(
        "live manifest: version {}, sequence {}, {} files, minimum launcher {}",
        manifest.version,
        manifest.sequence,
        manifest.files.len(),
        manifest.min_launcher
    );
    assert_eq!(manifest.minecraft, "1.21.1");
    assert_eq!(manifest.fabric_loader, "0.20.1");
    assert!(
        manifest
            .files
            .iter()
            .any(|file| file.path.starts_with("mods/")),
        "the live manifest must install at least one mod"
    );
    for file in &manifest.files {
        assert!(
            ["mods/", "resourcepacks/", "shaderpacks/"]
                .iter()
                .any(|prefix| file.path.starts_with(prefix)),
            "unexpected file in the live manifest: {}",
            file.path
        );
    }
}
