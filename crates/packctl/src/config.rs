use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{IoResultExt, PackctlError};

pub const CONFIG_FILE: &str = "pack.toml";
pub const LOCK_FILE: &str = "pack.lock.json";

/// Editable modpack definition stored in pack.toml.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackConfig {
    pub pack: PackMeta,
    #[serde(default)]
    pub mods: Vec<ModEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackMeta {
    pub name: String,
    pub minecraft: String,
    pub fabric_loader: String,
    pub min_launcher: String,
    pub sequence: u64,
    #[serde(default)]
    pub repo: String,
}

/// One mod or extra file listed in pack.toml.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "lowercase")]
pub enum ModEntry {
    Modrinth {
        project: String,
        version: String,
    },
    Local {
        path: String,
    },
    /// A file pinned by URL inside the instance (resource packs, shader packs).
    Url {
        path: String,
        url: String,
        sha1: String,
        sha512: String,
        size: u64,
    },
}

impl ModEntry {
    pub fn modrinth(&self) -> Option<(&str, &str)> {
        match self {
            Self::Modrinth { project, version } => Some((project, version)),
            Self::Local { .. } | Self::Url { .. } => None,
        }
    }

    pub fn local_path(&self) -> Option<&str> {
        match self {
            Self::Local { path } => Some(path),
            Self::Modrinth { .. } | Self::Url { .. } => None,
        }
    }
}

impl PackConfig {
    pub fn load(dir: &Path) -> Result<Self, PackctlError> {
        let path = dir.join(CONFIG_FILE);
        let text = fs::read_to_string(&path).at(&path)?;
        toml::from_str(&text).map_err(|source| PackctlError::Toml { path, source })
    }

    pub fn to_toml(&self) -> Result<String, PackctlError> {
        toml::to_string_pretty(self)
            .map_err(|source| PackctlError::InvalidConfig(source.to_string()))
    }

    /// Writes pack.toml if its content changed; returns whether it was written.
    pub fn save(&self, dir: &Path) -> Result<bool, PackctlError> {
        let path = dir.join(CONFIG_FILE);
        let text = self.to_toml()?;
        write_if_changed(&path, text.as_bytes())
    }
}

pub(crate) fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<bool, PackctlError> {
    match fs::read(path) {
        Ok(existing) if existing == bytes => return Ok(false),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(PackctlError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    fs::write(path, bytes).at(path)?;
    Ok(true)
}

/// Checks a single path component used as a release asset or file name.
pub fn validate_file_name(name: &str) -> Result<(), PackctlError> {
    let invalid = |reason| PackctlError::InvalidFileName {
        name: name.to_owned(),
        reason,
    };
    if name.is_empty() || name.len() > 180 {
        return Err(invalid("must have 1 to 180 characters"));
    }
    if name.contains('/') || name.contains('\\') {
        return Err(invalid("must not contain path separators"));
    }
    let relative = format!("mods/{name}");
    launcraft_pack_format::validate_relative_path(&relative).map_err(|reason| {
        PackctlError::InvalidFileName {
            name: name.to_owned(),
            reason,
        }
    })
}
