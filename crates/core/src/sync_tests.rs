use std::collections::HashMap;
use std::io::{Cursor, Write as _};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use launcraft_pack_format::{FilePolicy, Manifest, ManifestFile, TrustedKey};
use semver::Version;
use sha2::{Digest, Sha512};

use crate::download::AttemptFailure;
use crate::error::CoreError;
use crate::fetch::hex;
use crate::paths::Paths;
use crate::sync::{SyncOptions, SyncReport, SyncStatus, sync_modpack_with};
use crate::sync_download::SyncFetch;
use crate::sync_state::InstalledState;

mod crash;

pub(crate) const MANIFEST_URL: &str =
    "https://github.com/test/pack/releases/latest/download/pack.json";
const MINECRAFT: &str = "1.21.1";
const FABRIC: &str = "0.20.1";

#[derive(Default)]
struct FakeState {
    routes: HashMap<String, Vec<u8>>,
    offline: bool,
    failing_downloads: HashMap<String, bool>,
    file_fetches: HashMap<String, usize>,
}

pub(crate) struct FakeFetch {
    state: Mutex<FakeState>,
}

impl FakeFetch {
    fn new() -> Self {
        Self {
            state: Mutex::new(FakeState::default()),
        }
    }

    pub(crate) fn route(&self, url: &str, body: &[u8]) {
        self.state
            .lock()
            .expect("state")
            .routes
            .insert(url.to_owned(), body.to_vec());
    }

    pub(crate) fn set_offline(&self, offline: bool) {
        self.state.lock().expect("state").offline = offline;
    }

    pub(crate) fn set_download_failure(&self, url: &str, fails: bool) {
        self.state
            .lock()
            .expect("state")
            .failing_downloads
            .insert(url.to_owned(), fails);
    }

    pub(crate) fn fetches_for(&self, url: &str) -> usize {
        self.state
            .lock()
            .expect("state")
            .file_fetches
            .get(url)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn clear_fetches(&self) {
        self.state.lock().expect("state").file_fetches.clear();
    }
}

impl SyncFetch for FakeFetch {
    async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, CoreError> {
        tokio::task::yield_now().await;
        let guard = self.state.lock().expect("state");
        if guard.offline {
            return Err(network_error(url));
        }
        guard
            .routes
            .get(url)
            .cloned()
            .ok_or_else(|| CoreError::HttpStatus {
                url: url.to_owned(),
                status: 404,
            })
    }

