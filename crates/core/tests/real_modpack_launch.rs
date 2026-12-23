//! Syncs the live modpack into the user data directory and launches it to the main menu.
//!
//! Run with: `cargo test -p launcraft-core --test real_modpack_launch -- --ignored --nocapture`

use std::time::{Duration, Instant};

use launcraft_core::{
    InstalledGame, LaunchOptions, Paths, Session, SyncOptions, TrustedKey, launch, sync_modpack,
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads the live modpack into the user data directory and opens Minecraft with it"]
async fn launches_the_real_modpack_to_the_main_menu() {
    let paths = Paths::user().expect("data directory");
    let key = TrustedKey::pack().expect("production public key");
    let report = sync_modpack(&paths, &key, &SyncOptions::default())
        .await
        .expect("sync the live modpack");
    println!("sync: {:?}", report.status);
    for warning in &report.warnings {
        println!("warning: {warning}");
    }

    let record =
        std::fs::read(paths.install_record()).expect("install.json; run real_install first");
    let game: InstalledGame = serde_json::from_slice(&record).expect("install record");
    let session = Session::offline("Launcraft").expect("offline session");
    let _ = std::fs::remove_file(paths.game_log());
    let _ = std::fs::remove_file(paths.launcher_log());
    let mut running = launch(&paths, &game, &session, &LaunchOptions::default())
        .await
        .expect("launch game");
    let game_log = running.game_log().to_path_buf();
    let started = Instant::now();
    let mut ready = false;
    let mut mods_line = String::new();
    while started.elapsed() < Duration::from_secs(240) {
        let text = std::fs::read_to_string(&game_log).unwrap_or_default();
        if mods_line.is_empty() {
            mods_line = text
                .lines()
                .find(|line| line.contains("Loading ") && line.contains(" mods:"))
                .unwrap_or_default()
                .to_owned();
        }
        if text.contains("Sound engine started") && text.contains("Reloading ResourceManager") {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!(
        "main menu ready: {ready} after {:.1}s",
        started.elapsed().as_secs_f64()
    );
    println!("mods: {mods_line}");
    if !ready {
        if let Ok(text) = std::fs::read_to_string(&game_log) {
            for line in text
                .lines()
                .rev()
                .take(40)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                println!("game: {line}");
            }
        }
        if let Ok(text) = std::fs::read_to_string(running.launcher_log()) {
            for line in text
                .lines()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                println!("launcher: {line}");
            }
        }
    }
    let _ = running.kill().await;
    let _ = running.wait().await;
    assert!(ready, "the main menu markers never appeared");
}
