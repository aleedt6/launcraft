mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use launcraft_core::{
    AuthEndpoints, AuthError, BrowserOpener, MemoryTokenStore, MicrosoftAuth, Session, TokenStore,
    UserType,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use support::FakeServer;

const CLIENT_ID: &str = "test-client-id";
const UHS: &str = "user-hash";
const MC_PROFILE_ID: &str = "069a79f444e94726a5befca90e38aaf5";

struct AuthFixture {
    server: FakeServer,
    auth: MicrosoftAuth,
}

fn route_json(server: &FakeServer, path: &str, status: u16, value: &serde_json::Value) {
    server.route_status(path, status, serde_json::to_vec(value).expect("json"));
}

async fn fixture(timeout: Duration) -> AuthFixture {
    let server = FakeServer::start().await;
    route_json(
        &server,
        "/token",
        200,
        &json!({"access_token": "ms-access", "refresh_token": "ms-refresh", "expires_in": 3600}),
    );
    route_json(
        &server,
        "/user/authenticate",
        200,
        &json!({"Token": "xbl-token", "DisplayClaims": {"xui": [{"uhs": UHS}]}}),
    );
    route_json(
        &server,
        "/xsts/authorize",
        200,
        &json!({"Token": "xsts-token", "DisplayClaims": {"xui": [{"uhs": UHS}]}}),
    );
    route_json(
        &server,
        "/authentication/login_with_xbox",
        200,
        &json!({"access_token": "mc-access"}),
    );
    route_json(
        &server,
        "/entitlements/mcstore",
        200,
        &json!({"items": [{"name": "game_minecraft"}]}),
    );
    route_json(
        &server,
        "/minecraft/profile",
        200,
        &json!({"id": MC_PROFILE_ID, "name": "Alex"}),
    );
    let endpoints = AuthEndpoints {
        authorize: "https://login.microsoftonline.example/consumers/oauth2/v2.0/authorize"
            .to_owned(),
        token: server.url("/token"),
        xbox_user_auth: server.url("/user/authenticate"),
        xsts: server.url("/xsts/authorize"),
        minecraft_login: server.url("/authentication/login_with_xbox"),
        entitlements: server.url("/entitlements/mcstore"),
        profile: server.url("/minecraft/profile"),
    };
    let auth = MicrosoftAuth::with_endpoints(CLIENT_ID, endpoints, timeout).expect("auth");
    AuthFixture { server, auth }
}

enum BrowserReply {
    Code { code: String, state: Option<String> },
    Denial(String),
    Silent,
}

struct FakeBrowser {
    reply: BrowserReply,
    opened: Arc<Mutex<Vec<String>>>,
}

impl FakeBrowser {
    fn new(reply: BrowserReply) -> Self {
        Self {
            reply,
            opened: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl BrowserOpener for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), AuthError> {
        self.opened.lock().expect("opened").push(url.to_owned());
        let parsed =
            reqwest::Url::parse(url).map_err(|error| AuthError::Protocol(error.to_string()))?;
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        let redirect = params.get("redirect_uri").cloned().unwrap_or_default();
        let state = params.get("state").cloned().unwrap_or_default();
        let query = match &self.reply {
            BrowserReply::Code {
                code,
                state: override_state,
            } => Some(format!(
                "code={code}&state={}",
                override_state.clone().unwrap_or(state)
            )),
            BrowserReply::Denial(reason) => Some(format!("error={reason}&state={state}")),
            BrowserReply::Silent => None,
        };
        if let Some(query) = query {
            let target = format!("{redirect}/?{query}");
            tokio::spawn(async move {
                drop(reqwest::Client::new().get(target).send().await);
            });
        }
        Ok(())
    }
}

fn code_browser() -> FakeBrowser {
    FakeBrowser::new(BrowserReply::Code {
        code: "test-code".to_owned(),
        state: None,
    })
}

fn assert_no_secrets(error: &AuthError) {
    let text = error.to_string();
    for secret in [
        "ms-access",
        "ms-refresh",
        "mc-access",
        "xsts-token",
        "xbl-token",
    ] {
        assert!(!text.contains(secret), "error leaks {secret}: {text}");
    }
}

#[tokio::test]
async fn login_completes_with_pkce_and_stores_only_the_refresh_token() {
    let f = fixture(Duration::from_secs(5)).await;
    let browser = code_browser();
    let opened = Arc::clone(&browser.opened);
    let store = MemoryTokenStore::new();

    let session = f.auth.login(&browser, &store).await.expect("login");

    assert_eq!(session.username, "Alex");
    assert_eq!(
        session.uuid.to_string(),
        "069a79f4-44e9-4726-a5be-fca90e38aaf5"
    );
    assert_eq!(session.access_token, "mc-access");
    assert_eq!(session.user_type, UserType::Msa);
    assert!(!format!("{session:?}").contains("mc-access"));
    assert_eq!(store.peek().as_deref(), Some("ms-refresh"));

    let opened = opened.lock().expect("opened").clone();
    assert_eq!(opened.len(), 1);
    let auth_url = reqwest::Url::parse(&opened[0]).expect("url");
    let params: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(params["client_id"], CLIENT_ID);
    assert_eq!(params["response_type"], "code");
    assert_eq!(params["response_mode"], "query");
    assert_eq!(params["scope"], "XboxLive.signin offline_access");
    assert_eq!(params["code_challenge_method"], "S256");
    assert!(params["redirect_uri"].starts_with("http://localhost:"));
    assert_ne!(params["state"], "");
    assert_eq!(params["code_challenge"].len(), 43);

    let token_body = f.server.body_for("/token").expect("token request body");
    let form = reqwest::Url::parse(&format!("http://x/?{token_body}")).expect("form url");
    let form: HashMap<String, String> = form.query_pairs().into_owned().collect();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "test-code");
    assert_eq!(form["redirect_uri"], params["redirect_uri"]);
    assert_eq!(form["client_id"], CLIENT_ID);
    assert!((43..=128).contains(&form["code_verifier"].len()));
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(form["code_verifier"].as_bytes()));
    assert_eq!(challenge, params["code_challenge"]);
    assert_eq!(f.server.count("/token"), 1);
    assert_eq!(f.server.count("/user/authenticate"), 1);
    assert_eq!(f.server.count("/xsts/authorize"), 1);
    assert_eq!(f.server.count("/authentication/login_with_xbox"), 1);
    assert_eq!(f.server.count("/entitlements/mcstore"), 1);
    assert_eq!(f.server.count("/minecraft/profile"), 1);
}

