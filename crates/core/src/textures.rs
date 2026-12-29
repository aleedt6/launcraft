//! Official Minecraft profile textures: skins, capes and skin uploads.
//!
//! Uses the same Minecraft access token obtained by [`crate::MicrosoftAuth`]
//! and only the official `api.minecraftservices.com` endpoints.

use std::time::Duration;

use serde::Deserialize;
use url::Url;

use crate::accounts::SkinModel;
use crate::fetch::USER_AGENT;
use crate::skin::{MAX_SKIN_BYTES, SkinError, SkinImage};

/// Endpoints of the texture services (overridable for tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureEndpoints {
    pub profile: String,
    pub skin_upload: String,
    pub capes_active: String,
}

impl Default for TextureEndpoints {
    fn default() -> Self {
        Self {
            profile: "https://api.minecraftservices.com/minecraft/profile".to_owned(),
            skin_upload: "https://api.minecraftservices.com/minecraft/profile/skins".to_owned(),
            capes_active: "https://api.minecraftservices.com/minecraft/profile/capes/active"
                .to_owned(),
        }
    }
}

/// Errors reported by the texture services.
#[derive(Debug, thiserror::Error)]
pub enum TextureError {
    #[error("network error while contacting Minecraft services: {0}")]
    Network(String),
    #[error("Minecraft services rejected the request (HTTP {status}): {message}")]
    Http { status: u16, message: String },
    #[error("Minecraft session expired; sign in again")]
    Unauthorized,
    #[error("unexpected response from Minecraft services: {0}")]
    Protocol(String),
    #[error("invalid skin: {0}")]
    InvalidSkin(#[from] SkinError),
    #[error("the skin download URL is not allowed")]
    ForbiddenUrl,
}

/// One cape owned by the account.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapeInfo {
    pub id: String,
    pub alias: Option<String>,
    pub url: String,
    pub active: bool,
}

impl CapeInfo {
    /// Display name: the official alias when present, otherwise "Capa".
    pub fn label(&self) -> String {
        self.alias
            .clone()
            .filter(|alias| !alias.trim().is_empty())
            .unwrap_or_else(|| "Capa".to_owned())
    }
}

/// Active skin and owned capes returned by the profile endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerTextures {
    pub skin_url: Option<String>,
    pub variant: SkinModel,
    pub capes: Vec<CapeInfo>,
}

/// HTTP client for the Minecraft texture services.
#[derive(Clone)]
pub struct TexturesClient {
    http: reqwest::Client,
    endpoints: TextureEndpoints,
}

