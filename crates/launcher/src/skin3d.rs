//! Software 3D skin viewer.
//!
//! A small native rasterizer for the Minecraft player model (head, body, arms,
//! legs plus the second layer) with the standard 64×64 skin layout. It renders
//! into an RGBA buffer that the panel shows as an `iced` image, so there is no
//! WebGL/JS dependency and only one renderer exists for the whole launcher.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::too_many_arguments,
    reason = "software rasterizer: bounded pixel/screen conversions and the Minecraft box model live together"
)]

use std::f32::consts::TAU;

use launcraft_core::{SkinImage, SkinModel};

const BUFFER_WIDTH: u32 = 272;
const BUFFER_HEIGHT: u32 = 316;
const DEFAULT_DISTANCE: f32 = 70.0;
const FOV_RADIANS: f32 = 0.55;
const TARGET_Y: f32 = 17.2;

/// Orbit camera of the viewer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerCamera {
    /// Horizontal orbit angle in radians (0 looks straight at the front).
    pub yaw: f32,
    /// Vertical orbit angle in radians, limited by the viewer gestures.
    pub pitch: f32,
    /// Zoom multiplier (1.0 is the default framing).
    pub zoom: f32,
}

impl Default for ViewerCamera {
    fn default() -> Self {
        Self {
            yaw: 0.42,
            pitch: 0.10,
            zoom: 1.0,
        }
    }
}

impl ViewerCamera {
    /// Limits pitch and zoom to comfortable ranges.
    pub fn clamped(self) -> Self {
        Self {
            yaw: self.yaw,
            pitch: self.pitch.clamp(-0.42, 0.55),
            zoom: self.zoom.clamp(0.62, 1.5),
        }
    }
}

/// Body animation selected in the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewerPose {
    #[default]
    Idle,
    Walk,
    Run,
    Sneak,
}

impl ViewerPose {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Reposo",
            Self::Walk => "Caminar",
            Self::Run => "Correr",
            Self::Sneak => "Agacharse",
        }
    }

    pub const ALL: [Self; 4] = [Self::Idle, Self::Walk, Self::Run, Self::Sneak];

    /// Whether the pose needs a continuous animation clock.
    pub fn is_animated(self) -> bool {
        self != Self::Idle
    }
}

/// A rendered frame ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderOutput {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Everything needed to draw one frame.
pub struct RenderRequest<'a> {
    pub skin: &'a SkinImage,
    pub model: SkinModel,
    pub overlay: bool,
    pub camera: ViewerCamera,
    pub pose: ViewerPose,
    pub time: f32,
    pub glance_x: f32,
    pub glance_y: f32,
}

/// Buffer size as floats, for pointer-to-viewer coordinates.
pub fn buffer_size_f32() -> (f32, f32) {
    (272.0, 316.0)
}

#[derive(Clone, Copy, Default, Debug)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }

    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }

    fn scale(self, factor: f32) -> Self {
        Self::new(self.x * factor, self.y * factor, self.z * factor)
    }

    fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    fn normalized(self) -> Self {
        let length = self.length();
        if length < 1e-6 {
            Self::new(0.0, 1.0, 0.0)
        } else {
            self.scale(1.0 / length)
        }
    }
}

type Mat3 = [Vec3; 3];

fn rot_x(angle: f32) -> Mat3 {
    let (sin, cos) = angle.sin_cos();
    [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, cos, sin),
        Vec3::new(0.0, -sin, cos),
    ]
}

fn rot_y(angle: f32) -> Mat3 {
    let (sin, cos) = angle.sin_cos();
    [
        Vec3::new(cos, 0.0, -sin),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(sin, 0.0, cos),
    ]
}

fn rot_z(angle: f32) -> Mat3 {
    let (sin, cos) = angle.sin_cos();
    [
        Vec3::new(cos, sin, 0.0),
        Vec3::new(-sin, cos, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ]
}

fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    [mat_apply(a, b[0]), mat_apply(a, b[1]), mat_apply(a, b[2])]
}

