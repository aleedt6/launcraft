//! Motion tokens: durations, cubic-bezier easings and the small animation helpers
//! shared by the launcher views.

use std::time::{Duration, Instant};

const INSTANT_JUMP: Duration = Duration::from_secs(60);

use iced::Animation;
use iced::Color;
use iced::animation::Easing;

/// Press feedback on buttons.
pub const DUR_PRESS_MS: u64 = 90;
/// Hover feedback on interactive surfaces.
pub const DUR_HOVER_MS: u64 = 140;
/// State changes: the account panel, progress fills.
pub const DUR_STATE_MS: u64 = 280;
/// First appearance of the window content.
pub const DUR_ENTER_MS: u64 = 440;
/// Profile panel slide (open and close).
pub const DUR_SHEET_MS: u64 = 300;
/// Internal transition between panel views.
pub const DUR_VIEW_MS: u64 = 200;
/// Account dropdown menu.
pub const DUR_DROPDOWN_MS: u64 = 180;
/// Floating toast notification.
pub const DUR_TOAST_MS: u64 = 220;
/// Footer profile chip hover.
pub const DUR_CHIP_MS: u64 = 140;

fn bezier_component(t: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - t;
    3.0 * inv * inv * t * p1 + 3.0 * inv * t * t * p2 + t * t * t
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..20 {
        let mid = f32::midpoint(low, high);
        if bezier_component(mid, x1, x2) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    bezier_component(f32::midpoint(low, high), y1, y2)
}

/// Strong ease-out `cubic-bezier(0.22, 1, 0.36, 1)`: entrances and interactive feedback.
pub fn ease_out(x: f32) -> f32 {
    cubic_bezier(0.22, 1.0, 0.36, 1.0, x)
}

/// Standard ease-in-out `cubic-bezier(0.4, 0, 0.2, 1)`: elements moving on screen.
pub fn ease_in_out(x: f32) -> f32 {
    cubic_bezier(0.4, 0.0, 0.2, 1.0, x)
}

/// Linear blend between two values.
pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Component-wise color blend in sRGB.
pub fn mix(from: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: lerp(from.r, to.r, t),
        g: lerp(from.g, to.g, t),
        b: lerp(from.b, to.b, t),
        a: lerp(from.a, to.a, t),
    }
}

/// Returns the same color with a new opacity.
pub fn with_alpha(color: Color, alpha: f32) -> Color {
    Color {
        a: color.a * alpha.clamp(0.0, 1.0),
        ..color
    }
}

fn animate_bool(initial: bool, duration_ms: u64, easing: fn(f32) -> f32) -> Animation<bool> {
    Animation::new(initial)
        .duration(Duration::from_millis(duration_ms))
        .easing(Easing::Custom(easing))
}

/// Animated values owned by the launcher state.
pub struct Motion {
    /// First appearance of the window content.
    pub enter: Animation<bool>,
    /// Hover of the primary action.
    pub hover: Animation<bool>,
    /// Press feedback of the primary action.
    pub press: Animation<bool>,
    /// Entrance of the account panel.
    pub panel: Animation<bool>,
    /// Morph between the accent action and the quiet busy/restoring surface.
    pub calm: Animation<bool>,
    /// Profile panel slide.
    pub sheet: Animation<bool>,
    /// Account dropdown inside the panel.
    pub dropdown: Animation<bool>,
    /// Internal panel view transition.
    pub view: Animation<bool>,
    /// Toast notification.
    pub toast: Animation<bool>,
    /// Footer profile chip hover.
    pub chip: Animation<bool>,
    /// Smoothed install percentage (0..100).
    pub progress: Animation<f32>,
    /// Reduced motion: transitions jump straight to their end state.
    pub reduce: bool,
}

impl Motion {
    pub fn new(reduce: bool) -> Self {
        Self {
            enter: animate_bool(false, DUR_ENTER_MS, ease_out),
            hover: animate_bool(false, DUR_HOVER_MS, ease_out),
            press: animate_bool(false, DUR_PRESS_MS, ease_out),
            panel: animate_bool(false, DUR_STATE_MS, ease_out),
            calm: animate_bool(false, DUR_STATE_MS, ease_in_out),
            sheet: animate_bool(false, DUR_SHEET_MS, ease_out),
            dropdown: animate_bool(false, DUR_DROPDOWN_MS, ease_out),
            view: animate_bool(false, DUR_VIEW_MS, ease_out),
            toast: animate_bool(false, DUR_TOAST_MS, ease_out),
            chip: animate_bool(false, DUR_CHIP_MS, ease_out),
            progress: Animation::new(0.0)
                .duration(Duration::from_millis(DUR_STATE_MS))
                .easing(Easing::Custom(ease_in_out)),
            reduce,
        }
    }

    /// Starts the first-appearance transition.
    pub fn start_enter(&mut self, now: Instant) {
        self.enter.go_mut(true, now);
    }

