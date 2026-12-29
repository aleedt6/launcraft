use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::StatusCode;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;
use uuid::Uuid;

use crate::fetch::USER_AGENT;
use crate::session::{Session, UserType};

/// Permission requested from Microsoft: Xbox Live sign-in plus a refresh token.
pub const MICROSOFT_SCOPE: &str = "XboxLive.signin offline_access";

const KEYRING_SERVICE: &str = "Launcraft";
const KEYRING_USER: &str = "microsoft-refresh-token";
const DEFAULT_CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const CALLBACK_PAGE_OK: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Launcraft</title></head><body><h2>Launcraft</h2><p>Ya podés cerrar esta ventana y volver al launcher.</p></body></html>";
const CALLBACK_PAGE_ERROR: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Launcraft</title></head><body><h2>Launcraft</h2><p>No se pudo completar el inicio de sesión. Volvé al launcher.</p></body></html>";

/// Errors of the Microsoft/Minecraft login chain.
#[derive(Debug, Error)]
pub enum AuthError {
    #[error("Microsoft login is not configured: set the Azure application client ID")]
    NotConfigured,
    #[error("could not open the browser: {0}")]
    Browser(String),
    #[error("timed out waiting for the Microsoft login in the browser")]
    Timeout,
    #[error("the Microsoft login was cancelled or denied ({0})")]
    Denied(String),
    #[error("invalid login response: {0}")]
    Protocol(String),
    #[error("could not generate secure random data: {0}")]
    Random(String),
    #[error(
        "Microsoft rejected this application: request access to the Minecraft API for it (https://aka.ms/mce-reviewappid)"
    )]
    AppNotApproved,
    #[error(
        "this Microsoft account has no Xbox profile yet; create one at https://www.xbox.com and try again"
    )]
    NoXboxAccount,
    #[error(
        "this is a child account: an adult must allow Xbox Live access in the Microsoft family settings"
    )]
    ChildAccount,
    #[error("Xbox Live is not available in this account's country or region")]
    RegionNotAllowed,
    #[error("Xbox Live rejected this account (XErr {code})")]
    XboxRejected { code: u64 },
    #[error("this Microsoft account does not own Minecraft: Java Edition")]
    NoMinecraftLicense,
    #[error("this Microsoft account has no Minecraft profile")]
    NoMinecraftProfile,
    #[error("the Microsoft session expired; sign in again")]
    SessionExpired,
    #[error("secure credential storage is not available: {0}")]
    Keyring(String),
    #[error("network error during Microsoft login: {0}")]
    Network(String),
}

/// Microsoft, Xbox Live and Minecraft endpoints (overridable for tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthEndpoints {
    pub authorize: String,
    pub token: String,
    pub xbox_user_auth: String,
    pub xsts: String,
    pub minecraft_login: String,
    pub entitlements: String,
    pub profile: String,
}

impl Default for AuthEndpoints {
    fn default() -> Self {
        Self {
            authorize: "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize"
                .to_owned(),
            token: "https://login.microsoftonline.com/consumers/oauth2/v2.0/token".to_owned(),
            xbox_user_auth: "https://user.auth.xboxlive.com/user/authenticate".to_owned(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".to_owned(),
            minecraft_login: "https://api.minecraftservices.com/authentication/login_with_xbox"
                .to_owned(),
            entitlements: "https://api.minecraftservices.com/entitlements/mcstore".to_owned(),
            profile: "https://api.minecraftservices.com/minecraft/profile".to_owned(),
        }
    }
}

/// Opens a URL in the system browser during the interactive login.
pub trait BrowserOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), AuthError>;
}

/// Opens URLs with the default browser of the operating system.
pub struct SystemBrowser;

impl BrowserOpener for SystemBrowser {
    fn open(&self, url: &str) -> Result<(), AuthError> {
        open::that_detached(url).map_err(|error| AuthError::Browser(error.to_string()))
    }
}

