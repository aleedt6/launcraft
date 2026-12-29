//! Rendering of the multi-account profile side panel, the footer profile chip,
//! the account dropdown, confirmation dialogs and toasts.

use std::time::Instant;

use iced::border::Radius;
use iced::font::Weight;
use iced::widget::{
    Space, Stack, button, column, container, image, mouse_area, row, scrollable, stack, text,
    text_input,
};
use iced::{
    Alignment, Background, Border, Center, Color, ContentFit, Element, Fill, Length, Padding,
    Shadow, Theme, Vector, mouse,
};
use launcraft_core::{Account, AuthState, CapeInfo, SkinModel};

use crate::app::{Activity, Launcher, Message};
use crate::avatar::{self, Avatar};
use crate::icons::{self, Glyph};
use crate::motion::{mix, t};
use crate::profile::{ConfirmAction, MenuChoice, PendingSkin, ProfileView, Toast, ToastKind};
use crate::skin3d::ViewerPose;
use crate::styles;

const SIDE: f32 = 20.0;
const VIEWER_W: f32 = 216.0;
const VIEWER_H: f32 = 251.0;

// ── Footer chip ──────────────────────────────────────────────────────────────

/// Interactive profile chip shown in the bottom-left corner of the main screen.
#[expect(
    clippy::too_many_lines,
    reason = "the footer chip keeps avatar, labels and hover state together"
)]
pub(crate) fn footer_chip(state: &Launcher, fade: f32, now: Instant) -> Element<'_, Message> {
    let hover = t(&state.motion.chip, now);
    let selected_account = state.accounts.selected_account();
    let restoring = state.activity == Activity::Restoring
        || selected_account.is_some_and(|account| state.restoring.contains(&account.id));

    let (face_pixels, name, detail, dot_color, dim) = match selected_account {
        Some(account) => {
            let skin = state.skins.get(&account.id);
            let head = avatar::face_of(skin, account.skin_model);
            let needs_login = account.is_microsoft() && account.auth == AuthState::NeedsLogin;
            let (detail, dot) = if restoring {
                ("Comprobando sesión…".to_owned(), styles::TEXT_SECONDARY)
            } else if needs_login {
                ("Volver a iniciar sesión".to_owned(), styles::DANGER)
            } else if account.is_microsoft() {
                (account.kind.label().to_owned(), styles::ACCENT)
            } else {
                (account.kind.label().to_owned(), styles::TEXT_SECONDARY)
            };
            (
                head,
                account.username.clone(),
                detail,
                dot,
                if needs_login || restoring { 0.55 } else { 1.0 },
            )
        }
        None if restoring => (
            avatar::face_of(None, SkinModel::Classic),
            "Comprobando sesión…".to_owned(),
            String::new(),
            styles::TEXT_SECONDARY,
            0.55,
        ),
        None => (
            avatar::face_of(None, SkinModel::Classic),
            "sin cuenta".to_owned(),
            if state.accounts.accounts.is_empty() {
                String::new()
            } else {
                "Elegí una cuenta".to_owned()
            },
            styles::TEXT_DIM,
            0.5,
        ),
    };

    let background = mix(Color::TRANSPARENT, styles::rgba(255, 255, 255, 0x0E), hover);
    let name_color = mix(styles::TEXT_SECONDARY, styles::TEXT, hover);
    let mut labels = column![
        text(name)
            .size(13)
            .font(styles::sans(Weight::Medium))
            .color(styles::fade(name_color, fade)),
    ]
    .spacing(1);
    if !detail.is_empty() {
        labels = labels.push(
            row![
                icons::status_dot(styles::fade(dot_color, fade), 6.0),
                text(detail)
                    .size(11)
                    .font(styles::sans(Weight::Normal))
                    .color(styles::fade(styles::TEXT_SECONDARY, fade)),
            ]
            .spacing(6)
            .align_y(Center),
        );
    }
    let lift = if state.activity == Activity::Busy {
        0.0
    } else {
        hover
    };
    let chip = container(
        row![
            Avatar::element(face_pixels, 30.0, lift, dim),
            labels,
            Space::new().width(2),
            icons::glyph(
                Glyph::ChevronRight,
                styles::fade(mix(styles::TEXT_DIM, styles::TEXT_SECONDARY, hover), fade),
                12.0,
            ),
        ]
        .spacing(9)
        .align_y(Center),
    )
    .padding([5, 10])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(styles::fade(background, fade))),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: Radius::from(styles::RADIUS_MD),
        },
        ..container::Style::default()
    });

    mouse_area(chip)
        .on_enter(Message::HoverProfileChip(true))
        .on_exit(Message::HoverProfileChip(false))
        .on_press(Message::OpenProfile)
        .interaction(mouse::Interaction::Pointer)
        .into()
}

// ── Panel layer ──────────────────────────────────────────────────────────────

/// Scrim + sliding side panel, rendered above the main screen when open.
pub(crate) fn profile_layer(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let progress = t(&state.motion.sheet, now);
    let shift = (1.0 - progress) * 40.0;
    let scrim_alpha = 0.55 * progress;
    let scrim = mouse_area(container(Space::new()).width(Fill).height(Fill).style(
        move |_theme: &Theme| container::Style {
            background: Some(Background::Color(Color {
                a: scrim_alpha,
                ..styles::rgba(0x04, 0x06, 0x07, 0xFF)
            })),
            ..container::Style::default()
        },
    ))
    .on_press(Message::CloseProfile);
    let panel = container(panel_inner(state, now))
        .width(Length::Fixed(styles::PANEL_WIDTH))
        .height(Fill)
        .style(styles::profile_panel);
    row![Space::new().width(Length::Fixed(shift)), panel, scrim]
        .width(Fill)
        .height(Fill)
        .into()
}

fn panel_inner(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let base: Element<'_, Message> = match state.profile.view {
        ProfileView::Main => main_view(state, now),
        ProfileView::AddAccount => add_account_view(state, now),
        ProfileView::AddOffline => add_offline_view(state, now),
        ProfileView::Accounts => accounts_view(state, now),
        ProfileView::SkinChange => skin_view(state, now),
        ProfileView::Capes => capes_view(state, now),
        ProfileView::Rename => rename_view(state, now),
    };
    let mut layers: Vec<Element<'_, Message>> = vec![base];
    if state.profile.dropdown_open || t(&state.motion.dropdown, now) > 0.001 {
        layers.push(dropdown_layer(state, now));
    }
    if state.profile.confirm.is_some() {
        layers.push(confirm_layer(state));
    }
    Stack::with_children(layers).width(Fill).height(Fill).into()
}

