use launcraft_core::{
    AuthError, CoreError, GameTarget, InstallOptions, InstallProgress, InstalledGame, Installer,
    LaunchOptions, MicrosoftAuth, Paths, Session, Stage, SyncOptions, SyncStatus, SystemBrowser,
    SystemTokenStore, TrustedKey, launch, sync_modpack,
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
}

impl Default for SharedProgress {
    fn default() -> Self {
        Self {
            phase: WorkerPhase::Idle,
            session: None,
        }
    }
}

pub type Shared = Arc<Mutex<SharedProgress>>;

/// Result of one background operation.
#[derive(Debug, Clone)]
pub enum OpOutcome {
    Played {
        notice: Option<String>,
    },
    Restored {
        session: Option<Box<Session>>,
        notice: Option<String>,
    },
    Cancelled,
    Failed(String),
}

pub struct Handles {
    pub done: oneshot::Receiver<OpOutcome>,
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

/// Signs in with Microsoft in the browser and continues straight into the game.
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
        let login = auth.login(&SystemBrowser, &SystemTokenStore);
        tokio::pin!(login);
        let session = tokio::select! {
            () = wait_cancel(&mut cancel) => return OpOutcome::Cancelled,
            result = &mut login => match result {
                Ok(session) => session,
                Err(error) => return OpOutcome::Failed(describe_auth_error(&error)),
            },
        };
        if let Ok(mut guard) = shared.lock() {
            guard.session = Some(session.clone());
        }
        run_play(paths, session, shared, cancel).await
    });
    Handles {
        done: done_rx,
        cancel: cancel_tx,
    }
}

/// Tries to restore a saved Microsoft session on startup.
pub fn start_restore(client_id: String, shared: Shared) -> oneshot::Receiver<OpOutcome> {
    let (done_tx, done_rx) = oneshot::channel();
    spawn_worker(shared, done_tx, move |shared| async move {
        let auth = match MicrosoftAuth::new(client_id) {
            Ok(auth) => auth,
            Err(error) => {
                return OpOutcome::Restored {
                    session: None,
                    notice: Some(describe_auth_error(&error)),
                };
            }
        };
        match auth.restore(&SystemTokenStore).await {
            Ok(Some(session)) => {
                if let Ok(mut guard) = shared.lock() {
                    guard.session = Some(session.clone());
                }
                OpOutcome::Restored {
                    session: Some(Box::new(session)),
                    notice: None,
                }
            }
            Ok(None) => OpOutcome::Restored {
                session: None,
                notice: None,
            },
            Err(error) => OpOutcome::Restored {
                session: None,
                notice: Some(describe_auth_error(&error)),
            },
        }
    });
    done_rx
}

fn spawn_worker<F, Fut>(shared: Shared, done: oneshot::Sender<OpOutcome>, factory: F)
where
    F: FnOnce(Shared) -> Fut + Send + 'static,
    Fut: Future<Output = OpOutcome>,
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
