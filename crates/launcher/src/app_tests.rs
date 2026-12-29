use std::borrow::Cow;
use std::time::Instant;

use super::*;
use crate::profile::PendingSkin;
use crate::skin3d::ViewerPose;
use crate::styles;
use crate::view;
use crate::worker::{AccountOutcome, FetchedTextures, OpError};
use iced::Size;
use iced::font::Weight;
use iced_test::Simulator;
use launcraft_core::{
    AccountKind, CapeInfo, PlayerTextures, SkinModel, UserType, offline_uuid, save_skin_file,
};

const WINDOW: Size = Size::new(960.0, 640.0);

fn simulator_settings() -> iced_test::core::Settings {
    iced_test::core::Settings {
        fonts: styles::FONT_BYTES
            .iter()
            .map(|bytes| Cow::Borrowed(*bytes))
            .collect(),
        default_font: styles::sans(Weight::Normal),
        ..iced_test::core::Settings::default()
    }
}

fn test_state() -> (Launcher, tempfile::TempDir) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    let (mut state, _) = Launcher::from_paths(paths);
    state.settle_animations();
    (state, temp)
}

fn simulator(state: &Launcher) -> Simulator<'_, Message> {
    Simulator::with_size(simulator_settings(), WINDOW, view::view(state))
}

fn png_skin() -> Vec<u8> {
    SkinImage::default_skin(SkinModel::Classic)
        .to_png()
        .expect("png")
}

fn offline_account(name: &str, model: SkinModel) -> Account {
    Account::offline(name, model, None, 10).expect("offline account")
}

fn microsoft_account(state: &mut Launcher, id: &str, name: &str) -> Session {
    let mut session = Session::offline(name).expect("session");
    session.uuid = offline_uuid(&format!("ms-{id}-{name}"));
    session.user_type = UserType::Msa;
    session.access_token = format!("mc-token-{id}");
    let account = Account::microsoft(id.to_owned(), &session, 20);
    state.accounts.upsert(account);
    state.sessions.insert(id.to_owned(), session.clone());
    session
}

fn select_offline(state: &mut Launcher, name: &str, model: SkinModel) -> String {
    let account = offline_account(name, model);
    let id = account.id.clone();
    state.accounts.upsert(account);
    state.accounts.select(&id);
    state.refresh_account();
    id
}

// ── Main screen & legacy behaviour ───────────────────────────────────────────

#[test]
fn starts_idle_and_shows_jugar() {
    let (state, _temp) = test_state();
    assert_eq!(state.activity, Activity::Idle);
    assert_eq!(view::primary_label(&state), "JUGAR");
    let mut ui = simulator(&state);
    assert!(ui.find("JUGAR").is_ok());
    assert!(ui.find("sin cuenta").is_ok());
    assert!(ui.find("Abrir carpeta").is_ok());
}

#[test]
fn clicking_jugar_without_any_account_opens_the_access_panel() {
    let (mut state, _temp) = test_state();
    let mut ui = simulator(&state);
    ui.click("JUGAR").expect("click JUGAR");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, Message::Primary))
    );
    for message in messages {
        let _ = state.update(message);
    }
    assert!(state.account_panel);
    assert_eq!(state.activity, Activity::Idle);
    state.settle_animations();

    let mut ui = simulator(&state);
    assert!(ui.find("Cuenta").is_ok());
    assert!(ui.find("Entrar con Microsoft").is_ok());
    assert!(ui.find("Jugar sin conexión").is_ok());
    assert!(ui.find("Volver").is_ok());
}

#[test]
fn offline_mode_requires_a_previous_microsoft_login() {
    let (mut state, _temp) = test_state();
    let _ = state.update(Message::Primary);
    state.offline_name = "Alex_1".to_owned();
    let _ = state.update(Message::OfflineLogin);
    assert!(state.account.is_none());
    assert!(state.account_panel);
    let error = state.error.clone().expect("gating error");
    assert!(error.contains("Microsoft"), "{error}");

    {
        let mut ui = simulator(&state);
        assert!(
            ui.find("Primero entrá con Microsoft una vez para habilitar el modo sin conexión")
                .is_ok()
        );
        ui.click("Jugar sin conexión")
            .expect("disabled button click");
        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(!messages.iter().any(|m| matches!(m, Message::OfflineLogin)));
    }

    state.error = None;
    state.offline_name = "ab".to_owned();
    state.prefs.offline_unlocked = true;
    let _ = state.update(Message::OfflineLogin);
    assert!(
        state
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("Nombre inválido")
    );

    let session = state.accept_offline("Alex_1").expect("valid offline name");
    assert_eq!(session.username, "Alex_1");
    assert_eq!(session.user_type, UserType::Legacy);
    let saved = Prefs::load(&state.paths);
    assert_eq!(saved.offline_username.as_deref(), Some("Alex_1"));
    assert!(saved.offline_unlocked);
    assert_eq!(state.accounts.accounts.len(), 1);
    assert_eq!(
        state
            .accounts
            .selected_account()
            .map(|a| a.username.as_str()),
        Some("Alex_1")
    );

    state.settle_animations();
    let mut restored = Launcher::from_paths(state.paths.clone()).0;
    restored.settle_animations();
    assert_eq!(
        restored.account.as_ref().map(|s| s.username.as_str()),
        Some("Alex_1")
    );
}

#[test]
fn offline_account_is_not_restored_without_unlock() {
    let (mut state, _temp) = test_state();
    state.prefs.offline_username = Some("Alex_1".to_owned());
    state.prefs.last_account = Some("offline".to_owned());
    state.prefs.offline_unlocked = false;
    state.prefs.save(&state.paths);
    let (restored, _) = Launcher::from_paths(state.paths.clone());
    assert!(restored.account.is_none());
    assert_eq!(restored.accounts.accounts.len(), 0);
}

