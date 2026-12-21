//! Full-screen motion trail accumulation state (`EnableAccumTrails` / `EndAccumTrails`).

use bevy::prelude::*;

/// Full-screen motion trail accumulation state (`EnableAccumTrails` / `EndAccumTrails`).
#[derive(Resource, Debug, Clone)]
pub struct FxAccumTrailState {
    pub enabled: bool,
    pub decay_rate: f32,
    pub tint: [f32; 3],
    /// Live smoothed blend weight (`0.0..=1.0`) driven by `sync_post_accum_blend`.
    pub active_blend: f32,
}

impl Default for FxAccumTrailState {
    fn default() -> Self {
        Self {
            enabled: false,
            decay_rate: 0.85,
            tint: [0.85, 0.92, 1.0],
            active_blend: 0.0,
        }
    }
}

impl FxAccumTrailState {
    /// Activates accumulation trails (`EnableAccumTrails`).
    pub fn enable(&mut self, decay_rate: f32) {
        self.enabled = true;
        self.decay_rate = decay_rate.clamp(0.0, 0.99);
        self.active_blend = self.active_blend.max(0.15);
    }

    /// Activates accumulation trails with a custom tint (`EnableAccumTrails`).
    pub fn enable_with_tint(&mut self, decay_rate: f32, tint: [f32; 3]) {
        self.tint = tint;
        self.enable(decay_rate);
    }

    /// Ends accumulation trails (`EndAccumTrails`), allowing the active trail
    /// weight to decay smoothly to zero.
    pub fn disable(&mut self) {
        self.enabled = false;
    }
}
