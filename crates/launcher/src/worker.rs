// The account workers open the system browser, the keyring and Minecraft services;
// unit tests replace them with simulated outcomes, so they are unused there.
#![cfg_attr(test, allow(dead_code))]

use launcraft_core::{
    Account, AuthError, CoreError, GameTarget, InstallOptions, InstallProgress, InstalledGame,
    Installer, LaunchOptions, MemoryTokenStore, MicrosoftAuth, Paths, PlayerTextures,
    ScopedTokenStore, Session, SkinError, SkinImage, SkinModel, Stage, SyncOptions, SyncStatus,
    SystemBrowser, SystemTokenStore, TextureError, TexturesClient, TrustedKey,
    adopt_legacy_refresh_token, launch, now_unix, store_scoped_refresh_token, sync_modpack,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{oneshot, watch};

/// What the background worker is doing right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerPhase {
    Idle,
    Installing { percent: u8 },
    Syncing,
    Authenticating,
    Launching,
    Running { game_log: PathBuf },
}

/// Progress shared with the interface thread.
#[derive(Debug, Clone)]
pub struct SharedProgress {
    pub phase: WorkerPhase,
    pub session: Option<Session>,
    /// Account created by a Microsoft sign-in, ready to be stored by the interface.
    pub account: Option<Account>,
}

impl Default for SharedProgress {
    fn default() -> Self {
        Self {
            phase: WorkerPhase::Idle,
            session: None,
            account: None,
        }
    }
}

pub type Shared = Arc<Mutex<SharedProgress>>;

/// Result of one background operation.
#[derive(Debug, Clone)]
pub enum OpOutcome {
    Played { notice: Option<String> },
    Cancelled,
    Failed(String),
}

pub struct Handles {
    pub done: oneshot::Receiver<OpOutcome>,
    pub cancel: watch::Sender<bool>,
}

/// Result of one account operation (sign-in, restore, skins, capes).
#[derive(Debug, Clone)]
pub enum AccountOutcome {
    /// A browser sign-in finished and its refresh token is stored under `account_id`.
    SignedIn {
        account_id: String,
        session: Box<Session>,
    },
    /// The previous single-account token was restored and moved to `account_id`.
    LegacyRestored {
        result: Result<Option<(String, Box<Session>)>, String>,
    },
    /// A stored Microsoft account was restored; `Ok(None)` means it needs to sign in again.
    Restored {
        account_id: String,
        result: Result<Option<Box<Session>>, String>,
    },
    Textures {
        account_id: String,
        result: Result<FetchedTextures, OpError>,
    },
    SkinSaved {
        account_id: String,
        result: Result<FetchedTextures, OpError>,
    },
    CapeSaved {
        account_id: String,
        result: Result<FetchedTextures, OpError>,
    },
    Failed {
        account_id: Option<String>,
        message: String,
    },
    Cancelled,
}

/// Textures fetched from the official profile endpoint, plus the raw skin PNG.
#[derive(Debug, Clone)]
pub struct FetchedTextures {
    pub textures: PlayerTextures,
    pub skin_png: Option<Vec<u8>>,
}

/// Account operation errors with a Spanish message ready for the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    Unauthorized,
    Message(String),
}

fn spawn_worker<F, Fut>(shared: Shared, done: oneshot::Sender<OpOutcome>, factory: F)
where
    F: FnOnce(Shared) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = OpOutcome>,
{
    let _ = std::thread::Builder::new()
        .name("launcraft-worker".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(factory(shared)),
                Err(error) => OpOutcome::Failed(format!("No se pudo iniciar el runtime: {error}")),
            };
            let _ = done.send(outcome);
        });
}

pub struct AccountHandles {
    pub done: oneshot::Receiver<AccountOutcome>,
    pub cancel: watch::Sender<bool>,
}

/// Starts the install → sync → launch pipeline for an account.
pub fn start_play(paths: Paths, session: Session, shared: Shared) -> Handles {
    let (done_tx, done_rx) = oneshot::channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    spawn_worker(shared, done_tx, move |shared| async move {
        run_play(paths, session, shared, cancel_rx).await
    });
    Handles {
        done: done_rx,
        cancel: cancel_tx,
    }
}

