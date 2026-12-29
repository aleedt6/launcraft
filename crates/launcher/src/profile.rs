//! Multi-account profile panel: state, account operations and viewer rendering.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use iced::widget::image;
use iced::{Point, Task};
use launcraft_core::{
    Account, AccountKind, AuthState, Session, SkinImage, SkinModel, forget_scoped_refresh_token,
    load_skin_file, move_scoped_refresh_token, now_unix, remove_skin_file, save_skin_file,
};

use crate::app::{Launcher, Message};
use crate::motion::t;
use crate::skin3d::{self, RenderRequest, ViewerCamera, ViewerPose};
use crate::worker::{self, AccountOutcome, FetchedTextures, OpError};

/// Seconds a toast stays on screen before leaving.
const TOAST_LIFETIME: Duration = Duration::from_millis(3200);
/// Interval of the resting viewer animation (idle breathing).
pub const VIEWER_REST_INTERVAL: Duration = Duration::from_millis(66);
/// Interval while a walk/run/sneak or drag animation is running.
pub const VIEWER_ACTIVE_INTERVAL: Duration = Duration::from_millis(33);

/// Views inside the profile panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileView {
    #[default]
    Main,
    AddAccount,
    AddOffline,
    Accounts,
    SkinChange,
    Capes,
    Rename,
}

/// What to do after confirming that pending skin changes are discarded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingNext {
    Close,
    Select(String),
    View(ProfileView),
}

/// Confirmation dialogs shown above the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteAccount { id: String },
    RenameOffline { id: String, new_name: String },
    DiscardSkin { next: PendingNext },
}

/// Contextual actions of the three-dot account menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuChoice {
    Select,
    ViewProfile,
    ChangeSkin,
    Reauth,
    SignOut,
    Delete,
    Rename,
    ChangeModel,
}

/// Toast visual tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

/// Floating notification shown at the bottom of the window.
#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub open: bool,
    pub born: Instant,
}

/// A skin edit waiting to be saved (new PNG, model change, or both).
#[derive(Debug, Clone)]
pub struct PendingSkin {
    pub target: String,
    /// Normalized 64×64 PNG when the player chose a new image.
    pub png: Option<Vec<u8>>,
    pub skin: Arc<SkinImage>,
    pub model: SkinModel,
    pub original_model: SkinModel,
    pub source_name: String,
}

impl PendingSkin {
    /// Whether there is anything to save.
    pub fn is_dirty(&self) -> bool {
        self.png.is_some() || self.model != self.original_model
    }
}

/// Orbit camera and render cache of the 3D viewer.
pub struct ViewerState {
    pub camera: ViewerCamera,
    pub clock: f32,
    pub last_tick: Option<Instant>,
    pub glance: (f32, f32),
    pub glance_target: (f32, f32),
    pub dragging: bool,
    pub last_pointer: Option<Point>,
    pub dirty: bool,
    /// Whether the second layer (hat, jacket, sleeves, pants) is drawn.
    pub overlay: bool,
    pub frame: Option<image::Handle>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            camera: ViewerCamera::default(),
            clock: 0.0,
            last_tick: None,
            glance: (0.0, 0.0),
            glance_target: (0.0, 0.0),
            dragging: false,
            last_pointer: None,
            dirty: true,
            overlay: true,
            frame: None,
        }
    }
}

/// Transient flags of the profile panel.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProfileActivity {
    /// A skin upload is in flight.
    pub uploading: bool,
    /// A PNG is being dragged over the viewer.
    pub drop_hover: bool,
    /// Browser sign-in in progress (adding or re-authenticating an account).
    pub auth_busy: bool,
}

/// All state owned by the profile panel.
pub struct ProfileUi {
    /// Logical open state (the slide animation lives in `Motion::sheet`).
    pub open: bool,
    pub view: ProfileView,
    pub dropdown_open: bool,
    pub menu_for: Option<String>,
    pub confirm: Option<ConfirmAction>,
    pub viewer: ViewerState,
    pub pose: ViewerPose,
    /// Transient activity flags (kept together so the panel state stays readable).
    pub activity: ProfileActivity,
    pub pending: Option<PendingSkin>,
    /// A cape request is in flight.
    pub capes_busy: bool,
    pub add_name: String,
    pub add_model: SkinModel,
    /// Chosen skin for a new offline profile: (normalized PNG, image, file name).
    pub add_skin: Option<(Vec<u8>, Arc<SkinImage>, String)>,
    pub add_error: Option<String>,
    pub rename_id: Option<String>,
    pub rename_name: String,
    pub rename_error: Option<String>,
    /// Cancel handle of the browser sign-in worker.
    pub auth_cancel: Option<tokio::sync::watch::Sender<bool>>,
    /// Panel-level inline error (skin/cape operations).
    pub error: Option<String>,
    pub toast: Option<Toast>,
}

impl Default for ProfileUi {
    fn default() -> Self {
        Self {
            open: false,
            view: ProfileView::Main,
            dropdown_open: false,
            menu_for: None,
            confirm: None,
            viewer: ViewerState::default(),
            pose: ViewerPose::Idle,
            activity: ProfileActivity::default(),
            pending: None,
            capes_busy: false,
            add_name: String::new(),
            add_model: SkinModel::Classic,
            add_skin: None,
            add_error: None,
            rename_id: None,
            rename_name: String::new(),
            rename_error: None,
            auth_cancel: None,
            error: None,
            toast: None,
        }
    }
}

/// Shared default skin used when an account has no custom texture yet: Steve
/// for the Classic model and Alex for the Slim model.
pub fn default_skin(model: SkinModel) -> Arc<SkinImage> {
    static CLASSIC: OnceLock<Arc<SkinImage>> = OnceLock::new();
    static SLIM: OnceLock<Arc<SkinImage>> = OnceLock::new();
    match model {
        SkinModel::Classic => Arc::clone(CLASSIC.get_or_init(|| Arc::new(SkinImage::steve()))),
        SkinModel::Slim => Arc::clone(SLIM.get_or_init(|| Arc::new(SkinImage::alex()))),
    }
}

