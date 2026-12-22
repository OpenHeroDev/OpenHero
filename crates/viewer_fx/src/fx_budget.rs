//! Combat visual-effects relevance scoring and proportional-derivative (PD)
//! feedback budget controller.
//!
//! During dense combat, this controller adjusts a live relevance threshold so
//! distant or small effects throttle smoothly instead of causing frame-rate
//! spikes or sudden pop-in.

use bevy::prelude::*;

/// Configuration parameters for one combat FX quality tier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxBudgetTier {
    /// Maximum target number of active effects (`-1` disables throttling).
    pub max_fx_limit: i32,
    /// Minimum relevance distance in metres.
    pub min_dist_m: f32,
    /// Maximum linear falloff distance in metres.
    pub max_dist_m: f32,
    /// Lower clamp bound on the live relevance threshold.
    pub min_threshold: f32,
    /// Upper clamp bound on the live relevance threshold.
    pub max_threshold: f32,
}

/// The five built-in combat FX relevance tiers (`0` = unlimited, `4` = very high).
pub const FX_BUDGET_TIERS: [FxBudgetTier; 5] = [
    // Tier 0: Unlimited / throttling disabled.
    FxBudgetTier {
        max_fx_limit: -1,
        min_dist_m: 1000.0,
        max_dist_m: 1000.0,
        min_threshold: 0.0,
        max_threshold: 0.0,
    },
    // Tier 1: Very Low.
    FxBudgetTier {
        max_fx_limit: 5,
        min_dist_m: 25.0,
        max_dist_m: 50.0,
        min_threshold: 0.0,
        max_threshold: 0.10,
    },
    // Tier 2: Low.
    FxBudgetTier {
        max_fx_limit: 5,
        min_dist_m: 25.0,
        max_dist_m: 50.0,
        min_threshold: 0.0,
        max_threshold: 0.10,
    },
    // Tier 3: Medium / High.
    FxBudgetTier {
        max_fx_limit: 10,
        min_dist_m: 25.0,
        max_dist_m: 70.0,
        min_threshold: 0.0,
        max_threshold: 0.05,
    },
    // Tier 4: Very High.
    FxBudgetTier {
        max_fx_limit: 25,
        min_dist_m: 50.0,
        max_dist_m: 100.0,
        min_threshold: 0.0,
        max_threshold: 0.02,
    },
];

/// Default proportional gain for the FX budget controller.
pub const DEFAULT_FX_PD_KP: f32 = 0.025;
/// Default derivative gain for the FX budget controller.
pub const DEFAULT_FX_PD_KD: f32 = 0.01;
/// Minimum user-configurable `FxLimit` override.
pub const MIN_FX_LIMIT: i32 = 5;
/// Maximum user-configurable `FxLimit` override.
pub const MAX_FX_LIMIT: i32 = 50;

/// Live combat FX budget and relevance policy resource.
#[derive(Resource, Debug, Clone)]
pub struct FxRelevanceBudget {
    /// Active quality tier index (`0..=4`).
    pub tier: usize,
    /// Optional explicit override for the active FX target cap (`5..=50`).
    pub fx_limit_override: Option<i32>,
    /// Proportional gain (`kp`).
    pub kp: f32,
    /// Derivative gain (`kd`).
    pub kd: f32,
    /// Previous frame budget error.
    pub prev_error: f32,
    /// Current dynamic relevance cutoff (`0.0` lets every effect run).
    pub threshold: f32,
    /// Camera world position sampled this frame.
    pub camera_pos: Vec3,
    /// Field-of-view scale factor (`2 * tan(fov_y / 2)`, clamped positive).
    pub fov_scale: f32,
    /// Active FX count observed on the last update.
    pub last_active_count: usize,
    /// Number of emitters/effects culled by the budget on the last frame.
    pub culled_this_frame: usize,
}

impl Default for FxRelevanceBudget {
    fn default() -> Self {
        Self {
            tier: 3,
            fx_limit_override: None,
            kp: DEFAULT_FX_PD_KP,
            kd: DEFAULT_FX_PD_KD,
            prev_error: 0.0,
            threshold: 0.0,
            camera_pos: Vec3::ZERO,
            fov_scale: 1.0,
            last_active_count: 0,
            culled_this_frame: 0,
        }
    }
}

impl FxRelevanceBudget {
    /// Returns the active tier configuration.
    pub fn tier_config(&self) -> FxBudgetTier {
        FX_BUDGET_TIERS[self.tier.min(FX_BUDGET_TIERS.len() - 1)]
    }

    /// Sets the quality tier (`0..=4`) and resets the dynamic threshold into the
    /// new tier's clamp bounds.
    pub fn set_tier(&mut self, tier: usize) {
        self.tier = tier.min(FX_BUDGET_TIERS.len() - 1);
        let cfg = self.tier_config();
        self.threshold = self.threshold.clamp(cfg.min_threshold, cfg.max_threshold);
    }

