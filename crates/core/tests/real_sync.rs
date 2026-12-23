//! Syncs the live signed modpack from GitHub Releases and verifies every mod on disk.
//!
//! Run with: `cargo test -p launcraft-core --test real_sync -- --ignored --nocapture`

use std::io::Read as _;
use std::time::Instant;

use launcraft_core::{InstalledState, Paths, SyncOptions, SyncStatus, TrustedKey, sync_modpack};
use sha2::{Digest, Sha512};

fn sha512_file(path: &std::path::Path) -> String {
    let mut file = std::fs::File::open(path).expect("open installed file");
    let mut hasher = Sha512::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).expect("read installed file");
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads the 62 mods of the live modpack from GitHub and Modrinth"]
async fn syncs_the_live_modpack_and_keeps_it_up_to_date() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    let key = TrustedKey::pack().expect("production public key");
    let options = SyncOptions::default();

    let started = Instant::now();
    let first = sync_modpack(&paths, &key, &options)
        .await
        .expect("first sync");
    println!(
        "first sync: {:?} in {:.1}s",
        first.status,
        started.elapsed().as_secs_f64()
    );
    let SyncStatus::Updated {
        from,
        to,
        added,
        updated,
        removed,
    } = first.status
    else {
        panic!("expected an update, got {:?}", first.status);
    };
    assert_eq!(from, None);
    assert_eq!(to, 1);
    assert_eq!((added, updated, removed), (62, 0, 0));
    for warning in &first.warnings {
        println!("warning: {warning}");
    }

    let state = InstalledState::load(&paths)
        .expect("load state")
        .expect("installed state");
    assert_eq!(state.sequence, 1);
    assert_eq!(state.files.len(), 62);
    let mut total_bytes = 0u64;
    for file in &state.files {
        let path = paths.instance_dir().join(&file.path);
        let metadata = std::fs::metadata(&path)
            .unwrap_or_else(|_| panic!("missing installed file {}", file.path));
        assert_eq!(metadata.len(), file.size, "size of {}", file.path);
        assert_eq!(sha512_file(&path), file.sha512, "hash of {}", file.path);
        total_bytes += file.size;
    }
    println!(
        "verified {} mod files ({} MiB) on disk",
        state.files.len(),
        total_bytes / (1024 * 1024)
    );
    assert!(!paths.staging_dir().exists());
    assert!(!paths.sync_journal().exists());

    let second = sync_modpack(&paths, &key, &options)
        .await
        .expect("second sync");
    println!("second sync: {:?}", second.status);
    assert_eq!(second.status, SyncStatus::UpToDate { sequence: 1 });
}