    async fn fetch_to_file(&self, url: &str, part: &Path) -> Result<(), AttemptFailure> {
        tokio::task::yield_now().await;
        let mut guard = self.state.lock().expect("state");
        if guard.offline || guard.failing_downloads.get(url).copied().unwrap_or(false) {
            return Err(AttemptFailure::retryable(network_error(url)));
        }
        let Some(body) = guard.routes.get(url).cloned() else {
            return Err(AttemptFailure::fatal(CoreError::HttpStatus {
                url: url.to_owned(),
                status: 404,
            }));
        };
        *guard.file_fetches.entry(url.to_owned()).or_insert(0) += 1;
        drop(guard);
        std::fs::create_dir_all(part.parent().expect("parent")).expect("dirs");
        std::fs::write(part, body).expect("write part");
        Ok(())
    }
}

fn network_error(url: &str) -> CoreError {
    CoreError::DownloadFailed {
        url: url.to_owned(),
        attempts: 1,
        reason: "simulated network failure".to_owned(),
    }
}

pub(crate) fn file_url(path: &str) -> String {
    format!("https://cdn.modrinth.com/data/test/{path}")
}

pub(crate) fn build_test_manifest(
    sequence: u64,
    version: &str,
    min_launcher: &str,
    files: &[(&str, &[u8], FilePolicy)],
) -> Manifest {
    let files = files
        .iter()
        .map(|(path, content, policy)| ManifestFile {
            path: (*path).to_owned(),
            sha512: hex(&Sha512::digest(content)),
            size: content.len() as u64,
            url: file_url(path),
            policy: *policy,
        })
        .collect();
    let manifest = Manifest {
        schema: 1,
        sequence,
        version: Version::parse(version).expect("version"),
        minecraft: MINECRAFT.to_owned(),
        fabric_loader: FABRIC.to_owned(),
        min_launcher: Version::parse(min_launcher).expect("min launcher"),
        files,
    };
    manifest.validate().expect("valid manifest");
    manifest
}

fn sign_bytes(bytes: &[u8], key: &minisign::SecretKey) -> String {
    minisign::sign(None, key, Cursor::new(bytes), None, Some("test manifest"))
        .expect("sign")
        .into_string()
}

pub(crate) fn fabric_jar(mod_id: &str) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer
            .start_file("fabric.mod.json", options)
            .expect("start");
        write!(
            writer,
            "{{\"schemaVersion\":1,\"id\":\"{mod_id}\",\"version\":\"1.0.0\"}}"
        )
        .expect("write entry");
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

pub(crate) struct Harness {
    pub(crate) _temp: tempfile::TempDir,
    pub(crate) paths: Paths,
    public_b64: String,
    pub(crate) secret_key: minisign::SecretKey,
    pub(crate) fetch: FakeFetch,
}

impl Harness {
    pub(crate) fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = Paths::new(temp.path().join("data"));
        let keypair =
            minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
                .expect("keypair");
        let public_b64 = keypair.pk.to_base64();
        Self {
            _temp: temp,
            paths,
            public_b64,
            secret_key: keypair.sk,
            fetch: FakeFetch::new(),
        }
    }

    pub(crate) fn key(&self) -> TrustedKey {
        TrustedKey::from_base64(&self.public_b64).expect("trusted key")
    }

    pub(crate) fn options() -> SyncOptions {
        SyncOptions {
            manifest_url: MANIFEST_URL.to_owned(),
            concurrency: 4,
            max_attempts: 2,
            retry_delay: Duration::from_millis(1),
            launcher_version: Version::new(1, 0, 0),
        }
    }

    /// Signs and serves a manifest, and registers its file download URLs.
    pub(crate) fn publish(
        &self,
        sequence: u64,
        version: &str,
        min_launcher: &str,
        files: &[(&str, &[u8], FilePolicy)],
    ) -> Manifest {
        let manifest = build_test_manifest(sequence, version, min_launcher, files);
        let bytes = manifest.to_json().expect("manifest json");
        let signature = sign_bytes(&bytes, &self.secret_key);
        self.fetch.route(MANIFEST_URL, &bytes);
        self.fetch
            .route(&format!("{MANIFEST_URL}.minisig"), signature.as_bytes());
        for (path, content, _) in files {
            self.fetch.route(&file_url(path), content);
        }
        manifest
    }

    pub(crate) async fn sync(&self) -> Result<SyncReport, CoreError> {
        let options = Self::options();
        sync_modpack_with(&self.paths, &self.key(), &options, &self.fetch).await
    }

    pub(crate) fn instance(&self) -> std::path::PathBuf {
        self.paths.instance_dir()
    }

    pub(crate) fn read(&self, relative: &str) -> Option<Vec<u8>> {
        std::fs::read(self.instance().join(relative)).ok()
    }

    pub(crate) fn write(&self, relative: &str, content: &[u8]) {
        let path = self.instance().join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, content).expect("write");
    }

    pub(crate) fn state(&self) -> Option<InstalledState> {
        InstalledState::load(&self.paths).expect("state")
    }
}