#[test]
fn microsoft_session_unlocks_offline_and_enables_the_button() {
    let (mut state, _temp) = test_state();
    state.activity = Activity::Busy;
    state.account_panel = true;
    state.offline_name = "Alex".to_owned();
    let session = microsoft_account(&mut state, "ms-1", "Alex");
    let account = state.accounts.find("ms-1").cloned().expect("account");
    {
        let mut guard = state.shared.lock().expect("shared");
        guard.session = Some(session);
        guard.account = Some(account);
    }
    let _ = state.update(Message::Tick);
    assert!(state.prefs.offline_unlocked);
    assert!(Prefs::load(&state.paths).offline_unlocked);
    assert_eq!(state.accounts.selected.as_deref(), Some("ms-1"));
    assert_eq!(
        state.account.as_ref().map(|s| s.user_type),
        Some(UserType::Msa)
    );
    assert_eq!(
        state.accounts.find("ms-1").map(|a| a.username.as_str()),
        Some("Alex")
    );
    state.activity = Activity::Idle;
    state.settle_animations();

    let mut ui = simulator(&state);
    ui.click("Jugar sin conexión")
        .expect("enabled offline button");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(messages.iter().any(|m| matches!(m, Message::OfflineLogin)));
}

#[test]
fn default_client_id_is_built_in() {
    let (state, _temp) = test_state();
    assert_eq!(
        state.microsoft_client_id.as_deref(),
        Some(super::DEFAULT_MICROSOFT_CLIENT_ID)
    );
}

#[test]
fn microsoft_client_id_can_come_from_prefs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    std::fs::create_dir_all(paths.data_dir()).expect("data dir");
    std::fs::write(
        paths.data_dir().join("prefs.toml"),
        "microsoft_client_id = \" 12345678-abcd-1234-abcd-1234567890ab \"\n",
    )
    .expect("prefs");
    let (state, _) = Launcher::from_paths(paths);
    assert_eq!(
        state.microsoft_client_id.as_deref(),
        Some("12345678-abcd-1234-abcd-1234567890ab")
    );
}

#[test]
fn microsoft_without_client_id_explains_what_is_missing() {
    let (mut state, _temp) = test_state();
    state.microsoft_client_id = None;
    state.account_panel = true;
    let _ = state.update(Message::MicrosoftLogin);
    assert_eq!(state.activity, Activity::Idle);
    assert!(
        state
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("LAUNCRAFT_MICROSOFT_CLIENT_ID")
    );
    let error = state.error.clone().expect("error message");
    assert!(error.contains("LAUNCRAFT_MICROSOFT_CLIENT_ID"));
    let mut ui = simulator(&state);
    assert!(ui.find(error).is_ok());
}

#[test]
fn error_state_offers_reintentar() {
    let (mut state, _temp) = test_state();
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = id;
    state.error = Some("Minecraft se cerró con error".to_owned());
    assert_eq!(view::primary_label(&state), "Reintentar");
    state.settle_animations();
    let mut ui = simulator(&state);
    assert!(ui.find("Reintentar").is_ok());
    ui.click("Reintentar").expect("click retry");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, Message::Primary))
    );
}

#[test]
fn busy_states_show_progress_labels_and_cancel_only_while_downloading() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    state.activity = Activity::Busy;

    state.snapshot.phase = WorkerPhase::Installing { percent: 42 };
    state.settle_animations();
    assert_eq!(view::primary_label(&state), "Descargando 42 %");
    let mut ui = simulator(&state);
    assert!(ui.find("Descargando 42 %").is_ok());
    assert!(ui.find("Cancelar").is_ok());
    ui.click("Cancelar").expect("click cancel");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, Message::Cancel))
    );

    state.snapshot.phase = WorkerPhase::Syncing;
    assert_eq!(view::primary_label(&state), "Actualizando modpack");
    assert!(simulator(&state).find("Cancelar").is_ok());

    state.snapshot.phase = WorkerPhase::Authenticating;
    assert_eq!(view::primary_label(&state), "Iniciando sesión");

    state.snapshot.phase = WorkerPhase::Launching;
    assert_eq!(view::primary_label(&state), "Iniciando");
    assert!(simulator(&state).find("Cancelar").is_err());

    state.snapshot.phase = WorkerPhase::Running {
        game_log: "/tmp/latest.log".into(),
    };
    assert_eq!(view::primary_label(&state), "En juego");
    let mut ui = simulator(&state);
    assert!(ui.find("En juego").is_ok());
    assert!(ui.find("Cancelar").is_err());
}

#[test]
fn restore_state_and_footer_chip() {
    let (mut state, _temp) = test_state();
    state.activity = Activity::Restoring;
    assert_eq!(view::primary_label(&state), "Comprobando sesión");
    state.settle_animations();
    {
        let mut ui = simulator(&state);
        assert!(ui.find("Comprobando sesión").is_ok());
        assert!(ui.find("Comprobando sesión…").is_ok());
    }

    state.activity = Activity::Idle;
    let _ = microsoft_account(&mut state, "ms-1", "Alex");
    state.accounts.select("ms-1");
    state.refresh_account();
    state.settle_animations();
    {
        let mut ui = simulator(&state);
        assert!(ui.find("Alex").is_ok());
        assert!(ui.find("Microsoft").is_ok());
    }
}

#[test]
fn finished_operation_clears_busy_and_maps_outcomes() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Launcraft", SkinModel::Classic);
    state.activity = Activity::Busy;

    let _ = state.update(Message::OperationDone(Arc::new(OpOutcome::Cancelled)));
    assert_eq!(state.activity, Activity::Idle);
    assert_eq!(state.notice.as_deref(), Some("Cancelado"));

    state.activity = Activity::Busy;
    let _ = state.update(Message::OperationDone(Arc::new(OpOutcome::Failed(
        "sin red".to_owned(),
    ))));
    assert_eq!(state.activity, Activity::Idle);
    assert_eq!(state.error.as_deref(), Some("sin red"));
    assert_eq!(view::primary_label(&state), "Reintentar");

    state.activity = Activity::Busy;
    let _ = state.update(Message::OperationDone(Arc::new(OpOutcome::Played {
        notice: Some("aviso".to_owned()),
    })));
    assert_eq!(state.activity, Activity::Idle);
    assert_eq!(state.notice.as_deref(), Some("aviso"));
    assert!(state.error.is_none());
    assert_eq!(view::primary_label(&state), "JUGAR");
}

#[test]
fn open_folder_creates_missing_instance_directory() {
    let (mut state, _temp) = test_state();
    let _ = state.update(Message::OpenFolder);
    assert!(state.paths.instance_dir().is_dir());
}

// ── Multi-account system ─────────────────────────────────────────────────────

