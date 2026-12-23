use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use launcraft_pack_format::validate_relative_path;
use serde_json::Value;
use url::Url;

use crate::error::CoreError;
use crate::fetch::{ensure_allowed_url, fetch_bytes, is_sha1_lowercase, parse_json};
use crate::fsutil::write_if_changed;
use crate::install::{
    DownloadTask, GameTarget, InstalledGame, Installer, JavaLink, LibraryEntry, Stage,
};
use crate::mojang::{
    self, AssetIndex, FabricLibrary, FabricProfile, JavaManifest, JavaRuntimeEntry, Logging,
    VersionJson, VersionManifest,
};
use crate::platform::{Platform, rules_allow};

pub(crate) struct ResolvedPlan {
    pub game: InstalledGame,
    pub tasks: Vec<DownloadTask>,
    pub directories: Vec<PathBuf>,
    pub links: Vec<JavaLink>,
}

struct Metadata {
    version: VersionJson,
    version_bytes: Vec<u8>,
    fabric: FabricProfile,
    fabric_bytes: Vec<u8>,
    java_entry: JavaRuntimeEntry,
    java_manifest: JavaManifest,
    asset_index: AssetIndex,
    asset_index_bytes: Vec<u8>,
}

struct ResolvedLibrary {
    path: String,
    sha1: String,
    size: Option<u64>,
    url: String,
}

struct MavenCoordinate {
    group: String,
    artifact: String,
    version: String,
    classifier: Option<String>,
    extension: String,
}

impl MavenCoordinate {
    fn parse(name: &str) -> Result<Self, CoreError> {
        let invalid = || CoreError::InvalidMavenCoordinate(name.to_owned());
        let (coordinate, extension) = name.split_once('@').unwrap_or((name, "jar"));
        let (group, artifact, version, classifier) =
            match coordinate.split(':').collect::<Vec<_>>().as_slice() {
                [group, artifact, version] => (*group, *artifact, *version, None),
                [group, artifact, version, classifier] => {
                    (*group, *artifact, *version, Some(*classifier))
                }
                _ => return Err(invalid()),
            };
        let parts = [group, artifact, version, extension]
            .into_iter()
            .chain(classifier)
            .all(valid_maven_part);
        if !parts {
            return Err(invalid());
        }
        Ok(Self {
            group: group.to_owned(),
            artifact: artifact.to_owned(),
            version: version.to_owned(),
            classifier: classifier.map(str::to_owned),
            extension: extension.to_owned(),
        })
    }

    fn key(&self) -> String {
        match &self.classifier {
            Some(classifier) => format!("{}:{}:{classifier}", self.group, self.artifact),
            None => format!("{}:{}", self.group, self.artifact),
        }
    }

    fn path(&self) -> String {
        let classifier = match self.classifier.as_deref() {
            Some(value) => format!("-{value}"),
            None => String::new(),
        };
        format!(
            "{}/{}/{}/{}-{}{classifier}.{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version,
            self.artifact,
            self.version,
            self.extension
        )
    }
}

fn valid_maven_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+'))
}

fn validate_relative(path: &str) -> Result<(), CoreError> {
    validate_relative_path(path).map_err(|reason| CoreError::UnsafePath {
        path: path.to_owned(),
        reason,
    })
}

fn validate_component(value: &str) -> Result<(), CoreError> {
    if value.contains('/') {
        return Err(CoreError::UnsafePath {
            path: value.to_owned(),
            reason: "must be a single path component",
        });
    }
    validate_relative(value)
}

impl Installer {
    pub(crate) async fn resolve(&self, target: &GameTarget) -> Result<ResolvedPlan, CoreError> {
        let metadata = self.load_metadata(target).await?;
        let libraries = self
            .resolve_libraries(&metadata.version, &metadata.fabric)
            .await?;
        let plan = self.build_plan(target, &metadata, &libraries)?;
        self.save_metadata(target, &metadata)?;
        Ok(plan)
    }