#[tokio::test]
async fn browser_denial_is_reported_without_contacting_the_token_endpoint() {
    let f = fixture(Duration::from_secs(5)).await;
    let browser = FakeBrowser::new(BrowserReply::Denial("access_denied".to_owned()));

    let error = f
        .auth
        .login(&browser, &MemoryTokenStore::new())
        .await
        .expect_err("denied");

    assert!(
        matches!(&error, AuthError::Denied(reason) if reason == "access_denied"),
        "{error}"
    );
    assert_eq!(f.server.count("/token"), 0);
}

#[tokio::test]
async fn a_callback_with_the_wrong_state_is_rejected() {
    let f = fixture(Duration::from_secs(5)).await;
    let browser = FakeBrowser::new(BrowserReply::Code {
        code: "test-code".to_owned(),
        state: Some("wrong-state".to_owned()),
    });
    let store = MemoryTokenStore::new();

    let error = f
        .auth
        .login(&browser, &store)
        .await
        .expect_err("wrong state");

    assert!(
        matches!(&error, AuthError::Protocol(message) if message.contains("state")),
        "{error}"
    );
    assert_eq!(f.server.count("/token"), 0);
    assert!(store.peek().is_none());
}

#[tokio::test]
async fn a_silent_browser_times_out() {
    let f = fixture(Duration::from_millis(80)).await;
    let browser = FakeBrowser::new(BrowserReply::Silent);
    let started = Instant::now();

    let error = f
        .auth
        .login(&browser, &MemoryTokenStore::new())
        .await
        .expect_err("timeout");

    assert!(matches!(error, AuthError::Timeout), "{error}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

async fn xsts_error(code: u64) -> AuthError {
    let f = fixture(Duration::from_secs(5)).await;
    route_json(
        &f.server,
        "/xsts/authorize",
        401,
        &json!({"XErr": code, "Message": "rejected"}),
    );
    let store = MemoryTokenStore::new();
    let error = f
        .auth
        .login(&code_browser(), &store)
        .await
        .expect_err("xbox error");
    assert!(store.peek().is_none());
    assert_eq!(f.server.count("/authentication/login_with_xbox"), 0);
    assert_no_secrets(&error);
    error
}

#[tokio::test]
async fn maps_xbox_account_errors() {
    assert!(matches!(
        xsts_error(2_148_916_233).await,
        AuthError::NoXboxAccount
    ));
    assert!(matches!(
        xsts_error(2_148_916_238).await,
        AuthError::ChildAccount
    ));
    assert!(matches!(
        xsts_error(2_148_916_235).await,
        AuthError::RegionNotAllowed
    ));
    assert!(matches!(
        xsts_error(2_148_916_227).await,
        AuthError::XboxRejected {
            code: 2_148_916_227
        }
    ));
}

async fn login_error(f: &AuthFixture) -> AuthError {
    let error = f
        .auth
        .login(&code_browser(), &MemoryTokenStore::new())
        .await
        .expect_err("login should fail");
    assert_no_secrets(&error);
    error
}

#[tokio::test]
async fn maps_minecraft_account_errors() {
    let no_license = fixture(Duration::from_secs(5)).await;
    route_json(
        &no_license.server,
        "/entitlements/mcstore",
        200,
        &json!({"items": []}),
    );
    assert!(matches!(
        login_error(&no_license).await,
        AuthError::NoMinecraftLicense
    ));

    let no_profile = fixture(Duration::from_secs(5)).await;
    route_json(
        &no_profile.server,
        "/minecraft/profile",
        404,
        &json!({"error": "NOT_FOUND"}),
    );
    assert!(matches!(
        login_error(&no_profile).await,
        AuthError::NoMinecraftProfile
    ));

    let app_denied_login = fixture(Duration::from_secs(5)).await;
    app_denied_login.server.route_status(
        "/authentication/login_with_xbox",
        403,
        b"{\"errorMessage\":\"Invalid app registration, see https://aka.ms/AppRegInfo\"}".to_vec(),
    );
    assert!(matches!(
        login_error(&app_denied_login).await,
        AuthError::AppNotApproved
    ));

    let app_denied_store = fixture(Duration::from_secs(5)).await;
    app_denied_store.server.route_status(
        "/entitlements/mcstore",
        403,
        b"{\"errorMessage\":\"Invalid app registration\"}".to_vec(),
    );
    assert!(matches!(
        login_error(&app_denied_store).await,
        AuthError::AppNotApproved
    ));
}

#[tokio::test]
async fn restore_uses_and_rotates_the_refresh_token() {
    let f = fixture(Duration::from_secs(5)).await;
    route_json(
        &f.server,
        "/token",
        200,
        &json!({"access_token": "ms-access-2", "refresh_token": "ms-refresh-2"}),
    );
    let store = MemoryTokenStore::new();
    store.save_refresh_token("old-refresh").expect("save");
    f.server.clear_log();

    let session = f
        .auth
        .restore(&store)
        .await
        .expect("restore")
        .expect("session");

    assert_eq!(session.username, "Alex");
    assert_eq!(session.access_token, "mc-access");
    assert_eq!(store.peek().as_deref(), Some("ms-refresh-2"));
    let body = f.server.body_for("/token").expect("token body");
    assert!(body.contains("grant_type=refresh_token"), "{body}");
    assert!(body.contains("refresh_token=old-refresh"), "{body}");

    route_json(&f.server, "/token", 400, &json!({"error": "invalid_grant"}));
    assert!(f.auth.restore(&store).await.expect("restore").is_none());
    assert!(store.peek().is_none());

    f.server.clear_log();
    assert!(f.auth.restore(&store).await.expect("restore").is_none());
    assert_eq!(f.server.requests(), Vec::new());
}

struct FailingStore;

impl TokenStore for FailingStore {
    fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        Ok(None)
    }

    fn save_refresh_token(&self, _token: &str) -> Result<(), AuthError> {
        Err(AuthError::Keyring("unavailable".to_owned()))
    }

    fn clear_refresh_token(&self) -> Result<(), AuthError> {
        Ok(())
    }
}

#[tokio::test]
async fn login_still_works_when_the_keyring_is_unavailable() {
    let f = fixture(Duration::from_secs(5)).await;

    let session: Session = f
        .auth
        .login(&code_browser(), &FailingStore)
        .await
        .expect("login");

    assert_eq!(session.username, "Alex");
    assert_eq!(session.access_token, "mc-access");
}

#[tokio::test]
async fn login_requires_a_client_id() {
    let auth =
        MicrosoftAuth::with_endpoints("  ", AuthEndpoints::default(), Duration::from_secs(1))
            .expect("auth");
    let browser = FakeBrowser::new(BrowserReply::Silent);

    let login = auth
        .login(&browser, &MemoryTokenStore::new())
        .await
        .expect_err("not configured");
    let restore = auth
        .restore(&MemoryTokenStore::new())
        .await
        .expect_err("not configured");

    assert!(matches!(login, AuthError::NotConfigured));
    assert!(matches!(restore, AuthError::NotConfigured));
    assert!(browser.opened.lock().expect("opened").is_empty());
}
