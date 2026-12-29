use std::time::Instant;

use iced::font::Weight;
use iced::widget::{
    Canvas, Space, button, column, container, mouse_area, row, stack, text, text_input,
};
use iced::{Background, Center, Element, Fill, Length, Padding, Theme};

use crate::app::{Activity, Launcher, Message};
use crate::icons::{self, ControlKind, Glyph};
use crate::motion::{enter_t, progress as progress_value, t};
use crate::primary::{PrimarySurface, ProgressStrip, SurfaceMode};
use crate::scene::DuskScene;
use crate::styles;
use crate::worker::WorkerPhase;

/// Fixed size of the hero action; every state shares it so nothing jumps.
pub const PRIMARY_WIDTH: f32 = 304.0;
pub const PRIMARY_HEIGHT: f32 = 64.0;

const TITLE_BAR_HEIGHT: f32 = 48.0;
const FOOTER_HEIGHT: f32 = 64.0;
const CONTENT_MAX_WIDTH: f32 = 560.0;
const PANEL_WIDTH: f32 = 424.0;

/// Renders the whole launcher window: dusk scene, custom title bar, hero
/// action (or account panel) and footer.
pub fn view(state: &Launcher) -> Element<'_, Message> {
    let now = Instant::now();
    let appear = t(&state.motion.enter, now);
    let chrome = (appear * 1.5).clamp(0.0, 1.0);
    let hero = ((appear - 0.12) / 0.88).clamp(0.0, 1.0);
    let hover = t(&state.motion.hover, now);
    let press = t(&state.motion.press, now);
    let install = progress_value(&state.motion.progress, now) / 100.0;
    let calm = t(&state.motion.calm, now);
    let panel = enter_t(&state.motion.panel, now);

    let center: Element<'_, Message> = if state.account_panel {
        account_panel(state, panel)
    } else {
        risen(
            play_column(state, hero, hover, press, install, calm),
            (1.0 - hero) * 8.0,
        )
    };

    let foreground = column![
        title_bar(state, chrome),
        container(center)
            .width(Fill)
            .height(Fill)
            .align_x(Center)
            .align_y(Center)
            .padding([0, 24]),
        footer(state, chrome),
    ];

    stack![
        Canvas::new(DuskScene { appear }).width(Fill).height(Fill),
        foreground,
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn risen(element: Element<'_, Message>, rise: f32) -> Element<'_, Message> {
    if rise <= 0.01 {
        return element;
    }
    container(element)
        .padding(Padding {
            top: rise * 2.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .into()
}

// ── Title bar ────────────────────────────────────────────────────────────────

fn title_bar(state: &Launcher, fade: f32) -> Element<'_, Message> {
    let brand = row![
        icons::BrandMark::element(fade),
        text("Launcraft")
            .size(14)
            .font(styles::sans(Weight::Semibold))
            .color(styles::fade(styles::TEXT, fade)),
    ]
    .spacing(9)
    .align_y(Center);

    let drag =
        mouse_area(container(Space::new()).width(Fill).height(Fill)).on_press(Message::DragWindow);

    let maximize_kind = if state.window.maximized {
        ControlKind::Restore
    } else {
        ControlKind::Maximize
    };
    let controls = row![
        icons::WindowControl::element(ControlKind::Minimize, Message::MinimizeWindow),
        icons::WindowControl::element(maximize_kind, Message::ToggleMaximizeWindow),
        icons::WindowControl::element(ControlKind::Close, Message::CloseWindow),
    ]
    .spacing(4)
    .align_y(Center);

    container(row![brand, drag, controls].align_y(Center))
        .width(Fill)
        .height(Length::Fixed(TITLE_BAR_HEIGHT))
        .padding([0, 14])
        .into()
}

// ── Footer ───────────────────────────────────────────────────────────────────

fn footer(state: &Launcher, fade: f32) -> Element<'_, Message> {
    let can_switch = state.activity == Activity::Idle;
    let (dot, label) = match &state.account {
        Some(session) if session.user_type == launcraft_core::UserType::Msa => {
            (styles::ACCENT, format!("{} · Microsoft", session.username))
        }
        Some(session) => (
            styles::TEXT_SECONDARY,
            format!("{} · sin conexión", session.username),
        ),
        None if state.activity == Activity::Restoring => {
            (styles::TEXT_DIM, "Comprobando sesión…".to_owned())
        }
        None => (styles::TEXT_DIM, "sin cuenta".to_owned()),
    };
    let account_button = button(
        row![
            icons::status_dot(styles::fade(dot, fade), 7.0),
            text(label)
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::fade(styles::TEXT_SECONDARY, fade)),
        ]
        .spacing(9)
        .align_y(Center),
    )
    .on_press_maybe(can_switch.then_some(Message::ToggleAccount))
    .padding([8, 12])
    .style(styles::chip_button(fade));

    let version = text(concat!("v", env!("CARGO_PKG_VERSION")))
        .size(11)
        .font(styles::mono(Weight::Medium))
        .color(styles::fade(styles::TEXT_DIM, fade));

    let folder_button = button(
        row![
            icons::glyph(
                Glyph::Folder,
                styles::fade(styles::TEXT_SECONDARY, fade),
                16.0
            ),
            text("Abrir carpeta")
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::fade(styles::TEXT_SECONDARY, fade)),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .on_press(Message::OpenFolder)
    .padding([8, 12])
    .style(styles::ghost_button(fade));

    container(
        row![
            account_button,
            Space::new().width(Fill),
            version,
            Space::new().width(10),
            folder_button
        ]
        .align_y(Center),
    )
    .width(Fill)
    .height(Length::Fixed(FOOTER_HEIGHT))
    .padding([0, 14])
    .align_y(Center)
    .into()
}

// ── Hero action ──────────────────────────────────────────────────────────────

fn surface_mode(state: &Launcher) -> SurfaceMode {
    if state.activity == Activity::Restoring {
        return SurfaceMode::Restoring;
    }
    if state.activity == Activity::Busy {
        return match &state.snapshot.phase {
            WorkerPhase::Installing { .. } => SurfaceMode::Installing,
            WorkerPhase::Running { .. } => SurfaceMode::Running,
            _ => SurfaceMode::Working,
        };
    }
    SurfaceMode::Ready
}

fn hero_button(
    state: &Launcher,
    mode: SurfaceMode,
    hover: f32,
    press: f32,
    install: f32,
    calm: f32,
    fade: f32,
) -> Element<'_, Message> {
    let enabled = state.primary_enabled();
    let nudge = if enabled { press * 1.4 } else { 0.0 };
    let label = container(
        text(primary_label(state))
            .size(18)
            .font(styles::sans(Weight::Semibold))
            .color(styles::fade(PrimarySurface::label_color(mode, calm), fade)),
    )
    .width(Fill)
    .height(Fill)
    .align_x(Center)
    .align_y(Center)
    .padding(Padding {
        top: nudge,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    });

    let plate = container(stack![
        PrimarySurface::element(mode, hover, press, install, calm, fade),
        label,
    ])
    .width(Length::Fixed(PRIMARY_WIDTH))
    .height(Length::Fixed(PRIMARY_HEIGHT))
    .padding(0);

    mouse_area(plate)
        .on_enter(Message::HoverPrimary(true))
        .on_exit(Message::HoverPrimary(false))
        .on_press(Message::PrimaryPress)
        .on_release(Message::Primary)
        .into()
}

fn play_column<'a>(
    state: &'a Launcher,
    fade: f32,
    hover: f32,
    press: f32,
    install: f32,
    calm: f32,
) -> Element<'a, Message> {
    let mode = surface_mode(state);
    let busy = state.activity == Activity::Busy;
    let mut items: Vec<Element<'a, Message>> =
        vec![hero_button(state, mode, hover, press, install, calm, fade)];

    if busy && matches!(state.snapshot.phase, WorkerPhase::Installing { .. }) {
        items.push(ProgressStrip::element(install, fade));
    }

    if let Some(status) = status_stack(state, fade) {
        items.push(status);
    }

    if busy
        && matches!(
            state.snapshot.phase,
            WorkerPhase::Installing { .. } | WorkerPhase::Syncing | WorkerPhase::Authenticating
        )
    {
        items.push(
            button(
                text("Cancelar")
                    .size(13)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::fade(styles::TEXT_SECONDARY, fade)),
            )
            .on_press(Message::Cancel)
            .padding([6, 12])
            .style(styles::ghost_button(fade))
            .into(),
        );
    }

    column(items).spacing(16).align_x(Center).into()
}