#[test]
fn migrates_the_legacy_offline_account_into_the_account_store() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    std::fs::create_dir_all(paths.data_dir()).expect("data dir");
    std::fs::write(
        paths.data_dir().join("prefs.toml"),
        "offline_username = \"Alex_1\"\nlast_account = \"offline\"\noffline_unlocked = true\n",
    )
    .expect("prefs");
    let (mut state, _) = Launcher::from_paths(paths.clone());
    state.settle_animations();
    assert_eq!(state.accounts.accounts.len(), 1);
    assert_eq!(state.accounts.accounts[0].username, "Alex_1");
    assert_eq!(state.accounts.accounts[0].kind, AccountKind::Offline);
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("Alex_1")
    );
    // Migration is persisted and idempotent.
    let (again, _) = Launcher::from_paths(paths);
    assert_eq!(again.accounts.accounts.len(), 1);
}

#[test]
fn restores_the_last_selected_microsoft_account() {
    let (mut state, _temp) = test_state();
    let _ = microsoft_account(&mut state, "ms-1", "Alex");
    let _ = microsoft_account(&mut state, "ms-2", "David");
    state.accounts.select("ms-2");
    let _ = state.accounts.save(&state.paths);

    let (mut restored, _) = Launcher::from_paths(state.paths.clone());
    assert_eq!(restored.activity, Activity::Restoring);
    assert_eq!(restored.accounts.selected.as_deref(), Some("ms-2"));
    assert!(restored.restoring.contains("ms-2"));
    restored.settle_animations();
    // The restore worker is simulated: deliver its successful outcome.
    let stored = restored.accounts.find("ms-2").expect("account").clone();
    let mut session = Session::offline(&stored.username).expect("session");
    session.uuid = stored.uuid;
    session.user_type = UserType::Msa;
    session.access_token = "mc-token-2".to_owned();
    let _ = restored.handle_account_outcome(
        AccountOutcome::Restored {
            account_id: "ms-2".to_owned(),
            result: Ok(Some(Box::new(session))),
        },
        Instant::now(),
    );
    assert_eq!(restored.activity, Activity::Idle);
    assert_eq!(
        restored
            .accounts
            .selected_account()
            .map(|a| a.username.as_str()),
        Some("David")
    );
    assert_eq!(
        restored.account.as_ref().map(|s| s.username.as_str()),
        Some("David")
    );
}

#[test]
fn footer_chip_opens_the_profile_panel_and_escape_closes_it() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    state.settle_animations();
    let mut ui = simulator(&state);
    ui.click("Alex").expect("click profile chip");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(messages.iter().any(|m| matches!(m, Message::OpenProfile)));
    for message in messages {
        let _ = state.update(message);
    }
    assert!(state.profile.open);
    assert_eq!(state.profile.view, ProfileView::Main);
    state.settle_animations();
    assert!(state.profile.viewer.frame.is_some(), "viewer renders once");

    let mut ui = simulator(&state);
    for expected in [
        "Perfil",
        "Cambiar skin",
        "Administrar cuentas",
        "Añadir cuenta",
    ] {
        assert!(ui.find(expected).is_ok(), "missing {expected}");
    }
    drop(ui);
    let _ = state.update(Message::Key(escape_event()));
    assert!(!state.profile.open);
}

fn escape_event() -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Escape),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::default(),
        text: None,
        repeat: false,
    }
}

#[test]
fn dropdown_lists_all_accounts_and_switches_between_them() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    let survival = offline_account("Survival", SkinModel::Slim);
    let survival_id = survival.id.clone();
    state.accounts.upsert(survival);
    let session = microsoft_account(&mut state, "ms-1", "David");
    let _ = session;
    state.accounts.select("ms-1");
    state.refresh_account();
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    let _ = state.update(Message::ToggleDropdown);
    state.settle_animations();
    assert!(state.profile.dropdown_open);

    let mut ui = simulator(&state);
    for expected in ["Alex", "Survival", "David", "Añadir cuenta"] {
        assert!(ui.find(expected).is_ok(), "dropdown is missing {expected}");
    }
    ui.click("Survival").expect("click account in dropdown");
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::SelectAccount(id) if *id == survival_id))
    );
    for message in messages {
        let _ = state.update(message);
    }
    assert_eq!(
        state.accounts.selected.as_deref(),
        Some(survival_id.as_str())
    );
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("Survival")
    );
    assert!(!state.profile.dropdown_open);
    // Persisted selection wins on restart.
    let (reloaded, _) = Launcher::from_paths(state.paths.clone());
    assert_eq!(
        reloaded.accounts.selected.as_deref(),
        Some(survival_id.as_str())
    );
    assert_eq!(
        reloaded.account.as_ref().map(|s| s.username.as_str()),
        Some("Survival")
    );
}

#[test]
fn rapid_account_switching_keeps_sessions_isolated() {
    let (mut state, _temp) = test_state();
    let a = select_offline(&mut state, "Alex", SkinModel::Classic);
    let b = select_offline(&mut state, "Pruebas", SkinModel::Slim);
    let _ = microsoft_account(&mut state, "ms-1", "David");
    let _ = microsoft_account(&mut state, "ms-2", "ripale");
    let order = [
        "ms-1",
        "ms-2",
        b.as_str(),
        a.as_str(),
        "ms-2",
        "ms-1",
        a.as_str(),
    ];
    for _ in 0..3 {
        for id in order {
            let _ = state.update(Message::SelectAccount(id.to_owned()));
        }
    }
    let now = Instant::now();
    assert_eq!(state.accounts.selected.as_deref(), Some(a.as_str()));
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("Alex")
    );
    assert_eq!(state.sessions.len(), 2);
    // Each Microsoft account keeps its own credentials: the selected session matches the account UUID.
    for id in ["ms-1", "ms-2"] {
        let _ = state.update(Message::SelectAccount(id.to_owned()));
        let session = state.account.clone().expect("session");
        let account = state.accounts.find(id).expect("account");
        assert_eq!(session.uuid, account.uuid);
        assert_eq!(session.access_token, format!("mc-token-{id}"));
    }
    let _ = now;
}

