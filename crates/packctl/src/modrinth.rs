use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::error::PackctlError;

pub const USER_AGENT: &str = concat!("Launcraft-packctl/", env!("CARGO_PKG_VERSION"));

/// A Modrinth project.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub slug: String,
}

/// A Modrinth version, pinned by id.
#[derive(Debug, Clone, Deserialize)]
#[expect(
    clippy::struct_field_names,
    reason = "matches the Modrinth API field names"
)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    pub version_type: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub date_published: String,
    #[serde(default)]
    pub files: Vec<VersionFile>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionFile {
    pub hashes: FileHashes,
    pub url: String,
    pub filename: String,
    pub size: u64,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileHashes {
    pub sha1: String,
    pub sha512: String,
}

#[derive(Debug, Clone, Deserialize)]
#[expect(
    clippy::struct_field_names,
    reason = "matches the Modrinth API field names"
)]
pub struct Dependency {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub dependency_type: String,
}

impl Version {
    pub fn is_compatible(&self, minecraft: &str) -> bool {
        self.loaders.iter().any(|loader| loader == "fabric")
            && self.game_versions.iter().any(|game| game == minecraft)
    }

    pub fn primary_file(&self) -> Result<&VersionFile, PackctlError> {
        self.files
            .iter()
            .find(|file| file.primary)
            .or_else(|| self.files.first())
            .ok_or_else(|| PackctlError::Service {
                service: "Modrinth",
                url: format!("version {}", self.id),
                status: 200,
                message: "the version has no files".to_owned(),
            })
    }
}

/// Client for the public Modrinth API.
#[derive(Clone)]
pub struct ModrinthClient {
    http: reqwest::Client,
    base: String,
}

impl ModrinthClient {
    pub fn new(base: impl Into<String>) -> Result<Self, PackctlError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|source| PackctlError::Http {
                url: "HTTP client".to_owned(),
                source,
            })?;
        Ok(Self {
            http,
            base: base.into().trim_end_matches('/').to_owned(),
        })
    }

    pub fn production() -> Result<Self, PackctlError> {
        Self::new("https://api.modrinth.com")
    }

    pub async fn project(&self, id_or_slug: &str) -> Result<Project, PackctlError> {
        let url = format!("{}/v2/project/{}", self.base, encode(id_or_slug));
        decode(self.http.get(&url).send().await, &url).await
    }

    pub async fn projects(&self, ids: &[String]) -> Result<Vec<Project>, PackctlError> {
        let url = format!("{}/v2/projects", self.base);
        let ids_json = serde_json::to_string(ids).map_err(|source| PackctlError::Json {
            what: "project ids",
            source,
        })?;
        decode(
            self.http.get(&url).query(&[("ids", ids_json)]).send().await,
            &url,
        )
        .await
    }

    pub async fn versions(&self, id_or_slug: &str) -> Result<Vec<Version>, PackctlError> {
        let url = format!("{}/v2/project/{}/version", self.base, encode(id_or_slug));
        decode(self.http.get(&url).send().await, &url).await
    }

    pub async fn version(&self, id: &str) -> Result<Version, PackctlError> {
        let url = format!("{}/v2/version/{}", self.base, encode(id));
        decode(self.http.get(&url).send().await, &url).await
    }

    pub async fn versions_by_hashes(
        &self,
        hashes: &[String],
    ) -> Result<HashMap<String, Version>, PackctlError> {
        let url = format!("{}/v2/version_files", self.base);
        let body = serde_json::json!({ "hashes": hashes, "algorithm": "sha1" });
        decode(self.http.post(&url).json(&body).send().await, &url).await
    }

    /// Downloads a file linked from the Modrinth API (for example a CDN jar).
    pub(crate) async fn download(&self, url: &str) -> Result<Vec<u8>, PackctlError> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|source| PackctlError::Http {
                url: url.to_owned(),
                source,
            })?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|source| PackctlError::Http {
                url: url.to_owned(),
                source,
            })?;
        if !status.is_success() {
            return Err(PackctlError::Service {
                service: "download",
                url: url.to_owned(),
                status: status.as_u16(),
                message: String::new(),
            });
        }
        Ok(bytes.to_vec())
    }
}

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

async fn decode<T: DeserializeOwned>(
    response: Result<reqwest::Response, reqwest::Error>,
    url: &str,
) -> Result<T, PackctlError> {
    let response = response.map_err(|source| PackctlError::Http {
        url: url.to_owned(),
        source,
    })?;
    let status = response.status();
    let text = response.text().await.map_err(|source| PackctlError::Http {
        url: url.to_owned(),
        source,
    })?;
    if !status.is_success() {
        return Err(PackctlError::Service {
            service: "Modrinth",
            url: url.to_owned(),
            status: status.as_u16(),
            message: summary(&text),
        });
    }
    serde_json::from_str(&text).map_err(|source| PackctlError::Json {
        what: "Modrinth response",
        source,
    })
}

/// Truncates an error body for display.
pub(crate) fn summary(text: &str) -> String {
    let mut short: String = text.chars().take(200).collect();
    if text.chars().count() > 200 {
        short.push('…');
    }
    short.trim().to_owned()
}