fn status_stack<'a>(state: &'a Launcher, fade: f32) -> Option<Element<'a, Message>> {
    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    if let Some(error) = &state.error {
        lines.push(
            text(error)
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::fade(styles::DANGER, fade))
                .align_x(Center)
                .width(Fill)
                .into(),
        );
    }
    if let Some(notice) = &state.notice {
        lines.push(
            text(notice)
                .size(13)
                .font(styles::sans(Weight::Normal))
                .color(styles::fade(styles::TEXT_SECONDARY, fade))
                .align_x(Center)
                .width(Fill)
                .into(),
        );
    }
    if state.error.is_none() {
        let context = context_line(state);
        if !context.is_empty() {
            lines.push(
                text(context)
                    .size(13)
                    .font(styles::sans(Weight::Normal))
                    .color(styles::fade(styles::TEXT_SECONDARY, fade))
                    .align_x(Center)
                    .width(Fill)
                    .into(),
            );
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(
        container(column(lines).spacing(8).align_x(Center).width(Fill))
            .max_width(CONTENT_MAX_WIDTH)
            .into(),
    )
}

fn context_line(state: &Launcher) -> String {
    if state.activity == Activity::Busy {
        return match &state.snapshot.phase {
            WorkerPhase::Installing { .. } => {
                "Minecraft 1.21.1 · Fabric 0.20.1 · Java 21".to_owned()
            }
            WorkerPhase::Syncing => "Comparando con el modpack publicado".to_owned(),
            WorkerPhase::Authenticating => "Terminá el inicio de sesión en el navegador".to_owned(),
            WorkerPhase::Launching => "Preparando Java y las librerías".to_owned(),
            WorkerPhase::Running { .. } => "Minecraft está en ejecución".to_owned(),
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
        "Minecraft 1.21.1 · Fabric 0.20.1 sin instalar".to_owned()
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

// ── Account panel ────────────────────────────────────────────────────────────

fn account_panel(state: &Launcher, enter: f32) -> Element<'_, Message> {
    let fade = enter;
    let mut items: Vec<Element<'_, Message>> = vec![
        text("Cuenta")
            .size(20)
            .font(styles::sans(Weight::Semibold))
            .color(styles::fade(styles::TEXT, fade))
            .into(),
        text("Elegí cómo entrar a Minecraft")
            .size(13)
            .font(styles::sans(Weight::Normal))
            .color(styles::fade(styles::TEXT_SECONDARY, fade))
            .into(),
        microsoft_sign_in(fade),
    ];
    if state.microsoft_client_id.is_none() {
        items.push(
            text("Requiere un client ID de Microsoft aprobado (prefs.toml o LAUNCRAFT_MICROSOFT_CLIENT_ID)")
                .size(12)
                .font(styles::sans(Weight::Normal))
                .color(styles::fade(styles::TEXT_DIM, fade))
                .into(),
        );
    }
    if let Some(error) = &state.error {
        items.push(
            text(error)
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::fade(styles::DANGER, fade))
                .into(),
        );
    }
    items.push(divider(fade));
    items.push(offline_section(state, fade));
    items.push(
        row![back_button(fade), Space::new().width(Fill)]
            .align_y(Center)
            .into(),
    );

    let panel = container(column(items).spacing(14).width(Fill))
        .width(Length::Fixed(PANEL_WIDTH))
        .padding(24)
        .style(styles::panel(fade));

    risen(panel.into(), (1.0 - enter) * 10.0)
}

fn microsoft_sign_in(fade: f32) -> Element<'static, Message> {
    button(
        container(
            row![
                icons::glyph(
                    Glyph::Microsoft,
                    styles::fade(styles::ON_ACCENT, fade),
                    16.0
                ),
                text("Entrar con Microsoft")
                    .size(15)
                    .font(styles::sans(Weight::Semibold))
                    .color(styles::fade(styles::ON_ACCENT, fade)),
            ]
            .spacing(10)
            .align_y(Center),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding([12, 16])
    .on_press(Message::MicrosoftLogin)
    .style(styles::accent_button(fade))
    .into()
}

fn divider(fade: f32) -> Element<'static, Message> {
    container(Space::new())
        .width(Fill)
        .height(Length::Fixed(1.0))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(styles::fade(styles::HAIRLINE, fade))),
            ..container::Style::default()
        })
        .into()
}