    /// Sets an explicit `FxLimit` override, clamped to `5..=50`.
    pub fn set_fx_limit(&mut self, limit: i32) {
        self.fx_limit_override = Some(limit.clamp(MIN_FX_LIMIT, MAX_FX_LIMIT));
    }

    /// Returns the effective target FX limit (`< 0` means unlimited).
    pub fn effective_limit(&self) -> i32 {
        let cfg = self.tier_config();
        if cfg.max_fx_limit < 0 {
            return -1;
        }
        self.fx_limit_override
            .map(|v| v.clamp(MIN_FX_LIMIT, MAX_FX_LIMIT))
            .unwrap_or(cfg.max_fx_limit)
    }

    /// Updates the PD feedback controller and camera parameters for the current frame.
    pub fn update(&mut self, active_count: usize, dt: f32, camera_pos: Vec3, fov_y_rad: f32) {
        self.camera_pos = camera_pos;
        let half_fov = (fov_y_rad * 0.5).clamp(0.1, 1.4);
        self.fov_scale = (2.0 * half_fov.tan()).max(0.1);
        self.last_active_count = active_count;
        self.culled_this_frame = 0;

        let cfg = self.tier_config();
        let limit = self.effective_limit();
        if limit <= 0 {
            self.threshold = 0.0;
            self.prev_error = 0.0;
            return;
        }

        let dt = dt.clamp(0.0, 0.25);
        let error = 1.0 - (active_count as f32 / limit as f32);
        let delta_error = error - self.prev_error;
        let adjustment = (error * self.kp + delta_error * self.kd) * dt;
        self.threshold = (self.threshold - adjustment).clamp(cfg.min_threshold, cfg.max_threshold);
        self.prev_error = error;
    }

    /// Computes the relevance score for an effect at `pos` with bounding `radius_m`.
    ///
    /// Combines angular screen coverage `min(1.0, (2 * radius) / (d * fov_scale))`
    /// with linear distance falloff `1.0 - d / max_dist` and returns the larger value.
    pub fn score(&self, pos: Vec3, radius_m: f32) -> f32 {
        let cfg = self.tier_config();
        let d = self.camera_pos.distance(pos);
        if d <= 0.001 {
            return 1.0;
        }
        let angular = ((2.0 * radius_m.max(0.1)) / (d * self.fov_scale.max(0.1))).min(1.0);
        let linear = 1.0 - (d / cfg.max_dist_m.max(1.0));
        angular.max(linear)
    }

    /// Returns `true` when an effect at `pos` with bounding `radius_m` passes the
    /// current budget threshold.
    pub fn passes(&mut self, pos: Vec3, radius_m: f32) -> bool {
        if self.effective_limit() < 0 || self.threshold <= 0.0 {
            return true;
        }
        let ok = self.score(pos, radius_m) >= self.threshold;
        if !ok {
            self.culled_this_frame += 1;
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pd_controller_raises_threshold_over_budget_and_recovers() {
        let mut budget = FxRelevanceBudget::default();
        budget.set_tier(3); // limit = 10, max_threshold = 0.05
        assert_eq!(budget.effective_limit(), 10);

        // Over budget (30 active effects vs limit 10): threshold rises smoothly.
        for _ in 0..40 {
            budget.update(30, 0.05, Vec3::ZERO, std::f32::consts::FRAC_PI_3);
        }
        assert!(budget.threshold > 0.01);
        assert!(budget.threshold <= 0.05);

        // Under budget (2 active effects): threshold relaxes back toward 0.0.
        let peak = budget.threshold;
        for _ in 0..80 {
            budget.update(2, 0.05, Vec3::ZERO, std::f32::consts::FRAC_PI_3);
        }
        assert!(budget.threshold < peak);
    }

    #[test]
    fn relevance_score_prefers_close_or_large_effects() {
        let mut budget = FxRelevanceBudget::default();
        budget.set_tier(3);
        budget.update(10, 0.016, Vec3::ZERO, std::f32::consts::FRAC_PI_3);

        let near = budget.score(Vec3::new(0.0, 0.0, 5.0), 0.5);
        let far_small = budget.score(Vec3::new(0.0, 0.0, 90.0), 0.3);
        let far_huge = budget.score(Vec3::new(0.0, 0.0, 90.0), 20.0);

        assert!(near > 0.9);
        assert!(far_small < 0.02);
        assert!(far_huge > far_small);
    }

    #[test]
    fn tier_zero_disables_throttling() {
        let mut budget = FxRelevanceBudget::default();
        budget.set_tier(0);
        budget.update(500, 0.1, Vec3::ZERO, std::f32::consts::FRAC_PI_3);
        assert_eq!(budget.threshold, 0.0);
        assert!(budget.passes(Vec3::new(0.0, 0.0, 5000.0), 0.1));
    }
}