#[test]
fn adds_a_new_microsoft_account_without_touching_the_others() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    let _ = state.update(Message::ProfileView(ProfileView::AddAccount));
    let _ = state.update(Message::AddMicrosoft);
    assert!(state.profile.activity.auth_busy);

    // Simulate the browser sign-in outcome for a brand-new Microsoft account.
    let mut session = Session::offline("David").expect("session");
    session.uuid = offline_uuid("ms-new-account");
    session.user_type = UserType::Msa;
    session.access_token = "mc-token-new".to_owned();
    let _ = state.handle_account_outcome(
        AccountOutcome::SignedIn {
            account_id: "new-id".to_owned(),
            session: Box::new(session.clone()),
        },
        Instant::now(),
    );
    assert!(!state.profile.activity.auth_busy);
    assert_eq!(state.accounts.accounts.len(), 2);
    assert_eq!(state.accounts.selected.as_deref(), Some("new-id"));
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("David")
    );
    assert_eq!(
        state
            .sessions
            .get("new-id")
            .map(|s| s.access_token.as_str()),
        Some("mc-token-new")
    );
    // Signing in again with the same Microsoft account updates it instead of duplicating it.
    let _ = state.handle_account_outcome(
        AccountOutcome::SignedIn {
            account_id: "another-id".to_owned(),
            session: Box::new(session),
        },
        Instant::now(),
    );
    assert_eq!(state.accounts.accounts.len(), 2);
    assert_eq!(state.accounts.selected.as_deref(), Some("new-id"));
}

#[test]
fn creates_offline_profiles_with_validation_model_and_skin() {
    let (mut state, _temp) = test_state();
    state.prefs.offline_unlocked = true;
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::AddAccount));
    let _ = state.update(Message::ProfileView(ProfileView::AddOffline));
    state.settle_animations();
    assert_eq!(state.profile.view, ProfileView::AddOffline);

    // Invalid name is rejected with a message.
    let _ = state.update(Message::AddOfflineNameChanged("ab".to_owned()));
    let _ = state.update(Message::AddOfflineCreate);
    assert!(
        state
            .profile
            .add_error
            .as_deref()
            .is_some_and(|e| e.contains("Nombre inválido"))
    );
    assert_eq!(state.accounts.accounts.len(), 0);

    // Valid profile with Slim model and a local skin.
    let _ = state.update(Message::AddOfflineNameChanged("Survival".to_owned()));
    let _ = state.update(Message::SkinModelPicked(SkinModel::Slim));
    let png = png_skin();
    let _ = state.apply_skin_bytes(&png, "mi-skin.png".to_owned(), Instant::now());
    assert!(state.profile.add_skin.is_some());
    state.settle_animations();
    assert_eq!(state.viewer_subject().1, SkinModel::Slim);
    let _ = state.update(Message::AddOfflineCreate);

    let account = state
        .accounts
        .selected_account()
        .cloned()
        .expect("selected");
    assert_eq!(account.username, "Survival");
    assert_eq!(account.skin_model, SkinModel::Slim);
    assert_eq!(account.kind, AccountKind::Offline);
    let skin_path = account.skin.clone().expect("skin path");
    assert!(state.paths.data_dir().join(&skin_path).is_file());
    assert_eq!(state.profile.view, ProfileView::Main);
    assert!(state.skins.contains_key(&account.id));
    assert!(state.profile.toast.is_some());

    // Duplicate offline name is rejected.
    let _ = state.update(Message::ProfileView(ProfileView::AddOffline));
    let _ = state.update(Message::AddOfflineNameChanged("Survival".to_owned()));
    let _ = state.update(Message::AddOfflineCreate);
    assert!(
        state
            .profile
            .add_error
            .as_deref()
            .is_some_and(|e| e.contains("Ya existe"))
    );

    // A second offline profile can coexist and the first one is preserved.
    let _ = state.update(Message::AddOfflineNameChanged("Pruebas".to_owned()));
    let _ = state.update(Message::AddOfflineCreate);
    assert_eq!(state.accounts.accounts.len(), 2);
}

#[test]
fn creating_offline_profiles_stays_locked_until_microsoft_verified() {
    let (mut state, _temp) = test_state();
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::AddOffline));
    let _ = state.update(Message::AddOfflineNameChanged("Survival".to_owned()));
    let _ = state.update(Message::AddOfflineCreate);
    assert_eq!(state.accounts.accounts.len(), 0);
    assert!(
        state
            .profile
            .add_error
            .as_deref()
            .is_some_and(|e| e.contains("Microsoft"))
    );
}

#[test]
fn deleting_accounts_asks_for_confirmation_and_never_touches_game_files() {
    let (mut state, _temp) = test_state();
    let a = select_offline(&mut state, "Alex", SkinModel::Classic);
    let b = offline_account("Pruebas", SkinModel::Classic);
    let b_id = b.id.clone();
    state.accounts.upsert(b);
    save_skin_file(&state.paths, &b_id, &png_skin()).expect("cache skin");
    let world = state
        .paths
        .instance_dir()
        .join("saves")
        .join("mundo")
        .join("level.dat");
    std::fs::create_dir_all(world.parent().expect("parent")).expect("saves dir");
    std::fs::write(&world, b"world-bytes").expect("world");

    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::Accounts));
    let _ = state.update(Message::AccountMenuChoice(b_id.clone(), MenuChoice::Delete));
    assert!(matches!(
        state.profile.confirm,
        Some(ConfirmAction::DeleteAccount { .. })
    ));
    assert_eq!(state.accounts.accounts.len(), 2);
    // Cancelling keeps the account.
    let _ = state.update(Message::ConfirmCancel);
    assert!(state.profile.confirm.is_none());
    assert_eq!(state.accounts.accounts.len(), 2);

    let _ = state.update(Message::AccountMenuChoice(b_id.clone(), MenuChoice::Delete));
    let _ = state.update(Message::ConfirmAccept);
    assert_eq!(state.accounts.accounts.len(), 1);
    assert!(state.accounts.find(&b_id).is_none());
    assert!(!state.skins.contains_key(&b_id));
    assert!(
        !state
            .paths
            .data_dir()
            .join("skins")
            .join(format!("{b_id}.png"))
            .exists()
    );
    assert_eq!(std::fs::read(&world).expect("world kept"), b"world-bytes");
    assert_eq!(state.accounts.selected.as_deref(), Some(a.as_str()));

    // Deleting the active (last) account leaves the launcher without accounts.
    let _ = state.update(Message::AccountMenuChoice(a.clone(), MenuChoice::Delete));
    let _ = state.update(Message::ConfirmAccept);
    assert_eq!(state.accounts.accounts.len(), 0);
    assert!(state.accounts.selected.is_none());
    assert!(state.account.is_none());
    assert_eq!(std::fs::read(&world).expect("world kept"), b"world-bytes");
}

