//! The hero action surface: one fixed-size plate that morphs between the accent
//! "JUGAR" button, the integrated download indicator and the calm running state.

use iced::border::Radius;
use iced::widget::Canvas;
use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse};

use crate::app::Message;
use crate::motion::{lerp, mix, with_alpha};
use crate::styles;

/// Visual mode of the main action surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceMode {
    /// Enabled accent action ("JUGAR", "Reintentar").
    Ready,
    /// Quiet disabled plate while the session is restored.
    Restoring,
    /// Busy download with a real percentage filling the plate.
    Installing,
    /// Busy phases without a percentage (sync, sign-in, launch).
    Working,
    /// Minecraft is open: calm, steady surface.
    Running,
}

impl SurfaceMode {
    /// Text color of the label on top of the surface.
    pub fn label_color(self) -> Color {
        match self {
            Self::Ready => styles::ON_ACCENT,
            Self::Restoring => styles::TEXT_SECONDARY,
            Self::Installing | Self::Working => styles::TEXT,
            Self::Running => styles::ACCENT,
        }
    }

    /// Whether hover and press feedback apply.
    pub fn interactive(self) -> bool {
        self == Self::Ready
    }
}

/// Backdrop of the primary action, drawn at exactly the button size.
pub struct PrimarySurface {
    pub mode: SurfaceMode,
    /// Hover progress 0..1.
    pub hover: f32,
    /// Press progress 0..1.
    pub press: f32,
    /// Install progress 0..1 (only used by [`SurfaceMode::Installing`]).
    pub progress: f32,
    /// Morph between the accent action (0) and the quiet busy/restoring plate (1).
    pub calm: f32,
    /// Entrance fade 0..1.
    pub fade: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

impl PrimarySurface {
    /// Label color for a surface state, blended while the plate is morphing.
    pub fn label_color(mode: SurfaceMode, calm: f32) -> Color {
        mix(styles::ON_ACCENT, mode.label_color(), calm.clamp(0.0, 1.0))
    }

    pub fn element<'a>(
        mode: SurfaceMode,
        hover: f32,
        press: f32,
        progress: f32,
        calm: f32,
        fade: f32,
    ) -> iced::Element<'a, Message> {
        Canvas::new(Self {
            mode,
            hover: hover.clamp(0.0, 1.0),
            press: press.clamp(0.0, 1.0),
            progress: progress.clamp(0.0, 1.0),
            calm: calm.clamp(0.0, 1.0),
            fade: fade.clamp(0.0, 1.0),
            width: crate::view::PRIMARY_WIDTH,
            height: crate::view::PRIMARY_HEIGHT,
            radius: styles::RADIUS_LG,
        })
        .width(iced::Length::Fixed(crate::view::PRIMARY_WIDTH))
        .height(iced::Length::Fixed(crate::view::PRIMARY_HEIGHT))
        .into()
    }
}

/// Geometry of the action plate after the press nudge.
#[derive(Clone, Copy)]
struct Plate {
    x0: f32,
    y0: f32,
    width: f32,
    height: f32,
    radius: f32,
}

impl PrimarySurface {
    fn draw_halo(&self, frame: &mut Frame, plate: Plate, hover: f32, press: f32, fade: f32) {
        let calm = self.calm;
        let Plate {
            x0,
            y0,
            width,
            height,
            radius,
        } = plate;
        // Soft accent halo: three translucent plates that spread on hover
        // and fold away while the plate morphs into its quiet state.
        let spread = 1.0 - 0.35 * press;
        for (expand, alpha) in [(3.0_f32, 0.20_f32), (7.5, 0.10), (13.0, 0.05)] {
            let e = expand * (0.55 + 0.45 * hover) * spread;
            let halo = Path::rounded_rectangle(
                Point::new(x0 - e, y0 - e),
                Size::new(width + e * 2.0, height + e * 2.0),
                Radius::from(radius + e),
            );
            frame.fill(
                &halo,
                with_alpha(
                    styles::ACCENT,
                    alpha * (0.45 + 0.55 * hover) * fade * (1.0 - calm),
                ),
            );
        }
    }

    fn draw_progress(&self, frame: &mut Frame, plate: Plate, calm: f32, fade: f32) {
        let Plate {
            x0,
            y0,
            width,
            height,
            radius,
        } = plate;
        let inset = 3.0;
        let track_width = width - inset * 2.0;
        let fill_width = track_width * self.progress;
        if fill_width <= 0.5 {
            return;
        }
        let fill_radius = radius
            .min((height - inset * 2.0) * 0.5)
            .min(fill_width * 0.5);
        let fill = Path::rounded_rectangle(
            Point::new(x0 + inset, y0 + inset),
            Size::new(fill_width, height - inset * 2.0),
            Radius::from(fill_radius),
        );
        frame.fill(
            &fill,
            with_alpha(mix(styles::SURFACE, styles::ACCENT, 0.26), fade * calm),
        );
        // Leading edge: a thin bright seam that travels with the fill.
        if fill_width > 6.0 {
            let seam_x = x0 + inset + fill_width - 2.0;
            let seam = Path::rounded_rectangle(
                Point::new(seam_x, y0 + inset + 1.0),
                Size::new(2.0, height - inset * 2.0 - 2.0),
                Radius::from(1.0),
            );
            frame.fill(
                &seam,
                with_alpha(
                    styles::ACCENT,
                    0.85 * fade * calm * lerp(0.35, 1.0, self.progress),
                ),
            );
        }
    }
}

