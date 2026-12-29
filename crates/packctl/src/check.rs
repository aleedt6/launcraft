use std::collections::HashSet;

use semver::Version;

use crate::config::{ModEntry, PackConfig};
use crate::error::PackctlError;
use crate::lock::{LOCK_SCHEMA, LockedMod, PackLock};
use crate::manifest::build_manifest;

/// Validates pack.toml against pack.lock.json without network access.
pub fn check_pack(config: &PackConfig, lock: &PackLock) -> Vec<String> {
    let mut problems = Vec::new();
    if config.pack.name.trim().is_empty() {
        problems.push("pack.name is empty".to_owned());
    }
    if lock.schema != LOCK_SCHEMA {
        problems.push(format!(
            "pack.lock.json schema {} is not supported (expected {LOCK_SCHEMA})",
            lock.schema
        ));
    }
    check_membership(config, lock, &mut problems);
    check_dependencies(lock, &mut problems);
    check_hashes(lock, &mut problems);
    match build_manifest(
        config,
        lock,
        &Version::new(0, 0, 0),
        "check/check",
        "v0.0.0",
    ) {
        Ok(_) => {}
        Err(PackctlError::Manifest(error)) => {
            problems.push(format!("manifest is invalid: {error}"));
        }
        Err(other) => problems.push(other.to_string()),
    }
    problems
}

fn check_membership(config: &PackConfig, lock: &PackLock, problems: &mut Vec<String>) {
    let mut seen = HashSet::new();
    for entry in &config.mods {
        match entry {
            ModEntry::Modrinth { project, version } => {
                if !seen.insert(project.to_lowercase()) {
                    problems.push(format!(
                        "mod \"{project}\" is listed more than once in pack.toml"
                    ));
                }
                let resolved = lock.mods.iter().any(|entry| {
                    matches!(entry, LockedMod::Modrinth { project: name, version: locked, .. }
                        if name == project && locked == version)
                });
                if !resolved {
                    problems.push(format!(
                        "{project} {version} is not resolved in pack.lock.json; run packctl add {project} or packctl update --apply"
                    ));
                }
            }
            ModEntry::Local { path } => {
                let resolved = lock
                    .mods
                    .iter()
                    .any(|entry| matches!(entry, LockedMod::Local { path: locked, .. } if locked == path));
                if !resolved {
                    problems.push(format!(
                        "local file {path} is not resolved in pack.lock.json; run packctl add {path}"
                    ));
                }
            }
            ModEntry::Url {
                path, sha512, sha1, ..
            } => {
                let resolved = lock.mods.iter().any(|entry| {
                    matches!(entry, LockedMod::Url { path: locked, sha512: locked_512, sha1: locked_1, .. }
                        if locked == path && locked_512 == sha512 && locked_1 == sha1)
                });
                if !resolved {
                    problems.push(format!(
                        "file {path} is not resolved in pack.lock.json; run packctl check"
                    ));
                }
            }
        }
    }
    for entry in &lock.mods {
        let expected = match entry {
            LockedMod::Modrinth {
                project, version, ..
            } => config.mods.iter().any(|item| {
                matches!(item, ModEntry::Modrinth { project: name, version: pinned }
                    if name == project && pinned == version)
            }),
            LockedMod::Local { path, .. } => config
                .mods
                .iter()
                .any(|item| matches!(item, ModEntry::Local { path: pinned } if pinned == path)),
            LockedMod::Url { path, sha512, .. } => config.mods.iter().any(|item| {
                matches!(item, ModEntry::Url { path: pinned, sha512: pinned_512, .. }
                    if pinned == path && pinned_512 == sha512)
            }),
        };
        if !expected {
            problems.push(format!(
                "pack.lock.json contains {} which is not in pack.toml",
                entry.filename()
            ));
        }
    }
}

fn check_dependencies(lock: &PackLock, problems: &mut Vec<String>) {
    let present: HashSet<&str> = lock.mods.iter().filter_map(LockedMod::project_id).collect();
    for entry in &lock.mods {
        for required in entry.requires() {
            if !present.contains(required.as_str()) {
                problems.push(format!(
                    "{} requires Modrinth project {required}, which is not in the pack",
                    entry.filename()
                ));
            }
        }
    }
}

fn check_hashes(lock: &PackLock, problems: &mut Vec<String>) {
    for entry in &lock.mods {
        let (sha1, sha512) = match entry {
            LockedMod::Modrinth { sha1, sha512, .. }
            | LockedMod::Local { sha1, sha512, .. }
            | LockedMod::Url { sha1, sha512, .. } => (sha1, sha512),
        };
        let valid_sha1 = sha1.len() == 40 && sha1.bytes().all(|byte| byte.is_ascii_hexdigit());
        let valid_sha512 = sha512.len() == 128
            && sha512
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase());
        if !valid_sha1 || !valid_sha512 {
            problems.push(format!("{} has an invalid hash", entry.filename()));
        }
    }
}