#[test]
fn expired_or_closed_sessions_only_affect_that_account() {
    let (mut state, _temp) = test_state();
    let _ = microsoft_account(&mut state, "ms-1", "David");
    let _ = microsoft_account(&mut state, "ms-2", "ripale");
    state.accounts.select("ms-1");
    state.refresh_account();

    // The selected account expires while restoring.
    let _ = state.handle_account_outcome(
        AccountOutcome::Restored {
            account_id: "ms-1".to_owned(),
            result: Ok(None),
        },
        Instant::now(),
    );
    assert!(!state.sessions.contains_key("ms-1"));
    assert!(state.sessions.contains_key("ms-2"));
    assert_eq!(
        state.accounts.find("ms-1").map(|a| a.auth),
        Some(AuthState::NeedsLogin)
    );
    assert_eq!(
        state.accounts.find("ms-2").map(|a| a.auth),
        Some(AuthState::Active)
    );
    assert!(state.account.is_none());

    // Switching to the other account still works without signing in again.
    let _ = state.update(Message::SelectAccount("ms-2".to_owned()));
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("ripale")
    );

    // Signing out of one account keeps the other session alive.
    let _ = state.update(Message::AccountMenuChoice(
        "ms-2".to_owned(),
        MenuChoice::SignOut,
    ));
    assert_eq!(state.sessions.len(), 0);
    assert_eq!(
        state.accounts.find("ms-2").map(|a| a.auth),
        Some(AuthState::NeedsLogin)
    );
    assert!(state.account.is_none());

    // Unauthorized responses during texture operations mark only that account.
    let _ = microsoft_account(&mut state, "ms-3", "Alex");
    state.accounts.select("ms-3");
    state.refresh_account();
    let _ = state.handle_account_outcome(
        AccountOutcome::Textures {
            account_id: "ms-3".to_owned(),
            result: Err(OpError::Unauthorized),
        },
        Instant::now(),
    );
    assert_eq!(
        state.accounts.find("ms-3").map(|a| a.auth),
        Some(AuthState::NeedsLogin)
    );
    assert!(!state.sessions.contains_key("ms-1"));
}

#[test]
fn renames_offline_profile_with_uuid_warning() {
    let (mut state, _temp) = test_state();
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    let old_uuid = state.accounts.find(&id).expect("account").uuid;
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::Accounts));
    let _ = state.update(Message::AccountMenuChoice(id.clone(), MenuChoice::Rename));
    assert_eq!(state.profile.view, ProfileView::Rename);
    let _ = state.update(Message::RenameChanged("Alex_2".to_owned()));
    let _ = state.update(Message::RenameSubmit);
    assert!(matches!(
        state.profile.confirm,
        Some(ConfirmAction::RenameOffline { .. })
    ));
    let _ = state.update(Message::ConfirmAccept);
    let account = state.accounts.find(&id).expect("account");
    assert_eq!(account.username, "Alex_2");
    assert_eq!(account.uuid, offline_uuid("Alex_2"));
    assert_ne!(account.uuid, old_uuid);
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("Alex_2")
    );
}

// ── Skin editing ─────────────────────────────────────────────────────────────

#[test]
fn offline_skin_preview_save_and_cancel() {
    let (mut state, _temp) = test_state();
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::SkinChange));
    state.settle_animations();
    assert_eq!(state.profile.view, ProfileView::SkinChange);

    let png = png_skin();
    let now = Instant::now();
    let _ = state.apply_skin_bytes(&png, "nueva.png".to_owned(), now);
    assert!(
        state
            .profile
            .pending
            .as_ref()
            .is_some_and(PendingSkin::is_dirty)
    );
    // The viewer previews the pending skin immediately.
    let (_, model, _) = state.viewer_subject();
    assert_eq!(model, SkinModel::Classic);
    // Changing the model also counts as a pending change.
    let _ = state.update(Message::SkinModelPicked(SkinModel::Slim));
    assert_eq!(state.viewer_subject().1, SkinModel::Slim);
    assert!(
        state
            .profile
            .pending
            .as_ref()
            .is_some_and(|p| p.model == SkinModel::Slim)
    );

    // Cancel restores everything.
    let _ = state.update(Message::SkinCancel);
    assert!(state.profile.pending.is_none());
    assert_eq!(state.profile.view, ProfileView::Main);
    assert_eq!(
        state.accounts.find(&id).map(|a| a.skin_model),
        Some(SkinModel::Classic)
    );
    assert!(
        state
            .accounts
            .find(&id)
            .and_then(|a| a.skin.clone())
            .is_none()
    );

    // Save persists the skin and the model only for this profile.
    let _ = state.update(Message::ProfileView(ProfileView::SkinChange));
    let _ = state.apply_skin_bytes(&png, "nueva.png".to_owned(), now);
    let _ = state.update(Message::SkinModelPicked(SkinModel::Slim));
    let _ = state.update(Message::SkinSave);
    let account = state.accounts.find(&id).expect("account");
    assert_eq!(account.skin_model, SkinModel::Slim);
    let relative = account.skin.clone().expect("skin file");
    assert!(state.paths.data_dir().join(&relative).is_file());
    assert!(state.skins.contains_key(&id));
    assert!(state.profile.pending.is_none());
    assert_eq!(state.profile.view, ProfileView::Main);
    assert_eq!(
        state.profile.toast.as_ref().map(|t| t.text.as_str()),
        Some("Skin actualizada")
    );
}

#[test]
fn drag_and_drop_and_invalid_files() {
    let (mut state, _temp) = test_state();
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = state.update(Message::OpenProfile);
    let now = Instant::now();
    state.profile.activity.drop_hover = true;
    let _ = state.apply_skin_bytes(b"not a png", "malo.png".to_owned(), now);
    assert!(state.profile.pending.is_none());
    assert_eq!(
        state.profile.toast.as_ref().map(|t| t.kind),
        Some(ToastKind::Error)
    );

    let temp = tempfile::tempdir().expect("tempdir");
    let file = temp.path().join("skin.png");
    std::fs::write(&file, png_skin()).expect("write png");
    let _ = state.skin_path_arrived(&file, now);
    assert!(state.profile.pending.is_some());
    assert_eq!(state.profile.view, ProfileView::SkinChange);
    assert_eq!(
        state.profile.viewer.camera,
        crate::skin3d::ViewerCamera::default()
    );
    let _ = id;
}

