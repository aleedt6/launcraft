use std::fs;
use std::path::{Path, PathBuf};

use launcraft_pack_format::FilePolicy;
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, IoResultExt};
use crate::paths::Paths;
use crate::sync_plan::{PlanAction, PlanOp};

pub(crate) const STATE_SCHEMA: u32 = 1;
const JOURNAL_SCHEMA: u32 = 1;

/// What the launcher last installed into the instance (installed.json).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledState {
    pub schema: u32,
    pub sequence: u64,
    pub version: String,
    pub files: Vec<InstalledFile>,
}

/// A file the launcher installed and still manages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFile {
    pub path: String,
    pub sha512: String,
    pub size: u64,
    pub policy: FilePolicy,
}

impl InstalledState {
    pub fn load(paths: &Paths) -> Result<Option<Self>, CoreError> {
        let path = paths.installed_record();
        match fs::read(&path) {
            Ok(bytes) => {
                let state: Self =
                    serde_json::from_slice(&bytes).map_err(|source| CoreError::Json {
                        what: "installed.json",
                        source,
                    })?;
                if state.schema != STATE_SCHEMA {
                    return Err(CoreError::UnsupportedStateSchema(state.schema));
                }
                Ok(Some(state))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(CoreError::Io { path, source }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Journal {
    pub schema: u32,
    pub had_installed: bool,
    pub ops: Vec<JournalOp>,
}

/// Test hook: stops a transaction at a given point and leaves the journal behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CrashPoint {
    AfterOps(usize),
    AfterStateWrite,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum JournalOp {
    Install { target: String },
    Replace { target: String },
    Remove { target: String },
    BackupAndInstall { target: String, moved_to: String },
}

impl From<&PlanOp> for JournalOp {
    fn from(op: &PlanOp) -> Self {
        match op.action {
            PlanAction::Install => Self::Install {
                target: op.target.clone(),
            },
            PlanAction::Replace => Self::Replace {
                target: op.target.clone(),
            },
            PlanAction::Remove => Self::Remove {
                target: op.target.clone(),
            },
            PlanAction::BackupAndInstall => Self::BackupAndInstall {
                target: op.target.clone(),
                moved_to: op.moved_to.clone().unwrap_or_default(),
            },
        }
    }
}

/// Rolls back an interrupted transaction, or removes leftovers of a finished one.
pub(crate) fn recover_interrupted(paths: &Paths) -> Result<(), CoreError> {
    let journal_path = paths.sync_journal();
    let instance = paths.instance_dir();
    let rollback = paths.rollback_dir();
    let bytes = match fs::read(&journal_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            remove_dir_if_exists(&paths.staging_dir())?;
            remove_dir_if_exists(&rollback)?;
            return Ok(());
        }
        Err(source) => {
            return Err(CoreError::Io {
                path: journal_path,
                source,
            });
        }
    };
    let journal: Journal = serde_json::from_slice(&bytes).map_err(|source| CoreError::Json {
        what: "sync journal",
        source,
    })?;
    if journal.schema != JOURNAL_SCHEMA {
        return Err(CoreError::SyncState(format!(
            "unsupported journal schema {}",
            journal.schema
        )));
    }
    for op in journal.ops.iter().rev() {
        match op {
            JournalOp::Install { target } => remove_file_if_exists(&instance.join(target))?,
            JournalOp::Replace { target } | JournalOp::Remove { target } => {
                let backup = rollback.join(target);
                if backup.is_file() {
                    copy_replace(&backup, &instance.join(target))?;
                }
            }
            JournalOp::BackupAndInstall { target, moved_to } => {
                let moved = instance.join(moved_to);
                let target_path = instance.join(target);
                if moved.is_file() {
                    remove_file_if_exists(&target_path)?;
                    if let Some(parent) = target_path.parent() {
                        fs::create_dir_all(parent).at(parent)?;
                    }
                    fs::rename(&moved, &target_path).at(&target_path)?;
                }
            }
        }
    }
    if journal.had_installed {
        let backup = rollback.join("installed.json.bak");
        if backup.is_file() {
            copy_replace(&backup, &paths.installed_record())?;
        }
    } else {
        remove_file_if_exists(&paths.installed_record())?;
    }
    remove_dir_if_exists(&paths.staging_dir())?;
    remove_dir_if_exists(&rollback)?;
    remove_file_if_exists(&journal_path)?;
    Ok(())
}

/// Applies the planned operations; on failure everything is rolled back.
pub(crate) fn apply_plan(
    paths: &Paths,
    old: Option<&InstalledState>,
    new_state: &InstalledState,
    ops: &[PlanOp],
) -> Result<(), CoreError> {
    match apply_plan_inner(paths, old, new_state, ops, None) {
        Ok(()) => Ok(()),
        Err(error) => match recover_interrupted(paths) {
            Ok(()) => Err(error),
            Err(recovery) => Err(recovery),
        },
    }
}

#[cfg(test)]
pub(crate) fn apply_with_simulated_crash(
    paths: &Paths,
    old: Option<&InstalledState>,
    new_state: &InstalledState,
    ops: &[PlanOp],
    crash: CrashPoint,
) -> Result<(), CoreError> {
    apply_plan_inner(paths, old, new_state, ops, Some(crash))
}

fn apply_plan_inner(
    paths: &Paths,
    old: Option<&InstalledState>,
    new_state: &InstalledState,
    ops: &[PlanOp],
    crash: Option<CrashPoint>,
) -> Result<(), CoreError> {
    let instance = paths.instance_dir();
    let staging = paths.staging_dir();
    let rollback = paths.rollback_dir();
    remove_dir_if_exists(&rollback)?;
    fs::create_dir_all(&rollback).at(&rollback)?;
    for op in ops {
        if matches!(op.action, PlanAction::Replace | PlanAction::Remove) {
            let source = instance.join(&op.target);
            if source.is_file() {
                let backup = rollback.join(&op.target);
                if let Some(parent) = backup.parent() {
                    fs::create_dir_all(parent).at(parent)?;
                }
                fs::copy(&source, &backup).at(&backup)?;
            }
        }
    }
    if let Some(state) = old {
        write_atomic(&rollback.join("installed.json.bak"), &state_bytes(state)?)?;
    }
    let journal = Journal {
        schema: JOURNAL_SCHEMA,
        had_installed: old.is_some(),
        ops: ops.iter().map(JournalOp::from).collect(),
    };
    write_atomic(
        &paths.sync_journal(),
        &json_bytes(&journal, "sync journal")?,
    )?;
    if crash == Some(CrashPoint::AfterOps(0)) {
        return Ok(());
    }
    for (index, op) in ops.iter().enumerate() {
        apply_op(&instance, &staging, op)?;
        if crash == Some(CrashPoint::AfterOps(index + 1)) {
            return Ok(());
        }
    }
    write_atomic(&paths.installed_record(), &state_bytes(new_state)?)?;
    if crash == Some(CrashPoint::AfterStateWrite) {
        return Ok(());
    }
    remove_dir_if_exists(&staging)?;
    remove_dir_if_exists(&rollback)?;
    remove_file_if_exists(&paths.sync_journal())?;
    Ok(())
}

fn apply_op(instance: &Path, staging: &Path, op: &PlanOp) -> Result<(), CoreError> {
    let target = instance.join(&op.target);
    match op.action {
        PlanAction::Install | PlanAction::Replace => {
            let staged = staging.join(op.staging.as_deref().unwrap_or(&op.target));
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).at(parent)?;
            }
            remove_file_if_exists(&target)?;
            fs::rename(&staged, &target).at(&target)?;
        }
        PlanAction::BackupAndInstall => {
            let moved_to = op
                .moved_to
                .as_deref()
                .ok_or_else(|| CoreError::SyncState("missing backup destination".to_owned()))?;
            let moved = instance.join(moved_to);
            if let Some(parent) = moved.parent() {
                fs::create_dir_all(parent).at(parent)?;
            }
            if target.exists() {
                fs::rename(&target, &moved).at(&moved)?;
            }
            let staged = staging.join(op.staging.as_deref().unwrap_or(&op.target));
            fs::rename(&staged, &target).at(&target)?;
        }
        PlanAction::Remove => remove_file_if_exists(&target)?,
    }
    Ok(())
}

/// Writes installed.json atomically without touching instance files.
pub(crate) fn save_state(paths: &Paths, state: &InstalledState) -> Result<(), CoreError> {
    write_atomic(&paths.installed_record(), &state_bytes(state)?)
}

fn state_bytes(state: &InstalledState) -> Result<Vec<u8>, CoreError> {
    json_bytes(state, "installed.json")
}

fn json_bytes<T: Serialize>(value: &T, what: &'static str) -> Result<Vec<u8>, CoreError> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|source| CoreError::Json { what, source })?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    let mut temp = path.as_os_str().to_os_string();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    fs::write(&temp, bytes).at(&temp)?;
    fs::rename(&temp, path).at(path)?;
    Ok(())
}

fn copy_replace(source: &Path, dest: &Path) -> Result<(), CoreError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    let mut temp = dest.as_os_str().to_os_string();
    temp.push(".restore");
    let temp = PathBuf::from(temp);
    fs::copy(source, &temp).at(&temp)?;
    fs::rename(&temp, dest).at(dest)?;
    Ok(())
}

pub(crate) fn remove_file_if_exists(path: &Path) -> Result<(), CoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(CoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

pub(crate) fn remove_dir_if_exists(path: &Path) -> Result<(), CoreError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(CoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}