fn framed<'a>(header: Element<'a, Message>, body: Element<'a, Message>) -> Element<'a, Message> {
    column![
        container(header).padding(Padding {
            top: 16.0,
            right: 14.0,
            bottom: 10.0,
            left: SIDE,
        }),
        body,
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn scrolled(content: Element<'_, Message>) -> Element<'_, Message> {
    scrollable(container(content).width(Fill).padding(Padding {
        top: 4.0,
        right: SIDE,
        bottom: 18.0,
        left: SIDE,
    }))
    .width(Fill)
    .height(Fill)
    .style(styles::scroll_area)
    .into()
}

fn header(title: &str, now: Instant, back: bool) -> Element<'_, Message> {
    let leading: Element<'_, Message> = if back {
        button(icons::glyph(Glyph::ArrowLeft, styles::TEXT_SECONDARY, 16.0))
            .on_press(Message::ProfileBack)
            .padding(6)
            .style(styles::icon_button(1.0))
            .into()
    } else {
        Space::new().width(0).into()
    };
    let close = button(icons::glyph(Glyph::Close, styles::TEXT_SECONDARY, 15.0))
        .on_press(Message::CloseProfile)
        .padding(6)
        .style(styles::icon_button(1.0));
    let title_size = if back { 16.0 } else { 19.0 };
    let _ = now;
    row![
        leading,
        text(title)
            .size(title_size)
            .font(styles::sans(Weight::Semibold))
            .color(styles::TEXT),
        Space::new().width(Fill),
        close,
    ]
    .spacing(8)
    .align_y(Center)
    .into()
}

// ── Main view ────────────────────────────────────────────────────────────────

#[expect(
    clippy::too_many_lines,
    reason = "the main panel view composes selector, viewer, poses and actions in one column"
)]
fn main_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let selected = state.accounts.selected_account();
    let mut items: Vec<Element<'_, Message>> = Vec::new();

    // Account selector.
    match selected {
        Some(account) => items.push(selector(state, account, now)),
        None => items.push(
            button(
                container(
                    row![
                        icons::glyph(Glyph::Plus, styles::TEXT_SECONDARY, 15.0),
                        text("Añadir cuenta")
                            .size(13.5)
                            .font(styles::sans(Weight::Medium))
                            .color(styles::TEXT_SECONDARY),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .center_x(Fill),
            )
            .width(Fill)
            .padding([13, 14])
            .on_press(Message::ProfileView(ProfileView::AddAccount))
            .style(styles::selector_button(1.0))
            .into(),
        ),
    }

    // Character viewer.
    items.push(viewer(state, now));

    // Pose selector and second layer toggle.
    let poses = ViewerPose::ALL
        .into_iter()
        .map(|pose| -> Element<'_, Message> {
            let active = state.profile.pose == pose;
            button(
                text(pose.label())
                    .size(11.5)
                    .font(styles::sans(if active {
                        Weight::Medium
                    } else {
                        Weight::Normal
                    }))
                    .color(if active {
                        styles::ACCENT
                    } else {
                        styles::TEXT_SECONDARY
                    }),
            )
            .on_press(Message::ViewerPose(pose))
            .padding([5, 8])
            .style(styles::segment_button(1.0, active))
            .into()
        });
    items.push(
        container(row(poses).spacing(4).align_y(Center))
            .width(Fill)
            .align_x(Center)
            .into(),
    );

    let (subject, _, _) = state.viewer_subject();
    let has_overlay = subject.has_hat_layer();
    let overlay_active = state.profile.viewer.overlay && has_overlay;
    let overlay_button = button(
        row![
            icons::glyph(
                if overlay_active {
                    Glyph::Check
                } else {
                    Glyph::Plus
                },
                if overlay_active {
                    styles::ACCENT
                } else {
                    styles::TEXT_DIM
                },
                13.0,
            ),
            text(if has_overlay {
                "Segunda capa"
            } else {
                "Sin segunda capa"
            })
            .size(11.5)
            .font(styles::sans(Weight::Medium))
            .color(if overlay_active {
                styles::ACCENT
            } else {
                styles::TEXT_SECONDARY
            }),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .on_press_maybe(has_overlay.then_some(Message::ViewerOverlay(!state.profile.viewer.overlay)))
    .padding([5, 9])
    .style(styles::segment_button(1.0, overlay_active));
    items.push(
        container(row![overlay_button].align_y(Center))
            .width(Fill)
            .align_x(Center)
            .into(),
    );

    // Skin and cape actions.
    let mut actions: Vec<Element<'_, Message>> = vec![
        button(
            row![
                icons::glyph(Glyph::Image, styles::TEXT_SECONDARY, 14.0),
                text("Cambiar skin")
                    .size(12.5)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::TEXT),
            ]
            .spacing(7)
            .align_y(Center),
        )
        .on_press_maybe(
            (selected.is_some() && state.activity == Activity::Idle)
                .then_some(Message::ProfileView(ProfileView::SkinChange)),
        )
        .padding([8, 12])
        .style(styles::secondary_button(1.0))
        .into(),
    ];
    let has_capes = selected
        .and_then(|account| state.textures.get(&account.id))
        .is_some_and(|textures| !textures.capes.is_empty());
    if has_capes {
        actions.push(
            button(
                text("Capas")
                    .size(12.5)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::TEXT),
            )
            .on_press(Message::ProfileView(ProfileView::Capes))
            .padding([8, 12])
            .style(styles::secondary_button(1.0))
            .into(),
        );
    }
    items.push(row(actions).spacing(8).align_y(Center).into());

    // Session notices.
    if let Some(account) = selected {
        let restoring = state.restoring.contains(&account.id);
        if account.is_microsoft() && account.auth == AuthState::NeedsLogin && !restoring {
            items.push(
                button(
                    container(
                        text("Volver a iniciar sesión")
                            .size(13.5)
                            .font(styles::sans(Weight::Semibold))
                            .color(styles::ON_ACCENT),
                    )
                    .center_x(Fill),
                )
                .width(Fill)
                .padding([10, 14])
                .on_press(Message::AccountMenuChoice(
                    account.id.clone(),
                    MenuChoice::Reauth,
                ))
                .style(styles::accent_button(1.0))
                .into(),
            );
        } else if account.is_microsoft() && restoring {
            items.push(note("Comprobando la sesión de Microsoft…"));
        }
    }

    items.push(hairline());

    items.push(
        button(
            container(
                row![
                    text("Administrar cuentas")
                        .size(13)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT_SECONDARY),
                    Space::new().width(Fill),
                    icons::glyph(Glyph::ChevronRight, styles::TEXT_DIM, 13.0),
                ]
                .align_y(Center),
            )
            .width(Fill),
        )
        .width(Fill)
        .padding([9, 10])
        .on_press(Message::ProfileView(ProfileView::Accounts))
        .style(styles::ghost_button(1.0))
        .into(),
    );
    items.push(
        button(
            container(
                row![
                    icons::glyph(Glyph::Plus, styles::TEXT_SECONDARY, 14.0),
                    text("Añadir cuenta")
                        .size(13)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT),
                ]
                .spacing(8)
                .align_y(Center),
            )
            .center_x(Fill),
        )
        .width(Fill)
        .padding([9, 12])
        .on_press(Message::ProfileView(ProfileView::AddAccount))
        .style(styles::secondary_button(1.0))
        .into(),
    );

    framed(
        header("Perfil", now, false),
        scrolled(column(items).spacing(10).width(Fill).into()),
    )
}

