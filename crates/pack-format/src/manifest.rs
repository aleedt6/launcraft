use std::collections::HashSet;

use semver::Version;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::SCHEMA_VERSION;
use crate::path::validate_relative_path;
use crate::url::check_download_url;

/// Errors produced while validating or trusting a modpack manifest.
#[derive(Debug, Error)]
pub enum PackError {
    #[error("invalid manifest signature: {0}")]
    Signature(String),
    #[error("invalid public key: {0}")]
    PublicKey(String),
    #[error("invalid manifest JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported manifest schema {found}; this launcher understands schema {supported}")]
    UnsupportedSchema { found: u32, supported: u32 },
    #[error("manifest sequence must be greater than zero")]
    ZeroSequence,
    #[error("field `{field}` is empty or has invalid characters")]
    InvalidGameField { field: &'static str },
    #[error("unsafe path `{path}`: {reason}")]
    UnsafePath { path: String, reason: &'static str },
    #[error("duplicate path `{path}`")]
    DuplicatePath { path: String },
    #[error("file `{path}` has an invalid SHA-512 digest")]
    InvalidHash { path: String },
    #[error("file `{path}` has no size")]
    ZeroSize { path: String },
    #[error("forbidden download URL `{url}`: {reason}")]
    ForbiddenUrl { url: String, reason: &'static str },
    #[error("manifest sequence {incoming} is not newer than installed sequence {installed}")]
    NotNewer { installed: u64, incoming: u64 },
}

/// A version of the Launcraft modpack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub sequence: u64,
    pub version: Version,
    pub minecraft: String,
    pub fabric_loader: String,
    pub min_launcher: Version,
    pub files: Vec<ManifestFile>,
}

/// A file installed by the launcher, relative to the instance directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    pub path: String,
    pub sha512: String,
    pub size: u64,
    pub url: String,
    pub policy: FilePolicy,
}

/// How the launcher treats a file during synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilePolicy {
    /// Always restore the file to the manifest version (mods).
    Enforce,
    /// Copy the file only when it does not exist yet (player settings).
    Once,
}

impl Manifest {
    /// Parses and validates a manifest from JSON bytes.
    pub fn from_json(bytes: &[u8]) -> Result<Self, PackError> {
        let manifest: Self = serde_json::from_slice(bytes)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Serializes the manifest as pretty-printed JSON.
    pub fn to_json(&self) -> Result<Vec<u8>, PackError> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    /// Checks every field, path, digest, size and URL of the manifest.
    pub fn validate(&self) -> Result<(), PackError> {
        if self.schema != SCHEMA_VERSION {
            return Err(PackError::UnsupportedSchema {
                found: self.schema,
                supported: SCHEMA_VERSION,
            });
        }
        if self.sequence == 0 {
            return Err(PackError::ZeroSequence);
        }
        check_game_field("minecraft", &self.minecraft)?;
        check_game_field("fabric_loader", &self.fabric_loader)?;

        let mut seen = HashSet::with_capacity(self.files.len());
        for file in &self.files {
            file.validate()?;
            if !seen.insert(file.path.to_lowercase()) {
                return Err(PackError::DuplicatePath {
                    path: file.path.clone(),
                });
            }
        }
        Ok(())
    }

    /// Returns whether this manifest should be applied over an installed sequence.
    pub fn needs_update(&self, installed_sequence: Option<u64>) -> bool {
        installed_sequence.is_none_or(|installed| self.sequence > installed)
    }

    /// Rejects this manifest unless its sequence is newer than the installed one.
    pub fn ensure_newer_than(&self, installed_sequence: u64) -> Result<(), PackError> {
        if self.sequence > installed_sequence {
            Ok(())
        } else {
            Err(PackError::NotNewer {
                installed: installed_sequence,
                incoming: self.sequence,
            })
        }
    }
}

impl ManifestFile {
    fn validate(&self) -> Result<(), PackError> {
        validate_relative_path(&self.path).map_err(|reason| PackError::UnsafePath {
            path: self.path.clone(),
            reason,
        })?;
        if !is_lowercase_sha512(&self.sha512) {
            return Err(PackError::InvalidHash {
                path: self.path.clone(),
            });
        }
        if self.size == 0 {
            return Err(PackError::ZeroSize {
                path: self.path.clone(),
            });
        }
        let url = Url::parse(&self.url).map_err(|_| PackError::ForbiddenUrl {
            url: self.url.clone(),
            reason: "not a valid URL",
        })?;
        check_download_url(&url).map_err(|reason| PackError::ForbiddenUrl {
            url: self.url.clone(),
            reason,
        })
    }
}

fn check_game_field(field: &'static str, value: &str) -> Result<(), PackError> {
    let valid = !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'));
    if valid {
        Ok(())
    } else {
        Err(PackError::InvalidGameField { field })
    }
}

fn is_lowercase_sha512(value: &str) -> bool {
    value.len() == 128
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
