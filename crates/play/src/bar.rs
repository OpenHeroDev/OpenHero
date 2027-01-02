//! ESO-style Dual 5+1 Action Bars, Bar Swapping, and optional Umbrella Slots.
//!
//! Maps keys 1..5 plus Signature/Ultimate R onto a 6-slot Front Bar (`0..6`)
//! and Back Bar (`6..12`), with a 250 ms Bar Swap cooldown. The two bars are
//! the first 12 places of the quickbar that the player sees.

use crate::AbilityId;

/// Default Bar Swap cooldown in milliseconds.
pub const DEFAULT_BAR_SWAP_COOLDOWN_MS: u64 = 250;
/// Number of slots per bar (5 primary + 1 signature/ultimate).
pub const SLOTS_PER_BAR: usize = 6;
/// Total slots across Front and Back bars.
pub const TOTAL_BAR_SLOTS: usize = SLOTS_PER_BAR * 2;
/// Execute umbrella threshold (target health fraction below 30%).
pub const EXECUTE_HEALTH_THRESHOLD: f32 = 0.30;

/// The bar of a kit whose own order is `kit`, laid out as the player left it.
/// Abilities stay where they were put. A place whose ability the kit does not
/// have, and then the end, take the kit's abilities that have none yet, so
/// that none goes missing. The ability wheel keeps its order in the same way.
pub fn arrange<T: Copy + PartialEq>(layout: &[T], kit: &[T]) -> Vec<T> {
    let mut rest = kit.iter().filter(|id| !layout.contains(id));
    let mut bar: Vec<T> = layout
        .iter()
        .filter_map(|id| {
            if kit.contains(id) {
                Some(*id)
            } else {
                rest.next().copied()
            }
        })
        .collect();
    bar.extend(rest);
    bar
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarSide {
    #[default]
    Front,
    Back,
}

impl BarSide {
    pub fn flip(self) -> Self {
        match self {
            BarSide::Front => BarSide::Back,
            BarSide::Back => BarSide::Front,
        }
    }

    pub fn offset(self) -> usize {
        match self {
            BarSide::Front => 0,
            BarSide::Back => SLOTS_PER_BAR,
        }
    }
}

/// Player-facing ability role for optional Umbrella Slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UmbrellaRole {
    SingleTargetBurst,
    AreaDamage,
    Execute,
    Defensive,
    Mobility,
    Interrupt,
}

/// One slot on a Dual 5+1 action bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarSlot {
    #[default]
    Empty,
    Ability(AbilityId),
    Umbrella(UmbrellaRole),
}

/// Metadata for classifying a loaded class/discipline ability into an umbrella role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbilityMeta {
    pub id: AbilityId,
    pub role: Option<UmbrellaRole>,
    /// Higher priority abilities are picked first when an umbrella slot resolves.
    pub priority: u8,
}

/// Read-only combat view used to resolve an [`UmbrellaRole`] to a concrete [`AbilityId`].
pub trait UmbrellaContext {
    fn ready(&self, ability: AbilityId) -> bool;
    fn in_range(&self, ability: AbilityId) -> bool;
    /// Target health fraction in `0.0..=1.0`, or `None` without a target.
    fn target_health_pct(&self) -> Option<f32>;
}

/// Dual 5+1 Action Bar state (Front Bar `0..6`, Back Bar `6..12`) with Bar Swap cooldown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionBars {
    pub slots: [BarSlot; TOTAL_BAR_SLOTS],
    pub active: BarSide,
    pub swap_cooldown_ms: u64,
    last_swap_ms: Option<u64>,
}

impl Default for ActionBars {
    fn default() -> Self {
        Self {
            slots: [BarSlot::Empty; TOTAL_BAR_SLOTS],
            active: BarSide::Front,
            swap_cooldown_ms: DEFAULT_BAR_SWAP_COOLDOWN_MS,
            last_swap_ms: None,
        }
    }
}

