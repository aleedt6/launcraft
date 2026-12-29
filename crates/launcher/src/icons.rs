//! Vector marks and icons drawn with the canvas renderer: the Launcraft cube,
//! small monochrome glyphs and the custom window controls.

use iced::border::Radius;
use iced::widget::Canvas;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

use crate::app::Message;
use crate::motion::with_alpha;
use crate::styles;

fn round_stroke(color: Color, width: f32) -> Stroke<'static> {
    Stroke {
        style: canvas::Style::Solid(color),
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

// ── Brand ────────────────────────────────────────────────────────────────────

/// Isometric voxel cube used as the Launcraft mark.
pub struct BrandMark {
    /// Entrance fade, 0..1.
    pub fade: f32,
}

impl BrandMark {
    pub fn element<'a>(fade: f32) -> Element<'a, Message> {
        Canvas::new(Self { fade })
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0))
            .into()
    }
}

impl canvas::Program<Message> for BrandMark {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let s = bounds.width / 22.0;
        let cx = 11.0 * s;
        let top = Point::new(cx, 1.6 * s);
        let right = Point::new(20.2 * s, 6.9 * s);
        let middle = Point::new(cx, 12.2 * s);
        let left = Point::new(1.8 * s, 6.9 * s);
        let lower_left = Point::new(1.8 * s, 16.7 * s);
        let lower = Point::new(cx, 22.0 * s);
        let lower_right = Point::new(20.2 * s, 16.7 * s);

        let polygon = |points: &[Point]| {
            Path::new(|builder| {
                if let Some((first, rest)) = points.split_first() {
                    builder.move_to(*first);
                    for point in rest {
                        builder.line_to(*point);
                    }
                    builder.close();
                }
            })
        };

        let alpha = self.fade.clamp(0.0, 1.0);
        frame.fill(
            &polygon(&[left, middle, lower, lower_left]),
            with_alpha(Color::from_rgb8(0x3F, 0x73, 0x4B), alpha),
        );
        frame.fill(
            &polygon(&[middle, right, lower_right, lower]),
            with_alpha(Color::from_rgb8(0x2A, 0x54, 0x38), alpha),
        );
        frame.fill(
            &polygon(&[top, right, middle, left]),
            with_alpha(styles::ACCENT, alpha),
        );
        vec![frame.into_geometry()]
    }
}

// ── Glyphs ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Folder,
    Microsoft,
    ArrowLeft,
}

/// Monochrome 16-unit glyph rendered at `size` pixels.
pub struct GlyphIcon {
    glyph: Glyph,
    color: Color,
}

