//! Launcher logic for Launcraft, independent from the user interface.

mod accounts;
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
mod skin;
mod sync;
mod sync_download;
mod sync_plan;
mod sync_state;
mod textures;

#[cfg(test)]
mod sync_tests;

pub use accounts::{
    ACCOUNTS_FILE, ACCOUNTS_SCHEMA, Account, AccountKind, AccountsFile, AuthState, LegacyState,
    SKINS_DIR, SkinModel, load_skin_file, migrate_legacy, now_unix, remove_skin_file,
    resolve_skin_path, save_skin_file, skin_cache_path, skins_dir,
};
pub use auth::{
    AuthEndpoints, AuthError, BrowserOpener, MICROSOFT_SCOPE, MemoryTokenStore, MicrosoftAuth,
    ScopedTokenStore, SystemBrowser, SystemTokenStore, TokenStore, adopt_legacy_refresh_token,
    forget_scoped_refresh_token, has_legacy_refresh_token, move_scoped_refresh_token,
    store_scoped_refresh_token,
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
pub use skin::{MAX_SKIN_BYTES, SKIN_HEIGHT, SKIN_WIDTH, SkinError, SkinImage};
pub use sync::{
    LAUNCHER_VERSION, PACK_MANIFEST_URL, SyncOptions, SyncReport, SyncStatus, sync_modpack,
};
pub use sync_state::{InstalledFile, InstalledState};
pub use textures::{CapeInfo, PlayerTextures, TextureEndpoints, TextureError, TexturesClient};