fn selector<'a>(state: &'a Launcher, account: &'a Account, _now: Instant) -> Element<'a, Message> {
    let skin = state.skins.get(&account.id);
    let face = avatar::face_of(skin, account.skin_model);
    let mut detail: Element<'a, Message> = text(
        if account.is_microsoft() && account.auth == AuthState::NeedsLogin {
            "Volver a iniciar sesión"
        } else {
            account.kind.label()
        },
    )
    .size(11)
    .font(styles::sans(Weight::Normal))
    .color(
        if account.is_microsoft() && account.auth == AuthState::NeedsLogin {
            styles::DANGER
        } else {
            styles::TEXT_SECONDARY
        },
    )
    .into();
    if account.is_microsoft() && state.restoring.contains(&account.id) {
        detail = text("Comprobando sesión…")
            .size(11)
            .font(styles::sans(Weight::Normal))
            .color(styles::TEXT_SECONDARY)
            .into();
    }
    let content = row![
        Avatar::element(
            face,
            34.0,
            0.0,
            if account.auth == AuthState::NeedsLogin {
                0.6
            } else {
                1.0
            }
        ),
        column![
            text(account.username.clone())
                .size(14)
                .font(styles::sans(Weight::Medium))
                .color(styles::TEXT),
            detail,
        ]
        .spacing(1),
        Space::new().width(Fill),
        icons::glyph(Glyph::ChevronDown, styles::TEXT_SECONDARY, 14.0),
    ]
    .spacing(11)
    .align_y(Center);
    button(content)
        .width(Fill)
        .padding([8, 12])
        .on_press(Message::ToggleDropdown)
        .style(styles::selector_button(1.0))
        .into()
}

/// 3D character viewer with drag, zoom, double-click reset and PNG drop target.
fn viewer(state: &Launcher, _now: Instant) -> Element<'_, Message> {
    let handle = state
        .profile
        .viewer
        .frame
        .clone()
        .unwrap_or_else(|| image::Handle::from_rgba(2, 2, vec![0; 16]));
    let picture = image(handle)
        .width(Length::Fixed(VIEWER_W))
        .height(Length::Fixed(VIEWER_H))
        .content_fit(ContentFit::Contain);
    let area = container(picture)
        .width(Fill)
        .height(Length::Fixed(VIEWER_H + 4.0))
        .align_x(Center)
        .align_y(Center);
    let interactive = mouse_area(area)
        .on_press(Message::ViewerPress)
        .on_release(Message::ViewerRelease)
        .on_exit(Message::ViewerRelease)
        .on_move(Message::ViewerMoved)
        .on_scroll(|delta| {
            let amount = match delta {
                mouse::ScrollDelta::Lines { y, .. } => y,
                mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
            };
            Message::ViewerScroll(amount)
        })
        .on_double_click(Message::ViewerDoubleClick)
        .interaction(if state.profile.viewer.dragging {
            mouse::Interaction::Grabbing
        } else {
            mouse::Interaction::Grab
        });
    if state.profile.activity.drop_hover
        || (state.profile.view == ProfileView::SkinChange && state.profile.pending.is_some())
    {
        let hint: Element<'_, Message> = if state.profile.activity.drop_hover {
            container(
                text("Soltá el PNG para usarlo como skin")
                    .size(12.5)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::ACCENT),
            )
            .padding([6, 12])
            .style(|_theme: &Theme| container::Style {
                background: Some(Background::Color(styles::rgba(0x0B, 0x10, 0x0C, 0xE6))),
                border: Border {
                    color: styles::rgba(0x83, 0xCE, 0x72, 0xAA),
                    width: 1.0,
                    radius: Radius::from(styles::RADIUS_MD),
                },
                ..container::Style::default()
            })
            .into()
        } else {
            Space::new().into()
        };
        let highlight = container(Space::new())
            .width(Fill)
            .height(Length::Fixed(VIEWER_H))
            .style(move |_theme: &Theme| container::Style {
                border: Border {
                    color: if state.profile.activity.drop_hover {
                        styles::rgba(0x83, 0xCE, 0x72, 0x88)
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.0,
                    radius: Radius::from(styles::RADIUS_XL),
                },
                ..container::Style::default()
            });
        stack![
            interactive,
            highlight,
            container(hint)
                .width(Fill)
                .height(Length::Fixed(VIEWER_H))
                .align_x(Center)
                .align_y(iced::Bottom)
                .padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 10.0,
                    left: 0.0,
                }),
        ]
        .width(Fill)
        .height(Length::Fixed(VIEWER_H + 4.0))
        .into()
    } else {
        interactive.into()
    }
}

// ── Account dropdown overlay ─────────────────────────────────────────────────

