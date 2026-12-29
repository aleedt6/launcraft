use std::fs;
use std::path::PathBuf;

use launcraft_core::Paths;
use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "prefs.toml";

/// Small preferences kept by the desktop launcher itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(default)]
    pub offline_username: Option<String>,
    /// "offline" or "microsoft"; decides whether to restore a saved Microsoft session.
    #[serde(default)]
    pub last_account: Option<String>,
    /// Azure application (client) ID approved for Minecraft; empty means not configured.
    #[serde(default)]
    pub microsoft_client_id: Option<String>,
    /// Offline local play requires one successful Microsoft/Minecraft ownership check first.
    #[serde(default)]
    pub offline_unlocked: bool,
    /// Reduces transitions to gentle opacity changes (also available as `LAUNCRAFT_REDUCE_MOTION`).
    #[serde(default)]
    pub reduce_motion: Option<bool>,
}

impl Prefs {
    fn path(paths: &Paths) -> PathBuf {
        paths.data_dir().join(FILE_NAME)
    }

    /// Loads prefs; missing or unreadable files mean first run.
    pub fn load(paths: &Paths) -> Self {
        let path = Self::path(paths);
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, paths: &Paths) {
        let path = Self::path(paths);
        let Ok(text) = toml::to_string_pretty(self) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, text);
    }
}
