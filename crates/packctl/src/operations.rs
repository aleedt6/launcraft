use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;

use sha1::{Digest as _, Sha1};
use sha2::Sha512;

use crate::config::{ModEntry, PackConfig, PackMeta, validate_file_name};
use crate::error::{IoResultExt, PackctlError};
use crate::lock::{LOCK_SCHEMA, LockedMod, PackLock, read_local_file};
use crate::modrinth::{ModrinthClient, Version};

/// A pending version change detected by update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub project: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateReport {
    pub changes: Vec<Update>,
    pub applied: bool,
}

pub struct ImportOptions {
    pub name: String,
    pub minecraft: String,
    pub fabric_loader: String,
    pub min_launcher: String,
    pub repo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: usize,
    pub skipped: Vec<String>,
    pub duplicates: Vec<String>,
}

/// Newest Fabric version for a Minecraft version, preferring stable releases.
pub fn latest_compatible<'a>(versions: &'a [Version], minecraft: &str) -> Option<&'a Version> {
    let compatible: Vec<&Version> = versions
        .iter()
        .filter(|version| version.is_compatible(minecraft))
        .collect();
    let releases: Vec<&Version> = compatible
        .iter()
        .copied()
        .filter(|version| version.version_type == "release")
        .collect();
    let pool = if releases.is_empty() {
        compatible
    } else {
        releases
    };
    pool.into_iter()
        .max_by(|left, right| left.date_published.cmp(&right.date_published))
}

pub async fn build_lock(
    client: &ModrinthClient,
    dir: &Path,
    config: &PackConfig,
) -> Result<PackLock, PackctlError> {
    let mut mods = Vec::with_capacity(config.mods.len());
    for entry in &config.mods {
        mods.push(resolve_entry(client, dir, config, entry).await?);
    }
    Ok(PackLock {
        schema: LOCK_SCHEMA,
        mods,
    })
}

async fn resolve_entry(
    client: &ModrinthClient,
    dir: &Path,
    config: &PackConfig,
    entry: &ModEntry,
) -> Result<LockedMod, PackctlError> {
    match entry {
        ModEntry::Modrinth { project, version } => {
            resolve_modrinth(client, &config.pack.minecraft, project, version).await
        }
        ModEntry::Local { path } => resolve_local(dir, path),
        ModEntry::Url {
            path,
            url,
            sha1,
            sha512,
            size,
        } => Ok(LockedMod::Url {
            path: path.clone(),
            url: url.clone(),
            sha1: sha1.clone(),
            sha512: sha512.clone(),
            size: *size,
        }),
    }
}

async fn resolve_modrinth(
    client: &ModrinthClient,
    minecraft: &str,
    project: &str,
    version: &str,
) -> Result<LockedMod, PackctlError> {
    let found_project = client.project(project).await?;
    let versions = client.versions(&found_project.id).await?;
    let matching: Vec<&Version> = versions
        .iter()
        .filter(|item| item.version_number == version || item.id == version)
        .collect();
    if matching.is_empty() {
        return Err(PackctlError::UnknownVersion {
            project: found_project.slug.clone(),
            version: version.to_owned(),
        });
    }
    let found = matching
        .into_iter()
        .find(|item| item.is_compatible(minecraft))
        .ok_or_else(|| {
            PackctlError::NoCompatibleVersion(found_project.slug.clone(), minecraft.to_owned())
        })?;
    let file = found.primary_file()?.clone();
    validate_file_name(&file.filename)?;
    let mut requires = Vec::new();
    for dependency in &found.dependencies {
        if dependency.dependency_type != "required" {
            continue;
        }
        if let Some(project_id) = &dependency.project_id {
            requires.push(project_id.clone());
        } else if let Some(version_id) = &dependency.version_id {
            requires.push(client.version(version_id).await?.project_id);
        }
    }
    requires.sort();
    requires.dedup();
    Ok(LockedMod::Modrinth {
        project_id: found_project.id,
        project: found_project.slug,
        version_id: found.id.clone(),
        version: found.version_number.clone(),
        filename: file.filename,
        url: file.url,
        sha1: file.hashes.sha1.to_ascii_lowercase(),
        sha512: file.hashes.sha512.to_ascii_lowercase(),
        size: file.size,
        requires,
    })
}

fn resolve_local(dir: &Path, relative: &str) -> Result<LockedMod, PackctlError> {
    let bytes = read_local_file(dir, relative)?;
    let filename = relative
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(relative)
        .to_owned();
    validate_file_name(&filename)?;
    let (sha1, sha512) = hashes(&bytes);
    Ok(LockedMod::Local {
        path: relative.to_owned(),
        filename,
        sha1,
        sha512,
        size: bytes.len() as u64,
    })
}

