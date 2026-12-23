use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::keyboard;
use iced::{Subscription, Task};
use launcraft_core::{InstalledState, Paths, Session};
use tokio::sync::{oneshot, watch};

use crate::prefs::Prefs;
use crate::worker::{self, OpOutcome, Shared, SharedProgress, WorkerPhase};

const TICK: Duration = Duration::from_millis(100);
const OFFLINE_INPUT_ID: &str = "offline-name";
/// Public client ID of the Launcraft application registered in Microsoft Entra ID.
pub(crate) const DEFAULT_MICROSOFT_CLIENT_ID: &str = "8175411a-d088-4e86-812b-7654097b88ad";

/// What the launcher is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Busy,
    Restoring,
}

/// Desktop launcher state.
pub struct Launcher {
    pub(crate) paths: Paths,
    pub(crate) account: Option<Session>,
    pub(crate) prefs: Prefs,
    pub(crate) installed: Option<InstalledState>,
    pub(crate) game_installed: bool,
    pub(crate) activity: Activity,
    pub(crate) error: Option<String>,
    pub(crate) notice: Option<String>,
    pub(crate) account_panel: bool,
    pub(crate) offline_name: String,
    pub(crate) shared: Shared,
    pub(crate) snapshot: SharedProgress,
    pub(crate) cancel: Option<watch::Sender<bool>>,
    pub(crate) microsoft_client_id: Option<String>,
}

/// Interface messages.
#[derive(Debug, Clone)]
pub enum Message {
    Primary,
    Cancel,
    OpenFolder,
    ToggleAccount,
    Back,
    MicrosoftLogin,
    OfflineNameChanged(String),
    OfflineLogin,
    Tick,
    Key(keyboard::Event),
    OperationDone(Arc<OpOutcome>),
}

impl Launcher {
    pub fn new() -> (Self, Task<Message>) {
        let paths = Paths::user().unwrap_or_else(|_| {
            Paths::new(
                std::env::current_dir()
                    .unwrap_or_else(|_| ".".into())
                    .join("launcraft-data"),
            )
        });
        Self::from_paths(paths)
    }

