//! The voxel dusk landscape drawn behind the interface.
//!
//! Everything is generated procedurally and cached as geometry, so the window
//! stays crisp at any DPI, needs no image assets and only redraws when the
//! window size changes.

use iced::border::Radius;
use iced::widget::canvas::{self, Cache, Frame, Geometry, Path, gradient};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse};

use crate::app::Message;
use crate::motion::mix;
use crate::styles;

const SKY_TOP: Color = Color::from_rgb8(0x05, 0x08, 0x0A);
const SKY_MID: Color = Color::from_rgb8(0x08, 0x10, 0x14);
const SKY_LOW: Color = Color::from_rgb8(0x12, 0x1D, 0x1D);
const SKY_HAZE: Color = Color::from_rgb8(0x2B, 0x2F, 0x27);
const SUN: Color = Color::from_rgb8(0xF2, 0xC4, 0x82);
const SUN_CORE: Color = Color::from_rgb8(0xFA, 0xDD, 0xA6);
const FAR_BODY: Color = Color::from_rgb8(0x11, 0x1C, 0x1E);
const MID_BODY: Color = Color::from_rgb8(0x0B, 0x13, 0x15);
const NEAR_BODY: Color = Color::from_rgb8(0x07, 0x0D, 0x0E);
const TREE_BODY: Color = Color::from_rgb8(0x05, 0x0A, 0x0B);
const GROUND: Color = Color::from_rgb8(0x05, 0x08, 0x09);

/// Peaks as `(x, height_in_cells, slope_in_cells_per_width)`.
type Peaks = &'static [(f32, f32, f32)];

const FAR_PEAKS: Peaks = &[
    (0.03, 4.6, 7.5),
    (0.15, 6.8, 9.0),
    (0.33, 2.6, 5.0),
    (0.55, 1.7, 4.0),
    (0.72, 2.3, 5.0),
    (0.86, 7.2, 10.0),
    (0.985, 4.8, 9.0),
];
const MID_PEAKS: Peaks = &[
    (0.0, 3.6, 6.5),
    (0.13, 2.3, 6.0),
    (0.30, 1.8, 5.0),
    (0.68, 1.4, 4.0),
    (0.84, 1.9, 5.0),
    (0.97, 3.9, 7.5),
];
const NEAR_PEAKS: Peaks = &[
    (0.0, 2.4, 5.0),
    (0.10, 1.5, 6.0),
    (0.24, 1.0, 5.0),
    (0.62, 0.9, 4.0),
    (0.80, 1.5, 5.5),
    (0.93, 3.0, 7.0),
    (1.0, 2.6, 6.0),
];
/// Spruce silhouettes `(x, height_in_cells)` standing on the near ridge.
const TREES: &[(f32, f32)] = &[
    (0.045, 4.6),
    (0.086, 3.5),
    (0.136, 5.5),
    (0.184, 3.1),
    (0.224, 2.5),
    (0.800, 2.7),
    (0.846, 3.9),
    (0.896, 5.0),
    (0.940, 3.3),
    (0.976, 4.3),
];

/// Background widget state: cached scene geometry.
#[derive(Default)]
pub struct SceneState {
    cache: Cache,
}

/// Static voxel dusk scene with an entrance fade.
pub struct DuskScene {
    /// 0..1 entrance opacity of the scene.
    pub appear: f32,
}

impl canvas::Program<Message> for DuskScene {
    type State = SceneState;

    fn draw(
        &self,
        state: &SceneState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let base = state.cache.draw(renderer, bounds.size(), draw_scene);
        let mut overlay = Frame::new(renderer, bounds.size());
        let darkness = 1.0 - self.appear.clamp(0.0, 1.0);
        if darkness > 0.001 {
            overlay.fill_rectangle(
                Point::ORIGIN,
                bounds.size(),
                Color {
                    a: darkness,
                    ..styles::BG
                },
            );
        }
        vec![base, overlay.into_geometry()]
    }
}

