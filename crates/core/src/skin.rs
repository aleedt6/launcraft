//! Minecraft skin textures: PNG validation, legacy conversion and face extraction.
//!
//! A skin is always normalized to a 64×64 RGBA buffer. The 3D viewer and the
//! head avatars read texels from here, so every account shares the same rules.

use std::fmt;
use std::io::Cursor;

use crate::accounts::SkinModel;

/// Width and height of a normalized modern skin texture.
pub const SKIN_WIDTH: usize = 64;
pub const SKIN_HEIGHT: usize = 64;
/// Largest PNG file accepted as a skin (bytes).
pub const MAX_SKIN_BYTES: usize = 1_048_576;

/// Errors produced while reading a skin image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkinError {
    NotPng,
    TooLarge(usize),
    Unreadable(String),
    InvalidDimensions(u32, u32),
}

impl fmt::Display for SkinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPng => formatter.write_str("the file is not a PNG image"),
            Self::TooLarge(bytes) => {
                write!(
                    formatter,
                    "the image is too large ({bytes} bytes; the limit is 1 MiB)"
                )
            }
            Self::Unreadable(reason) => write!(formatter, "the PNG could not be read: {reason}"),
            Self::InvalidDimensions(width, height) => write!(
                formatter,
                "invalid skin size {width}×{height}: Minecraft skins must be 64×64 or 64×32 pixels"
            ),
        }
    }
}

impl std::error::Error for SkinError {}

/// Normalized 64×64 RGBA skin texture.
#[derive(Clone, PartialEq, Eq)]
pub struct SkinImage {
    pixels: Vec<u8>,
}

impl fmt::Debug for SkinImage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SkinImage(64×64)")
    }
}

