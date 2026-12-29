use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{LOCK_FILE, write_if_changed};
use crate::error::{IoResultExt, PackctlError};

pub const LOCK_SCHEMA: u32 = 1;

/// Resolved modpack contents stored in pack.lock.json.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackLock {
    pub schema: u32,
    #[serde(default)]
    pub mods: Vec<LockedMod>,
}

/// A resolved file: a pinned Modrinth version, a local jar or a pinned URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "lowercase")]
pub enum LockedMod {
    Modrinth {
        project_id: String,
        project: String,
        version_id: String,
        version: String,
        filename: String,
        url: String,
        sha1: String,
        sha512: String,
        size: u64,
        #[serde(default)]
        requires: Vec<String>,
    },
    Local {
        path: String,
        filename: String,
        sha1: String,
        sha512: String,
        size: u64,
    },
    Url {
        path: String,
        url: String,
        sha1: String,
        sha512: String,
        size: u64,
    },
}

impl LockedMod {
    pub fn filename(&self) -> &str {
        match self {
            Self::Modrinth { filename, .. } | Self::Local { filename, .. } => filename,
            Self::Url { path, .. } => path.rsplit('/').next().unwrap_or(path),
        }
    }

    pub fn manifest_path(&self) -> String {
        match self {
            Self::Url { path, .. } => path.clone(),
            Self::Modrinth { .. } | Self::Local { .. } => format!("mods/{}", self.filename()),
        }
    }

    pub fn sha512(&self) -> &str {
        match self {
            Self::Modrinth { sha512, .. }
            | Self::Local { sha512, .. }
            | Self::Url { sha512, .. } => sha512,
        }
    }

    pub fn sha1(&self) -> &str {
        match self {
            Self::Modrinth { sha1, .. } | Self::Local { sha1, .. } | Self::Url { sha1, .. } => sha1,
        }
    }

    pub fn size(&self) -> u64 {
        match self {
            Self::Modrinth { size, .. } | Self::Local { size, .. } | Self::Url { size, .. } => {
                *size
            }
        }
    }

    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::Modrinth { project_id, .. } => Some(project_id),
            Self::Local { .. } | Self::Url { .. } => None,
        }
    }

    pub fn requires(&self) -> &[String] {
        match self {
            Self::Modrinth { requires, .. } => requires,
            Self::Local { .. } | Self::Url { .. } => &[],
        }
    }
}

impl PackLock {
    pub fn empty() -> Self {
        Self {
            schema: LOCK_SCHEMA,
            mods: Vec::new(),
        }
    }

    pub fn load(dir: &Path) -> Result<Self, PackctlError> {
        let path = dir.join(LOCK_FILE);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|source| PackctlError::Json {
                what: "pack.lock.json",
                source,
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::empty()),
            Err(source) => Err(PackctlError::Io { path, source }),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<bool, PackctlError> {
        let path = dir.join(LOCK_FILE);
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|source| PackctlError::Json {
            what: "pack.lock.json",
            source,
        })?;
        bytes.push(b'\n');
        write_if_changed(&path, &bytes)
    }
}

/// Reads and validates a local file inside the pack project.
pub fn read_local_file(dir: &Path, relative: &str) -> Result<Vec<u8>, PackctlError> {
    launcraft_pack_format::validate_relative_path(relative).map_err(|reason| {
        PackctlError::InvalidConfig(format!("unsafe local path {relative}: {reason}"))
    })?;
    let path = dir.join(relative);
    fs::read(&path).at(&path)
}