impl Launcher {
    // ── Visibility & viewer frames ───────────────────────────────────────────

    /// Whether the panel is on screen (open or still sliding out).
    pub(crate) fn profile_visible(&self, now: Instant) -> bool {
        self.profile.open || t(&self.motion.sheet, now) > 0.001
    }

    /// Whether the 3D viewer is part of the current view.
    pub(crate) fn viewer_on_screen(&self, now: Instant) -> bool {
        self.profile_visible(now)
            && matches!(
                self.profile.view,
                ProfileView::Main | ProfileView::SkinChange | ProfileView::AddOffline
            )
    }

    /// Whether the viewer should keep re-rendering (idle breathing or animation).
    pub(crate) fn viewer_wants_frames(&self, now: Instant) -> bool {
        if !self.viewer_on_screen(now) || self.motion.reduce {
            return false;
        }
        if self.game_running() {
            return false;
        }
        self.profile.pose.is_animated()
            || self.profile.viewer.dragging
            || self.profile.pose == ViewerPose::Idle
    }

    /// The skin, model and overlay the viewer should currently draw.
    pub(crate) fn viewer_subject(&self) -> (Arc<SkinImage>, SkinModel, bool) {
        if let Some(pending) = &self.profile.pending {
            let overlay = self.profile.viewer.overlay && pending.skin.has_hat_layer();
            return (Arc::clone(&pending.skin), pending.model, overlay);
        }
        if self.profile.view == ProfileView::AddOffline {
            if let Some((_, skin, _)) = &self.profile.add_skin {
                let overlay = self.profile.viewer.overlay && skin.has_hat_layer();
                return (Arc::clone(skin), self.profile.add_model, overlay);
            }
            return (
                default_skin(self.profile.add_model),
                self.profile.add_model,
                false,
            );
        }
        if let Some(account) = self.accounts.selected_account() {
            let skin = self
                .skins
                .get(&account.id)
                .cloned()
                .unwrap_or_else(|| default_skin(account.skin_model));
            let overlay = self.profile.viewer.overlay && skin.has_hat_layer();
            return (skin, account.skin_model, overlay);
        }
        let skin = default_skin(SkinModel::Classic);
        (skin, SkinModel::Classic, false)
    }

    /// Re-renders the viewer frame when something changed and it is visible.
    pub(crate) fn refresh_viewer(&mut self, now: Instant) {
        if !self.viewer_on_screen(now) {
            return;
        }
        if !self.profile.viewer.dirty && self.profile.viewer.frame.is_some() {
            return;
        }
        let (skin, model, overlay) = self.viewer_subject();
        let clock = if self.motion.reduce {
            0.0
        } else {
            self.profile.viewer.clock
        };
        let request = RenderRequest {
            skin: &skin,
            model,
            overlay,
            camera: self.profile.viewer.camera,
            pose: self.profile.pose,
            time: if self.motion.reduce || self.game_running() {
                0.0
            } else {
                clock
            },
            glance_x: self.profile.viewer.glance.0,
            glance_y: self.profile.viewer.glance.1,
        };
        let output = skin3d::render(&request);
        self.profile.viewer.frame = Some(image::Handle::from_rgba(
            output.width,
            output.height,
            output.pixels,
        ));
        self.profile.viewer.dirty = false;
    }

    /// Advances the viewer clock, pointer glance and toast timers.
    pub(crate) fn profile_tick(&mut self, now: Instant) {
        if self.viewer_on_screen(now) && self.viewer_wants_frames(now) {
            let dt = match self.profile.viewer.last_tick {
                Some(previous) => now.duration_since(previous).as_secs_f32().min(0.1),
                None => 0.0,
            };
            self.profile.viewer.last_tick = Some(now);
            self.profile.viewer.clock += dt;
            let (target_x, target_y) = self.profile.viewer.glance_target;
            let (mut x, mut y) = self.profile.viewer.glance;
            let factor = (dt * 9.0).min(1.0);
            x += (target_x - x) * factor;
            y += (target_y - y) * factor;
            if (target_x - x).abs() < 0.002 && (target_y - y).abs() < 0.002 {
                x = target_x;
                y = target_y;
            }
            if (x - self.profile.viewer.glance.0).abs() > 1e-4
                || (y - self.profile.viewer.glance.1).abs() > 1e-4
            {
                self.profile.viewer.glance = (x, y);
                self.profile.viewer.dirty = true;
            }
            if self.profile.pose == ViewerPose::Idle
                || self.profile.viewer.dragging
                || self.profile.pose.is_animated()
            {
                self.profile.viewer.dirty = true;
            }
        } else {
            self.profile.viewer.last_tick = None;
        }
        self.expire_toast(now);
    }

    fn expire_toast(&mut self, now: Instant) {
        let Some(toast) = &self.profile.toast else {
            return;
        };
        if toast.open && now.duration_since(toast.born) >= TOAST_LIFETIME {
            if let Some(toast) = self.profile.toast.as_mut() {
                toast.open = false;
            }
            self.motion.set_toast(false, now);
        } else if !toast.open && !self.motion.toast.is_animating(now) {
            self.profile.toast = None;
        }
    }

    // ── Toasts ───────────────────────────────────────────────────────────────

    pub(crate) fn show_toast(&mut self, text: impl Into<String>, kind: ToastKind, now: Instant) {
        self.profile.toast = Some(Toast {
            text: text.into(),
            kind,
            open: true,
            born: now,
        });
        self.motion.set_toast(true, now);
    }

    pub(crate) fn dismiss_toast(&mut self, now: Instant) {
        if let Some(toast) = self.profile.toast.as_mut() {
            toast.open = false;
        }
        self.motion.set_toast(false, now);
    }

    // ── Panel navigation ─────────────────────────────────────────────────────

