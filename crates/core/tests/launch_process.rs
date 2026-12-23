#![cfg(unix)]
mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use launcraft_core::{CoreError, Os, Paths, RunningGame, Session, launch};
use support::launch::{launch_options, write_launch_runtime};

fn install_fake_java(
    temp: &tempfile::TempDir,
    script: &str,
) -> (Paths, launcraft_core::InstalledGame) {
    let paths = Paths::new(temp.path().join("data"));
    let game = write_launch_runtime(&paths);
    let java = paths.runtime_dir().join(&game.java_executable);
    if let Some(parent) = java.parent() {
        fs::create_dir_all(parent).expect("java dir");
    }
    fs::write(&java, format!("#!/bin/sh\n{script}\n")).expect("write script");
    fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).expect("chmod");
    (paths, game)
}

fn session() -> Session {
    Session::offline("Alex").expect("session")
}

#[tokio::test]
async fn reports_a_crash_with_both_log_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = install_fake_java(&temp, "echo \"fake-java $*\"; exit 7");

    let running = launch(&paths, &game, &session(), &launch_options(Os::Linux, 8192))
        .await
        .expect("spawn");
    let error = running.wait().await.expect_err("exit code 7 is a crash");

    match error {
        CoreError::GameCrashed {
            code: Some(7),
            game_log,
            launcher_log,
        } => {
            assert_eq!(game_log, paths.game_log());
            assert_eq!(launcher_log, paths.launcher_log());
        }
        other => panic!("unexpected error: {other}"),
    }
    let output = fs::read_to_string(paths.launcher_log()).expect("launcher log");
    assert!(output.contains("fake-java"), "{output}");
    assert!(output.contains("-Xmx3072M"), "{output}");
    assert!(
        output.contains("-DFabricMcEmu= net.minecraft.client.main.Main "),
        "{output}"
    );
    assert!(!paths.instance_lock().exists());
}

#[tokio::test]
async fn a_zero_exit_is_not_a_crash() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = install_fake_java(&temp, "echo bye; exit 0");

    let running = launch(&paths, &game, &session(), &launch_options(Os::Linux, 8192))
        .await
        .expect("spawn");
    running.wait().await.expect("clean exit");
    assert!(!paths.instance_lock().exists());
}

#[tokio::test]
async fn blocks_a_second_launch_while_the_game_runs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (paths, game) = install_fake_java(&temp, "echo sleeping; sleep 10");

    let mut first: RunningGame =
        launch(&paths, &game, &session(), &launch_options(Os::Linux, 8192))
            .await
            .expect("first launch");
    let error = launch(&paths, &game, &session(), &launch_options(Os::Linux, 8192))
        .await
        .err()
        .expect("second launch must be blocked");
    assert!(
        matches!(error, CoreError::AlreadyRunning { pid: Some(_) }),
        "{error}"
    );

    first.kill().await.expect("kill");
    assert!(matches!(
        first.wait().await,
        Err(CoreError::GameCrashed { .. })
    ));
    assert!(!paths.instance_lock().exists());

    let mut third = launch(&paths, &game, &session(), &launch_options(Os::Linux, 8192))
        .await
        .expect("launch after the lock was released");
    third.kill().await.expect("kill third");
    drop(third);
}