fn mat_apply(m: &Mat3, v: Vec3) -> Vec3 {
    Vec3::new(
        m[0].x * v.x + m[1].x * v.y + m[2].x * v.z,
        m[0].y * v.x + m[1].y * v.y + m[2].y * v.z,
        m[0].z * v.x + m[1].z * v.y + m[2].z * v.z,
    )
}

const IDENTITY: Mat3 = [
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
];

/// A textured quad in world space with its texture rectangle in texels.
struct Quad {
    corners: [Vec3; 4],
    uv: (f32, f32, f32, f32),
    shade: f32,
    overlay: bool,
}

struct Pose {
    left_leg: f32,
    right_leg: f32,
    left_arm: f32,
    right_arm: f32,
    arm_out: f32,
    upper_pitch: f32,
    body_pitch: f32,
    bob: f32,
    drop: f32,
    head_tilt: f32,
}

fn pose_parameters(pose: ViewerPose, time: f32) -> Pose {
    match pose {
        ViewerPose::Idle => {
            let breath = (time * TAU / 2.8).sin();
            Pose {
                left_leg: 0.0,
                right_leg: 0.0,
                left_arm: 0.035 * breath,
                right_arm: -0.035 * breath,
                arm_out: 0.07,
                upper_pitch: 0.0,
                body_pitch: 0.0,
                bob: 0.10 * breath,
                drop: 0.0,
                head_tilt: 0.02 * breath,
            }
        }
        ViewerPose::Walk => {
            let phase = time * TAU / 0.95;
            let swing = phase.sin();
            Pose {
                left_leg: 0.55 * swing,
                right_leg: -0.55 * swing,
                left_arm: -0.42 * swing,
                right_arm: 0.42 * swing,
                arm_out: 0.06,
                upper_pitch: 0.03,
                body_pitch: 0.02,
                bob: 0.35 * (phase * 2.0).sin().abs(),
                drop: 0.0,
                head_tilt: 0.03 * swing,
            }
        }
        ViewerPose::Run => {
            let phase = time * TAU / 0.60;
            let swing = phase.sin();
            Pose {
                left_leg: 0.95 * swing,
                right_leg: -0.95 * swing,
                left_arm: 0.80 * swing - 0.35,
                right_arm: -0.80 * swing - 0.35,
                arm_out: 0.05,
                upper_pitch: 0.30,
                body_pitch: 0.08,
                bob: 0.55 * (phase * 2.0).sin().abs(),
                drop: 0.0,
                head_tilt: -0.15,
            }
        }
        ViewerPose::Sneak => Pose {
            left_leg: 0.0,
            right_leg: 0.0,
            left_arm: -0.38,
            right_arm: -0.38,
            arm_out: 0.05,
            upper_pitch: 0.52,
            body_pitch: 0.0,
            bob: 0.0,
            drop: 3.0,
            head_tilt: -0.25,
        },
    }
}

