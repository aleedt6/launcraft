//! Pixel-art head avatars drawn with hard rectangles so the 8×8 face stays
//! crisp at any DPI, with the hat layer composited on top.

use std::sync::{Arc, OnceLock};

use iced::widget::Canvas;
use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::{Color, Element, Length, Point, Renderer, Size, Theme, mouse};
use launcraft_core::SkinImage;

use crate::app::Message;

fn placeholder_face() -> Arc<[u8]> {
    static FACE: OnceLock<Arc<[u8]>> = OnceLock::new();
    Arc::clone(FACE.get_or_init(|| Arc::from(SkinImage::placeholder().face_rgba())))
}

/// 8×8 RGBA face of a skin (base face with the hat layer already composited).
pub fn face_of(skin: Option<&Arc<SkinImage>>) -> Arc<[u8]> {
    match skin {
        Some(skin) => Arc::from(skin.face_rgba()),
        None => placeholder_face(),
    }
}

/// Square Minecraft head avatar.
pub struct Avatar {
    face: Arc<[u8]>,
    size: f32,
    lift: f32,
    alpha: f32,
}

impl Avatar {
    /// `lift` (0..1) is the hover micro-animation: the head grows slightly and
    /// rises a pixel. `alpha` dims the avatar (for example when signed out).
    pub fn element<'a>(face: Arc<[u8]>, size: f32, lift: f32, alpha: f32) -> Element<'a, Message> {
        Canvas::new(Self {
            face,
            size,
            lift: lift.clamp(0.0, 1.0),
            alpha: alpha.clamp(0.0, 1.0),
        })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
    }
}

impl canvas::Program<Message> for Avatar {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        _bounds: iced::Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, Size::new(self.size, self.size));
        let scale = 1.0 + 0.045 * self.lift;
        let side = self.size * scale;
        let offset_x = (self.size - side) * 0.5;
        let offset_y = (self.size - side) * 0.5 - self.lift * (self.size * 0.035);
        let cell = side / 8.0;
        let bleed = if cell.fract().abs() < 0.001 { 0.0 } else { 0.3 };
        for row in 0..8_u8 {
            for col in 0..8_u8 {
                let index = (usize::from(row) * 8 + usize::from(col)) * 4;
                let alpha = f32::from(self.face[index + 3]) / 255.0 * self.alpha;
                if alpha <= 0.004 {
                    continue;
                }
                let color = Color::from_rgba8(
                    self.face[index],
                    self.face[index + 1],
                    self.face[index + 2],
                    alpha,
                );
                let rect = Path::rectangle(
                    Point::new(
                        offset_x + f32::from(col) * cell,
                        offset_y + f32::from(row) * cell,
                    ),
                    Size::new(cell + bleed, cell + bleed),
                );
                frame.fill(&rect, color);
            }
        }
        vec![frame.into_geometry()]
    }
}