impl ActionBars {
    /// The two bars for a quickbar. The front bar has its places 1 to 6 and
    /// the back bar its places 7 to 12, so a slot uses the ability that the
    /// player sees in that place.
    pub fn from_quickbar(quickbar: &[AbilityId]) -> Self {
        let mut bars = Self::default();
        for (slot, id) in bars.slots.iter_mut().zip(quickbar) {
            *slot = BarSlot::Ability(*id);
        }
        bars
    }

    /// Returns true if `BarSwap` can fire at `now_ms`.
    pub fn can_swap(&self, now_ms: u64) -> bool {
        match self.last_swap_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= self.swap_cooldown_ms,
        }
    }

    /// Attempts to swap between Front and Back bars. Returns `true` when the swap succeeds.
    /// There is no swap to an empty bar, because no slot would do anything then.
    pub fn swap(&mut self, now_ms: u64) -> bool {
        let other = self.active.flip();
        let is_empty = self.slots_of(other).iter().all(|s| *s == BarSlot::Empty);
        if is_empty || !self.can_swap(now_ms) {
            return false;
        }
        self.active = other;
        self.last_swap_ms = Some(now_ms);
        true
    }

    fn slots_of(&self, side: BarSide) -> &[BarSlot] {
        let start = side.offset();
        &self.slots[start..start + SLOTS_PER_BAR]
    }

    /// Returns the 6 slots of the currently active bar.
    pub fn active_slots(&self) -> &[BarSlot] {
        self.slots_of(self.active)
    }

    /// Sets a slot on the active bar (`local_slot` in `0..6`).
    pub fn set_active_slot(&mut self, local_slot: usize, slot: BarSlot) {
        if local_slot < SLOTS_PER_BAR {
            let idx = self.active.offset() + local_slot;
            self.slots[idx] = slot;
        }
    }

    /// Resolves `local_slot` (`0..6`) on the active bar to a concrete [`AbilityId`]
    /// suitable for issuing `Intent::Use`.
    pub fn resolve_slot(
        &self,
        local_slot: usize,
        pool: &[AbilityMeta],
        ctx: &dyn UmbrellaContext,
    ) -> Option<AbilityId> {
        if local_slot >= SLOTS_PER_BAR {
            return None;
        }
        match self.slots[self.active.offset() + local_slot] {
            BarSlot::Empty => None,
            BarSlot::Ability(id) => Some(id),
            BarSlot::Umbrella(role) => resolve_umbrella(role, pool, ctx),
        }
    }
}

