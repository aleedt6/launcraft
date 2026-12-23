mod support;

use launcraft_core::{Arch, CoreError, Os, Platform};
use serde_json::json;
use support::{ALPHA, FABRIC_PROFILE_ROUTE, VERSION_JSON_ROUTE, run_install, setup, test_options};

#[tokio::test]
async fn rejects_library_paths_that_escape_the_instance() {
    let env = setup().await;
    env.update_version_json(|version| {
        version["libraries"][0]["downloads"]["artifact"]["path"] = json!("../outside.jar");
    });

    let (result, _) = run_install(&env, test_options()).await;

    assert!(
        matches!(result, Err(CoreError::UnsafePath { .. })),
        "{result:?}"
    );
    assert!(!env.temp.path().join("outside.jar").exists());
    assert!(!env.runtime_dir().join("outside.jar").exists());
    assert!(!env.paths.libraries_dir().join("outside.jar").exists());
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
}

#[tokio::test]
async fn rejects_asset_objects_with_invalid_hashes() {
    let env = setup().await;
    env.update_asset_index(|index| {
        index["objects"]["minecraft/sounds/a.ogg"]["hash"] = json!("../../outside");
    });

    let (result, _) = run_install(&env, test_options()).await;

    assert!(
        matches!(result, Err(CoreError::InvalidSha1(_))),
        "{result:?}"
    );
    assert!(!env.runtime_dir().join("assets/objects").exists());
}

#[tokio::test]
async fn rejects_insecure_or_foreign_download_urls() {
    let env = setup().await;
    env.update_version_json(|version| {
        version["downloads"]["client"]["url"] = json!("http://evil.example/client.jar");
    });

    let (result, _) = run_install(&env, test_options()).await;

    assert!(
        matches!(result, Err(CoreError::InvalidUrl { .. })),
        "{result:?}"
    );
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
}

#[tokio::test]
async fn rejects_tampered_version_json() {
    let env = setup().await;
    env.server.route(VERSION_JSON_ROUTE, b"{}");

    let (result, _) = run_install(&env, test_options()).await;

    assert!(
        matches!(result, Err(CoreError::ChecksumMismatch { .. })),
        "{result:?}"
    );
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
}

#[tokio::test]
async fn rejects_fabric_profile_for_another_minecraft_version() {
    let env = setup().await;
    env.server.update_json(FABRIC_PROFILE_ROUTE, |profile| {
        profile["inheritsFrom"] = json!("1.20.1");
    });

    let (result, _) = run_install(&env, test_options()).await;

    assert!(
        matches!(result, Err(CoreError::FabricMismatch { .. })),
        "{result:?}"
    );
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
}

#[tokio::test]
async fn reports_unknown_minecraft_versions() {
    let mut env = setup().await;
    env.target.minecraft = "1.99".to_owned();

    let (result, _) = run_install(&env, test_options()).await;

    assert!(matches!(result, Err(CoreError::VersionNotFound(version)) if version == "1.99"));
}

#[tokio::test]
async fn reports_missing_java_runtime_for_the_platform() {
    let env = setup().await;
    let mut options = test_options();
    options.platform = Platform {
        os: Os::Windows,
        arch: Arch::X86_64,
    };

    let (result, _) = run_install(&env, options).await;

    assert!(
        matches!(result, Err(CoreError::UnsupportedJavaPlatform(_))),
        "{result:?}"
    );
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
}
