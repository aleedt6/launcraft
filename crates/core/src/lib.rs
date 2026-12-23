//! Launcher logic for Launcraft, independent from the user interface.

mod download;
mod endpoints;
mod error;
mod fetch;
mod fsutil;
mod install;
mod mojang;
mod paths;
mod platform;
mod resolve;

pub use endpoints::Endpoints;
pub use error::CoreError;
pub use install::{
    DEFAULT_FABRIC_LOADER, DEFAULT_MINECRAFT, GameTarget, InstallOptions, InstallProgress,
    InstalledGame, Installer, LibraryEntry, Stage,
};
pub use paths::{APP_NAME, Paths};
pub use platform::{Arch, Os, Platform};
