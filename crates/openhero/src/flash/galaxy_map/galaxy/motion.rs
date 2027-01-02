//! How the map zooms and moves. All of it is numbers, so it runs without the
//! movies.
//!
//! Scales are in percent. Places and the pointer are in pixels of the window's
//! virtual stage.

use bevy::math::Vec2;

/// The scale of the whole galaxy, and the largest one the wheel reaches.
pub(super) const WHOLE: f32 = 100.0;
const LARGEST: f32 = 250.0;
/// How much one notch of the wheel zooms.
const NOTCH: f32 = 50.0;
/// The part of the remaining way that each frame covers.
const EASE: f32 = 0.1;
/// How far the map moves for each pixel of a drag.
const DRAG: f32 = 1.1;
/// How much the labels fade in or out in each frame.
const FADE: f32 = 7.0;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Motion {
    pub(super) at: Vec2,
    pub(super) scale: f32,
    pub(super) target_at: Vec2,
    pub(super) target_scale: f32,
    /// Where the map stands at 100%.
    pub(super) centre: Vec2,
    pub(super) moving: bool,
    /// Whether the regions take the pointer.
    pub(super) regions_on: bool,
    /// How much the labels of ordinary places show, from 0 to 100.
    pub(super) label_alpha: f32,
    /// The place and the scale after the last frame.
    last: Option<(Vec2, f32)>,
    /// The left button went down on the zoomed map.
    down: bool,
    panning: bool,
    drag_from: Vec2,
    drag_to: Vec2,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            at: Vec2::ZERO,
            scale: WHOLE,
            target_at: Vec2::ZERO,
            target_scale: WHOLE,
            centre: Vec2::ZERO,
            moving: false,
            regions_on: true,
            label_alpha: 0.0,
            last: None,
            down: false,
            panning: false,
            drag_from: Vec2::ZERO,
            drag_to: Vec2::ZERO,
        }
    }
}

impl Motion {
    fn stop(&mut self) {
        self.moving = false;
        self.regions_on = self.scale == WHOLE;
    }

    pub(super) fn go_to(&mut self, at: Vec2, scale: f32) {
        self.target_at = at;
        self.target_scale = scale;
        self.start();
    }

    fn start(&mut self) {
        self.moving = true;
        self.regions_on = self.target_scale == WHOLE;
    }

    /// Returns the map to its whole size, when the window changes its size.
    pub(super) fn reset(&mut self) {
        if self.moving {
            self.stop();
        }
        if self.scale != WHOLE {
            self.go_to(self.centre, WHOLE);
        }
    }

    /// Zooms by notches of the wheel.
    pub(super) fn wheel(&mut self, notches: f32, mouse: Vec2) {
        if notches == 0.0 {
            return;
        }
        let scale = self.scale;
        let mut base = scale;
        if self.moving {
            // Notches that come quickly add up.
            self.stop();
            base = self.target_scale;
        }
        let to = (base + notches * NOTCH).clamp(WHOLE, LARGEST);
        if to == scale {
            return;
        }
        let at = if notches > 0.0 {
            if to > scale {
                // The point under the pointer stays there.
                let point = (mouse - self.at) / (scale / 100.0);
                self.at - point * ((to - scale) / 100.0)
            } else {
                // A region can zoom further than the wheel does. SWTOR moves
                // the map to its corner when the wheel takes over there.
                Vec2::ZERO
            }
        } else if to == WHOLE || scale == WHOLE {
            self.centre
        } else {
            let steps = (scale - WHOLE) / NOTCH;
            self.at - (self.at - self.centre) / steps
        };
        self.go_to(at, to);
    }

    pub(super) fn mouse_down(&mut self) {
        if self.target_scale > WHOLE && !self.panning {
            self.down = true;
        }
    }

    pub(super) fn mouse_moved(&mut self, mouse: Vec2) {
        if !self.down {
            return;
        }
        self.drag_to = mouse;
        if !self.panning {
            // The first move only marks where the drag begins.
            self.panning = true;
            self.drag_from = mouse;
            self.go_to(self.at, self.target_scale);
        }
    }

    pub(super) fn mouse_up(&mut self) {
        self.panning = false;
        self.down = false;
    }

    /// Moves the map for one frame. `stage` is the size of the virtual stage,
    /// and `map` is the map's size at 100%.
    pub(super) fn tick(&mut self, stage: Vec2, map: Vec2) {
        if !self.moving {
            return;
        }
        if self.panning {
            self.target_at += (self.drag_to - self.drag_from) * DRAG;
            self.drag_from = self.drag_to;
        }
        self.scale += (self.target_scale - self.scale) * EASE;
        if (self.scale - self.target_scale).abs() <= 0.1 {
            self.scale = self.target_scale;
        }
        if self.panning && self.target_scale > WHOLE {
            let least = stage - map * (self.scale / 100.0);
            self.target_at = self.target_at.max(least).min(Vec2::ZERO);
        }
        let fade = if self.target_scale == WHOLE {
            -FADE
        } else {
            FADE
        };
        self.label_alpha = (self.label_alpha + fade).clamp(0.0, 100.0);
        self.at += ((self.target_at - self.at) * EASE).map(cut);
        let now = (self.at, self.scale);
        if !self.panning && self.last == Some(now) {
            self.stop();
        }
        self.last = Some(now);
    }
}