#[expect(
    clippy::too_many_lines,
    reason = "the account dropdown renders its rows and overlay together"
)]
fn dropdown_layer(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let progress = t(&state.motion.dropdown, now);
    let rise = (1.0 - progress) * 8.0;
    let scrim = mouse_area(container(Space::new()).width(Fill).height(Fill).style(
        |_theme: &Theme| container::Style {
            background: Some(Background::Color(styles::rgba(0x05, 0x07, 0x08, 0x66))),
            ..container::Style::default()
        },
    ))
    .on_press(Message::CloseDropdown);

    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    let selected_id = state.accounts.selected.clone();
    for account in state.accounts.by_recent() {
        let is_selected = selected_id.as_deref() == Some(account.id.as_str());
        let face = avatar::face_of(state.skins.get(&account.id), account.skin_model);
        let mut sub = account.kind.label().to_owned();
        let mut sub_color = styles::TEXT_SECONDARY;
        if account.is_microsoft() && state.restoring.contains(&account.id) {
            "Comprobando sesión…".clone_into(&mut sub);
        } else if account.is_microsoft() && account.auth == AuthState::NeedsLogin {
            "Volver a iniciar sesión".clone_into(&mut sub);
            sub_color = styles::DANGER;
        }
        let mut line = row![
            Avatar::element(
                face,
                28.0,
                0.0,
                if account.auth == AuthState::NeedsLogin {
                    0.6
                } else {
                    1.0
                }
            ),
            column![
                text(account.username.clone())
                    .size(13.5)
                    .font(styles::sans(Weight::Medium))
                    .color(if is_selected {
                        styles::TEXT
                    } else {
                        styles::TEXT_SECONDARY
                    }),
                text(sub)
                    .size(11)
                    .font(styles::sans(Weight::Normal))
                    .color(sub_color),
            ]
            .spacing(1),
            Space::new().width(Fill),
        ]
        .spacing(10)
        .align_y(Center);
        if is_selected {
            line = line.push(icons::glyph(Glyph::Check, styles::ACCENT, 15.0));
        }
        rows.push(
            button(container(line).width(Fill))
                .width(Fill)
                .padding([7, 8])
                .on_press(Message::SelectAccount(account.id.clone()))
                .style(menu_row_style(is_selected))
                .into(),
        );
    }
    rows.push(hairline());
    rows.push(
        button(
            container(
                row![
                    icons::glyph(Glyph::Plus, styles::TEXT_SECONDARY, 14.0),
                    text("Añadir cuenta")
                        .size(13)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT),
                ]
                .spacing(8)
                .align_y(Center),
            )
            .width(Fill),
        )
        .width(Fill)
        .padding([8, 8])
        .on_press(Message::ProfileView(ProfileView::AddAccount))
        .style(styles::menu_item(1.0, false))
        .into(),
    );

    let menu = container(column(rows).spacing(2).width(Fill))
        .padding(6)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(styles::rgba(0x12, 0x14, 0x16, 0xFA))),
            border: Border {
                color: styles::HAIRLINE_STRONG,
                width: 1.0,
                radius: Radius::from(styles::RADIUS_LG),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.5),
                offset: Vector::new(0.0, 14.0),
                blur_radius: 34.0,
            },
            ..container::Style::default()
        });
    let positioned = container(menu)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(iced::Top)
        .padding(Padding {
            top: 104.0 + rise,
            right: SIDE,
            bottom: 0.0,
            left: SIDE,
        });
    Stack::with_children(vec![scrim.into(), positioned.into()])
        .width(Fill)
        .height(Fill)
        .into()
}

fn menu_row_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, border) = match status {
            button::Status::Active => {
                if selected {
                    (
                        styles::rgba(0x83, 0xCE, 0x72, 0x1A),
                        styles::rgba(0x83, 0xCE, 0x72, 0x44),
                    )
                } else {
                    (Color::TRANSPARENT, Color::TRANSPARENT)
                }
            }
            button::Status::Hovered => (styles::rgba(255, 255, 255, 0x0E), Color::TRANSPARENT),
            button::Status::Pressed => (styles::rgba(255, 255, 255, 0x18), Color::TRANSPARENT),
            button::Status::Disabled => (Color::TRANSPARENT, Color::TRANSPARENT),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: styles::TEXT,
            border: Border {
                color: border,
                width: 1.0,
                radius: Radius::from(styles::RADIUS_MD),
            },
            ..button::Style::default()
        }
    }
}

// ── Add account views ────────────────────────────────────────────────────────

fn add_account_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let mut items: Vec<Element<'_, Message>> = Vec::new();
    if state.profile.activity.auth_busy {
        items.push(note("Esperando el inicio de sesión en el navegador…"));
        items.push(body_text("Terminá el inicio de sesión con la cuenta de Microsoft que quieras añadir. Se abrió una pestaña en tu navegador."));
        items.push(
            button(
                container(
                    text("Cancelar")
                        .size(13.5)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT_SECONDARY),
                )
                .center_x(Fill),
            )
            .width(Fill)
            .padding([9, 12])
            .on_press(Message::CancelAuth)
            .style(styles::ghost_button(1.0))
            .into(),
        );
    } else {
        let microsoft = button(
            container(
                row![
                    icons::glyph(Glyph::Microsoft, styles::TEXT, 18.0),
                    column![
                        text("Iniciar sesión con Microsoft")
                            .size(14)
                            .font(styles::sans(Weight::Medium))
                            .color(styles::TEXT),
                        text("Se abre el navegador para elegir la cuenta")
                            .size(12)
                            .font(styles::sans(Weight::Normal))
                            .color(styles::TEXT_SECONDARY),
                    ]
                    .spacing(2)
                    .width(Fill),
                    icons::glyph(Glyph::ChevronRight, styles::TEXT_DIM, 14.0),
                ]
                .spacing(12)
                .align_y(Center),
            )
            .width(Fill),
        )
        .width(Fill)
        .padding([13, 14])
        .on_press(Message::AddMicrosoft)
        .style(styles::option_row(1.0));
        items.push(microsoft.into());

        let unlocked = state.prefs.offline_unlocked;
        let offline = button(
            container(
                row![
                    icons::glyph(Glyph::Plus, styles::TEXT_SECONDARY, 18.0),
                    column![
                        text("Crear perfil sin conexión")
                            .size(14)
                            .font(styles::sans(Weight::Medium))
                            .color(if unlocked {
                                styles::TEXT
                            } else {
                                styles::TEXT_DIM
                            }),
                        text(if unlocked {
                            "Nombre local y skin opcional"
                        } else {
                            "Requiere iniciar sesión con Microsoft una vez"
                        })
                        .size(12)
                        .font(styles::sans(Weight::Normal))
                        .color(styles::TEXT_SECONDARY),
                    ]
                    .spacing(2)
                    .width(Fill),
                    icons::glyph(Glyph::ChevronRight, styles::TEXT_DIM, 14.0),
                ]
                .spacing(12)
                .align_y(Center),
            )
            .width(Fill),
        )
        .width(Fill)
        .padding([13, 14])
        .on_press_maybe(unlocked.then_some(Message::ProfileView(ProfileView::AddOffline)))
        .style(styles::option_row(1.0));
        items.push(offline.into());
    }
    if let Some(error) = &state.profile.error {
        items.push(error_text(error));
    }
    let _ = now;
    framed(
        header("Añadir cuenta", now, true),
        scrolled(column(items).spacing(12).width(Fill).into()),
    )
}