/// Signs in with Microsoft in the browser, stores the account's own refresh token
/// and continues straight into the game.
pub fn start_microsoft(paths: Paths, client_id: String, shared: Shared) -> Handles {
    let (done_tx, done_rx) = oneshot::channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    spawn_worker(shared, done_tx, move |shared| async move {
        let auth = match MicrosoftAuth::new(client_id) {
            Ok(auth) => auth,
            Err(error) => return OpOutcome::Failed(describe_auth_error(&error)),
        };
        set_phase(&shared, WorkerPhase::Authenticating);
        let mut cancel = cancel_rx;
        let store = MemoryTokenStore::new();
        let login = auth.login(&SystemBrowser, &store);
        tokio::pin!(login);
        let session = tokio::select! {
            () = wait_cancel(&mut cancel) => return OpOutcome::Cancelled,
            result = &mut login => match result {
                Ok(session) => session,
                Err(error) => return OpOutcome::Failed(describe_auth_error(&error)),
            },
        };
        let Some(token) = store.peek() else {
            return OpOutcome::Failed("No se recibió el token de sesión de Microsoft".to_owned());
        };
        let account_id = Account::new_id();
        if let Err(error) = store_scoped_refresh_token(&account_id, &token) {
            return OpOutcome::Failed(describe_auth_error(&error));
        }
        let account = Account::microsoft(account_id, &session, now_unix());
        if let Ok(mut guard) = shared.lock() {
            guard.session = Some(session.clone());
            guard.account = Some(account);
        }
        run_play(paths, session, shared, cancel).await
    });
    Handles {
        done: done_rx,
        cancel: cancel_tx,
    }
}

/// Opens the browser to sign in one Microsoft account.
///
/// With `target_account` the refresh token replaces that account's stored token
/// (re-authentication); otherwise a new internal id is generated.
pub fn start_microsoft_account(
    client_id: String,
    target_account: Option<String>,
) -> AccountHandles {
    spawn_account_worker(move |cancel| async move {
        let auth = match MicrosoftAuth::new(client_id) {
            Ok(auth) => auth,
            Err(error) => {
                return AccountOutcome::Failed {
                    account_id: target_account,
                    message: describe_auth_error(&error),
                };
            }
        };
        let mut cancel = cancel;
        let store = MemoryTokenStore::new();
        let login = auth.login(&SystemBrowser, &store);
        tokio::pin!(login);
        let session = tokio::select! {
            () = wait_cancel(&mut cancel) => return AccountOutcome::Cancelled,
            result = &mut login => match result {
                Ok(session) => session,
                Err(error) => {
                    return AccountOutcome::Failed {
                        account_id: target_account,
                        message: describe_auth_error(&error),
                    };
                }
            },
        };
        let Some(token) = store.peek() else {
            return AccountOutcome::Failed {
                account_id: target_account,
                message: "No se recibió el token de sesión de Microsoft".to_owned(),
            };
        };
        let account_id = target_account.unwrap_or_else(Account::new_id);
        if let Err(error) = store_scoped_refresh_token(&account_id, &token) {
            return AccountOutcome::Failed {
                account_id: Some(account_id),
                message: describe_auth_error(&error),
            };
        }
        AccountOutcome::SignedIn {
            account_id,
            session: Box::new(session),
        }
    })
}

/// Restores a stored Microsoft account using its own refresh token.
pub fn start_restore_account(
    account_id: String,
    client_id: String,
) -> oneshot::Receiver<AccountOutcome> {
    let (done_tx, done_rx) = oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("launcraft-restore".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(restore_account(account_id.clone(), client_id)),
                Err(error) => AccountOutcome::Restored {
                    account_id,
                    result: Err(format!("No se pudo iniciar el runtime: {error}")),
                },
            };
            let _ = done_tx.send(outcome);
        });
    done_rx
}

