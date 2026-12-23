use std::collections::BTreeMap;

use serde::Deserialize;

use crate::platform::Rule;

#[derive(Debug, Clone, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<VersionSummary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionSummary {
    pub id: String,
    pub url: String,
    pub sha1: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionJson {
    pub libraries: Vec<Library>,
    pub downloads: VersionDownloads,
    #[serde(rename = "assetIndex")]
    pub asset_index: AssetIndexRef,
    #[serde(rename = "javaVersion")]
    pub java_version: JavaVersion,
    pub logging: Option<Logging>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionDownloads {
    pub client: Artifact,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Artifact {
    pub path: Option<String>,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaVersion {
    pub component: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Logging {
    pub client: Option<LoggingClient>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoggingClient {
    pub file: LoggingFile,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoggingFile {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub rules: Option<Vec<Rule>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LibraryDownloads {
    pub artifact: Option<Artifact>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FabricProfile {
    pub id: String,
    #[serde(rename = "inheritsFrom")]
    pub inherits_from: String,
    #[serde(rename = "mainClass")]
    pub main_class: String,
    #[serde(default)]
    pub libraries: Vec<FabricLibrary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FabricLibrary {
    pub name: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndex {
    pub objects: BTreeMap<String, AssetObject>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeEntry {
    pub version: JavaRuntimeVersion,
    pub manifest: JavaRuntimeManifestRef,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeVersion {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRuntimeManifestRef {
    pub url: String,
    pub sha1: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaManifest {
    pub files: BTreeMap<String, JavaFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaFile {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub executable: bool,
    pub target: Option<String>,
    pub downloads: Option<JavaDownloads>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaDownloads {
    pub raw: JavaRawDownload,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JavaRawDownload {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

/// Looks up the first Java runtime entry for a platform and component.
pub fn select_java_entry(
    index: &serde_json::Value,
    platform_key: &str,
    component: &str,
) -> Option<JavaRuntimeEntry> {
    let entries = index.get(platform_key)?.get(component)?.as_array()?;
    serde_json::from_value(entries.first()?.clone()).ok()
}
