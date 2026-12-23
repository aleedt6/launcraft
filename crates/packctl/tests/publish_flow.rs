mod support;

use std::fs;
use std::path::PathBuf;

use launcraft_pack_format::{TrustedKey, verify_and_parse};
use launcraft_packctl::{GitHubClient, PackConfig, PackLock, PackctlError, add_mod, publish};
use serde_json::{Value, json};
use support::fixture::{FakeModrinth, fake_github, fake_modrinth, sample_config};
use support::{FakeServer, LoggedRequest};

async fn pack_with_moda(
    temp: &tempfile::TempDir,
    env: &FakeModrinth,
) -> (PathBuf, PackConfig, PackLock) {
    let dir = temp.path().join("pack");
    let mut config = sample_config();
    config.save(&dir).expect("save");
    add_mod(&env.client, &dir, &mut config, "moda@1.0.0")
        .await
        .expect("add");
    let lock = PackLock::load(&dir).expect("lock");
    (dir, config, lock)
}

fn keypair(temp: &tempfile::TempDir) -> (String, PathBuf) {
    let keypair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
        .expect("generate key");
    let public = keypair.pk.to_base64();
    let secret = keypair.sk.to_box(None).expect("secret box").to_string();
    let path = temp.path().join("pack-signing.key");
    fs::write(&path, secret).expect("write key");
    (public, path)
}

fn upload<'a>(requests: &'a [LoggedRequest], name: &str) -> &'a LoggedRequest {
    requests
        .iter()
        .find(|request| request.target.contains(&format!("name={name}")))
        .unwrap_or_else(|| panic!("missing upload {name}"))
}

#[tokio::test]
async fn signs_publishes_and_bumps_the_sequence() {
    let env = fake_modrinth().await;
    let server = FakeServer::start().await;
    let github = fake_github(&server, "test/pack");
    let temp = tempfile::tempdir().expect("tempdir");
    let (dir, mut config, lock) = pack_with_moda(&temp, &env).await;
    let (public_key, key_path) = keypair(&temp);

    let outcome = publish(
        &mut config,
        &lock,
        &dir,
        "1.0.0",
        "test/pack",
        &key_path,
        &github,
    )
    .await
    .expect("publish");

    assert_eq!(outcome.tag, "v1.0.0");
    assert_eq!(outcome.sequence, 1);
    assert_eq!(outcome.assets, ["pack.json", "pack.json.minisig"]);
    assert_eq!(config.pack.sequence, 2);
    assert_eq!(PackConfig::load(&dir).expect("reload").pack.sequence, 2);

    let creates = server.requests_to("POST", "/repos/test/pack/releases");
    assert_eq!(creates.len(), 1);
    let created_body: Value = serde_json::from_slice(&creates[0].body).expect("json");
    assert_eq!(created_body["tag_name"], "v1.0.0");
    assert_eq!(created_body["draft"], true);

    let uploads = server.requests_to("POST", "/uploads/repos/test/pack/releases/77/assets");
    assert_eq!(uploads.len(), 2);
    let patches = server.requests_to("PATCH", "/repos/test/pack/releases/77");
    assert_eq!(patches.len(), 1);
    let patched_body: Value = serde_json::from_slice(&patches[0].body).expect("json");
    assert_eq!(patched_body["draft"], false);
    assert!(
        server
            .requests_to("DELETE", "/repos/test/pack/releases/77")
            .is_empty()
    );

    let manifest_bytes = upload(&uploads, "pack.json").body.clone();
    let signature = upload(&uploads, "pack.json.minisig").body_text();
    let key = TrustedKey::from_base64(&public_key).expect("trusted key");
    let manifest = verify_and_parse(&key, &manifest_bytes, &signature).expect("signature verifies");
    assert_eq!(manifest.sequence, 1);
    assert_eq!(manifest.version.to_string(), "1.0.0");
    assert_eq!(manifest.minecraft, "1.21.1");
    assert_eq!(manifest.fabric_loader, "0.20.1");
    assert_eq!(manifest.min_launcher.to_string(), "1.0.0");
    assert_eq!(manifest.files.len(), 3);
    assert!(
        manifest
            .files
            .iter()
            .all(|file| file.path.starts_with("mods/"))
    );
}