async fn restore_account(account_id: String, client_id: String) -> AccountOutcome {
    let auth = match MicrosoftAuth::new(client_id) {
        Ok(auth) => auth,
        Err(error) => {
            return AccountOutcome::Restored {
                account_id,
                result: Err(describe_auth_error(&error)),
            };
        }
    };
    let store = ScopedTokenStore::new(&account_id);
    match auth.restore(&store).await {
        Ok(Some(session)) => AccountOutcome::Restored {
            account_id,
            result: Ok(Some(Box::new(session))),
        },
        Ok(None) => AccountOutcome::Restored {
            account_id,
            result: Ok(None),
        },
        Err(error) => AccountOutcome::Restored {
            account_id,
            result: Err(describe_auth_error(&error)),
        },
    }
}

/// Restores the previous single-account refresh token and moves it to a new
/// scoped keyring entry.
pub fn start_restore_legacy(client_id: String) -> oneshot::Receiver<AccountOutcome> {
    let (done_tx, done_rx) = oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("launcraft-legacy".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(restore_legacy(client_id)),
                Err(error) => AccountOutcome::LegacyRestored {
                    result: Err(format!("No se pudo iniciar el runtime: {error}")),
                },
            };
            let _ = done_tx.send(outcome);
        });
    done_rx
}

async fn restore_legacy(client_id: String) -> AccountOutcome {
    if !launcraft_core::has_legacy_refresh_token() {
        return AccountOutcome::LegacyRestored { result: Ok(None) };
    }
    let auth = match MicrosoftAuth::new(client_id) {
        Ok(auth) => auth,
        Err(error) => {
            return AccountOutcome::LegacyRestored {
                result: Err(describe_auth_error(&error)),
            };
        }
    };
    match auth.restore(&SystemTokenStore).await {
        Ok(Some(session)) => {
            let account_id = Account::new_id();
            match adopt_legacy_refresh_token(&account_id) {
                Ok(_) => AccountOutcome::LegacyRestored {
                    result: Ok(Some((account_id, Box::new(session)))),
                },
                Err(error) => AccountOutcome::LegacyRestored {
                    result: Err(describe_auth_error(&error)),
                },
            }
        }
        Ok(None) => AccountOutcome::LegacyRestored { result: Ok(None) },
        Err(error) => AccountOutcome::LegacyRestored {
            result: Err(describe_auth_error(&error)),
        },
    }
}

/// Reads the active skin and owned capes of a Microsoft account.
pub fn start_fetch_textures(
    account_id: String,
    access_token: String,
) -> oneshot::Receiver<AccountOutcome> {
    spawn_account_receiver(move || async move {
        let result = fetch_textures_for(&access_token).await;
        AccountOutcome::Textures { account_id, result }
    })
}

/// Uploads a skin to the official Minecraft service and refreshes the textures.
pub fn start_upload_skin(
    account_id: String,
    access_token: String,
    skin_png: Vec<u8>,
    model: SkinModel,
) -> oneshot::Receiver<AccountOutcome> {
    spawn_account_receiver(move || async move {
        let result = upload_skin_for(&access_token, &skin_png, model).await;
        AccountOutcome::SkinSaved { account_id, result }
    })
}

/// Equips (or removes) a cape and refreshes the textures.
pub fn start_set_cape(
    account_id: String,
    access_token: String,
    cape_id: Option<String>,
) -> oneshot::Receiver<AccountOutcome> {
    spawn_account_receiver(move || async move {
        let result = set_cape_for(&access_token, cape_id.as_deref()).await;
        AccountOutcome::CapeSaved { account_id, result }
    })
}

async fn fetch_textures_for(access_token: &str) -> Result<FetchedTextures, OpError> {
    let client = TexturesClient::production().map_err(|error| describe_texture_error(&error))?;
    fetch_with_client(&client, access_token).await
}