    async fn load_metadata(&self, target: &GameTarget) -> Result<Metadata, CoreError> {
        let (version, version_bytes) = self.load_version(target).await?;
        let (fabric, fabric_bytes) = self.load_fabric(target).await?;
        let (java_entry, java_manifest) = self.load_java(&version).await?;
        let asset_index_bytes = fetch_bytes(
            &self.client,
            &version.asset_index.url,
            Some(&version.asset_index.sha1),
            "asset index",
        )
        .await?;
        let asset_index: AssetIndex = parse_json(&asset_index_bytes, "asset index")?;
        Ok(Metadata {
            version,
            version_bytes,
            fabric,
            fabric_bytes,
            java_entry,
            java_manifest,
            asset_index,
            asset_index_bytes,
        })
    }

    async fn load_version(&self, target: &GameTarget) -> Result<(VersionJson, Vec<u8>), CoreError> {
        let manifest_bytes = fetch_bytes(
            &self.client,
            &self.endpoints.version_manifest,
            None,
            "version manifest",
        )
        .await?;
        let manifest: VersionManifest = parse_json(&manifest_bytes, "version manifest")?;
        let summary = manifest
            .versions
            .iter()
            .find(|version| version.id == target.minecraft)
            .ok_or_else(|| CoreError::VersionNotFound(target.minecraft.clone()))?;
        let bytes = fetch_bytes(
            &self.client,
            &summary.url,
            Some(&summary.sha1),
            "version JSON",
        )
        .await?;
        let version: VersionJson = parse_json(&bytes, "version JSON")?;
        Ok((version, bytes))
    }

    async fn load_fabric(
        &self,
        target: &GameTarget,
    ) -> Result<(FabricProfile, Vec<u8>), CoreError> {
        let url = self
            .endpoints
            .fabric_loader_profile(&target.minecraft, &target.fabric_loader);
        let bytes = fetch_bytes(&self.client, &url, None, "Fabric profile").await?;
        let profile: FabricProfile = parse_json(&bytes, "Fabric profile")?;
        if profile.inherits_from != target.minecraft {
            return Err(CoreError::FabricMismatch {
                expected: target.minecraft.clone(),
                found: profile.inherits_from.clone(),
            });
        }
        validate_component(&profile.id)?;
        Ok((profile, bytes))
    }

    async fn load_java(
        &self,
        version: &VersionJson,
    ) -> Result<(JavaRuntimeEntry, JavaManifest), CoreError> {
        let platform_key = self.options.platform.java_index_key().ok_or_else(|| {
            CoreError::UnsupportedJavaPlatform("platform has no Java runtime".to_owned())
        })?;
        let component = &version.java_version.component;
        let index_bytes = fetch_bytes(
            &self.client,
            &self.endpoints.java_runtime_index,
            None,
            "Java runtime index",
        )
        .await?;
        let index: Value = parse_json(&index_bytes, "Java runtime index")?;
        let entry =
            mojang::select_java_entry(&index, platform_key, component).ok_or_else(|| {
                CoreError::UnsupportedJavaPlatform(format!("{platform_key}/{component}"))
            })?;
        let manifest_bytes = fetch_bytes(
            &self.client,
            &entry.manifest.url,
            Some(&entry.manifest.sha1),
            "Java runtime manifest",
        )
        .await?;
        let manifest: JavaManifest = parse_json(&manifest_bytes, "Java runtime manifest")?;
        Ok((entry, manifest))
    }

    async fn resolve_libraries(
        &self,
        version: &VersionJson,
        fabric: &FabricProfile,
    ) -> Result<Vec<ResolvedLibrary>, CoreError> {
        let features = BTreeMap::new();
        let mut libraries = Vec::new();
        let mut positions = HashMap::new();
        for library in &version.libraries {
            let rules = library.rules.as_deref().unwrap_or_default();
            if !rules_allow(rules, self.options.platform, &features) {
                continue;
            }
            let resolved = Self::vanilla_library(library)?;
            let key = MavenCoordinate::parse(&library.name)?.key();
            insert_library(&mut libraries, &mut positions, key, resolved);
        }
        for library in &fabric.libraries {
            let resolved = self.resolve_fabric_library(library).await?;
            let key = MavenCoordinate::parse(&library.name)?.key();
            insert_library(&mut libraries, &mut positions, key, resolved);
        }
        Ok(libraries)
    }