fn add_offline_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let input_id = iced::widget::Id::new("add-offline-name");
    let name_input = text_input("Nombre sin conexión", &state.profile.add_name)
        .id(input_id)
        .on_input(Message::AddOfflineNameChanged)
        .on_submit(Message::AddOfflineCreate)
        .padding([10, 12])
        .size(14)
        .font(styles::sans(Weight::Normal))
        .style(styles::name_input(1.0));
    let model_row = model_toggle(state.profile.add_model);
    let mut skin_row: Vec<Element<'_, Message>> = vec![
        button(
            row![
                icons::glyph(Glyph::Image, styles::TEXT_SECONDARY, 14.0),
                text("Elegir skin PNG")
                    .size(12.5)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::TEXT),
            ]
            .spacing(7)
            .align_y(Center),
        )
        .on_press(Message::AddOfflinePickSkin)
        .padding([8, 12])
        .style(styles::secondary_button(1.0))
        .into(),
    ];
    if let Some((_, _, name)) = &state.profile.add_skin {
        skin_row.push(
            button(
                text("Quitar")
                    .size(12)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::TEXT_SECONDARY),
            )
            .on_press(Message::AddOfflineClearSkin)
            .padding([8, 10])
            .style(styles::ghost_button(1.0))
            .into(),
        );
        skin_row.push(
            text(name.clone())
                .size(11.5)
                .font(styles::sans(Weight::Normal))
                .color(styles::TEXT_SECONDARY)
                .into(),
        );
    }
    let mut items: Vec<Element<'_, Message>> = vec![
        viewer(state, now),
        model_row,
        row(skin_row).spacing(8).align_y(Center).into(),
        text(
            "La skin queda guardada en este launcher; no se muestra a otros jugadores en el juego.",
        )
        .size(11.5)
        .font(styles::sans(Weight::Normal))
        .color(styles::TEXT_DIM)
        .into(),
        name_input.into(),
    ];
    if let Some(error) = &state.profile.add_error {
        items.push(error_text(error));
    }
    items.push(
        button(
            container(
                text("Crear perfil")
                    .size(14)
                    .font(styles::sans(Weight::Semibold))
                    .color(styles::ON_ACCENT),
            )
            .center_x(Fill),
        )
        .width(Fill)
        .padding([11, 14])
        .on_press(Message::AddOfflineCreate)
        .style(styles::accent_button(1.0))
        .into(),
    );
    framed(
        header("Nuevo perfil", now, true),
        scrolled(column(items).spacing(12).width(Fill).into()),
    )
}

fn model_toggle(active: SkinModel) -> Element<'static, Message> {
    let mut segments: Vec<Element<'static, Message>> = Vec::new();
    for model in [SkinModel::Classic, SkinModel::Slim] {
        let selected = active == model;
        segments.push(
            button(
                container(
                    text(model.label())
                        .size(12.5)
                        .font(styles::sans(if selected {
                            Weight::Medium
                        } else {
                            Weight::Normal
                        }))
                        .color(if selected {
                            styles::ACCENT
                        } else {
                            styles::TEXT_SECONDARY
                        }),
                )
                .center_x(Fill),
            )
            .width(Fill)
            .padding([6, 8])
            .on_press(Message::SkinModelPicked(model))
            .style(styles::segment_button(1.0, selected))
            .into(),
        );
    }
    row![
        text("Modelo")
            .size(12)
            .font(styles::sans(Weight::Normal))
            .color(styles::TEXT_SECONDARY),
        Space::new().width(10),
        row(segments).spacing(4).width(Fill),
    ]
    .align_y(Center)
    .into()
}

// ── Skin change view ─────────────────────────────────────────────────────────

