//! Launches the real installed game and waits for the main menu.
//!
//! Run with: `cargo test -p launcraft-core --test real_launch -- --ignored --nocapture`

use std::time::{Duration, Instant};

use launcraft_core::{InstalledGame, LaunchOptions, Paths, Session, launch};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real Minecraft window; needs the game installed by real_install"]
async fn reaches_the_main_menu_with_fabric() {
    let paths = Paths::user().expect("data directory");
    let record =
        std::fs::read(paths.install_record()).expect("install.json; run real_install first");
    let game: InstalledGame = serde_json::from_slice(&record).expect("install record");
    let session = Session::offline("Launcraft").expect("offline session");

    let mut running = launch(&paths, &game, &session, &LaunchOptions::default())
        .await
        .expect("launch game");
    println!("game log: {}", running.game_log().display());
    println!("launcher log: {}", running.launcher_log().display());

    let game_log = running.game_log().to_path_buf();
    let started = Instant::now();
    let mut ready = false;
    while started.elapsed() < Duration::from_secs(180) {
        let text = std::fs::read_to_string(&game_log).unwrap_or_default();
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
    if let Ok(text) = std::fs::read_to_string(&game_log) {
        for line in text
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            println!("{line}");
        }
    } else if let Ok(text) = std::fs::read_to_string(running.launcher_log()) {
        for line in text
            .lines()
            .rev()
            .take(30)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            println!("launcher: {line}");
        }
    }
    let _ = running.kill().await;
    let _ = running.wait().await;
    assert!(ready, "the main menu markers never appeared");
}
