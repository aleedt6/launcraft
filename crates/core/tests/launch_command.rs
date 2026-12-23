mod support;

use launcraft_core::{CoreError, LaunchSpec, Os, Paths, Session, prepare_launch};
use support::launch::{launch_env, launch_options, write_file};

fn offline_alex() -> Session {
    Session::offline("Alex").expect("valid offline session")
}

fn assert_common_arguments(spec: &LaunchSpec, paths: &Paths) {
    let runtime = paths.runtime_dir();
    let instance = paths.instance_dir();
    assert_eq!(spec.java, runtime.join("java/java-runtime-delta/bin/java"));
    assert_eq!(spec.max_memory_mb, 3072);
    assert_eq!(spec.args[0], "-Xmx3072M");
    assert_eq!(spec.working_dir, instance);
    assert_eq!(spec.game_log, instance.join("logs/latest.log"));
    assert_eq!(spec.launcher_log, runtime.join("logs/launcher.log"));
    assert!(
        spec.args.iter().all(|arg| !arg.contains("${")),
        "unresolved placeholder: {spec:?}"
    );
}

fn assert_jvm_arguments(spec: &LaunchSpec, paths: &Paths) {
    let runtime = paths.runtime_dir();
    let cp_index = spec.args.iter().position(|arg| arg == "-cp").expect("-cp");
    let expected_classpath = format!(
        "{}:{}:{}",
        paths
            .libraries_dir()
            .join("com/example/alpha/1.0/alpha-1.0.jar")
            .display(),
        paths
            .libraries_dir()
            .join("org/ow2/asm/asm/9.10.1/asm-9.10.1.jar")
            .display(),
        runtime.join("versions/1.21.1/1.21.1.jar").display()
    );
    assert_eq!(spec.args[cp_index + 1], expected_classpath);
    assert!(spec.args.contains(&format!(
        "-Djava.library.path={}",
        runtime.join("natives").display()
    )));
    assert!(
        spec.args.contains(
            &("-Djna.tmpdir=".to_owned() + runtime.join("natives").to_str().expect("utf8"))
        )
    );
    assert!(
        spec.args
            .contains(&"-Dminecraft.launcher.brand=Launcraft".to_owned())
    );
    assert!(spec.args.contains(&format!(
        "-Dminecraft.launcher.version={}",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(!spec.args.contains(&"-XstartOnFirstThread".to_owned()));
    assert!(
        !spec
            .args
            .iter()
            .any(|arg| arg.starts_with("-XX:HeapDumpPath"))
    );
    assert!(!spec.args.contains(&"-Xss1M".to_owned()));
    assert!(
        spec.args
            .contains(&"-DFabricMcEmu= net.minecraft.client.main.Main ".to_owned())
    );
}

fn assert_game_arguments(spec: &LaunchSpec, paths: &Paths, session: &Session) {
    let runtime = paths.runtime_dir();
    let instance = paths.instance_dir();
    let log_arg = format!(
        "-Dlog4j.configurationFile={}",
        runtime.join("logging/client-1.12.xml").display()
    );
    let log_index = spec
        .args
        .iter()
        .position(|arg| arg == &log_arg)
        .expect("logging argument");
    assert_eq!(
        spec.args[log_index + 1],
        "net.fabricmc.loader.impl.launch.knot.KnotClient"
    );
    let expected_tail: Vec<String> = vec![
        "--username",
        "Alex",
        "--version",
        "fabric-loader-0.20.1-1.21.1",
        "--gameDir",
        instance.to_str().expect("utf8"),
        "--assetsDir",
        runtime.join("assets").to_str().expect("utf8"),
        "--assetIndex",
        "17",
        "--uuid",
        &session.uuid.simple().to_string(),
        "--accessToken",
        "0",
        "--clientId",
        "",
        "--xuid",
        "",
        "--userType",
        "legacy",
        "--versionType",
        "release",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(&spec.args[log_index + 2..], expected_tail.as_slice());
    assert!(
        spec.args
            .iter()
            .any(|arg| arg.contains("Datos con espacios y ñandú"))
    );
}

#[test]
fn builds_the_fabric_command_with_vanilla_arguments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = launch_env(&temp, "Datos con espacios y ñandú");
    let session = offline_alex();
    let spec = prepare_launch(&paths, &game, &session, &launch_options(Os::Linux, 8192))
        .expect("launch spec");

    assert_common_arguments(&spec, &paths);
    assert_jvm_arguments(&spec, &paths);
    assert_game_arguments(&spec, &paths, &session);
}

#[test]
fn uses_semicolons_on_windows_and_skips_linux_only_arguments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = launch_env(&temp, "plain");
    let session = offline_alex();
    let options = launch_options(Os::Windows, 16_384);

    let spec = prepare_launch(&paths, &game, &session, &options).expect("launch spec");

    assert_eq!(spec.max_memory_mb, 4096);
    let cp_index = spec.args.iter().position(|arg| arg == "-cp").expect("-cp");
    assert_eq!(spec.args[cp_index + 1].split(';').count(), 3);
    assert!(
        spec.args
            .contains(&"-XX:HeapDumpPath=crash.heapdump".to_owned())
    );
    assert!(!spec.args.contains(&"-Xss1M".to_owned()));
}

#[test]
fn respects_the_heap_size_from_settings() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = launch_env(&temp, "settings");
    write_file(&paths.settings_file(), b"[memory]\nmax_mb = 6144\n");

    let spec = prepare_launch(
        &paths,
        &game,
        &offline_alex(),
        &launch_options(Os::Linux, 16_384),
    )
    .expect("launch spec");

    assert_eq!(spec.max_memory_mb, 6144);
    assert_eq!(spec.args[0], "-Xmx6144M");

    write_file(&paths.settings_file(), b"[memory]\nmax_mb = 99999\n");
    assert!(matches!(
        prepare_launch(
            &paths,
            &game,
            &offline_alex(),
            &launch_options(Os::Linux, 16_384)
        ),
        Err(CoreError::InvalidMemory {
            requested_mb: 99999,
            ..
        })
    ));

    write_file(&paths.settings_file(), b"[memory\nmax_mb = nope\n");
    assert!(matches!(
        prepare_launch(
            &paths,
            &game,
            &offline_alex(),
            &launch_options(Os::Linux, 16_384)
        ),
        Err(CoreError::Settings { .. })
    ));
}

#[test]
fn rejects_unknown_placeholders() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = launch_env(&temp, "unknown");
    let version_path = paths.runtime_dir().join(&game.version_json);
    let mut version: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&version_path).expect("read")).expect("json");
    let game_args = version["arguments"]["game"]
        .as_array_mut()
        .expect("game args");
    game_args.push(serde_json::json!("--mystery"));
    game_args.push(serde_json::json!("${mystery}"));
    write_file(&version_path, &serde_json::to_vec(&version).expect("json"));

    let error = prepare_launch(
        &paths,
        &game,
        &offline_alex(),
        &launch_options(Os::Linux, 8192),
    )
    .expect_err("unknown placeholder");

    assert!(matches!(error, CoreError::UnknownPlaceholder { ref name } if name == "mystery"));
}