    pub(crate) fn open_profile(&mut self, now: Instant) -> Task<Message> {
        self.motion.set_chip(false, now);
        if self.profile.open {
            return Task::none();
        }
        self.profile.open = true;
        self.profile.view = ProfileView::Main;
        self.profile.dropdown_open = false;
        self.profile.menu_for = None;
        self.profile.confirm = None;
        self.profile.error = None;
        self.profile.rename_error = None;
        self.profile.viewer.dragging = false;
        self.profile.viewer.dirty = true;
        self.profile.viewer.last_tick = None;
        self.motion.restart_view(now);
        self.motion.set_sheet(true, now);
        let mut tasks = Vec::new();
        if let Some(account) = self.accounts.selected_account().cloned()
            && account.is_microsoft()
        {
            if let Some(task) = self.ensure_textures(&account.id, false) {
                tasks.push(task);
            }
            if !self.sessions.contains_key(&account.id)
                && account.auth == AuthState::Active
                && let Some(task) = self.request_restore(&account.id, now)
            {
                tasks.push(task);
            }
        }
        Task::batch(tasks)
    }

    /// Closes the panel right away (pending changes must be handled by the caller).
    pub(crate) fn close_profile_now(&mut self, now: Instant) {
        self.profile.open = false;
        self.profile.dropdown_open = false;
        self.profile.menu_for = None;
        self.profile.confirm = None;
        self.profile.pending = None;
        self.profile.activity.uploading = false;
        self.profile.error = None;
        self.profile.activity.drop_hover = false;
        self.profile.viewer.dragging = false;
        self.profile.viewer.last_tick = None;
        self.motion.set_dropdown(false, now);
        self.motion.set_sheet(false, now);
        if self.profile.activity.auth_busy {
            self.cancel_auth(now);
        }
    }

    /// `Escape`, the close button or a click on the scrim.
    pub(crate) fn close_profile(&mut self, now: Instant) -> Task<Message> {
        if let Some(_pending) = &self.profile.pending {
            self.profile.confirm = Some(ConfirmAction::DiscardSkin {
                next: PendingNext::Close,
            });
            return Task::none();
        }
        self.close_profile_now(now);
        Task::none()
    }

    pub(crate) fn set_profile_view(&mut self, view: ProfileView, now: Instant) {
        if self.profile.dropdown_open {
            self.profile.dropdown_open = false;
            self.motion.set_dropdown(false, now);
        }
        if self.profile.view == view {
            return;
        }
        self.profile.view = view;
        self.profile.menu_for = None;
        self.profile.error = None;
        self.profile.viewer.dirty = true;
        self.profile.viewer.last_tick = None;
        self.motion.restart_view(now);
    }

    /// Back button / `Escape` inside secondary views.
    pub(crate) fn profile_back(&mut self, now: Instant) -> Task<Message> {
        match self.profile.view {
            ProfileView::Main => self.close_profile(now),
            ProfileView::AddOffline => {
                self.profile.add_error = None;
                self.set_profile_view(ProfileView::AddAccount, now);
                Task::none()
            }
            ProfileView::AddAccount | ProfileView::Capes | ProfileView::Accounts => {
                self.set_profile_view(ProfileView::Main, now);
                Task::none()
            }
            ProfileView::SkinChange => {
                self.cancel_skin(now);
                Task::none()
            }
            ProfileView::Rename => {
                self.profile.rename_id = None;
                self.profile.rename_error = None;
                self.set_profile_view(ProfileView::Accounts, now);
                Task::none()
            }
        }
    }

    pub(crate) fn toggle_dropdown(&mut self, now: Instant) {
        let open = !self.profile.dropdown_open;
        self.profile.dropdown_open = open;
        self.profile.menu_for = None;
        if open {
            self.profile.confirm = None;
        }
        self.motion.set_dropdown(open, now);
    }

    pub(crate) fn close_dropdown(&mut self, now: Instant) {
        if self.profile.dropdown_open {
            self.profile.dropdown_open = false;
            self.motion.set_dropdown(false, now);
        }
    }

    // ── Accounts: selection, sessions, textures ─────────────────────────────

    /// Recomputes the launcher session from the selected account.
    pub(crate) fn refresh_account(&mut self) {
        self.account = match self.accounts.selected_account() {
            Some(account) if account.is_microsoft() => self.sessions.get(&account.id).cloned(),
            Some(account) => account.offline_session(),
            None => None,
        };
    }

    /// Selects an account immediately: used after confirmations and by the menu.
    pub(crate) fn select_account_now(&mut self, id: &str, now: Instant) -> Task<Message> {
        let Some(account) = self.accounts.find(id).cloned() else {
            return Task::none();
        };
        self.accounts.select(id);
        self.accounts.touch(id, now_unix());
        let _ = self.accounts.save(&self.paths);
        self.profile.view = ProfileView::Main;
        self.profile.dropdown_open = false;
        self.profile.menu_for = None;
        self.profile.error = None;
        self.profile.pending = None;
        self.profile.activity.uploading = false;
        self.profile.activity.auth_busy = false;
        self.motion.set_dropdown(false, now);
        self.motion.restart_view(now);
        self.refresh_account();
        self.profile.viewer.dirty = true;
        let mut tasks = Vec::new();
        if account.is_microsoft() {
            if !self.sessions.contains_key(id) && account.auth == AuthState::Active {
                if let Some(task) = self.request_restore(id, now) {
                    tasks.push(task);
                }
            } else if let Some(task) = self.ensure_textures(id, false) {
                tasks.push(task);
            }
        }
        Task::batch(tasks)
    }

    /// Dropdown selection: warns first when there are unsaved skin changes.
    pub(crate) fn request_select_account(&mut self, id: String, now: Instant) -> Task<Message> {
        if self.profile.pending.is_some() {
            self.close_dropdown(now);
            if self.accounts.selected.as_deref() != Some(id.as_str()) {
                self.profile.confirm = Some(ConfirmAction::DiscardSkin {
                    next: PendingNext::Select(id),
                });
            }
            return Task::none();
        }
        self.select_account_now(&id, now)
    }

    /// Restores a stored Microsoft account in the background.
    pub(crate) fn request_restore(&mut self, id: &str, _now: Instant) -> Option<Task<Message>> {
        if self.restoring.contains(id) {
            return None;
        }
        #[cfg(test)]
        {
            self.restoring.insert(id.to_owned());
            self.profile.viewer.dirty = true;
            Some(Task::none())
        }
        #[cfg(not(test))]
        {
            let client_id = self.microsoft_client_id.clone()?;
            self.restoring.insert(id.to_owned());
            self.profile.viewer.dirty = true;
            Some(crate::app::account_task(worker::start_restore_account(
                id.to_owned(),
                client_id,
            )))
        }
    }

