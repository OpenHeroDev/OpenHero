//! Light Attack and Heavy Attack input state machine for Action Mode.
//!
//! Splits Left Mouse Button / Right Trigger into quick Light Attacks (tap <= 250 ms)
//! and charged Heavy Attacks (hold > 250 ms), with Medium Attacks on early release
//! (400..1199 ms) and Full Heavy Attacks at 1200 ms (melee) or 1400 ms (ranged).

/// Default tap threshold in milliseconds: release at or below this fires a Light Attack.
pub const DEFAULT_TAP_THRESHOLD_MS: u64 = 250;
/// Minimum hold duration in milliseconds for a Medium Attack on early release.
pub const DEFAULT_MEDIUM_MIN_MS: u64 = 400;
/// Full Heavy Attack charge duration in milliseconds for melee weapons.
pub const DEFAULT_MELEE_FULL_CHARGE_MS: u64 = 1_200;
/// Full Heavy Attack charge duration in milliseconds for ranged blasters and staves.
pub const DEFAULT_RANGED_FULL_CHARGE_MS: u64 = 1_400;
/// Dedicated Light Attack cooldown in milliseconds (independent of the 1500 ms GCD).
pub const DEFAULT_LIGHT_COOLDOWN_MS: u64 = 900;

/// Events produced by [`AttackCharge`] for the client to turn into `Intent`s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AttackEvent {
    LightAttack,
    HeavyChargeStart,
    MediumAttack { charge_ms: u64, scale: f32 },
    FullHeavyAttack { charge_ms: u64 },
    HeavyChargeCancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    PendingTap {
        pressed_at_ms: u64,
        is_ranged: bool,
    },
    Charging {
        pressed_at_ms: u64,
        is_ranged: bool,
    },
}

/// Deterministic state machine for Action Mode's Light/Heavy Attack split.
#[derive(Debug, Clone, Copy)]
pub struct AttackCharge {
    pub tap_threshold_ms: u64,
    pub medium_min_ms: u64,
    pub melee_full_ms: u64,
    pub ranged_full_ms: u64,
    pub light_cooldown_ms: u64,
    pub auto_fire_full: bool,
    phase: Phase,
    light_ready_at_ms: u64,
}

impl Default for AttackCharge {
    fn default() -> Self {
        Self {
            tap_threshold_ms: DEFAULT_TAP_THRESHOLD_MS,
            medium_min_ms: DEFAULT_MEDIUM_MIN_MS,
            melee_full_ms: DEFAULT_MELEE_FULL_CHARGE_MS,
            ranged_full_ms: DEFAULT_RANGED_FULL_CHARGE_MS,
            light_cooldown_ms: DEFAULT_LIGHT_COOLDOWN_MS,
            auto_fire_full: true,
            phase: Phase::Idle,
            light_ready_at_ms: 0,
        }
    }
}

impl AttackCharge {
    /// Returns true if the Light Attack independent cooldown has elapsed.
    pub fn light_ready(&self, now_ms: u64) -> bool {
        now_ms >= self.light_ready_at_ms
    }