#[test]
fn warns_before_discarding_pending_skin_on_close_or_switch() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    let other = offline_account("Pruebas", SkinModel::Classic);
    let other_id = other.id.clone();
    state.accounts.upsert(other);
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::SkinChange));
    let _ = state.apply_skin_bytes(&png_skin(), "nueva.png".to_owned(), Instant::now());
    assert!(state.profile.pending.is_some());

    let _ = state.update(Message::CloseProfile);
    assert!(state.profile.open, "panel stays open while confirming");
    assert!(matches!(
        state.profile.confirm,
        Some(ConfirmAction::DiscardSkin { .. })
    ));
    let _ = state.update(Message::ConfirmCancel);
    assert!(
        state.profile.pending.is_some(),
        "pending skin kept after cancelling"
    );

    let _ = state.update(Message::SelectAccount(other_id.clone()));
    assert_eq!(
        state.profile.confirm,
        Some(ConfirmAction::DiscardSkin {
            next: PendingNext::Select(other_id.clone())
        })
    );
    let _ = state.update(Message::ConfirmAccept);
    assert!(state.profile.pending.is_none());
    assert_eq!(state.accounts.selected.as_deref(), Some(other_id.as_str()));
    assert_eq!(
        state.account.as_ref().map(|s| s.username.as_str()),
        Some("Pruebas")
    );

    // Closing without pending changes is immediate.
    let _ = state.update(Message::CloseProfile);
    assert!(!state.profile.open);
}

#[test]
fn microsoft_skin_upload_flow_and_errors() {
    let (mut state, _temp) = test_state();
    let _ = microsoft_account(&mut state, "ms-1", "Alex");
    state.accounts.select("ms-1");
    state.refresh_account();
    let _ = state.update(Message::OpenProfile);
    let _ = state.update(Message::ProfileView(ProfileView::SkinChange));
    let png = png_skin();
    let now = Instant::now();
    let _ = state.apply_skin_bytes(&png, "nueva.png".to_owned(), now);
    let _ = state.update(Message::SkinModelPicked(SkinModel::Slim));
    let _ = state.update(Message::SkinSave);
    assert!(state.profile.activity.uploading);
    // Cancel is ignored while uploading.
    let _ = state.update(Message::SkinCancel);
    assert!(state.profile.pending.is_some());
    assert_eq!(state.profile.view, ProfileView::SkinChange);

    // Simulate a rejected upload: the pending change is kept and the error shown.
    let _ = state.handle_account_outcome(
        AccountOutcome::SkinSaved {
            account_id: "ms-1".to_owned(),
            result: Err(OpError::Message(
                "Minecraft rechazó la operación (HTTP 400): Invalid skin".to_owned(),
            )),
        },
        now,
    );
    assert!(!state.profile.activity.uploading);
    assert!(state.profile.pending.is_some());
    assert!(
        state
            .profile
            .error
            .as_deref()
            .is_some_and(|e| e.contains("400"))
    );

    // Retry and simulate a successful upload that returns the new textures.
    let _ = state.update(Message::SkinSave);
    assert!(state.profile.activity.uploading);
    let fetched = FetchedTextures {
        textures: PlayerTextures {
            skin_url: Some("https://textures.minecraft.net/texture/abc".to_owned()),
            variant: SkinModel::Slim,
            capes: vec![CapeInfo {
                id: "c1".to_owned(),
                alias: Some("Migrator".to_owned()),
                url: "https://textures.minecraft.net/cape/c1".to_owned(),
                active: false,
            }],
        },
        skin_png: Some(png.clone()),
    };
    let _ = state.handle_account_outcome(
        AccountOutcome::SkinSaved {
            account_id: "ms-1".to_owned(),
            result: Ok(fetched),
        },
        now,
    );
    assert!(!state.profile.activity.uploading);
    assert!(state.profile.pending.is_none());
    assert_eq!(state.profile.view, ProfileView::Main);
    let account = state.accounts.find("ms-1").expect("account");
    assert_eq!(account.skin_model, SkinModel::Slim);
    assert!(account.skin.is_some());
    assert!(
        state
            .textures
            .get("ms-1")
            .is_some_and(|t| t.capes.len() == 1)
    );
    assert_eq!(
        state.profile.toast.as_ref().map(|t| t.text.as_str()),
        Some("Skin actualizada")
    );
}