    /// Fetches skin and capes of a Microsoft account (cached per account).
    pub(crate) fn ensure_textures(&mut self, id: &str, force: bool) -> Option<Task<Message>> {
        #[cfg(test)]
        {
            let _ = (&self, id, force);
            None
        }
        #[cfg(not(test))]
        {
            let account = self.accounts.find(id)?;
            if !account.is_microsoft() || self.fetching.contains(id) {
                return None;
            }
            if !force && self.textures.contains_key(id) {
                return None;
            }
            let session = self.sessions.get(id)?;
            self.fetching.insert(id.to_owned());
            Some(crate::app::account_task(worker::start_fetch_textures(
                id.to_owned(),
                session.access_token.clone(),
            )))
        }
    }

    fn apply_textures(&mut self, id: &str, fetched: FetchedTextures, _now: Instant) {
        self.textures
            .insert(id.to_owned(), fetched.textures.clone());
        if let Some(png) = fetched.skin_png
            && let Ok(image) = SkinImage::from_png(&png)
        {
            let normalized = image.to_png().unwrap_or(png);
            if let Ok(relative) = save_skin_file(&self.paths, id, &normalized)
                && let Some(account) = self.accounts.find_mut(id)
            {
                account.skin = Some(relative);
                account.skin_model = fetched.textures.variant;
            }
            let _ = self.accounts.save(&self.paths);
            self.skins.insert(id.to_owned(), Arc::new(image));
            self.profile.viewer.dirty = true;
        }
    }

    fn expire_session(&mut self, id: &str, now: Instant) {
        self.sessions.remove(id);
        let name = self
            .accounts
            .find(id)
            .map(|account| account.username.clone());
        if let Some(account) = self.accounts.find_mut(id) {
            account.auth = AuthState::NeedsLogin;
            let _ = self.accounts.save(&self.paths);
        }
        if self.accounts.selected.as_deref() == Some(id) {
            self.refresh_account();
        }
        if let Some(name) = name {
            self.show_toast(
                format!("La sesión de {name} expiró; volvé a iniciar sesión"),
                ToastKind::Error,
                now,
            );
        }
    }

    // ── Microsoft sign-in ────────────────────────────────────────────────────

    /// Starts the browser sign-in for a new account (`None`) or re-authentication.
    pub(crate) fn start_auth(&mut self, target: Option<String>, now: Instant) -> Task<Message> {
        if self.profile.activity.auth_busy {
            return Task::none();
        }
        let Some(client_id) = self.microsoft_client_id.clone() else {
            let message = "Falta configurar la aplicación de Microsoft (microsoft_client_id en prefs.toml o LAUNCRAFT_MICROSOFT_CLIENT_ID)".to_owned();
            self.profile.error = Some(message.clone());
            self.show_toast(message, ToastKind::Error, now);
            return Task::none();
        };
        self.profile.activity.auth_busy = true;
        self.profile.error = None;
        #[cfg(test)]
        {
            let _ = (client_id, target);
            Task::none()
        }
        #[cfg(not(test))]
        {
            let handles = worker::start_microsoft_account(client_id, target);
            self.profile.auth_cancel = Some(handles.cancel);
            crate::app::account_task(handles.done)
        }
    }

    pub(crate) fn cancel_auth(&mut self, now: Instant) {
        if let Some(cancel) = self.profile.auth_cancel.take() {
            let _ = cancel.send(true);
        }
        self.profile.activity.auth_busy = false;
        self.show_toast("Inicio de sesión cancelado", ToastKind::Info, now);
    }

    // ── Offline profiles ─────────────────────────────────────────────────────

    pub(crate) fn add_offline_name_changed(&mut self, name: String) {
        self.profile.add_name = name;
        self.profile.add_error = None;
    }

    pub(crate) fn add_offline_clear_skin(&mut self, _now: Instant) {
        self.profile.add_skin = None;
        self.profile.viewer.dirty = true;
    }

    pub(crate) fn create_offline_account(&mut self, now: Instant) -> Task<Message> {
        if !self.prefs.offline_unlocked {
            self.profile.add_error = Some(
                "Primero entrá con Microsoft una vez para habilitar el modo sin conexión"
                    .to_owned(),
            );
            return Task::none();
        }
        let name = self.profile.add_name.trim().to_owned();
        if let Err(error) = Session::offline(&name) {
            self.profile.add_error = Some(format!(
                "Nombre inválido: usá de 3 a 16 letras, números o _ ({error})"
            ));
            return Task::none();
        }
        let uuid = launcraft_core::offline_uuid(&name);
        if self
            .accounts
            .accounts
            .iter()
            .any(|account| account.kind == AccountKind::Offline && account.uuid == uuid)
        {
            self.profile.add_error =
                Some("Ya existe un perfil sin conexión con ese nombre".to_owned());
            return Task::none();
        }
        let mut account = match Account::offline(&name, self.profile.add_model, None, now_unix()) {
            Ok(account) => account,
            Err(error) => {
                self.profile.add_error = Some(format!("No se pudo crear el perfil: {error}"));
                return Task::none();
            }
        };
        if let Some((png, image, _)) = self.profile.add_skin.take() {
            match save_skin_file(&self.paths, &account.id, &png) {
                Ok(relative) => {
                    account.skin = Some(relative);
                    self.skins.insert(account.id.clone(), image);
                }
                Err(error) => {
                    self.profile.add_error = Some(format!("No se pudo guardar la skin: {error}"));
                    return Task::none();
                }
            }
        }
        let id = account.id.clone();
        self.accounts.upsert(account);
        self.accounts.select(&id);
        self.accounts.touch(&id, now_unix());
        let _ = self.accounts.save(&self.paths);
        self.profile.add_skin = None;
        self.profile.add_name.clear();
        self.profile.add_model = SkinModel::Classic;
        self.profile.add_error = None;
        self.set_profile_view(ProfileView::Main, now);
        self.refresh_account();
        self.profile.viewer.dirty = true;
        self.show_toast(format!("Perfil {name} creado"), ToastKind::Success, now);
        Task::none()
    }

