use iced::border::Radius;
use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Theme};

pub const BG: Color = Color::from_rgb8(0, 0, 0);
pub const SURFACE: Color = Color::from_rgb8(0x10, 0x10, 0x10);
pub const SURFACE_RAISED: Color = Color::from_rgb8(0x1a, 0x1a, 0x1a);
pub const HAIRLINE: Color = Color::from_rgb8(0x26, 0x26, 0x26);
pub const TEXT: Color = Color::from_rgb8(0xf2, 0xf0, 0xea);
pub const TEXT_MUTED: Color = Color::from_rgb8(0x8a, 0x8a, 0x85);
pub const TEXT_DIM: Color = Color::from_rgb8(0x5c, 0x5c, 0x58);
pub const AMBER: Color = Color::from_rgb8(0xe0, 0xa5, 0x26);
pub const ERROR: Color = Color::from_rgb8(0xd9, 0x7a, 0x6c);
pub const BLOCK_EMPTY: Color = Color::from_rgb8(0x1e, 0x1e, 0x1d);
pub const BUTTON_BG: Color = Color::from_rgb8(0xe9, 0xe7, 0xe1);
pub const BUTTON_HOVER: Color = Color::from_rgb8(0xd5, 0xd2, 0xcb);
pub const BUTTON_PRESSED: Color = Color::from_rgb8(0xbd, 0xb9, 0xb1);
pub const BUTTON_TEXT: Color = Color::from_rgb8(0x0a, 0x0a, 0x0a);

const RADIUS: f32 = 4.0;

pub fn root(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG)),
        text_color: Some(TEXT),
        ..container::Style::default()
    }
}

pub fn panel(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(SURFACE)),
        border: Border {
            color: HAIRLINE,
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..container::Style::default()
    }
}

/// Off-white primary action; while busy it turns into a quiet dark progress surface.
pub fn primary_button(busy: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        if busy {
            return button::Style {
                background: Some(Background::Color(SURFACE)),
                text_color: TEXT,
                border: Border {
                    color: HAIRLINE,
                    width: 1.0,
                    radius: Radius::from(RADIUS),
                },
                ..button::Style::default()
            };
        }
        let (background, text_color) = match status {
            button::Status::Active => (BUTTON_BG, BUTTON_TEXT),
            button::Status::Hovered => (BUTTON_HOVER, BUTTON_TEXT),
            button::Status::Pressed => (BUTTON_PRESSED, BUTTON_TEXT),
            button::Status::Disabled => (SURFACE_RAISED, TEXT_MUTED),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius::from(RADIUS),
            },
            ..button::Style::default()
        }
    }
}

/// Quiet outlined action used inside the account panel.
pub fn secondary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color, border) = match status {
        button::Status::Active => (Color::TRANSPARENT, TEXT, HAIRLINE),
        button::Status::Hovered => (SURFACE_RAISED, TEXT, TEXT_DIM),
        button::Status::Pressed => (SURFACE, TEXT, AMBER),
        button::Status::Disabled => (Color::TRANSPARENT, TEXT_DIM, HAIRLINE),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border,
            width: 1.0,
            radius: Radius::from(RADIUS),
        },
        ..button::Style::default()
    }
}

/// Text-only action for the footer and cancel link.
pub fn text_button(_theme: &Theme, status: button::Status) -> button::Style {
    let text_color = match status {
        button::Status::Active => TEXT_MUTED,
        button::Status::Hovered | button::Status::Pressed => TEXT,
        button::Status::Disabled => TEXT_DIM,
    };
    button::Style {
        background: None,
        text_color,
        border: Border::default(),
        ..button::Style::default()
    }
}

pub fn name_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border = match status {
        text_input::Status::Focused { .. } => AMBER,
        text_input::Status::Hovered => TEXT_DIM,
        text_input::Status::Active | text_input::Status::Disabled => HAIRLINE,
    };
    text_input::Style {
        background: Background::Color(BG),
        border: Border {
            color: border,
            width: 1.0,
            radius: Radius::from(RADIUS),
        },
        icon: TEXT_MUTED,
        placeholder: TEXT_DIM,
        value: TEXT,
        selection: AMBER,
    }
}
