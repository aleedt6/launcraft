//! End-to-end check against the real Mojang, Fabric and Java servers.
//!
//! Run with: cargo test -p launcraft-core --test real_install -- --ignored --nocapture

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use launcraft_core::{Endpoints, GameTarget, InstallOptions, Installer, Paths};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads about 1 GB from Mojang, Fabric and Java servers"]
async fn installs_real_minecraft_fabric_and_java() {
    let paths = std::env::var_os("LAUNCRAFT_DATA_DIR")
        .map(Paths::new)
        .unwrap_or_else(|| Paths::user().expect("user data directory"));
    println!("data dir: {}", paths.data_dir().display());
    let installer = Installer::new(
        paths.clone(),
        Endpoints::default(),
        InstallOptions::default(),
    )
    .expect("installer");

    let started = Instant::now();
    let game = installer
        .install(&GameTarget::default(), &|progress| {
            if progress.completed_files == 0 || progress.completed_files == progress.total_files {
                println!(
                    "{:?}: {}/{} files, {}/{} bytes",
                    progress.stage,
                    progress.completed_files,
                    progress.total_files,
                    progress.completed_bytes,
                    progress.total_bytes
                );
            }
        })
        .await
        .expect("real install succeeds");
    println!(
        "first install: {:.1}s, {} libraries, Java {}",
        started.elapsed().as_secs_f64(),
        game.libraries.len(),
        game.java_version
    );

    let second_started = Instant::now();
    let second_pending = AtomicUsize::new(0);
    let second = installer
        .install(&GameTarget::default(), &|progress| {
            second_pending.fetch_add(progress.total_files, Ordering::Relaxed);
        })
        .await
        .expect("second install succeeds");
    println!(
        "second install: {:.2}s, pending files: {}",
        second_started.elapsed().as_secs_f64(),
        second_pending.load(Ordering::Relaxed)
    );
    assert_eq!(second, game);
    assert_eq!(
        second_pending.load(Ordering::Relaxed),
        0,
        "second run must not download anything"
    );

    let java = paths.runtime_dir().join(&game.java_executable);
    let output = std::process::Command::new(&java)
        .arg("-version")
        .output()
        .expect("run installed java");
    assert!(output.status.success(), "java -version failed");
    println!(
        "{}",
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or_default()
    );
}