    fn vanilla_library(library: &crate::mojang::Library) -> Result<ResolvedLibrary, CoreError> {
        let coordinate = MavenCoordinate::parse(&library.name)?;
        let artifact = library
            .downloads
            .as_ref()
            .and_then(|downloads| downloads.artifact.as_ref())
            .ok_or_else(|| CoreError::LibraryWithoutArtifact(library.name.clone()))?;
        ensure_allowed_url(&artifact.url)?;
        let path = artifact.path.clone().unwrap_or_else(|| coordinate.path());
        validate_relative(&path)?;
        Ok(ResolvedLibrary {
            path,
            sha1: artifact.sha1.to_ascii_lowercase(),
            size: Some(artifact.size),
            url: artifact.url.clone(),
        })
    }

    async fn resolve_fabric_library(
        &self,
        library: &FabricLibrary,
    ) -> Result<ResolvedLibrary, CoreError> {
        let coordinate = MavenCoordinate::parse(&library.name)?;
        let path = coordinate.path();
        validate_relative(&path)?;
        let base = Url::parse(&library.url).map_err(|_| CoreError::InvalidUrl {
            url: library.url.clone(),
            reason: "not a valid URL",
        })?;
        ensure_allowed_url(base.as_str())?;
        let url = base.join(&path).map_err(|_| CoreError::InvalidUrl {
            url: library.url.clone(),
            reason: "cannot join the artifact path",
        })?;
        ensure_allowed_url(url.as_str())?;
        let sha1 = match &library.sha1 {
            Some(sha1) => {
                let lowered = sha1.to_ascii_lowercase();
                if !is_sha1_lowercase(&lowered) {
                    return Err(CoreError::InvalidMavenChecksum {
                        url: url.to_string(),
                    });
                }
                lowered
            }
            None => self.fetch_maven_sha1(&base, &path).await?,
        };
        Ok(ResolvedLibrary {
            path,
            sha1,
            size: library.size,
            url: url.to_string(),
        })
    }

    async fn fetch_maven_sha1(&self, base: &Url, path: &str) -> Result<String, CoreError> {
        let sha1_path = format!("{path}.sha1");
        let checksum_url = format!("{}{sha1_path}", base.as_str());
        let bytes = fetch_bytes(&self.client, &checksum_url, None, "Maven checksum").await?;
        let checksum = String::from_utf8_lossy(&bytes)
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if is_sha1_lowercase(&checksum) {
            Ok(checksum)
        } else {
            Err(CoreError::InvalidMavenChecksum { url: checksum_url })
        }
    }

    fn build_plan(
        &self,
        target: &GameTarget,
        metadata: &Metadata,
        libraries: &[ResolvedLibrary],
    ) -> Result<ResolvedPlan, CoreError> {
        let runtime = self.paths.runtime_dir();
        let libraries_dir = self.paths.libraries_dir();
        let assets_dir = self.paths.assets_dir();
        let component = &metadata.version.java_version.component;
        validate_component(component)?;
        validate_component(&metadata.version.asset_index.id)?;
        let java_root = self.paths.java_dir(component);

        let mut tasks = Vec::new();
        let java = java_tasks(&metadata.java_manifest, &java_root, self.options.platform)?;
        tasks.extend(java.tasks);
        let directories = java.directories;
        let links = java.links;
        for library in libraries {
            tasks.push(DownloadTask {
                stage: Stage::Libraries,
                url: library.url.clone(),
                sha1: library.sha1.clone(),
                size: library.size,
                dest: libraries_dir.join(&library.path),
                executable: false,
            });
        }
        extend_asset_tasks(
            &mut tasks,
            &self.endpoints.resources_base,
            &assets_dir,
            &metadata.asset_index,
        )?;
        let client = &metadata.version.downloads.client;
        ensure_allowed_url(&client.url)?;
        let client_jar = format!("versions/{0}/{0}.jar", target.minecraft);
        tasks.push(DownloadTask {
            stage: Stage::Client,
            url: client.url.clone(),
            sha1: client.sha1.to_ascii_lowercase(),
            size: Some(client.size),
            dest: runtime.join(&client_jar),
            executable: false,
        });
        let logging_config =
            client_logging_task(&mut tasks, metadata.version.logging.as_ref(), &runtime)?;

        let fabric_id = metadata.fabric.id.clone();
        let game = InstalledGame {
            target: target.clone(),
            fabric_id: fabric_id.clone(),
            main_class: metadata.fabric.main_class.clone(),
            version_json: format!("versions/{0}/{0}.json", target.minecraft),
            fabric_profile: format!("versions/{fabric_id}/{fabric_id}.json"),
            client_jar,
            asset_index: format!("assets/indexes/{}.json", metadata.version.asset_index.id),
            assets_dir: "assets".to_owned(),
            logging_config,
            java_executable: format!(
                "java/{component}/bin/{}",
                self.options.platform.java_executable_name()
            ),
            java_version: metadata.java_entry.version.name.clone(),
            libraries: libraries
                .iter()
                .map(|library| LibraryEntry {
                    path: library.path.clone(),
                    sha1: library.sha1.clone(),
                    size: library.size,
                })
                .collect(),
        };
        Ok(ResolvedPlan {
            game,
            tasks,
            directories,
            links,
        })
    }