impl canvas::Program<Message> for PrimarySurface {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, Size::new(self.width, self.height));
        let fade = self.fade;
        if fade <= 0.001 {
            return vec![frame.into_geometry()];
        }
        let calm = self.calm;
        let interactive = self.mode.interactive();
        let hover = if interactive {
            self.hover * (1.0 - calm)
        } else {
            0.0
        };
        let press = if interactive {
            self.press * (1.0 - calm)
        } else {
            0.0
        };

        // Press nudges the plate down to 97.8 % around its center.
        let scale = 1.0 - 0.022 * press;
        let width = self.width * scale;
        let height = self.height * scale;
        let radius = self.radius * scale;
        let plate = Plate {
            x0: (self.width - width) * 0.5,
            y0: (self.height - height) * 0.5,
            width,
            height,
            radius,
        };

        if interactive && calm < 0.999 {
            self.draw_halo(&mut frame, plate, hover, press, fade);
        }

        let hovered = mix(styles::ACCENT, styles::ACCENT_HOVER, hover);
        let ready_base = mix(hovered, styles::ACCENT_PRESSED, press * 0.85);
        let (quiet_base, quiet_border) = match self.mode {
            SurfaceMode::Restoring => (with_alpha(styles::SURFACE, 0.88), styles::HAIRLINE),
            SurfaceMode::Running => (
                with_alpha(styles::SURFACE, 0.82),
                mix(styles::HAIRLINE_STRONG, styles::ACCENT, 0.42),
            ),
            SurfaceMode::Installing | SurfaceMode::Working | SurfaceMode::Ready => {
                (with_alpha(styles::SURFACE, 0.94), styles::HAIRLINE_STRONG)
            }
        };
        let base = mix(ready_base, quiet_base, calm);
        let border = mix(
            Color {
                a: 0.14,
                ..Color::WHITE
            },
            quiet_border,
            calm,
        );
        let origin = Point::new(plate.x0, plate.y0);
        let size = Size::new(plate.width, plate.height);
        let body = Path::rounded_rectangle(origin, size, Radius::from(plate.radius));
        frame.fill(&body, with_alpha(base, fade));

        if self.mode == SurfaceMode::Installing && calm > 0.01 {
            self.draw_progress(&mut frame, plate, calm, fade);
        }

        let outline = Path::rounded_rectangle(origin, size, Radius::from(plate.radius));
        frame.stroke(
            &outline,
            canvas::Stroke {
                style: canvas::Style::Solid(with_alpha(border, fade)),
                width: 1.0,
                ..canvas::Stroke::default()
            },
        );
        vec![frame.into_geometry()]
    }
}

/// Segmented progress strip under the plate: 34 small blocks, like a chunk
/// of the voxel world lighting up as the download advances.
pub struct ProgressStrip {
    /// Progress 0..1.
    pub progress: f32,
    /// Entrance fade 0..1.
    pub fade: f32,
}

impl ProgressStrip {
    pub const WIDTH: f32 = 304.0;
    pub const HEIGHT: f32 = 6.0;
    const CELLS: u8 = 34;
    const CELL: f32 = 6.0;
    const GAP: f32 = 3.0;

    pub fn element<'a>(progress: f32, fade: f32) -> iced::Element<'a, Message> {
        Canvas::new(Self {
            progress: progress.clamp(0.0, 1.0),
            fade: fade.clamp(0.0, 1.0),
        })
        .width(iced::Length::Fixed(Self::WIDTH))
        .height(iced::Length::Fixed(Self::HEIGHT))
        .into()
    }
}

impl canvas::Program<Message> for ProgressStrip {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, Size::new(Self::WIDTH, Self::HEIGHT));
        let filled = self.progress * f32::from(Self::CELLS);
        let empty = styles::rgba(255, 255, 255, 0x16);
        for index in 0..Self::CELLS {
            let amount = (filled - f32::from(index)).clamp(0.0, 1.0);
            let color = mix(empty, styles::ACCENT, amount);
            let x = f32::from(index) * (Self::CELL + Self::GAP);
            let cell = Path::rounded_rectangle(
                Point::new(x, 0.0),
                Size::new(Self::CELL, Self::HEIGHT),
                Radius::from(1.5),
            );
            frame.fill(&cell, with_alpha(color, self.fade));
        }
        vec![frame.into_geometry()]
    }
}
