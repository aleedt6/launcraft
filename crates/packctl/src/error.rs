use std::path::PathBuf;

use thiserror::Error;

/// Errors reported by packctl commands.
#[derive(Debug, Error)]
pub enum PackctlError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML in {path}: {source}")]
    Toml {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("invalid JSON in {what}: {source}")]
    Json {
        what: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("HTTP request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("{service} API error for {url}: HTTP {status}: {message}")]
    Service {
        service: &'static str,
        url: String,
        status: u16,
        message: String,
    },
    #[error("missing GITHUB_TOKEN environment variable")]
    MissingGitHubToken,
    #[error("mod \"{0}\" was not found in pack.toml")]
    ModNotFound(String),
    #[error("project \"{0}\" has no compatible version for Minecraft {1} with Fabric")]
    NoCompatibleVersion(String, String),
    #[error("unknown version \"{version}\" for project \"{project}\"")]
    UnknownVersion { project: String, version: String },
    #[error("invalid pack configuration: {0}")]
    InvalidConfig(String),
    #[error("pack check failed:\n{0}")]
    CheckFailed(String),
    #[error("manifest error: {0}")]
    Manifest(#[from] launcraft_pack_format::PackError),
    #[error("key error: {0}")]
    Key(String),
    #[error("invalid release version \"{0}\": {1}")]
    InvalidVersion(String, String),
    #[error("GitHub release {tag} already exists")]
    ReleaseExists { tag: String },
    #[error("invalid file name \"{name}\": {reason}")]
    InvalidFileName { name: String, reason: &'static str },
    #[error("invalid project \"{0}\": use owner/repository")]
    InvalidRepository(String),
    #[error("invalid mod spec \"{0}\": use project or project@version")]
    InvalidSpec(String),
    #[error("a file named \"{0}\" already exists in local/ with different content")]
    LocalConflict(String),
    #[error("invalid mrpack: {0}")]
    InvalidMrpack(String),
}

pub(crate) trait IoResultExt<T> {
    fn at(self, path: &std::path::Path) -> Result<T, PackctlError>;
}

impl<T> IoResultExt<T> for std::io::Result<T> {
    fn at(self, path: &std::path::Path) -> Result<T, PackctlError> {
        self.map_err(|source| PackctlError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}
