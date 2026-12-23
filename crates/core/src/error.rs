use std::path::PathBuf;

use thiserror::Error;

use crate::auth::AuthError;

/// Errors produced while installing or launching the game.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not determine the user data directory")]
    DataDirectoryUnavailable,
    #[error("HTTP request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("HTTP {status} while downloading {url}")]
    HttpStatus { url: String, status: u16 },
    #[error("download of {url} failed after {attempts} attempts: {reason}")]
    DownloadFailed {
        url: String,
        attempts: u32,
        reason: String,
    },
    #[error("URL \"{url}\" is not allowed: {reason}")]
    InvalidUrl { url: String, reason: &'static str },
    #[error("invalid JSON in {what}: {source}")]
    Json {
        what: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("unsupported platform or Java runtime: {0}")]
    UnsupportedJavaPlatform(String),
    #[error("Minecraft version {0} was not found in Mojang's manifest")]
    VersionNotFound(String),
    #[error("unsafe path \"{path}\": {reason}")]
    UnsafePath { path: String, reason: &'static str },
    #[error("not enough disk space: {needed} bytes needed, {available} bytes available")]
    NotEnoughDiskSpace { needed: u64, available: u64 },
    #[error("unexpected SHA-1 for {what}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        what: &'static str,
        expected: String,
        actual: String,
    },
    #[error("invalid Maven coordinate \"{0}\"")]
    InvalidMavenCoordinate(String),
    #[error("invalid Maven checksum from {url}")]
    InvalidMavenChecksum { url: String },
    #[error("library {0} has no artifact for this platform")]
    LibraryWithoutArtifact(String),
    #[error("Java runtime link \"{link}\" points outside the runtime: \"{target}\"")]
    UnsafeJavaLink { link: String, target: String },
    #[error("invalid SHA-1 digest \"{0}\"")]
    InvalidSha1(String),
    #[error("Fabric profile is for Minecraft {found}, expected {expected}")]
    FabricMismatch { expected: String, found: String },
    #[error("Java runtime manifest entry \"{0}\" is incomplete")]
    IncompleteJavaFile(String),
    #[error("settings file {path} is invalid: {message}")]
    Settings { path: PathBuf, message: String },
    #[error("invalid memory setting: {requested_mb} MiB requested with {total_ram_mb} MiB of RAM")]
    InvalidMemory {
        requested_mb: u32,
        total_ram_mb: u64,
    },
    #[error("invalid offline username \"{0}\": use 3 to 16 letters, numbers or underscores")]
    InvalidUsername(String),
    #[error("the game is already running in this instance (pid {pid:?})")]
    AlreadyRunning { pid: Option<u32> },
    #[error(
        "the game exited with code {code:?}; game log: {game_log}; launcher log: {launcher_log}"
    )]
    GameCrashed {
        code: Option<i32>,
        game_log: PathBuf,
        launcher_log: PathBuf,
    },
    #[error("unknown launch placeholder \"${name}\"")]
    UnknownPlaceholder { name: String },
    #[error("path is not valid UTF-8: {0}")]
    NonUtf8Path(PathBuf),
    #[error("modpack manifest error: {0}")]
    Manifest(#[from] launcraft_pack_format::PackError),
    #[error("the modpack requires launcher {required} or newer (current {current})")]
    LauncherTooOld { required: String, current: String },
    #[error("unsupported installed state schema {0}")]
    UnsupportedStateSchema(u32),
    #[error("invalid sync state: {0}")]
    SyncState(String),
    #[error("account error: {0}")]
    Auth(#[from] AuthError),
}
pub(crate) trait IoResultExt<T> {
    fn at(self, path: &std::path::Path) -> Result<T, CoreError>;
}

impl<T> IoResultExt<T> for std::io::Result<T> {
    fn at(self, path: &std::path::Path) -> Result<T, CoreError> {
        self.map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}