/// Builds the textured quads of the player model for a pose.
#[expect(
    clippy::many_single_char_names,
    reason = "w/h/d box dimensions and u/v texture coordinates are the standard notation"
)]
fn build_quads(request: &RenderRequest<'_>) -> Vec<Quad> {
    let pose = pose_parameters(request.pose, request.time);
    let slim = request.model == SkinModel::Slim;
    let arm_width = if slim { 3.0 } else { 4.0 };
    let mut quads = Vec::with_capacity(72);

    let upper_matrix = mat_mul(&rot_x(pose.upper_pitch), &IDENTITY);
    let hip = Vec3::new(0.0, 12.0, 0.0);

    let mut push_box = |pivot: Vec3,
                        center: Vec3,
                        size: (f32, f32, f32),
                        uv: (f32, f32),
                        rotation: &Mat3,
                        upper: bool,
                        overlay: bool,
                        inflate: f32| {
        let (w, h, d) = (
            size.0 + inflate * 2.0,
            size.1 + inflate * 2.0,
            size.2 + inflate * 2.0,
        );
        let half = Vec3::new(w * 0.5, h * 0.5, d * 0.5);
        let transform = |corner: Vec3| -> Vec3 {
            let local = corner.add(center);
            let rotated = mat_apply(rotation, local);
            let mut world = pivot.add(rotated);
            if upper {
                let around = world.sub(hip);
                world = hip.add(mat_apply(&upper_matrix, around));
            }
            world.add(Vec3::new(0.0, pose.bob - pose.drop, 0.0))
        };
        // UV rectangles of the six faces, following the vanilla box unwrap.
        // The second layer inflates the geometry, but its texture still lives
        // in the original box-sized rectangles of the overlay region.
        let (u, v) = uv;
        let (uw, uh, ud) = size;
        let faces: [([Vec3; 4], (f32, f32, f32, f32), f32); 6] = [
            (
                [
                    Vec3::new(-half.x, half.y, half.z),
                    Vec3::new(half.x, half.y, half.z),
                    Vec3::new(half.x, -half.y, half.z),
                    Vec3::new(-half.x, -half.y, half.z),
                ],
                (u + ud, v + ud, uw, uh),
                1.0,
            ),
            (
                [
                    Vec3::new(half.x, half.y, -half.z),
                    Vec3::new(-half.x, half.y, -half.z),
                    Vec3::new(-half.x, -half.y, -half.z),
                    Vec3::new(half.x, -half.y, -half.z),
                ],
                (u + ud + uw + ud, v + ud, uw, uh),
                0.80,
            ),
            (
                [
                    Vec3::new(-half.x, half.y, -half.z),
                    Vec3::new(-half.x, half.y, half.z),
                    Vec3::new(-half.x, -half.y, half.z),
                    Vec3::new(-half.x, -half.y, -half.z),
                ],
                (u, v + ud, ud, uh),
                0.88,
            ),
            (
                [
                    Vec3::new(half.x, half.y, half.z),
                    Vec3::new(half.x, half.y, -half.z),
                    Vec3::new(half.x, -half.y, -half.z),
                    Vec3::new(half.x, -half.y, half.z),
                ],
                (u + ud + uw, v + ud, ud, uh),
                0.96,
            ),
            (
                [
                    Vec3::new(-half.x, half.y, -half.z),
                    Vec3::new(half.x, half.y, -half.z),
                    Vec3::new(half.x, half.y, half.z),
                    Vec3::new(-half.x, half.y, half.z),
                ],
                (u + ud, v, uw, ud),
                1.08,
            ),
            (
                [
                    Vec3::new(-half.x, -half.y, half.z),
                    Vec3::new(half.x, -half.y, half.z),
                    Vec3::new(half.x, -half.y, -half.z),
                    Vec3::new(-half.x, -half.y, -half.z),
                ],
                (u + ud + uw, v, uw, ud),
                0.72,
            ),
        ];
        for (corners, uv, shade) in faces {
            quads.push(Quad {
                corners: [
                    transform(corners[0]),
                    transform(corners[1]),
                    transform(corners[2]),
                    transform(corners[3]),
                ],
                uv,
                shade,
                overlay,
            });
        }
    };

    let head_rotation = mat_mul(
        &rot_y(request.glance_x * 0.55),
        &rot_x(pose.head_tilt - request.glance_y * 0.32),
    );
    let right_arm_rotation = mat_mul(&rot_z(pose.arm_out), &rot_x(pose.right_arm));
    let left_arm_rotation = mat_mul(&rot_z(-pose.arm_out), &rot_x(pose.left_arm));
    let right_leg_rotation = rot_x(pose.right_leg);
    let left_leg_rotation = rot_x(pose.left_leg);
    let body_rotation = rot_x(pose.body_pitch);

    let body_pivot = Vec3::new(0.0, 12.0, 0.0);

    push_box(
        body_pivot,
        Vec3::new(0.0, 6.0, 0.0),
        (8.0, 12.0, 4.0),
        (16.0, 16.0),
        &body_rotation,
        true,
        false,
        0.0,
    );
    push_box(
        Vec3::new(0.0, 24.0, 0.0),
        Vec3::new(0.0, 4.0, 0.0),
        (8.0, 8.0, 8.0),
        (0.0, 0.0),
        &head_rotation,
        true,
        false,
        0.0,
    );
    push_box(
        Vec3::new(-(4.0 + arm_width * 0.5), 24.0, 0.0),
        Vec3::new(0.0, -6.0, 0.0),
        (arm_width, 12.0, 4.0),
        (40.0, 16.0),
        &right_arm_rotation,
        true,
        false,
        0.0,
    );
    push_box(
        Vec3::new(4.0 + arm_width * 0.5, 24.0, 0.0),
        Vec3::new(0.0, -6.0, 0.0),
        (arm_width, 12.0, 4.0),
        (32.0, 48.0),
        &left_arm_rotation,
        true,
        false,
        0.0,
    );
    push_box(
        Vec3::new(-2.0, 12.0, 0.0),
        Vec3::new(0.0, -6.0, 0.0),
        (4.0, 12.0, 4.0),
        (0.0, 16.0),
        &right_leg_rotation,
        false,
        false,
        0.0,
    );
    push_box(
        Vec3::new(2.0, 12.0, 0.0),
        Vec3::new(0.0, -6.0, 0.0),
        (4.0, 12.0, 4.0),
        (16.0, 48.0),
        &left_leg_rotation,
        false,
        false,
        0.0,
    );

    if request.overlay {
        push_box(
            body_pivot,
            Vec3::new(0.0, 6.0, 0.0),
            (8.0, 12.0, 4.0),
            (16.0, 32.0),
            &body_rotation,
            true,
            true,
            0.25,
        );
        push_box(
            Vec3::new(0.0, 24.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
            (8.0, 8.0, 8.0),
            (32.0, 0.0),
            &head_rotation,
            true,
            true,
            0.5,
        );
        push_box(
            Vec3::new(-(4.0 + arm_width * 0.5), 24.0, 0.0),
            Vec3::new(0.0, -6.0, 0.0),
            (arm_width, 12.0, 4.0),
            (40.0, 32.0),
            &right_arm_rotation,
            true,
            true,
            0.25,
        );
        push_box(
            Vec3::new(4.0 + arm_width * 0.5, 24.0, 0.0),
            Vec3::new(0.0, -6.0, 0.0),
            (arm_width, 12.0, 4.0),
            (48.0, 48.0),
            &left_arm_rotation,
            true,
            true,
            0.25,
        );
        push_box(
            Vec3::new(-2.0, 12.0, 0.0),
            Vec3::new(0.0, -6.0, 0.0),
            (4.0, 12.0, 4.0),
            (0.0, 32.0),
            &right_leg_rotation,
            false,
            true,
            0.25,
        );
        push_box(
            Vec3::new(2.0, 12.0, 0.0),
            Vec3::new(0.0, -6.0, 0.0),
            (4.0, 12.0, 4.0),
            (0.0, 48.0),
            &left_leg_rotation,
            false,
            true,
            0.25,
        );
    }
    quads
}

/// Soft contact shadow drawn under the feet before the model.
#[expect(
    clippy::too_many_arguments,
    reason = "camera basis passed to the screen-space ellipse"
)]
fn draw_shadow(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    eye: &Vec3,
    forward: &Vec3,
    right: &Vec3,
    up: &Vec3,
    focal: f32,
    center_x: f32,
    center_y: f32,
) {
    for (radius_x, radius_z, strength) in [(9.5_f32, 6.5_f32, 0.34_f32), (6.0, 4.0, 0.22)] {
        let center = Vec3::new(0.0, 0.05, 0.0);
        let relative = center.sub(*eye);
        let depth = relative.dot(*forward);
        if depth < 1.0 {
            continue;
        }
        let screen_x = center_x + relative.dot(*right) * focal / depth;
        let screen_y = center_y - relative.dot(*up) * focal / depth;
        let rx = radius_x * focal / depth;
        let ry = radius_z * focal / depth * 0.55 + rx * 0.22;
        let x0 = (screen_x - rx).floor().max(0.0) as u32;
        let x1 = (screen_x + rx).ceil().min(width as f32 - 1.0) as u32;
        let y0 = (screen_y - ry).floor().max(0.0) as u32;
        let y1 = (screen_y + ry).ceil().min(height as f32 - 1.0) as u32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let dx = (x as f32 + 0.5 - screen_x) / rx.max(0.01);
                let dy = (y as f32 + 0.5 - screen_y) / ry.max(0.01);
                let distance = (dx * dx + dy * dy).sqrt();
                if distance >= 1.0 {
                    continue;
                }
                let alpha = (1.0 - distance).powi(2) * strength;
                let index = ((y * width + x) * 4) as usize;
                pixels[index + 3] = (f32::from(pixels[index + 3]) + alpha * 255.0).min(255.0) as u8;
            }
        }
    }
}
/// Renders the player model into a transparent RGBA buffer.
pub fn render(request: &RenderRequest<'_>) -> RenderOutput {
    let (width, height) = (BUFFER_WIDTH, BUFFER_HEIGHT);
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let mut depth = vec![0.0_f32; (width * height) as usize];

    let camera = request.camera.clamped();
    let distance = DEFAULT_DISTANCE * camera.zoom;
    let target = Vec3::new(0.0, TARGET_Y, 0.0);
    let eye = target.add(Vec3::new(
        camera.yaw.sin() * camera.pitch.cos() * distance,
        camera.pitch.sin() * distance,
        camera.yaw.cos() * camera.pitch.cos() * distance,
    ));
    let forward = target.sub(eye).normalized();
    let right = forward.cross(Vec3::new(0.0, 1.0, 0.0)).normalized();
    let up = right.cross(forward);
    let focal = (height as f32 * 0.5) / (FOV_RADIANS * 0.5).tan();
    let (cx, cy) = (width as f32 * 0.5, height as f32 * 0.5);

    // Soft contact shadow under the feet.
    draw_shadow(
        &mut pixels,
        width,
        height,
        &eye,
        &forward,
        &right,
        &up,
        focal,
        cx,
        cy,
    );

    let light = Vec3::new(-0.35, 0.82, 0.45).normalized();
    let project = |point: Vec3| -> Option<(f32, f32, f32)> {
        let relative = point.sub(eye);
        let z = relative.dot(forward);
        if z < 1.0 {
            return None;
        }
        let x = cx + relative.dot(right) * focal / z;
        let y = cy - relative.dot(up) * focal / z;
        Some((x, y, z))
    };

    for quad in build_quads(request) {
        let edge_a = quad.corners[1].sub(quad.corners[0]);
        let edge_b = quad.corners[3].sub(quad.corners[0]);
        let normal = edge_a.cross(edge_b).normalized();
        let diffuse = normal.dot(light).max(0.0);
        let brightness = (0.62 + 0.45 * diffuse) * quad.shade;
        let Some(p0) = project(quad.corners[0]) else {
            continue;
        };
        let Some(p1) = project(quad.corners[1]) else {
            continue;
        };
        let Some(p2) = project(quad.corners[2]) else {
            continue;
        };
        let Some(p3) = project(quad.corners[3]) else {
            continue;
        };
        let (u0, v0, tu, tv) = quad.uv;
        let texture = [
            (p0, (u0, v0)),
            (p1, (u0 + tu, v0)),
            (p2, (u0 + tu, v0 + tv)),
            (p3, (u0, v0 + tv)),
        ];
        let mut draw_triangle = |a: (f32, f32, f32, f32, f32),
                                 b: (f32, f32, f32, f32, f32),
                                 c: (f32, f32, f32, f32, f32),
                                 exclusive: Option<usize>| {
            raster_triangle(
                &mut pixels,
                &mut depth,
                width,
                height,
                a,
                b,
                c,
                request.skin,
                brightness,
                quad.overlay,
                exclusive,
            );
        };
        let vertex = |index: usize| -> (f32, f32, f32, f32, f32) {
            let (x, y, z) = texture[index].0;
            (x, y, z, texture[index].1.0, texture[index].1.1)
        };
        draw_triangle(vertex(0), vertex(1), vertex(2), None);
        draw_triangle(vertex(0), vertex(2), vertex(3), Some(2));
    }

    RenderOutput {
        width,
        height,
        pixels,
    }
}