/// Secure storage for the Microsoft refresh token. Never store access tokens.
pub trait TokenStore: Send + Sync {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError>;
    fn save_refresh_token(&self, token: &str) -> Result<(), AuthError>;
    fn clear_refresh_token(&self) -> Result<(), AuthError>;
}

/// Keeps the refresh token in memory only; used when no keyring is available.
#[derive(Default)]
pub struct MemoryTokenStore {
    token: Mutex<Option<String>>,
}

impl MemoryTokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn peek(&self) -> Option<String> {
        self.token.lock().ok().and_then(|guard| guard.clone())
    }
}

impl TokenStore for MemoryTokenStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        self.token
            .lock()
            .map(|guard| guard.clone())
            .map_err(|_| AuthError::Keyring("token store lock poisoned".to_owned()))
    }

    fn save_refresh_token(&self, token: &str) -> Result<(), AuthError> {
        let mut guard = self
            .token
            .lock()
            .map_err(|_| AuthError::Keyring("token store lock poisoned".to_owned()))?;
        *guard = Some(token.to_owned());
        Ok(())
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        let mut guard = self
            .token
            .lock()
            .map_err(|_| AuthError::Keyring("token store lock poisoned".to_owned()))?;
        *guard = None;
        Ok(())
    }
}

/// Stores the refresh token in the operating system credential vault.
pub struct SystemTokenStore;

#[cfg(any(target_os = "linux", windows))]
fn keyring_entry(user: &str) -> Result<keyring::Entry, AuthError> {
    keyring::Entry::new(KEYRING_SERVICE, user)
        .map_err(|error| AuthError::Keyring(error.to_string()))
}

#[cfg(any(target_os = "linux", windows))]
impl SystemTokenStore {
    fn entry() -> Result<keyring::Entry, AuthError> {
        keyring_entry(KEYRING_USER)
    }
}

/// Refresh token store scoped to one account: every Microsoft account keeps its
/// own keyring entry (`microsoft-refresh-token:<account_id>`), so signing out,
/// expiring or re-authenticating one account never touches the others.
pub struct ScopedTokenStore {
    user: String,
}

impl ScopedTokenStore {
    pub fn new(account_id: &str) -> Self {
        Self {
            user: format!("{KEYRING_USER}:{account_id}"),
        }
    }
}

#[cfg(any(target_os = "linux", windows))]
impl TokenStore for ScopedTokenStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        match keyring_entry(&self.user)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(AuthError::Keyring(error.to_string())),
        }
    }

    fn save_refresh_token(&self, token: &str) -> Result<(), AuthError> {
        keyring_entry(&self.user)?
            .set_password(token)
            .map_err(|error| AuthError::Keyring(error.to_string()))
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        match keyring_entry(&self.user)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(AuthError::Keyring(error.to_string())),
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
impl TokenStore for ScopedTokenStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }

    fn save_refresh_token(&self, _token: &str) -> Result<(), AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }
}

/// Stores a refresh token in the account's own keyring entry.
pub fn store_scoped_refresh_token(account_id: &str, token: &str) -> Result<(), AuthError> {
    ScopedTokenStore::new(account_id).save_refresh_token(token)
}

/// Removes the refresh token of one account (sign out); other accounts stay untouched.
pub fn forget_scoped_refresh_token(account_id: &str) -> Result<(), AuthError> {
    ScopedTokenStore::new(account_id).clear_refresh_token()
}

/// Copies a refresh token between two account entries (used when a re-authentication
/// turns out to be a different Microsoft account) and clears the source entry.
pub fn move_scoped_refresh_token(from_account: &str, to_account: &str) -> Result<bool, AuthError> {
    let from = ScopedTokenStore::new(from_account);
    let Some(token) = from.load_refresh_token()? else {
        return Ok(false);
    };
    ScopedTokenStore::new(to_account).save_refresh_token(&token)?;
    from.clear_refresh_token()?;
    Ok(true)
}

