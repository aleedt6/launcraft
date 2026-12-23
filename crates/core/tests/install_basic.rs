mod support;

use std::sync::Arc;

use launcraft_core::{CoreError, InstalledGame, Stage};
use support::{
    ALPHA, ASM_FABRIC, ASM_VANILLA, CLIENT, FABRIC_LOADER, INTERMEDIARY, LOG, TestEnv, WINONLY,
    run_install, setup, test_options,
};

#[tokio::test]
async fn installs_java_libraries_assets_client_and_logging() {
    let env = setup().await;

    let (result, events) = run_install(&env, test_options()).await;
    let game = result.expect("install succeeds");

    env.assert_installed();
    assert_eq!(game.fabric_id, "fabric-loader-0.20.1-1.21.1");
    assert_eq!(
        game.main_class,
        "net.fabricmc.loader.impl.launch.knot.KnotClient"
    );
    assert_eq!(game.java_version, "21.0.13.1-1");
    assert_eq!(game.java_executable, "java/java-runtime-delta/bin/java");
    assert_eq!(game.version_json, "versions/1.21.1/1.21.1.json");
    assert_eq!(
        game.fabric_profile,
        "versions/fabric-loader-0.20.1-1.21.1/fabric-loader-0.20.1-1.21.1.json"
    );
    assert_eq!(game.client_jar, "versions/1.21.1/1.21.1.jar");
    assert_eq!(game.asset_index, "assets/indexes/17.json");
    assert_eq!(
        game.logging_config.as_deref(),
        Some("logging/client-1.12.xml")
    );

    let library_paths: Vec<&str> = game
        .libraries
        .iter()
        .map(|library| library.path.as_str())
        .collect();
    assert_eq!(game.libraries.len(), 5);
    assert!(library_paths.contains(&"net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar"));
    assert!(library_paths.contains(&"net/fabricmc/intermediary/1.21.1/intermediary-1.21.1.jar"));
    assert!(library_paths.contains(&"org/ow2/asm/asm/9.10.1/asm-9.10.1.jar"));
    assert!(!library_paths.iter().any(|path| path.contains("9.6")));

    let runtime = env.runtime_dir();
    assert!(runtime.join("versions/1.21.1/1.21.1.json").is_file());
    assert!(runtime.join(&game.fabric_profile).is_file());
    assert!(runtime.join("assets/indexes/17.json").is_file());
    let record: InstalledGame =
        serde_json::from_slice(&std::fs::read(env.paths.install_record()).expect("record"))
            .expect("valid record");
    assert_eq!(record, game);

    for stage in Stage::ALL {
        let last = events
            .iter()
            .rev()
            .find(|event| event.stage == stage)
            .expect("stage reported");
        assert_eq!(last.completed_files, last.total_files, "{stage:?}");
        assert!(
            last.total_files > 0,
            "{stage:?} should download on first run"
        );
    }

    assert_eq!(
        env.server
            .count(&format!("{}.sha1", env.route(FABRIC_LOADER))),
        1
    );
    assert_eq!(
        env.server
            .count(&format!("{}.sha1", env.route(INTERMEDIARY))),
        1
    );
    assert_eq!(env.server.count(env.route(WINONLY)), 0);
    assert_eq!(env.server.count(env.route(ASM_VANILLA)), 0);
    assert_eq!(env.server.count(env.route(ASM_FABRIC)), 1);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use support::JAVA_BIN;

        let link = runtime.join("java/java-runtime-delta/lib/alias");
        assert_eq!(
            std::fs::read_link(&link).expect("symlink"),
            std::path::Path::new("../bin/java")
        );
        let mode = std::fs::metadata(env.dest(JAVA_BIN))
            .expect("metadata")
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "java binary must be executable");
    }
}

#[tokio::test]
async fn second_run_downloads_nothing() {
    let env = setup().await;
    run_install(&env, test_options())
        .await
        .0
        .expect("first install");
    env.server.clear_log();

    let (second, events) = run_install(&env, test_options()).await;
    second.expect("second install");
    env.assert_installed();

    let install_routes: Vec<&str> = TestEnv::installed_keys()
        .iter()
        .map(|key| env.route(key))
        .collect();
    for (path, _) in env.server.requests() {
        assert!(
            !install_routes.contains(&path.as_str()),
            "unexpected artifact request: {path}"
        );
    }
    assert!(
        events.iter().all(|event| event.total_files == 0),
        "nothing should be pending: {events:?}"
    );
}

#[tokio::test]
async fn fails_before_downloading_when_disk_space_is_low() {
    let env = setup().await;
    let mut options = test_options();
    options.space_probe = Arc::new(|_| Ok(1024));

    let (result, _) = run_install(&env, options).await;

    match result {
        Err(CoreError::NotEnoughDiskSpace {
            needed,
            available: 1024,
        }) => assert!(needed > 1024),
        other => panic!("unexpected result: {other:?}"),
    }
    for key in TestEnv::installed_keys() {
        assert_eq!(env.server.count(env.route(key)), 0, "{key} was downloaded");
    }
    assert_eq!(env.server.count(env.route(CLIENT)), 0);
    assert_eq!(env.server.count(env.route(ALPHA)), 0);
    assert_eq!(env.server.count(env.route(LOG)), 0);
}