/// Cuts a number to one decimal, towards zero.
fn cut(x: f32) -> f32 {
    (x * 10.0).trunc() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: Vec2 = Vec2::new(1920.0, 1080.0);
    const MAP: Vec2 = Vec2::new(2400.0, 1200.0);

    fn motion() -> Motion {
        let centre = (STAGE - MAP) * 0.5;
        Motion {
            at: centre,
            centre,
            ..Default::default()
        }
    }

    fn settle(motion: &mut Motion) -> usize {
        let mut frames = 0;
        while motion.moving && frames < 1_000 {
            motion.tick(STAGE, MAP);
            frames += 1;
        }
        frames
    }

    #[test]
    fn steps_are_cut_towards_zero() {
        assert_eq!(cut(0.19), 0.1);
        assert_eq!(cut(-0.19), -0.1);
        assert_eq!(cut(-0.09), 0.0);
        assert_eq!(cut(12.34), 12.3);
    }

    #[test]
    fn each_frame_covers_a_tenth_of_the_way() {
        let mut motion = motion();
        motion.go_to(motion.at, 200.0);
        motion.tick(STAGE, MAP);
        assert_eq!(motion.scale, 110.0);
        assert!(!motion.regions_on);
        assert!(settle(&mut motion) < 200);
        assert_eq!(motion.scale, 200.0);
        assert_eq!(motion.label_alpha, 100.0);
    }

    #[test]
    fn the_wheel_zooms_about_the_pointer_and_stops_at_its_limits() {
        let mut motion = motion();
        let mouse = Vec2::new(600.0, 500.0);
        let point = mouse - motion.at;
        motion.wheel(1.0, mouse);
        assert_eq!(motion.target_scale, 150.0);
        assert!((motion.target_at + point * 1.5 - mouse).length() < 0.01);
        for _ in 0..5 {
            motion.wheel(1.0, mouse);
        }
        assert_eq!(motion.target_scale, 250.0);
        settle(&mut motion);
        motion.wheel(-9.0, mouse);
        settle(&mut motion);
        assert_eq!(motion.scale, 100.0);
        assert!((motion.at - motion.centre).abs().max_element() <= 1.01);
        assert!(motion.regions_on);
        assert_eq!(motion.label_alpha, 0.0);
        motion.wheel(-1.0, mouse);
        assert!(!motion.moving);
    }

    #[test]
    fn zooming_out_goes_back_by_one_steps_share() {
        let mut motion = motion();
        motion.scale = 200.0;
        motion.target_scale = 200.0;
        motion.at = motion.centre + Vec2::new(100.0, -60.0);
        motion.wheel(-1.0, Vec2::ZERO);
        assert_eq!(motion.target_at, motion.centre + Vec2::new(50.0, -30.0));
    }

    #[test]
    fn a_turn_back_before_the_first_frame_keeps_its_numbers() {
        let mut motion = motion();
        motion.wheel(3.0, Vec2::new(10.0, 10.0));
        motion.wheel(-1.0, Vec2::new(10.0, 10.0));
        assert_eq!(motion.target_scale, 200.0);
        assert!(motion.target_at.is_finite());
    }

    #[test]
    fn a_drag_starts_with_the_second_move_and_keeps_to_the_map() {
        let mut motion = motion();
        motion.mouse_down();
        motion.mouse_moved(Vec2::ONE);
        assert!(!motion.moving, "the whole map cannot be dragged");

        motion.scale = 200.0;
        motion.target_scale = 200.0;
        motion.at = Vec2::new(-500.0, -500.0);
        motion.mouse_down();
        motion.mouse_moved(Vec2::new(300.0, 300.0));
        motion.tick(STAGE, MAP);
        assert_eq!(motion.at, Vec2::new(-500.0, -500.0));
        motion.mouse_moved(Vec2::new(310.0, 300.0));
        motion.tick(STAGE, MAP);
        assert!((motion.target_at.x - -489.0).abs() < 0.01);
        motion.mouse_moved(Vec2::new(9_000.0, -9_000.0));
        motion.tick(STAGE, MAP);
        assert_eq!(motion.target_at, Vec2::new(0.0, STAGE.y - MAP.y * 2.0));
        motion.mouse_up();
        assert!(settle(&mut motion) < 1_000);
    }

    #[test]
    fn a_region_can_zoom_past_the_wheels_limit() {
        let mut motion = motion();
        motion.go_to(Vec2::new(-900.0, -400.0), 300.0);
        settle(&mut motion);
        assert_eq!(motion.scale, 300.0);
        motion.wheel(1.0, Vec2::ZERO);
        assert_eq!(motion.target_scale, 250.0);
        assert_eq!(motion.target_at, Vec2::ZERO);
    }

    #[test]
    fn a_new_window_size_shows_the_whole_map_again() {
        let mut motion = motion();
        motion.wheel(2.0, Vec2::ZERO);
        settle(&mut motion);
        motion.reset();
        assert_eq!(motion.target_scale, 100.0);
        assert_eq!(motion.target_at, motion.centre);
    }
}
