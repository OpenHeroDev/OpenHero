//! How enemies decide, each tick, deterministically: the same world gives
//! the same choices on every peer. Enemies act through the same rules as
//! players (`World::use_ability`, `World::move_by`), so a staggered enemy
//! can't act, an interrupted one is locked out, and so on.
//!
//! A brain is deliberately small: pick the nearest foe in aggro range that it
//! can see, close to striking distance, and use the first ready ability, in
//! priority order, whose chance comes up.
//! Wander too far from home and it gives up, walks back and heals.

use crate::{World, dist2, isqrt, within};
use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::Ms;

/// SWTOR leash distance from spawn in centimetres (4.0 world units = 40 m).
pub const SWTOR_LEASH_CM: i32 = 4_000;
/// Melee threat threshold boundary in centimetres (4.0 m: 110% inside, 130% beyond).
pub const MELEE_THREAT_RANGE_CM: i32 = 400;
/// Run pace of an NPC (7.2 m/s). Other server work measured a median of about
/// 7 m/s over retail NPCs' longer combat moves, faster than a player's 6 m/s.
pub const NPC_RUN_SPEED: i32 = 18;
/// Pace of a patrol whose path is marked fast (4.8 m/s): the slowest that is
/// drawn as a run.
pub const PATROL_RUN_SPEED: i32 = 12;
/// First-response delay on a fresh pull so the NPC turns and draws before casting.
pub const SWTOR_PULL_DELAY_MS: Ms = 750;
/// Minimum centre-to-centre spacing between living AI units (1.1 m).
pub const NPC_SEPARATION_CM: i32 = 110;
/// Soft lookahead radius for steering around a blocking AI peer (1.6 m).
const NPC_AVOID_CM: i32 = 160;
/// Minimum gap between two SWTOR enemies firing on the same target.
const PEER_ATTACK_SPACING_MS: Ms = 250;
/// Interval between line-of-sight and flank raycasts per engaged NPC (4 Hz).
pub(crate) const LOS_CACHE_MS: Ms = 250;
/// How long an enemy waits before it rolls its chance-gated abilities again,
/// when every roll failed and it had no sure ability to use instead. One
/// global cooldown, so the odds do not depend on the tick rate ([inferred]).
const CHANCE_RETRY_MS: Ms = 1_500;

pub use crate::companion_ai::{CompanionBrain, CompanionStance};

/// Returns SWTOR's threat switch / taunt percentage (`110` within 4.0 m, `130` beyond).
pub fn threat_switch_pct(dist2_cm: i64) -> i64 {
    if dist2_cm <= i64::from(MELEE_THREAT_RANGE_CM).pow(2) {
        110
    } else {
        130
    }
}

/// Traversal style for an NPC patrol route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatrolStyle {
    Forward,
    Backward,
    Patrol,
    Circuit,
    Random,
}

/// One waypoint along a deterministic sim patrol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatrolWaypoint {
    pub position: [i32; 3],
    pub pause_ms: Ms,
}

/// Out-of-combat patrol state for a [`Brain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatrolState {
    pub waypoints: Vec<PatrolWaypoint>,
    pub style: PatrolStyle,
    /// Movement speed in centimetres per tick (`5` = slow walk, `8` = normal, `12` = run).
    pub walk_speed: i32,
    pub index: usize,
    pub dir: i8,
    pub wait_until: Ms,
    pub finished: bool,
}

impl PatrolState {
    pub fn new(
        waypoints: Vec<PatrolWaypoint>,
        style: PatrolStyle,
        walk_speed: i32,
        start_index: usize,
    ) -> Self {
        let len = waypoints.len();
        let index = if len == 0 {
            0
        } else {
            start_index.min(len - 1)
        };
        let dir = if style == PatrolStyle::Backward {
            -1
        } else {
            1
        };
        Self {
            waypoints,
            style,
            walk_speed: walk_speed.max(1),
            index,
            dir,
            wait_until: 0,
            finished: len < 2,
        }
    }