    // ── Rename offline profile ───────────────────────────────────────────────

    pub(crate) fn rename_changed(&mut self, name: String) {
        self.profile.rename_name = name;
        self.profile.rename_error = None;
    }

    pub(crate) fn rename_submit(&mut self, now: Instant) {
        let Some(id) = self.profile.rename_id.clone() else {
            return;
        };
        let Some(account) = self.accounts.find(&id).cloned() else {
            return;
        };
        let name = self.profile.rename_name.trim().to_owned();
        if Session::offline(&name).is_err() {
            self.profile.rename_error =
                Some("Nombre inválido: usá de 3 a 16 letras, números o _".to_owned());
            return;
        }
        if name == account.username {
            self.profile.rename_id = None;
            self.set_profile_view(ProfileView::Accounts, now);
            return;
        }
        let uuid = launcraft_core::offline_uuid(&name);
        if self
            .accounts
            .accounts
            .iter()
            .any(|other| other.id != id && other.kind == AccountKind::Offline && other.uuid == uuid)
        {
            self.profile.rename_error =
                Some("Ya existe otro perfil sin conexión con ese nombre".to_owned());
            return;
        }
        self.profile.confirm = Some(ConfirmAction::RenameOffline { id, new_name: name });
    }

    // ── Skin changes ─────────────────────────────────────────────────────────

    /// Opens the native file dialog for a PNG skin.
    pub(crate) fn choose_skin_file() -> Task<Message> {
        Task::perform(
            async {
                tokio::task::spawn_blocking(|| {
                    rfd::FileDialog::new()
                        .set_title("Elegí una skin de Minecraft (PNG)")
                        .add_filter("Skin de Minecraft", &["png"])
                        .pick_file()
                })
                .await
                .ok()
                .flatten()
            },
            Message::SkinFileDialog,
        )
    }

    pub(crate) fn skin_model_picked(&mut self, model: SkinModel, now: Instant) {
        if self.profile.view == ProfileView::AddOffline {
            self.profile.add_model = model;
            self.profile.viewer.dirty = true;
            return;
        }
        if self.profile.pending.is_none()
            && let Some(account) = self.accounts.selected_account().cloned()
        {
            let skin = self
                .skins
                .get(&account.id)
                .cloned()
                .unwrap_or_else(|| default_skin(account.skin_model));
            self.profile.pending = Some(PendingSkin {
                target: account.id.clone(),
                png: None,
                skin,
                model: account.skin_model,
                original_model: account.skin_model,
                source_name: String::new(),
            });
        }
        if let Some(pending) = self.profile.pending.as_mut() {
            pending.model = model;
            self.profile.error = None;
            self.profile.viewer.dirty = true;
            self.motion.restart_view(now);
        }
    }

    /// Validates a chosen PNG and turns it into the panel preview.
    pub(crate) fn apply_skin_bytes(
        &mut self,
        bytes: &[u8],
        file_name: String,
        now: Instant,
    ) -> Task<Message> {
        let image = match SkinImage::from_png(bytes) {
            Ok(image) => Arc::new(image),
            Err(error) => {
                self.show_toast(
                    format!(
                        "No se pudo usar ese archivo: {}",
                        worker::describe_skin_error(&error)
                    ),
                    ToastKind::Error,
                    now,
                );
                return Task::none();
            }
        };
        let png = match image.to_png() {
            Ok(png) => png,
            Err(error) => {
                self.show_toast(worker::describe_skin_error(&error), ToastKind::Error, now);
                return Task::none();
            }
        };
        if self.profile.view == ProfileView::AddOffline {
            self.profile.add_skin = Some((png, Arc::clone(&image), file_name));
            self.profile.add_error = None;
            self.profile.viewer.dirty = true;
            return Task::none();
        }
        let Some(account) = self.accounts.selected_account().cloned() else {
            return Task::none();
        };
        let pending = PendingSkin {
            target: account.id.clone(),
            png: Some(png),
            skin: Arc::clone(&image),
            model: account.skin_model,
            original_model: account.skin_model,
            source_name: file_name,
        };
        self.profile.pending = Some(pending);
        self.profile.error = None;
        self.profile.activity.uploading = false;
        if self.profile.view == ProfileView::SkinChange {
            self.motion.restart_view(now);
        } else {
            self.set_profile_view(ProfileView::SkinChange, now);
        }
        self.profile.viewer.dirty = true;
        Task::none()
    }

    pub(crate) fn skin_file_dialog(
        &mut self,
        path: Option<&std::path::Path>,
        now: Instant,
    ) -> Task<Message> {
        let Some(path) = path else {
            return Task::none();
        };
        self.skin_path_arrived(path, now)
    }

    /// Handles a PNG arriving from a file dialog or from drag and drop.
    pub(crate) fn skin_path_arrived(
        &mut self,
        path: &std::path::Path,
        now: Instant,
    ) -> Task<Message> {
        let Ok(bytes) = std::fs::read(path) else {
            self.show_toast("No se pudo leer el archivo elegido", ToastKind::Error, now);
            return Task::none();
        };
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("skin.png")
            .to_owned();
        self.apply_skin_bytes(&bytes, name, now)
    }

