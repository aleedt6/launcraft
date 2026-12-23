use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::download::DownloadEngine;
use crate::endpoints::Endpoints;
use crate::error::{CoreError, IoResultExt};
use crate::fetch::USER_AGENT;
use crate::fsutil::write_if_changed;
use crate::paths::Paths;
use crate::platform::Platform;

pub const DEFAULT_MINECRAFT: &str = "1.21.1";
pub const DEFAULT_FABRIC_LOADER: &str = "0.20.1";

/// Versions of Minecraft and Fabric Loader to install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameTarget {
    pub minecraft: String,
    pub fabric_loader: String,
}

impl Default for GameTarget {
    fn default() -> Self {
        Self {
            minecraft: DEFAULT_MINECRAFT.to_owned(),
            fabric_loader: DEFAULT_FABRIC_LOADER.to_owned(),
        }
    }
}

/// Download groups reported to the progress callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Java,
    Libraries,
    Assets,
    Client,
    Logging,
}

impl Stage {
    pub const ALL: [Self; 5] = [
        Self::Java,
        Self::Libraries,
        Self::Assets,
        Self::Client,
        Self::Logging,
    ];
}

/// Progress of the current download stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallProgress {
    pub stage: Stage,
    pub completed_files: usize,
    pub total_files: usize,
    pub completed_bytes: u64,
    pub total_bytes: u64,
}

/// A library installed under the runtime libraries directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub path: String,
    pub sha1: String,
    pub size: Option<u64>,
}

/// Everything the launch phase needs to start the game.
///
/// Paths are relative to the runtime directory, except `libraries`, whose
/// paths are relative to the libraries directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledGame {
    pub target: GameTarget,
    pub fabric_id: String,
    pub main_class: String,
    pub version_json: String,
    pub fabric_profile: String,
    pub client_jar: String,
    pub asset_index: String,
    pub assets_dir: String,
    pub logging_config: Option<String>,
    pub java_executable: String,
    pub java_version: String,
    pub libraries: Vec<LibraryEntry>,
}

/// Measures the free bytes at the given path.
pub type SpaceProbe = Arc<dyn Fn(&Path) -> io::Result<u64> + Send + Sync>;

#[derive(Clone)]
pub struct InstallOptions {
    pub platform: Platform,
    pub concurrency: usize,
    pub max_attempts: u32,
    pub retry_delay: Duration,
    pub disk_space_margin: u64,
    pub space_probe: SpaceProbe,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            platform: Platform::current(),
            concurrency: 8,
            max_attempts: 4,
            retry_delay: Duration::from_millis(250),
            disk_space_margin: 128 * 1024 * 1024,
            space_probe: Arc::new(|path: &Path| fs4::available_space(path)),
        }
    }
}

impl fmt::Debug for InstallOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InstallOptions")
            .field("platform", &self.platform)
            .field("concurrency", &self.concurrency)
            .field("max_attempts", &self.max_attempts)
            .field("retry_delay", &self.retry_delay)
            .field("disk_space_margin", &self.disk_space_margin)
            .finish_non_exhaustive()
    }
}

/// One file the installer downloads into the runtime directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadTask {
    pub stage: Stage,
    pub url: String,
    pub sha1: String,
    pub size: Option<u64>,
    pub dest: PathBuf,
    pub executable: bool,
}

/// A symbolic link created inside the Java runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaLink {
    pub path: PathBuf,
    pub target: String,
}

/// Installs Minecraft, Fabric Loader and the Java runtime into the game's runtime directory.
pub struct Installer {
    pub(crate) paths: Paths,
    pub(crate) endpoints: Endpoints,
    pub(crate) options: InstallOptions,
    pub(crate) client: reqwest::Client,
}

impl Installer {
    pub fn new(
        paths: Paths,
        endpoints: Endpoints,
        options: InstallOptions,
    ) -> Result<Self, CoreError> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|source| CoreError::Http {
                url: "HTTP client".to_owned(),
                source,
            })?;
        Ok(Self {
            paths,
            endpoints,
            options,
            client,
        })
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Resolves, downloads and verifies everything needed to launch the target.
    ///
    /// Files that already match their SHA-1 are not downloaded again, and a
    /// damaged or missing file is restored. Interrupted downloads resume from
    /// their partial file on the next run.
    pub async fn install(
        &self,
        target: &GameTarget,
        progress: &(dyn Fn(InstallProgress) + Send + Sync),
    ) -> Result<InstalledGame, CoreError> {
        let plan = self.resolve(target).await?;
        for directory in &plan.directories {
            fs::create_dir_all(directory).at(directory)?;
        }
        let engine = DownloadEngine::new(
            &self.client,
            self.options.max_attempts,
            self.options.retry_delay,
            self.options.concurrency,
        );
        let pending = engine.pending_tasks(&plan.tasks).await?;
        let needed: u64 = pending.iter().map(|task| task.size.unwrap_or(0)).sum();
        self.check_disk_space(needed)?;
        for stage in Stage::ALL {
            let tasks: Vec<DownloadTask> = pending
                .iter()
                .filter(|task| task.stage == stage)
                .cloned()
                .collect();
            engine.run(stage, tasks, progress).await?;
        }
        create_links(&plan.links)?;
        self.write_install_record(&plan.game)?;
        Ok(plan.game)
    }

    fn check_disk_space(&self, needed: u64) -> Result<(), CoreError> {
        let required = needed.saturating_add(self.options.disk_space_margin);
        let existing = existing_ancestor(&self.paths.runtime_dir());
        let available = (self.options.space_probe)(&existing).map_err(|source| CoreError::Io {
            path: existing,
            source,
        })?;
        if available < required {
            return Err(CoreError::NotEnoughDiskSpace {
                needed: required,
                available,
            });
        }
        Ok(())
    }

    fn write_install_record(&self, game: &InstalledGame) -> Result<(), CoreError> {
        let bytes = serde_json::to_vec_pretty(game).map_err(|source| CoreError::Json {
            what: "install record",
            source,
        })?;
        write_if_changed(&self.paths.install_record(), &bytes)
    }
}

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut current = path;
    while !current.exists() {
        match current.parent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
    current.to_path_buf()
}

fn create_links(links: &[JavaLink]) -> Result<(), CoreError> {
    for link in links {
        ensure_link(link)?;
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_link(link: &JavaLink) -> Result<(), CoreError> {
    use std::os::unix::fs::symlink;

    if let Ok(existing) = fs::read_link(&link.path) {
        if existing == Path::new(&link.target) {
            return Ok(());
        }
        fs::remove_file(&link.path).at(&link.path)?;
    }
    if let Some(parent) = link.path.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    symlink(&link.target, &link.path).at(&link.path)
}

#[cfg(windows)]
fn ensure_link(link: &JavaLink) -> Result<(), CoreError> {
    use std::os::windows::fs::symlink_file;

    if link.path.symlink_metadata().is_ok() {
        fs::remove_file(&link.path).at(&link.path)?;
    }
    if let Some(parent) = link.path.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    symlink_file(&link.target, &link.path).at(&link.path)
}

#[cfg(not(any(unix, windows)))]
fn ensure_link(_link: &JavaLink) -> Result<(), CoreError> {
    Err(CoreError::UnsupportedJavaPlatform(
        "symbolic links are not supported on this platform".to_owned(),
    ))
}