#[tokio::test]
async fn first_sync_installs_files_and_second_sync_is_up_to_date() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[
            ("mods/sodium.jar", b"pack-sodium", FilePolicy::Enforce),
            ("mods/lithium.jar", b"pack-lithium", FilePolicy::Enforce),
            ("options.txt", b"fov:0.5", FilePolicy::Once),
        ],
    );

    let report = h.sync().await.expect("sync");

    assert_eq!(
        report.status,
        SyncStatus::Updated {
            from: None,
            to: 1,
            added: 3,
            updated: 0,
            removed: 0
        }
    );
    assert_eq!(
        h.read("mods/sodium.jar").as_deref(),
        Some(&b"pack-sodium"[..])
    );
    assert_eq!(
        h.read("mods/lithium.jar").as_deref(),
        Some(&b"pack-lithium"[..])
    );
    assert_eq!(h.read("options.txt").as_deref(), Some(&b"fov:0.5"[..]));
    let state = h.state().expect("installed");
    assert_eq!(state.sequence, 1);
    assert_eq!(state.version, "1.0.0");
    assert_eq!(state.files.len(), 3);
    assert!(!h.paths.staging_dir().exists());
    assert!(!h.paths.rollback_dir().exists());
    assert!(!h.paths.sync_journal().exists());

    h.fetch.clear_fetches();
    let second = h.sync().await.expect("second sync");
    assert_eq!(second.status, SyncStatus::UpToDate { sequence: 1 });
    assert_eq!(h.fetch.fetches_for(&file_url("mods/sodium.jar")), 0);
    assert_eq!(h.fetch.fetches_for(&file_url("options.txt")), 0);
}

#[tokio::test]
async fn update_adds_changes_and_removes_without_touching_player_files() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce),
            ("mods/beta.jar", b"beta", FilePolicy::Enforce),
            ("mods/gamma.jar", b"gamma", FilePolicy::Enforce),
        ],
    );
    h.sync().await.expect("sync 1");
    h.write("mods/my-mod.jar", b"player-mod");
    h.write("config/my-settings.txt", b"player-config");
    h.publish(
        2,
        "1.1.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce),
            ("mods/gamma.jar", b"gamma", FilePolicy::Enforce),
            ("mods/delta.jar", b"delta", FilePolicy::Enforce),
        ],
    );

    let report = h.sync().await.expect("sync 2");

    assert_eq!(
        report.status,
        SyncStatus::Updated {
            from: Some(1),
            to: 2,
            added: 1,
            updated: 1,
            removed: 1
        }
    );
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v2"[..]));
    assert_eq!(h.read("mods/gamma.jar").as_deref(), Some(&b"gamma"[..]));
    assert_eq!(h.read("mods/delta.jar").as_deref(), Some(&b"delta"[..]));
    assert_eq!(h.read("mods/beta.jar"), None);
    assert_eq!(
        h.read("mods/my-mod.jar").as_deref(),
        Some(&b"player-mod"[..])
    );
    assert_eq!(
        h.read("config/my-settings.txt").as_deref(),
        Some(&b"player-config"[..])
    );
    let state = h.state().expect("installed");
    assert_eq!(state.sequence, 2);
    let paths: Vec<&str> = state.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        ["mods/alpha.jar", "mods/gamma.jar", "mods/delta.jar"]
    );
}

#[tokio::test]
async fn player_file_occupying_a_pack_name_is_moved_to_respaldo() {
    let h = Harness::new();
    h.write("mods/sodium.jar", b"player-sodium");
    h.write("respaldo/mods/sodium.jar", b"older-backup");
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[("mods/sodium.jar", b"pack-sodium", FilePolicy::Enforce)],
    );

    let report = h.sync().await.expect("sync");

    assert!(matches!(report.status, SyncStatus::Updated { .. }));
    assert_eq!(
        h.read("mods/sodium.jar").as_deref(),
        Some(&b"pack-sodium"[..])
    );
    assert_eq!(
        h.read("respaldo/mods/sodium.jar").as_deref(),
        Some(&b"older-backup"[..])
    );
    assert_eq!(
        h.read("respaldo/mods/sodium-1.jar").as_deref(),
        Some(&b"player-sodium"[..])
    );
    let warnings = report.warnings.join("\n");
    assert!(
        warnings.contains("mods/sodium.jar") && warnings.contains("respaldo/mods/sodium-1.jar"),
        "{warnings}"
    );
}

