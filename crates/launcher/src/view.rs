use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Center, Element, Fill, Length, Theme};

use crate::app::{Activity, Launcher, Message};
use crate::styles::{self, AMBER, BLOCK_EMPTY, ERROR, HAIRLINE, TEXT, TEXT_DIM, TEXT_MUTED};
use crate::worker::WorkerPhase;

const BLOCKS: usize = 36;
const BLOCK_SIZE: f32 = 10.0;
const BLOCK_GAP: f32 = 4.0;
const TEXT_WIDTH: f32 = 640.0;
const BUTTON_WIDTH: f32 = 288.0;

/// Renders the whole launcher window.
pub fn view(state: &Launcher) -> Element<'_, Message> {
    let center = container(if state.account_panel {
        account_panel(state)
    } else {
        play_column(state)
    })
    .width(Fill)
    .height(Fill)
    .align_x(Center)
    .align_y(Center);

    container(column![center, footer(state)])
        .width(Fill)
        .height(Fill)
        .style(styles::root)
        .into()
}

fn play_column(state: &Launcher) -> Element<'_, Message> {
    let busy = state.activity == Activity::Busy;
    let label = primary_label(state);
    let enabled = !busy && state.activity != Activity::Restoring;
    let primary = button(container(text(label).size(18)).center_x(Fill))
        .width(BUTTON_WIDTH)
        .padding([16, 32])
        .on_press_maybe(enabled.then_some(Message::Primary))
        .style(styles::primary_button(
            busy || state.activity == Activity::Restoring,
        ));

    let mut items: Vec<Element<'_, Message>> = vec![primary.into()];
    if let WorkerPhase::Installing { percent } = state.snapshot.phase
        && busy
    {
        items.push(blocks(percent));
    }
    if busy
        && matches!(
            state.snapshot.phase,
            WorkerPhase::Installing { .. } | WorkerPhase::Syncing | WorkerPhase::Authenticating
        )
    {
        items.push(
            button(text("Cancelar").size(14))
                .on_press(Message::Cancel)
                .padding([4, 8])
                .style(styles::text_button)
                .into(),
        );
    }
    items.push(status_stack(state));

    column(items).spacing(16).align_x(Center).into()
}

fn status_stack(state: &Launcher) -> Element<'_, Message> {
    let mut lines: Vec<Element<'_, Message>> = Vec::new();
    if let Some(error) = &state.error {
        lines.push(
            text(error)
                .size(14)
                .color(ERROR)
                .align_x(Center)
                .width(Fill)
                .into(),
        );
    }
    if let Some(notice) = &state.notice {
        lines.push(
            text(notice)
                .size(13)
                .color(TEXT_MUTED)
                .align_x(Center)
                .width(Fill)
                .into(),
        );
    }
    let context = context_line(state);
    if !context.is_empty() {
        lines.push(
            text(context)
                .size(14)
                .color(TEXT_MUTED)
                .align_x(Center)
                .width(Fill)
                .into(),
        );
    }
    container(column(lines).spacing(8).align_x(Center).width(Fill))
        .max_width(TEXT_WIDTH)
        .into()
}

fn context_line(state: &Launcher) -> String {
    if state.activity == Activity::Busy {
        return match &state.snapshot.phase {
            WorkerPhase::Installing { .. } => {
                "Minecraft 1.21.1, Fabric 0.20.1 y Java 21".to_owned()
            }
            WorkerPhase::Syncing => "Comparando con el modpack publicado".to_owned(),
            WorkerPhase::Authenticating => "Terminá el inicio de sesión en el navegador".to_owned(),
            WorkerPhase::Launching => "Preparando Java y las librerías".to_owned(),
            WorkerPhase::Running { .. } => {
                "Minecraft abierto; cerralo para volver a JUGAR".to_owned()
            }
            WorkerPhase::Idle => String::new(),
        };
    }
    if state.activity == Activity::Restoring {
        return "Comprobando la sesión de Microsoft".to_owned();
    }
    if let Some(installed) = &state.installed {
        return format!(
            "Modpack {} · secuencia {}",
            installed.version, installed.sequence
        );
    }
    if state.game_installed {
        "Minecraft listo, modpack sin sincronizar".to_owned()
    } else {
        "Minecraft 1.21.1 y Fabric 0.20.1 sin instalar".to_owned()
    }
}