fn offline_section(state: &Launcher, fade: f32) -> Element<'_, Message> {
    let offline_input = text_input("Nombre sin conexión", &state.offline_name)
        .id(crate::app::offline_input_id())
        .on_input(Message::OfflineNameChanged)
        .on_submit(Message::OfflineLogin)
        .padding([10, 12])
        .size(14)
        .font(styles::sans(Weight::Normal))
        .style(styles::name_input(fade));
    let unlocked = state.prefs.offline_unlocked;
    let offline_button = button(
        text("Jugar sin conexión")
            .size(14)
            .font(styles::sans(Weight::Medium))
            .color(styles::fade(
                if unlocked {
                    styles::TEXT
                } else {
                    styles::TEXT_DIM
                },
                fade,
            )),
    )
    .on_press_maybe(unlocked.then_some(Message::OfflineLogin))
    .padding([10, 14])
    .style(styles::secondary_button(fade));
    let row = row![offline_input, offline_button]
        .spacing(8)
        .align_y(Center);
    if unlocked {
        return row.into();
    }
    column![
        row,
        text("Primero entrá con Microsoft una vez para habilitar el modo sin conexión")
            .size(12)
            .font(styles::sans(Weight::Normal))
            .color(styles::fade(styles::TEXT_DIM, fade)),
    ]
    .spacing(10)
    .into()
}

fn back_button(fade: f32) -> Element<'static, Message> {
    button(
        row![
            icons::glyph(
                Glyph::ArrowLeft,
                styles::fade(styles::TEXT_SECONDARY, fade),
                14.0
            ),
            text("Volver")
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::fade(styles::TEXT_SECONDARY, fade)),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .on_press(Message::Back)
    .padding([6, 10])
    .style(styles::ghost_button(fade))
    .into()
}