pub fn hashes(bytes: &[u8]) -> (String, String) {
    (hex(&Sha1::digest(bytes)), hex(&Sha512::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

fn choose_version(
    versions: &[Version],
    minecraft: &str,
    project: &str,
    wanted: Option<&str>,
) -> Result<Version, PackctlError> {
    match wanted {
        Some(wanted) => {
            let matching: Vec<&Version> = versions
                .iter()
                .filter(|item| item.version_number == wanted || item.id == wanted)
                .collect();
            if matching.is_empty() {
                return Err(PackctlError::UnknownVersion {
                    project: project.to_owned(),
                    version: wanted.to_owned(),
                });
            }
            matching
                .into_iter()
                .find(|item| item.is_compatible(minecraft))
                .cloned()
                .ok_or_else(|| {
                    PackctlError::NoCompatibleVersion(project.to_owned(), minecraft.to_owned())
                })
        }
        None => latest_compatible(versions, minecraft)
            .cloned()
            .ok_or_else(|| {
                PackctlError::NoCompatibleVersion(project.to_owned(), minecraft.to_owned())
            }),
    }
}

async fn push_required_dependencies(
    client: &ModrinthClient,
    version: &Version,
    queue: &mut VecDeque<(String, Option<String>)>,
) -> Result<(), PackctlError> {
    for dependency in &version.dependencies {
        if dependency.dependency_type != "required" {
            continue;
        }
        let project_id = match (&dependency.project_id, &dependency.version_id) {
            (Some(project_id), _) => project_id.clone(),
            (None, Some(version_id)) => client.version(version_id).await?.project_id,
            (None, None) => continue,
        };
        queue.push_back((project_id, dependency.version_id.clone()));
    }
    Ok(())
}

fn upsert_modrinth(config: &mut PackConfig, slug: &str, version_number: &str) -> bool {
    if let Some(entry) = config
        .mods
        .iter_mut()
        .find(|entry| matches!(entry, ModEntry::Modrinth { project, .. } if project == slug))
    {
        if let ModEntry::Modrinth { version, .. } = entry {
            version_number.clone_into(version);
        }
        return false;
    }
    config.mods.push(ModEntry::Modrinth {
        project: slug.to_owned(),
        version: version_number.to_owned(),
    });
    true
}

async fn known_projects(
    client: &ModrinthClient,
    config: &PackConfig,
    lock: &PackLock,
) -> Result<HashMap<String, String>, PackctlError> {
    let mut known = HashMap::new();
    for entry in &config.mods {
        let ModEntry::Modrinth { project, version } = entry else {
            continue;
        };
        let from_lock = lock.mods.iter().find_map(|item| match item {
            LockedMod::Modrinth {
                project_id,
                project: name,
                version: pinned,
                ..
            } if name == project && pinned == version => Some(project_id.clone()),
            _ => None,
        });
        if let Some(project_id) = from_lock {
            known.insert(project_id, project.clone());
        } else {
            let found = client.project(project).await?;
            known.insert(found.id, found.slug);
        }
    }
    Ok(known)
}

async fn add_missing_dependencies(
    client: &ModrinthClient,
    config: &mut PackConfig,
    known: &mut HashMap<String, String>,
    seeds: &[Version],
    messages: &mut Vec<String>,
) -> Result<(), PackctlError> {
    let mut queue = VecDeque::new();
    for version in seeds {
        push_required_dependencies(client, version, &mut queue).await?;
    }
    while let Some((project_id, preferred_version)) = queue.pop_front() {
        if known.contains_key(&project_id) {
            continue;
        }
        let project = client.project(&project_id).await?;
        let versions = client.versions(&project.id).await?;
        let candidate = match preferred_version {
            Some(version_id) => {
                let exact = client.version(&version_id).await?;
                if exact.is_compatible(&config.pack.minecraft) {
                    exact
                } else {
                    choose_version(&versions, &config.pack.minecraft, &project.slug, None)?
                }
            }
            None => choose_version(&versions, &config.pack.minecraft, &project.slug, None)?,
        };
        upsert_modrinth(config, &project.slug, &candidate.version_number);
        known.insert(project.id.clone(), project.slug.clone());
        messages.push(format!(
            "added dependency {} {}",
            project.slug, candidate.version_number
        ));
        push_required_dependencies(client, &candidate, &mut queue).await?;
    }
    Ok(())
}

fn looks_like_local(spec: &str) -> bool {
    spec.to_ascii_lowercase().ends_with(".jar")
        || spec.contains('/')
        || spec.contains('\\')
        || Path::new(spec).exists()
}

/// Adds or updates a mod from Modrinth (with required dependencies) or from a local jar.
pub async fn add_mod(
    client: &ModrinthClient,
    dir: &Path,
    config: &mut PackConfig,
    spec: &str,
) -> Result<Vec<String>, PackctlError> {
    let lock = PackLock::load(dir)?;
    let mut messages = Vec::new();
    if looks_like_local(spec) {
        add_local(dir, config, spec, &mut messages)?;
    } else {
        let (project_ref, wanted) = match spec.split_once('@') {
            Some((project, version)) => (project, Some(version)),
            None => (spec, None),
        };
        if project_ref.is_empty() || wanted == Some("") {
            return Err(PackctlError::InvalidSpec(spec.to_owned()));
        }
        let project = client.project(project_ref).await?;
        let versions = client.versions(&project.id).await?;
        let chosen = choose_version(&versions, &config.pack.minecraft, &project.slug, wanted)?;
        let mut known = known_projects(client, config, &lock).await?;
        let existed = config.mods.iter().any(
            |entry| matches!(entry, ModEntry::Modrinth { project: name, .. } if *name == project.slug),
        );
        upsert_modrinth(config, &project.slug, &chosen.version_number);
        known.insert(project.id.clone(), project.slug.clone());
        messages.push(format!(
            "{} {} {}",
            if existed { "updated" } else { "added" },
            project.slug,
            chosen.version_number
        ));
        add_missing_dependencies(client, config, &mut known, &[chosen], &mut messages).await?;
    }
    let new_lock = build_lock(client, dir, config).await?;
    config.save(dir)?;
    new_lock.save(dir)?;
    Ok(messages)
}

fn add_local(
    dir: &Path,
    config: &mut PackConfig,
    source: &str,
    messages: &mut Vec<String>,
) -> Result<(), PackctlError> {
    let source_path = Path::new(source);
    let bytes = fs::read(source_path).at(source_path)?;
    let filename = source_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| PackctlError::InvalidSpec(source.to_owned()))?
        .to_owned();
    validate_file_name(&filename)?;
    let relative = format!("local/{filename}");
    let target = dir.join(&relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    fs::write(&target, &bytes).at(&target)?;
    let existed = config
        .mods
        .iter()
        .any(|entry| matches!(entry, ModEntry::Local { path } if *path == relative));
    if !existed {
        config.mods.push(ModEntry::Local { path: relative });
    }
    messages.push(format!(
        "{} local {filename}",
        if existed { "updated" } else { "added" }
    ));
    Ok(())
}

/// Removes a mod from pack.toml and pack.lock.json without network access.
pub fn remove_mod(
    dir: &Path,
    config: &mut PackConfig,
    target: &str,
) -> Result<Vec<String>, PackctlError> {
    let mut lock = PackLock::load(dir)?;
    let before = config.mods.len();
    config.mods.retain(|entry| match entry {
        ModEntry::Modrinth { project, .. } => project != target,
        ModEntry::Local { path } => {
            path != target
                && Path::new(path).file_name().and_then(|name| name.to_str()) != Some(target)
        }
        ModEntry::Url { path, .. } => {
            path != target
                && Path::new(path).file_name().and_then(|name| name.to_str()) != Some(target)
        }
    });
    if config.mods.len() == before {
        return Err(PackctlError::ModNotFound(target.to_owned()));
    }
    lock.mods.retain(|entry| match entry {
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
        LockedMod::Url { path, .. } => config
            .mods
            .iter()
            .any(|item| matches!(item, ModEntry::Url { path: pinned, .. } if pinned == path)),
    });
    let remaining: HashSet<&str> = lock.mods.iter().filter_map(LockedMod::project_id).collect();
    let mut messages = vec![format!("removed {target}")];
    for entry in &lock.mods {
        if entry
            .requires()
            .iter()
            .any(|required| !remaining.contains(required.as_str()))
        {
            messages.push(format!(
                "warning: {} still requires a removed dependency",
                entry.filename()
            ));
        }
    }
    config.save(dir)?;
    lock.save(dir)?;
    Ok(messages)
}

/// Lists newer compatible versions and optionally applies them with their new dependencies.
pub async fn update_mods(
    client: &ModrinthClient,
    dir: &Path,
    config: &mut PackConfig,
    apply: bool,
) -> Result<UpdateReport, PackctlError> {
    let lock = PackLock::load(dir)?;
    let mut updates = Vec::new();
    let mut chosen = Vec::new();
    for entry in &config.mods {
        let ModEntry::Modrinth { project, version } = entry else {
            continue;
        };
        let found = client.project(project).await?;
        let versions = client.versions(&found.id).await?;
        let Some(latest) = latest_compatible(&versions, &config.pack.minecraft) else {
            continue;
        };
        if latest.version_number != *version {
            updates.push(Update {
                project: found.slug.clone(),
                from: version.clone(),
                to: latest.version_number.clone(),
            });
            if apply {
                chosen.push((found.slug, latest.clone()));
            }
        }
    }
    let applied = apply && !updates.is_empty();
    if applied {
        let mut known = known_projects(client, config, &lock).await?;
        let mut messages = Vec::new();
        for (slug, version) in &chosen {
            upsert_modrinth(config, slug, &version.version_number);
        }
        let seeds: Vec<Version> = chosen.into_iter().map(|(_, version)| version).collect();
        add_missing_dependencies(client, config, &mut known, &seeds, &mut messages).await?;
        let new_lock = build_lock(client, dir, config).await?;
        config.save(dir)?;
        new_lock.save(dir)?;
    }
    Ok(UpdateReport {
        changes: updates,
        applied,
    })
}

/// Imports every Modrinth-matched jar of a Modrinth App instance into a new pack project.
pub async fn import_instance(
    client: &ModrinthClient,
    instance_dir: &Path,
    dest_dir: &Path,
    options: ImportOptions,
) -> Result<ImportReport, PackctlError> {
    let mods_dir = instance_dir.join("mods");
    let mut jars: Vec<(String, String)> = Vec::new();
    for item in fs::read_dir(&mods_dir).at(&mods_dir)? {
        let path = item.at(&mods_dir)?.path();
        if !path.is_file()
            || path.extension().and_then(|extension| extension.to_str()) != Some("jar")
        {
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| PackctlError::InvalidSpec(path.display().to_string()))?
            .to_owned();
        let bytes = fs::read(&path).at(&path)?;
        jars.push((filename, hex(&Sha1::digest(&bytes))));
    }
    jars.sort();
    let hashes: Vec<String> = jars.iter().map(|(_, hash)| hash.clone()).collect();
    let matched = client.versions_by_hashes(&hashes).await?;
    let slugs = project_slugs(client, &matched).await?;
    let (mods, skipped, duplicates) = select_imported(&jars, &matched, &slugs, &options.minecraft);
    let config = PackConfig {
        pack: PackMeta {
            name: options.name,
            minecraft: options.minecraft,
            fabric_loader: options.fabric_loader,
            min_launcher: options.min_launcher,
            sequence: 1,
            repo: options.repo,
        },
        mods,
    };
    fs::create_dir_all(dest_dir).at(dest_dir)?;
    let lock = build_lock(client, dest_dir, &config).await?;
    let imported = config.mods.len();
    config.save(dest_dir)?;
    lock.save(dest_dir)?;
    Ok(ImportReport {
        imported,
        skipped,
        duplicates,
    })
}

pub(crate) async fn project_slugs(
    client: &ModrinthClient,
    matched: &HashMap<String, Version>,
) -> Result<HashMap<String, String>, PackctlError> {
    let mut ids: Vec<String> = matched
        .values()
        .map(|version| version.project_id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    Ok(client
        .projects(&ids)
        .await?
        .into_iter()
        .map(|project| (project.id, project.slug))
        .collect())
}

fn select_imported(
    jars: &[(String, String)],
    matched: &HashMap<String, Version>,
    slugs: &HashMap<String, String>,
    minecraft: &str,
) -> (Vec<ModEntry>, Vec<String>, Vec<String>) {
    let mut skipped = Vec::new();
    let mut duplicates = Vec::new();
    let mut chosen: HashMap<String, Version> = HashMap::new();
    for (filename, hash) in jars {
        let Some(version) = matched.get(hash) else {
            skipped.push(filename.clone());
            continue;
        };
        let Some(slug) = slugs.get(&version.project_id) else {
            skipped.push(filename.clone());
            continue;
        };
        if chosen.contains_key(slug) {
            duplicates.push(filename.clone());
            continue;
        }
        if !version.is_compatible(minecraft) {
            skipped.push(filename.clone());
            continue;
        }
        chosen.insert(slug.clone(), version.clone());
    }
    let mut mods: Vec<ModEntry> = chosen
        .into_iter()
        .map(|(slug, version)| ModEntry::Modrinth {
            project: slug,
            version: version.version_number,
        })
        .collect();
    mods.sort_by(|left, right| {
        left.modrinth()
            .map(|(p, _)| p)
            .cmp(&right.modrinth().map(|(p, _)| p))
    });
    (mods, skipped, duplicates)
}