impl SkinImage {
    /// Decodes and validates a PNG skin.
    ///
    /// Accepts modern 64×64 skins and legacy 64×32 skins (the missing arm and
    /// leg are mirrored from the right side, like the vanilla client does).
    pub fn from_png(bytes: &[u8]) -> Result<Self, SkinError> {
        if bytes.len() > MAX_SKIN_BYTES {
            return Err(SkinError::TooLarge(bytes.len()));
        }
        if !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            return Err(SkinError::NotPng);
        }
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|error| SkinError::Unreadable(error.to_string()))?;
        let needed = reader
            .output_buffer_size()
            .ok_or_else(|| SkinError::Unreadable("the image is too large".to_owned()))?;
        let mut buffer = vec![0u8; needed];
        let info = reader
            .next_frame(&mut buffer)
            .map_err(|error| SkinError::Unreadable(error.to_string()))?;
        let (width, height) = (info.width, info.height);
        if width != 64 || (height != 64 && height != 32) {
            return Err(SkinError::InvalidDimensions(width, height));
        }
        let raw = &buffer[..info.line_size * height as usize];
        let rgba = to_rgba(raw, info.color_type, info.line_size, width, height)?;
        let pixels = if height == 32 {
            expand_legacy(&rgba)
        } else {
            rgba
        };
        Ok(Self { pixels })
    }

    /// Wraps an already normalized 64×64 RGBA buffer.
    pub fn from_rgba(pixels: Vec<u8>) -> Result<Self, SkinError> {
        if pixels.len() != SKIN_WIDTH * SKIN_HEIGHT * 4 {
            return Err(SkinError::InvalidDimensions(0, 0));
        }
        Ok(Self { pixels })
    }

    /// Raw 64×64 RGBA pixels, row-major from top-left.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Encodes the normalized texture as a 64×64 RGBA PNG (used for uploads and the cache).
    #[expect(
        clippy::cast_possible_truncation,
        reason = "skin dimensions are the fixed 64-pixel constants"
    )]
    pub fn to_png(&self) -> Result<Vec<u8>, SkinError> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, SKIN_WIDTH as u32, SKIN_HEIGHT as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|error| SkinError::Unreadable(error.to_string()))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|error| SkinError::Unreadable(error.to_string()))?;
        }
        Ok(out)
    }

    /// RGBA of one texel; transparent when out of bounds.
    pub fn texel(&self, x: usize, y: usize) -> [u8; 4] {
        if x >= SKIN_WIDTH || y >= SKIN_HEIGHT {
            return [0, 0, 0, 0];
        }
        let index = (y * SKIN_WIDTH + x) * 4;
        [
            self.pixels[index],
            self.pixels[index + 1],
            self.pixels[index + 2],
            self.pixels[index + 3],
        ]
    }

    /// 8×8 face (base layer with the hat layer composited on top), RGBA rows.
    pub fn face_rgba(&self) -> Vec<u8> {
        let mut face = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let base = self.texel(8 + x, 8 + y);
                let hat = self.texel(40 + x, 8 + y);
                let hat_alpha = f32::from(hat[3]) / 255.0;
                let out = (y * 8 + x) * 4;
                for channel in 0..3 {
                    let value = f32::from(hat[channel])
                        .mul_add(hat_alpha, f32::from(base[channel]) * (1.0 - hat_alpha));
                    face[out + channel] = byte(value);
                }
                let alpha = f32::from(hat[3]) + f32::from(base[3]) * (1.0 - hat_alpha);
                face[out + 3] = byte(alpha);
            }
        }
        face
    }

    /// Rectangles (x, y, width, height) of the second layer: hat, jacket,
    /// sleeves and pant overlays in the 64×64 layout.
    pub const OVERLAY_RECTS: [(usize, usize, usize, usize); 6] = [
        (32, 0, 32, 16),
        (16, 32, 24, 16),
        (40, 32, 16, 16),
        (48, 48, 16, 16),
        (0, 32, 16, 16),
        (0, 48, 16, 16),
    ];

    /// True when the skin has any non-transparent second-layer pixel.
    pub fn has_hat_layer(&self) -> bool {
        Self::OVERLAY_RECTS.iter().any(|&(x0, y0, w, h)| {
            (y0..y0 + h).any(|y| (x0..x0 + w).any(|x| self.texel(x, y)[3] > 0))
        })
    }

    /// Default skin for profiles without a custom texture: the classic Steve
    /// for the Classic model and Alex for the Slim model.
    pub fn default_skin(model: SkinModel) -> Self {
        match model {
            SkinModel::Classic => Self::steve(),
            SkinModel::Slim => Self::alex(),
        }
    }

    /// Classic Steve: brown hair, teal shirt, blue trousers and grey shoes.
    pub fn steve() -> Self {
        let mut pixels = vec![0u8; SKIN_WIDTH * SKIN_HEIGHT * 4];
        let skin = rgb(0xB5, 0x88, 0x63);
        let skin_shadow = rgb(0x9E, 0x73, 0x52);
        let hair = rgb(0x3B, 0x26, 0x17);
        let shirt = rgb(0x00, 0xA8, 0xA8);
        let pants = rgb(0x3D, 0x3D, 0x9E);
        let shoes = rgb(0x50, 0x50, 0x50);

        let head = box_faces(0, 0, 8, 8, 8);
        fill_faces(
            &mut pixels,
            &[head.top, head.right, head.left, head.back],
            hair,
        );
        fill_rect(&mut pixels, head.bottom, skin);
        fill_rows(&mut pixels, &[head.right, head.left, head.back], 6, 2, skin);
        fill_rect(&mut pixels, head.front, skin);
        paint_pattern(
            &mut pixels,
            head.front,
            [
                "HHHHHHHH", "HHHHHHHH", "HHSSSSHH", "HSSSSSSH", "SWISSWIS", "SSSNNSSS", "SSBBBBSS",
                "SSSSSSSS",
            ],
            &[
                ('H', hair),
                ('S', skin),
                ('W', rgb(0xF2, 0xF2, 0xF2)),
                ('I', rgb(0x4B, 0x3B, 0x8F)),
                ('N', skin_shadow),
                ('B', rgb(0x6B, 0x4A, 0x33)),
            ],
        );

        let body = box_faces(16, 16, 8, 12, 4);
        fill_faces(
            &mut pixels,
            &[
                body.top,
                body.bottom,
                body.right,
                body.left,
                body.front,
                body.back,
            ],
            shirt,
        );
        // Small neck opening on the top of the shirt.
        fill_local(&mut pixels, body.top, 3, 1, 2, 1, skin);

        paint_arm(&mut pixels, &box_faces(40, 16, 4, 12, 4), shirt, skin);
        paint_arm(&mut pixels, &box_faces(32, 48, 4, 12, 4), shirt, skin);
        paint_leg(&mut pixels, &box_faces(0, 16, 4, 12, 4), pants, shoes);
        paint_leg(&mut pixels, &box_faces(16, 48, 4, 12, 4), pants, shoes);
        Self { pixels }
    }

    /// Alex: orange hair with a hair layer, green tunic with belt and brown trousers.
    pub fn alex() -> Self {
        let mut pixels = vec![0u8; SKIN_WIDTH * SKIN_HEIGHT * 4];
        let skin = rgb(0xF2, 0xC4, 0x9F);
        let skin_shadow = rgb(0xD8, 0xA3, 0x80);
        let hair = rgb(0xD8, 0x76, 0x26);
        let shirt = rgb(0x57, 0xA6, 0x4E);
        let belt = rgb(0x8A, 0x5A, 0x2B);
        let buckle = rgb(0xD9, 0xB2, 0x5B);
        let pants = rgb(0x7A, 0x55, 0x32);
        let shoes = rgb(0x4C, 0x4C, 0x50);

        let head = box_faces(0, 0, 8, 8, 8);
        fill_faces(&mut pixels, &[head.top, head.back], hair);
        fill_faces(&mut pixels, &[head.right, head.left], hair);
        fill_rows(&mut pixels, &[head.right, head.left], 6, 2, skin);
        fill_rect(&mut pixels, head.bottom, skin);
        fill_rect(&mut pixels, head.front, skin);
        paint_pattern(
            &mut pixels,
            head.front,
            [
                "HHHHHHHH", "HHHHHHHH", "HHSSSSHH", "HSSSSSSH", "SWISSWIS", "SSSNNSSS", "SSRRRRSS",
                "SSSSSSSS",
            ],
            &[
                ('H', hair),
                ('S', skin),
                ('W', rgb(0xF2, 0xF2, 0xF2)),
                ('I', rgb(0x3E, 0x8E, 0x4A)),
                ('N', skin_shadow),
                ('R', rgb(0xC9, 0x8A, 0x7A)),
            ],
        );
        // Hair layer: side locks and the top of the head.
        let hat = box_faces(32, 0, 8, 8, 8);
        fill_faces(&mut pixels, &[hat.top, hat.back], hair);
        fill_rows(&mut pixels, &[hat.right, hat.left], 0, 6, hair);
        paint_pattern(
            &mut pixels,
            hat.front,
            [
                "HHHHHHHH", "HHHHHHHH", "H......H", "H......H", "H......H", "H......H", "........",
                "........",
            ],
            &[('H', hair)],
        );

        let body = box_faces(16, 16, 8, 12, 4);
        fill_faces(
            &mut pixels,
            &[
                body.top,
                body.bottom,
                body.right,
                body.left,
                body.front,
                body.back,
            ],
            shirt,
        );
        fill_rows(
            &mut pixels,
            &[body.right, body.left, body.front, body.back],
            8,
            2,
            belt,
        );
        fill_rows(&mut pixels, &[body.front], 8, 2, belt);
        fill_local(&mut pixels, body.front, 3, 8, 2, 2, buckle);
        fill_local(&mut pixels, body.top, 3, 1, 2, 1, skin);
        // Long hair falling over the back.
        fill_rows(&mut pixels, &[body.back], 0, 6, hair);

        paint_arm(&mut pixels, &box_faces(40, 16, 3, 12, 4), shirt, skin);
        paint_arm(&mut pixels, &box_faces(32, 48, 3, 12, 4), shirt, skin);
        paint_leg(&mut pixels, &box_faces(0, 16, 4, 12, 4), pants, shoes);
        paint_leg(&mut pixels, &box_faces(16, 48, 4, 12, 4), pants, shoes);
        Self { pixels }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> [u8; 4] {
    [r, g, b, 0xFF]
}

/// Texel rectangle `(x, y, width, height)` of one box face.
type FaceRect = (usize, usize, usize, usize);

/// The six texture rectangles of a box in the vanilla unwrap layout.
struct BoxFaces {
    top: FaceRect,
    bottom: FaceRect,
    right: FaceRect,
    front: FaceRect,
    left: FaceRect,
    back: FaceRect,
}

fn box_faces(u: usize, v: usize, width: usize, height: usize, depth: usize) -> BoxFaces {
    BoxFaces {
        top: (u + depth, v, width, depth),
        bottom: (u + depth + width, v, width, depth),
        right: (u, v + depth, depth, height),
        front: (u + depth, v + depth, width, height),
        left: (u + depth + width, v + depth, depth, height),
        back: (u + depth + width + depth, v + depth, width, height),
    }
}

/// Paints a width×height rectangle inside a face, offset from its origin.
fn fill_local(
    pixels: &mut [u8],
    rect: FaceRect,
    dx: usize,
    dy: usize,
    width: usize,
    height: usize,
    color: [u8; 4],
) {
    fill_rect(pixels, (rect.0 + dx, rect.1 + dy, width, height), color);
}

fn fill_rect(pixels: &mut [u8], rect: FaceRect, color: [u8; 4]) {
    for row in rect.1..rect.1 + rect.3 {
        for col in rect.0..rect.0 + rect.2 {
            let index = (row * SKIN_WIDTH + col) * 4;
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
}

fn fill_faces(pixels: &mut [u8], faces: &[FaceRect], color: [u8; 4]) {
    for rect in faces {
        fill_rect(pixels, *rect, color);
    }
}

/// Paints rows starting at `dy` inside each face rectangle.
fn fill_rows(pixels: &mut [u8], faces: &[FaceRect], dy: usize, rows: usize, color: [u8; 4]) {
    for rect in faces {
        fill_rect(pixels, (rect.0, rect.1 + dy, rect.2, rows), color);
    }
}

/// Paints an 8-row character pattern inside `rect`; `.` leaves texels untouched.
fn paint_pattern(pixels: &mut [u8], rect: FaceRect, rows: [&str; 8], palette: &[(char, [u8; 4])]) {
    for (row, line) in rows.iter().enumerate() {
        for (col, symbol) in line.chars().enumerate() {
            if let Some((_, color)) = palette.iter().find(|(key, _)| *key == symbol) {
                fill_rect(pixels, (rect.0 + col, rect.1 + row, 1, 1), *color);
            }
        }
    }
}

fn paint_arm(pixels: &mut [u8], faces: &BoxFaces, sleeve: [u8; 4], skin: [u8; 4]) {
    fill_rect(pixels, faces.top, sleeve);
    fill_rect(pixels, faces.bottom, skin);
    fill_faces(
        pixels,
        &[faces.right, faces.front, faces.left, faces.back],
        sleeve,
    );
    fill_rows(
        pixels,
        &[faces.right, faces.front, faces.left, faces.back],
        4,
        8,
        skin,
    );
}

fn paint_leg(pixels: &mut [u8], faces: &BoxFaces, pants: [u8; 4], shoes: [u8; 4]) {
    fill_faces(
        pixels,
        &[
            faces.top,
            faces.bottom,
            faces.right,
            faces.front,
            faces.left,
            faces.back,
        ],
        pants,
    );
    fill_rect(pixels, faces.bottom, shoes);
    fill_rows(
        pixels,
        &[faces.right, faces.front, faces.left, faces.back],
        9,
        3,
        shoes,
    );
}

/// Converts a 0..=255 float channel to a byte after clamping.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the 0..=255 range before the cast"
)]
fn byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}
fn to_rgba(
    raw: &[u8],
    color_type: png::ColorType,
    line_size: usize,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, SkinError> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        let line = &raw[row * line_size..row * line_size + line_size];
        for col in 0..w {
            let target = (row * w + col) * 4;
            match color_type {
                png::ColorType::Rgba => {
                    out[target..target + 4].copy_from_slice(&line[col * 4..col * 4 + 4]);
                }
                png::ColorType::Rgb => {
                    out[target..target + 3].copy_from_slice(&line[col * 3..col * 3 + 3]);
                    out[target + 3] = 0xFF;
                }
                png::ColorType::GrayscaleAlpha => {
                    let gray = line[col * 2];
                    out[target] = gray;
                    out[target + 1] = gray;
                    out[target + 2] = gray;
                    out[target + 3] = line[col * 2 + 1];
                }
                png::ColorType::Grayscale => {
                    let gray = line[col];
                    out[target] = gray;
                    out[target + 1] = gray;
                    out[target + 2] = gray;
                    out[target + 3] = 0xFF;
                }
                png::ColorType::Indexed => {
                    return Err(SkinError::Unreadable(
                        "indexed PNG could not be expanded".to_owned(),
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// Expands a legacy 64×32 skin: the left arm and left leg are mirrored copies
/// of the right ones, placed in the lower half of the modern layout.
fn expand_legacy(top: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; SKIN_WIDTH * SKIN_HEIGHT * 4];
    out[..64 * 32 * 4].copy_from_slice(top);
    copy_mirrored(top, &mut out, 0, 16, 16, 16, 16, 48);
    copy_mirrored(top, &mut out, 40, 16, 16, 16, 32, 48);
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "source and destination texel rectangles"
)]
fn copy_mirrored(
    src: &[u8],
    dst: &mut [u8],
    sx: usize,
    sy: usize,
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
) {
    for row in 0..h {
        for col in 0..w {
            let from = ((sy + row) * SKIN_WIDTH + (sx + (w - 1 - col))) * 4;
            let to = ((dy + row) * SKIN_WIDTH + (dx + col)) * 4;
            dst[to..to + 4].copy_from_slice(&src[from..from + 4]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(rgba).expect("png data");
        }
        out
    }

    #[test]
    fn decodes_modern_skins_and_extracts_the_face() {
        let mut pixels = vec![0u8; 64 * 64 * 4];
        let put = |pixels: &mut Vec<u8>, x: usize, y: usize, color: [u8; 4]| {
            let i = (y * 64 + x) * 4;
            pixels[i..i + 4].copy_from_slice(&color);
        };
        put(&mut pixels, 8, 8, [10, 20, 30, 255]);
        put(&mut pixels, 40, 8, [200, 100, 50, 128]);
        let png = encode_png(64, 64, &pixels);
        let skin = SkinImage::from_png(&png).expect("valid skin");
        assert_eq!(skin.texel(8, 8), [10, 20, 30, 255]);
        let face = skin.face_rgba();
        assert_eq!(&face[..3], &[105, 60, 40]);
        assert_eq!(face[3], 255);
        assert!(skin.has_hat_layer());
    }

    #[test]
    fn expands_legacy_skins_to_the_modern_layout() {
        let mut pixels = vec![0u8; 64 * 32 * 4];
        let put = |pixels: &mut Vec<u8>, x: usize, y: usize, color: [u8; 4]| {
            let i = (y * 64 + x) * 4;
            pixels[i..i + 4].copy_from_slice(&color);
        };
        put(&mut pixels, 0, 16, [1, 2, 3, 255]);
        put(&mut pixels, 15, 16, [4, 5, 6, 255]);
        let png = encode_png(64, 32, &pixels);
        let skin = SkinImage::from_png(&png).expect("legacy skin");
        // Mirrored into the left leg box.
        assert_eq!(skin.texel(31, 48), [1, 2, 3, 255]);
        assert_eq!(skin.texel(16, 48), [4, 5, 6, 255]);
    }

    #[test]
    fn rejects_non_png_and_wrong_sizes() {
        assert_eq!(SkinImage::from_png(b"not a png"), Err(SkinError::NotPng));
        let small = encode_png(32, 32, &vec![0u8; 32 * 32 * 4]);
        assert_eq!(
            SkinImage::from_png(&small),
            Err(SkinError::InvalidDimensions(32, 32))
        );
        let huge = encode_png(64, 64, &vec![0u8; 64 * 64 * 4]);
        assert!(huge.len() <= MAX_SKIN_BYTES);
    }

    #[test]
    fn default_skins_are_steve_and_alex_with_opaque_faces() {
        let steve = SkinImage::default_skin(SkinModel::Classic);
        assert!(steve.face_rgba().chunks(4).all(|px| px[3] == 255));
        assert!(!steve.has_hat_layer());
        let alex = SkinImage::default_skin(SkinModel::Slim);
        assert!(alex.face_rgba().chunks(4).all(|px| px[3] == 255));
        assert!(alex.has_hat_layer());
        assert_ne!(steve.face_rgba(), alex.face_rgba());
        assert_eq!(SkinImage::default_skin(SkinModel::Slim), SkinImage::alex());

        // Torso textures keep their clothing colors: teal shirt for Steve,
        // green tunic with belt and buckle for Alex, hair on Alex's back.
        assert_eq!(steve.texel(24, 26), [0x00, 0xA8, 0xA8, 0xFF]);
        assert_eq!(steve.texel(5, 26), [0x3D, 0x3D, 0x9E, 0xFF]);
        assert_eq!(steve.texel(5, 30), [0x50, 0x50, 0x50, 0xFF]);
        assert_eq!(alex.texel(24, 22), [0x57, 0xA6, 0x4E, 0xFF]);
        assert_eq!(alex.texel(21, 28), [0x8A, 0x5A, 0x2B, 0xFF]);
        assert_eq!(alex.texel(24, 29), [0xD9, 0xB2, 0x5B, 0xFF]);
        assert_eq!(alex.texel(36, 21), [0xD8, 0x76, 0x26, 0xFF]);
    }
}