impl TexturesClient {
    pub fn new(endpoints: TextureEndpoints) -> Result<Self, TextureError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(45))
            .build()
            .map_err(|error| TextureError::Network(error.without_url().to_string()))?;
        Ok(Self { http, endpoints })
    }

    pub fn production() -> Result<Self, TextureError> {
        Self::new(TextureEndpoints::default())
    }

    /// Reads the active skin and the capes owned by the account.
    pub async fn textures(&self, access_token: &str) -> Result<PlayerTextures, TextureError> {
        let response = self
            .http
            .get(&self.endpoints.profile)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(network)?;
        let status = response.status();
        let text = response.text().await.map_err(network)?;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(TextureError::Unauthorized);
        }
        if !status.is_success() {
            return Err(TextureError::Http {
                status: status.as_u16(),
                message: summary(&text),
            });
        }
        let profile: ProfileResponse = serde_json::from_str(&text)
            .map_err(|error| TextureError::Protocol(error.to_string()))?;
        let skin = profile
            .skins
            .iter()
            .find(|skin| skin.state.eq_ignore_ascii_case("ACTIVE"))
            .or_else(|| profile.skins.first());
        Ok(PlayerTextures {
            skin_url: skin.map(|skin| skin.url.clone()),
            variant: skin
                .and_then(|skin| SkinModel::parse(&skin.variant))
                .unwrap_or(SkinModel::Classic),
            capes: profile
                .capes
                .into_iter()
                .map(|cape| CapeInfo {
                    active: cape.state.eq_ignore_ascii_case("ACTIVE"),
                    id: cape.id,
                    alias: cape.alias,
                    url: cape.url,
                })
                .collect(),
        })
    }

    /// Uploads a validated skin (always sent as a normalized 64×64 PNG).
    pub async fn upload_skin(
        &self,
        access_token: &str,
        skin: &SkinImage,
        model: SkinModel,
    ) -> Result<(), TextureError> {
        let png = skin.to_png()?;
        let part = reqwest::multipart::Part::bytes(png)
            .file_name("skin.png")
            .mime_str("image/png")
            .map_err(|error| TextureError::Network(error.to_string()))?;
        let form = reqwest::multipart::Form::new()
            .text("variant", model.as_str())
            .part("file", part);
        let response = self
            .http
            .put(&self.endpoints.skin_upload)
            .bearer_auth(access_token)
            .multipart(form)
            .send()
            .await
            .map_err(network)?;
        let status = response.status();
        let text = response.text().await.map_err(network)?;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(TextureError::Unauthorized);
        }
        if !status.is_success() {
            return Err(TextureError::Http {
                status: status.as_u16(),
                message: summary(&text),
            });
        }
        Ok(())
    }

    /// Equips one of the account's capes, or unequips the active one with `None`.
    pub async fn set_cape(
        &self,
        access_token: &str,
        cape_id: Option<&str>,
    ) -> Result<(), TextureError> {
        let request = match cape_id {
            Some(id) => self
                .http
                .put(&self.endpoints.capes_active)
                .bearer_auth(access_token)
                .json(&serde_json::json!({ "capeId": id })),
            None => self
                .http
                .delete(&self.endpoints.capes_active)
                .bearer_auth(access_token),
        };
        let response = request.send().await.map_err(network)?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(TextureError::Unauthorized);
        }
        if cape_id.is_none() && status == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        if !status.is_success() {
            return Err(TextureError::Http {
                status: status.as_u16(),
                message: summary(&text),
            });
        }
        Ok(())
    }

    /// Downloads a skin texture from the URL announced by the profile endpoint.
    pub async fn download_skin(&self, url: &str) -> Result<Vec<u8>, TextureError> {
        let parsed = parse_skin_url(url)?;
        let response = self.http.get(parsed).send().await.map_err(network)?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(network)?;
        if !status.is_success() {
            return Err(TextureError::Http {
                status: status.as_u16(),
                message: String::new(),
            });
        }
        if bytes.len() > MAX_SKIN_BYTES {
            return Err(TextureError::InvalidSkin(SkinError::TooLarge(bytes.len())));
        }
        Ok(bytes.to_vec())
    }
}

fn network(error: reqwest::Error) -> TextureError {
    TextureError::Network(error.without_url().to_string())
}

fn summary(text: &str) -> String {
    let mut short: String = text.chars().take(200).collect();
    if text.chars().count() > 200 {
        short.push('…');
    }
    short.trim().to_owned()
}

#[derive(Debug, Deserialize)]
struct ProfileResponse {
    #[serde(default)]
    skins: Vec<SkinEntry>,
    #[serde(default)]
    capes: Vec<CapeEntry>,
}

#[derive(Debug, Deserialize)]
struct SkinEntry {
    #[serde(default)]
    url: String,
    #[serde(default = "default_state")]
    state: String,
    #[serde(default)]
    variant: String,
}

#[derive(Debug, Deserialize)]
struct CapeEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    alias: Option<String>,
}

fn default_state() -> String {
    "ACTIVE".to_owned()
}

/// Validates a skin texture URL: HTTPS anywhere, or plain HTTP only for the
/// official Mojang texture host (which still announces `http://textures.minecraft.net`)
/// and loopback addresses used by tests.
fn parse_skin_url(url: &str) -> Result<Url, TextureError> {
    let parsed = Url::parse(url).map_err(|_| TextureError::ForbiddenUrl)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(TextureError::ForbiddenUrl);
    }
    let host = parsed.host_str().unwrap_or_default();
    let official_host = host.eq_ignore_ascii_case("textures.minecraft.net");
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1");
    let allowed = match parsed.scheme() {
        "https" => true,
        "http" => official_host || loopback,
        _ => false,
    };
    if allowed {
        Ok(parsed)
    } else {
        Err(TextureError::ForbiddenUrl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_official_https_and_http_texture_urls_and_rejects_foreign_hosts() {
        assert!(parse_skin_url("https://textures.minecraft.net/texture/abc").is_ok());
        assert!(parse_skin_url("http://textures.minecraft.net/texture/abc").is_ok());
        assert!(parse_skin_url("http://127.0.0.1:8080/tex.png").is_ok());
        assert!(matches!(
            parse_skin_url("http://example.com/skin.png"),
            Err(TextureError::ForbiddenUrl)
        ));
        assert!(matches!(
            parse_skin_url("file:///etc/passwd"),
            Err(TextureError::ForbiddenUrl)
        ));
        assert!(matches!(
            parse_skin_url("https://user:pass@textures.minecraft.net/x"),
            Err(TextureError::ForbiddenUrl)
        ));
    }
}
