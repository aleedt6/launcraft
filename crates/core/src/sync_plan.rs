use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::Path;

use launcraft_pack_format::{FilePolicy, Manifest, ManifestFile};
use sha2::{Digest, Sha512};

use crate::error::{CoreError, IoResultExt};
use crate::fetch::hex;
use crate::sync_state::{InstalledFile, InstalledState, STATE_SCHEMA};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanAction {
    Install,
    Replace,
    BackupAndInstall,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanOp {
    pub target: String,
    pub staging: Option<String>,
    pub action: PlanAction,
    pub moved_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DownloadSpec {
    pub url: String,
    pub sha512: String,
    pub size: u64,
    pub staging: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SyncPlan {
    pub ops: Vec<PlanOp>,
    pub downloads: Vec<DownloadSpec>,
    pub new_state: InstalledState,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub warnings: Vec<String>,
}

pub(crate) fn build_plan(
    manifest: &Manifest,
    old: Option<&InstalledState>,
    instance_dir: &Path,
) -> Result<SyncPlan, CoreError> {
    let managed: HashMap<&str, &InstalledFile> = old.map_or_else(HashMap::new, |state| {
        state
            .files
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect()
    });
    let mut plan = SyncPlan {
        ops: Vec::new(),
        downloads: Vec::new(),
        new_state: InstalledState {
            schema: STATE_SCHEMA,
            sequence: manifest.sequence,
            version: manifest.version.to_string(),
            files: Vec::new(),
        },
        added: 0,
        updated: 0,
        removed: 0,
        warnings: Vec::new(),
    };
    for file in &manifest.files {
        plan_manifest_file(&mut plan, file, &managed, instance_dir)?;
    }
    plan_removals(&mut plan, manifest, old, instance_dir);
    Ok(plan)
}

fn plan_manifest_file(
    plan: &mut SyncPlan,
    file: &ManifestFile,
    managed: &HashMap<&str, &InstalledFile>,
    instance_dir: &Path,
) -> Result<(), CoreError> {
    let dest = instance_dir.join(&file.path);
    let existing = existing_hash(&dest)?;
    let managed_entry = managed.get(file.path.as_str()).copied();
    if file.policy == FilePolicy::Once {
        if let Some(entry) = managed_entry {
            plan.new_state.files.push(entry.clone());
            return Ok(());
        }
        if existing.is_some() {
            return Ok(());
        }
        plan.downloads.push(download_for(file));
        plan.ops.push(PlanOp {
            target: file.path.clone(),
            staging: Some(file.path.clone()),
            action: PlanAction::Install,
            moved_to: None,
        });
        plan.new_state.files.push(InstalledFile {
            path: file.path.clone(),
            sha512: file.sha512.clone(),
            size: file.size,
            policy: FilePolicy::Once,
        });
        plan.added += 1;
        return Ok(());
    }
    plan.new_state.files.push(InstalledFile {
        path: file.path.clone(),
        sha512: file.sha512.clone(),
        size: file.size,
        policy: FilePolicy::Enforce,
    });
    let matches = existing
        .as_ref()
        .is_some_and(|(hash, size)| hash.eq_ignore_ascii_case(&file.sha512) && *size == file.size);
    if managed_entry.is_some() {
        if matches {
            return Ok(());
        }
        plan.downloads.push(download_for(file));
        let action = if existing.is_some() {
            PlanAction::Replace
        } else {
            PlanAction::Install
        };
        plan.ops.push(PlanOp {
            target: file.path.clone(),
            staging: Some(file.path.clone()),
            action,
            moved_to: None,
        });
        plan.updated += 1;
        return Ok(());
    }
    if existing.is_none() {
        plan.downloads.push(download_for(file));
        plan.ops.push(PlanOp {
            target: file.path.clone(),
            staging: Some(file.path.clone()),
            action: PlanAction::Install,
            moved_to: None,
        });
        plan.added += 1;
    } else if matches {
        plan.added += 1;
    } else {
        let moved_to = unique_backup_path(instance_dir, &file.path);
        plan.warnings.push(format!(
            "{} does not belong to the modpack: moved to {moved_to}",
            file.path
        ));
        plan.downloads.push(download_for(file));
        plan.ops.push(PlanOp {
            target: file.path.clone(),
            staging: Some(file.path.clone()),
            action: PlanAction::BackupAndInstall,
            moved_to: Some(moved_to),
        });
        plan.added += 1;
    }
    Ok(())
}

fn plan_removals(
    plan: &mut SyncPlan,
    manifest: &Manifest,
    old: Option<&InstalledState>,
    instance_dir: &Path,
) {
    let Some(state) = old else {
        return;
    };
    let keep: HashSet<&str> = manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    for entry in &state.files {
        if keep.contains(entry.path.as_str()) || entry.policy != FilePolicy::Enforce {
            continue;
        }
        if instance_dir.join(&entry.path).is_file() {
            plan.ops.push(PlanOp {
                target: entry.path.clone(),
                staging: None,
                action: PlanAction::Remove,
                moved_to: None,
            });
            plan.removed += 1;
        }
    }
}

fn download_for(file: &ManifestFile) -> DownloadSpec {
    DownloadSpec {
        url: file.url.clone(),
        sha512: file.sha512.clone(),
        size: file.size,
        staging: file.path.clone(),
    }
}

fn unique_backup_path(instance_dir: &Path, target: &str) -> String {
    let first = format!("respaldo/{target}");
    if !instance_dir.join(&first).exists() {
        return first;
    }
    let (directory, name) = match target.rsplit_once('/') {
        Some((directory, name)) => (format!("{directory}/"), name),
        None => (String::new(), target),
    };
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    (1..10_000u32)
        .map(|index| format!("respaldo/{directory}{stem}-{index}{extension}"))
        .find(|candidate| !instance_dir.join(candidate).exists())
        .unwrap_or(first)
}

pub(crate) fn sha512_file(path: &Path) -> Result<String, CoreError> {
    let mut file = fs::File::open(path).at(path)?;
    let mut hasher = Sha512::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).at(path)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn existing_hash(path: &Path) -> Result<Option<(String, u64)>, CoreError> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(CoreError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    Ok(Some((sha512_file(path)?, metadata.len())))
}

/// Warns about player-added jars that provide the same Fabric mod as the modpack.
pub(crate) fn mod_id_warnings(
    manifest: &Manifest,
    old: Option<&InstalledState>,
    instance_dir: &Path,
    staging_dir: &Path,
) -> Vec<String> {
    let managed: HashSet<&str> = old.map_or_else(HashSet::new, |state| {
        state.files.iter().map(|file| file.path.as_str()).collect()
    });
    let manifest_paths: HashSet<&str> = manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    let mut pack_ids: HashMap<String, String> = HashMap::new();
    for file in &manifest.files {
        if !file.path.starts_with("mods/") || !file.path.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }
        let staged = staging_dir.join(&file.path);
        let local = if staged.is_file() {
            staged
        } else {
            instance_dir.join(&file.path)
        };
        for id in jar_mod_ids(&local) {
            pack_ids.entry(id).or_insert_with(|| file.path.clone());
        }
    }
    let mut warnings = Vec::new();
    let mods_dir = instance_dir.join("mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return warnings;
    };
    let mut names: Vec<String> = entries
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.to_ascii_lowercase().ends_with(".jar"))
        .collect();
    names.sort();
    for name in names {
        let relative = format!("mods/{name}");
        if managed.contains(relative.as_str()) || manifest_paths.contains(relative.as_str()) {
            continue;
        }
        for id in jar_mod_ids(&mods_dir.join(&name)) {
            if let Some(pack_path) = pack_ids.get(&id) {
                warnings.push(format!(
                    "{relative} also provides the mod \"{id}\" that the modpack installs at {pack_path}; it was left untouched"
                ));
            }
        }
    }
    warnings
}

fn jar_mod_ids(path: &Path) -> Vec<String> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return Vec::new();
    };
    let Ok(mut entry) = archive.by_name("fabric.mod.json") else {
        return Vec::new();
    };
    let mut text = String::new();
    if entry.read_to_string(&mut text).is_err() {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    if let Some(id) = value.get("id").and_then(serde_json::Value::as_str) {
        ids.push(id.to_owned());
    }
    if let Some(provides) = value.get("provides").and_then(serde_json::Value::as_array) {
        for item in provides {
            if let Some(id) = item.as_str() {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}