async fn fetch_with_client(
    client: &TexturesClient,
    access_token: &str,
) -> Result<FetchedTextures, OpError> {
    let textures = client
        .textures(access_token)
        .await
        .map_err(|error| describe_texture_error(&error))?;
    let skin_png = match &textures.skin_url {
        Some(url) => Some(
            client
                .download_skin(url)
                .await
                .map_err(|error| describe_texture_error(&error))?,
        ),
        None => None,
    };
    Ok(FetchedTextures { textures, skin_png })
}

async fn upload_skin_for(
    access_token: &str,
    skin_png: &[u8],
    model: SkinModel,
) -> Result<FetchedTextures, OpError> {
    let skin = SkinImage::from_png(skin_png)
        .map_err(|error| OpError::Message(describe_skin_error(&error)))?;
    let client = TexturesClient::production().map_err(|error| describe_texture_error(&error))?;
    client
        .upload_skin(access_token, &skin, model)
        .await
        .map_err(|error| describe_texture_error(&error))?;
    fetch_with_client(&client, access_token).await
}

async fn set_cape_for(
    access_token: &str,
    cape_id: Option<&str>,
) -> Result<FetchedTextures, OpError> {
    let client = TexturesClient::production().map_err(|error| describe_texture_error(&error))?;
    client
        .set_cape(access_token, cape_id)
        .await
        .map_err(|error| describe_texture_error(&error))?;
    fetch_with_client(&client, access_token).await
}

/// Spanish messages for skin validation failures.
pub fn describe_skin_error(error: &SkinError) -> String {
    match error {
        SkinError::NotPng => "El archivo no es una imagen PNG".to_owned(),
        SkinError::TooLarge(_) => "La imagen es demasiado grande (máximo 1 MiB)".to_owned(),
        SkinError::Unreadable(_) => "No se pudo leer la imagen PNG".to_owned(),
        SkinError::InvalidDimensions(width, height) => format!(
            "Tamaño de skin inválido ({width}×{height}): Minecraft usa skins de 64×64 o 64×32 píxeles"
        ),
    }
}

/// Spanish messages for texture service failures, without hidden tokens.
pub fn describe_texture_error(error: &TextureError) -> OpError {
    match error {
        TextureError::Unauthorized => OpError::Unauthorized,
        TextureError::InvalidSkin(inner) => OpError::Message(describe_skin_error(inner)),
        TextureError::Http { status, message } => {
            let detail = message.trim();
            let suffix = if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            };
            OpError::Message(format!(
                "Minecraft rechazó la operación (HTTP {status}){suffix}"
            ))
        }
        TextureError::Network(_) => OpError::Message(
            "No hay conexión con los servicios de Minecraft; revisá internet".to_owned(),
        ),
        TextureError::Protocol(_) => {
            OpError::Message("Respuesta inesperada de los servicios de Minecraft".to_owned())
        }
        TextureError::ForbiddenUrl => {
            OpError::Message("La URL de la skin no está permitida".to_owned())
        }
    }
}

fn spawn_account_worker<F, Fut>(factory: F) -> AccountHandles
where
    F: FnOnce(watch::Receiver<bool>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = AccountOutcome>,
{
    let (done_tx, done_rx) = oneshot::channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let _ = std::thread::Builder::new()
        .name("launcraft-account".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(factory(cancel_rx)),
                Err(error) => AccountOutcome::Failed {
                    account_id: None,
                    message: format!("No se pudo iniciar el runtime: {error}"),
                },
            };
            let _ = done_tx.send(outcome);
        });
    AccountHandles {
        done: done_rx,
        cancel: cancel_tx,
    }
}

fn spawn_account_receiver<F, Fut>(factory: F) -> oneshot::Receiver<AccountOutcome>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = AccountOutcome>,
{
    let (done_tx, done_rx) = oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("launcraft-account".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(factory()),
                Err(error) => AccountOutcome::Failed {
                    account_id: None,
                    message: format!("No se pudo iniciar el runtime: {error}"),
                },
            };
            let _ = done_tx.send(outcome);
        });
    done_rx
}
async fn run_play(
    paths: Paths,
    session: Session,
    shared: Shared,
    mut cancel: watch::Receiver<bool>,
) -> OpOutcome {
    let game = if let Some(game) = installed_game(&paths) {
        game
    } else {
        match install_game(&paths, &shared, &mut cancel).await {
            Ok(game) => game,
            Err(outcome) => return *outcome,
        }
    };
    let notice = match sync_step(&paths, &shared, &mut cancel).await {
        Ok(notice) => notice,
        Err(outcome) => return *outcome,
    };
    launch_step(&paths, &game, &session, &shared, notice).await
}