/// Migrates the previous single-account refresh token into `account_id`'s entry.
pub fn adopt_legacy_refresh_token(account_id: &str) -> Result<bool, AuthError> {
    let legacy = SystemTokenStore;
    let Some(token) = legacy.load_refresh_token()? else {
        return Ok(false);
    };
    ScopedTokenStore::new(account_id).save_refresh_token(&token)?;
    legacy.clear_refresh_token()?;
    Ok(true)
}

/// Whether the previous single-account token is still waiting to be migrated.
pub fn has_legacy_refresh_token() -> bool {
    matches!(SystemTokenStore.load_refresh_token(), Ok(Some(_)))
}

#[cfg(any(target_os = "linux", windows))]
impl TokenStore for SystemTokenStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        match Self::entry()?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(AuthError::Keyring(error.to_string())),
        }
    }

    fn save_refresh_token(&self, token: &str) -> Result<(), AuthError> {
        Self::entry()?
            .set_password(token)
            .map_err(|error| AuthError::Keyring(error.to_string()))
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(AuthError::Keyring(error.to_string())),
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
impl TokenStore for SystemTokenStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }

    fn save_refresh_token(&self, _token: &str) -> Result<(), AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        Err(AuthError::Keyring("unsupported platform".to_owned()))
    }
}

/// Microsoft account login: `OAuth2` authorization code with PKCE and loopback redirect.
pub struct MicrosoftAuth {
    client_id: String,
    endpoints: AuthEndpoints,
    http: reqwest::Client,
    callback_timeout: Duration,
}

impl MicrosoftAuth {
    pub fn new(client_id: impl Into<String>) -> Result<Self, AuthError> {
        Self::with_endpoints(
            client_id,
            AuthEndpoints::default(),
            DEFAULT_CALLBACK_TIMEOUT,
        )
    }

