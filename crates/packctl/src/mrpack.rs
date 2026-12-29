use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::Path;

use serde::Deserialize;
use zip::ZipArchive;

use crate::config::{ModEntry, PackConfig, validate_file_name};
use crate::error::{IoResultExt, PackctlError};
use crate::modrinth::{ModrinthClient, Version};
use crate::operations::{build_lock, hashes, project_slugs};

/// Summary of an imported Modrinth `.mrpack` export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MrpackReport {
    pub modrinth: usize,
    pub local: usize,
    pub files: usize,
    pub ignored_overrides: usize,
}

#[derive(Debug, Deserialize)]
struct MrpackIndex {
    #[serde(default)]
    dependencies: HashMap<String, String>,
    #[serde(default)]
    files: Vec<MrpackFile>,
}

#[derive(Debug, Deserialize)]
struct MrpackFile {
    path: String,
    hashes: MrpackHashes,
    #[serde(default, rename = "fileSize")]
    file_size: u64,
    #[serde(default)]
    downloads: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MrpackHashes {
    sha1: String,
    sha512: String,
}

type LocalWrites = Vec<(String, Vec<u8>)>;

/// Replaces the pack contents with the mods and files of a Modrinth `.mrpack`.
///
/// Modrinth CDN jars become pinned Modrinth mods, jars that only exist in the
/// overrides (or are not on Modrinth) are copied into `local/`, and other
/// indexed files such as resource packs or shader packs become pinned URL
/// entries. Overrides outside `mods/` (configs, options) are not imported.
pub async fn import_mrpack(
    client: &ModrinthClient,
    mrpack_path: &Path,
    dir: &Path,
    config: &mut PackConfig,
) -> Result<MrpackReport, PackctlError> {
    let archive_file = fs::File::open(mrpack_path).at(mrpack_path)?;
    let mut archive = ZipArchive::new(archive_file).map_err(|error| {
        PackctlError::InvalidMrpack(format!("cannot open the archive: {error}"))
    })?;
    let index = read_index(&mut archive)?;
    let (override_jars, ignored_overrides) = read_overrides(&mut archive)?;
    apply_dependencies(&index, config)?;

    let mod_hashes: Vec<String> = index
        .files
        .iter()
        .filter(|file| is_mod_path(&file.path))
        .map(|file| file.hashes.sha1.to_ascii_lowercase())
        .collect();
    let matched = if mod_hashes.is_empty() {
        HashMap::new()
    } else {
        client.versions_by_hashes(&mod_hashes).await?
    };
    let slugs = project_slugs(client, &matched).await?;
    let (mods, local_writes) =
        collect_entries(client, &index, &matched, &slugs, &override_jars).await?;

    let report = MrpackReport {
        modrinth: count_entries(&mods, |entry| matches!(entry, ModEntry::Modrinth { .. })),
        local: count_entries(&mods, |entry| matches!(entry, ModEntry::Local { .. })),
        files: count_entries(&mods, |entry| matches!(entry, ModEntry::Url { .. })),
        ignored_overrides,
    };
    write_local_files(dir, &local_writes)?;
    config.mods = mods;
    clean_local_dir(dir, &config.mods)?;
    let lock = build_lock(client, dir, config).await?;
    config.save(dir)?;
    lock.save(dir)?;
    Ok(report)
}

fn read_index<A: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<A>,
) -> Result<MrpackIndex, PackctlError> {
    let mut entry = archive.by_name("modrinth.index.json").map_err(|error| {
        PackctlError::InvalidMrpack(format!("modrinth.index.json is missing: {error}"))
    })?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|error| {
        PackctlError::InvalidMrpack(format!("cannot read modrinth.index.json: {error}"))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        PackctlError::InvalidMrpack(format!("invalid modrinth.index.json: {error}"))
    })
}

fn read_overrides<A: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<A>,
) -> Result<(LocalWrites, usize), PackctlError> {
    let mut jars: LocalWrites = Vec::new();
    let mut ignored = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| PackctlError::InvalidMrpack(error.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| PackctlError::InvalidMrpack(error.to_string()))?
            .replace('\\', "/");
        let Some(rest) = name
            .strip_prefix("overrides/")
            .or_else(|| name.strip_prefix("client-overrides/"))
        else {
            continue;
        };
        let Some(filename) = rest.strip_prefix("mods/") else {
            ignored += 1;
            continue;
        };
        if filename.contains('/') || !filename.to_ascii_lowercase().ends_with(".jar") {
            ignored += 1;
            continue;
        }
        validate_file_name(filename)?;
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| PackctlError::InvalidMrpack(format!("cannot read {name}: {error}")))?;
        jars.retain(|(existing, _)| existing != filename);
        jars.push((filename.to_owned(), bytes));
    }
    Ok((jars, ignored))
}

fn apply_dependencies(index: &MrpackIndex, config: &mut PackConfig) -> Result<(), PackctlError> {
    let minecraft = index
        .dependencies
        .get("minecraft")
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            PackctlError::InvalidMrpack(
                "modrinth.index.json has no minecraft dependency".to_owned(),
            )
        })?;
    config.pack.minecraft.clone_from(minecraft);
    if let Some(loader) = index
        .dependencies
        .get("fabric-loader")
        .filter(|value| !value.trim().is_empty())
    {
        config.pack.fabric_loader.clone_from(loader);
    }
    Ok(())
}

