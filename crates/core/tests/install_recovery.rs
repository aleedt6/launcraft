mod support;

use launcraft_core::{CoreError, Stage};
use support::{
    ALPHA, ASSET_A, ASSET_B, Action, CLIENT, FABRIC_LOADER, JAVA_BIN, LOG, part_file, run_install,
    setup, test_options,
};

#[tokio::test]
async fn resumes_interrupted_download_after_a_network_cut() {
    let env = setup().await;
    let mut options = test_options();
    options.max_attempts = 1;
    env.server
        .push_actions(env.route(CLIENT), [Action::DropAfter(60_000)]);

    let (first, _) = run_install(&env, options.clone()).await;
    let error = first.expect_err("first run must fail");
    assert!(matches!(error, CoreError::DownloadFailed { .. }), "{error}");

    let dest = env.dest(CLIENT);
    assert!(
        !dest.exists(),
        "incomplete client jar must not be installed"
    );
    let part = part_file(dest);
    let partial = std::fs::metadata(&part).expect("partial file").len();
    let full_length = env.bytes(CLIENT).len() as u64;
    assert!(
        partial > 0 && partial < full_length,
        "expected a partial file between 1 and {full_length} bytes, got {partial}"
    );

    env.server.clear_log();
    let (second, _) = run_install(&env, options).await;
    second.expect("second run completes the installation");
    env.assert_installed();
    let ranges = env.server.ranges(env.route(CLIENT));
    assert_eq!(ranges.len(), 1, "expected one resumed request: {ranges:?}");
    let range = ranges[0].as_deref().expect("range header");
    let start: u64 = range
        .strip_prefix("bytes=")
        .and_then(|value| value.strip_suffix('-'))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("invalid range header {range:?}"));
    assert!(
        start >= partial && start <= 60_000,
        "resumed from {start}, partial file had {partial} bytes when checked"
    );
}

#[tokio::test]
async fn repairs_damaged_files_and_skips_intact_ones() {
    let env = setup().await;
    run_install(&env, test_options()).await.0.expect("install");

    std::fs::write(env.dest(CLIENT), vec![0u8; env.bytes(CLIENT).len()]).expect("corrupt");
    std::fs::write(env.dest(ALPHA), b"broken").expect("corrupt");
    std::fs::write(env.dest(ASSET_A), vec![7u8; env.bytes(ASSET_A).len()]).expect("corrupt");
    env.server.clear_log();

    let (second, events) = run_install(&env, test_options()).await;
    second.expect("repair succeeds");
    env.assert_installed();

    assert_eq!(env.server.count(env.route(CLIENT)), 1);
    assert_eq!(env.server.count(env.route(ALPHA)), 1);
    assert_eq!(env.server.count(env.route(ASSET_A)), 1);
    assert_eq!(env.server.count(env.route(ASSET_B)), 0);
    assert_eq!(env.server.count(env.route(JAVA_BIN)), 0);
    assert_eq!(env.server.count(env.route(FABRIC_LOADER)), 0);
    assert_eq!(env.server.count(env.route(LOG)), 0);

    let pending = |stage: Stage| {
        events
            .iter()
            .rev()
            .find(|event| event.stage == stage)
            .expect("stage reported")
            .total_files
    };
    assert_eq!(pending(Stage::Libraries), 1);
    assert_eq!(pending(Stage::Assets), 1);
    assert_eq!(pending(Stage::Client), 1);
    assert_eq!(pending(Stage::Java), 0);
    assert_eq!(pending(Stage::Logging), 0);
}

#[tokio::test]
async fn retries_transient_server_errors() {
    let env = setup().await;
    let mut options = test_options();
    options.max_attempts = 3;
    env.server
        .push_actions(env.route(ALPHA), [Action::Status(503), Action::Status(503)]);

    let (result, _) = run_install(&env, options).await;

    result.expect("retry succeeds");
    env.assert_installed();
    assert_eq!(env.server.count(env.route(ALPHA)), 3);
}

#[tokio::test]
async fn does_not_retry_client_errors() {
    let env = setup().await;
    env.server
        .push_actions(env.route(ALPHA), [Action::Status(404)]);

    let (result, _) = run_install(&env, test_options()).await;

    match result {
        Err(CoreError::DownloadFailed { attempts: 1, .. }) => {}
        other => panic!("unexpected result: {other:?}"),
    }
    assert_eq!(env.server.count(env.route(ALPHA)), 1);
}

#[tokio::test]
async fn gives_up_after_persistent_hash_mismatch() {
    let env = setup().await;
    let mut options = test_options();
    options.max_attempts = 2;
    let route = env.route(LOG).to_owned();
    let mut wrong = env.bytes(LOG).to_vec();
    wrong[0] ^= 0xff;
    env.server.route(&route, wrong);

    let (result, _) = run_install(&env, options).await;

    match result {
        Err(CoreError::DownloadFailed {
            attempts, reason, ..
        }) => {
            assert_eq!(attempts, 2);
            assert!(reason.contains("SHA-1"), "{reason}");
        }
        other => panic!("unexpected result: {other:?}"),
    }
    assert!(!env.dest(LOG).exists());
    assert!(!part_file(env.dest(LOG)).exists());
    assert_eq!(env.server.count(&route), 2);
}
