use std::time::Duration;

use launcraft_pack_format::TrustedKey;
use semver::Version;

use crate::error::CoreError;
use crate::paths::Paths;
use crate::sync_download::{HttpFetch, StagingDownload, SyncFetch, fetch_manifest};
use crate::sync_plan::{build_plan, mod_id_warnings};
use crate::sync_state::{
    InstalledState, apply_plan, recover_interrupted, remove_dir_if_exists, save_state,
};

/// Default location of the signed modpack manifest (GitHub latest release).
pub const PACK_MANIFEST_URL: &str =
    "https://github.com/aleedt6/launcraft-pack/releases/latest/download/pack.json";
/// Version of this launcher, compared against the manifest's `min_launcher`.
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOptions {
    pub manifest_url: String,
    pub concurrency: usize,
    pub max_attempts: u32,
    pub retry_delay: Duration,
    pub launcher_version: Version,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            manifest_url: PACK_MANIFEST_URL.to_owned(),
            concurrency: 8,
            max_attempts: 4,
            retry_delay: Duration::from_millis(250),
            launcher_version: Version::parse(LAUNCHER_VERSION)
                .unwrap_or_else(|_| Version::new(0, 0, 0)),
        }
    }
}

/// Result of checking and applying the remote modpack manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStatus {
    UpToDate {
        sequence: u64,
    },
    Updated {
        from: Option<u64>,
        to: u64,
        added: usize,
        updated: usize,
        removed: usize,
    },
    Repaired {
        sequence: u64,
        files: usize,
    },
    /// The remote manifest could not be used; the previously installed pack stays active.
    Unavailable {
        installed_sequence: Option<u64>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub status: SyncStatus,
    pub warnings: Vec<String>,
}

/// Fetches, verifies and applies the remote modpack manifest into the instance.
///
/// An interrupted previous transaction is rolled back first. When the remote
/// manifest cannot be fetched, verified, or applied, the installed pack is kept
/// and the report says why it was unavailable.
pub async fn sync_modpack(
    paths: &Paths,
    key: &TrustedKey,
    options: &SyncOptions,
) -> Result<SyncReport, CoreError> {
    let fetch = HttpFetch::new()?;
    sync_modpack_with(paths, key, options, &fetch).await
}

/// Same as `sync_modpack` with an injected transport (used by tests).
pub(crate) async fn sync_modpack_with<F: SyncFetch>(
    paths: &Paths,
    key: &TrustedKey,
    options: &SyncOptions,
    fetch: &F,
) -> Result<SyncReport, CoreError> {
    let recovery_paths = paths.clone();
    blocking(move || recover_interrupted(&recovery_paths)).await??;
    let old = InstalledState::load(paths)?;
    let manifest = match fetch_manifest(fetch, &options.manifest_url, key).await {
        Ok(manifest) => manifest,
        Err(error) => return fallback(old.as_ref(), error.to_string(), error),
    };
    if manifest.min_launcher > options.launcher_version {
        let reason = format!(
            "the modpack requires launcher {} or newer (current {})",
            manifest.min_launcher, options.launcher_version
        );
        return match old {
            Some(state) => Ok(unavailable(Some(state.sequence), reason)),
            None => Err(CoreError::LauncherTooOld {
                required: manifest.min_launcher.to_string(),
                current: options.launcher_version.to_string(),
            }),
        };
    }
    if let Some(state) = &old
        && manifest.sequence < state.sequence
    {
        return Ok(unavailable(
            Some(state.sequence),
            format!(
                "remote manifest sequence {} is older than installed sequence {}",
                manifest.sequence, state.sequence
            ),
        ));
    }
    apply_manifest(paths, old, &manifest, options, fetch).await
}