fn draw_scene(frame: &mut Frame) {
    let width = frame.width();
    let height = frame.height();
    let horizon = height * 0.60;
    let cell = (width / 60.0).max(8.0);
    let unit = (height / 640.0).max(0.6);

    sky(frame, width, horizon, cell);
    stars(frame, width, horizon, cell);
    sun(frame, width, horizon, cell);
    ridge(
        frame,
        width,
        height,
        &Ridge {
            peaks: FAR_PEAKS,
            cell,
            base_y: horizon + cell * 0.5,
            quantize: 0.5,
            body: FAR_BODY,
            rim: mix(FAR_BODY, SUN, 0.09),
            rim_height: 1.5 * unit,
        },
    );
    ridge(
        frame,
        width,
        height,
        &Ridge {
            peaks: MID_PEAKS,
            cell,
            base_y: horizon + cell * 2.4,
            quantize: 0.5,
            body: MID_BODY,
            rim: mix(MID_BODY, SUN, 0.055),
            rim_height: 1.3 * unit,
        },
    );
    let near_base = horizon + cell * 4.9;
    ridge(
        frame,
        width,
        height,
        &Ridge {
            peaks: NEAR_PEAKS,
            cell,
            base_y: near_base,
            quantize: 0.5,
            body: NEAR_BODY,
            rim: mix(NEAR_BODY, SUN, 0.04),
            rim_height: 1.2 * unit,
        },
    );
    center_scrim(frame, width, height);
    let tree_rim = mix(TREE_BODY, SUN, 0.06);
    for &(x_frac, height_cells) in TREES {
        let ground = near_base - ridge_level(x_frac, NEAR_PEAKS, 0.5) * cell + 2.0;
        tree(
            frame,
            width * x_frac,
            ground,
            cell,
            height_cells,
            tree_rim,
            unit,
        );
    }
    ground(frame, width, height, cell);
    vignette(frame, width, height);
}

fn sky(frame: &mut Frame, width: f32, horizon: f32, cell: f32) {
    let linear = gradient::Linear::new(Point::ORIGIN, Point::new(0.0, horizon))
        .add_stop(0.0, SKY_TOP)
        .add_stop(0.52, SKY_MID)
        .add_stop(0.84, SKY_LOW)
        .add_stop(1.0, SKY_HAZE);
    frame.fill_rectangle(
        Point::ORIGIN,
        Size::new(width, horizon + cell * 10.0),
        linear,
    );
}

fn stars(frame: &mut Frame, width: f32, horizon: f32, cell: f32) {
    let mut rng = Rng::new(0x51F3_A7C1);
    for _ in 0..34 {
        let x = (rng.unit() * width / cell).floor() * cell;
        let y = rng.unit().powf(1.3) * horizon * 0.72;
        let size = if rng.unit() < 0.22 {
            cell * 0.22
        } else {
            cell * 0.13
        };
        let brightness = 0.08 + rng.unit() * 0.26;
        frame.fill_rectangle(
            Point::new(x, y),
            Size::new(size.max(1.5), size.max(1.5)),
            Color::from_rgba(0.84, 0.90, 0.88, brightness),
        );
    }
}

fn sun(frame: &mut Frame, width: f32, horizon: f32, cell: f32) {
    let sun_size = cell * 3.3;
    let center = Point::new(width * 0.775, horizon - cell * 1.15);
    // Blocky halo: a handful of translucent squares, not a soft radial glow.
    for (factor, alpha) in [
        (4.2_f32, 0.018_f32),
        (2.9, 0.028),
        (2.0, 0.042),
        (1.35, 0.070),
    ] {
        let side = sun_size * factor;
        let halo = Path::rounded_rectangle(
            Point::new(center.x - side * 0.5, center.y - side * 0.5),
            Size::new(side, side),
            Radius::from(sun_size * 0.10),
        );
        frame.fill(&halo, Color { a: alpha, ..SUN });
    }
    let disc = Path::rounded_rectangle(
        Point::new(center.x - sun_size * 0.5, center.y - sun_size * 0.5),
        Size::new(sun_size, sun_size),
        Radius::from(sun_size * 0.06),
    );
    frame.fill(&disc, Color { a: 0.94, ..SUN });
    let core = sun_size * 0.46;
    let core_path = Path::rounded_rectangle(
        Point::new(center.x - core * 0.5, center.y - core * 0.5),
        Size::new(core, core),
        Radius::from(core * 0.06),
    );
    frame.fill(
        &core_path,
        Color {
            a: 0.32,
            ..SUN_CORE
        },
    );
}