    /// Saves the pending skin (offline: local file; Microsoft: official upload).
    pub(crate) fn save_skin(&mut self, now: Instant) -> Task<Message> {
        let Some(pending) = self.profile.pending.clone() else {
            return Task::none();
        };
        if self.profile.activity.uploading {
            return Task::none();
        }
        let Some(account) = self.accounts.find(&pending.target).cloned() else {
            return Task::none();
        };
        if !account.is_microsoft() {
            if let Some(png) = &pending.png {
                match save_skin_file(&self.paths, &account.id, png) {
                    Ok(relative) => {
                        if let Some(stored) = self.accounts.find_mut(&account.id) {
                            stored.skin = Some(relative);
                        }
                    }
                    Err(error) => {
                        self.profile.error = Some(format!("No se pudo guardar la skin: {error}"));
                        return Task::none();
                    }
                }
            }
            if let Some(stored) = self.accounts.find_mut(&account.id) {
                stored.skin_model = pending.model;
            }
            let _ = self.accounts.save(&self.paths);
            self.skins
                .insert(account.id.clone(), Arc::clone(&pending.skin));
            self.profile.pending = None;
            self.profile.error = None;
            self.set_profile_view(ProfileView::Main, now);
            self.profile.viewer.dirty = true;
            self.show_toast("Skin actualizada", ToastKind::Success, now);
            return Task::none();
        }
        // Microsoft account: needs a valid session and the real skin bytes.
        let Some(session) = self.sessions.get(&account.id).cloned() else {
            self.profile.error =
                Some("Volvé a iniciar sesión con esta cuenta para cambiar la skin".to_owned());
            return Task::none();
        };
        let png = match &pending.png {
            Some(png) => png.clone(),
            None => {
                if let Some(cached) = load_skin_file(&self.paths, &account.id) {
                    cached
                } else {
                    self.profile.error =
                        Some("Todavía no se cargó la skin actual de la cuenta; probá de nuevo en unos segundos".to_owned());
                    return Task::none();
                }
            }
        };
        self.profile.activity.uploading = true;
        self.profile.error = None;
        #[cfg(test)]
        {
            let _ = (&session, &png, pending.model, &account.id);
            Task::none()
        }
        #[cfg(not(test))]
        {
            crate::app::account_task(worker::start_upload_skin(
                account.id.clone(),
                session.access_token.clone(),
                png,
                pending.model,
            ))
        }
    }

    pub(crate) fn cancel_skin(&mut self, now: Instant) {
        if self.profile.activity.uploading {
            return;
        }
        self.profile.pending = None;
        self.profile.error = None;
        self.profile.viewer.dirty = true;
        if self.profile.view == ProfileView::SkinChange {
            self.set_profile_view(ProfileView::Main, now);
        }
    }

    // ── Account menu & confirmations ─────────────────────────────────────────

    pub(crate) fn toggle_account_menu(&mut self, id: String) {
        if self.profile.menu_for.as_deref() == Some(id.as_str()) {
            self.profile.menu_for = None;
        } else {
            self.profile.menu_for = Some(id);
        }
    }

    pub(crate) fn account_menu_choice(
        &mut self,
        id: String,
        choice: MenuChoice,
        now: Instant,
    ) -> Task<Message> {
        self.profile.menu_for = None;
        let Some(account) = self.accounts.find(&id).cloned() else {
            return Task::none();
        };
        match choice {
            MenuChoice::Select | MenuChoice::ViewProfile => self.request_select_account(id, now),
            MenuChoice::ChangeSkin => {
                let task = if self.accounts.selected.as_deref() == Some(id.as_str()) {
                    Task::none()
                } else {
                    self.select_account_now(&id, now)
                };
                self.set_profile_view(ProfileView::SkinChange, now);
                self.profile.error = None;
                let extra = self.ensure_textures(&id, true);
                Task::batch([task, extra.unwrap_or_else(Task::none)])
            }
            MenuChoice::Reauth => self.start_auth(Some(id), now),
            MenuChoice::SignOut => {
                let _ = forget_scoped_refresh_token(&id);
                self.sessions.remove(&id);
                if let Some(stored) = self.accounts.find_mut(&id) {
                    stored.auth = AuthState::NeedsLogin;
                }
                let _ = self.accounts.save(&self.paths);
                if self.accounts.selected.as_deref() == Some(id.as_str()) {
                    self.refresh_account();
                }
                self.show_toast(
                    format!("Sesión de {} cerrada", account.username),
                    ToastKind::Info,
                    now,
                );
                Task::none()
            }
            MenuChoice::Delete => {
                self.profile.confirm = Some(ConfirmAction::DeleteAccount { id });
                Task::none()
            }
            MenuChoice::Rename => {
                self.profile.rename_id = Some(id);
                self.profile.rename_name.clone_from(&account.username);
                self.profile.rename_error = None;
                self.set_profile_view(ProfileView::Rename, now);
                Task::none()
            }
            MenuChoice::ChangeModel => {
                if let Some(stored) = self.accounts.find_mut(&id) {
                    stored.skin_model = match stored.skin_model {
                        SkinModel::Classic => SkinModel::Slim,
                        SkinModel::Slim => SkinModel::Classic,
                    };
                }
                let _ = self.accounts.save(&self.paths);
                self.profile.viewer.dirty = true;
                let model = self
                    .accounts
                    .find(&id)
                    .map_or(SkinModel::Classic, |account| account.skin_model);
                self.show_toast(format!("Modelo: {}", model.label()), ToastKind::Info, now);
                Task::none()
            }
        }
    }

    pub(crate) fn confirm_accept(&mut self, now: Instant) -> Task<Message> {
        let Some(confirm) = self.profile.confirm.take() else {
            return Task::none();
        };
        match confirm {
            ConfirmAction::DeleteAccount { id } => self.delete_account(&id, now),
            ConfirmAction::RenameOffline { id, new_name } => {
                if let Some(stored) = self.accounts.find_mut(&id) {
                    stored.username.clone_from(&new_name);
                    stored.uuid = launcraft_core::offline_uuid(&new_name);
                }
                let _ = self.accounts.save(&self.paths);
                self.profile.rename_id = None;
                self.profile.rename_error = None;
                if self.accounts.selected.as_deref() == Some(id.as_str()) {
                    self.refresh_account();
                }
                self.set_profile_view(ProfileView::Accounts, now);
                self.show_toast(
                    format!("Perfil renombrado a {new_name}"),
                    ToastKind::Success,
                    now,
                );
                Task::none()
            }
            ConfirmAction::DiscardSkin { next } => {
                self.profile.pending = None;
                self.profile.activity.uploading = false;
                self.profile.error = None;
                self.profile.viewer.dirty = true;
                match next {
                    PendingNext::Close => {
                        self.close_profile_now(now);
                        Task::none()
                    }
                    PendingNext::Select(id) => self.select_account_now(&id, now),
                    PendingNext::View(view) => {
                        self.set_profile_view(view, now);
                        Task::none()
                    }
                }
            }
        }
    }