#[expect(
    clippy::too_many_lines,
    reason = "the skin editor keeps viewer, file chooser, model toggle and save actions together"
)]
fn skin_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let selected = state.accounts.selected_account();
    let pending = state.profile.pending.as_ref();
    let model = pending
        .map(|pending| pending.model)
        .or_else(|| selected.map(|account| account.skin_model))
        .unwrap_or_default();
    let mut items: Vec<Element<'_, Message>> = vec![viewer(state, now), model_toggle(model)];

    let mut file_row: Vec<Element<'_, Message>> = vec![
        button(
            row![
                icons::glyph(Glyph::Image, styles::TEXT_SECONDARY, 14.0),
                text("Elegir PNG")
                    .size(12.5)
                    .font(styles::sans(Weight::Medium))
                    .color(styles::TEXT),
            ]
            .spacing(7)
            .align_y(Center),
        )
        .on_press_maybe((!state.profile.activity.uploading).then_some(Message::ChooseSkinFile))
        .padding([8, 12])
        .style(styles::secondary_button(1.0))
        .into(),
    ];
    let source = match pending {
        Some(pending) if !pending.source_name.is_empty() => pending.source_name.clone(),
        Some(_) => "Skin actual".to_owned(),
        None => "Todavía no elegiste un archivo".to_owned(),
    };
    file_row.push(
        text(source)
            .size(11.5)
            .font(styles::sans(Weight::Normal))
            .color(styles::TEXT_SECONDARY)
            .into(),
    );
    items.push(row(file_row).spacing(8).align_y(Center).into());
    items.push(
        text("También podés arrastrar un PNG y soltarlo sobre el personaje.")
            .size(11.5)
            .font(styles::sans(Weight::Normal))
            .color(styles::TEXT_DIM)
            .into(),
    );

    let is_microsoft = selected.is_some_and(Account::is_microsoft);
    let has_session = selected.is_some_and(|account| state.sessions.contains_key(&account.id));
    items.push(
        text(if is_microsoft {
            "La skin se sube a tu cuenta de Minecraft al guardar."
        } else {
            "La skin se guarda solo en este launcher."
        })
        .size(11.5)
        .font(styles::sans(Weight::Normal))
        .color(styles::TEXT_DIM)
        .into(),
    );

    if is_microsoft && !has_session {
        items.push(error_text(
            "Volvé a iniciar sesión con esta cuenta para cambiar la skin.",
        ));
    }
    if let Some(error) = &state.profile.error {
        items.push(error_text(error));
    }

    let dirty = pending.is_some_and(PendingSkin::is_dirty);
    let can_save = dirty && !state.profile.activity.uploading && (!is_microsoft || has_session);
    let save_label = if state.profile.activity.uploading {
        "Guardando…"
    } else {
        "Guardar cambios"
    };
    let save = button(
        container(
            text(save_label)
                .size(13.5)
                .font(styles::sans(Weight::Semibold))
                .color(if can_save {
                    styles::ON_ACCENT
                } else {
                    styles::TEXT_DIM
                }),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding([10, 14])
    .on_press_maybe(can_save.then_some(Message::SkinSave))
    .style(styles::accent_button(1.0));
    let cancel = button(
        container(
            text("Cancelar")
                .size(13.5)
                .font(styles::sans(Weight::Medium))
                .color(styles::TEXT_SECONDARY),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding([10, 12])
    .on_press_maybe((!state.profile.activity.uploading).then_some(Message::SkinCancel))
    .style(styles::ghost_button(1.0));
    items.push(row![cancel, save].spacing(8).align_y(Center).into());

    framed(
        header("Cambiar skin", now, true),
        scrolled(column(items).spacing(12).width(Fill).into()),
    )
}

// ── Capes view ───────────────────────────────────────────────────────────────

fn capes_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let selected = state.accounts.selected_account();
    let mut items: Vec<Element<'_, Message>> = Vec::new();
    let capes: Option<&Vec<CapeInfo>> = selected
        .filter(|account| account.is_microsoft())
        .and_then(|account| state.textures.get(&account.id))
        .map(|textures| &textures.capes);
    match capes {
        None => items.push(note(
            if selected.is_some_and(|account| state.fetching.contains(&account.id)) {
                "Cargando capas…"
            } else {
                "No se pudieron consultar las capas de esta cuenta."
            },
        )),
        Some(list) if list.is_empty() => {
            items.push(note("Esta cuenta no tiene capas disponibles."));
        }
        Some(list) => {
            items.push(body_text(
                "Solo se muestran las capas oficiales de esta cuenta. El cambio se aplica al instante.",
            ));
            for cape in list {
                items.push(cape_row(cape, state.profile.capes_busy));
            }
            let any_active = list.iter().any(|cape| cape.active);
            items.push(
                button(
                    container(
                        text("Quitar capa")
                            .size(12.5)
                            .font(styles::sans(Weight::Medium))
                            .color(if any_active && !state.profile.capes_busy {
                                styles::TEXT
                            } else {
                                styles::TEXT_DIM
                            }),
                    )
                    .center_x(Fill),
                )
                .width(Fill)
                .padding([8, 12])
                .on_press_maybe(
                    (any_active && !state.profile.capes_busy).then_some(Message::CapeRemove),
                )
                .style(styles::secondary_button(1.0))
                .into(),
            );
        }
    }
    if let Some(error) = &state.profile.error {
        items.push(error_text(error));
    }
    let _ = now;
    framed(
        header("Capas", now, true),
        scrolled(column(items).spacing(12).width(Fill).into()),
    )
}

fn cape_row(cape: &CapeInfo, busy: bool) -> Element<'static, Message> {
    let active = cape.active;
    let label = cape.label();
    let id = cape.id.clone();
    let content = row![
        icons::glyph(
            if active { Glyph::Check } else { Glyph::Plus },
            if active {
                styles::ACCENT
            } else {
                styles::TEXT_DIM
            },
            13.0,
        ),
        text(label)
            .size(13.5)
            .font(styles::sans(Weight::Medium))
            .color(if active {
                styles::TEXT
            } else {
                styles::TEXT_SECONDARY
            }),
        Space::new().width(Fill),
        text(if active { "Activa" } else { "Equipar" })
            .size(11.5)
            .font(styles::sans(Weight::Medium))
            .color(if active {
                styles::ACCENT
            } else {
                styles::TEXT_DIM
            }),
    ]
    .spacing(9)
    .align_y(Center);
    button(container(content).width(Fill))
        .width(Fill)
        .padding([9, 10])
        .on_press_maybe((!active && !busy).then_some(Message::CapeEquip(id)))
        .style(menu_row_style(active))
        .into()
}

// ── Accounts management view ─────────────────────────────────────────────────

fn accounts_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let mut items: Vec<Element<'_, Message>> = Vec::new();
    if state.profile.activity.auth_busy {
        items.push(note("Esperando el inicio de sesión en el navegador…"));
        items.push(
            button(
                container(
                    text("Cancelar")
                        .size(13)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT_SECONDARY),
                )
                .center_x(Fill),
            )
            .width(Fill)
            .padding([8, 12])
            .on_press(Message::CancelAuth)
            .style(styles::ghost_button(1.0))
            .into(),
        );
    }
    if let Some(error) = &state.profile.error {
        items.push(error_text(error));
    }
    for account in state.accounts.by_recent() {
        items.push(account_row(state, account));
    }
    items.push(
        button(
            container(
                row![
                    icons::glyph(Glyph::Plus, styles::TEXT_SECONDARY, 14.0),
                    text("Añadir cuenta")
                        .size(13)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::TEXT),
                ]
                .spacing(8)
                .align_y(Center),
            )
            .center_x(Fill),
        )
        .width(Fill)
        .padding([9, 12])
        .on_press(Message::ProfileView(ProfileView::AddAccount))
        .style(styles::secondary_button(1.0))
        .into(),
    );
    framed(
        header("Cuentas", now, true),
        scrolled(column(items).spacing(8).width(Fill).into()),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "an account row shows its profile, status and contextual menu together"
)]
fn account_row<'a>(state: &'a Launcher, account: &'a Account) -> Element<'a, Message> {
    let id = account.id.clone();
    let selected = state.accounts.selected.as_deref() == Some(id.as_str());
    let face = avatar::face_of(state.skins.get(&account.id), account.skin_model);
    let mut sub = account.kind.label().to_owned();
    let mut sub_color = styles::TEXT_SECONDARY;
    if account.is_microsoft() && state.restoring.contains(&account.id) {
        "Comprobando sesión…".clone_into(&mut sub);
    } else if account.is_microsoft() && account.auth == AuthState::NeedsLogin {
        "Volver a iniciar sesión".clone_into(&mut sub);
        sub_color = styles::DANGER;
    }
    let mut labels = column![
        text(account.username.clone())
            .size(13.5)
            .font(styles::sans(Weight::Medium))
            .color(styles::TEXT),
        row![
            text(sub)
                .size(11)
                .font(styles::sans(Weight::Normal))
                .color(sub_color),
            if selected {
                Some(
                    text("· Seleccionada")
                        .size(11)
                        .font(styles::sans(Weight::Medium))
                        .color(styles::ACCENT),
                )
            } else {
                None
            },
        ]
        .spacing(5)
        .align_y(Center),
    ]
    .spacing(1);
    labels = labels.width(Fill);
    let head = row![
        Avatar::element(
            face,
            28.0,
            0.0,
            if account.is_microsoft() && account.auth == AuthState::NeedsLogin {
                0.6
            } else {
                1.0
            }
        ),
        labels,
        button(icons::glyph(Glyph::Dots, styles::TEXT_SECONDARY, 16.0))
            .on_press(Message::AccountMenu(id.clone()))
            .padding([4, 5])
            .style(styles::icon_button(1.0)),
    ]
    .spacing(10)
    .align_y(Center);

    let mut inner: Vec<Element<'_, Message>> = vec![head.into()];
    if state.profile.menu_for.as_deref() == Some(id.as_str()) {
        inner.push(hairline());
        let mut choices: Vec<(MenuChoice, &str, bool)> = Vec::new();
        if !selected {
            choices.push((MenuChoice::Select, "Seleccionar cuenta", false));
        }
        choices.push((MenuChoice::ViewProfile, "Ver perfil", false));
        if account.is_microsoft() {
            choices.push((MenuChoice::ChangeSkin, "Cambiar skin", false));
            choices.push((MenuChoice::Reauth, "Volver a autenticar", false));
            if account.auth == AuthState::Active {
                choices.push((MenuChoice::SignOut, "Cerrar sesión", false));
            }
            choices.push((MenuChoice::Delete, "Eliminar cuenta del launcher", true));
        } else {
            choices.push((MenuChoice::ChangeSkin, "Cambiar skin", false));
            choices.push((
                MenuChoice::ChangeModel,
                if account.skin_model == SkinModel::Classic {
                    "Cambiar modelo (ahora Clásico)"
                } else {
                    "Cambiar modelo (ahora Delgado)"
                },
                false,
            ));
            choices.push((MenuChoice::Rename, "Editar nombre", false));
            choices.push((MenuChoice::Delete, "Eliminar perfil", true));
        }
        for (choice, label, danger) in choices {
            inner.push(
                button(
                    container(text(label).size(12.5).font(styles::sans(Weight::Medium)))
                        .width(Fill),
                )
                .width(Fill)
                .padding([6, 8])
                .on_press(Message::AccountMenuChoice(id.clone(), choice))
                .style(styles::menu_item(1.0, danger))
                .into(),
            );
        }
    }

    container(column(inner).spacing(4).width(Fill))
        .width(Fill)
        .padding(10)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(if selected {
                styles::rgba(0x83, 0xCE, 0x72, 0x10)
            } else {
                styles::rgba(0x12, 0x14, 0x16, 0xD0)
            })),
            border: Border {
                color: if selected {
                    styles::rgba(0x83, 0xCE, 0x72, 0x3A)
                } else {
                    styles::HAIRLINE
                },
                width: 1.0,
                radius: Radius::from(styles::RADIUS_LG),
            },
            ..container::Style::default()
        })
        .into()
}