fn is_mod_path(path: &str) -> bool {
    path.starts_with("mods/") && path.to_ascii_lowercase().ends_with(".jar")
}

async fn collect_entries(
    client: &ModrinthClient,
    index: &MrpackIndex,
    matched: &HashMap<String, Version>,
    slugs: &HashMap<String, String>,
    override_jars: &[(String, Vec<u8>)],
) -> Result<(Vec<ModEntry>, LocalWrites), PackctlError> {
    let mut mods = Vec::new();
    let mut writes: LocalWrites = Vec::new();
    let mut seen_projects = HashSet::new();
    let mut indexed_jars = HashSet::new();
    for file in &index.files {
        launcraft_pack_format::validate_relative_path(&file.path).map_err(|reason| {
            PackctlError::InvalidMrpack(format!("unsafe path {}: {reason}", file.path))
        })?;
        if is_mod_path(&file.path) {
            let filename = file.path.rsplit('/').next().unwrap_or(&file.path);
            validate_file_name(filename)?;
            indexed_jars.insert(filename.to_owned());
            if let Some(version) = matched.get(&file.hashes.sha1.to_ascii_lowercase()) {
                if let Some(slug) = slugs.get(&version.project_id)
                    && seen_projects.insert(slug.clone())
                {
                    mods.push(ModEntry::Modrinth {
                        project: slug.clone(),
                        version: version.version_number.clone(),
                    });
                }
                continue;
            }
            let bytes = local_mod_bytes(client, file, filename, override_jars).await?;
            verify_hashes(file, &bytes, filename)?;
            push_local(&mut mods, &mut writes, filename, bytes);
        } else {
            let url = download_url(file)?;
            mods.push(ModEntry::Url {
                path: file.path.clone(),
                url: url.to_owned(),
                sha1: file.hashes.sha1.to_ascii_lowercase(),
                sha512: file.hashes.sha512.to_ascii_lowercase(),
                size: file.file_size,
            });
        }
    }
    for (filename, bytes) in override_jars {
        if !indexed_jars.contains(filename) {
            push_local(&mut mods, &mut writes, filename, bytes.clone());
        }
    }
    mods.sort_by(|left, right| entry_order(left).cmp(&entry_order(right)));
    Ok((mods, writes))
}

async fn local_mod_bytes(
    client: &ModrinthClient,
    file: &MrpackFile,
    filename: &str,
    override_jars: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, PackctlError> {
    if let Some((_, bytes)) = override_jars.iter().find(|(name, _)| name == filename) {
        return Ok(bytes.clone());
    }
    client.download(download_url(file)?).await
}

fn download_url(file: &MrpackFile) -> Result<&str, PackctlError> {
    file.downloads
        .first()
        .map(String::as_str)
        .ok_or_else(|| PackctlError::InvalidMrpack(format!("{} has no download URL", file.path)))
}

fn verify_hashes(file: &MrpackFile, bytes: &[u8], filename: &str) -> Result<(), PackctlError> {
    let (sha1, sha512) = hashes(bytes);
    if sha1 != file.hashes.sha1.to_ascii_lowercase()
        || sha512 != file.hashes.sha512.to_ascii_lowercase()
    {
        return Err(PackctlError::InvalidMrpack(format!(
            "{filename} does not match the hashes in modrinth.index.json"
        )));
    }
    Ok(())
}

fn push_local(mods: &mut Vec<ModEntry>, writes: &mut LocalWrites, filename: &str, bytes: Vec<u8>) {
    let path = format!("local/{filename}");
    if mods
        .iter()
        .any(|entry| matches!(entry, ModEntry::Local { path: existing } if *existing == path))
    {
        return;
    }
    writes.push((filename.to_owned(), bytes));
    mods.push(ModEntry::Local { path });
}

fn entry_order(entry: &ModEntry) -> (u8, &str) {
    match entry {
        ModEntry::Modrinth { project, .. } => (0, project),
        ModEntry::Local { path } => (1, path),
        ModEntry::Url { path, .. } => (2, path),
    }
}

fn count_entries(mods: &[ModEntry], predicate: impl Fn(&ModEntry) -> bool) -> usize {
    mods.iter().filter(|entry| predicate(entry)).count()
}

fn write_local_files(dir: &Path, writes: &LocalWrites) -> Result<(), PackctlError> {
    let local_dir = dir.join("local");
    for (filename, bytes) in writes {
        fs::create_dir_all(&local_dir).at(&local_dir)?;
        let target = local_dir.join(filename);
        fs::write(&target, bytes).at(&target)?;
    }
    Ok(())
}

fn clean_local_dir(dir: &Path, mods: &[ModEntry]) -> Result<(), PackctlError> {
    let keep: HashSet<&str> = mods
        .iter()
        .filter_map(|entry| match entry {
            ModEntry::Local { path } => path.strip_prefix("local/"),
            ModEntry::Modrinth { .. } | ModEntry::Url { .. } => None,
        })
        .collect();
    let local_dir = dir.join("local");
    let entries = match fs::read_dir(&local_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(PackctlError::Io {
                path: local_dir,
                source,
            });
        }
    };
    for item in entries {
        let item = item.at(&local_dir)?;
        let path = item.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.is_file() && !keep.contains(name) {
            fs::remove_file(&path).at(&path)?;
        }
    }
    Ok(())
}