#[tokio::test]
async fn uploads_local_jars_and_links_them_to_the_release() {
    let env = fake_modrinth().await;
    let server = FakeServer::start().await;
    let github = fake_github(&server, "test/pack");
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("pack");
    let mut config = sample_config();
    config.save(&dir).expect("save");
    let source = temp.path().join("mi-mod.jar");
    fs::write(&source, b"local-mod-bytes").expect("write jar");
    add_mod(
        &env.client,
        &dir,
        &mut config,
        source.to_str().expect("utf8"),
    )
    .await
    .expect("add local");
    let lock = PackLock::load(&dir).expect("lock");
    let (_, key_path) = keypair(&temp);

    let outcome = publish(
        &mut config,
        &lock,
        &dir,
        "1.0.0",
        "test/pack",
        &key_path,
        &github,
    )
    .await
    .expect("publish");

    assert_eq!(
        outcome.assets,
        ["pack.json", "pack.json.minisig", "mi-mod.jar"]
    );
    let uploads = server.requests_to("POST", "/uploads/repos/test/pack/releases/77/assets");
    assert_eq!(uploads.len(), 3);
    assert_eq!(upload(&uploads, "mi-mod.jar").body, b"local-mod-bytes");
    let manifest_bytes = upload(&uploads, "pack.json").body.clone();
    let manifest: launcraft_pack_format::Manifest =
        serde_json::from_slice(&manifest_bytes).expect("manifest json");
    let file = &manifest.files[0];
    assert_eq!(file.path, "mods/mi-mod.jar");
    assert_eq!(
        file.url,
        "https://github.com/test/pack/releases/download/v1.0.0/mi-mod.jar"
    );
    assert_eq!(file.sha512, launcraft_packctl::hashes(b"local-mod-bytes").1);
}

async fn failing_publish(
    server: &FakeServer,
    github: &GitHubClient,
    setup: impl FnOnce(&FakeServer),
) -> Result<(), PackctlError> {
    let env = fake_modrinth().await;
    setup(server);
    let temp = tempfile::tempdir().expect("tempdir");
    let (dir, mut config, lock) = pack_with_moda(&temp, &env).await;
    let (_, key_path) = keypair(&temp);
    publish(
        &mut config,
        &lock,
        &dir,
        "1.0.0",
        "test/pack",
        &key_path,
        github,
    )
    .await
    .map(|_| ())
}

#[tokio::test]
async fn reports_an_existing_release_without_uploading() {
    let server = FakeServer::start().await;
    let github = fake_github(&server, "test/pack");
    let error = failing_publish(&server, &github, |server| {
        server.route_status_json(
            "POST",
            "/repos/test/pack/releases",
            422,
            &json!({"message": "Validation Failed", "errors": [{"resource": "Release", "code": "already_exists"}]}),
        );
    })
    .await
    .expect_err("existing release must fail");
    assert!(
        matches!(&error, PackctlError::ReleaseExists { tag } if tag == "v1.0.0"),
        "{error}"
    );
    assert!(
        server
            .requests_to("POST", "/uploads/repos/test/pack/releases/77/assets")
            .is_empty()
    );
    assert!(
        server
            .requests_to("DELETE", "/repos/test/pack/releases/77")
            .is_empty()
    );
}

#[tokio::test]
async fn deletes_the_draft_when_an_upload_fails() {
    let server = FakeServer::start().await;
    let github = fake_github(&server, "test/pack");
    let error = failing_publish(&server, &github, |server| {
        server.route_status_json(
            "POST",
            "/uploads/repos/test/pack/releases/77/assets",
            500,
            &json!({"message": "boom"}),
        );
    })
    .await
    .expect_err("upload failure must fail");
    assert!(
        matches!(error, PackctlError::Service { status: 500, .. }),
        "{error}"
    );
    assert_eq!(
        server
            .requests_to("DELETE", "/repos/test/pack/releases/77")
            .len(),
        1
    );
    assert!(
        server
            .requests_to("PATCH", "/repos/test/pack/releases/77")
            .is_empty()
    );
}

#[tokio::test]
async fn rejects_invalid_versions_and_unchecked_packs_before_contacting_github() {
    let env = fake_modrinth().await;
    let server = FakeServer::start().await;
    let github = fake_github(&server, "test/pack");
    let temp = tempfile::tempdir().expect("tempdir");
    let (dir, mut config, lock) = pack_with_moda(&temp, &env).await;
    let (_, key_path) = keypair(&temp);

    let invalid = publish(
        &mut config,
        &lock,
        &dir,
        "1.0",
        "test/pack",
        &key_path,
        &github,
    )
    .await
    .expect_err("bad version");
    assert!(matches!(invalid, PackctlError::InvalidVersion(_, _)));

    let mut broken = config.clone();
    broken.mods.clear();
    let unchecked = publish(
        &mut broken,
        &lock,
        &dir,
        "1.0.0",
        "test/pack",
        &key_path,
        &github,
    )
    .await
    .expect_err("broken pack");
    assert!(matches!(unchecked, PackctlError::CheckFailed(_)));

    let missing_repo = publish(&mut config, &lock, &dir, "1.0.0", "  ", &key_path, &github)
        .await
        .expect_err("missing repo");
    assert!(matches!(missing_repo, PackctlError::InvalidConfig(_)));

    assert!(server.requests().is_empty());
    assert_eq!(config.pack.sequence, 1);
}