    pub fn with_endpoints(
        client_id: impl Into<String>,
        endpoints: AuthEndpoints,
        callback_timeout: Duration,
    ) -> Result<Self, AuthError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| AuthError::Network(error.without_url().to_string()))?;
        Ok(Self {
            client_id: client_id.into(),
            endpoints,
            http,
            callback_timeout,
        })
    }

    fn ensure_configured(&self) -> Result<(), AuthError> {
        if self.client_id.trim().is_empty() {
            return Err(AuthError::NotConfigured);
        }
        Ok(())
    }

    fn authorization_url(
        &self,
        redirect_uri: &str,
        state: &str,
        challenge: &str,
    ) -> Result<String, AuthError> {
        let mut url = Url::parse(&self.endpoints.authorize)
            .map_err(|_| AuthError::Protocol("invalid authorize endpoint".to_owned()))?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_mode", "query")
            .append_pair("scope", MICROSOFT_SCOPE)
            .append_pair("state", state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(url.to_string())
    }

    /// Opens the browser, waits for the loopback callback and signs in to Minecraft.
    pub async fn login(
        &self,
        browser: &dyn BrowserOpener,
        store: &dyn TokenStore,
    ) -> Result<Session, AuthError> {
        self.ensure_configured()?;
        let verifier = random_token(32)?;
        let state = random_token(16)?;
        let challenge = code_challenge(&verifier);
        let callback = LoopbackCallback::bind().await?;
        let redirect_uri = callback.redirect_uri();
        let url = self.authorization_url(&redirect_uri, &state, &challenge)?;
        browser.open(&url)?;
        let code = callback
            .wait_for_code(&state, self.callback_timeout)
            .await?;
        let tokens = self.exchange_code(&code, &redirect_uri, &verifier).await?;
        let access = tokens.access_token.as_deref().unwrap_or_default();
        self.finish_login(access, tokens.refresh_token.as_deref(), store)
            .await
    }

    /// Restores a saved session using the stored refresh token; None means sign in again.
    pub async fn restore(&self, store: &dyn TokenStore) -> Result<Option<Session>, AuthError> {
        self.ensure_configured()?;
        let Some(refresh) = store.load_refresh_token()? else {
            return Ok(None);
        };
        match self.refresh_and_finish(&refresh, store).await {
            Ok(session) => Ok(Some(session)),
            Err(AuthError::SessionExpired) => {
                drop(store.clear_refresh_token());
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn refresh_and_finish(
        &self,
        refresh_token: &str,
        store: &dyn TokenStore,
    ) -> Result<Session, AuthError> {
        let tokens = self.refresh_tokens(refresh_token).await?;
        let access = tokens.access_token.as_deref().unwrap_or_default();
        let next_refresh = tokens.refresh_token.as_deref().or(Some(refresh_token));
        self.finish_login(access, next_refresh, store).await
    }

    async fn finish_login(
        &self,
        microsoft_access_token: &str,
        refresh_token: Option<&str>,
        store: &dyn TokenStore,
    ) -> Result<Session, AuthError> {
        let (xsts_token, uhs) = self.xbox_authenticate(microsoft_access_token).await?;
        let minecraft_access = self.minecraft_login(&xsts_token, &uhs).await?;
        self.check_entitlements(&minecraft_access).await?;
        let profile = self.fetch_profile(&minecraft_access).await?;
        let uuid = Uuid::parse_str(&profile.id)
            .map_err(|_| AuthError::Protocol("Minecraft profile has an invalid UUID".to_owned()))?;
        if let Some(refresh) = refresh_token {
            drop(store.save_refresh_token(refresh));
        }
        Ok(Session {
            username: profile.name,
            uuid,
            access_token: minecraft_access,
            user_type: UserType::Msa,
            client_id: String::new(),
            xuid: String::new(),
        })
    }

    async fn request_tokens(&self, form: &[(&str, &str)]) -> Result<TokenResponse, AuthError> {
        let response = send(self.http.post(&self.endpoints.token).form(form)).await?;
        let parsed: TokenResponse = serde_json::from_str(&response.text).map_err(|_| {
            AuthError::Protocol(format!(
                "Microsoft token endpoint returned HTTP {} with an unexpected body",
                response.status.as_u16()
            ))
        })?;
        if !response.status.is_success() || parsed.error.is_some() {
            return Err(match parsed.error.as_deref() {
                Some("invalid_grant") => AuthError::SessionExpired,
                Some("invalid_client" | "unauthorized_client") => AuthError::NotConfigured,
                Some(other) => {
                    AuthError::Protocol(format!("Microsoft token endpoint error: {other}"))
                }
                None => AuthError::Protocol(format!(
                    "Microsoft token endpoint returned HTTP {}",
                    response.status.as_u16()
                )),
            });
        }
        if parsed.access_token.is_none() {
            return Err(AuthError::Protocol(
                "Microsoft token endpoint returned no access token".to_owned(),
            ));
        }
        Ok(parsed)
    }

    async fn exchange_code(
        &self,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
    ) -> Result<TokenResponse, AuthError> {
        let form = [
            ("client_id", self.client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
            ("scope", MICROSOFT_SCOPE),
        ];
        self.request_tokens(&form).await
    }

    async fn refresh_tokens(&self, refresh_token: &str) -> Result<TokenResponse, AuthError> {
        let form = [
            ("client_id", self.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", MICROSOFT_SCOPE),
        ];
        self.request_tokens(&form).await
    }

    async fn xbox_authenticate(&self, access_token: &str) -> Result<(String, String), AuthError> {
        let body = serde_json::json!({
            "Properties": {"AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={access_token}")},
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        });
        let response = send(self.http.post(&self.endpoints.xbox_user_auth).json(&body)).await?;
        if !response.status.is_success() {
            return Err(AuthError::Protocol(format!(
                "Xbox Live authentication failed with HTTP {}",
                response.status.as_u16()
            )));
        }
        let xbox: XboxAuthResponse = serde_json::from_str(&response.text)
            .map_err(|_| AuthError::Protocol("unexpected Xbox Live response".to_owned()))?;
        let body = serde_json::json!({
            "Properties": {"SandboxId": "RETAIL", "UserTokens": [xbox.token]},
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        });
        let response = send(self.http.post(&self.endpoints.xsts).json(&body)).await?;
        if !response.status.is_success() {
            let xerr = serde_json::from_str::<XboxError>(&response.text)
                .ok()
                .and_then(|error| error.xerr);
            return Err(match xerr {
                Some(2_148_916_233) => AuthError::NoXboxAccount,
                Some(2_148_916_238) => AuthError::ChildAccount,
                Some(2_148_916_235) => AuthError::RegionNotAllowed,
                Some(code) => AuthError::XboxRejected { code },
                None => AuthError::Protocol(format!(
                    "Xbox XSTS authorization failed with HTTP {}",
                    response.status.as_u16()
                )),
            });
        }
        let xsts: XboxAuthResponse = serde_json::from_str(&response.text)
            .map_err(|_| AuthError::Protocol("unexpected XSTS response".to_owned()))?;
        let uhs = xsts
            .display_claims
            .xui
            .first()
            .map(|xui| xui.uhs.clone())
            .ok_or_else(|| AuthError::Protocol("XSTS response has no user hash".to_owned()))?;
        Ok((xsts.token, uhs))
    }

    async fn minecraft_login(&self, xsts_token: &str, uhs: &str) -> Result<String, AuthError> {
        let body = serde_json::json!({"identityToken": format!("XBL3.0 x={uhs};{xsts_token}")});
        let response = send(self.http.post(&self.endpoints.minecraft_login).json(&body)).await?;
        if response.status == StatusCode::FORBIDDEN
            && response.text.contains("Invalid app registration")
        {
            return Err(AuthError::AppNotApproved);
        }
        if !response.status.is_success() {
            return Err(AuthError::Protocol(format!(
                "Minecraft authentication failed with HTTP {}",
                response.status.as_u16()
            )));
        }
        let parsed: McLoginResponse = serde_json::from_str(&response.text)
            .map_err(|_| AuthError::Protocol("unexpected Minecraft login response".to_owned()))?;
        parsed.access_token.ok_or_else(|| {
            AuthError::Protocol("Minecraft login returned no access token".to_owned())
        })
    }

    async fn check_entitlements(&self, access_token: &str) -> Result<(), AuthError> {
        let response = send(
            self.http
                .get(&self.endpoints.entitlements)
                .bearer_auth(access_token),
        )
        .await?;
        if response.status == StatusCode::FORBIDDEN
            && response.text.contains("Invalid app registration")
        {
            return Err(AuthError::AppNotApproved);
        }
        if !response.status.is_success() {
            return Err(AuthError::Protocol(format!(
                "Minecraft entitlements check failed with HTTP {}",
                response.status.as_u16()
            )));
        }
        let parsed: Entitlements = serde_json::from_str(&response.text)
            .map_err(|_| AuthError::Protocol("unexpected entitlements response".to_owned()))?;
        if parsed.items.is_empty() {
            return Err(AuthError::NoMinecraftLicense);
        }
        Ok(())
    }

    async fn fetch_profile(&self, access_token: &str) -> Result<McProfile, AuthError> {
        let response = send(
            self.http
                .get(&self.endpoints.profile)
                .bearer_auth(access_token),
        )
        .await?;
        if response.status == StatusCode::NOT_FOUND {
            return Err(AuthError::NoMinecraftProfile);
        }
        if response.status == StatusCode::FORBIDDEN
            && response.text.contains("Invalid app registration")
        {
            return Err(AuthError::AppNotApproved);
        }
        if !response.status.is_success() {
            return Err(AuthError::Protocol(format!(
                "Minecraft profile request failed with HTTP {}",
                response.status.as_u16()
            )));
        }
        serde_json::from_str(&response.text)
            .map_err(|_| AuthError::Protocol("unexpected Minecraft profile response".to_owned()))
    }
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XboxAuthResponse {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: DisplayClaims,
}

#[derive(Debug, Deserialize)]
struct DisplayClaims {
    xui: Vec<Xui>,
}

#[derive(Debug, Deserialize)]
struct Xui {
    uhs: String,
}

#[derive(Debug, Deserialize)]
struct XboxError {
    #[serde(rename = "XErr")]
    xerr: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct McLoginResponse {
    access_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Entitlements {
    #[serde(default)]
    items: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct McProfile {
    id: String,
    name: String,
}

struct ApiResponse {
    status: StatusCode,
    text: String,
}

async fn send(request: reqwest::RequestBuilder) -> Result<ApiResponse, AuthError> {
    let response = request
        .send()
        .await
        .map_err(|error| AuthError::Network(error.without_url().to_string()))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| AuthError::Network(error.without_url().to_string()))?;
    Ok(ApiResponse { status, text })
}

fn random_token(bytes: usize) -> Result<String, AuthError> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|error| AuthError::Random(error.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

struct LoopbackCallback {
    listener: TcpListener,
    port: u16,
}

impl LoopbackCallback {
    async fn bind() -> Result<Self, AuthError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|error| {
            AuthError::Protocol(format!("could not start the local login listener: {error}"))
        })?;
        let port = listener
            .local_addr()
            .map_err(|error| AuthError::Protocol(error.to_string()))?
            .port();
        Ok(Self { listener, port })
    }

    fn redirect_uri(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    async fn wait_for_code(
        self,
        expected_state: &str,
        timeout: Duration,
    ) -> Result<String, AuthError> {
        tokio::time::timeout(timeout, self.accept_callback(expected_state))
            .await
            .map_err(|_| AuthError::Timeout)?
    }

    async fn accept_callback(&self, expected_state: &str) -> Result<String, AuthError> {
        loop {
            let (mut stream, _) = self
                .listener
                .accept()
                .await
                .map_err(|error| AuthError::Protocol(error.to_string()))?;
            let Some(target) = read_request_target(&mut stream).await else {
                continue;
            };
            let Ok(url) = Url::parse(&format!("http://localhost{target}")) else {
                respond(&mut stream, 400, CALLBACK_PAGE_ERROR).await;
                continue;
            };
            let params: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
            if !params.contains_key("code") && !params.contains_key("error") {
                respond(&mut stream, 404, CALLBACK_PAGE_ERROR).await;
                continue;
            }
            if params.get("state").map(String::as_str) != Some(expected_state) {
                respond(&mut stream, 400, CALLBACK_PAGE_ERROR).await;
                return Err(AuthError::Protocol("login state mismatch".to_owned()));
            }
            if let Some(error) = params.get("error") {
                respond(&mut stream, 200, CALLBACK_PAGE_ERROR).await;
                return Err(AuthError::Denied(error.clone()));
            }
            let Some(code) = params.get("code").cloned() else {
                respond(&mut stream, 400, CALLBACK_PAGE_ERROR).await;
                return Err(AuthError::Protocol("missing authorization code".to_owned()));
            };
            respond(&mut stream, 200, CALLBACK_PAGE_OK).await;
            return Ok(code);
        }
    }
}

async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut buffer = vec![0u8; 8192];
    let mut read = 0;
    loop {
        if read == buffer.len() {
            return None;
        }
        let count = stream.read(&mut buffer[read..]).await.ok()?;
        if count == 0 {
            return None;
        }
        read += count;
        if let Some(position) = buffer[..read]
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
        {
            let head = String::from_utf8_lossy(&buffer[..position]);
            let request_line = head.lines().next()?;
            return request_line.split_whitespace().nth(1).map(str::to_owned);
        }
    }
}

async fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    drop(stream.write_all(response.as_bytes()).await);
    drop(stream.flush().await);
    drop(stream.shutdown().await);
}