// ── Rename view ──────────────────────────────────────────────────────────────

fn rename_view(state: &Launcher, now: Instant) -> Element<'_, Message> {
    let input_id = iced::widget::Id::new("rename-offline-name");
    let name_input = text_input("Nuevo nombre", &state.profile.rename_name)
        .id(input_id)
        .on_input(Message::RenameChanged)
        .on_submit(Message::RenameSubmit)
        .padding([10, 12])
        .size(14)
        .font(styles::sans(Weight::Normal))
        .style(styles::name_input(1.0));
    let mut items: Vec<Element<'_, Message>> = vec![
        body_text(
            "El nombre define el UUID del perfil sin conexión. Si lo cambiás, las partidas que dependan del jugador local pueden no reconocerlo.",
        ),
        name_input.into(),
    ];
    if let Some(error) = &state.profile.rename_error {
        items.push(error_text(error));
    }
    items.push(
        button(
            container(
                text("Continuar")
                    .size(13.5)
                    .font(styles::sans(Weight::Semibold))
                    .color(styles::ON_ACCENT),
            )
            .center_x(Fill),
        )
        .width(Fill)
        .padding([10, 14])
        .on_press(Message::RenameSubmit)
        .style(styles::accent_button(1.0))
        .into(),
    );
    framed(
        header("Editar nombre", now, true),
        scrolled(column(items).spacing(12).width(Fill).into()),
    )
}

// ── Confirm dialog ───────────────────────────────────────────────────────────