#[expect(
    clippy::many_single_char_names,
    reason = "edge functions and texture coordinates use the usual short math names"
)]
fn raster_triangle(
    pixels: &mut [u8],
    depth: &mut [f32],
    width: u32,
    height: u32,
    first: (f32, f32, f32, f32, f32),
    mut second: (f32, f32, f32, f32, f32),
    mut third: (f32, f32, f32, f32, f32),
    skin: &SkinImage,
    brightness: f32,
    overlay: bool,
    exclusive: Option<usize>,
) {
    let edge = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| -> f32 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let mut area = edge((first.0, first.1), (second.0, second.1), (third.0, third.1));
    if area.abs() < 1e-4 {
        return;
    }
    // Keep positive orientation; remember whether the exclusive edge moved.
    let mut exclusive = exclusive;
    if area < 0.0 {
        std::mem::swap(&mut second, &mut third);
        area = -area;
        exclusive = match exclusive {
            Some(1) => Some(2),
            Some(2) => Some(1),
            other => other,
        };
    }
    let min_x = first.0.min(second.0).min(third.0).floor().max(0.0) as u32;
    let max_x = first
        .0
        .max(second.0)
        .max(third.0)
        .ceil()
        .min(width as f32 - 1.0) as u32;
    let min_y = first.1.min(second.1).min(third.1).floor().max(0.0) as u32;
    let max_y = first
        .1
        .max(second.1)
        .max(third.1)
        .ceil()
        .min(height as f32 - 1.0) as u32;
    if max_x < min_x || max_y < min_y {
        return;
    }
    let inv_area = 1.0 / area;
    let inv_w = [
        1.0 / first.2.max(0.01),
        1.0 / second.2.max(0.01),
        1.0 / third.2.max(0.01),
    ];
    for py in min_y..=max_y {
        let y = py as f32 + 0.5;
        for px in min_x..=max_x {
            let x = px as f32 + 0.5;
            let e0 = edge((second.0, second.1), (third.0, third.1), (x, y));
            let e1 = edge((third.0, third.1), (first.0, first.1), (x, y));
            let e2 = edge((first.0, first.1), (second.0, second.1), (x, y));
            let bary = [e0 * inv_area, e1 * inv_area, e2 * inv_area];
            if bary.iter().any(|value| *value < 0.0) {
                continue;
            }
            if let Some(index) = exclusive
                && bary[index] <= 0.0
            {
                continue;
            }
            let inv_z = bary[0] * inv_w[0] + bary[1] * inv_w[1] + bary[2] * inv_w[2];
            if inv_z <= 0.0 {
                continue;
            }
            let index = (py * width + px) as usize;
            if inv_z <= depth[index] {
                continue;
            }
            let z = 1.0 / inv_z;
            let u = (bary[0] * first.3 * inv_w[0]
                + bary[1] * second.3 * inv_w[1]
                + bary[2] * third.3 * inv_w[2])
                * z;
            let v = (bary[0] * first.4 * inv_w[0]
                + bary[1] * second.4 * inv_w[1]
                + bary[2] * third.4 * inv_w[2])
                * z;
            let tx = (u.floor() as i32).clamp(0, 63) as usize;
            let ty = (v.floor() as i32).clamp(0, 63) as usize;
            let texel = skin.texel(tx, ty);
            let alpha = f32::from(texel[3]) / 255.0;
            if alpha <= 0.0 {
                continue;
            }
            let pixel = index * 4;
            let shaded = [
                (f32::from(texel[0]) * brightness).min(255.0),
                (f32::from(texel[1]) * brightness).min(255.0),
                (f32::from(texel[2]) * brightness).min(255.0),
            ];
            if alpha >= 0.999 || !overlay {
                pixels[pixel] = shaded[0] as u8;
                pixels[pixel + 1] = shaded[1] as u8;
                pixels[pixel + 2] = shaded[2] as u8;
                pixels[pixel + 3] = 255;
                depth[index] = inv_z;
            } else {
                let dst_a = f32::from(pixels[pixel + 3]) / 255.0;
                let out_a = alpha + dst_a * (1.0 - alpha);
                if out_a <= 0.0 {
                    continue;
                }
                for channel in 0..3 {
                    let dst = f32::from(pixels[pixel + channel]);
                    let value = (shaded[channel] * alpha + dst * dst_a * (1.0 - alpha)) / out_a;
                    pixels[pixel + channel] = value.round().clamp(0.0, 255.0) as u8;
                }
                pixels[pixel + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn render_default(skin: &SkinImage, model: SkinModel) -> RenderOutput {
        render(&RenderRequest {
            skin,
            model,
            overlay: false,
            camera: ViewerCamera::default(),
            pose: ViewerPose::Idle,
            time: 0.0,
            glance_x: 0.0,
            glance_y: 0.0,
        })
    }

    #[test]
    fn renders_opaque_pixels_on_a_transparent_background() {
        let skin = SkinImage::default_skin(SkinModel::Classic);
        let output = render_default(&skin, SkinModel::Classic);
        assert_eq!(output.width, BUFFER_WIDTH);
        assert_eq!(output.height, BUFFER_HEIGHT);
        assert_eq!(
            output.pixels.len(),
            (BUFFER_WIDTH * BUFFER_HEIGHT * 4) as usize
        );
        // Corners stay transparent.
        assert_eq!(output.pixels[3], 0);
        let opaque = output.pixels.chunks(4).filter(|px| px[3] == 255).count();
        assert!(
            opaque > 15_000,
            "expected a visible character, got {opaque} opaque pixels"
        );
        assert!(opaque < (BUFFER_WIDTH * BUFFER_HEIGHT) as usize / 2);
    }

    #[test]
    fn renders_are_deterministic_and_respond_to_pose_and_camera() {
        let skin = SkinImage::default_skin(SkinModel::Classic);
        let first = render_default(&skin, SkinModel::Classic);
        let second = render_default(&skin, SkinModel::Classic);
        assert_eq!(first.pixels, second.pixels);

        let walking = render(&RenderRequest {
            skin: &skin,
            model: SkinModel::Classic,
            overlay: false,
            camera: ViewerCamera::default(),
            pose: ViewerPose::Walk,
            time: 0.3,
            glance_x: 0.0,
            glance_y: 0.0,
        });
        assert_ne!(first.pixels, walking.pixels);

        let turned = render(&RenderRequest {
            skin: &skin,
            model: SkinModel::Classic,
            overlay: false,
            camera: ViewerCamera {
                yaw: -0.9,
                ..ViewerCamera::default()
            },
            pose: ViewerPose::Idle,
            time: 0.0,
            glance_x: 0.0,
            glance_y: 0.0,
        });
        assert_ne!(first.pixels, turned.pixels);
    }

    #[test]
    fn slim_models_use_narrower_arms() {
        let skin = SkinImage::default_skin(SkinModel::Classic);
        let classic = render_default(&skin, SkinModel::Classic);
        let slim = render_default(&skin, SkinModel::Slim);
        assert_ne!(classic.pixels, slim.pixels);
        let classic_opaque = classic.pixels.chunks(4).filter(|px| px[3] > 200).count();
        let slim_opaque = slim.pixels.chunks(4).filter(|px| px[3] > 200).count();
        assert!(classic_opaque > slim_opaque);
    }

    #[test]
    fn overlay_boxes_keep_the_original_uv_rectangles() {
        let skin = SkinImage::default_skin(SkinModel::Slim);
        let quads = build_quads(&RenderRequest {
            skin: &skin,
            model: SkinModel::Slim,
            overlay: true,
            camera: ViewerCamera::default(),
            pose: ViewerPose::Idle,
            time: 0.0,
            glance_x: 0.0,
            glance_y: 0.0,
        });
        let overlay: Vec<(f32, f32, f32, f32)> = quads
            .iter()
            .filter(|quad| quad.overlay)
            .map(|quad| quad.uv)
            .collect();
        assert_eq!(overlay.len(), 36);
        // Inflating the second layer must not shift or grow its UV rectangles:
        // otherwise the hat's front face would sample the row below it (the
        // sleeve) and paint a teal patch over the character's chin.
        let expected = [
            // Head second layer: hat (32, 0, 8, 8, 8).
            (40.0, 8.0, 8.0, 8.0),
            (56.0, 8.0, 8.0, 8.0),
            (32.0, 8.0, 8.0, 8.0),
            (48.0, 8.0, 8.0, 8.0),
            (40.0, 0.0, 8.0, 8.0),
            (48.0, 0.0, 8.0, 8.0),
            // Body jacket (16, 32, 8, 12, 4).
            (20.0, 36.0, 8.0, 12.0),
            (32.0, 36.0, 8.0, 12.0),
            (16.0, 36.0, 4.0, 12.0),
            (28.0, 36.0, 4.0, 12.0),
            (20.0, 32.0, 8.0, 4.0),
            (28.0, 32.0, 8.0, 4.0),
            // Right arm (40, 32, 3, 12, 4) and left arm (48, 48, 3, 12, 4).
            (44.0, 36.0, 3.0, 12.0),
            (51.0, 36.0, 3.0, 12.0),
            (40.0, 36.0, 4.0, 12.0),
            (47.0, 36.0, 4.0, 12.0),
            (44.0, 32.0, 3.0, 4.0),
            (47.0, 32.0, 3.0, 4.0),
            (52.0, 52.0, 3.0, 12.0),
            (59.0, 52.0, 3.0, 12.0),
            (48.0, 52.0, 4.0, 12.0),
            (55.0, 52.0, 4.0, 12.0),
            (52.0, 48.0, 3.0, 4.0),
            (55.0, 48.0, 3.0, 4.0),
            // Right leg (0, 32, 4, 12, 4) and left leg (0, 48, 4, 12, 4).
            (4.0, 36.0, 4.0, 12.0),
            (12.0, 36.0, 4.0, 12.0),
            (0.0, 36.0, 4.0, 12.0),
            (8.0, 36.0, 4.0, 12.0),
            (4.0, 32.0, 4.0, 4.0),
            (8.0, 32.0, 4.0, 4.0),
            (4.0, 52.0, 4.0, 12.0),
            (12.0, 52.0, 4.0, 12.0),
            (0.0, 52.0, 4.0, 12.0),
            (8.0, 52.0, 4.0, 12.0),
            (4.0, 48.0, 4.0, 4.0),
            (8.0, 48.0, 4.0, 4.0),
        ];
        for uv in expected {
            assert!(
                overlay.contains(&uv),
                "missing overlay face with UV rect {uv:?}"
            );
        }
    }
}