    fn save_metadata(&self, target: &GameTarget, metadata: &Metadata) -> Result<(), CoreError> {
        let versions = self.paths.versions_dir();
        let fabric_id = &metadata.fabric.id;
        write_if_changed(
            &versions
                .join(&target.minecraft)
                .join(format!("{}.json", target.minecraft)),
            &metadata.version_bytes,
        )?;
        write_if_changed(
            &versions.join(fabric_id).join(format!("{fabric_id}.json")),
            &metadata.fabric_bytes,
        )?;
        write_if_changed(
            &self
                .paths
                .assets_dir()
                .join("indexes")
                .join(format!("{}.json", metadata.version.asset_index.id)),
            &metadata.asset_index_bytes,
        )?;
        Ok(())
    }
}

fn insert_library(
    libraries: &mut Vec<ResolvedLibrary>,
    positions: &mut HashMap<String, usize>,
    key: String,
    library: ResolvedLibrary,
) {
    if let Some(&index) = positions.get(&key) {
        libraries[index] = library;
    } else {
        positions.insert(key, libraries.len());
        libraries.push(library);
    }
}

fn extend_asset_tasks(
    tasks: &mut Vec<DownloadTask>,
    resources_base: &str,
    assets_dir: &Path,
    asset_index: &AssetIndex,
) -> Result<(), CoreError> {
    let base = resources_base.trim_end_matches('/');
    for object in asset_index.objects.values() {
        if !is_sha1_lowercase(&object.hash) {
            return Err(CoreError::InvalidSha1(object.hash.clone()));
        }
        let prefix = &object.hash[..2];
        let url = format!("{base}/{prefix}/{}", object.hash);
        ensure_allowed_url(&url)?;
        tasks.push(DownloadTask {
            stage: Stage::Assets,
            url,
            sha1: object.hash.clone(),
            size: Some(object.size),
            dest: assets_dir.join("objects").join(prefix).join(&object.hash),
            executable: false,
        });
    }
    Ok(())
}

fn client_logging_task(
    tasks: &mut Vec<DownloadTask>,
    logging: Option<&Logging>,
    runtime: &Path,
) -> Result<Option<String>, CoreError> {
    let Some(file) = logging
        .and_then(|logging| logging.client.as_ref())
        .map(|client| &client.file)
    else {
        return Ok(None);
    };
    validate_component(&file.id)?;
    ensure_allowed_url(&file.url)?;
    let relative = format!("logging/{}", file.id);
    tasks.push(DownloadTask {
        stage: Stage::Logging,
        url: file.url.clone(),
        sha1: file.sha1.to_ascii_lowercase(),
        size: Some(file.size),
        dest: runtime.join(&relative),
        executable: false,
    });
    Ok(Some(relative))
}

struct JavaPlan {
    tasks: Vec<DownloadTask>,
    directories: Vec<PathBuf>,
    links: Vec<JavaLink>,
}