async fn apply_manifest<F: SyncFetch>(
    paths: &Paths,
    old: Option<InstalledState>,
    manifest: &launcraft_pack_format::Manifest,
    options: &SyncOptions,
    fetch: &F,
) -> Result<SyncReport, CoreError> {
    let same_sequence = old
        .as_ref()
        .is_some_and(|state| state.sequence == manifest.sequence);
    let instance_dir = paths.instance_dir();
    let plan = {
        let manifest = manifest.clone();
        let old = old.clone();
        let instance_dir = instance_dir.clone();
        blocking(move || build_plan(&manifest, old.as_ref(), &instance_dir)).await??
    };
    let staging_dir = paths.staging_dir();
    if let Err(error) = download_all(fetch, options, &staging_dir, &plan.downloads).await {
        drop(remove_dir_if_exists(&staging_dir));
        return fallback(
            old.as_ref(),
            format!("could not download the modpack update: {error}"),
            error,
        );
    }
    let warnings = collect_warnings(
        manifest.clone(),
        old.clone(),
        instance_dir,
        staging_dir,
        plan.warnings.clone(),
    )
    .await?;
    if plan.ops.is_empty() && same_sequence && old.as_ref() == Some(&plan.new_state) {
        return Ok(SyncReport {
            status: SyncStatus::UpToDate {
                sequence: manifest.sequence,
            },
            warnings,
        });
    }
    if plan.ops.is_empty() {
        let save_paths = paths.clone();
        let new_state = plan.new_state.clone();
        blocking(move || save_state(&save_paths, &new_state)).await??;
        let status = if same_sequence {
            SyncStatus::UpToDate {
                sequence: manifest.sequence,
            }
        } else {
            SyncStatus::Updated {
                from: old.as_ref().map(|state| state.sequence),
                to: manifest.sequence,
                added: plan.added,
                updated: plan.updated,
                removed: plan.removed,
            }
        };
        return Ok(SyncReport { status, warnings });
    }
    finish_apply(paths, old, manifest, plan, warnings, same_sequence).await
}

async fn download_all<F: SyncFetch>(
    fetch: &F,
    options: &SyncOptions,
    staging_dir: &std::path::Path,
    downloads: &[crate::sync_plan::DownloadSpec],
) -> Result<(), CoreError> {
    StagingDownload {
        transport: fetch,
        concurrency: options.concurrency,
        max_attempts: options.max_attempts,
        retry_delay: options.retry_delay,
    }
    .fetch_all(staging_dir, downloads)
    .await
}

async fn collect_warnings(
    manifest: launcraft_pack_format::Manifest,
    old: Option<InstalledState>,
    instance_dir: std::path::PathBuf,
    staging_dir: std::path::PathBuf,
    base_warnings: Vec<String>,
) -> Result<Vec<String>, CoreError> {
    blocking(move || {
        let mut warnings = base_warnings;
        warnings.extend(mod_id_warnings(
            &manifest,
            old.as_ref(),
            &instance_dir,
            &staging_dir,
        ));
        warnings
    })
    .await
}

async fn finish_apply(
    paths: &Paths,
    old: Option<InstalledState>,
    manifest: &launcraft_pack_format::Manifest,
    plan: crate::sync_plan::SyncPlan,
    warnings: Vec<String>,
    same_sequence: bool,
) -> Result<SyncReport, CoreError> {
    let file_ops = plan.ops.len();
    let staging_dir = paths.staging_dir();
    let apply_result = {
        let apply_paths = paths.clone();
        let old = old.clone();
        let new_state = plan.new_state.clone();
        let ops = plan.ops.clone();
        blocking(move || apply_plan(&apply_paths, old.as_ref(), &new_state, &ops)).await?
    };
    if let Err(error) = apply_result {
        drop(remove_dir_if_exists(&staging_dir));
        return fallback(
            old.as_ref(),
            format!("could not apply the modpack update: {error}"),
            error,
        );
    }
    let status = if same_sequence {
        SyncStatus::Repaired {
            sequence: manifest.sequence,
            files: file_ops,
        }
    } else {
        SyncStatus::Updated {
            from: old.as_ref().map(|state| state.sequence),
            to: manifest.sequence,
            added: plan.added,
            updated: plan.updated,
            removed: plan.removed,
        }
    };
    Ok(SyncReport { status, warnings })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| CoreError::SyncState(format!("background sync task failed: {error}")))
}

fn fallback(
    old: Option<&InstalledState>,
    reason: String,
    error: CoreError,
) -> Result<SyncReport, CoreError> {
    match old {
        Some(state) => Ok(unavailable(Some(state.sequence), reason)),
        None => Err(error),
    }
}

fn unavailable(installed_sequence: Option<u64>, reason: String) -> SyncReport {
    SyncReport {
        status: SyncStatus::Unavailable {
            installed_sequence,
            reason,
        },
        warnings: Vec::new(),
    }
}
