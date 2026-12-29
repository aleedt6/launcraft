use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard;
use iced::{Point, Subscription, Task};
use launcraft_core::{
    Account, AccountKind, AccountsFile, AuthState, InstalledState, LegacyState, Paths,
    PlayerTextures, Session, SkinImage, SkinModel, has_legacy_refresh_token, load_skin_file,
    migrate_legacy, move_scoped_refresh_token, now_unix,
};
use tokio::sync::{oneshot, watch};

use crate::motion::Motion;
use crate::prefs::Prefs;
use crate::profile::{
    ConfirmAction, MenuChoice, PendingNext, ProfileUi, ProfileView, ToastKind,
    VIEWER_ACTIVE_INTERVAL, VIEWER_REST_INTERVAL,
};
use crate::worker::{self, AccountOutcome, OpOutcome, Shared, SharedProgress, WorkerPhase};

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
    pub(crate) accounts: AccountsFile,
    pub(crate) sessions: HashMap<String, Session>,
    pub(crate) skins: HashMap<String, Arc<SkinImage>>,
    pub(crate) textures: HashMap<String, PlayerTextures>,
    pub(crate) restoring: HashSet<String>,
    pub(crate) fetching: HashSet<String>,
    pub(crate) profile: ProfileUi,
}

/// Interface messages.
#[derive(Debug, Clone)]
pub enum Message {
    Primary,
    PrimaryPress,
    HoverPrimary(bool),
    Cancel,
    OpenFolder,
    Back,
    MicrosoftLogin,
    OfflineNameChanged(String),
    OfflineLogin,
    Tick,
    Key(keyboard::Event),
    OperationDone(Arc<OpOutcome>),
    AccountDone(Arc<AccountOutcome>),
    WindowEvent(iced::window::Event),
    Maximized(bool),
    DragWindow,
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    // ── Profile panel ──
    HoverProfileChip(bool),
    OpenProfile,
    CloseProfile,
    ProfileBack,
    ProfileView(ProfileView),
    ToggleDropdown,
    CloseDropdown,
    SelectAccount(String),
    AccountMenu(String),
    AccountMenuChoice(String, MenuChoice),
    AddMicrosoft,
    CancelAuth,
    AddOfflineNameChanged(String),
    AddOfflinePickSkin,
    AddOfflineClearSkin,
    AddOfflineCreate,
    RenameChanged(String),
    RenameSubmit,
    ChooseSkinFile,
    SkinFileDialog(Option<PathBuf>),
    SkinModelPicked(SkinModel),
    SkinSave,
    SkinCancel,
    ViewerPress,
    ViewerRelease,
    ViewerMoved(Point),
    ViewerScroll(f32),
    ViewerDoubleClick,
    ViewerPose(crate::skin3d::ViewerPose),
    ViewerOverlay(bool),
    CapeEquip(String),
    CapeRemove,
    ConfirmAccept,
    ConfirmCancel,
    DismissToast,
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