async fn install_game(
    paths: &Paths,
    shared: &Shared,
    cancel: &mut watch::Receiver<bool>,
) -> Result<InstalledGame, Box<OpOutcome>> {
    set_phase(shared, WorkerPhase::Installing { percent: 0 });
    let installer = match Installer::new(
        paths.clone(),
        launcraft_core::Endpoints::default(),
        InstallOptions::default(),
    ) {
        Ok(installer) => installer,
        Err(error) => {
            return Err(Box::new(OpOutcome::Failed(format!(
                "No se pudo iniciar la descarga: {error}"
            ))));
        }
    };
    let progress_shared = Arc::clone(shared);
    let progress = move |update: InstallProgress| {
        let percent = overall_percent(update.stage, &update);
        set_phase(&progress_shared, WorkerPhase::Installing { percent });
    };
    let target = GameTarget::default();
    let install = installer.install(&target, &progress);
    tokio::pin!(install);
    tokio::select! {
        () = wait_cancel(cancel) => Err(Box::new(OpOutcome::Cancelled)),
        result = &mut install => match result {
            Ok(game) => Ok(game),
            Err(error) => Err(Box::new(OpOutcome::Failed(format!(
                "No se pudo descargar Minecraft: {error}"
            )))),
        },
    }
}

async fn sync_step(
    paths: &Paths,
    shared: &Shared,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Option<String>, Box<OpOutcome>> {
    set_phase(shared, WorkerPhase::Syncing);
    let key = TrustedKey::pack().map_err(|error| {
        Box::new(OpOutcome::Failed(format!(
            "La clave del modpack no es válida: {error}"
        )))
    })?;
    let options = SyncOptions::default();
    let sync = sync_modpack(paths, &key, &options);
    tokio::pin!(sync);
    let report = tokio::select! {
        () = wait_cancel(cancel) => return Err(Box::new(OpOutcome::Cancelled)),
        result = &mut sync => match result {
            Ok(report) => report,
            Err(error) => {
                return Err(Box::new(OpOutcome::Failed(format!(
                    "No se pudo actualizar el modpack: {error}"
                ))));
            }
        },
    };
    let mut notice = if report.warnings.is_empty() {
        None
    } else {
        Some(report.warnings.join(" · "))
    };
    match report.status {
        SyncStatus::UpToDate { .. } | SyncStatus::Updated { .. } | SyncStatus::Repaired { .. } => {}
        SyncStatus::Unavailable {
            installed_sequence: Some(_),
            reason,
        } => {
            notice = Some(format!(
                "El modpack no se pudo actualizar ({reason}); se juega con la versión instalada"
            ));
        }
        SyncStatus::Unavailable {
            installed_sequence: None,
            reason,
        } => {
            return Err(Box::new(OpOutcome::Failed(format!(
                "No hay modpack instalado y no se pudo descargar: {reason}"
            ))));
        }
    }
    Ok(notice)
}

async fn launch_step(
    paths: &Paths,
    game: &InstalledGame,
    session: &Session,
    shared: &Shared,
    notice: Option<String>,
) -> OpOutcome {
    set_phase(shared, WorkerPhase::Launching);
    let running = match launch(paths, game, session, &LaunchOptions::default()).await {
        Ok(running) => running,
        Err(error) => return OpOutcome::Failed(format!("No se pudo iniciar Minecraft: {error}")),
    };
    set_phase(
        shared,
        WorkerPhase::Running {
            game_log: running.game_log().to_path_buf(),
        },
    );
    match running.wait().await {
        Ok(()) => OpOutcome::Played { notice },
        Err(error) => OpOutcome::Failed(describe_play_error(&error)),
    }
}

fn installed_game(paths: &Paths) -> Option<InstalledGame> {
    let bytes = std::fs::read(paths.install_record()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn set_phase(shared: &Shared, phase: WorkerPhase) {
    if let Ok(mut guard) = shared.lock() {
        guard.phase = phase;
    }
}

fn overall_percent(stage: Stage, update: &InstallProgress) -> u8 {
    let stages = u64::try_from(Stage::ALL.len()).unwrap_or(1).max(1);
    let stage_index = u64::try_from(
        Stage::ALL
            .iter()
            .position(|item| *item == stage)
            .unwrap_or(0),
    )
    .unwrap_or(0);
    let (completed, total) = if update.total_bytes > 0 {
        (
            update.completed_bytes.min(update.total_bytes),
            update.total_bytes,
        )
    } else if update.total_files > 0 {
        let completed = u64::try_from(update.completed_files.min(update.total_files)).unwrap_or(0);
        let total = u64::try_from(update.total_files).unwrap_or(1).max(1);
        (completed, total)
    } else {
        (0, 1)
    };
    let numerator = (stage_index * total + completed).saturating_mul(100);
    let denominator = total.saturating_mul(stages).max(1);
    let percent = (numerator + denominator / 2) / denominator;
    u8::try_from(percent.min(100)).unwrap_or(100)
}

async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            return;
        }
    }
}

