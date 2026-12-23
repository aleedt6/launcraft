use std::path::{Path, PathBuf};

use crate::error::CoreError;

/// Name used for the launcher's configuration and data folders.
pub const APP_NAME: &str = "launcraft";

/// Every directory the launcher writes to.
///
/// Runtime files (libraries, assets, Java, version metadata) are shared and
/// live apart from the instance directory, which holds the game folder
/// (`mods`, `config`, `saves`, `options.txt`) the player sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    data_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    /// Resolves the user data directory (`%APPDATA%\Launcraft` or
    /// `~/.local/share/launcraft`). `LAUNCRAFT_DATA_DIR` overrides it.
    pub fn user() -> Result<Self, CoreError> {
        if let Some(dir) = std::env::var_os("LAUNCRAFT_DATA_DIR") {
            return Ok(Self::new(dir));
        }
        if cfg!(windows) {
            let appdata = std::env::var_os("APPDATA").ok_or(CoreError::DataDirectoryUnavailable)?;
            return Ok(Self::new(PathBuf::from(appdata).join("Launcraft")));
        }
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share"))
            })
            .ok_or(CoreError::DataDirectoryUnavailable)?;
        Ok(Self::new(base.join(APP_NAME)))
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn instance_dir(&self) -> PathBuf {
        self.data_dir.join("instance")
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.data_dir.join("runtime")
    }

    pub fn libraries_dir(&self) -> PathBuf {
        self.runtime_dir().join("libraries")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.runtime_dir().join("assets")
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.runtime_dir().join("versions")
    }

    pub fn logging_dir(&self) -> PathBuf {
        self.runtime_dir().join("logging")
    }

    pub fn java_dir(&self, component: &str) -> PathBuf {
        self.runtime_dir().join("java").join(component)
    }

    pub fn install_record(&self) -> PathBuf {
        self.runtime_dir().join("install.json")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.data_dir.join("settings.toml")
    }

    pub fn natives_dir(&self) -> PathBuf {
        self.runtime_dir().join("natives")
    }

    pub fn runtime_logs_dir(&self) -> PathBuf {
        self.runtime_dir().join("logs")
    }

    pub fn launcher_log(&self) -> PathBuf {
        self.runtime_logs_dir().join("launcher.log")
    }

    pub fn game_log(&self) -> PathBuf {
        self.instance_dir().join("logs").join("latest.log")
    }

    pub fn instance_lock(&self) -> PathBuf {
        self.runtime_dir().join("instance.lock")
    }

    pub fn installed_record(&self) -> PathBuf {
        self.data_dir.join("installed.json")
    }

    pub fn sync_journal(&self) -> PathBuf {
        self.data_dir.join("sync-journal.json")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.data_dir.join("staging")
    }

    pub fn rollback_dir(&self) -> PathBuf {
        self.data_dir.join("rollback")
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.instance_dir().join("respaldo")
    }
}