pub(crate) fn primary_label(state: &Launcher) -> String {
    if state.activity == Activity::Restoring {
        return "Comprobando sesión".to_owned();
    }
    if state.activity == Activity::Busy {
        return match &state.snapshot.phase {
            WorkerPhase::Installing { percent } => format!("Descargando {percent} %"),
            WorkerPhase::Syncing => "Actualizando modpack".to_owned(),
            WorkerPhase::Authenticating => "Iniciando sesión".to_owned(),
            WorkerPhase::Launching => "Iniciando".to_owned(),
            WorkerPhase::Running { .. } => "En juego".to_owned(),
            WorkerPhase::Idle => "JUGAR".to_owned(),
        };
    }
    if state.error.is_some() {
        "Reintentar".to_owned()
    } else {
        "JUGAR".to_owned()
    }
}

fn blocks(percent: u8) -> Element<'static, Message> {
    let filled = (usize::from(percent.min(100)) * BLOCKS + 50) / 100;
    let cells = (0..BLOCKS).map(|index| {
        let color = if index < filled { AMBER } else { BLOCK_EMPTY };
        container(Space::new())
            .width(BLOCK_SIZE)
            .height(BLOCK_SIZE)
            .style(move |_theme: &Theme| container::Style {
                background: Some(color.into()),
                ..container::Style::default()
            })
            .into()
    });
    row(cells).spacing(BLOCK_GAP).into()
}

fn account_panel(state: &Launcher) -> Element<'_, Message> {
    let microsoft = button(container(text("Entrar con Microsoft").size(15)).center_x(Fill))
        .width(Fill)
        .padding([12, 16])
        .on_press(Message::MicrosoftLogin)
        .style(styles::primary_button(false));

    let mut items: Vec<Element<'_, Message>> = vec![
        text("Cuenta").size(20).color(TEXT).into(),
        text("Elegí cómo entrar a Minecraft")
            .size(13)
            .color(TEXT_MUTED)
            .into(),
        microsoft.into(),
    ];
    if state.microsoft_client_id.is_none() {
        items.push(
            text("Requiere un client ID de Microsoft aprobado (prefs.toml o LAUNCRAFT_MICROSOFT_CLIENT_ID)")
                .size(12)
                .color(TEXT_DIM)
                .into(),
        );
    }
    if let Some(error) = &state.error {
        items.push(text(error).size(13).color(ERROR).into());
    }
    items.push(
        container(Space::new())
            .width(Fill)
            .height(Length::Fixed(1.0))
            .style(|_theme: &Theme| container::Style {
                background: Some(HAIRLINE.into()),
                ..container::Style::default()
            })
            .into(),
    );
    let offline_input = text_input("Nombre sin conexión", &state.offline_name)
        .id(crate::app::offline_input_id())
        .on_input(Message::OfflineNameChanged)
        .on_submit(Message::OfflineLogin)
        .padding([10, 12])
        .size(15)
        .style(styles::name_input);
    let unlocked = state.prefs.offline_unlocked;
    let offline_button = button(text("Jugar sin conexión").size(15))
        .on_press_maybe(unlocked.then_some(Message::OfflineLogin))
        .padding([10, 16])
        .style(styles::secondary_button);
    items.push(
        row![offline_input, offline_button]
            .spacing(8)
            .align_y(Center)
            .into(),
    );
    if !unlocked {
        items.push(
            text("Primero entrá con Microsoft una vez para habilitar el modo sin conexión")
                .size(12)
                .color(TEXT_DIM)
                .into(),
        );
    }
    items.push(
        button(text("Volver").size(14))
            .on_press(Message::Back)
            .padding([4, 8])
            .style(styles::text_button)
            .into(),
    );

    container(column(items).spacing(16).width(Fill))
        .width(Length::Fixed(440.0))
        .padding(24)
        .style(styles::panel)
        .into()
}

fn footer(state: &Launcher) -> Element<'_, Message> {
    let account_label = match &state.account {
        Some(session) if session.user_type == launcraft_core::UserType::Msa => {
            format!("{} · Microsoft", session.username)
        }
        Some(session) => format!("{} · sin conexión", session.username),
        None if state.activity == Activity::Restoring => "Comprobando sesión…".to_owned(),
        None => "sin cuenta".to_owned(),
    };
    let can_switch = state.activity == Activity::Idle;
    let account_button = button(text(account_label).size(14))
        .on_press_maybe(can_switch.then_some(Message::ToggleAccount))
        .padding([8, 12])
        .style(styles::text_button);
    let folder_button = button(text("Abrir carpeta").size(14))
        .on_press(Message::OpenFolder)
        .padding([8, 12])
        .style(styles::text_button);

    container(row![
        account_button,
        Space::new().width(Fill),
        folder_button
    ])
    .padding([16, 24])
    .width(Fill)
    .into()
}
