//! Design tokens and widget styles for Launcraft.
//!
//! One accent color, one neutral surface ramp and two type families (Geist for
//! interface text, Geist Mono for technical metadata). Every color used by the
//! views comes from this module.

use iced::border::Radius;
use iced::font::{Family, Weight};
use iced::widget::scrollable::{self, AutoScroll, Rail, Scroller};
use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector};

use crate::motion::with_alpha;

/// 8-bit RGBA helper (alpha in 0..=255).
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a as f32 / 255.0)
}

// ── Palette ──────────────────────────────────────────────────────────────────

/// Window canvas, deep charcoal with a hint of green.
pub const BG: Color = Color::from_rgb8(0x0B, 0x0C, 0x0D);
/// Raised panels and busy surfaces.
pub const SURFACE: Color = Color::from_rgb8(0x13, 0x15, 0x16);
/// Hover state of neutral surfaces.
pub const SURFACE_HOVER: Color = Color::from_rgb8(0x1B, 0x1E, 0x20);
/// Whisper-quiet separator.
pub const HAIRLINE: Color = rgba(255, 255, 255, 0x16);
/// Separator that is easy to find when looked for.
pub const HAIRLINE_STRONG: Color = rgba(255, 255, 255, 0x2E);
/// Primary text.
pub const TEXT: Color = Color::from_rgb8(0xF2, 0xF3, 0xF3);
/// Secondary text.
pub const TEXT_SECONDARY: Color = Color::from_rgb8(0xA0, 0xA5, 0xAA);
/// Metadata and disabled text.
pub const TEXT_DIM: Color = Color::from_rgb8(0x6E, 0x74, 0x79);
/// The single accent: moss green.
pub const ACCENT: Color = Color::from_rgb8(0x83, 0xCE, 0x72);
/// Hover of the accent.
pub const ACCENT_HOVER: Color = Color::from_rgb8(0x97, 0xDE, 0x86);
/// Pressed accent.
pub const ACCENT_PRESSED: Color = Color::from_rgb8(0x70, 0xBD, 0x60);
/// Text on top of the accent.
pub const ON_ACCENT: Color = Color::from_rgb8(0x07, 0x12, 0x0A);
/// Errors and destructive states.
pub const DANGER: Color = Color::from_rgb8(0xE8, 0x86, 0x78);

// ── Geometry ─────────────────────────────────────────────────────────────────

pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 10.0;
pub const RADIUS_LG: f32 = 14.0;
pub const RADIUS_XL: f32 = 18.0;

// ── Typography ───────────────────────────────────────────────────────────────

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

/// Embedded font files loaded once at startup; no runtime downloads.
pub static FONT_BYTES: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Medium.ttf"),
];

pub fn sans(weight: Weight) -> Font {
    Font {
        family: Family::Name(SANS),
        weight,
        ..Font::DEFAULT
    }
}

pub fn mono(weight: Weight) -> Font {
    Font {
        family: Family::Name(MONO),
        weight,
        ..Font::DEFAULT
    }
}

// ── Widget styles ────────────────────────────────────────────────────────────

/// Applies the entrance fade to a color.
pub fn fade(color: Color, amount: f32) -> Color {
    with_alpha(color, amount)
}

fn fill(color: Color, fade_amount: f32) -> Background {
    Background::Color(fade(color, fade_amount))
}

fn inset(color: Color, fade_amount: f32, radius: f32) -> Border {
    Border {
        color: fade(color, fade_amount),
        width: 1.0,
        radius: Radius::from(radius),
    }
}

/// Centered surface used by the account panel.
pub fn panel(fade_amount: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(fade(
            rgba(0x13, 0x15, 0x16, 0xF7),
            fade_amount,
        ))),
        border: inset(HAIRLINE_STRONG, fade_amount, RADIUS_XL),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45 * fade_amount),
            offset: Vector::new(0.0, 18.0),
            blur_radius: 42.0,
        },
        ..container::Style::default()
    }
}