#[test]
fn capes_are_listed_equipped_and_removed_only_when_owned() {
    let (mut state, _temp) = test_state();
    let _ = microsoft_account(&mut state, "ms-1", "Alex");
    state.accounts.select("ms-1");
    state.refresh_account();
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    // Without capes the view says so and the main view hides the Capas button.
    let _ = state.handle_account_outcome(
        AccountOutcome::Textures {
            account_id: "ms-1".to_owned(),
            result: Ok(FetchedTextures {
                textures: PlayerTextures::default(),
                skin_png: None,
            }),
        },
        Instant::now(),
    );
    let _ = state.update(Message::ProfileView(ProfileView::Capes));
    state.settle_animations();
    {
        let mut ui = simulator(&state);
        assert!(ui.find("Esta cuenta no tiene capas disponibles.").is_ok());
        assert!(ui.find("Quitar capa").is_err());
    }

    let _ = state.handle_account_outcome(
        AccountOutcome::Textures {
            account_id: "ms-1".to_owned(),
            result: Ok(FetchedTextures {
                textures: PlayerTextures {
                    skin_url: None,
                    variant: SkinModel::Classic,
                    capes: vec![CapeInfo {
                        id: "c1".to_owned(),
                        alias: Some("Migrator".to_owned()),
                        url: "https://textures.minecraft.net/cape/c1".to_owned(),
                        active: false,
                    }],
                },
                skin_png: None,
            }),
        },
        Instant::now(),
    );
    state.settle_animations();
    let messages: Vec<Message> = {
        let mut ui = simulator(&state);
        assert!(ui.find("Migrator").is_ok());
        assert!(ui.find("Activa").is_err());
        ui.click("Migrator").expect("equip cape");
        ui.into_messages().collect()
    };
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::CapeEquip(id) if id == "c1"))
    );
    for message in messages {
        let _ = state.update(message);
    }
    assert!(state.profile.capes_busy);
    // Simulate the service response with the cape now active.
    let _ = state.handle_account_outcome(
        AccountOutcome::CapeSaved {
            account_id: "ms-1".to_owned(),
            result: Ok(FetchedTextures {
                textures: PlayerTextures {
                    skin_url: None,
                    variant: SkinModel::Classic,
                    capes: vec![CapeInfo {
                        id: "c1".to_owned(),
                        alias: Some("Migrator".to_owned()),
                        url: "https://textures.minecraft.net/cape/c1".to_owned(),
                        active: true,
                    }],
                },
                skin_png: None,
            }),
        },
        Instant::now(),
    );
    assert!(!state.profile.capes_busy);
    let messages: Vec<Message> = {
        let mut ui = simulator(&state);
        assert!(ui.find("Activa").is_ok());
        ui.click("Quitar capa").expect("remove cape");
        ui.into_messages().collect()
    };
    assert!(messages.iter().any(|m| matches!(m, Message::CapeRemove)));

    // The main view shows the Capas button now that capes are known.
    let _ = state.update(Message::ProfileView(ProfileView::Main));
    state.settle_animations();
    assert!(simulator(&state).find("Capas").is_ok());
}

// ── Viewer interactions ──────────────────────────────────────────────────────

#[test]
fn viewer_orbits_zooms_and_resets() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    let start = state.profile.viewer.camera;

    let _ = state.update(Message::ViewerPress);
    let _ = state.update(Message::ViewerMoved(Point::new(100.0, 100.0)));
    let _ = state.update(Message::ViewerMoved(Point::new(140.0, 118.0)));
    let _ = state.update(Message::ViewerRelease);
    let moved = state.profile.viewer.camera;
    assert!(moved.yaw > start.yaw);
    assert!(moved.pitch > start.pitch);

    let _ = state.update(Message::ViewerScroll(3.0));
    assert!(state.profile.viewer.camera.zoom < moved.zoom);
    for _ in 0..40 {
        let _ = state.update(Message::ViewerScroll(10.0));
    }
    assert!(state.profile.viewer.camera.zoom >= 0.62);

    let _ = state.update(Message::ViewerDoubleClick);
    assert_eq!(
        state.profile.viewer.camera,
        crate::skin3d::ViewerCamera::default()
    );

    let _ = state.update(Message::ViewerPose(ViewerPose::Walk));
    assert_eq!(state.profile.pose, ViewerPose::Walk);
    assert!(state.viewer_wants_frames(Instant::now()));
    let _ = state.update(Message::ViewerPose(ViewerPose::Idle));
}

#[test]
fn viewer_is_not_rendered_when_panel_is_closed() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    state.settle_animations();
    assert!(state.profile.viewer.frame.is_none());
    assert!(!state.viewer_wants_frames(Instant::now()));
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    assert!(state.profile.viewer.frame.is_some());
    let _ = state.update(Message::CloseProfile);
    state.settle_animations();
    assert!(!state.profile.open);
    assert!(!state.viewer_wants_frames(Instant::now()));
}

#[test]
fn repeated_open_and_close_keeps_the_panel_consistent() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    for _ in 0..10 {
        let _ = state.update(Message::OpenProfile);
        state.settle_animations();
        assert!(state.profile.open);
        assert!(state.viewer_on_screen(Instant::now()));
        let _ = state.update(Message::CloseProfile);
        state.settle_animations();
        assert!(!state.profile.open);
        assert!(!state.viewer_on_screen(Instant::now()));
    }
}

#[test]
fn reduced_motion_skips_viewer_and_sheet_animations() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    std::fs::create_dir_all(paths.data_dir()).expect("data dir");
    std::fs::write(
        paths.data_dir().join("prefs.toml"),
        "reduce_motion = true\n",
    )
    .expect("prefs");
    let (mut state, _) = Launcher::from_paths(paths);
    state.settle_animations();
    assert!(state.motion.reduce);
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = id;
    let _ = state.update(Message::OpenProfile);
    assert!(!state.motion.is_animating(Instant::now()));
    assert!(state.viewer_on_screen(Instant::now()));
    assert!(!state.viewer_wants_frames(Instant::now()));
    assert!(state.profile.viewer.frame.is_some());
}

// ── Default skins & navigation ───────────────────────────────────────────────

#[test]
fn offline_profiles_without_a_skin_use_steve_or_alex() {
    let (mut state, _temp) = test_state();
    let id = select_offline(&mut state, "Alex", SkinModel::Classic);
    state.settle_animations();
    let (skin, model, _) = state.viewer_subject();
    assert_eq!(model, SkinModel::Classic);
    assert_eq!(*skin, SkinImage::steve());
    assert_ne!(
        crate::avatar::face_of(None, SkinModel::Classic),
        crate::avatar::face_of(None, SkinModel::Slim)
    );

    // Switching the offline profile to the Slim model previews Alex.
    let _ = state.update(Message::AccountMenuChoice(
        id.clone(),
        MenuChoice::ChangeModel,
    ));
    let (skin, model, _) = state.viewer_subject();
    assert_eq!(model, SkinModel::Slim);
    assert_eq!(*skin, SkinImage::alex());
    assert_eq!(
        crate::avatar::face_of(None, SkinModel::Slim).as_ref(),
        SkinImage::alex().face_rgba().as_slice()
    );
}

