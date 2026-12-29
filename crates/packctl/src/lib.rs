//! packctl library: manages, validates, signs and publishes the Launcraft modpack.

mod check;
mod config;
mod error;
mod github;
mod keygen;
mod lock;
mod manifest;
mod modrinth;
mod mrpack;
mod operations;
mod publish;

pub use check::check_pack;
pub use config::{ModEntry, PackConfig, PackMeta, validate_file_name};
pub use error::PackctlError;
pub use github::GitHubClient;
pub use keygen::{GeneratedKey, generate_key};
pub use lock::{LOCK_SCHEMA, LockedMod, PackLock};
pub use manifest::build_manifest;
pub use modrinth::ModrinthClient;
pub use mrpack::{MrpackReport, import_mrpack};
pub use operations::{
    ImportOptions, ImportReport, Update, UpdateReport, add_mod, build_lock, hashes,
    import_instance, latest_compatible, remove_mod, update_mods,
};
pub use publish::{PublishOutcome, publish};
