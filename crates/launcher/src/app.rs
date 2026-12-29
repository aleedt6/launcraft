use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard;
use iced::{Size, Subscription, Task};
use launcraft_core::{InstalledState, Paths, Session};
use tokio::sync::{oneshot, watch};

use crate::motion::Motion;
use crate::prefs::Prefs;
use crate::worker::{self, OpOutcome, Shared, SharedProgress, WorkerPhase};

/// Progress polling interval while a background operation runs.
const TICK: Duration = Duration::from_millis(100);
/// Frame interval while a transition is running.
const FRAME: Duration = Duration::from_millis(16);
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

/// Window chrome state tracked for the custom caption buttons.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WindowState {
    pub maximized: bool,
    pub minimized: bool,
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
    pub(crate) motion: Motion,
    pub(crate) window: WindowState,
}

/// Interface messages.
#[derive(Debug, Clone)]
pub enum Message {
    Primary,
    PrimaryPress,
    HoverPrimary(bool),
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
    WindowResized(Size),
    Maximized(bool),
    DragWindow,
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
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
        let mut motion = Motion::new(reduced_motion(&prefs));
        motion.start_enter(Instant::now());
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
            motion,
            window: WindowState::default(),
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
        state
            .motion
            .set_calm_initial(state.activity != Activity::Idle);
        (state, task)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let now = Instant::now();
        let task = self.dispatch(message, now);
        self.motion.set_calm(self.activity != Activity::Idle, now);
        task
    }

    fn dispatch(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            Message::Primary => {
                self.motion.set_press(false, now);
                return self.primary();
            }
            Message::PrimaryPress => {
                if self.primary_enabled() {
                    self.motion.set_press(true, now);
                }
            }
            Message::HoverPrimary(hover) => {
                let enabled = self.primary_enabled();
                self.motion.set_hover(hover && enabled, now);
                if !enabled || !hover {
                    self.motion.set_press(false, now);
                }
            }
            Message::Cancel => {
                self.motion.set_press(false, now);
                self.motion.set_hover(false, now);
                if let Some(cancel) = self.cancel.take() {
                    let _ = cancel.send(true);
                }
            }
            Message::OpenFolder => return self.open_folder(),
            Message::ToggleAccount => {
                self.account_panel = !self.account_panel;
                self.motion.set_panel(self.account_panel, now);
                if self.account_panel {
                    return focus_offline_input();
                }
            }
            Message::Back => {
                self.account_panel = false;
                self.motion.set_panel(false, now);
            }
            Message::MicrosoftLogin => return self.microsoft_login(now),
            Message::OfflineNameChanged(name) => self.offline_name = name,
            Message::OfflineLogin => return self.offline_login(now),
            Message::Tick => {
                self.sync_progress();
                let target = self.target_progress();
                self.motion.set_progress(target, now);
            }
            Message::Key(event) => return self.on_key(event),
            Message::OperationDone(outcome) => return self.finish(outcome.as_ref().clone(), now),
            Message::WindowResized(size) => {
                self.window.minimized = size.width <= 0.0 || size.height <= 0.0;
            }
            Message::Maximized(maximized) => self.window.maximized = maximized,
            Message::DragWindow => return drag_window(),
            Message::MinimizeWindow => return minimize_window(),
            Message::ToggleMaximizeWindow => return toggle_maximize_window(),
            Message::CloseWindow => return close_window(),
        }
        Task::none()
    }

    /// Whether the hero action accepts hover, press and click.
    pub(crate) fn primary_enabled(&self) -> bool {
        self.activity == Activity::Idle
    }

    /// Install percentage the progress animation should move toward.
    pub(crate) fn target_progress(&self) -> f32 {
        if self.activity == Activity::Busy
            && let WorkerPhase::Installing { percent } = self.snapshot.phase
        {
            return f32::from(percent);
        }
        0.0
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let keys = keyboard::listen().map(Message::Key);
        let resizes = iced::window::resize_events().map(|(_, size)| Message::WindowResized(size));
        let ticks = if !self.window.minimized && self.motion.is_animating(Instant::now()) {
            Some(iced::time::every(FRAME).map(|_| Message::Tick))
        } else if self.activity == Activity::Busy {
            Some(iced::time::every(TICK).map(|_| Message::Tick))
        } else {
            None
        };
        match ticks {
            Some(ticks) => Subscription::batch([keys, resizes, ticks]),
            None => Subscription::batch([keys, resizes]),
        }
    }

    fn primary(&mut self) -> Task<Message> {
        if self.activity != Activity::Idle {
            return Task::none();
        }
        let now = Instant::now();
        let Some(session) = self.account.clone() else {
            self.account_panel = true;
            self.motion.set_panel(true, now);
            self.motion.set_hover(false, now);
            return focus_offline_input();
        };
        self.begin_play(session, now)
    }

    fn begin_play(&mut self, session: Session, now: Instant) -> Task<Message> {
        self.activity = Activity::Busy;
        self.error = None;
        self.notice = None;
        self.account_panel = false;
        self.motion.set_panel(false, now);
        self.motion.set_hover(false, now);
        self.motion.set_press(false, now);
        self.motion.set_progress(0.0, now);
        self.reset_shared(
            WorkerPhase::Installing { percent: 0 },
            Some(session.clone()),
        );
        let handles = worker::start_play(self.paths.clone(), session, Arc::clone(&self.shared));
        self.cancel = Some(handles.cancel);
        task_from_rx(handles.done)
    }

    fn microsoft_login(&mut self, now: Instant) -> Task<Message> {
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
        self.motion.set_panel(false, now);
        self.motion.set_hover(false, now);
        self.motion.set_press(false, now);
        self.motion.set_progress(0.0, now);
        self.reset_shared(WorkerPhase::Authenticating, self.account.clone());
        let handles =
            worker::start_microsoft(self.paths.clone(), client_id, Arc::clone(&self.shared));
        self.cancel = Some(handles.cancel);
        task_from_rx(handles.done)
    }

    fn offline_login(&mut self, now: Instant) -> Task<Message> {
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
        self.motion.set_panel(false, now);
        self.begin_play(session, now)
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
            let now = Instant::now();
            return if self.account_panel {
                self.offline_login(now)
            } else {
                self.motion.set_press(false, now);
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

    fn finish(&mut self, outcome: OpOutcome, now: Instant) -> Task<Message> {
        self.sync_progress();
        self.cancel = None;
        self.activity = Activity::Idle;
        self.installed = InstalledState::load(&self.paths).ok().flatten();
        self.game_installed = self.paths.install_record().is_file();
        self.snapshot.phase = WorkerPhase::Idle;
        self.motion.set_press(false, now);
        self.motion.set_hover(false, now);
        self.motion.set_progress(0.0, now);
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

    /// Jumps every transition to its end state (tests and snapshots).
    #[cfg(test)]
    pub(crate) fn settle_animations(&mut self) {
        let now = Instant::now();
        self.motion.set_calm(self.activity != Activity::Idle, now);
        self.motion.set_progress(self.target_progress(), now);
        self.motion.settle();
    }
}

fn reduced_motion(prefs: &Prefs) -> bool {
    let from_env = std::env::var("LAUNCRAFT_REDUCE_MOTION")
        .ok()
        .and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        });
    from_env.or(prefs.reduce_motion).unwrap_or(false)
}

pub(crate) fn offline_input_id() -> iced::widget::Id {
    iced::widget::Id::new(OFFLINE_INPUT_ID)
}

fn focus_offline_input() -> Task<Message> {
    iced::widget::operation::focus(offline_input_id())
}

fn drag_window() -> Task<Message> {
    iced::window::latest().and_then(iced::window::drag)
}

fn minimize_window() -> Task<Message> {
    iced::window::latest().and_then(|id| iced::window::minimize(id, true))
}

fn close_window() -> Task<Message> {
    iced::window::latest().and_then(iced::window::close)
}

fn toggle_maximize_window() -> Task<Message> {
    iced::window::latest().and_then(|id| {
        iced::window::toggle_maximize::<()>(id)
            .then(move |()| iced::window::is_maximized(id))
            .map(Message::Maximized)
    })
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
