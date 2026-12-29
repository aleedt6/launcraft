use std::borrow::Cow;

use super::*;
use crate::styles;
use crate::view;
use iced::Size;
use iced::font::Weight;
use iced_test::Simulator;
use launcraft_core::UserType;

/// Test window size shared with the real application window.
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
fn clicking_jugar_without_account_opens_the_account_panel() {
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
    assert_eq!(saved.last_account.as_deref(), Some("offline"));
    assert!(saved.offline_unlocked);

    let restored = Launcher::from_paths(state.paths.clone()).0;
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
}

#[test]
fn msa_session_unlocks_offline_and_enables_the_button() {
    let (mut state, _temp) = test_state();
    state.activity = Activity::Busy;
    state.account_panel = true;
    state.offline_name = "Alex".to_owned();
    let mut session = Session::offline("Alex").expect("session");
    session.user_type = UserType::Msa;
    if let Ok(mut guard) = state.shared.lock() {
        guard.session = Some(session);
    }
    let _ = state.update(Message::Tick);
    assert!(state.prefs.offline_unlocked);
    assert!(Prefs::load(&state.paths).offline_unlocked);
    assert_eq!(
        state.account.as_ref().map(|s| s.user_type),
        Some(UserType::Msa)
    );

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
    state.account = Some(Session::offline("Alex").expect("session"));
    state.error = Some("Minecraft se cerró con error".to_owned());
    assert_eq!(view::primary_label(&state), "Reintentar");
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
    state.account = Some(Session::offline("Alex").expect("session"));
    state.activity = Activity::Busy;

    state.snapshot.phase = WorkerPhase::Installing { percent: 42 };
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
fn restore_state_and_account_footer() {
    let (mut state, _temp) = test_state();
    state.activity = Activity::Restoring;
    assert_eq!(view::primary_label(&state), "Comprobando sesión");
    {
        let mut ui = simulator(&state);
        assert!(ui.find("Comprobando sesión").is_ok());
        assert!(ui.find("Comprobando sesión…").is_ok());
    }

    state.activity = Activity::Idle;
    let mut session = Session::offline("Alex").expect("session");
    session.user_type = UserType::Msa;
    state.account = Some(session);
    {
        let mut ui = simulator(&state);
        assert!(ui.find("Alex · Microsoft").is_ok());
    }

    let _ = state.update(Message::Back);
    assert!(!state.account_panel);
    let _ = state.update(Message::ToggleAccount);
    assert!(state.account_panel);
}

#[test]
fn finished_operation_clears_busy_and_maps_outcomes() {
    let (mut state, _temp) = test_state();
    state.account = Some(Session::offline("Launcraft").expect("session"));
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
    ready.account = Some(Session::offline("Alex").expect("session"));
    capture(&mut ready, &theme, &dir.join("02-listo.png"));

    let (mut panel, _t3) = test_state();
    panel.account_panel = true;
    panel.offline_name = "Launcraft".to_owned();
    panel.prefs.offline_unlocked = true;
    capture(&mut panel, &theme, &dir.join("03-cuenta.png"));

    let (mut installing, _t4) = test_state();
    installing.account = Some(Session::offline("Alex").expect("session"));
    installing.activity = Activity::Busy;
    installing.snapshot.phase = WorkerPhase::Installing { percent: 42 };
    installing.settle_animations();
    capture(&mut installing, &theme, &dir.join("04-descargando.png"));

    let (mut running, _t5) = test_state();
    running.account = Some(Session::offline("Alex").expect("session"));
    running.activity = Activity::Busy;
    running.snapshot.phase = WorkerPhase::Running {
        game_log: "/home/ripale/.local/share/launcraft/instance/logs/latest.log".into(),
    };
    capture(&mut running, &theme, &dir.join("05-en-juego.png"));

    let (mut failed, _t6) = test_state();
    failed.account = Some(Session::offline("Alex").expect("session"));
    failed.error = Some(
        "Minecraft se cerró con error (código 1). Log: instance/logs/latest.log · Log del lanzador: runtime/logs/launcher.log"
            .to_owned(),
    );
    capture(&mut failed, &theme, &dir.join("06-error.png"));
}

fn capture(state: &mut Launcher, theme: &iced::Theme, path: &std::path::Path) {
    let mut ui = simulator(state);
    let snapshot = ui.snapshot(theme).expect("snapshot");
    let matches = snapshot.matches_image(path).expect("write snapshot");
    assert!(matches, "snapshot {path:?} did not match");
}