    /// Returns true from the press of the attack button until its attack
    /// starts or is dropped.
    pub fn is_pressed(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Returns true while a Heavy Attack is actively charging.
    pub fn is_charging(&self) -> bool {
        matches!(self.phase, Phase::Charging { .. })
    }

    /// Returns `Some(0.0..=1.0)` while charging a Heavy Attack (for the reticle ring).
    pub fn charge_progress(&self, now_ms: u64) -> Option<f32> {
        let Phase::Charging {
            pressed_at_ms,
            is_ranged,
        } = self.phase
        else {
            return None;
        };
        let full_ms = self.full_ms(is_ranged).max(1);
        let elapsed = now_ms.saturating_sub(pressed_at_ms);
        Some((elapsed as f32 / full_ms as f32).clamp(0.0, 1.0))
    }

    fn full_ms(&self, is_ranged: bool) -> u64 {
        if is_ranged {
            self.ranged_full_ms
        } else {
            self.melee_full_ms
        }
    }

    /// Call when the attack button is pressed.
    pub fn press(&mut self, now_ms: u64, is_ranged: bool) {
        self.phase = Phase::PendingTap {
            pressed_at_ms: now_ms,
            is_ranged,
        };
    }

    /// Call each frame/tick while held to advance into Heavy Charge and auto-fire on full charge.
    pub fn tick(&mut self, now_ms: u64) -> Option<AttackEvent> {
        match self.phase {
            Phase::Idle => None,
            Phase::PendingTap {
                pressed_at_ms,
                is_ranged,
            } => {
                if now_ms.saturating_sub(pressed_at_ms) > self.tap_threshold_ms {
                    self.phase = Phase::Charging {
                        pressed_at_ms,
                        is_ranged,
                    };
                    Some(AttackEvent::HeavyChargeStart)
                } else {
                    None
                }
            }
            Phase::Charging {
                pressed_at_ms,
                is_ranged,
            } => {
                let elapsed = now_ms.saturating_sub(pressed_at_ms);
                let full = self.full_ms(is_ranged);
                if self.auto_fire_full && elapsed >= full {
                    self.phase = Phase::Idle;
                    Some(AttackEvent::FullHeavyAttack { charge_ms: elapsed })
                } else {
                    None
                }
            }
        }
    }

    /// Call when the attack button is released.
    pub fn release(&mut self, now_ms: u64) -> Option<AttackEvent> {
        let phase = self.phase;
        self.phase = Phase::Idle;
        match phase {
            Phase::Idle => None,
            Phase::PendingTap {
                pressed_at_ms,
                is_ranged: _,
            } => {
                let elapsed = now_ms.saturating_sub(pressed_at_ms);
                if elapsed <= self.tap_threshold_ms && self.light_ready(now_ms) {
                    self.light_ready_at_ms = now_ms.saturating_add(self.light_cooldown_ms);
                    Some(AttackEvent::LightAttack)
                } else {
                    None
                }
            }
            Phase::Charging {
                pressed_at_ms,
                is_ranged,
            } => {
                let elapsed = now_ms.saturating_sub(pressed_at_ms);
                let full = self.full_ms(is_ranged);
                if elapsed >= full {
                    Some(AttackEvent::FullHeavyAttack { charge_ms: elapsed })
                } else if elapsed >= self.medium_min_ms {
                    let span = full.saturating_sub(self.medium_min_ms).max(1) as f32;
                    let scale = ((elapsed - self.medium_min_ms) as f32 / span).clamp(0.0, 1.0);
                    Some(AttackEvent::MediumAttack {
                        charge_ms: elapsed,
                        scale,
                    })
                } else {
                    Some(AttackEvent::HeavyChargeCancelled)
                }
            }
        }
    }

    /// Whether the button is down and the press is still short enough for a
    /// light attack.
    pub fn is_pending_tap(&self) -> bool {
        matches!(self.phase, Phase::PendingTap { .. })
    }

    /// Makes the light attack of a tap that waited for the cooldown. Answers
    /// whether it can be made now.
    pub fn take_light(&mut self, now_ms: u64) -> bool {
        let ready = self.light_ready(now_ms);
        if ready {
            self.light_ready_at_ms = now_ms.saturating_add(self.light_cooldown_ms);
        }
        ready
    }

    /// Defensive cancel (Block, Dodge, Bash, BarSwap): aborts any pending tap or charge.
    pub fn cancel(&mut self) -> Option<AttackEvent> {
        let was_charging = self.is_charging();
        self.phase = Phase::Idle;
        was_charging.then_some(AttackEvent::HeavyChargeCancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_fires_light_attack_and_enforces_independent_cooldown() {
        let mut ac = AttackCharge::default();
        assert!(!ac.is_pressed());
        ac.press(1_000, false);
        assert_eq!(ac.tick(1_100), None);
        assert!(ac.is_pressed() && !ac.is_charging());
        assert_eq!(ac.release(1_200), Some(AttackEvent::LightAttack));
        assert!(!ac.is_pressed());
        assert!(!ac.light_ready(1_500));

        // Second tap within 900 ms cooldown is suppressed.
        ac.press(1_600, false);
        assert_eq!(ac.release(1_700), None);

        // After 1_200 + 900 = 2_100 ms, Light Attack is ready again.
        ac.press(2_100, false);
        assert_eq!(ac.release(2_150), Some(AttackEvent::LightAttack));
    }

    #[test]
    fn hold_starts_heavy_charge_and_fires_medium_or_full() {
        let mut ac = AttackCharge::default();
        ac.press(0, false);
        assert_eq!(ac.tick(251), Some(AttackEvent::HeavyChargeStart));
        assert!(ac.is_charging());
        assert!(ac.charge_progress(600).is_some());

        // Early release at 800 ms -> Medium Attack.
        match ac.release(800) {
            Some(AttackEvent::MediumAttack { charge_ms, scale }) => {
                assert_eq!(charge_ms, 800);
                assert!((scale - 0.5).abs() < 1e-4);
            }
            other => panic!("expected MediumAttack, got {other:?}"),
        }

        // Melee full charge at 1200 ms auto-fires.
        ac.press(2_000, false);
        assert_eq!(ac.tick(2_251), Some(AttackEvent::HeavyChargeStart));
        assert_eq!(
            ac.tick(3_200),
            Some(AttackEvent::FullHeavyAttack { charge_ms: 1_200 })
        );
        assert!(!ac.is_charging());

        // Ranged full charge requires 1400 ms.
        ac.press(5_000, true);
        assert_eq!(ac.tick(5_251), Some(AttackEvent::HeavyChargeStart));
        assert_eq!(ac.tick(6_200), None);
        assert_eq!(
            ac.tick(6_400),
            Some(AttackEvent::FullHeavyAttack { charge_ms: 1_400 })
        );
    }

    #[test]
    fn defensive_cancel_aborts_charge() {
        let mut ac = AttackCharge::default();
        ac.press(0, false);
        assert_eq!(ac.tick(300), Some(AttackEvent::HeavyChargeStart));
        assert_eq!(ac.cancel(), Some(AttackEvent::HeavyChargeCancelled));
        assert!(!ac.is_charging());
        assert_eq!(ac.cancel(), None);
    }
}