fn describe_play_error(error: &CoreError) -> String {
    match error {
        CoreError::GameCrashed {
            code,
            game_log,
            launcher_log,
        } => {
            let code = code.map_or_else(|| "desconocido".to_owned(), |value| value.to_string());
            format!(
                "Minecraft se cerró con error (código {code}). Log: {} · Log del lanzador: {}",
                game_log.display(),
                launcher_log.display()
            )
        }
        other => format!("Error al ejecutar Minecraft: {other}"),
    }
}

/// Spanish messages for Microsoft login failures, without hidden tokens.
pub fn describe_auth_error(error: &AuthError) -> String {
    match error {
        AuthError::NotConfigured => {
            "Falta configurar la aplicación de Microsoft (microsoft_client_id en prefs.toml o LAUNCRAFT_MICROSOFT_CLIENT_ID)".to_owned()
        }
        AuthError::AppNotApproved => {
            "Microsoft todavía no aprobó esta aplicación para la API de Minecraft (aka.ms/mce-reviewappid)".to_owned()
        }
        AuthError::NoMinecraftLicense => {
            "Esta cuenta de Microsoft no tiene Minecraft: Java Edition".to_owned()
        }
        AuthError::NoMinecraftProfile => "Esta cuenta no tiene perfil de Minecraft".to_owned(),
        AuthError::NoXboxAccount => {
            "La cuenta no tiene perfil de Xbox; crealo en xbox.com y probá de nuevo".to_owned()
        }
        AuthError::ChildAccount => {
            "Cuenta infantil: un adulto debe permitir Xbox Live en el grupo familiar".to_owned()
        }
        AuthError::RegionNotAllowed => {
            "Xbox Live no está disponible en la región de esta cuenta".to_owned()
        }
        AuthError::XboxRejected { code } => format!("Xbox Live rechazó la cuenta (XErr {code})"),
        AuthError::Denied(reason) => format!("Inicio de sesión cancelado ({reason})"),
        AuthError::Timeout => "Se agotó el tiempo de espera del inicio de sesión".to_owned(),
        AuthError::SessionExpired => {
            "La sesión de Microsoft venció; volvé a iniciar sesión".to_owned()
        }
        AuthError::Network(_) => "No hay conexión con Microsoft; revisá internet".to_owned(),
        AuthError::Browser(_) => "No se pudo abrir el navegador para iniciar sesión".to_owned(),
        AuthError::Keyring(_) => "No se pudo acceder al llavero del sistema".to_owned(),
        other => format!("No se pudo iniciar sesión con Microsoft: {other}"),
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