    pub fn set_hover(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.hover, value, now, self.reduce);
    }

    pub fn set_press(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.press, value, now, self.reduce);
    }

    pub fn set_panel(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.panel, value, now, self.reduce);
    }

    pub fn set_calm(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.calm, value, now, self.reduce);
    }

    /// Sets the initial calm state without playing a transition.
    pub fn set_calm_initial(&mut self, value: bool) {
        self.calm = animate_bool(value, DUR_STATE_MS, ease_in_out);
    }

    pub fn set_progress(&mut self, percent: f32, now: Instant) {
        go_f32(&mut self.progress, percent, now, self.reduce);
    }

    pub fn set_sheet(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.sheet, value, now, self.reduce);
    }

    pub fn set_dropdown(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.dropdown, value, now, self.reduce);
    }

    /// Restarts the internal view transition from the beginning.
    pub fn restart_view(&mut self, now: Instant) {
        if self.reduce {
            self.view = animate_bool(true, DUR_VIEW_MS, ease_out);
            return;
        }
        let past = past_instant();
        self.view.go_mut(false, past);
        self.view.go_mut(true, now);
    }

    pub fn set_toast(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.toast, value, now, self.reduce);
    }

    pub fn set_chip(&mut self, value: bool, now: Instant) {
        go_bool(&mut self.chip, value, now, self.reduce);
    }

    /// Jumps every animation to its target state (tests and snapshots).
    #[cfg(test)]
    pub fn settle(&mut self) {
        let past = past_instant();
        for anim in [
            &mut self.enter,
            &mut self.hover,
            &mut self.press,
            &mut self.panel,
            &mut self.calm,
            &mut self.sheet,
            &mut self.dropdown,
            &mut self.view,
            &mut self.toast,
            &mut self.chip,
        ] {
            let target = anim.value();
            anim.go_mut(!target, past);
            anim.go_mut(target, past);
        }
        let target = self.progress.value();
        self.progress.go_mut(target + 1.0, past);
        self.progress.go_mut(target, past);
    }

    /// True while any animation still needs frames.
    pub fn is_animating(&self, now: Instant) -> bool {
        if self.reduce {
            return false;
        }
        self.enter.is_animating(now)
            || self.hover.is_animating(now)
            || self.press.is_animating(now)
            || self.panel.is_animating(now)
            || self.calm.is_animating(now)
            || self.sheet.is_animating(now)
            || self.dropdown.is_animating(now)
            || self.view.is_animating(now)
            || self.toast.is_animating(now)
            || self.chip.is_animating(now)
            || self.progress.is_animating(now)
    }
}

/// A timestamp safely before any running transition.
fn past_instant() -> Instant {
    Instant::now()
        .checked_sub(INSTANT_JUMP)
        .unwrap_or_else(Instant::now)
}

fn go_bool(anim: &mut Animation<bool>, target: bool, now: Instant, reduce: bool) {
    if anim.value() == target && !anim.is_animating(now) {
        return;
    }
    let at = if reduce { past_instant() } else { now };
    anim.go_mut(target, at);
}

fn go_f32(anim: &mut Animation<f32>, target: f32, now: Instant, reduce: bool) {
    if (anim.value() - target).abs() < f32::EPSILON {
        return;
    }
    let at = if reduce { past_instant() } else { now };
    anim.go_mut(target, at);
}

/// Eased progress (0..1) of a boolean animation toward its current target.
pub fn t(anim: &Animation<bool>, now: Instant) -> f32 {
    anim.interpolate(0.0_f32, 1.0_f32, now).clamp(0.0, 1.0)
}

/// Progress for elements that should already be visible when a transition never ran.
pub fn enter_t(anim: &Animation<bool>, now: Instant) -> f32 {
    if !anim.value() && !anim.is_animating(now) {
        1.0
    } else {
        t(anim, now)
    }
}

/// Current value of the install progress animation, in 0..100.
pub fn progress(anim: &Animation<f32>, now: Instant) -> f32 {
    anim.interpolate_with(|value| value, now).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_bezier_matches_known_points() {
        for value in [0.0_f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            let eased = ease_out(value);
            assert!((0.0..=1.0).contains(&eased));
            let standard = ease_in_out(value);
            assert!((0.0..=1.0).contains(&standard));
        }
        assert!(ease_out(0.25) > 0.25, "ease-out must front-load progress");
        assert!(ease_in_out(0.25) < 0.25, "ease-in-out starts slowly");
        assert!(ease_in_out(0.75) > 0.75, "ease-in-out ends decisively");
        let mut previous = 0.0;
        for step in 1..=20_u8 {
            let value = ease_in_out(f32::from(step) / 20.0);
            assert!(value >= previous, "easings must be monotonic");
            previous = value;
        }
    }

    #[test]
    fn transitions_are_interruptible_and_settle() {
        let now = Instant::now();
        let mut motion = Motion::new(false);
        motion.set_hover(true, now);
        assert!(motion.is_animating(now));
        motion.set_hover(false, now + Duration::from_millis(30));
        assert!(motion.is_animating(now + Duration::from_millis(60)));
        assert!(!motion.is_animating(now + Duration::from_secs(1)));
        assert_eq!(t(&motion.hover, now + Duration::from_secs(1)), 0.0);

        motion.set_hover(true, now);
        assert_eq!(t(&motion.hover, now + Duration::from_secs(1)), 1.0);
    }

    #[test]
    fn reduced_motion_skips_intermediate_frames() {
        let now = Instant::now();
        let mut motion = Motion::new(true);
        motion.set_hover(true, now);
        assert!(!motion.is_animating(now));
        assert_eq!(t(&motion.hover, now), 1.0);
    }

    #[test]
    fn color_helpers_blend_and_fade() {
        let a = Color::from_rgb(0.0, 0.0, 0.0);
        let b = Color::from_rgb(1.0, 0.5, 0.25);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert!((mix(a, b, 0.5).g - 0.25).abs() < f32::EPSILON);
        assert!((with_alpha(b, 0.5).a - 0.5).abs() < f32::EPSILON);
    }
}