    fn advance(&mut self, rng: &mut crate::Rng) {
        let len = self.waypoints.len();
        if len < 2 {
            self.finished = true;
            return;
        }
        match self.style {
            PatrolStyle::Forward => {
                if self.index + 1 < len {
                    self.index += 1;
                } else {
                    self.finished = true;
                }
            }
            PatrolStyle::Backward => {
                if self.index > 0 {
                    self.index -= 1;
                } else {
                    self.finished = true;
                }
            }
            PatrolStyle::Patrol => {
                if self.dir >= 0 {
                    if self.index + 1 < len {
                        self.index += 1;
                    } else {
                        self.dir = -1;
                        self.index = len.saturating_sub(2);
                    }
                } else if self.index > 0 {
                    self.index -= 1;
                } else {
                    self.dir = 1;
                    self.index = 1.min(len - 1);
                }
            }
            PatrolStyle::Circuit => {
                self.index = (self.index + 1) % len;
            }
            PatrolStyle::Random => {
                let pick = (rng.next_u64() as usize) % (len - 1);
                self.index = if pick >= self.index { pick + 1 } else { pick };
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Brain {
    pub home: [i32; 3],
    /// Notices foes within this many centimetres.
    pub aggro: i32,
    /// Proximity bring-a-friend radius in centimetres (`0` disables BAF).
    pub friend_aggro: i32,
    /// Gives up beyond this many centimetres from home.
    pub leash: i32,
    /// In priority order: the first that can be used, is.
    pub abilities: Vec<AbilityId>,
    /// Each ability's chance to be used when its turn comes, in the same
    /// order (the package's `ablAbilityDataAIChanceToUse`, `1..=250`). Below
    /// `100` it is a percentage; at `100` or more the ability is sure, and
    /// the number weighs it against other sure ones of its priority. An
    /// ability with `0` is never used; missing entries default to `100`.
    pub chances: Vec<u32>,
    /// Each ability's priority tier (`ablAbilityDataPriority`), in the same order.
    pub priorities: Vec<i64>,
    /// Each ability's health threshold, in the same order (the package's
    /// `ablAbilityDataAIHealthThreshold`). 0, or past the end of this list,
    /// means the ability has none.
    pub thresholds: Vec<u32>,
    /// Whether `thresholds[i]` is evaluated against the target's HP
    /// (`true` for execute strikes) rather than the caster's HP.
    pub target_thresholds: Vec<bool>,
    /// Attack waves during which each ability is active (`ablAbilityDataActiveDuringAttackWaves`).
    pub attack_waves: Vec<Vec<i64>>,
    /// Current encounter attack wave (`None` when not in a wave).
    pub active_wave: Option<i64>,
    /// Closes to within this many centimetres before attacking.
    pub reach: i32,
    /// Delay in milliseconds after acquiring a fresh target before casting.
    pub pull_delay_ms: Ms,
    /// Encounter group id: pulling one member engages every living member with the same id.
    pub aggro_group: Option<u32>,
    /// Timestamp when this NPC may first act after a fresh pull.
    pub ready_at: Ms,
    /// Deterministic threat table: `(entity, threat_points)`.
    pub threat: Vec<(EntityId, i64)>,
    /// A taunt's hold: this unit attacks `.0` until `.1`, whatever the
    /// threat table says (SWTOR's taunts force their target for their
    /// effect's duration, 6 s).
    pub forced: Option<(EntityId, Ms)>,
    /// Optional out-of-combat patrol or ambient wander route.
    pub patrol: Option<PatrolState>,
    /// Optional non-lethal damage floor percentage (e.g. `Some(50)` clamps
    /// unengaged mobs to 50% HP).
    pub non_lethal_floor_pct: Option<u8>,
    /// When it may roll its chance-gated abilities again, after every roll
    /// failed with no sure ability to fall back on.
    pub next_chance_roll: Ms,
    /// When it next looks for new foes, after the only ones in range were
    /// out of its sight.
    pub next_notice: Ms,
    /// When it next looks for stealthed foes. The game checks every 0.2
    /// to 0.5 seconds rather than every step (`stealth::detect_interval`).
    pub next_detect: Ms,
    /// A stealthed foe it is suspicious of: its detection score against
    /// that foe reached the suspicion threshold but not the threshold that
    /// gives the foe away. It stops and watches that foe.
    pub suspect: Option<EntityId>,
    /// Position where this NPC entered combat (used as leash origin for patrols).
    pub pull_anchor: Option<[i32; 3]>,
    /// Timestamp when this NPC last fired an attack (used to desync group attacks).
    pub last_attack_at: Ms,
    /// Next timestamp when this NPC refreshes its LoS / flank raycast.
    pub next_los_check: Ms,
    /// Target of the cached LoS / flank check.
    pub cached_los_target: Option<EntityId>,
    /// Cached `sight_blocked(self, target)` result.
    pub cached_los_blocked: bool,
    /// Cached lateral flank angle (degrees) when direct LoS is blocked.
    pub cached_flank_deg: Option<i16>,
}

impl Brain {
    pub fn new(home: [i32; 3], abilities: Vec<AbilityId>, reach: i32) -> Self {
        Brain {
            home,
            aggro: 1_200,
            friend_aggro: 0,
            leash: 3_000,
            abilities,
            chances: vec![],
            priorities: vec![],
            thresholds: vec![],
            target_thresholds: vec![],
            attack_waves: vec![],
            active_wave: None,
            reach,
            pull_delay_ms: 0,
            aggro_group: None,
            ready_at: 0,
            threat: vec![],
            forced: None,
            patrol: None,
            non_lethal_floor_pct: None,
            next_chance_roll: 0,
            next_notice: 0,
            next_detect: 0,
            suspect: None,
            pull_anchor: None,
            last_attack_at: 0,
            next_los_check: 0,
            cached_los_target: None,
            cached_los_blocked: false,
            cached_flank_deg: None,
        }
    }

    /// A brain configured with SWTOR's leash distance (40 m), pull response
    /// delay (750 ms), and optional encounter aggro group.
    pub fn swtor(
        home: [i32; 3],
        abilities: Vec<AbilityId>,
        reach: i32,
        aggro: i32,
        aggro_group: Option<u32>,
    ) -> Self {
        Brain {
            home,
            aggro,
            friend_aggro: 0,
            leash: SWTOR_LEASH_CM,
            abilities,
            chances: vec![],
            priorities: vec![],
            thresholds: vec![],
            target_thresholds: vec![],
            attack_waves: vec![],
            active_wave: None,
            reach,
            pull_delay_ms: SWTOR_PULL_DELAY_MS,
            aggro_group,
            ready_at: 0,
            threat: vec![],
            forced: None,
            patrol: None,
            non_lethal_floor_pct: None,
            next_chance_roll: 0,
            next_notice: 0,
            next_detect: 0,
            suspect: None,
            pull_anchor: None,
            last_attack_at: 0,
            next_los_check: 0,
            cached_los_target: None,
            cached_los_blocked: false,
            cached_flank_deg: None,
        }
    }

    /// Adds threat for `source` (deterministic linear scan, no HashMap).
    pub fn add_threat(&mut self, source: EntityId, amount: i64) {
        if amount <= 0 {
            return;
        }
        if let Some(entry) = self.threat.iter_mut().find(|(id, _)| *id == source) {
            entry.1 = entry.1.saturating_add(amount);
        } else {
            self.threat.push((source, amount));
        }
    }

    /// Raises `source` to 110% (melee <= 4.0 m) or 130% (ranged > 4.0 m) of
    /// the highest threat on the table (minimum 100) and forces this unit
    /// to attack it until `until`.
    pub fn taunt_at(&mut self, source: EntityId, until: Ms, dist2_cm: i64) {
        self.forced = Some((source, until));
        let top = self.threat.iter().map(|(_, t)| *t).max().unwrap_or(0);
        let pct = threat_switch_pct(dist2_cm);
        let target_threat = (top * pct / 100).max(100);
        if let Some(entry) = self.threat.iter_mut().find(|(id, _)| *id == source) {
            entry.1 = entry.1.max(target_threat);
        } else {
            self.threat.push((source, target_threat));
        }
    }

    /// Raises `source` to 110% of the highest threat on the table (minimum
    /// 100) and makes this unit attack it until `until`.
    pub fn taunt(&mut self, source: EntityId, until: Ms) {
        self.taunt_at(source, until, 0);
    }

    /// Returns the highest-threat living, leashed target if it beats `current`
    /// by the caller-supplied distance-aware switch percentage (`110` or `130`).
    pub fn highest_threat_target_at(
        &self,
        current: Option<EntityId>,
        valid: impl Fn(EntityId) -> bool,
        switch_pct: impl Fn(EntityId) -> i64,
    ) -> Option<EntityId> {
        let cur_threat = current
            .and_then(|c| self.threat.iter().find(|(id, _)| *id == c).map(|(_, t)| *t))
            .unwrap_or(0);
        let mut best: Option<(i64, EntityId)> = None;
        for &(id, t) in &self.threat {
            if !valid(id) {
                continue;
            }
            if best.is_none_or(|(bt, bid)| t > bt || (t == bt && id < bid)) {
                best = Some((t, id));
            }
        }
        let (top_t, top_id) = best?;
        if let Some(cur) = current
            && valid(cur)
            && top_id != cur
            && top_t * 100 < cur_threat * switch_pct(top_id)
        {
            return Some(cur);
        }
        Some(top_id)
    }

    /// Returns the highest-threat living, leashed target if it beats `current`
    /// by SWTOR's `110%` aggro switch threshold.
    pub fn highest_threat_target(
        &self,
        current: Option<EntityId>,
        valid: impl Fn(EntityId) -> bool,
    ) -> Option<EntityId> {
        self.highest_threat_target_at(current, valid, |_| 110)
    }
}

const DIRECT_OPPONENT_SCAN_MAX: usize = 32;

#[derive(Default)]
struct CellHasher(u64);

impl std::hash::Hasher for CellHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self
                .0
                .wrapping_mul(0x517cc1b727220a95)
                .wrapping_add(u64::from(b));
        }
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.0 = (self.0 ^ (i as u32 as u64)).wrapping_mul(0x517cc1b727220a95);
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AggroGrid {
    pub(crate) cell_size: i32,
    pub(crate) max_ai_step: i32,
    pub(crate) has_stealthed: bool,
    pub(crate) has_friendly_brain: bool,
    pub(crate) mob_opponents: Vec<u32>,
    heads: std::collections::HashMap<(i32, i32), u32, std::hash::BuildHasherDefault<CellHasher>>,
    next: Vec<u32>,
}

impl AggroGrid {
    pub(crate) fn rebuild(&mut self, units: &[crate::Unit]) -> bool {
        let mut max_aggro = 0i32;
        let mut has_friendly_brain = false;
        let mut has_hostile_brain = false;
        let mut max_step = 0i32;
        let mut has_stealthed = false;
        self.mob_opponents.clear();
        for (i, u) in units.iter().enumerate() {
            if !u.alive() {
                continue;
            }
            if u.stealthed {
                has_stealthed = true;
            }
            if matches!(
                u.alignment,
                crate::pop::Alignment::Player
                    | crate::pop::Alignment::FriendlyPop
                    | crate::pop::Alignment::PvpStandin
            ) {
                self.mob_opponents.push(i as u32);
            }
            if let Some(b) = &u.brain {
                max_aggro = max_aggro.max(b.aggro);
                max_step = max_step.max(u.speed);
                if let Some(p) = &b.patrol {
                    max_step = max_step.max(p.walk_speed);
                }
                if u.hostile {
                    has_hostile_brain = true;
                } else {
                    has_friendly_brain = true;
                }
            }
        }
        self.has_stealthed = has_stealthed;
        self.has_friendly_brain = has_friendly_brain;
        if max_aggro <= 0 {
            self.cell_size = 0;
            self.max_ai_step = 0;
            self.heads.clear();
            self.next.clear();
            return false;
        }
        let cell_size = (max_aggro * 3 / 2).clamp(1_000, 10_000);
        self.cell_size = cell_size;
        // Pad search radius only when opposing AI units can move earlier in the same `ai::act` pass.
        self.max_ai_step = if has_friendly_brain && has_hostile_brain {
            max_step.saturating_mul(2)
        } else {
            0
        };
        self.heads.clear();
        let target_cap = units.len();
        if self.heads.capacity() < target_cap {
            self.heads.reserve(target_cap);
        }
        self.next.clear();
        self.next.resize(units.len(), u32::MAX);
        for (i, u) in units.iter().enumerate() {
            if !u.alive() {
                continue;
            }
            let cx = u.position[0].div_euclid(cell_size);
            let cy = u.position[1].div_euclid(cell_size);
            let prev = self.heads.insert((cx, cy), i as u32);
            self.next[i] = prev.unwrap_or(u32::MAX);
        }
        true
    }
}

/// Every enemy's turn, in the order the world lists them.
pub fn act(w: &mut World) {
    w.ensure_unit_index();
    w.ensure_ability_index();
    let mut grid = std::mem::take(&mut w.scratch.aggro_grid);
    let has_grid = grid.rebuild(&w.units);
    let count = w.units.len();
    for idx in 0..count {
        if w.units[idx].brain.is_some() {
            turn(w, idx, has_grid.then_some(&grid));
        } else if w.units[idx].companion_brain.is_some() {
            crate::companion_ai::turn(w, idx, has_grid.then_some(&grid));
        }
    }
    w.scratch.aggro_grid = grid;
}

fn turn(w: &mut World, idx: usize, grid: Option<&AggroGrid>) {
    let now = w.now;
    let (
        id,
        position,
        my_level,
        my_facing,
        evading,
        hp,
        max_hp,
        current_target,
        alignment,
        activating,
        home,
        leash,
        aggro,
        friend_aggro,
        pull_delay_ms,
        aggro_group,
        mut ready_at,
        reach,
        ability_count,
    ) = {
        let me = &w.units[idx];
        if !me.alive() || me.staggered(now) {
            return;
        }
        let Some(b) = me.brain.as_ref() else {
            return;
        };
        (
            me.id,
            me.position,
            me.level,
            me.facing_deg,
            me.evading,
            me.hp,
            me.max_hp,
            me.target,
            me.alignment,
            me.caster.activating.is_some(),
            b.pull_anchor.unwrap_or(b.home),
            b.leash,
            b.aggro,
            b.friend_aggro,
            b.pull_delay_ms,
            b.aggro_group,
            b.ready_at,
            b.reach,
            b.abilities.len(),
        )
    };
    // Stealthed foes are looked for only when the unit's detection check
    // comes round, every 0.2 to 0.5 seconds.
    let detect_due = w.units[idx]
        .brain
        .as_ref()
        .is_some_and(|b| now >= b.next_detect);
    if detect_due && let Some(b) = &mut w.units[idx].brain {
        b.next_detect = now + crate::stealth::detect_interval(id, now);
    }
    let leash_sq = (leash as i64).pow(2);
    let aggro_sq = (aggro as i64).pow(2);
    let leashed = |p: [i32; 3]| dist2(p, home) <= leash_sq;
    // A linked pack gives up together: a foe stays in the fight while it is
    // within the leash of any member's post, a fallen member's included.
    let pack_leashed = |p: [i32; 3]| {
        leashed(p)
            || aggro_group.is_some()
                && w.units.iter().filter_map(|u| u.brain.as_ref()).any(|b| {
                    b.aggro_group == aggro_group
                        && dist2(p, b.pull_anchor.unwrap_or(b.home)) <= i64::from(b.leash).pow(2)
                })
    };
    let is_valid_foe = |tid: EntityId| {
        w.unit(tid)
            .is_some_and(|u| u.alive() && w.opposes(&w.units[idx], u) && pack_leashed(u.position))
    };
    // A taunt holds the unit on its taunter while it lasts (unless evading).
    let forced = if evading {
        None
    } else {
        w.units[idx]
            .brain
            .as_ref()
            .and_then(|b| b.forced)
            .filter(|&(by, until)| now < until && is_valid_foe(by))
            .map(|(by, _)| by)
    };
    let keep = if evading {
        None
    } else {
        forced.or_else(|| {
            w.units[idx]
                .brain
                .as_ref()
                .and_then(|b| {
                    b.highest_threat_target_at(current_target, is_valid_foe, |tid| {
                        w.unit(tid).zip(w.unit(id)).map_or(110, |(u, me)| {
                            threat_switch_pct(i64::from(me.gap_cm(u)).pow(2))
                        })
                    })
                })
                .or_else(|| current_target.filter(|t| is_valid_foe(*t)))
        })
    };
    // A switch from one living foe to another is the threat table's (or a
    // taunt's) doing: it is reported with both foes' threat.
    if let (Some(from), Some(to)) = (current_target, keep)
        && from != to
        && is_valid_foe(from)
        && let Some(b) = w.units[idx].brain.as_ref()
    {
        let of = |who: EntityId| {
            b.threat
                .iter()
                .find(|(id, _)| *id == who)
                .map_or(0, |(_, t)| *t)
        };
        let event = crate::Event::ThreatSwitch {
            who: id,
            from,
            to,
            from_threat: of(from),
            to_threat: of(to),
            taunted: forced == Some(to),
        };
        w.events.push(event);
    }
    let may_notice = w.units[idx]
        .brain
        .as_ref()
        .is_some_and(|b| now >= b.next_notice);
    // Whether a foe in range went unnoticed only for want of a clear line.
    let hidden = std::cell::Cell::new(false);
    let sees = |u: &crate::Unit| {
        let clear = !w.sight_to(&w.units[idx], u);
        if !clear {
            hidden.set(true);
        }
        clear
    };
    let target = keep.or_else(|| {
        if evading || aggro <= 0 || !may_notice {
            return None;
        }
        let consider_foe = |u: &crate::Unit, best: &mut Option<(i64, EntityId)>| {
            if u.alive() && w.opposes(&w.units[idx], u) && leashed(u.position) {
                let d = dist2(u.position, position);
                let base_aggro = if w.is_player_unit(u) {
                    aggro
                } else {
                    aggro.min(1_800)
                };
                let scaled = effective_aggro_cm(base_aggro, my_level, u.level);
                let in_range = if !u.stealthed {
                    let r = i64::from(perception_aggro_cm(scaled, my_facing, position, u.position));
                    d <= r * r
                } else {
                    let r = i64::from(scaled);
                    d <= r * r && detect_due && w.detects(&w.units[idx], u, d)
                };
                if in_range && best.is_none_or(|(bd, bid)| (d, u.id) < (bd, bid)) && sees(u) {
                    *best = Some((d, u.id));
                }
            }
        };
        if let Some(grid) = grid
            && alignment == crate::pop::Alignment::Mob
            && w.units[idx].faction_id.is_none()
            && !grid.has_friendly_brain
            && grid.mob_opponents.len() <= DIRECT_OPPONENT_SCAN_MAX
        {
            let mut best: Option<(i64, EntityId)> = None;
            for &opp_idx in &grid.mob_opponents {
                consider_foe(&w.units[opp_idx as usize], &mut best);
            }
            return best.map(|(_, id)| id);
        }
        if let Some(grid) = grid
            && grid.cell_size > 0
        {
            let cell_size = grid.cell_size;
            let search_dist = i64::from(aggro) * 3 / 2 + i64::from(grid.max_ai_step);
            let r_cells = ((search_dist + i64::from(cell_size) - 1) / i64::from(cell_size)) as i32;
            let side = i64::from(r_cells) * 2 + 1;
            if side * side <= (w.units.len() as i64).max(64) {
                let cx = position[0].div_euclid(cell_size);
                let cy = position[1].div_euclid(cell_size);
                let mut best: Option<(i64, EntityId)> = None;
                for dy in -r_cells..=r_cells {
                    for dx in -r_cells..=r_cells {
                        let mut cur = grid
                            .heads
                            .get(&(cx + dx, cy + dy))
                            .copied()
                            .unwrap_or(u32::MAX);
                        while cur != u32::MAX {
                            consider_foe(&w.units[cur as usize], &mut best);
                            cur = grid.next[cur as usize];
                        }
                    }
                }
                return best.map(|(_, id)| id);
            }
        }
        let mut best: Option<(i64, EntityId)> = None;
        for u in &w.units {
            consider_foe(u, &mut best);
        }
        best.map(|(_, id)| id)
    });
    if target.is_none()
        && hidden.get()
        && let Some(b) = &mut w.units[idx].brain
    {
        b.next_notice = now + LOS_CACHE_MS;
    }
    let Some(t) = target else {
        // Nothing to fight: clear threat, go home, and heal on disengage/arrival.
        // A target still alive that it lets go of is past its leash.
        let gave_up = current_target.is_some_and(|t| w.unit(t).is_some_and(|u| u.alive()));
        let was_engaged = gave_up || evading;
        if gave_up {
            w.scrub_unit_combat_state(id, true);
            w.units[idx].engaged_by_player = false;
            w.units[idx].evading = true;
            w.events.push(crate::Event::Leashed {
                who: id,
                hp,
                max_hp,
            });
        } else {
            let u = &mut w.units[idx];
            u.target = None;
            u.engaged_by_player = false;
            if let Some(b) = &mut u.brain {
                b.ready_at = 0;
                b.threat.clear();
            }
        }
        // A suspicious unit stops where it is and turns to watch the
        // stealthed foe it half noticed ([inferred]: the game's suspicion
        // threshold is in its data, but what a suspicious enemy does is
        // decided on its server).
        if !was_engaged && let Some(at) = suspicion(w, idx, grid, detect_due, aggro_sq, &leashed) {
            if let Some(f) = facing_toward(position, at) {
                w.units[idx].facing_deg = f;
            }
            return;
        }
        // The fight is over: its passives start fresh at the next one. One
        // on its way home keeps them until it has left combat or arrived.
        if !w.units[idx].in_combat {
            w.settle(id);
        }
        if dist2(position, home) > 100 * 100 {
            if was_engaged
                || w.units[idx]
                    .brain
                    .as_ref()
                    .and_then(|b| b.patrol.as_ref())
                    .is_none()
            {
                let speed = w.speed_of(id);
                let to = crate::route::heading(w, id, position, home, None, speed).unwrap_or(home);
                step_toward(w, grid, id, position, to, speed);
                return;
            }
        } else {
            if hp < max_hp || evading {
                w.events.push(crate::Event::ReturnedHome {
                    who: id,
                    hp,
                    max_hp,
                });
            }
            if was_engaged {
                w.settle(id);
            }
            let u = &mut w.units[idx];
            u.hp = u.max_hp;
            u.evading = false;
            if let Some(b) = &mut u.brain {
                b.pull_anchor = None;
            }
        }
        let (patrol_step, returned_home) = {
            let mut rng = std::mem::replace(&mut w.rng, crate::Rng(0));
            let mut returned = false;
            let res = if let Some(b) = &mut w.units[idx].brain
                && let Some(p) = &mut b.patrol
                && !p.finished
                && !p.waypoints.is_empty()
            {
                let wp = p.waypoints[p.index];
                if b.pull_anchor.is_none() {
                    b.home = wp.position;
                }
                let dx = (wp.position[0] - position[0]) as i64;
                let dy = (wp.position[1] - position[1]) as i64;
                let horiz2 = dx * dx + dy * dy;
                if horiz2 <= 100 * 100 && hp < max_hp {
                    returned = true;
                }
                if now < p.wait_until {
                    None
                } else if horiz2 <= 80 * 80 {
                    if wp.pause_ms > 0 {
                        p.wait_until = now + wp.pause_ms;
                    }
                    p.advance(&mut rng);
                    None
                } else {
                    let step_speed = if horiz2 > 200 * 200 && hp < max_hp {
                        None
                    } else {
                        Some(p.walk_speed)
                    };
                    Some((wp.position, step_speed))
                }
            } else {
                None
            };
            w.rng = rng;
            (res, returned)
        };
        if returned_home {
            w.settle(id);
            w.units[idx].hp = w.units[idx].max_hp;
            w.events.push(crate::Event::ReturnedHome {
                who: id,
                hp,
                max_hp,
            });
        }
        if let Some((goal, step_speed)) = patrol_step {
            let speed = step_speed.unwrap_or_else(|| w.speed_of(id));
            let to = crate::route::heading(w, id, position, goal, None, speed).unwrap_or(goal);
            step_toward(w, grid, id, position, to, speed);
        }
        return;
    };
    // It turns to face what it fights.
    if let Some(tp) = w.unit(t).map(|u| u.position) {
        w.units[idx].facing_deg = facing_toward(position, tp).unwrap_or(w.units[idx].facing_deg);
    }
    let goal = w.unit(t).map_or(position, |u| u.position);
    let fresh_pull = current_target != Some(t);
    if fresh_pull {
        let perceived = keep.is_none();
        ready_at = if perceived { now + pull_delay_ms } else { now };
        {
            let u = &mut w.units[idx];
            u.target = Some(t);
            if let Some(b) = &mut u.brain {
                b.ready_at = ready_at;
                if b.pull_anchor.is_none() {
                    b.pull_anchor = Some(position);
                }
            }
        }
        if perceived {
            w.events
                .push(crate::Event::Perceived { who: id, target: t });
        }
        // Encounter-group and proximity bring-a-friend chain pull.
        let mut queue = vec![(position, aggro_group, friend_aggro)];
        let mut peer_order: u64 = 0;
        while let Some((origin, group, baf)) = queue.pop() {
            let baf_sq = i64::from(baf.max(0)).pow(2);
            for peer in &mut w.units {
                if peer.id == id || !peer.alive() || peer.target.is_some() {
                    continue;
                }
                let Some(pb) = &mut peer.brain else {
                    continue;
                };
                let same_group = group.is_some() && pb.aggro_group == group;
                // A bystander whose post is too far off to fight there stays out.
                let in_baf = baf > 0
                    && dist2(goal, pb.pull_anchor.unwrap_or(pb.home)) <= i64::from(pb.leash).pow(2)
                    && pb.aggro > 0
                    && peer.alignment == alignment
                    && dist2(peer.position, origin) <= baf_sq;
                if same_group || in_baf {
                    peer.target = Some(t);
                    if pb.pull_delay_ms > 0 {
                        peer_order += 1;
                        pb.ready_at = now
                            + pb.pull_delay_ms
                            + (peer_order % 4) * 350
                            + (u64::from(peer.id.0) % 5) * 50;
                    } else {
                        pb.ready_at = now;
                    }
                    queue.push((peer.position, pb.aggro_group, pb.friend_aggro));
                }
            }
        }
    }
    // How much of the distance to the target the two bodies take up. The
    // range checks take it off, so every distance walked to here has it on
    // top.
    let body = w
        .unit(t)
        .zip(w.unit(id))
        .map_or(0, |(foe, me)| me.body_with(foe));
    let hold = reach + body;
    // A cast that needs a clear line breaks off once something blocks it.
    if activating
        && let Some(act) = w.units[idx].caster.activating
        && act.target == Some(t.0)
        && w.abilities
            .get(act.ability as usize)
            .is_some_and(|d| d.range > 0 && d.flags.requires_line_of_sight)
        && cached_sight(w, idx, t, goal, now).0
    {
        w.cancel_cast(id);
        return;
    }
    if now < ready_at || activating {
        if !activating && within(dist2(position, goal), hold) {
            let speed = w.speed_of(id);
            nudge_apart_in_melee(w, grid, id, position, goal, hold, speed);
        }
        return;
    }
    // Ally-heal scan (`AI-M09`): heal the most wounded same-alignment ally
    // when a friendly heal ability is ready.
    for i in 0..ability_count {
        let (a, threshold, chance, wave_ok) = {
            let b = w.units[idx].brain.as_ref().unwrap();
            let wave_ok = match b.attack_waves.get(i) {
                Some(waves) if !waves.is_empty() => {
                    b.active_wave.is_some_and(|aw| waves.contains(&aw))
                }
                _ => true,
            };
            (
                b.abilities[i],
                b.thresholds.get(i).copied().unwrap_or(0),
                b.chances.get(i).copied().unwrap_or(100),
                wave_ok,
            )
        };
        if !wave_ok || chance == 0 {
            continue;
        }
        let Some((heal_range, is_friendly_heal)) = w.ability(a).map(|def| {
            (
                if def.range > 0 { def.range } else { reach },
                def.target_rule == crate::TargetRule::Friendly && def.heal.is_some(),
            )
        }) else {
            continue;
        };
        if !is_friendly_heal {
            continue;
        }
        let Some(me) = w.unit(id) else { return };
        let eff_thresh = if threshold == 0 { 80 } else { threshold };
        let ally = w
            .units
            .iter()
            .filter(|u| {
                u.alive()
                    && u.alignment == alignment
                    && u.hp < u.max_hp
                    && me.reaches(u, heal_range)
                    && threshold_allows(eff_thresh, u.hp, u.max_hp)
            })
            .min_by_key(|u| (u.hp * 1_000 / u.max_hp.max(1), u.id))
            .map(|u| u.id);
        if let Some(ally_id) = ally
            && w.check(id, a, Some(ally_id)).is_ok()
        {
            let _ = w.use_ability(id, a, Aim::Target(ally_id));
            return;
        }
    }

    let (target_hp, target_max_hp) = w.unit(t).map_or((0, 0), |u| (u.hp, u.max_hp));
    let (los_blocked, flank_deg) = cached_sight(w, idx, t, goal, now);
    let may_roll = w.units[idx]
        .brain
        .as_ref()
        .is_some_and(|b| now >= b.next_chance_roll);
    let mut tier_candidates = std::mem::take(&mut w.scratch.tier_candidates);
    tier_candidates.clear();
    for i in 0..ability_count {
        let (a, priority, threshold, target_thresh, chance, wave_ok) = {
            let b = w.units[idx].brain.as_ref().unwrap();
            let wave_ok = match b.attack_waves.get(i) {
                Some(waves) if !waves.is_empty() => {
                    b.active_wave.is_some_and(|aw| waves.contains(&aw))
                }
                _ => true,
            };
            (
                b.abilities[i],
                b.priorities.get(i).copied().unwrap_or(0),
                b.thresholds.get(i).copied().unwrap_or(0),
                b.target_thresholds.get(i).copied().unwrap_or(false),
                b.chances.get(i).copied().unwrap_or(100),
                wave_ok,
            )
        };
        if !wave_ok || chance == 0 || (chance < 100 && !may_roll) {
            continue;
        }
        let (chk_hp, chk_max) = if target_thresh {
            (target_hp, target_max_hp)
        } else {
            (hp, max_hp)
        };
        if !threshold_allows(threshold, chk_hp, chk_max) {
            continue;
        }
        if w.check_with_los(id, a, Some(t), Some(los_blocked)).is_ok() {
            tier_candidates.push((a, priority, chance));
        }
    }
    let picked = pick_ability(&mut tier_candidates, &mut w.rng);
    let all_failed = picked.is_none() && !tier_candidates.is_empty();
    w.scratch.tier_candidates = tier_candidates;
    if all_failed && let Some(b) = &mut w.units[idx].brain {
        b.next_chance_roll = now + CHANCE_RETRY_MS;
    }
    if let Some(picked) = picked {
        if pull_delay_ms > 0 && peer_attacked_recently(w, grid, id, position, t, now) {
            if let Some(b) = &mut w.units[idx].brain {
                b.ready_at = now + PEER_ATTACK_SPACING_MS + (u64::from(id.0) % 5) * 40;
            }
            if within(dist2(position, goal), hold) {
                let speed = w.speed_of(id);
                nudge_apart_in_melee(w, grid, id, position, goal, hold, speed);
            }
            return;
        }
        if w.use_ability(id, picked, Aim::Target(t)).is_ok() && pull_delay_ms > 0 {
            let jitter = w.rng.next_u64() % 400;
            let gcd_end = w.units[idx].gcd_until.max(now);
            if let Some(b) = &mut w.units[idx].brain {
                b.last_attack_at = now;
                b.ready_at = gcd_end + 50 + jitter;
            }
        }
        if w.unit(id).is_some_and(|u| u.caster.activating.is_none())
            && within(dist2(position, goal), hold)
        {
            let speed = w.speed_of(id);
            nudge_apart_in_melee(w, grid, id, position, goal, hold, speed);
        }
        return;
    }
    let speed = w.speed_of(id);
    let approach = (reach * 85 / 100).max(50) + body;
    // Its pack may still be fighting a foe that is past this one's own leash:
    // it waits at the edge rather than follow.
    if !within(dist2(goal, home), leash) && !within(dist2(position, home), leash - speed) {
        return;
    }
    // Inside its reach but with something in the way, it walks on until it
    // sees its target.
    if los_blocked || !within(dist2(position, goal), approach) {
        if let Some(to) = crate::route::heading(w, id, position, goal, Some(los_blocked), speed) {
            step_toward(w, grid, id, position, to, speed);
        } else {
            step_toward_or_flank(w, grid, id, position, goal, speed, los_blocked, flank_deg);
        }
    } else {
        nudge_apart_in_melee(w, grid, id, position, goal, hold, speed);
    }
}

/// The ability an enemy uses of those `ready` to it (ability, priority,
/// chance), highest priority first. Within a priority the chancy ones roll
/// first, least likely first, so the sure ones do not starve them. A failed
/// roll passes the turn on, down to the lower priorities. `None` when every
/// roll failed and nothing was sure.
fn pick_ability(ready: &mut [(AbilityId, i64, u32)], rng: &mut crate::Rng) -> Option<AbilityId> {
    ready.sort_by_key(|&(_, priority, chance)| (std::cmp::Reverse(priority), chance));
    for tier in ready.chunk_by(|a, b| a.1 == b.1) {
        let (chancy, sure) = tier.split_at(tier.partition_point(|&(_, _, chance)| chance < 100));
        for &(a, _, chance) in chancy {
            if rng.next_u64() % 100 < u64::from(chance) {
                return Some(a);
            }
        }
        if let [(only, ..)] = sure {
            return Some(*only);
        }
        let total: u64 = sure.iter().map(|&(_, _, weight)| u64::from(weight)).sum();
        if total > 0 {
            let mut roll = rng.next_u64() % total;
            for &(a, _, weight) in sure {
                if roll < u64::from(weight) {
                    return Some(a);
                }
                roll -= u64::from(weight);
            }
        }
    }
    None
}

/// Whether something blocks the enemy at `idx`'s sight of `target`, and the
/// side it could step around by. Looked at anew every [`LOS_CACHE_MS`].
fn cached_sight(
    w: &mut World,
    idx: usize,
    target: EntityId,
    goal: [i32; 3],
    now: Ms,
) -> (bool, Option<i16>) {
    let (id, position) = (w.units[idx].id, w.units[idx].position);
    if let Some(b) = &w.units[idx].brain
        && b.cached_los_target == Some(target)
        && now < b.next_los_check
    {
        return (b.cached_los_blocked, b.cached_flank_deg);
    }
    let blocked = w.sight_blocked(id, target);
    let flank = if blocked {
        pick_flank_deg(w, position, goal)
    } else {
        None
    };
    if let Some(b) = &mut w.units[idx].brain {
        b.next_los_check = now + LOS_CACHE_MS;
        b.cached_los_target = Some(target);
        b.cached_los_blocked = blocked;
        b.cached_flank_deg = flank;
    }
    (blocked, flank)
}

/// Scales an NPC's base aggro radius (in cm) by level disparity (`[inferred]`:
/// +/-5% per level difference, clamped to 25%..=150%, minimum 1 m when positive).
pub fn effective_aggro_cm(base_aggro: i32, npc_level: u8, target_level: u8) -> i32 {
    if base_aggro <= 0 || npc_level == 0 || target_level == 0 {
        return base_aggro;
    }
    let diff = i32::from(npc_level) - i32::from(target_level);
    let pct = (100 + diff * 5).clamp(25, 150);
    ((i64::from(base_aggro) * i64::from(pct)) / 100).max(crate::stealth::AUTO_RADIUS_CM) as i32
}

/// Scales an NPC's aggro radius by its visual perception cone (`[inferred]`:
/// 100% in front, 75% on flanks, 50% behind, minimum 1 m when positive).
pub fn perception_aggro_cm(base_aggro: i32, facing_deg: i32, from: [i32; 3], to: [i32; 3]) -> i32 {
    if base_aggro <= 0 {
        return base_aggro;
    }
    let Some(angle) = facing_toward(from, to) else {
        return base_aggro;
    };
    let pct = match crate::impact_quadrant(facing_deg, angle) {
        crate::ImpactQuadrant::Front => 100,
        crate::ImpactQuadrant::LeftFlank | crate::ImpactQuadrant::RightFlank => 75,
        crate::ImpactQuadrant::Rear => 50,
    };
    ((i64::from(base_aggro) * pct) / 100).max(crate::stealth::AUTO_RADIUS_CM) as i32
}

/// Whether an ability's health threshold lets an enemy use it now: a
/// threshold of 0 means no limit, and otherwise the health must be at or
/// below the percentage. The direction is an inference from the abilities
/// that carry a threshold, not an observed rule.
pub fn threshold_allows(threshold: u32, hp: i64, max_hp: i64) -> bool {
    threshold == 0 || max_hp <= 0 || hp * 100 <= max_hp * i64::from(threshold)
}

pub(crate) fn pick_flank_deg(w: &World, from: [i32; 3], to: [i32; 3]) -> Option<i16> {
    let (dx, dy) = ((to[0] - from[0]) as f32, (to[1] - from[1]) as f32);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 1.0 {
        return None;
    }
    let probe = 200.0f32.min(len);
    let base_angle = dy.atan2(dx);
    for deg in [45i16, -45, 90, -90] {
        let rad = base_angle + (deg as f32).to_radians();
        let cand = [
            from[0] + (rad.cos() * probe).round() as i32,
            from[1] + (rad.sin() * probe).round() as i32,
            from[2],
        ];
        if !w.way_blocked(from, cand) {
            return Some(deg);
        }
    }
    None
}

pub(crate) fn step_toward_or_flank(
    w: &mut World,
    grid: Option<&AggroGrid>,
    id: EntityId,
    from: [i32; 3],
    to: [i32; 3],
    speed: i32,
    los_blocked: bool,
    flank_deg: Option<i16>,
) {
    if !los_blocked {
        step_toward(w, grid, id, from, to, speed);
        return;
    }
    if let Some(deg) = flank_deg {
        let (dx, dy) = ((to[0] - from[0]) as f32, (to[1] - from[1]) as f32);
        let len = (dx * dx + dy * dy).sqrt();
        if len > 1.0 {
            let step = (speed as f32).min(len);
            let rad = dy.atan2(dx) + (deg as f32).to_radians();
            let cand = [
                from[0] + (rad.cos() * step).round() as i32,
                from[1] + (rad.sin() * step).round() as i32,
                from[2],
            ];
            step_toward(w, grid, id, from, cand, speed);
            return;
        }
    }
    step_toward(w, grid, id, from, to, speed);
}

fn peer_attacked_recently(
    w: &World,
    grid: Option<&AggroGrid>,
    id: EntityId,
    pos: [i32; 3],
    target: EntityId,
    now: Ms,
) -> bool {
    let check_unit = |u: &crate::Unit| -> bool {
        u.id != id
            && u.alive()
            && u.target == Some(target)
            && u.brain.as_ref().is_some_and(|b| {
                b.last_attack_at > 0
                    && now.saturating_sub(b.last_attack_at) < PEER_ATTACK_SPACING_MS
            })
    };
    if let Some(grid) = grid
        && grid.cell_size > 0
    {
        let r_cells = ((2_000 + grid.cell_size - 1) / grid.cell_size).max(1);
        let side = i64::from(r_cells) * 2 + 1;
        if side * side <= (w.units.len() as i64).max(64) {
            let cx = pos[0].div_euclid(grid.cell_size);
            let cy = pos[1].div_euclid(grid.cell_size);
            for dy in -r_cells..=r_cells {
                for dx in -r_cells..=r_cells {
                    let mut cur = grid
                        .heads
                        .get(&(cx + dx, cy + dy))
                        .copied()
                        .unwrap_or(u32::MAX);
                    while cur != u32::MAX {
                        if check_unit(&w.units[cur as usize]) {
                            return true;
                        }
                        cur = grid.next[cur as usize];
                    }
                }
            }
            return false;
        }
    }
    w.units.iter().any(check_unit)
}

fn peer_separation(
    w: &World,
    grid: Option<&AggroGrid>,
    id: EntityId,
    pos: [i32; 3],
    goal: Option<[i32; 3]>,
) -> (i64, i64) {
    let sep_sq = i64::from(NPC_SEPARATION_CM).pow(2);
    let avoid_sq = i64::from(NPC_AVOID_CM).pow(2);
    let mut sx: i64 = 0;
    let mut sy: i64 = 0;
    let (gx, gy) = goal.map_or((0, 0), |g| ((g[0] - pos[0]) as i64, (g[1] - pos[1]) as i64));

    let mut consider = |peer: &crate::Unit| {
        if peer.id == id || !peer.alive() || peer.brain.is_none() {
            return;
        }
        let dx = (pos[0] - peer.position[0]) as i64;
        let dy = (pos[1] - peer.position[1]) as i64;
        let d2 = dx * dx + dy * dy;
        if d2 > avoid_sq {
            return;
        }
        if d2 == 0 {
            const DIRS: [(i64, i64); 8] = [
                (100, 0),
                (71, 71),
                (0, 100),
                (-71, 71),
                (-100, 0),
                (-71, -71),
                (0, -100),
                (71, -71),
            ];
            let slot = ((id.0.wrapping_mul(3) ^ peer.id.0) & 7) as usize;
            let (vx, vy) = DIRS[slot];
            let sign = if id.0 < peer.id.0 { -1 } else { 1 };
            sx += vx * sign * i64::from(NPC_SEPARATION_CM) / 100;
            sy += vy * sign * i64::from(NPC_SEPARATION_CM) / 100;
            return;
        }
        let d = isqrt(d2).max(1);
        if d2 < sep_sq {
            let weight = i64::from(NPC_SEPARATION_CM) - d;
            sx += dx * weight / d;
            sy += dy * weight / d;
        }
        if goal.is_some() && (gx != 0 || gy != 0) {
            // Peer relative to `pos` is `(-dx, -dy)`.
            let dot = (-dx) * gx + (-dy) * gy;
            if dot > 0 {
                // Steer tangentially perpendicular to goal vector around the peer.
                let cross = gx * (-dy) - gy * (-dx);
                let side = if cross > 0 || (cross == 0 && (id.0 & 1) == 0) {
                    -1
                } else {
                    1
                };
                let glen = isqrt(gx * gx + gy * gy).max(1);
                let steer = i64::from(NPC_AVOID_CM) - d;
                sx += side * (-gy) * steer / glen;
                sy += side * gx * steer / glen;
            }
        }
    };

    if let Some(grid) = grid
        && grid.cell_size > 0
    {
        let r_cells = ((NPC_AVOID_CM + grid.cell_size - 1) / grid.cell_size).max(1);
        let side = i64::from(r_cells) * 2 + 1;
        if side * side <= (w.units.len() as i64).max(64) {
            let cx = pos[0].div_euclid(grid.cell_size);
            let cy = pos[1].div_euclid(grid.cell_size);
            for dy in -r_cells..=r_cells {
                for dx in -r_cells..=r_cells {
                    let mut cur = grid
                        .heads
                        .get(&(cx + dx, cy + dy))
                        .copied()
                        .unwrap_or(u32::MAX);
                    while cur != u32::MAX {
                        consider(&w.units[cur as usize]);
                        cur = grid.next[cur as usize];
                    }
                }
            }
            return (sx, sy);
        }
    }
    for peer in &w.units {
        consider(peer);
    }
    (sx, sy)
}

/// Steps away from a crowding neighbour, if that keeps the unit within
/// `hold` cm of `goal`, centre to centre.
fn nudge_apart_in_melee(
    w: &mut World,
    grid: Option<&AggroGrid>,
    id: EntityId,
    pos: [i32; 3],
    goal: [i32; 3],
    hold: i32,
    speed: i32,
) {
    let (sx, sy) = peer_separation(w, grid, id, pos, None);
    let slen = isqrt(sx * sx + sy * sy);
    if slen == 0 {
        return;
    }
    let nudge = i64::from((speed / 2).max(1)).min(slen);
    let mx = (sx * nudge / slen) as i32;
    let my = (sy * nudge / slen) as i32;
    if mx == 0 && my == 0 {
        return;
    }
    let cand = [pos[0] + mx, pos[1] + my, pos[2]];
    if within(dist2(cand, goal), hold) {
        w.move_by(id, mx, my);
        if let (Some(f), Some(u)) = (facing_toward(cand, goal), w.unit_mut(id)) {
            u.facing_deg = f;
        }
    }
}

pub(crate) fn step_toward(
    w: &mut World,
    grid: Option<&AggroGrid>,
    id: EntityId,
    from: [i32; 3],
    to: [i32; 3],
    speed: i32,
) {
    let (dx, dy) = ((to[0] - from[0]) as i64, (to[1] - from[1]) as i64);
    let len = isqrt(dx * dx + dy * dy);
    if len == 0 {
        return;
    }
    let step = (speed as i64).min(len);
    let (sx, sy) = peer_separation(w, grid, id, from, Some(to));
    let (mx, my) = if sx != 0 || sy != 0 {
        let dir_x = dx * 100 / len;
        let dir_y = dy * 100 / len;
        let cx = dir_x + sx;
        let cy = dir_y + sy;
        let clen = isqrt(cx * cx + cy * cy);
        if clen > 0 {
            ((cx * step / clen) as i32, (cy * step / clen) as i32)
        } else {
            ((dx * step / len) as i32, (dy * step / len) as i32)
        }
    } else {
        ((dx * step / len) as i32, (dy * step / len) as i32)
    };
    w.move_by(id, mx, my);
    // A unit faces the way it walks.
    if let (Some(f), Some(u)) = (facing_toward(from, to), w.unit_mut(id)) {
        u.facing_deg = f;
    }
}

/// Updates whom the unit at `idx` is suspicious of, on its detection
/// check, and returns where that foe stands. A new suspicion is reported
/// once with `Event::Suspicious`.
fn suspicion(
    w: &mut World,
    idx: usize,
    grid: Option<&AggroGrid>,
    due: bool,
    aggro_sq: i64,
    leashed: &dyn Fn([i32; 3]) -> bool,
) -> Option<[i32; 3]> {
    let me = &w.units[idx];
    let before = me.brain.as_ref().and_then(|b| b.suspect);
    if grid.is_some_and(|g| !g.has_stealthed) {
        if before.is_some()
            && let Some(b) = &mut w.units[idx].brain
        {
            b.suspect = None;
        }
        return None;
    }
    let suspect = if due {
        if let Some(grid) = grid
            && me.alignment == crate::pop::Alignment::Mob
            && me.faction_id.is_none()
            && !grid.has_friendly_brain
            && grid.mob_opponents.len() <= DIRECT_OPPONENT_SCAN_MAX
        {
            let mut best: Option<(i64, EntityId)> = None;
            for &opp_idx in &grid.mob_opponents {
                let u = &w.units[opp_idx as usize];
                if u.alive() && u.stealthed && w.opposes(me, u) && leashed(u.position) {
                    let d = dist2(u.position, me.position);
                    if d <= aggro_sq
                        && w.suspects(me, u, d)
                        && best.is_none_or(|(bd, bid)| (d, u.id) < (bd, bid))
                    {
                        best = Some((d, u.id));
                    }
                }
            }
            best.map(|(_, id)| id)
        } else if let Some(grid) = grid
            && grid.cell_size > 0
        {
            let cell_size = grid.cell_size;
            let search_dist = isqrt(aggro_sq) + i64::from(grid.max_ai_step);
            let r_cells = ((search_dist + i64::from(cell_size) - 1) / i64::from(cell_size)) as i32;
            let side = i64::from(r_cells) * 2 + 1;
            if side * side <= (w.units.len() as i64).max(64) {
                let cx = me.position[0].div_euclid(cell_size);
                let cy = me.position[1].div_euclid(cell_size);
                let mut best: Option<(i64, EntityId)> = None;
                for dy in -r_cells..=r_cells {
                    for dx in -r_cells..=r_cells {
                        let mut cur = grid
                            .heads
                            .get(&(cx + dx, cy + dy))
                            .copied()
                            .unwrap_or(u32::MAX);
                        while cur != u32::MAX {
                            let u = &w.units[cur as usize];
                            if u.alive() && u.stealthed && w.opposes(me, u) && leashed(u.position) {
                                let d = dist2(u.position, me.position);
                                if d <= aggro_sq
                                    && w.suspects(me, u, d)
                                    && best.is_none_or(|(bd, bid)| (d, u.id) < (bd, bid))
                                {
                                    best = Some((d, u.id));
                                }
                            }
                            cur = grid.next[cur as usize];
                        }
                    }
                }
                best.map(|(_, id)| id)
            } else {
                w.units
                    .iter()
                    .filter(|u| u.alive() && u.stealthed && w.opposes(me, u) && leashed(u.position))
                    .map(|u| (dist2(u.position, me.position), u))
                    .filter(|&(d, u)| d <= aggro_sq && w.suspects(me, u, d))
                    .min_by_key(|&(d, u)| (d, u.id))
                    .map(|(_, u)| u.id)
            }
        } else {
            w.units
                .iter()
                .filter(|u| u.alive() && u.stealthed && w.opposes(me, u) && leashed(u.position))
                .map(|u| (dist2(u.position, me.position), u))
                .filter(|&(d, u)| d <= aggro_sq && w.suspects(me, u, d))
                .min_by_key(|&(d, u)| (d, u.id))
                .map(|(_, u)| u.id)
        }
    } else {
        before.filter(|&s| w.unit(s).is_some_and(|u| u.alive() && u.stealthed))
    };
    let who = me.id;
    if let Some(b) = &mut w.units[idx].brain {
        b.suspect = suspect;
    }
    if let Some(of) = suspect
        && before != Some(of)
    {
        w.events.push(crate::Event::Suspicious { who, of });
    }
    suspect.and_then(|s| w.unit(s)).map(|u| u.position)
}

/// The facing, in degrees (0 along +y, 90 along +x), that looks from
/// `from` to `to`. `None` when the two are at the same spot.
pub fn facing_toward(from: [i32; 3], to: [i32; 3]) -> Option<i32> {
    let (dx, dy) = ((to[0] - from[0]) as f32, (to[1] - from[1]) as f32);
    (dx != 0.0 || dy != 0.0).then(|| (dx.atan2(dy).to_degrees().round() as i32).rem_euclid(360))
}

#[cfg(test)]
mod tests {
    use super::threshold_allows;

    #[test]
    fn a_health_threshold_waits_until_the_health_is_low_enough() {
        assert!(threshold_allows(0, 100, 100));
        assert!(threshold_allows(50, 50, 100));
        assert!(threshold_allows(50, 49, 100));
        assert!(!threshold_allows(50, 51, 100));
    }

    #[test]
    fn a_new_top_threat_takes_over_only_past_110_percent() {
        use super::Brain;
        use play::EntityId;
        let (tank, dps) = (EntityId(1), EntityId(2));
        let mut b = Brain::new([0, 0, 0], vec![], 200);
        b.add_threat(tank, 1_000);
        b.add_threat(dps, 1_090);
        assert_eq!(
            b.highest_threat_target(Some(tank), |_| true),
            Some(tank),
            "109%: the current target keeps it"
        );
        b.add_threat(dps, 10);
        assert_eq!(
            b.highest_threat_target(Some(tank), |_| true),
            Some(dps),
            "110%: the switch"
        );
        assert_eq!(
            b.highest_threat_target(Some(tank), |id| id != dps),
            Some(tank),
            "a top that cannot be chased (dead or past the leash) is passed over"
        );
        b.taunt(tank, 6_000);
        assert_eq!(b.highest_threat_target(Some(dps), |_| true), Some(tank));
        assert_eq!(b.forced, Some((tank, 6_000)), "the taunt holds for its 6 s");
    }

    #[test]
    fn patrol_advances_through_waypoints_and_respects_pauses() {
        use super::{Brain, PatrolState, PatrolStyle, PatrolWaypoint};
        use crate::{Unit, World};
        use play::EntityId;

        let mut w = World::default();
        let foe = EntityId(10);
        let mut u = Unit::new(foe, 1_000, [0, 0, 0], true);
        u.speed = 12;
        let mut brain = Brain::swtor([0, 0, 0], vec![], 200, 0, None);
        brain.patrol = Some(PatrolState::new(
            vec![
                PatrolWaypoint {
                    position: [0, 0, 0],
                    pause_ms: 0,
                },
                PatrolWaypoint {
                    position: [200, 0, 0],
                    pause_ms: 100,
                },
                PatrolWaypoint {
                    position: [400, 0, 0],
                    pause_ms: 0,
                },
            ],
            PatrolStyle::Patrol,
            10,
            0,
        ));
        u.brain = Some(brain);
        w.units.push(u);

        // Step until arriving at waypoint 1 (200 cm away at 10 cm/tick: 120 cm in 12 ticks -> arrives on tick 13).
        for _ in 0..14 {
            w.step(&[]);
        }
        let pos_at_pause = w.unit(foe).unwrap().position[0];
        assert!((120..=200).contains(&pos_at_pause), "pos={pos_at_pause}");
        assert_eq!(
            w.unit(foe)
                .unwrap()
                .brain
                .as_ref()
                .unwrap()
                .patrol
                .as_ref()
                .unwrap()
                .index,
            2
        );

        // Next tick should be paused at waypoint 1.
        w.step(&[]);
        assert_eq!(w.unit(foe).unwrap().position[0], pos_at_pause);

        // After pause expires (100 ms = 4 ticks), it walks to waypoint 2 and bounces back toward 1.
        for _ in 0..25 {
            w.step(&[]);
        }
        let p = w
            .unit(foe)
            .unwrap()
            .brain
            .as_ref()
            .unwrap()
            .patrol
            .as_ref()
            .unwrap();
        assert_eq!(p.dir, -1);
        assert_eq!(p.index, 1);
    }

    #[test]
    fn patrol_forward_finishes_and_circuit_loops() {
        use super::{PatrolState, PatrolStyle, PatrolWaypoint};
        let mut rng = crate::Rng(1);
        let wps = vec![
            PatrolWaypoint {
                position: [0, 0, 0],
                pause_ms: 0,
            },
            PatrolWaypoint {
                position: [100, 0, 0],
                pause_ms: 0,
            },
        ];
        let mut fwd = PatrolState::new(wps.clone(), PatrolStyle::Forward, 5, 0);
        fwd.advance(&mut rng);
        assert_eq!(fwd.index, 1);
        assert!(!fwd.finished);
        fwd.advance(&mut rng);
        assert!(fwd.finished);

        let mut circ = PatrolState::new(wps, PatrolStyle::Circuit, 5, 0);
        circ.advance(&mut rng);
        assert_eq!(circ.index, 1);
        circ.advance(&mut rng);
        assert_eq!(circ.index, 0);
        assert!(!circ.finished);
    }

    #[test]
    fn baf_chain_pull_alerts_nearby_hostile_peers() {
        use super::Brain;
        use crate::{Unit, World};
        use play::EntityId;

        let mut w = World::default();
        let player = Unit::new(EntityId(1), 1_000, [0, 800, 0], false);
        let mut a = Unit::new(EntityId(2), 1_000, [0, 0, 0], true);
        let mut b_a = Brain::swtor([0, 0, 0], vec![], 200, 1_000, None);
        b_a.friend_aggro = 1_500;
        a.brain = Some(b_a);

        let mut b = Unit::new(EntityId(3), 1_000, [0, -1_200, 0], true);
        let mut b_b = Brain::swtor([0, -1_200, 0], vec![], 200, 1_000, None);
        b_b.friend_aggro = 1_500;
        b.brain = Some(b_b);

        let mut c = Unit::new(EntityId(4), 1_000, [0, -2_500, 0], true);
        c.brain = Some(Brain::swtor([0, -2_500, 0], vec![], 200, 1_000, None));

        // Passive (aggro = 0) peer within BAF radius must NOT be pulled.
        let mut passive = Unit::new(EntityId(5), 1_000, [200, 0, 0], true);
        passive.brain = Some(Brain::swtor([200, 0, 0], vec![], 200, 0, None));

        w.units = vec![player, a, b, c, passive];
        w.step(&[]);

        assert_eq!(w.unit(EntityId(2)).unwrap().target, Some(EntityId(1)));
        assert_eq!(w.unit(EntityId(3)).unwrap().target, Some(EntityId(1)));
        assert_eq!(w.unit(EntityId(4)).unwrap().target, Some(EntityId(1)));
        assert_eq!(w.unit(EntityId(5)).unwrap().target, None);
        assert!(w.events.iter().any(|e| matches!(
            e,
            crate::Event::Perceived {
                who: EntityId(2),
                target: EntityId(1)
            }
        )));
    }

    #[test]
    fn level_diff_and_facing_cone_aggro_scaling() {
        use super::{Brain, effective_aggro_cm, perception_aggro_cm};
        use crate::{Unit, World};
        use play::EntityId;

        assert_eq!(effective_aggro_cm(1_000, 10, 10), 1_000);
        assert_eq!(effective_aggro_cm(1_000, 10, 20), 500);
        assert_eq!(effective_aggro_cm(1_000, 20, 10), 1_500);
        assert_eq!(perception_aggro_cm(1_000, 0, [0, 0, 0], [0, 500, 0]), 1_000);
        assert_eq!(perception_aggro_cm(1_000, 0, [0, 0, 0], [500, 0, 0]), 750);
        assert_eq!(perception_aggro_cm(1_000, 0, [0, 0, 0], [0, -500, 0]), 500);

        // NPC facing +y (0 deg) with 1000cm aggro does not see player 700cm behind (-y).
        let mut w = World::default();
        let mut player = Unit::new(EntityId(1), 1_000, [0, -700, 0], false);
        player.level = 10;
        let mut foe = Unit::new(EntityId(2), 1_000, [0, 0, 0], true);
        foe.level = 10;
        foe.facing_deg = 0;
        foe.brain = Some(Brain::swtor([0, 0, 0], vec![], 200, 1_000, None));
        w.units = vec![player, foe];
        w.step(&[]);
        assert_eq!(w.unit(EntityId(2)).unwrap().target, None);
    }

    #[test]
    fn npc_weighted_ability_selection_and_attack_waves() {
        use super::Brain;
        use crate::{AbilityDef, Event, Unit, World};
        use play::EntityId;
        use play::rotation::ability;

        let mut w = World::default();
        let a1 = ability("t.heavy");
        let a2 = ability("t.light");
        let a3 = ability("t.wave");
        w.abilities.push(AbilityDef::instant(a1, 100, 1_000));
        w.abilities.push(AbilityDef::instant(a2, 100, 1_000));
        w.abilities.push(AbilityDef::instant(a3, 100, 1_000));

        let player = Unit::new(EntityId(1), 100_000, [0, 300, 0], false);
        let mut foe = Unit::new(EntityId(2), 100_000, [0, 0, 0], true);
        let mut b = Brain::swtor([0, 0, 0], vec![a1, a2, a3], 1_000, 1_000, None);
        b.chances = vec![200, 25, 250];
        b.priorities = vec![0, 0, 1];
        b.attack_waves = vec![vec![], vec![], vec![2]];
        b.pull_delay_ms = 0;
        foe.brain = Some(b);
        w.units = vec![player, foe];

        let mut c1 = 0;
        let mut c2 = 0;
        let mut c3 = 0;
        for _ in 0..6_000 {
            w.step(&[]);
            for e in &w.events {
                if let Event::Used { by, ability, .. } = *e
                    && by == EntityId(2)
                {
                    if ability == a1 {
                        c1 += 1;
                    } else if ability == a2 {
                        c2 += 1;
                    } else if ability == a3 {
                        c3 += 1;
                    }
                }
            }
        }
        assert_eq!(
            c3, 0,
            "wave-2 ability stays locked when active_wave is None"
        );
        assert!(
            c1 > c2 && c2 > 0,
            "a sure ability outnumbers a 25% one (c1={c1}, c2={c2})"
        );

        // Enable wave 2: higher-priority a3 now fires exclusively.
        w.units[1].brain.as_mut().unwrap().active_wave = Some(2);
        let mut wave_hits = 0;
        for _ in 0..65 {
            w.step(&[]);
            if w.events.iter().any(|e| matches!(e, Event::Used { by, ability, .. } if *by == EntityId(2) && *ability == a3)) {
                wave_hits += 1;
            }
        }
        assert!(wave_hits > 0);
    }

    #[test]
    fn npc_execute_checks_target_hp_and_healer_heals_ally() {
        use super::Brain;
        use crate::{AbilityDef, Event, Heal, TargetRule, Unit, World};
        use play::EntityId;
        use play::rotation::ability;

        let mut w = World::default();
        let exec = ability("t.exec");
        let basic = ability("t.basic");
        let heal = ability("t.ally_heal");
        w.abilities.push(AbilityDef::instant(exec, 500, 1_000));
        w.abilities.push(AbilityDef::instant(basic, 100, 1_000));
        let mut hdef = AbilityDef::instant(heal, 0, 2_000);
        hdef.target_rule = TargetRule::Friendly;
        hdef.heal = Some(Heal {
            coefficient: 0.0,
            standard_health: 20_000.0,
            share: (0.1, 0.1),
        });
        w.abilities.push(hdef);

        let mut player = Unit::new(EntityId(1), 100_000, [0, 300, 0], false);
        player.hp = 100_000;
        let mut dps_foe = Unit::new(EntityId(2), 100_000, [0, 0, 0], true);
        let mut b = Brain::swtor([0, 0, 0], vec![exec, basic], 1_000, 1_000, None);
        b.thresholds = vec![30, 0];
        b.target_thresholds = vec![true, false];
        b.priorities = vec![1, 0];
        b.pull_delay_ms = 0;
        dps_foe.brain = Some(b);

        let mut wounded_ally = Unit::new(EntityId(3), 10_000, [100, 0, 0], true);
        wounded_ally.hp = 3_000;
        let mut healer_foe = Unit::new(EntityId(4), 10_000, [200, 0, 0], true);
        let mut hb = Brain::swtor([200, 0, 0], vec![heal, basic], 1_000, 1_000, None);
        hb.pull_delay_ms = 0;
        healer_foe.brain = Some(hb);

        w.units = vec![player, dps_foe, wounded_ally, healer_foe];
        w.step(&[]);
        assert!(
            w.events.iter().any(|e| matches!(e, Event::Used { by, ability, .. } if *by == EntityId(2) && *ability == basic)),
            "execute waits while target is at 100% HP"
        );
        assert!(
            w.events.iter().any(|e| matches!(e, Event::Healed { by, on, .. } if *by == EntityId(4) && *on == EntityId(3))),
            "healer NPC heals wounded allied NPC"
        );

        // Drop player to 20% HP and advance past GCD: execute now fires.
        w.units[0].hp = 20_000;
        for _ in 0..65 {
            w.step(&[]);
            if w.events.iter().any(|e| matches!(e, Event::Used { by, ability, .. } if *by == EntityId(2) && *ability == exec)) {
                return;
            }
        }
        panic!("expected execute ability to fire once target dropped to 20% HP");
    }

    #[test]
    fn evade_grants_immunity_and_scrubs_state() {
        use super::Brain;
        use crate::{AbilityDef, Event, Unit, World, aura};
        use play::rotation::ability;
        use play::{Aim, EntityId};

        let mut w = World::default();
        let strike = ability("t.strike");
        w.abilities.push(AbilityDef::instant(strike, 500, 10_000));
        let player = Unit::new(EntityId(1), 100_000, [0, 0, 0], false);
        let mut foe = Unit::new(EntityId(2), 10_000, [0, 1_500, 0], true);
        foe.speed = 12;
        let mut b = Brain::swtor([0, 0, 0], vec![], 200, 0, None);
        b.leash = 1_000;
        b.add_threat(EntityId(1), 500);
        b.forced = Some((EntityId(1), 10_000));
        foe.target = Some(EntityId(1));
        foe.brain = Some(b);
        w.units = vec![player, foe];

        // Attach temporary debuff and DoT before leashing.
        let debuff = aura::AuraDef::new(ability("t.debuff"), 5_000);
        w.apply_aura(EntityId(1), EntityId(2), &debuff);
        w.periodics.push(crate::PeriodicInstance {
            ability: strike,
            source: EntityId(1),
            target: EntityId(2),
            tick_amount: 100,
            interval_ms: 500,
            next_tick: 500,
            ends: 5_000,
            is_heal: false,
            attack: crate::Attack::Force,
            damage_type: crate::DamageType::Internal,
            can_crit: false,
            lifesteal: 0,
            threat_multiplier: 100,
        });

        // Player is at [0,0,0], foe is at [0, 1500, 0] (> leash 1000 from [0,0,0]? Wait: player is at [0,0,0] which is within 1000 of home [0,0,0]!).
        // Move player outside leash [0, -2000, 0].
        w.units[0].position = [0, -2_000, 0];
        w.step(&[]);
        assert!(
            w.unit(EntityId(2)).unwrap().evading,
            "leashing sets evading"
        );
        assert!(
            w.unit(EntityId(2))
                .unwrap()
                .brain
                .as_ref()
                .unwrap()
                .threat
                .is_empty()
        );
        assert_eq!(
            w.unit(EntityId(2)).unwrap().brain.as_ref().unwrap().forced,
            None
        );
        assert!(w.periodics.is_empty(), "periodics scrubbed on evade");
        assert!(w.auras.is_empty(), "temporary debuffs scrubbed on evade");

        // Attacking an evading NPC is resisted and deals 0 damage.
        let hp_before = w.unit(EntityId(2)).unwrap().hp;
        let _ = w.use_ability(EntityId(1), strike, Aim::Target(EntityId(2)));
        assert_eq!(w.unit(EntityId(2)).unwrap().hp, hp_before);
        assert!(
            w.events
                .iter()
                .any(|e| matches!(e, Event::Resisted { on, .. } if *on == EntityId(2)))
        );
    }

    #[test]
    fn respawn_clears_threat_and_auras() {
        use super::Brain;
        use crate::{AbilityDef, Unit, World, aura};
        use play::EntityId;
        use play::rotation::ability;

        let mut w = World::default();
        let mut foe = Unit::new(EntityId(2), 10_000, [300, 0, 0], true);
        let mut b = Brain::swtor([100, 0, 0], vec![], 200, 0, None);
        b.add_threat(EntityId(1), 500);
        b.forced = Some((EntityId(1), 10_000));
        foe.hp = 0;
        foe.taunted_by = Some((EntityId(1), 10_000));
        foe.brain = Some(b);
        w.units = vec![Unit::new(EntityId(1), 10_000, [0, 0, 0], false), foe];
        w.abilities
            .push(AbilityDef::instant(ability("t.dot"), 100, 1_000));
        w.apply_aura(
            EntityId(1),
            EntityId(2),
            &aura::AuraDef::new(ability("t.debuff"), 5_000),
        );

        w.reset_unit_for_respawn(EntityId(2));
        let u = w.unit(EntityId(2)).unwrap();
        assert_eq!(u.hp, 10_000);
        assert_eq!(u.position, [100, 0, 0]);
        assert_eq!(u.taunted_by, None);
        assert!(u.brain.as_ref().unwrap().threat.is_empty());
        assert_eq!(u.brain.as_ref().unwrap().forced, None);
        assert!(w.auras.is_empty());
    }

    #[test]
    fn an_enemy_closes_to_its_reach_from_the_edge_of_the_larger_body() {
        use super::Brain;
        use crate::{Unit, World, dist2, isqrt};
        use play::EntityId;

        for (radius, body) in [(100, 100), (700, 700), (6, 100)] {
            let mut w = World::default();
            let player = Unit::new(EntityId(1), 50_000, [0, 0, 0], false);
            let mut foe = Unit::new(EntityId(2), 10_000, [2_000, 0, 0], true);
            foe.body_radius = radius;
            foe.target = Some(player.id);
            let mut brain = Brain::new([2_000, 0, 0], vec![], 400);
            brain.add_threat(player.id, 1);
            foe.brain = Some(brain);
            w.units = vec![player, foe];
            for _ in 0..200 {
                w.step(&[]);
            }
            // 85% of 4 m, and it walks 18 cm a step.
            let away = isqrt(dist2(w.unit(EntityId(2)).unwrap().position, [0, 0, 0]));
            let stop = 340 + body;
            assert!(
                (stop - 20..=stop).contains(&away),
                "radius {radius}: {away}"
            );
        }
    }

    #[test]
    fn enemies_separate_and_path_around_each_other() {
        use super::{Brain, NPC_SEPARATION_CM};
        use crate::{AbilityDef, Unit, World, dist2, isqrt};
        use play::EntityId;
        use play::rotation::ability;

        let mut w = World::default();
        let strike = ability("t.strike");
        w.abilities.push(AbilityDef::instant(strike, 100, 400));

        let player = Unit::new(EntityId(1), 50_000, [0, 0, 0], false);
        let mut f1 = Unit::new(EntityId(2), 10_000, [700, 0, 0], true);
        let mut f2 = Unit::new(EntityId(3), 10_000, [700, 0, 0], true);
        f1.brain = Some(Brain::new([700, 0, 0], vec![strike], 400));
        f2.brain = Some(Brain::new([700, 0, 0], vec![strike], 400));
        w.units = vec![player, f1, f2];

        for _ in 0..80 {
            w.step(&[]);
        }
        let p1 = w.unit(EntityId(2)).unwrap().position;
        let p2 = w.unit(EntityId(3)).unwrap().position;
        let sep = isqrt(dist2(p1, p2));
        assert!(
            sep >= i64::from(NPC_SEPARATION_CM - 20),
            "overlapping enemies should separate (got {sep} cm)"
        );

        // Enemy placed directly behind another along the line to the player steers around it.
        let mut w2 = World::default();
        w2.abilities.push(AbilityDef::instant(strike, 100, 400));
        let p = Unit::new(EntityId(1), 50_000, [0, 0, 0], false);
        let mut front = Unit::new(EntityId(2), 10_000, [450, 0, 0], true);
        let mut back = Unit::new(EntityId(3), 10_000, [580, 0, 0], true);
        front.brain = Some(Brain::new([450, 0, 0], vec![strike], 400));
        back.brain = Some(Brain::new([580, 0, 0], vec![strike], 400));
        w2.units = vec![p, front, back];

        for _ in 0..40 {
            w2.step(&[]);
        }
        let back_pos = w2.unit(EntityId(3)).unwrap().position;
        assert!(
            back_pos[1].abs() > 10,
            "rear enemy should steer laterally around front peer (pos={back_pos:?})"
        );
    }

    #[test]
    fn enemies_stagger_and_desync_attacks_on_same_target() {
        use super::{Brain, PEER_ATTACK_SPACING_MS};
        use crate::{AbilityDef, Event, Unit, World};
        use play::EntityId;
        use play::rotation::ability;

        let mut w = World::default();
        let strike = ability("t.strike");
        w.abilities.push(AbilityDef::instant(strike, 100, 400));

        let player = Unit::new(EntityId(1), 50_000, [0, 0, 0], false);
        let mut f1 = Unit::new(EntityId(2), 10_000, [200, 0, 0], true);
        let mut f2 = Unit::new(EntityId(3), 10_000, [200, 150, 0], true);
        let mut f3 = Unit::new(EntityId(4), 10_000, [200, -150, 0], true);
        f1.brain = Some(Brain::swtor([200, 0, 0], vec![strike], 400, 800, Some(9)));
        f2.brain = Some(Brain::swtor([200, 150, 0], vec![strike], 400, 800, Some(9)));
        f3.brain = Some(Brain::swtor(
            [200, -150, 0],
            vec![strike],
            400,
            800,
            Some(9),
        ));
        w.units = vec![player, f1, f2, f3];

        let mut attack_times: Vec<(u64, EntityId)> = Vec::new();
        for _ in 0..120 {
            w.step(&[]);
            for e in &w.events {
                if let Event::Used { by, .. } = *e
                    && by != EntityId(1)
                {
                    attack_times.push((w.now, by));
                }
            }
        }
        assert!(attack_times.len() >= 3, "expected at least 3 enemy attacks");
        for pair in attack_times.windows(2) {
            let dt = pair[1].0.saturating_sub(pair[0].0);
            assert!(
                dt >= PEER_ATTACK_SPACING_MS,
                "consecutive enemy attacks too close: {dt} ms ({:?})",
                pair
            );
        }
    }

    #[test]
    fn swtor_brain_acquires_opposing_faction_within_18m_cap_and_resets_tag_on_leash() {
        use crate::{Unit, World, ai::Brain, factions::FactionEntry};
        use play::EntityId;
        use std::collections::BTreeSet;

        let fac_a: i64 = 101;
        let fac_b: i64 = 202;

        let mut w = World::default();
        w.factions.insert(
            fac_a,
            FactionEntry {
                republic_hostile: false,
                empire_hostile: true,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([fac_b]),
                defended_factions: BTreeSet::new(),
            },
        );
        w.factions.insert(
            fac_b,
            FactionEntry {
                republic_hostile: true,
                empire_hostile: true,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([fac_a]),
                defended_factions: BTreeSet::new(),
            },
        );

        // NPC A has 30 m aggro, but NPC-vs-NPC pulls cap at 18 m (1800 cm).
        let mut npc_a = Unit::new(EntityId(10), 1_000, [0, 0, 0], false);
        npc_a.faction_id = Some(fac_a);
        let mut brain_a = Brain::swtor([0, 0, 0], vec![], 200, 3_000, None);
        brain_a.leash = 1_000;
        npc_a.brain = Some(brain_a);

        // Far opposing NPC at 20 m (2000 cm) -> outside 18 m cap.
        let mut npc_far = Unit::new(EntityId(11), 1_000, [2_000, 0, 0], true);
        npc_far.faction_id = Some(fac_b);

        w.units = vec![npc_a, npc_far];
        w.step(&[]);
        assert_eq!(w.unit(EntityId(10)).unwrap().target, None);

        // Move opposing NPC to 10 m (1000 cm, within 18 m cap and 10 m leash).
        w.units[1].position = [1_000, 0, 0];
        w.units[0].engaged_by_player = true;
        w.step(&[]);
        assert_eq!(w.unit(EntityId(10)).unwrap().target, Some(EntityId(11)));

        // Move npc_a away from home and opposing NPC past leash (15 m > 10 m leash):
        // npc_a leashes, enters evading, and resets engaged_by_player.
        w.units[0].position = [500, 0, 0];
        w.units[1].position = [1_500, 0, 0];
        w.step(&[]);
        let a_after = w.unit(EntityId(10)).unwrap();
        assert_eq!(a_after.target, None);
        assert!(a_after.evading);
        assert!(!a_after.engaged_by_player);
    }

    #[test]
    fn defended_factions_assists_attacked_ally_within_range() {
        use crate::{AbilityDef, Unit, World, ai::Brain, factions::FactionEntry};
        use play::{AbilityId, Aim, EntityId, Intent};
        use std::collections::BTreeSet;

        let rep: i64 = 100;
        let guard_help: i64 = 101;
        let hostile: i64 = 200;

        let mut w = World::default();
        w.factions.insert(
            rep,
            FactionEntry {
                republic_hostile: false,
                empire_hostile: true,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::new(),
                defended_factions: BTreeSet::new(),
            },
        );
        w.factions.insert(
            guard_help,
            FactionEntry {
                republic_hostile: false,
                empire_hostile: false,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::new(),
                defended_factions: BTreeSet::from([rep]),
            },
        );
        w.factions.insert(
            hostile,
            FactionEntry {
                republic_hostile: true,
                empire_hostile: true,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([rep]),
                defended_factions: BTreeSet::new(),
            },
        );

        let strike = AbilityId(9001);
        let mut def = AbilityDef::instant(strike, 100, 500);
        def.cooldown = 0;
        w.abilities.push(def);

        let mut attacker = Unit::new(EntityId(10), 1_000, [0, 0, 0], true);
        attacker.faction_id = Some(hostile);
        attacker.stats.accuracy = 1000;

        let mut ally = Unit::new(EntityId(11), 1_000, [100, 0, 0], false);
        ally.faction_id = Some(rep);
        ally.stats.defence = 0;

        let mut guard = Unit::new(EntityId(12), 1_000, [500, 0, 0], false);
        guard.faction_id = Some(guard_help);
        guard.brain = Some(Brain::swtor([500, 0, 0], vec![], 200, 0, None));

        w.units = vec![attacker, ally, guard];

        w.step(&[(
            EntityId(10),
            Intent::Use {
                ability: strike,
                aim: Aim::Target(EntityId(11)),
            },
        )]);

        let guard_after = w.unit(EntityId(12)).unwrap();
        assert_eq!(guard_after.target, Some(EntityId(10)));
        assert!(!guard_after.brain.as_ref().unwrap().threat.is_empty());
    }

    /// One enemy with a 10% special ranked above a sure basic attack, and
    /// how often it uses each in 5 minutes.
    #[test]
    fn a_failed_chance_roll_falls_through_to_the_next_ability() {
        use super::Brain;
        use crate::{AbilityDef, Event, Unit, World};
        use play::EntityId;
        use play::rotation::ability;

        let (special, basic) = (ability("t.special"), ability("t.basic"));
        let count = |kit: Vec<play::AbilityId>, chances: Vec<u32>, priorities: Vec<i64>| {
            let mut w = World::default();
            for a in [special, basic] {
                w.abilities.push(AbilityDef::instant(a, 1, 1_000));
            }
            let player = Unit::new(EntityId(1), 10_000_000, [0, 300, 0], false);
            let mut foe = Unit::new(EntityId(2), 1_000, [0, 0, 0], true);
            let mut b = Brain::swtor([0, 0, 0], kit, 1_000, 1_000, None);
            b.chances = chances;
            b.priorities = priorities;
            foe.brain = Some(b);
            w.units = vec![player, foe];
            let (mut specials, mut basics) = (0, 0);
            for _ in 0..12_000 {
                w.step(&[]);
                for e in &w.events {
                    if let Event::Used { by, ability, .. } = *e
                        && by == EntityId(2)
                    {
                        if ability == special {
                            specials += 1;
                        } else {
                            basics += 1;
                        }
                    }
                }
            }
            (specials, basics)
        };
        let (s, b) = count(vec![special, basic], vec![10, 100], vec![1, 0]);
        assert!(s > 0 && s * 4 < b, "10% special: {s} of {}", s + b);
        let (s, b) = count(vec![basic, special], vec![100, 65], vec![0, 0]);
        let share = s * 100 / (s + b);
        assert!((50..=80).contains(&share), "65% special: {share}%");
        // With nothing sure to fall back on it rolls once a global cooldown,
        // not every tick.
        let (s, _) = count(vec![special], vec![10], vec![0]);
        assert!((5..=45).contains(&s), "10% alone: {s} in 200 rolls");
    }

    #[test]
    fn a_wall_hides_a_foe_and_breaks_a_cast_at_it() {
        use super::Brain;
        use crate::{AbilityDef, SightHook, Unit, World};
        use play::EntityId;
        use play::rotation::ability;

        let bolt = ability("t.bolt");
        let mut def = AbilityDef::instant(bolt, 100, 2_000);
        def.activation = Some(swtor_prep::combat::Activation::Cast { ms: 2_000 });
        def.flags.requires_line_of_sight = true;
        let mut w = World::default();
        w.abilities.push(def);
        let player = Unit::new(EntityId(1), 100_000, [0, 800, 0], false);
        let mut foe = Unit::new(EntityId(2), 1_000, [0, 0, 0], true);
        foe.brain = Some(Brain::swtor([0, 0, 0], vec![bolt], 1_500, 1_000, None));
        w.units = vec![player, foe];
        let wall = || Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| true));

        w.sight = wall();
        for _ in 0..80 {
            w.step(&[]);
        }
        assert_eq!(w.units[1].target, None, "it cannot see through the wall");

        w.sight = None;
        for _ in 0..60 {
            w.step(&[]);
        }
        assert_eq!(w.units[1].target, Some(EntityId(1)));
        assert!(w.units[1].caster.activating.is_some());

        w.sight = wall();
        for _ in 0..100 {
            w.step(&[]);
        }
        assert!(w.units[1].caster.activating.is_none());
        assert_eq!(w.units[0].hp, 100_000, "the broken cast never lands");
    }

    #[test]
    fn a_linked_pack_gives_up_together_and_far_bystanders_stay_out() {
        use super::Brain;
        use crate::{Event, Unit, World, dist2, isqrt};
        use play::EntityId;

        let foe = |id: u32, x: i32, friend: i32, group: Option<u32>| {
            let mut u = Unit::new(EntityId(id), 1_000, [x, 0, 0], true);
            let mut b = Brain::swtor([x, 0, 0], vec![], 200, 1_000, group);
            b.friend_aggro = friend;
            u.brain = Some(b);
            u
        };
        let mut w = World::default();
        let player = Unit::new(EntityId(1), 100_000, [-500, 0, 0], false);
        w.units = vec![player, foe(2, 0, 0, Some(1)), foe(3, 1_500, 0, Some(1))];
        w.step(&[]);
        let engaged = |w: &World| w.units[1..].iter().filter(|u| u.target.is_some()).count();
        assert_eq!(engaged(&w), 2);

        // 30 m from the first post and 45 m from the second.
        w.units[0].position = [-3_000, 0, 0];
        for _ in 0..600 {
            w.step(&[]);
        }
        assert_eq!(engaged(&w), 2, "the pack holds together");
        let strayed = isqrt(dist2(w.units[2].position, [1_500, 0, 0]));
        assert!(strayed <= 4_000, "it keeps to its own leash ({strayed} cm)");

        // Past every post, they all give up at once.
        w.units[0].position = [-4_500, 0, 0];
        w.step(&[]);
        assert_eq!(engaged(&w), 0);

        // Unlinked: a neighbour in call range stays out when the foe is past
        // its own leash.
        let mut w = World::default();
        let player = Unit::new(EntityId(1), 100_000, [0, 800, 0], false);
        w.units = vec![player, foe(2, 0, 9_000, None), foe(3, 6_000, 9_000, None)];
        for _ in 0..40 {
            w.step(&[]);
            assert!(!w.events.iter().any(|e| matches!(e, Event::Leashed { .. })));
        }
        assert_eq!(w.units[1].target, Some(EntityId(1)));
        assert_eq!(w.units[2].target, None);
    }
}