fn java_tasks(
    manifest: &JavaManifest,
    java_root: &Path,
    platform: Platform,
) -> Result<JavaPlan, CoreError> {
    let executable_key = format!("bin/{}", platform.java_executable_name());
    let executable_present = manifest
        .files
        .get(&executable_key)
        .is_some_and(|file| file.kind == "file");
    if !executable_present {
        return Err(CoreError::UnsupportedJavaPlatform(format!(
            "Java runtime has no {executable_key}"
        )));
    }
    let mut tasks = Vec::new();
    let mut directories = Vec::new();
    let mut links = Vec::new();
    for (raw_key, file) in &manifest.files {
        let key = raw_key.replace('\\', "/");
        validate_relative(&key)?;
        let dest = java_root.join(&key);
        match file.kind.as_str() {
            "directory" => directories.push(dest),
            "link" => {
                let target = file
                    .target
                    .as_deref()
                    .ok_or_else(|| CoreError::IncompleteJavaFile(raw_key.clone()))?
                    .replace('\\', "/");
                validate_link_target(&key, &target)?;
                links.push(JavaLink { path: dest, target });
            }
            "file" => {
                let raw = file
                    .downloads
                    .as_ref()
                    .map(|downloads| &downloads.raw)
                    .ok_or_else(|| CoreError::IncompleteJavaFile(raw_key.clone()))?;
                ensure_allowed_url(&raw.url)?;
                tasks.push(DownloadTask {
                    stage: Stage::Java,
                    url: raw.url.clone(),
                    sha1: raw.sha1.to_ascii_lowercase(),
                    size: Some(raw.size),
                    dest,
                    executable: file.executable,
                });
            }
            _ => return Err(CoreError::IncompleteJavaFile(raw_key.clone())),
        }
    }
    Ok(JavaPlan {
        tasks,
        directories,
        links,
    })
}

fn validate_link_target(link_key: &str, target: &str) -> Result<(), CoreError> {
    let unsafe_link = || CoreError::UnsafeJavaLink {
        link: link_key.to_owned(),
        target: target.to_owned(),
    };
    if target.is_empty()
        || target.starts_with('/')
        || target.contains(':')
        || target.chars().any(char::is_control)
    {
        return Err(unsafe_link());
    }
    let mut components: Vec<&str> = link_key.split('/').collect();
    components.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if components.pop().is_none() {
                    return Err(unsafe_link());
                }
            }
            other => components.push(other),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_maven_coordinates_into_paths_and_keys() {
        let plain = MavenCoordinate::parse("net.fabricmc:fabric-loader:0.20.1").expect("valid");
        assert_eq!(plain.key(), "net.fabricmc:fabric-loader");
        assert_eq!(
            plain.path(),
            "net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar"
        );

        let native = MavenCoordinate::parse("org.lwjgl:lwjgl:3.3.3:natives-linux").expect("valid");
        assert_eq!(native.key(), "org.lwjgl:lwjgl:natives-linux");
        assert_eq!(
            native.path(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar"
        );

        let specialized =
            MavenCoordinate::parse("net.fabricmc:sponge-mixin:0.17.5+mixin.0.8.7@zip")
                .expect("valid");
        assert_eq!(
            specialized.path(),
            "net/fabricmc/sponge-mixin/0.17.5+mixin.0.8.7/sponge-mixin-0.17.5+mixin.0.8.7.zip"
        );
    }

    #[test]
    fn rejects_malformed_maven_coordinates() {
        for bad in [
            "",
            "a:b",
            "a:b:c:d:e",
            "a/b:c:1",
            "../x:y:1",
            "a::1",
            "a:b:1:",
        ] {
            assert!(MavenCoordinate::parse(bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn validates_symlink_targets_inside_the_java_root() {
        assert!(validate_link_target("lib/alias", "../bin/java").is_ok());
        assert!(validate_link_target("bin/java", "java").is_ok());
        assert!(validate_link_target("bin/alias", "../../outside").is_err());
        assert!(validate_link_target("bin/alias", "/etc/passwd").is_err());
        assert!(validate_link_target("bin/alias", "../..").is_err());
        assert!(validate_link_target("bin/alias", "C:/Windows").is_err());
        assert!(validate_link_target("bin/alias", "").is_err());
    }
}