        let mut accounts = AccountsFile::load(&paths);
        let legacy = LegacyState {
            last_account: prefs.last_account.clone(),
            offline_username: prefs.offline_username.clone(),
            offline_unlocked: prefs.offline_unlocked,
        };
        if migrate_legacy(&mut accounts, &legacy, now_unix()) {
            let _ = accounts.save(&paths);
        }
        let mut skins = HashMap::new();
        for account in &accounts.accounts {
            if let Some(bytes) = load_skin_file(&paths, &account.id)
                && let Ok(image) = SkinImage::from_png(&bytes)
            {
                skins.insert(account.id.clone(), Arc::new(image));
            }
        }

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
            accounts,
            sessions: HashMap::new(),
            skins,
            textures: HashMap::new(),
            restoring: HashSet::new(),
            fetching: HashSet::new(),
            profile: ProfileUi::default(),
        };
        state.refresh_account();

        let now = Instant::now();
        let mut task = Task::none();
        let selected_microsoft = state
            .accounts
            .selected_account()
            .filter(|account| account.is_microsoft())
            .cloned();
        if let Some(account) = selected_microsoft {
            if account.auth == AuthState::Active {
                if let Some(restore) = state.request_restore(&account.id, now) {
                    state.activity = Activity::Restoring;
                    task = restore;
                } else if let Some(stored) = state.accounts.find_mut(&account.id) {
                    stored.auth = AuthState::NeedsLogin;
                    let _ = state.accounts.save(&state.paths);
                }
            }
        } else if !cfg!(test)
            && state.accounts.selected.is_none()
            && state.prefs.last_account.as_deref() == Some("microsoft")
            && has_legacy_refresh_token()
            && let Some(client_id) = state.microsoft_client_id.clone()
        {
            state.activity = Activity::Restoring;
            task = account_task(worker::start_restore_legacy(client_id));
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
        self.profile_tick(now);
        self.refresh_viewer(now);
        task
    }

    #[expect(
        clippy::too_many_lines,
        reason = "a single dispatch table keeps every launcher message visible in one place"
    )]
    fn dispatch(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            Message::Primary => {
                self.motion.set_press(false, now);
                return self.primary(now);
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
                return self
                    .register_progress_account(now)
                    .unwrap_or_else(Task::none);
            }
            Message::Key(event) => return self.on_key(event, now),
            Message::OperationDone(outcome) => return self.finish(outcome.as_ref().clone(), now),
            Message::AccountDone(outcome) => {
                return self.handle_account_outcome(outcome.as_ref().clone(), now);
            }
            Message::WindowEvent(event) => return self.on_window_event(event, now),
            Message::Maximized(maximized) => self.window.maximized = maximized,
            Message::DragWindow => return drag_window(),
            Message::MinimizeWindow => return minimize_window(),
            Message::ToggleMaximizeWindow => return toggle_maximize_window(),
            Message::CloseWindow => return close_window(),
            Message::HoverProfileChip(hover) => {
                self.motion
                    .set_chip(hover && self.activity != Activity::Busy, now);
            }
            Message::OpenProfile => return self.open_profile(now),
            Message::CloseProfile => return self.close_profile(now),
            Message::ProfileBack => return self.profile_back(now),
            Message::ProfileView(view) => {
                if self.profile.pending.is_some() && view != ProfileView::SkinChange {
                    self.profile.confirm = Some(ConfirmAction::DiscardSkin {
                        next: PendingNext::View(view),
                    });
                } else {
                    self.set_profile_view(view, now);
                    return self.on_view_opened(view, now);
                }
            }
            Message::ToggleDropdown => self.toggle_dropdown(now),
            Message::CloseDropdown => self.close_dropdown(now),
            Message::SelectAccount(id) => return self.request_select_account(id, now),
            Message::AccountMenu(id) => self.toggle_account_menu(id),
            Message::AccountMenuChoice(id, choice) => {
                return self.account_menu_choice(id, choice, now);
            }
            Message::AddMicrosoft => return self.start_auth(None, now),
            Message::CancelAuth => self.cancel_auth(now),
            Message::AddOfflineNameChanged(name) => self.add_offline_name_changed(name),
            Message::AddOfflinePickSkin | Message::ChooseSkinFile => {
                return Self::choose_skin_file();
            }
            Message::AddOfflineClearSkin => self.add_offline_clear_skin(now),
            Message::AddOfflineCreate => return self.create_offline_account(now),
            Message::RenameChanged(name) => self.rename_changed(name),
            Message::RenameSubmit => self.rename_submit(now),
            Message::SkinFileDialog(path) => return self.skin_file_dialog(path.as_deref(), now),
            Message::SkinModelPicked(model) => self.skin_model_picked(model, now),
            Message::SkinSave => return self.save_skin(now),
            Message::SkinCancel => self.cancel_skin(now),
            Message::ViewerPress => {
                self.profile.viewer.dragging = true;
                self.profile.viewer.last_pointer = None;
            }
            Message::ViewerRelease => {
                self.profile.viewer.dragging = false;
                self.profile.viewer.last_pointer = None;
            }
            Message::ViewerMoved(position) => return self.viewer_moved(position),
            Message::ViewerScroll(delta) => self.viewer_scrolled(delta),
            Message::ViewerDoubleClick => {
                self.profile.viewer.camera = crate::skin3d::ViewerCamera::default();
                self.profile.viewer.dirty = true;
            }
            Message::ViewerPose(pose) => {
                self.profile.pose = pose;
                self.profile.viewer.last_tick = None;
                self.profile.viewer.dirty = true;
            }
            Message::ViewerOverlay(value) => {
                self.profile.viewer.overlay = value;
                self.profile.viewer.dirty = true;
            }
            Message::CapeEquip(id) => return self.cape_action(Some(id.as_str()), now),
            Message::CapeRemove => return self.cape_action(None, now),
            Message::ConfirmAccept => return self.confirm_accept(now),
            Message::ConfirmCancel => self.confirm_cancel(),
            Message::DismissToast => self.dismiss_toast(now),
        }
        Task::none()
    }

    /// Whether the hero action accepts hover, press and click.
    pub(crate) fn primary_enabled(&self) -> bool {
        self.activity == Activity::Idle
    }

    /// Whether Minecraft is currently running (decorative animation pauses).
    pub(crate) fn game_running(&self) -> bool {
        self.activity == Activity::Busy
            && matches!(self.snapshot.phase, WorkerPhase::Running { .. })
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
        let windows = iced::window::events().map(|(_, event)| Message::WindowEvent(event));
        let now = Instant::now();
        let interval = if self.window.minimized {
            None
        } else if self.motion.is_animating(now) {
            Some(FRAME)
        } else if self.viewer_wants_frames(now) {
            Some(
                if self.profile.pose.is_animated() || self.profile.viewer.dragging {
                    VIEWER_ACTIVE_INTERVAL
                } else {
                    VIEWER_REST_INTERVAL
                },
            )
        } else if self.activity == Activity::Busy {
            Some(TICK)
        } else {
            None
        };
        match interval {
            Some(interval) => {
                let ticks = iced::time::every(interval).map(|_| Message::Tick);
                Subscription::batch([keys, windows, ticks])
            }
            None => Subscription::batch([keys, windows]),
        }
    }

    fn primary(&mut self, now: Instant) -> Task<Message> {
        if self.activity != Activity::Idle {
            return Task::none();
        }
        let Some(session) = self.account.clone() else {
            if self.accounts.accounts.is_empty() {
                self.account_panel = true;
                self.motion.set_panel(true, now);
                self.motion.set_hover(false, now);
                return focus_offline_input();
            }
            if let Some(selected) = self.accounts.selected_account().cloned() {
                if selected.is_microsoft()
                    && selected.auth == AuthState::Active
                    && let Some(task) = self.request_restore(&selected.id, now)
                {
                    self.show_toast("Restaurando la sesión…", ToastKind::Info, now);
                    return task;
                }
                self.refresh_account();
            }
            self.show_toast("Volvé a iniciar sesión para jugar", ToastKind::Info, now);
            return self.open_profile(now);
        };
        self.begin_play(session, now)
    }

    fn begin_play(&mut self, session: Session, now: Instant) -> Task<Message> {
        if self.profile.open {
            self.close_profile_now(now);
        }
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
        let now = now_unix();
        if let Some(existing) = self
            .accounts
            .find_by_uuid(AccountKind::Offline, session.uuid)
            .map(|account| account.id.clone())
        {
            self.accounts.select(&existing);
            self.accounts.touch(&existing, now);
        } else if let Ok(account) = Account::offline(name, SkinModel::Classic, None, now) {
            let id = account.id.clone();
            self.accounts.upsert(account);
            self.accounts.select(&id);
        }
        let _ = self.accounts.save(&self.paths);
        self.refresh_account();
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

    fn on_key(&mut self, event: keyboard::Event, now: Instant) -> Task<Message> {
        let keyboard::Event::KeyPressed { key, .. } = event else {
            return Task::none();
        };
        if key == keyboard::Key::Named(keyboard::key::Named::Escape) && self.profile.open {
            if self.profile.confirm.is_some() {
                self.confirm_cancel();
            } else if self.profile.dropdown_open {
                self.close_dropdown(now);
            } else if self.profile.menu_for.is_some() {
                self.profile.menu_for = None;
            } else {
                return self.profile_back(now);
            }
            return Task::none();
        }
        if key == keyboard::Key::Named(keyboard::key::Named::Enter) {
            if self.profile.open {
                // Enter inside panel forms is handled by the focused inputs;
                // avoid launching the game while the panel is open.
                return Task::none();
            }
            self.motion.set_press(false, now);
            return if self.account_panel {
                self.offline_login(now)
            } else {
                self.primary(now)
            };
        }
        Task::none()
    }

    fn on_window_event(&mut self, event: iced::window::Event, now: Instant) -> Task<Message> {
        match event {
            iced::window::Event::Resized(size) => {
                self.window.minimized = size.width <= 0.0 || size.height <= 0.0;
            }
            iced::window::Event::FileHovered(_) => {
                if self.viewer_on_screen(now) {
                    self.profile.activity.drop_hover = true;
                }
            }
            iced::window::Event::FilesHoveredLeft => {
                self.profile.activity.drop_hover = false;
            }
            iced::window::Event::FileDropped(path) => {
                self.profile.activity.drop_hover = false;
                if self.viewer_on_screen(now) {
                    return self.skin_path_arrived(&path, now);
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn on_view_opened(&mut self, view: ProfileView, _now: Instant) -> Task<Message> {
        match view {
            ProfileView::AddAccount => {
                self.profile.error = None;
                Task::none()
            }
            ProfileView::AddOffline => {
                self.profile.add_error = None;
                Task::none()
            }
            ProfileView::SkinChange | ProfileView::Capes => {
                let Some(account) = self.accounts.selected_account().cloned() else {
                    return Task::none();
                };
                if account.is_microsoft() {
                    self.ensure_textures(&account.id, true)
                        .unwrap_or_else(Task::none)
                } else {
                    Task::none()
                }
            }
            ProfileView::Accounts | ProfileView::Main | ProfileView::Rename => Task::none(),
        }
    }

    fn viewer_moved(&mut self, position: Point) -> Task<Message> {
        let viewer = &mut self.profile.viewer;
        if viewer.dragging {
            if let Some(last) = viewer.last_pointer {
                let dx = position.x - last.x;
                let dy = position.y - last.y;
                viewer.camera.yaw += dx * 0.012;
                viewer.camera.pitch = (viewer.camera.pitch + dy * 0.009).clamp(-0.42, 0.55);
            }
            viewer.last_pointer = Some(position);
            viewer.dirty = true;
        } else {
            // Subtle head glance toward the cursor inside the viewer bounds.
            let (width, height) = crate::skin3d::buffer_size_f32();
            let nx = ((position.x / width) * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ny = ((position.y / height) * 2.0 - 1.0).clamp(-1.0, 1.0);
            viewer.glance_target = (nx, ny);
        }
        Task::none()
    }

    fn viewer_scrolled(&mut self, delta: f32) {
        let viewer = &mut self.profile.viewer;
        viewer.camera.zoom = (viewer.camera.zoom - delta * 0.08).clamp(0.62, 1.5);
        viewer.dirty = true;
    }

    fn reset_shared(&mut self, phase: WorkerPhase, session: Option<Session>) {
        let progress = SharedProgress {
            phase,
            session,
            account: None,
        };
        if let Ok(mut guard) = self.shared.lock() {
            *guard = progress.clone();
        }
        self.snapshot = progress;
    }

    fn sync_progress(&mut self) {
        if self.activity == Activity::Idle {
            return;
        }
        if let Ok(guard) = self.shared.lock() {
            self.snapshot = guard.clone();
        }
    }

    /// Stores the account created by the main "Entrar con Microsoft" flow.
    fn register_progress_account(&mut self, now: Instant) -> Option<Task<Message>> {
        let progress = match self.shared.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return None,
        };
        let account = progress.account?;
        let session = progress.session?;
        if let Ok(mut guard) = self.shared.lock() {
            guard.account = None;
        }
        let existing = self
            .accounts
            .find_by_uuid(AccountKind::Microsoft, session.uuid)
            .map(|a| a.id.clone());
        let selected = match existing {
            Some(existing_id) if existing_id != account.id => {
                let _ = move_scoped_refresh_token(&account.id, &existing_id);
                self.sessions.remove(&account.id);
                self.sessions.insert(existing_id.clone(), session.clone());
                if let Some(stored) = self.accounts.find_mut(&existing_id) {
                    stored.username.clone_from(&session.username);
                    stored.auth = AuthState::Active;
                }
                existing_id
            }
            Some(existing_id) => {
                self.sessions.insert(existing_id.clone(), session.clone());
                if let Some(stored) = self.accounts.find_mut(&existing_id) {
                    stored.username.clone_from(&session.username);
                    stored.auth = AuthState::Active;
                }
                existing_id
            }
            None => {
                self.sessions.insert(account.id.clone(), session.clone());
                self.accounts.upsert(account.clone());
                account.id
            }
        };
        self.accounts.select(&selected);
        self.accounts.touch(&selected, now_unix());
        self.prefs.offline_unlocked = true;
        self.prefs.save(&self.paths);
        let _ = self.accounts.save(&self.paths);
        self.refresh_account();
        self.profile.viewer.dirty = true;
        self.show_toast(
            format!("Sesión iniciada como {}", session.username),
            ToastKind::Success,
            now,
        );
        self.ensure_textures(&selected, false)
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
        self.motion.set_sheet(self.profile.open, now);
        self.motion.set_dropdown(self.profile.dropdown_open, now);
        if self.profile.toast.as_ref().is_some_and(|toast| toast.open) {
            self.motion.set_toast(true, now);
        }
        self.motion.settle();
        self.profile_tick(now);
        self.refresh_viewer(now);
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

pub(crate) fn account_task(rx: oneshot::Receiver<AccountOutcome>) -> Task<Message> {
    Task::perform(rx, |result| {
        Message::AccountDone(Arc::new(result.unwrap_or(AccountOutcome::Failed {
            account_id: None,
            message: "La operación en segundo plano se interrumpió".to_owned(),
        })))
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