    pub(crate) fn confirm_cancel(&mut self) {
        self.profile.confirm = None;
    }

    fn delete_account(&mut self, id: &str, now: Instant) -> Task<Message> {
        let Some(removed) = self.accounts.remove(id) else {
            return Task::none();
        };
        let _ = forget_scoped_refresh_token(id);
        self.sessions.remove(id);
        self.skins.remove(id);
        self.textures.remove(id);
        remove_skin_file(&self.paths, id);
        let _ = self.accounts.save(&self.paths);
        if self.profile.menu_for.as_deref() == Some(id) {
            self.profile.menu_for = None;
        }
        self.refresh_account();
        self.profile.viewer.dirty = true;
        self.show_toast(
            format!("Cuenta {} eliminada del launcher", removed.username),
            ToastKind::Info,
            now,
        );
        if self.accounts.accounts.is_empty() {
            self.set_profile_view(ProfileView::Main, now);
            return Task::none();
        }
        let mut tasks = Vec::new();
        if let Some(selected) = self.accounts.selected_account().cloned()
            && selected.is_microsoft()
        {
            if !self.sessions.contains_key(&selected.id) && selected.auth == AuthState::Active {
                if let Some(task) = self.request_restore(&selected.id, now) {
                    tasks.push(task);
                }
            } else if let Some(task) = self.ensure_textures(&selected.id, false) {
                tasks.push(task);
            }
        }
        Task::batch(tasks)
    }

    // ── Worker outcomes ──────────────────────────────────────────────────────

    pub(crate) fn handle_account_outcome(
        &mut self,
        outcome: AccountOutcome,
        now: Instant,
    ) -> Task<Message> {
        match outcome {
            AccountOutcome::SignedIn {
                account_id,
                session,
            } => self.finish_sign_in(&account_id, session.as_ref(), now),
            AccountOutcome::LegacyRestored { result } => self.finish_legacy_restore(result, now),
            AccountOutcome::Restored { account_id, result } => {
                self.finish_restore(&account_id, result, now)
            }
            AccountOutcome::Textures { account_id, result } => {
                self.fetching.remove(&account_id);
                self.finish_textures(&account_id, result, now);
                Task::none()
            }
            AccountOutcome::SkinSaved { account_id, result } => {
                self.finish_skin_saved(&account_id, result, now)
            }
            AccountOutcome::CapeSaved { account_id, result } => {
                self.finish_cape_saved(&account_id, result, now);
                Task::none()
            }
            AccountOutcome::Failed {
                account_id,
                message,
            } => {
                self.profile.activity.auth_busy = false;
                self.profile.auth_cancel = None;
                let was_restoring = self.activity == crate::app::Activity::Restoring;
                if let Some(id) = account_id {
                    self.restoring.remove(&id);
                }
                if was_restoring {
                    self.activity = crate::app::Activity::Idle;
                    self.notice = Some(message);
                } else if self.profile_visible(now) {
                    self.profile.error = Some(message.clone());
                    self.show_toast(message, ToastKind::Error, now);
                } else {
                    self.show_toast(message, ToastKind::Error, now);
                }
                Task::none()
            }
            AccountOutcome::Cancelled => {
                self.profile.activity.auth_busy = false;
                self.profile.auth_cancel = None;
                self.show_toast("Inicio de sesión cancelado", ToastKind::Info, now);
                Task::none()
            }
        }
    }

    fn finish_sign_in(
        &mut self,
        account_id: &str,
        session: &Session,
        now: Instant,
    ) -> Task<Message> {
        self.profile.activity.auth_busy = false;
        self.profile.auth_cancel = None;
        self.sessions.insert(account_id.to_owned(), session.clone());
        let existing = self.accounts.find(account_id).cloned();
        let selected_id = match existing {
            Some(account) if account.uuid != session.uuid => {
                // Re-authentication ended with a different Microsoft account:
                // keep the old profile untouched and add the new one.
                let new_id = Account::new_id();
                let _ = move_scoped_refresh_token(account_id, &new_id);
                self.sessions.remove(account_id);
                self.sessions.insert(new_id.clone(), session.clone());
                let account = Account::microsoft(new_id.clone(), session, now_unix());
                self.accounts.upsert(account);
                new_id
            }
            Some(_) => {
                if let Some(account) = self.accounts.find_mut(account_id) {
                    account.username.clone_from(&session.username);
                    account.auth = AuthState::Active;
                }
                account_id.to_owned()
            }
            None => {
                if let Some(existing) = self
                    .accounts
                    .find_by_uuid(AccountKind::Microsoft, session.uuid)
                {
                    let existing_id = existing.id.clone();
                    if existing_id != account_id {
                        let _ = move_scoped_refresh_token(account_id, &existing_id);
                        self.sessions.remove(account_id);
                        self.sessions.insert(existing_id.clone(), session.clone());
                    }
                    if let Some(account) = self.accounts.find_mut(&existing_id) {
                        account.username.clone_from(&session.username);
                        account.auth = AuthState::Active;
                    }
                    existing_id
                } else {
                    let account = Account::microsoft(account_id.to_owned(), session, now_unix());
                    self.accounts.upsert(account);
                    account_id.to_owned()
                }
            }
        };
        self.accounts.select(&selected_id);
        self.accounts.touch(&selected_id, now_unix());
        self.prefs.offline_unlocked = true;
        self.prefs.save(&self.paths);
        let _ = self.accounts.save(&self.paths);
        self.profile.pending = None;
        self.profile.error = None;
        self.set_profile_view(ProfileView::Main, now);
        self.refresh_account();
        self.profile.viewer.dirty = true;
        self.show_toast(
            format!("Sesión iniciada como {}", session.username),
            ToastKind::Success,
            now,
        );
        self.ensure_textures(&selected_id, true)
            .unwrap_or_else(Task::none)
    }