/// Filled accent action ("Entrar con Microsoft").
pub fn accent_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = match status {
            button::Status::Active => (ACCENT, ON_ACCENT),
            button::Status::Hovered => (ACCENT_HOVER, ON_ACCENT),
            button::Status::Pressed => (ACCENT_PRESSED, ON_ACCENT),
            button::Status::Disabled => (SURFACE_HOVER, TEXT_DIM),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(Color::TRANSPARENT, fade_amount, RADIUS_MD),
            ..button::Style::default()
        }
    }
}

/// Quiet outlined action ("Jugar sin conexión").
pub fn secondary_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color, border) = match status {
            button::Status::Active => (Color::TRANSPARENT, TEXT, HAIRLINE),
            button::Status::Hovered => (SURFACE_HOVER, TEXT, HAIRLINE_STRONG),
            button::Status::Pressed => (SURFACE, TEXT_SECONDARY, HAIRLINE_STRONG),
            button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM, HAIRLINE),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(border, fade_amount, RADIUS_MD),
            ..button::Style::default()
        }
    }
}

/// Destructive confirmation action ("Eliminar cuenta").
pub fn danger_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = match status {
            button::Status::Active => (DANGER, ON_ACCENT),
            button::Status::Hovered => (rgba(0xF0, 0x9A, 0x8C, 0xFF), ON_ACCENT),
            button::Status::Pressed => (rgba(0xC9, 0x6F, 0x62, 0xFF), ON_ACCENT),
            button::Status::Disabled => (SURFACE_HOVER, TEXT_DIM),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(Color::TRANSPARENT, fade_amount, RADIUS_MD),
            ..button::Style::default()
        }
    }
}
/// Text action with a soft hover surface ("Abrir carpeta", "Volver", "Cancelar").
pub fn ghost_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = match status {
            button::Status::Active => (Color::TRANSPARENT, TEXT_SECONDARY),
            button::Status::Hovered => (rgba(255, 255, 255, 0x10), TEXT),
            button::Status::Pressed => (rgba(255, 255, 255, 0x1C), TEXT),
            button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(Color::TRANSPARENT, fade_amount, RADIUS_MD),
            ..button::Style::default()
        }
    }
}

/// Inset field for the offline nickname.
pub fn name_input(fade_amount: f32) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let border = match status {
            text_input::Status::Focused { .. } => ACCENT,
            text_input::Status::Hovered => HAIRLINE_STRONG,
            text_input::Status::Active | text_input::Status::Disabled => HAIRLINE,
        };
        text_input::Style {
            background: Background::Color(fade(Color::from_rgb8(0x0B, 0x0D, 0x0E), fade_amount)),
            border: inset(border, fade_amount, RADIUS_MD),
            icon: fade(TEXT_SECONDARY, fade_amount),
            placeholder: fade(TEXT_DIM, fade_amount),
            value: fade(TEXT, fade_amount),
            selection: fade(with_alpha(ACCENT, 0.45), fade_amount),
        }
    }
}

// ── Profile panel ────────────────────────────────────────────────────────────

/// Width of the profile side panel.
pub const PANEL_WIDTH: f32 = 384.0;
/// Opaque dark surface of the panel.
pub const PANEL_BG: Color = rgba(0x0C, 0x0E, 0x10, 0xF7);

pub fn profile_panel(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(PANEL_BG)),
        border: Border {
            color: rgba(255, 255, 255, 0x14),
            width: 1.0,
            radius: Radius::from(0.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
            offset: Vector::new(12.0, 0.0),
            blur_radius: 40.0,
        },
        ..container::Style::default()
    }
}

