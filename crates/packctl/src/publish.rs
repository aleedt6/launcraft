use std::fs;
use std::io::Cursor;
use std::path::Path;

use semver::Version;

use crate::check::check_pack;
use crate::config::PackConfig;
use crate::error::{IoResultExt, PackctlError};
use crate::github::{GitHubClient, Release};
use crate::lock::{LockedMod, PackLock, read_local_file};
use crate::manifest::build_manifest;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishOutcome {
    pub html_url: String,
    pub tag: String,
    pub sequence: u64,
    pub assets: Vec<String>,
}

/// Signs the manifest and publishes it as a GitHub release: draft first, public last.
pub async fn publish(
    config: &mut PackConfig,
    lock: &PackLock,
    dir: &Path,
    version_text: &str,
    repo: &str,
    key_path: &Path,
    github: &GitHubClient,
) -> Result<PublishOutcome, PackctlError> {
    let version = Version::parse(version_text).map_err(|error| {
        PackctlError::InvalidVersion(version_text.to_owned(), error.to_string())
    })?;
    let problems = check_pack(config, lock);
    if !problems.is_empty() {
        return Err(PackctlError::CheckFailed(problems.join("\n")));
    }
    if repo.trim().is_empty() {
        return Err(PackctlError::InvalidConfig(
            "no repository: set pack.repo in pack.toml or pass --repo owner/repository".to_owned(),
        ));
    }
    let tag = format!("v{version}");
    let manifest = build_manifest(config, lock, &version, repo, &tag)?;
    let manifest_bytes = manifest.to_json()?;
    let signature = sign(&manifest_bytes, key_path)?;
    let body = format!(
        "Launcraft modpack sequence {} for Minecraft {} with Fabric Loader {}.",
        config.pack.sequence, config.pack.minecraft, config.pack.fabric_loader
    );
    let release = github
        .create_draft(&tag, &format!("Modpack {version}"), &body)
        .await?;
    let uploaded =
        match upload_assets(github, &release, lock, dir, &manifest_bytes, &signature).await {
            Ok(assets) => assets,
            Err(error) => {
                drop(github.delete_release(release.id).await);
                return Err(error);
            }
        };
    if let Err(error) = github.make_public(release.id).await {
        drop(github.delete_release(release.id).await);
        return Err(error);
    }
    let sequence = config.pack.sequence;
    config.pack.sequence += 1;
    config.save(dir)?;
    Ok(PublishOutcome {
        html_url: format!("https://github.com/{repo}/releases/tag/{tag}"),
        tag,
        sequence,
        assets: uploaded,
    })
}

fn sign(manifest_bytes: &[u8], key_path: &Path) -> Result<String, PackctlError> {
    let text = fs::read_to_string(key_path).at(key_path)?;
    let key_box = minisign::SecretKeyBox::from_string(&text)
        .map_err(|error| PackctlError::Key(error.to_string()))?;
    let secret_key = key_box.into_unencrypted_secret_key().map_err(|error| {
        PackctlError::Key(format!("cannot open key {}: {error}", key_path.display()))
    })?;
    let signature = minisign::sign(
        None,
        &secret_key,
        Cursor::new(manifest_bytes),
        None,
        Some("Launcraft modpack manifest"),
    )
    .map_err(|error| PackctlError::Key(error.to_string()))?;
    Ok(signature.into_string())
}

async fn upload_assets(
    github: &GitHubClient,
    release: &Release,
    lock: &PackLock,
    dir: &Path,
    manifest_bytes: &[u8],
    signature: &str,
) -> Result<Vec<String>, PackctlError> {
    let mut assets = vec!["pack.json".to_owned(), "pack.json.minisig".to_owned()];
    github
        .upload_asset(release, "pack.json", manifest_bytes, "application/json")
        .await?;
    github
        .upload_asset(
            release,
            "pack.json.minisig",
            signature.as_bytes(),
            "text/plain; charset=utf-8",
        )
        .await?;
    for entry in &lock.mods {
        if let LockedMod::Local { path, filename, .. } = entry {
            let bytes = read_local_file(dir, path)?;
            github
                .upload_asset(release, filename, &bytes, "application/java-archive")
                .await?;
            assets.push(filename.clone());
        }
    }
    Ok(assets)
}
