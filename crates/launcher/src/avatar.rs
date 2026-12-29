//! Pixel-art head avatars drawn with hard rectangles so the 8×8 face stays
//! crisp at any DPI, with the hat layer composited on top.

use std::sync::{Arc, OnceLock};

use iced::widget::Canvas;
use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::{Color, Element, Length, Point, Renderer, Size, Theme, mouse};
use launcraft_core::{SkinImage, SkinModel};

use crate::app::Message;

fn default_face(model: SkinModel) -> Arc<[u8]> {
    static CLASSIC: OnceLock<Arc<[u8]>> = OnceLock::new();
    static SLIM: OnceLock<Arc<[u8]>> = OnceLock::new();
    match model {
        SkinModel::Classic => {
            Arc::clone(CLASSIC.get_or_init(|| Arc::from(SkinImage::steve().face_rgba())))
        }
        SkinModel::Slim => {
            Arc::clone(SLIM.get_or_init(|| Arc::from(SkinImage::alex().face_rgba())))
        }
    }
}

/// 8×8 RGBA face of a skin (base face with the hat layer already composited).
/// Without a cached skin it falls back to the default Steve (Classic) or Alex
/// (Slim) face.
pub fn face_of(skin: Option<&Arc<SkinImage>>, model: SkinModel) -> Arc<[u8]> {
    match skin {
        Some(skin) => Arc::from(skin.face_rgba()),
        None => default_face(model),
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
