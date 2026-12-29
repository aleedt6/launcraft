use launcraft_pack_format::{FilePolicy, Manifest, ManifestFile, SCHEMA_VERSION};
use semver::Version;
use url::form_urlencoded;

use crate::config::PackConfig;
use crate::error::PackctlError;
use crate::lock::{LockedMod, PackLock};

/// Builds and validates the signed-ready manifest for a release.
pub fn build_manifest(
    config: &PackConfig,
    lock: &PackLock,
    version: &Version,
    repo: &str,
    tag: &str,
) -> Result<Manifest, PackctlError> {
    let min_launcher = Version::parse(&config.pack.min_launcher).map_err(|error| {
        PackctlError::InvalidConfig(format!(
            "min_launcher \"{}\" is not a semantic version: {error}",
            config.pack.min_launcher
        ))
    })?;
    let mut files = Vec::with_capacity(lock.mods.len());
    for entry in &lock.mods {
        let url = match entry {
            LockedMod::Modrinth { url, .. } | LockedMod::Url { url, .. } => url.clone(),
            LockedMod::Local { filename, .. } => format!(
                "https://github.com/{repo}/releases/download/{tag}/{}",
                form_urlencoded::byte_serialize(filename.as_bytes()).collect::<String>()
            ),
        };
        files.push(ManifestFile {
            path: entry.manifest_path(),
            sha512: entry.sha512().to_owned(),
            size: entry.size(),
            url,
            policy: FilePolicy::Enforce,
        });
    }
    let manifest = Manifest {
        schema: SCHEMA_VERSION,
        sequence: config.pack.sequence,
        version: version.clone(),
        minecraft: config.pack.minecraft.clone(),
        fabric_loader: config.pack.fabric_loader.clone(),
        min_launcher,
        files,
    };
    manifest.validate()?;
    Ok(manifest)
}