#[test]
fn choosing_add_account_from_the_dropdown_closes_the_menu() {
    let (mut state, _temp) = test_state();
    let _ = select_offline(&mut state, "Alex", SkinModel::Classic);
    let _ = state.update(Message::OpenProfile);
    state.settle_animations();
    let _ = state.update(Message::ToggleDropdown);
    state.settle_animations();
    assert!(state.profile.dropdown_open);

    let _ = state.update(Message::ProfileView(ProfileView::AddAccount));
    assert_eq!(state.profile.view, ProfileView::AddAccount);
    assert!(!state.profile.dropdown_open, "the account menu must close");
    state.settle_animations();
    assert_eq!(
        crate::motion::t(&state.motion.dropdown, Instant::now()),
        0.0
    );

    // The options underneath are clickable right away.
    let messages: Vec<Message> = {
        let mut ui = simulator(&state);
        assert!(ui.find("Iniciar sesión con Microsoft").is_ok());
        assert!(ui.find("Crear perfil sin conexión").is_ok());
        ui.click("Iniciar sesión con Microsoft")
            .expect("click Microsoft sign in");
        ui.into_messages().collect()
    };
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, Message::AddMicrosoft)),
        "unexpected messages: {messages:?}"
    );
    for message in messages {
        let _ = state.update(message);
    }
    assert!(state.profile.activity.auth_busy);
}

// ── Snapshots ────────────────────────────────────────────────────────────────

/// Generates the visual review captures for every state (run with --ignored).
#[test]
#[ignore = "writes review snapshots to crates/launcher/tests/snapshots"]
fn writes_state_snapshots() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots");
    let theme = iced::Theme::Dark;

    let (mut idle, _t) = test_state();
    capture(&mut idle, &theme, &dir.join("01-inicio.png"));

    let (mut ready, _t2) = test_state();
    ready.installed = Some(InstalledState {
        schema: 1,
        sequence: 2,
        version: "1.1.0".to_owned(),
        files: Vec::new(),
    });
    ready.game_installed = true;
    let _ = select_offline(&mut ready, "Alex", SkinModel::Classic);
    capture(&mut ready, &theme, &dir.join("02-listo.png"));

    let (mut perfil_offline, _t3) = test_state();
    let _ = select_offline(&mut perfil_offline, "Alex", SkinModel::Classic);
    let _ = perfil_offline.update(Message::OpenProfile);
    perfil_offline.settle_animations();
    capture(&mut perfil_offline, &theme, &dir.join("03-perfil.png"));

    let (mut perfil_ms, _t4) = test_state();
    let _ = microsoft_account(&mut perfil_ms, "ms-1", "ripale");
    perfil_ms.accounts.select("ms-1");
    let _ = microsoft_account(&mut perfil_ms, "ms-2", "David");
    perfil_ms.accounts.select("ms-1");
    perfil_ms.refresh_account();
    let _ = perfil_ms.handle_account_outcome(
        AccountOutcome::Textures {
            account_id: "ms-1".to_owned(),
            result: Ok(FetchedTextures {
                textures: PlayerTextures {
                    skin_url: None,
                    variant: SkinModel::Slim,
                    capes: vec![CapeInfo {
                        id: "c1".to_owned(),
                        alias: Some("Migrator".to_owned()),
                        url: "https://textures.minecraft.net/cape/c1".to_owned(),
                        active: true,
                    }],
                },
                skin_png: None,
            }),
        },
        Instant::now(),
    );
    let _ = perfil_ms.update(Message::OpenProfile);
    let _ = perfil_ms.update(Message::ToggleDropdown);
    perfil_ms.settle_animations();
    capture(&mut perfil_ms, &theme, &dir.join("04-selector.png"));

    let (mut cuentas, _t5) = test_state();
    let _ = select_offline(&mut cuentas, "Alex", SkinModel::Classic);
    let survival = offline_account("Survival", SkinModel::Slim);
    let survival_id = survival.id.clone();
    cuentas.accounts.upsert(survival);
    let _ = microsoft_account(&mut cuentas, "ms-1", "ripale");
    cuentas.accounts.select("ms-1");
    cuentas.refresh_account();
    let _ = cuentas.update(Message::OpenProfile);
    let _ = cuentas.update(Message::ProfileView(ProfileView::Accounts));
    let _ = cuentas.update(Message::AccountMenu(survival_id));
    cuentas.settle_animations();
    capture(&mut cuentas, &theme, &dir.join("05-cuentas.png"));

    let (mut skin, _t6) = test_state();
    let _ = select_offline(&mut skin, "Alex", SkinModel::Classic);
    let _ = skin.update(Message::OpenProfile);
    let _ = skin.update(Message::ProfileView(ProfileView::SkinChange));
    let _ = skin.apply_skin_bytes(&png_skin(), "mi-skin.png".to_owned(), Instant::now());
    skin.settle_animations();
    capture(&mut skin, &theme, &dir.join("06-cambiar-skin.png"));

    let (mut agregar, _t7) = test_state();
    agregar.prefs.offline_unlocked = true;
    let _ = agregar.update(Message::OpenProfile);
    let _ = agregar.update(Message::ProfileView(ProfileView::AddAccount));
    agregar.settle_animations();
    capture(&mut agregar, &theme, &dir.join("07-agregar-cuenta.png"));

    let (mut installing, _t8) = test_state();
    let _ = select_offline(&mut installing, "Alex", SkinModel::Classic);
    installing.activity = Activity::Busy;
    installing.snapshot.phase = WorkerPhase::Installing { percent: 42 };
    installing.settle_animations();
    capture(&mut installing, &theme, &dir.join("08-descargando.png"));

    let (mut running, _t9) = test_state();
    let _ = select_offline(&mut running, "Alex", SkinModel::Classic);
    running.activity = Activity::Busy;
    running.snapshot.phase = WorkerPhase::Running {
        game_log: "/home/ripale/.local/share/launcraft/instance/logs/latest.log".into(),
    };
    capture(&mut running, &theme, &dir.join("09-en-juego.png"));

    let (mut failed, _t10) = test_state();
    let _ = select_offline(&mut failed, "Alex", SkinModel::Classic);
    failed.error = Some(
        "Minecraft se cerró con error (código 1). Log: instance/logs/latest.log · Log del lanzador: runtime/logs/launcher.log"
            .to_owned(),
    );
    let _ = failed.update(Message::OpenProfile);
    let _ = failed.update(Message::ToggleDropdown);
    failed.settle_animations();
    capture(&mut failed, &theme, &dir.join("10-error.png"));
}

fn capture(state: &mut Launcher, theme: &iced::Theme, path: &std::path::Path) {
    let mut ui = simulator(state);
    let snapshot = ui.snapshot(theme).expect("snapshot");
    let matches = snapshot.matches_image(path).expect("write snapshot");
    assert!(matches, "snapshot {path:?} did not match");
}