    /// Builds the interface state for the data directory at `paths`.
    pub(crate) fn from_paths(paths: Paths) -> (Self, Task<Message>) {
        let prefs = Prefs::load(&paths);
        let installed = InstalledState::load(&paths).ok().flatten();
        let game_installed = paths.install_record().is_file();
        let offline_name = prefs.offline_username.clone().unwrap_or_default();
        let microsoft_client_id = std::env::var("LAUNCRAFT_MICROSOFT_CLIENT_ID")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                prefs
                    .microsoft_client_id
                    .clone()
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| Some(DEFAULT_MICROSOFT_CLIENT_ID.to_owned()));
        let shared = Arc::new(Mutex::new(SharedProgress::default()));
        let mut state = Self {
            paths,
            account: None,
            prefs,
            installed,
            game_installed,
            activity: Activity::Idle,
            error: None,
            notice: None,
            account_panel: false,
            offline_name,
            shared,
            snapshot: SharedProgress::default(),
            cancel: None,
            microsoft_client_id,
        };
        if state.prefs.offline_unlocked
            && state.prefs.last_account.as_deref() == Some("offline")
            && let Some(name) = state.prefs.offline_username.clone()
            && let Ok(session) = Session::offline(&name)
        {
            state.account = Some(session);
        }
        let mut task = Task::none();
        if state.account.is_none()
            && state.prefs.last_account.as_deref() == Some("microsoft")
            && let Some(client_id) = state.microsoft_client_id.clone()
        {
            state.activity = Activity::Restoring;
            let done = worker::start_restore(client_id, Arc::clone(&state.shared));
            task = task_from_rx(done);
        }
        (state, task)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Primary => self.primary(),
            Message::Cancel => {
                if let Some(cancel) = self.cancel.take() {
                    let _ = cancel.send(true);
                }
                Task::none()
            }
            Message::OpenFolder => self.open_folder(),
            Message::ToggleAccount => {
                self.account_panel = !self.account_panel;
                if self.account_panel {
                    focus_offline_input()
                } else {
                    Task::none()
                }
            }
            Message::Back => {
                self.account_panel = false;
                Task::none()
            }
            Message::MicrosoftLogin => self.microsoft_login(),
            Message::OfflineNameChanged(name) => {
                self.offline_name = name;
                Task::none()
            }
            Message::OfflineLogin => self.offline_login(),
            Message::Tick => {
                self.sync_progress();
                Task::none()
            }
            Message::Key(event) => self.on_key(event),
            Message::OperationDone(outcome) => self.finish(outcome.as_ref().clone()),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let keys = keyboard::listen().map(Message::Key);
        if self.activity == Activity::Busy {
            let ticks = iced::time::every(TICK).map(|_| Message::Tick);
            Subscription::batch([keys, ticks])
        } else {
            keys
        }
    }

    fn primary(&mut self) -> Task<Message> {
        if self.activity != Activity::Idle {
            return Task::none();
        }
        let Some(session) = self.account.clone() else {
            self.account_panel = true;
            return focus_offline_input();
        };
        self.begin_play(session)
    }

    fn begin_play(&mut self, session: Session) -> Task<Message> {
        self.activity = Activity::Busy;
        self.error = None;
        self.notice = None;
        self.account_panel = false;
        self.reset_shared(
            WorkerPhase::Installing { percent: 0 },
            Some(session.clone()),
        );
        let handles = worker::start_play(self.paths.clone(), session, Arc::clone(&self.shared));
        self.cancel = Some(handles.cancel);
        task_from_rx(handles.done)
    }

    fn microsoft_login(&mut self) -> Task<Message> {
        if self.activity != Activity::Idle {
            return Task::none();
        }
        let Some(client_id) = self.microsoft_client_id.clone() else {
            self.error = Some(
                "Falta configurar la aplicación de Microsoft (microsoft_client_id en prefs.toml o LAUNCRAFT_MICROSOFT_CLIENT_ID)"
                    .to_owned(),
            );
            return Task::none();
        };
        self.activity = Activity::Busy;
        self.error = None;
        self.notice = None;
        self.account_panel = false;
        self.reset_shared(WorkerPhase::Authenticating, self.account.clone());
        let handles =
            worker::start_microsoft(self.paths.clone(), client_id, Arc::clone(&self.shared));
        self.cancel = Some(handles.cancel);
        task_from_rx(handles.done)
    }

    fn offline_login(&mut self) -> Task<Message> {
        if self.activity != Activity::Idle {
            return Task::none();
        }
        if !self.prefs.offline_unlocked {
            self.error = Some(
                "Primero iniciá sesión con Microsoft una vez para habilitar el modo sin conexión"
                    .to_owned(),
            );
            return Task::none();
        }
        let name = self.offline_name.trim().to_owned();
        let Some(session) = self.accept_offline(&name) else {
            self.error = Some("Nombre inválido: usá de 3 a 16 letras, números o _".to_owned());
            return Task::none();
        };
        self.account = Some(session.clone());
        self.account_panel = false;
        self.error = None;
        self.begin_play(session)
    }

    fn accept_offline(&mut self, name: &str) -> Option<Session> {
        let session = Session::offline(name).ok()?;
        self.prefs.offline_username = Some(session.username.clone());
        self.prefs.last_account = Some("offline".to_owned());
        self.prefs.save(&self.paths);
        Some(session)
    }

    fn open_folder(&mut self) -> Task<Message> {
        let dir = self.paths.instance_dir();
        if let Err(error) = std::fs::create_dir_all(&dir)
            .map_err(|error| error.to_string())
            .and_then(|()| open::that_detached(&dir).map_err(|error| error.to_string()))
        {
            self.notice = Some(format!("No se pudo abrir la carpeta: {error}"));
        }
        Task::none()
    }

    fn on_key(&mut self, event: keyboard::Event) -> Task<Message> {
        if let keyboard::Event::KeyPressed { key, .. } = event
            && key == keyboard::Key::Named(keyboard::key::Named::Enter)
        {
            return if self.account_panel {
                self.offline_login()
            } else {
                self.primary()
            };
        }
        Task::none()
    }

    fn reset_shared(&mut self, phase: WorkerPhase, session: Option<Session>) {
        let progress = SharedProgress { phase, session };
        if let Ok(mut guard) = self.shared.lock() {
            *guard = progress.clone();
        }
        self.snapshot = progress;
    }

    fn sync_progress(&mut self) {
        if self.activity == Activity::Idle {
            return;
        }
        let progress = match self.shared.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        if let Some(session) = progress.session.clone()
            && self.account.as_ref() != Some(&session)
        {
            self.prefs.last_account = Some("microsoft".to_owned());
            self.prefs.offline_unlocked = true;
            self.prefs.save(&self.paths);
            self.account = Some(session);
        }
        self.snapshot = progress;
    }

    fn finish(&mut self, outcome: OpOutcome) -> Task<Message> {
        self.sync_progress();
        self.cancel = None;
        self.activity = Activity::Idle;
        self.installed = InstalledState::load(&self.paths).ok().flatten();
        self.game_installed = self.paths.install_record().is_file();
        self.snapshot.phase = WorkerPhase::Idle;
        match outcome {
            OpOutcome::Played { notice } => {
                self.error = None;
                self.notice = notice;
            }
            OpOutcome::Restored { session, notice } => {
                if let Some(session) = session.map(|boxed| *boxed) {
                    self.account = Some(session);
                    self.prefs.last_account = Some("microsoft".to_owned());
                    self.prefs.offline_unlocked = true;
                    self.prefs.save(&self.paths);
                } else if self.prefs.last_account.as_deref() == Some("microsoft") {
                    self.prefs.last_account = None;
                    self.prefs.save(&self.paths);
                }
                self.notice = notice;
            }
            OpOutcome::Cancelled => {
                self.notice = Some("Cancelado".to_owned());
            }
            OpOutcome::Failed(message) => {
                self.error = Some(message);
                self.notice = None;
            }
        }
        Task::none()
    }
}

pub(crate) fn offline_input_id() -> iced::widget::Id {
    iced::widget::Id::new(OFFLINE_INPUT_ID)
}

fn focus_offline_input() -> Task<Message> {
    iced::widget::operation::focus(offline_input_id())
}

fn task_from_rx(rx: oneshot::Receiver<OpOutcome>) -> Task<Message> {
    Task::perform(rx, |result| {
        let outcome = result.unwrap_or_else(|_| {
            OpOutcome::Failed("La operación en segundo plano se interrumpió".to_owned())
        });
        Message::OperationDone(Arc::new(outcome))
    })
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