    fn finish_legacy_restore(
        &mut self,
        result: Result<Option<(String, Box<Session>)>, String>,
        _now: Instant,
    ) -> Task<Message> {
        let was_restoring = self.activity == crate::app::Activity::Restoring;
        if was_restoring {
            self.activity = crate::app::Activity::Idle;
        }
        match result {
            Ok(Some((account_id, session))) => {
                let session = *session;
                self.sessions.insert(account_id.clone(), session.clone());
                let account = Account::microsoft(account_id.clone(), &session, now_unix());
                self.accounts.upsert(account);
                self.accounts.select(&account_id);
                self.accounts.touch(&account_id, now_unix());
                self.prefs.offline_unlocked = true;
                self.prefs.save(&self.paths);
                self.prefs.last_account = None;
                self.prefs.save(&self.paths);
                let _ = self.accounts.save(&self.paths);
                self.refresh_account();
                self.profile.viewer.dirty = true;
                self.ensure_textures(&account_id, false)
                    .unwrap_or_else(Task::none)
            }
            Ok(None) => {
                self.prefs.last_account = None;
                self.prefs.save(&self.paths);
                Task::none()
            }
            Err(message) => {
                self.notice = Some(message);
                Task::none()
            }
        }
    }

    fn finish_restore(
        &mut self,
        account_id: &str,
        result: Result<Option<Box<Session>>, String>,
        now: Instant,
    ) -> Task<Message> {
        self.restoring.remove(account_id);
        if self.activity == crate::app::Activity::Restoring
            && self.accounts.selected.as_deref() == Some(account_id)
        {
            self.activity = crate::app::Activity::Idle;
        }
        match result {
            Ok(Some(session)) => {
                let session = *session;
                self.sessions.insert(account_id.to_owned(), session.clone());
                if let Some(account) = self.accounts.find_mut(account_id) {
                    account.username.clone_from(&session.username);
                    account.auth = AuthState::Active;
                }
                let _ = self.accounts.save(&self.paths);
                if self.accounts.selected.as_deref() == Some(account_id) {
                    self.refresh_account();
                    self.profile.viewer.dirty = true;
                }
                self.ensure_textures(account_id, false)
                    .unwrap_or_else(Task::none)
            }
            Ok(None) => {
                self.sessions.remove(account_id);
                let name = self
                    .accounts
                    .find(account_id)
                    .map(|account| account.username.clone());
                if let Some(account) = self.accounts.find_mut(account_id) {
                    account.auth = AuthState::NeedsLogin;
                }
                let _ = self.accounts.save(&self.paths);
                if self.accounts.selected.as_deref() == Some(account_id) {
                    self.refresh_account();
                    if let Some(name) = name {
                        self.show_toast(
                            format!("La sesión de {name} venció; volvé a iniciar sesión"),
                            ToastKind::Info,
                            now,
                        );
                    }
                }
                Task::none()
            }
            Err(message) => {
                self.notice = Some(message.clone());
                if self.profile_visible(now) {
                    self.show_toast(message, ToastKind::Error, now);
                }
                Task::none()
            }
        }
    }

    fn finish_textures(
        &mut self,
        account_id: &str,
        result: Result<FetchedTextures, OpError>,
        now: Instant,
    ) {
        match result {
            Ok(fetched) => self.apply_textures(account_id, fetched, now),
            Err(OpError::Unauthorized) => self.expire_session(account_id, now),
            Err(OpError::Message(message)) => {
                if self.profile_visible(now) {
                    self.profile.error = Some(message.clone());
                    self.show_toast(message, ToastKind::Error, now);
                }
            }
        }
    }

    fn finish_skin_saved(
        &mut self,
        account_id: &str,
        result: Result<FetchedTextures, OpError>,
        now: Instant,
    ) -> Task<Message> {
        self.profile.activity.uploading = false;
        match result {
            Ok(fetched) => {
                self.apply_textures(account_id, fetched, now);
                self.profile.pending = None;
                self.profile.error = None;
                self.set_profile_view(ProfileView::Main, now);
                self.show_toast("Skin actualizada", ToastKind::Success, now);
                Task::none()
            }
            Err(OpError::Unauthorized) => {
                self.expire_session(account_id, now);
                self.profile.error = Some(
                    "La sesión de Minecraft expiró; volvé a iniciar sesión para guardar la skin"
                        .to_owned(),
                );
                Task::none()
            }
            Err(OpError::Message(message)) => {
                self.profile.error = Some(message);
                Task::none()
            }
        }
    }

    /// Equips a cape, or removes the active one with None.
    pub(crate) fn cape_action(&mut self, cape_id: Option<&str>, _now: Instant) -> Task<Message> {
        if self.profile.capes_busy {
            return Task::none();
        }
        let Some(account) = self.accounts.selected_account().cloned() else {
            return Task::none();
        };
        let Some(session) = self.sessions.get(&account.id).cloned() else {
            self.profile.error =
                Some("Volvé a iniciar sesión con esta cuenta para gestionar las capas".to_owned());
            return Task::none();
        };
        self.profile.capes_busy = true;
        self.profile.error = None;
        #[cfg(test)]
        {
            let _ = (&account.id, &session.access_token, &cape_id);
            Task::none()
        }
        #[cfg(not(test))]
        {
            crate::app::account_task(worker::start_set_cape(
                account.id,
                session.access_token,
                cape_id.map(str::to_owned),
            ))
        }
    }

    fn finish_cape_saved(
        &mut self,
        account_id: &str,
        result: Result<FetchedTextures, OpError>,
        now: Instant,
    ) {
        self.profile.capes_busy = false;
        match result {
            Ok(fetched) => {
                self.apply_textures(account_id, fetched, now);
                self.profile.error = None;
                self.show_toast("Capas actualizadas", ToastKind::Success, now);
            }
            Err(OpError::Unauthorized) => {
                self.expire_session(account_id, now);
                self.profile.error =
                    Some("La sesión de Minecraft expiró; volvé a iniciar sesión".to_owned());
            }
            Err(OpError::Message(message)) => {
                self.profile.error = Some(message);
            }
        }
    }
}