struct Ridge {
    peaks: Peaks,
    cell: f32,
    base_y: f32,
    quantize: f32,
    body: Color,
    rim: Color,
    rim_height: f32,
}

fn ridge_level(x_frac: f32, peaks: Peaks, quantize: f32) -> f32 {
    let raw = peaks
        .iter()
        .map(|&(px, height, slope)| (height - (x_frac - px).abs() * slope).max(0.0))
        .fold(0.0_f32, f32::max);
    ((raw / quantize).round() * quantize).max(quantize)
}

fn ridge(frame: &mut Frame, width: f32, height: f32, ridge: &Ridge) {
    let columns = (width / ridge.cell).round().max(1.0);
    let column_width = width / columns;
    let mut x = 0.0_f32;
    while x < width - column_width * 0.5 {
        let center = (x + column_width * 0.5) / width;
        let level = ridge_level(center, ridge.peaks, ridge.quantize) * ridge.cell;
        let top = ridge.base_y - level;
        frame.fill_rectangle(
            Point::new(x, top),
            Size::new(column_width + 0.4, height - top),
            ridge.body,
        );
        frame.fill_rectangle(
            Point::new(x, top),
            Size::new(column_width + 0.4, ridge.rim_height),
            ridge.rim,
        );
        x += column_width;
    }
}

fn tree(
    frame: &mut Frame,
    x: f32,
    ground_y: f32,
    cell: f32,
    height_cells: f32,
    rim: Color,
    unit: f32,
) {
    let total_height = height_cells * cell;
    let trunk_width = (cell * 0.26).max(2.0);
    let trunk_height = total_height * 0.24;
    frame.fill_rectangle(
        Point::new(x - trunk_width * 0.5, ground_y - trunk_height),
        Size::new(trunk_width, trunk_height + 3.0),
        TREE_BODY,
    );
    let layers: u8 = 5;
    let foliage_bottom = ground_y - trunk_height * 0.65;
    let foliage_height = foliage_bottom - (ground_y - total_height);
    let layer_height = foliage_height / f32::from(layers);
    for layer in 0..layers {
        let t = f32::from(layer) / f32::from(layers - 1);
        let layer_width = cell * (2.5 - 1.75 * t);
        let y = foliage_bottom - layer_height * (f32::from(layer) + 1.0);
        let x0 = x - layer_width * 0.5;
        frame.fill_rectangle(
            Point::new(x0, y),
            Size::new(layer_width, layer_height + 0.6),
            TREE_BODY,
        );
        frame.fill_rectangle(
            Point::new(x0 + layer_width * 0.12, y),
            Size::new(layer_width * 0.76, (1.3 * unit).max(1.0)),
            rim,
        );
    }
    let tip_width = cell * 0.5;
    frame.fill_rectangle(
        Point::new(
            x - tip_width * 0.5,
            ground_y - total_height - layer_height * 0.2,
        ),
        Size::new(tip_width, layer_height * 0.5),
        TREE_BODY,
    );
}