pub fn glyph<'a>(glyph: Glyph, color: Color, size: f32) -> Element<'a, Message> {
    Canvas::new(GlyphIcon { glyph, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

impl canvas::Program<Message> for GlyphIcon {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let s = bounds.width / 16.0;
        let point = |x: f32, y: f32| Point::new(x * s, y * s);
        match self.glyph {
            Glyph::Folder => {
                let folder = Path::new(|builder| {
                    builder.move_to(point(1.7, 4.4));
                    builder.line_to(point(6.0, 4.4));
                    builder.line_to(point(7.5, 6.0));
                    builder.line_to(point(14.3, 6.0));
                    builder.line_to(point(14.3, 12.7));
                    builder.line_to(point(1.7, 12.7));
                    builder.close();
                });
                frame.stroke(&folder, round_stroke(self.color, (1.4 * s).max(1.0)));
                let crease = Path::line(point(1.7, 8.1), point(14.3, 8.1));
                frame.stroke(
                    &crease,
                    round_stroke(with_alpha(self.color, 0.55), (1.2 * s).max(1.0)),
                );
            }
            Glyph::Microsoft => {
                for (x, y) in [(1.9, 1.9), (8.8, 1.9), (1.9, 8.8), (8.8, 8.8)] {
                    let tile = Path::rounded_rectangle(
                        point(x, y),
                        Size::new(5.3 * s, 5.3 * s),
                        Radius::from(1.0 * s),
                    );
                    frame.fill(&tile, self.color);
                }
            }
            Glyph::ArrowLeft => {
                let head = Path::new(|builder| {
                    builder.move_to(point(9.4, 3.6));
                    builder.line_to(point(4.8, 8.0));
                    builder.line_to(point(9.4, 12.4));
                });
                frame.stroke(&head, round_stroke(self.color, (1.5 * s).max(1.0)));
                let shaft = Path::line(point(5.2, 8.0), point(12.4, 8.0));
                frame.stroke(&shaft, round_stroke(self.color, (1.5 * s).max(1.0)));
            }
        }
        vec![frame.into_geometry()]
    }
}

// ── Window controls ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Default)]
pub struct ControlState {
    hovered: bool,
    pressed: bool,
}

/// Custom caption button rendered on the dark title bar.
pub struct WindowControl {
    pub kind: ControlKind,
    pub on_press: Message,
}

impl WindowControl {
    pub fn element<'a>(kind: ControlKind, on_press: Message) -> Element<'a, Message> {
        Canvas::new(Self { kind, on_press })
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(32.0))
            .into()
    }
}

impl canvas::Program<Message> for WindowControl {
    type State = ControlState;

    fn update(
        &self,
        state: &mut ControlState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let over = cursor.is_over(bounds);
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.hovered != over {
                    state.hovered = over;
                    if !over {
                        state.pressed = false;
                    }
                    return Some(Action::request_redraw());
                }
                None
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered || state.pressed {
                    state.hovered = false;
                    state.pressed = false;
                    return Some(Action::request_redraw());
                }
                None
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                state.pressed = true;
                Some(Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.pressed => {
                state.pressed = false;
                if over {
                    Some(Action::publish(self.on_press.clone()))
                } else {
                    Some(Action::request_redraw())
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &ControlState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let width = bounds.width;
        let height = bounds.height;
        let active = state.hovered || state.pressed;
        let (surface, icon) = if self.kind == ControlKind::Close && active {
            (
                Some(styles::rgba(
                    0xC4,
                    0x4A,
                    0x41,
                    if state.pressed { 0xF2 } else { 0xD9 },
                )),
                Color::from_rgb8(0xFF, 0xF6, 0xF4),
            )
        } else {
            (
                active
                    .then(|| styles::rgba(255, 255, 255, if state.pressed { 0x1C } else { 0x0F })),
                if active {
                    styles::TEXT
                } else {
                    styles::TEXT_SECONDARY
                },
            )
        };
        if let Some(color) = surface {
            let plate = Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(width, height),
                Radius::from(styles::RADIUS_SM),
            );
            frame.fill(&plate, color);
        }

        let cx = width * 0.5;
        let cy = height * 0.5;
        let stroke = round_stroke(icon, 1.25);
        match self.kind {
            ControlKind::Minimize => {
                let line = Path::line(
                    Point::new(cx - 5.0, cy + 0.5),
                    Point::new(cx + 5.0, cy + 0.5),
                );
                frame.stroke(&line, round_stroke(icon, 1.3));
            }
            ControlKind::Maximize => {
                let square = Path::rounded_rectangle(
                    Point::new(cx - 4.8, cy - 4.8),
                    Size::new(9.6, 9.6),
                    Radius::from(1.6),
                );
                frame.stroke(&square, stroke);
            }
            ControlKind::Restore => {
                let back = Path::new(|builder| {
                    builder.move_to(Point::new(cx - 1.2, cy - 5.0));
                    builder.line_to(Point::new(cx + 5.0, cy - 5.0));
                    builder.line_to(Point::new(cx + 5.0, cy + 1.2));
                });
                frame.stroke(&back, round_stroke(icon, 1.2));
                let front = Path::rounded_rectangle(
                    Point::new(cx - 5.0, cy - 2.4),
                    Size::new(7.4, 7.4),
                    Radius::from(1.4),
                );
                frame.stroke(&front, round_stroke(icon, 1.2));
            }
            ControlKind::Close => {
                let cross = Path::new(|builder| {
                    builder.move_to(Point::new(cx - 4.6, cy - 4.6));
                    builder.line_to(Point::new(cx + 4.6, cy + 4.6));
                    builder.move_to(Point::new(cx + 4.6, cy - 4.6));
                    builder.line_to(Point::new(cx - 4.6, cy + 4.6));
                });
                frame.stroke(&cross, round_stroke(icon, 1.3));
            }
        }
        vec![frame.into_geometry()]
    }
}

/// Small square status dot used by the account chip (offline / Microsoft / none).
pub struct StatusDot {
    pub color: Color,
    pub size: f32,
}

pub fn status_dot<'a>(color: Color, size: f32) -> Element<'a, Message> {
    Canvas::new(StatusDot { color, size })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

impl canvas::Program<Message> for StatusDot {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let dot = Path::rounded_rectangle(
            Point::ORIGIN,
            Size::new(bounds.width, bounds.height),
            Radius::from(self.size * 0.28),
        );
        frame.fill(&dot, self.color);
        vec![frame.into_geometry()]
    }
}