#[tokio::test]
async fn warns_about_player_mod_with_same_id_under_another_name() {
    let h = Harness::new();
    let pack_jar = fabric_jar("sodium");
    let player_copy = fabric_jar("sodium");
    h.write("mods/my-sodium.jar", &player_copy);
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[
            ("mods/sodium.jar", &pack_jar, FilePolicy::Enforce),
            (
                "mods/other.jar",
                &fabric_jar("lithium"),
                FilePolicy::Enforce,
            ),
        ],
    );

    let report = h.sync().await.expect("sync");

    assert_eq!(
        h.read("mods/my-sodium.jar").as_deref(),
        Some(player_copy.as_slice())
    );
    assert_eq!(
        h.read("mods/sodium.jar").as_deref(),
        Some(pack_jar.as_slice())
    );
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    let warning = &report.warnings[0];
    assert!(
        warning.contains("mods/my-sodium.jar")
            && warning.contains("sodium")
            && warning.contains("left untouched"),
        "{warning}"
    );
}

#[tokio::test]
async fn offline_or_tampered_manifest_keeps_the_installed_pack() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce)],
    );
    h.sync().await.expect("sync 1");
    let state_before = h.state();

    h.fetch.set_offline(true);
    let offline = h.sync().await.expect("offline report");
    match offline.status {
        SyncStatus::Unavailable {
            installed_sequence: Some(1),
            reason,
        } => assert!(reason.contains("simulated network failure"), "{reason}"),
        other => panic!("{other:?}"),
    }
    h.fetch.set_offline(false);
    assert_eq!(h.state(), state_before);
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v1"[..]));

    let tampered = h.publish(
        2,
        "2.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-evil", FilePolicy::Enforce)],
    );
    let bytes = tampered.to_json().expect("json");
    let signature = sign_bytes(&bytes, &h.secret_key);
    let modified = String::from_utf8(bytes)
        .expect("utf8")
        .replace("2.0.0", "2.0.1")
        .into_bytes();
    h.fetch.route(MANIFEST_URL, &modified);
    h.fetch
        .route(&format!("{MANIFEST_URL}.minisig"), signature.as_bytes());
    let tampered_report = h.sync().await.expect("tampered report");
    match tampered_report.status {
        SyncStatus::Unavailable {
            installed_sequence: Some(1),
            reason,
        } => assert!(reason.contains("signature"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(h.state(), state_before);
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v1"[..]));

    h.publish(
        2,
        "2.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce)],
    );
    h.sync().await.expect("sync 2");
    assert_eq!(h.state().expect("installed").sequence, 2);
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce)],
    );
    let stale = h.sync().await.expect("stale report");
    match stale.status {
        SyncStatus::Unavailable {
            installed_sequence: Some(2),
            reason,
        } => assert!(reason.contains("older"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v2"[..]));
}

#[tokio::test]
async fn offline_without_an_installed_pack_fails() {
    let h = Harness::new();
    h.fetch.set_offline(true);

    let result = h.sync().await;

    assert!(result.is_err());
    assert_eq!(h.state(), None);
    assert_eq!(h.read("mods/alpha.jar"), None);
}

#[tokio::test]
async fn newer_min_launcher_keeps_the_installed_pack_and_blocks_a_fresh_install() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce)],
    );
    h.sync().await.expect("sync 1");
    h.publish(
        2,
        "2.0.0",
        "2.0.0",
        &[("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce)],
    );

    let report = h.sync().await.expect("report");

    match report.status {
        SyncStatus::Unavailable {
            installed_sequence: Some(1),
            reason,
        } => assert!(reason.contains("2.0.0"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v1"[..]));

    let fresh = Harness::new();
    fresh.publish(
        1,
        "1.0.0",
        "2.0.0",
        &[("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce)],
    );
    assert!(matches!(
        fresh.sync().await,
        Err(CoreError::LauncherTooOld { .. })
    ));
}

#[tokio::test]
async fn repairs_modified_and_missing_managed_files() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce),
            ("mods/beta.jar", b"beta", FilePolicy::Enforce),
        ],
    );
    h.sync().await.expect("sync");
    h.write("mods/alpha.jar", b"corrupted");
    std::fs::remove_file(h.instance().join("mods/beta.jar")).expect("remove");

    let report = h.sync().await.expect("repair");

    assert_eq!(
        report.status,
        SyncStatus::Repaired {
            sequence: 1,
            files: 2
        }
    );
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v1"[..]));
    assert_eq!(h.read("mods/beta.jar").as_deref(), Some(&b"beta"[..]));
    assert_eq!(
        h.sync().await.expect("again").status,
        SyncStatus::UpToDate { sequence: 1 }
    );
}

#[tokio::test]
async fn failed_download_keeps_the_previous_pack_and_leaves_no_staging() {
    let h = Harness::new();
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce)],
    );
    h.sync().await.expect("sync 1");
    h.publish(
        2,
        "2.0.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce),
            ("mods/delta.jar", b"delta", FilePolicy::Enforce),
        ],
    );
    h.fetch
        .set_download_failure(&file_url("mods/delta.jar"), true);

    let report = h.sync().await.expect("report");

    match report.status {
        SyncStatus::Unavailable {
            installed_sequence: Some(1),
            reason,
        } => assert!(reason.contains("download"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(h.state().expect("installed").sequence, 1);
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v1"[..]));
    assert_eq!(h.read("mods/delta.jar"), None);
    assert!(!h.paths.staging_dir().exists());

    h.fetch
        .set_download_failure(&file_url("mods/delta.jar"), false);
    let retry = h.sync().await.expect("retry");
    assert_eq!(
        retry.status,
        SyncStatus::Updated {
            from: Some(1),
            to: 2,
            added: 1,
            updated: 1,
            removed: 0
        }
    );
    assert_eq!(h.read("mods/delta.jar").as_deref(), Some(&b"delta"[..]));
}

#[tokio::test]
async fn once_files_are_copied_only_the_first_time() {
    let h = Harness::new();
    h.write("options.txt", b"player-options");
    h.publish(
        1,
        "1.0.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce),
            ("config/default.json", b"default-v1", FilePolicy::Once),
            ("options.txt", b"pack-options", FilePolicy::Once),
        ],
    );
    h.sync().await.expect("sync 1");
    assert_eq!(
        h.read("options.txt").as_deref(),
        Some(&b"player-options"[..])
    );
    assert_eq!(
        h.read("config/default.json").as_deref(),
        Some(&b"default-v1"[..])
    );
    let state = h.state().expect("installed");
    assert!(state.files.iter().all(|file| file.path != "options.txt"));

    h.write("config/default.json", b"customized");
    h.publish(
        2,
        "1.1.0",
        "1.0.0",
        &[
            ("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce),
            ("config/default.json", b"default-v2", FilePolicy::Once),
        ],
    );
    let report = h.sync().await.expect("sync 2");
    assert!(matches!(report.status, SyncStatus::Updated { to: 2, .. }));
    assert_eq!(
        h.read("config/default.json").as_deref(),
        Some(&b"customized"[..])
    );

    h.publish(
        3,
        "1.2.0",
        "1.0.0",
        &[("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce)],
    );
    h.sync().await.expect("sync 3");
    assert_eq!(
        h.read("config/default.json").as_deref(),
        Some(&b"customized"[..])
    );
    let state = h.state().expect("installed");
    assert!(
        state
            .files
            .iter()
            .all(|file| file.path != "config/default.json")
    );
    assert_eq!(
        h.read("options.txt").as_deref(),
        Some(&b"player-options"[..])
    );
}