fn ground(frame: &mut Frame, width: f32, height: f32, cell: f32) {
    let ground_y = height * 0.875;
    frame.fill_rectangle(
        Point::new(0.0, ground_y),
        Size::new(width, height - ground_y),
        GROUND,
    );
    // Grass tufts only on the flanks: the center stays a quiet dark plane.
    let mut rng = Rng::new(0x2C1B_3E4D);
    let tuft_width = (cell * 0.18).max(2.0);
    for cluster in 0..16 {
        let flank = if cluster % 2 == 0 {
            rng.unit() * width * 0.26
        } else {
            width * (0.74 + rng.unit() * 0.26)
        };
        let base_x = (flank / cell).floor() * cell;
        let blades: u8 = if rng.unit() < 0.5 { 2 } else { 3 };
        let mut offset = 0.0_f32;
        for _ in 0..blades {
            let tall = 1.0 + (rng.unit() * 2.5).floor();
            let blade_height = cell * 0.09 * tall;
            let alpha = 0.05 + rng.unit() * 0.05;
            frame.fill_rectangle(
                Point::new(base_x + offset, ground_y - blade_height),
                Size::new(tuft_width, blade_height + 1.0),
                Color::from_rgba(0.55, 0.75, 0.62, alpha),
            );
            offset += tuft_width + 1.0;
        }
    }
}

/// Soft dark veil behind the central action; keeps text legible over the skyline.
fn center_scrim(frame: &mut Frame, width: f32, height: f32) {
    let start = height * 0.38;
    let end = height * 0.78;
    let veil = gradient::Linear::new(Point::new(0.0, start), Point::new(0.0, end))
        .add_stop(
            0.0,
            Color {
                a: 0.0,
                ..styles::BG
            },
        )
        .add_stop(
            0.42,
            Color {
                a: 0.16,
                ..styles::BG
            },
        )
        .add_stop(
            0.62,
            Color {
                a: 0.16,
                ..styles::BG
            },
        )
        .add_stop(
            1.0,
            Color {
                a: 0.0,
                ..styles::BG
            },
        );
    frame.fill_rectangle(Point::new(0.0, start), Size::new(width, end - start), veil);
}

fn vignette(frame: &mut Frame, width: f32, height: f32) {
    // Bottom: melts the landscape into the footer.
    let fade_start = height * 0.64;
    let bottom = gradient::Linear::new(Point::new(0.0, fade_start), Point::new(0.0, height))
        .add_stop(
            0.0,
            Color {
                a: 0.0,
                ..styles::BG
            },
        )
        .add_stop(
            1.0,
            Color {
                a: 0.86,
                ..styles::BG
            },
        );
    frame.fill_rectangle(
        Point::new(0.0, fade_start),
        Size::new(width, height - fade_start),
        bottom,
    );
    // Top: keeps the title bar quiet.
    let top = gradient::Linear::new(Point::ORIGIN, Point::new(0.0, 84.0))
        .add_stop(
            0.0,
            Color {
                a: 0.66,
                ..styles::BG
            },
        )
        .add_stop(
            1.0,
            Color {
                a: 0.0,
                ..styles::BG
            },
        );
    frame.fill_rectangle(Point::ORIGIN, Size::new(width, 84.0), top);
    // Sides: a soft vignette built from thin strips.
    let strips: u8 = 12;
    let strip_width = width * 0.10 / f32::from(strips);
    for index in 0..strips {
        let slot = f32::from(index);
        let t = 1.0 - (slot + 0.5) / f32::from(strips);
        let alpha = 0.18 * t * t;
        let color = Color {
            a: alpha,
            ..styles::BG
        };
        frame.fill_rectangle(
            Point::new(slot * strip_width, 0.0),
            Size::new(strip_width + 0.5, height),
            color,
        );
        frame.fill_rectangle(
            Point::new(width - (slot + 1.0) * strip_width, 0.0),
            Size::new(strip_width + 0.5, height),
            color,
        );
    }
}

/// Tiny deterministic xorshift generator so the scene is identical on every run.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a 24-bit sample is exactly representable in f32"
    )]
    fn unit(&mut self) -> f32 {
        (self.next() & 0x00FF_FFFF) as f32 / 16_777_216.0
    }
}
