//! Minecraft skin textures: PNG validation, legacy conversion and face extraction.
//!
//! A skin is always normalized to a 64×64 RGBA buffer. The 3D viewer and the
//! head avatars read texels from here, so every account shares the same rules.

use std::fmt;
use std::io::Cursor;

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

    /// A small original placeholder skin (dark hair, teal shirt) used until a
    /// real skin is available.
    pub fn placeholder() -> Self {
        let mut pixels = vec![0u8; SKIN_WIDTH * SKIN_HEIGHT * 4];
        paint_head(&mut pixels);
        paint_body(&mut pixels);
        paint_limbs(&mut pixels);
        Self { pixels }
    }
}

const PLACEHOLDER_FACE: [[(u8, u8, u8); 8]; 8] = [
    [(0x3A, 0x2A, 0x22); 8],
    [(0x3A, 0x2A, 0x22); 8],
    [
        (0x3A, 0x2A, 0x22),
        (0x3A, 0x2A, 0x22),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0x3A, 0x2A, 0x22),
        (0x3A, 0x2A, 0x22),
    ],
    [(0xC6, 0x96, 0x76); 8],
    [
        (0xC6, 0x96, 0x76),
        (0xF2, 0xF2, 0xF2),
        (0x4D, 0x3E, 0x8F),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xF2, 0xF2, 0xF2),
        (0x4D, 0x3E, 0x8F),
        (0xC6, 0x96, 0x76),
    ],
    [
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xB0, 0x7F, 0x62),
        (0xB0, 0x7F, 0x62),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
    ],
    [
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
        (0x7A, 0x4F, 0x45),
        (0x7A, 0x4F, 0x45),
        (0x7A, 0x4F, 0x45),
        (0x7A, 0x4F, 0x45),
        (0xC6, 0x96, 0x76),
        (0xC6, 0x96, 0x76),
    ],
    [(0xC6, 0x96, 0x76); 8],
];

fn paint(pixels: &mut [u8], x: usize, y: usize, w: usize, h: usize, color: [u8; 4]) {
    for row in y..y + h {
        for col in x..x + w {
            let index = (row * SKIN_WIDTH + col) * 4;
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
}

fn paint_head(pixels: &mut [u8]) {
    let hair = [0x3A, 0x2A, 0x22, 0xFF];
    let skin = [0xC6, 0x96, 0x76, 0xFF];
    paint(pixels, 8, 0, 8, 8, hair);
    paint(pixels, 16, 0, 8, 8, skin);
    paint(pixels, 0, 8, 8, 8, hair);
    paint(pixels, 8, 8, 8, 8, skin);
    paint(pixels, 16, 8, 8, 8, hair);
    paint(pixels, 24, 8, 8, 8, hair);
    for (row, colors) in PLACEHOLDER_FACE.iter().enumerate() {
        for (col, color) in colors.iter().enumerate() {
            let index = ((8 + row) * SKIN_WIDTH + 8 + col) * 4;
            pixels[index] = color.0;
            pixels[index + 1] = color.1;
            pixels[index + 2] = color.2;
            pixels[index + 3] = 0xFF;
        }
    }
}

fn paint_body(pixels: &mut [u8]) {
    let shirt = [0x3E, 0x7C, 0x8C, 0xFF];
    paint(pixels, 20, 16, 8, 4, shirt);
    paint(pixels, 28, 16, 8, 4, shirt);
    paint(pixels, 16, 20, 4, 12, shirt);
    paint(pixels, 20, 20, 8, 12, shirt);
    paint(pixels, 28, 20, 4, 12, shirt);
    paint(pixels, 32, 20, 8, 12, shirt);
}

fn paint_limbs(pixels: &mut [u8]) {
    let sleeve = [0x34, 0x69, 0x77, 0xFF];
    let pants = [0x2E, 0x3A, 0x59, 0xFF];
    let shoes = [0x24, 0x24, 0x28, 0xFF];
    for (x, y) in [(44, 16), (36, 48)] {
        paint(pixels, x, y, 4, 4, sleeve);
        paint(pixels, x - 4, y + 4, 16, 12, sleeve);
    }
    for (x, y) in [(0, 16), (16, 48)] {
        paint(pixels, x + 4, y, 4, 4, pants);
        paint(pixels, x, y + 4, 16, 12, pants);
        paint(pixels, x, y + 11, 16, 5, shoes);
    }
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
    fn placeholder_skin_is_valid_and_opaque_on_the_face() {
        let skin = SkinImage::placeholder();
        let face = skin.face_rgba();
        assert!(face.chunks(4).all(|px| px[3] == 255));
        assert!(!skin.has_hat_layer());
    }
}
