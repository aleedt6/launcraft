use std::time::Duration;

use serde::Deserialize;

use crate::error::PackctlError;
use crate::modrinth::{USER_AGENT, summary};

/// GitHub release created as a draft before its assets are uploaded.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub id: u64,
    pub upload_url: String,
}

/// Minimal GitHub Releases client used by publish.
#[derive(Clone)]
pub struct GitHubClient {
    http: reqwest::Client,
    api_base: String,
    token: String,
    repo: String,
}

impl GitHubClient {
    pub fn new(repo: &str, token: String) -> Result<Self, PackctlError> {
        Self::with_api(repo, token, "https://api.github.com")
    }

    pub fn with_api(repo: &str, token: String, api_base: &str) -> Result<Self, PackctlError> {
        let valid = repo
            .split_once('/')
            .is_some_and(|(owner, name)| valid_part(owner) && valid_part(name));
        if !valid {
            return Err(PackctlError::InvalidRepository(repo.to_owned()));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|source| PackctlError::Http {
                url: "HTTP client".to_owned(),
                source,
            })?;
        Ok(Self {
            http,
            api_base: api_base.trim_end_matches('/').to_owned(),
            token,
            repo: repo.to_owned(),
        })
    }

    fn api_url(&self, suffix: &str) -> String {
        format!("{}/repos/{}/{}", self.api_base, self.repo, suffix)
    }

    fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    pub async fn create_draft(
        &self,
        tag: &str,
        name: &str,
        body: &str,
    ) -> Result<Release, PackctlError> {
        let url = self.api_url("releases");
        let payload = serde_json::json!({
            "tag_name": tag,
            "name": name,
            "body": body,
            "draft": true,
            "prerelease": false
        });
        let response = self
            .request(reqwest::Method::POST, &url)
            .json(&payload)
            .send()
            .await
            .map_err(|source| PackctlError::Http {
                url: url.clone(),
                source,
            })?;
        let status = response.status();
        let text = response.text().await.map_err(|source| PackctlError::Http {
            url: url.clone(),
            source,
        })?;
        if status.as_u16() == 422 && text.contains("already_exists") {
            return Err(PackctlError::ReleaseExists {
                tag: tag.to_owned(),
            });
        }
        if !status.is_success() {
            return Err(PackctlError::Service {
                service: "GitHub",
                url,
                status: status.as_u16(),
                message: summary(&text),
            });
        }
        serde_json::from_str(&text).map_err(|source| PackctlError::Json {
            what: "GitHub release",
            source,
        })
    }

    pub async fn upload_asset(
        &self,
        release: &Release,
        name: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> Result<(), PackctlError> {
        let template = release
            .upload_url
            .split('{')
            .next()
            .unwrap_or(&release.upload_url);
        let mut url = reqwest::Url::parse(template).map_err(|_| {
            PackctlError::InvalidConfig(format!("invalid upload URL: {}", release.upload_url))
        })?;
        url.query_pairs_mut().append_pair("name", name);
        let url_text = url.to_string();
        let response = self
            .request(reqwest::Method::POST, &url_text)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(bytes.to_vec())
            .send()
            .await
            .map_err(|source| PackctlError::Http {
                url: url_text.clone(),
                source,
            })?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            return Err(PackctlError::Service {
                service: "GitHub",
                url: url_text,
                status,
                message: summary(&text),
            });
        }
        Ok(())
    }

    pub async fn make_public(&self, release_id: u64) -> Result<(), PackctlError> {
        let url = self.api_url(&format!("releases/{release_id}"));
        let response = self
            .request(reqwest::Method::PATCH, &url)
            .json(&serde_json::json!({ "draft": false }))
            .send()
            .await
            .map_err(|source| PackctlError::Http {
                url: url.clone(),
                source,
            })?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            return Err(PackctlError::Service {
                service: "GitHub",
                url,
                status,
                message: summary(&text),
            });
        }
        Ok(())
    }

    pub async fn delete_release(&self, release_id: u64) -> Result<(), PackctlError> {
        let url = self.api_url(&format!("releases/{release_id}"));
        let response = self
            .request(reqwest::Method::DELETE, &url)
            .send()
            .await
            .map_err(|source| PackctlError::Http {
                url: url.clone(),
                source,
            })?;
        let status = response.status();
        if !status.is_success() && status.as_u16() != 404 {
            let text = response.text().await.unwrap_or_default();
            return Err(PackctlError::Service {
                service: "GitHub",
                url,
                status: status.as_u16(),
                message: summary(&text),
            });
        }
        Ok(())
    }
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
