//! Launcher logic for Launcraft, independent from the user interface.

mod auth;
mod download;
mod endpoints;
mod env;
mod error;
mod fetch;
mod fsutil;
mod install;
mod launch;
mod mojang;
mod paths;
mod platform;
mod resolve;
mod session;
mod settings;
mod sync;
mod sync_download;
mod sync_plan;
mod sync_state;

#[cfg(test)]
mod sync_tests;

pub use auth::{
    AuthEndpoints, AuthError, BrowserOpener, MICROSOFT_SCOPE, MemoryTokenStore, MicrosoftAuth,
    SystemBrowser, SystemTokenStore, TokenStore,
};
pub use endpoints::Endpoints;
pub use env::{EnvCleanup, sanitize_appimage_env};
pub use error::CoreError;
pub use install::{
    DEFAULT_FABRIC_LOADER, DEFAULT_MINECRAFT, GameTarget, InstallOptions, InstallProgress,
    InstalledGame, Installer, LibraryEntry, Stage,
};
pub use launch::{LaunchOptions, LaunchSpec, RunningGame, launch, prepare_launch};
pub use launcraft_pack_format::TrustedKey;
pub use paths::{APP_NAME, Paths};
pub use platform::{Arch, Os, Platform};
pub use session::{Session, UserType, offline_uuid};
pub use settings::{MemorySettings, Settings, automatic_memory_mb, max_memory_mb};
pub use sync::{
    LAUNCHER_VERSION, PACK_MANIFEST_URL, SyncOptions, SyncReport, SyncStatus, sync_modpack,
};
pub use sync_state::{InstalledFile, InstalledState};