/// Account selector at the top of the panel.
pub fn selector_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, border) = match status {
            button::Status::Active => (rgba(0x12, 0x14, 0x16, 0xF0), HAIRLINE),
            button::Status::Hovered => (rgba(0x1B, 0x1E, 0x20, 0xFF), HAIRLINE_STRONG),
            button::Status::Pressed => (SURFACE, HAIRLINE_STRONG),
            button::Status::Disabled => (rgba(0x12, 0x14, 0x16, 0xC0), HAIRLINE),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(TEXT, fade_amount),
            border: inset(border, fade_amount, RADIUS_LG),
            ..button::Style::default()
        }
    }
}

/// Large choice row ("Iniciar sesión con Microsoft", "Crear perfil sin conexión").
pub fn option_row(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, border) = match status {
            button::Status::Active => (rgba(0x12, 0x14, 0x16, 0xE6), HAIRLINE),
            button::Status::Hovered => (rgba(0x1B, 0x1E, 0x20, 0xFF), HAIRLINE_STRONG),
            button::Status::Pressed => (SURFACE, HAIRLINE_STRONG),
            button::Status::Disabled => (rgba(0x12, 0x14, 0x16, 0xB0), HAIRLINE),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(TEXT, fade_amount),
            border: inset(border, fade_amount, RADIUS_LG),
            ..button::Style::default()
        }
    }
}

/// Small square icon action (close, back, three dots).
pub fn icon_button(fade_amount: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = match status {
            button::Status::Active => (Color::TRANSPARENT, TEXT_SECONDARY),
            button::Status::Hovered => (rgba(255, 255, 255, 0x10), TEXT),
            button::Status::Pressed => (rgba(255, 255, 255, 0x1E), TEXT),
            button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(Color::TRANSPARENT, fade_amount, RADIUS_SM),
            ..button::Style::default()
        }
    }
}

/// Row of the contextual account menu.
pub fn menu_item(
    fade_amount: f32,
    danger: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = if danger { DANGER } else { TEXT_SECONDARY };
        let (background, text_color) = match status {
            button::Status::Active => (Color::TRANSPARENT, base),
            button::Status::Hovered => (
                if danger {
                    rgba(0xE8, 0x86, 0x78, 0x16)
                } else {
                    rgba(255, 255, 255, 0x0E)
                },
                if danger { DANGER } else { TEXT },
            ),
            button::Status::Pressed => (rgba(255, 255, 255, 0x18), TEXT),
            button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM),
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(Color::TRANSPARENT, fade_amount, RADIUS_SM),
            ..button::Style::default()
        }
    }
}

/// One option of a segmented toggle (skin model, viewer pose, authentication).
pub fn segment_button(
    fade_amount: f32,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = if active {
            (rgba(0x83, 0xCE, 0x72, 0x24), ACCENT)
        } else {
            match status {
                button::Status::Active => (Color::TRANSPARENT, TEXT_SECONDARY),
                button::Status::Hovered => (rgba(255, 255, 255, 0x0C), TEXT),
                button::Status::Pressed => (rgba(255, 255, 255, 0x16), TEXT),
                button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM),
            }
        };
        let border = if active {
            rgba(0x83, 0xCE, 0x72, 0x66)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(fill(background, fade_amount)),
            text_color: fade(text_color, fade_amount),
            border: inset(border, fade_amount, RADIUS_SM),
            ..button::Style::default()
        }
    }
}

/// Slim scroll area for the panel contents.
pub fn scroll_area(_theme: &Theme, _status: scrollable::Status) -> scrollable::Style {
    let rail = Rail {
        background: None,
        border: Border::default(),
        scroller: Scroller {
            background: Background::Color(rgba(255, 255, 255, 0x26)),
            border: Border {
                radius: Radius::from(3.0),
                ..Border::default()
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: AutoScroll {
            background: Background::Color(rgba(0x13, 0x15, 0x16, 0xF2)),
            border: Border {
                color: HAIRLINE_STRONG,
                width: 1.0,
                radius: Radius::from(RADIUS_MD),
            },
            shadow: Shadow::default(),
            icon: TEXT_SECONDARY,
        },
    }
}