#[expect(
    clippy::too_many_lines,
    reason = "the confirmation dialog keeps its three variants and layout together"
)]
fn confirm_layer(state: &Launcher) -> Element<'_, Message> {
    let Some(confirm) = &state.profile.confirm else {
        return Space::new().into();
    };
    let (title, message, accept_label, danger) = match confirm {
        ConfirmAction::DeleteAccount { id } => {
            let name = state
                .accounts
                .find(id)
                .map_or_else(String::default, |account| account.username.clone());
            (
                "¿Eliminar cuenta?".to_owned(),
                format!(
                    "Se quitará «{name}» del launcher y se borrará su sesión guardada. No se borran mundos, mods, configuraciones ni archivos del juego."
                ),
                "Eliminar".to_owned(),
                true,
            )
        }
        ConfirmAction::RenameOffline { id, new_name } => {
            let old = state
                .accounts
                .find(id)
                .map_or_else(String::default, |account| account.username.clone());
            (
                "¿Renombrar perfil?".to_owned(),
                format!(
                    "El UUID del perfil cambia: las partidas que dependan del jugador local pueden no reconocerlo. ¿Renombrar «{old}» a «{new_name}»?"
                ),
                "Renombrar".to_owned(),
                false,
            )
        }
        ConfirmAction::DiscardSkin { .. } => (
            "¿Descartar cambios?".to_owned(),
            "Tenés cambios de skin sin guardar. Si continuás se descartan.".to_owned(),
            "Descartar".to_owned(),
            true,
        ),
    };
    let scrim = mouse_area(container(Space::new()).width(Fill).height(Fill).style(
        |_theme: &Theme| container::Style {
            background: Some(Background::Color(styles::rgba(0x03, 0x04, 0x05, 0xB0))),
            ..container::Style::default()
        },
    ))
    .on_press(Message::ConfirmCancel);
    let card = container(
        column![
            text(title)
                .size(15.5)
                .font(styles::sans(Weight::Semibold))
                .color(styles::TEXT),
            text(message)
                .size(12.5)
                .font(styles::sans(Weight::Normal))
                .color(styles::TEXT_SECONDARY),
            row![
                button(
                    container(
                        text("Cancelar")
                            .size(13)
                            .font(styles::sans(Weight::Medium))
                            .color(styles::TEXT_SECONDARY),
                    )
                    .center_x(Fill),
                )
                .width(Fill)
                .padding([8, 10])
                .on_press(Message::ConfirmCancel)
                .style(styles::ghost_button(1.0)),
                confirm_accept_button(accept_label, danger),
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(12)
        .width(Fill),
    )
    .width(Length::Fixed(292.0))
    .padding(16)
    .style(|_theme: &Theme| container::Style {
        background: Some(Background::Color(styles::rgba(0x14, 0x16, 0x18, 0xFC))),
        border: Border {
            color: styles::HAIRLINE_STRONG,
            width: 1.0,
            radius: Radius::from(styles::RADIUS_LG),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
            offset: Vector::new(0.0, 16.0),
            blur_radius: 36.0,
        },
        ..container::Style::default()
    });
    let positioned = container(card)
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .align_y(Center)
        .padding(SIDE);
    Stack::with_children(vec![scrim.into(), positioned.into()])
        .width(Fill)
        .height(Fill)
        .into()
}

// ── Toast layer ──────────────────────────────────────────────────────────────

/// Floating notification above the footer (or above the panel area).
pub(crate) fn toast_layer<'a>(
    state: &Launcher,
    toast: &'a Toast,
    now: Instant,
) -> Element<'a, Message> {
    let progress = t(&state.motion.toast, now);
    let rise = (1.0 - progress) * 10.0;
    let panel_open = state.profile_visible(now);
    let bottom = if panel_open { 24.0 } else { 82.0 } + rise;
    let left = if panel_open { styles::PANEL_WIDTH } else { 0.0 };
    let dot = match toast.kind {
        ToastKind::Info => styles::TEXT_SECONDARY,
        ToastKind::Success => styles::ACCENT,
        ToastKind::Error => styles::DANGER,
    };
    let card = container(
        row![
            icons::status_dot(dot, 7.0),
            text(toast.text.clone())
                .size(13)
                .font(styles::sans(Weight::Medium))
                .color(styles::TEXT),
        ]
        .spacing(10)
        .align_y(Center),
    )
    .padding([10, 14])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(styles::rgba(0x14, 0x17, 0x18, 0xF2))),
        border: Border {
            color: styles::HAIRLINE_STRONG,
            width: 1.0,
            radius: Radius::from(styles::RADIUS_LG),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        },
        ..container::Style::default()
    });
    let clickable = mouse_area(card).on_press(Message::DismissToast);
    container(clickable)
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .align_y(iced::Bottom)
        .padding(Padding {
            top: 0.0,
            right: 24.0,
            bottom,
            left: left + 24.0,
        })
        .into()
}

// ── Small text helpers ───────────────────────────────────────────────────────

fn hairline() -> Element<'static, Message> {
    container(Space::new())
        .width(Fill)
        .height(Length::Fixed(1.0))
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(styles::HAIRLINE)),
            ..container::Style::default()
        })
        .into()
}

fn note(message: &'static str) -> Element<'static, Message> {
    container(
        text(message)
            .size(12.5)
            .font(styles::sans(Weight::Normal))
            .color(styles::TEXT_SECONDARY)
            .align_x(Center)
            .width(Fill),
    )
    .width(Fill)
    .into()
}

fn body_text(message: &str) -> Element<'_, Message> {
    text(message.to_owned())
        .size(12.5)
        .font(styles::sans(Weight::Normal))
        .color(styles::TEXT_SECONDARY)
        .into()
}

fn error_text(message: &str) -> Element<'_, Message> {
    text(message.to_owned())
        .size(12.5)
        .font(styles::sans(Weight::Medium))
        .color(styles::DANGER)
        .into()
}

fn confirm_accept_button(label: String, danger: bool) -> Element<'static, Message> {
    let content = container(
        text(label)
            .size(13)
            .font(styles::sans(Weight::Semibold))
            .color(styles::ON_ACCENT),
    )
    .center_x(Fill);
    let base = button(content)
        .width(Fill)
        .padding([8, 10])
        .on_press(Message::ConfirmAccept);
    if danger {
        base.style(styles::danger_button(1.0)).into()
    } else {
        base.style(styles::accent_button(1.0)).into()
    }
}