/// Resolves an [`UmbrellaRole`] to the highest-priority ready, in-range ability in `pool`.
///
/// `Execute` activates only when the target is below `30%` health, falling back to
/// `SingleTargetBurst` otherwise.
pub fn resolve_umbrella(
    role: UmbrellaRole,
    pool: &[AbilityMeta],
    ctx: &dyn UmbrellaContext,
) -> Option<AbilityId> {
    let effective_role = match role {
        UmbrellaRole::Execute => {
            if ctx
                .target_health_pct()
                .is_some_and(|hp| hp < EXECUTE_HEALTH_THRESHOLD)
            {
                UmbrellaRole::Execute
            } else {
                UmbrellaRole::SingleTargetBurst
            }
        }
        other => other,
    };

    let mut best: Option<AbilityMeta> = None;
    for meta in pool.iter().filter(|m| m.role == Some(effective_role)) {
        if !ctx.ready(meta.id) || !ctx.in_range(meta.id) {
            continue;
        }
        let better = match best {
            None => true,
            Some(cur) => meta.priority > cur.priority,
        };
        if better {
            best = Some(*meta);
        }
    }
    best.map(|m| m.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestCtx {
        hp: Option<f32>,
        blocked: Vec<AbilityId>,
    }

    impl UmbrellaContext for TestCtx {
        fn ready(&self, ability: AbilityId) -> bool {
            !self.blocked.contains(&ability)
        }
        fn in_range(&self, _ability: AbilityId) -> bool {
            true
        }
        fn target_health_pct(&self) -> Option<f32> {
            self.hp
        }
    }

    #[test]
    fn a_bar_keeps_its_order_and_loses_no_ability() {
        let ids = |list: &[u64]| list.iter().map(|n| AbilityId(*n)).collect::<Vec<_>>();
        assert_eq!(arrange(&[], &ids(&[1, 2, 3])), ids(&[1, 2, 3]));
        // Moved, then one more learned.
        assert_eq!(
            arrange(&ids(&[3, 1, 2]), &ids(&[1, 2, 3, 4])),
            ids(&[3, 1, 2, 4])
        );
        // 9 belongs to another discipline: its place goes to a new ability.
        assert_eq!(arrange(&ids(&[3, 9, 1]), &ids(&[1, 2, 3])), ids(&[3, 2, 1]));
        // Another style altogether has its own order.
        assert_eq!(arrange(&ids(&[7, 8, 9]), &ids(&[1, 2])), ids(&[1, 2]));
        // One ability in two places, over another.
        assert_eq!(arrange(&ids(&[1, 1]), &ids(&[1, 2])), ids(&[1, 1, 2]));
    }

    #[test]
    fn bar_swap_enforces_250ms_cooldown() {
        let mut bars = ActionBars::from_quickbar(&[AbilityId(1); TOTAL_BAR_SLOTS]);
        assert_eq!(bars.active, BarSide::Front);
        assert!(bars.swap(1_000));
        assert_eq!(bars.active, BarSide::Back);
        // Too soon: 200 ms later.
        assert!(!bars.swap(1_200));
        assert_eq!(bars.active, BarSide::Back);
        // Ready at 1_250 ms.
        assert!(bars.swap(1_250));
        assert_eq!(bars.active, BarSide::Front);
    }

    #[test]
    fn umbrella_execute_switches_below_30_percent_hp() {
        let burst = AbilityId(1);
        let exec = AbilityId(2);
        let pool = [
            AbilityMeta {
                id: burst,
                role: Some(UmbrellaRole::SingleTargetBurst),
                priority: 10,
            },
            AbilityMeta {
                id: exec,
                role: Some(UmbrellaRole::Execute),
                priority: 20,
            },
        ];
        let mut bars = ActionBars::default();
        bars.set_active_slot(0, BarSlot::Umbrella(UmbrellaRole::Execute));

        let high = TestCtx {
            hp: Some(0.80),
            blocked: vec![],
        };
        assert_eq!(bars.resolve_slot(0, &pool, &high), Some(burst));

        let low = TestCtx {
            hp: Some(0.25),
            blocked: vec![],
        };
        assert_eq!(bars.resolve_slot(0, &pool, &low), Some(exec));
    }

    #[test]
    fn the_two_bars_are_the_places_of_the_quickbar() {
        let quickbar: Vec<_> = (1..=14).map(AbilityId).collect();
        let mut bars = ActionBars::from_quickbar(&quickbar);
        let ability = |n| BarSlot::Ability(AbilityId(n));
        assert_eq!(bars.active_slots(), [1, 2, 3, 4, 5, 6].map(ability));
        assert!(bars.swap(0));
        assert_eq!(bars.active_slots(), [7, 8, 9, 10, 11, 12].map(ability));
    }

    #[test]
    fn there_is_no_swap_to_an_empty_bar() {
        let mut bars = ActionBars::from_quickbar(&[AbilityId(1); SLOTS_PER_BAR]);
        assert!(!bars.swap(1_000));
        assert_eq!(bars.active, BarSide::Front);
        // One ability is enough, and the way back is always there.
        let mut bars = ActionBars::from_quickbar(&[AbilityId(1); SLOTS_PER_BAR + 1]);
        assert!(bars.swap(1_000) && bars.swap(2_000));
        assert_eq!(bars.active, BarSide::Front);
    }
}
