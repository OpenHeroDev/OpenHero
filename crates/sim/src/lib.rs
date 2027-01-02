//! The world, one fixed tick at a time.
//!
//! - **Deterministic.** Times in milliseconds, hit points and resources in
//!   hundredths, positions in centimetres: integers only. Peers that apply
//!   the same intents in the same order hold the same world, which
//!   `World::hash` checks (co-op, replays, tests).
//! - **Intents only.** A key press, a gamepad chord, hold-to-attack and the
//!   one-button rotation all arrive as `play::Intent`s; the sim can't tell
//!   them apart and checks them all the same way (`World::use_ability`).
//! - **Mechanics from `swtor_prep::combat`:** casts, channels, cooldowns
//!   with alacrity, resource pools, timed buffs and debuffs.
//! - **Abilities are data** (`AbilityDef`), filled from the GOM's `abl.*`
//!   nodes rather than written in code: `swtor_world::combat::definition`
//!   builds one from a record and the install's own tables.
//! - **Aimed or targeted.** An ability goes to a target, or (action camera)
//!   along a direction, striking the first enemy in reach or nothing.
//! - **Faithful first** (`Rules`): by default the world plays by SWTOR's
//!   rules. Each extra combat rule has its own switch. One lets an attack go
//!   along a direction. One lets players block: blocking cuts weapon damage,
//!   and a blocked heavy blow staggers its attacker (`Defence`).
//! - **Enemies act through the same rules** (`ai`): their intents go
//!   through `use_ability` like the player's.

pub mod action;
pub mod ai;
pub mod aura;
pub mod autopilot;
pub mod combat_log;
pub mod companion_ai;
pub mod companions;
pub mod consumables;
pub mod defeat;
pub mod demo;
pub mod factions;
pub mod pop;
pub mod progression;
pub mod quests;
pub mod reaction;
pub mod resolve;
pub mod route;
pub mod stealth;
pub mod tactical;
pub mod tuning;

pub use action::{
    BLOCK_DEBT_MAX, DodgeState, HEADSHOT_CRIT_BONUS, Maneuver, ShotAim, TelegraphKind,
};
pub use factions::{FactionEntry, FactionMatrix};
pub use play::{CoverOrder, CoverPoint};
pub use pop::{Alignment, PopArchetype, PopBehavior};

use std::fmt;
use std::sync::Arc;

use action::AimGain;
use play::{AbilityId, Aim, EntityId, Intent};
use resolve::{Attack, DamageType, Outcome, Rng, Stats, Strike};
use swtor_prep::combat::{self, Activation, Buffs, CastEvent, Caster, Centi, Ms, Pool};

/// Milliseconds per tick (40 a second).
pub const TICK: Ms = 25;
/// The global cooldown, before alacrity: the base of the tiers
/// `swtor_prep::combat::gcd_at_pace` steps down in (1.5 s, 1.4 s, ...).
pub const GCD: Ms = combat::BASE_GCD;
/// How long a stagger stops its victim.
pub const STAGGER: Ms = 1_500;
/// How long a taunt with no duration of its own holds its target: SWTOR's
/// taunts last 6 s.
pub const TAUNT_MS: Ms = 6_000;
/// How much less damage a taunted unit deals to anyone but its taunter, in
/// percent (the taunts' own effect carries 0.3).
pub const TAUNT_DAMAGE_CUT: Centi = 30;
/// After a stagger, how long before the same unit can be staggered again
/// (in the spirit of SWTOR's Resolve: no stagger-locking).
pub const STAGGER_IMMUNITY: Ms = 10_000;
/// Share of damage a block lets through, in percent.
pub const BLOCKED_PERCENT: i64 = 25;
/// Abilities with at most this reach (cm) are melee: they strike in a wide
/// arc in front when aimed; longer ones along a narrow line.
pub const MELEE_REACH: i32 = 500;
/// Base SWTOR run pace at 40 Hz: 0.6 world units/s = 6.0 m/s = 15 cm/tick.
pub const BASE_RUN_SPEED: i32 = 15;
/// SWTOR Sprint pace out of combat (+35% haste): 8.1 m/s = 20 cm/tick.
pub const SPRINT_SPEED: i32 = 20;
/// Walk toggle pace at 40 Hz: 3.2 m/s = 8 cm/tick.
pub const WALK_SPEED: i32 = 8;
/// Distance below which a settle step does not cancel an active channel (0.5 m).
pub const CHANNEL_MOVE_TOLERANCE_CM: i32 = 50;
/// How far one hit pushes a cast back, in ms, and how far a cast can be
/// pushed back in all. The game's combat table holds both
/// (`ablPushbackBase` 500 ms and `ablPushbackLimit` 1000 ms).
pub const CAST_PUSHBACK_MS: Ms = 500;
pub const CAST_PUSHBACK_LIMIT_MS: Ms = 1_000;
/// The ranged defense, per mille, that a unit which is not a player has while
/// it is in cover (+20%). A player gets the same amount only from Hold
/// Position, through [`Unit::cover_aura`].
pub const COVER_RANGED_DEFENCE: i32 = 200;

/// SWTOR `ablTargetRule` enum governing who or what an ability targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TargetRule {
    /// Self or untargeted (`0`).
    #[default]
    SelfOrNone,
    /// Hostile target (`2`).
    Enemy,
    /// Friendly target (`3`).
    Friendly,
    /// Ground-targeted area of effect (`9`).
    GroundAoE,
    /// Self-movement / toggle (`11`).
    SelfMovement,
    /// Special target (`16`).
    Special,
    /// Persistent ground area (`21`).
    PersistentGround,
}

impl TargetRule {
    pub fn from_gom_enum(v: i64) -> Self {
        match v {
            0 => TargetRule::SelfOrNone,
            2 => TargetRule::Enemy,
            3 => TargetRule::Friendly,
            9 => TargetRule::GroundAoE,
            11 => TargetRule::SelfMovement,
            16 => TargetRule::Special,
            21 => TargetRule::PersistentGround,
            _ => TargetRule::Enemy,
        }
    }
}

/// Which of an ability's cost fields pays for it (`ablForceCost`,
/// `ablEnergyCost`, `ablActionPointCost`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CostSlot {
    #[default]
    None,
    Force,
    Energy,
    ActionPoints,
}

/// A class's secondary resource bar: Centering/Fury, Upper Hand/Tactical
/// Advantage, Supercharge or Energy Lode/Power Lode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StackKind {
    /// Sentinel Centering and Marauder Fury, 0 to 30.
    Centering,
    /// Scoundrel Upper Hand and Operative Tactical Advantage, 0 to 3.
    UpperHand,
    /// Commando and Mercenary Supercharge, 0 to 10.
    Supercharge,
    /// Vanguard and Powertech Energy Lode (Power Lode), 0 to 4.
    EnergyLode,
}

impl StackKind {
    pub const ALL: [StackKind; 4] = [
        StackKind::Centering,
        StackKind::UpperHand,
        StackKind::Supercharge,
        StackKind::EnergyLode,
    ];

    pub fn index(self) -> usize {
        match self {
            StackKind::Centering => 0,
            StackKind::UpperHand => 1,
            StackKind::Supercharge => 2,
            StackKind::EnergyLode => 3,
        }
    }

    pub fn max(self) -> u32 {
        match self {
            StackKind::Centering => 30,
            StackKind::UpperHand => 3,
            StackKind::Supercharge => 10,
            StackKind::EnergyLode => 4,
        }
    }
}

/// How many stacks of one secondary bar a unit holds, and its cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackPool {
    pub count: u32,
    pub max: u32,
}

impl StackPool {
    pub fn new(max: u32) -> Self {
        Self { count: 0, max }
    }

    pub fn can(&self, n: u32) -> bool {
        self.count >= n
    }

    pub fn add(&mut self, n: u32) {
        self.count = (self.count + n).min(self.max);
    }

    pub fn spend(&mut self, n: u32) -> bool {
        if !self.can(n) {
            return false;
        }
        self.count -= n;
        true
    }
}

/// Area-of-effect target filter shape (sphere, cone, or ground circle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AoE {
    #[default]
    None,
    /// Sphere centered on target (or caster when `range == 0`), radius in cm.
    Sphere { radius_cm: i32, max_targets: u8 },
    /// Frontal cone from caster, range in cm and half-arc in degrees.
    Cone {
        range_cm: i32,
        half_arc_deg: u16,
        max_targets: u8,
    },
    /// Ground-targeted circle at `Aim::Ground` (or target position), radius in cm.
    GroundCircle { radius_cm: i32, max_targets: u8 },
}

/// Periodic damage-over-time or heal-over-time effect applied on hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodicEffect {
    pub tick_amount: Centi,
    pub interval_ms: Ms,
    pub duration_ms: Ms,
    pub is_heal: bool,
}

/// Active periodic DoT or HoT instance ticked deterministically by `World::step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodicInstance {
    pub ability: AbilityId,
    pub source: EntityId,
    pub target: EntityId,
    pub tick_amount: Centi,
    pub interval_ms: Ms,
    pub next_tick: Ms,
    pub ends: Ms,
    pub is_heal: bool,
    pub attack: Attack,
    pub damage_type: DamageType,
    pub can_crit: bool,
    /// The share of the damage a tick deals that the caster heals for, per
    /// mille, with its lifesteal bonuses worked out when it was set.
    pub lifesteal: i32,
    /// Threat multiplier in percent (`100` = 1.0x) from the source ability.
    pub threat_multiplier: i32,
}

/// Persistent ground hazard or healing area spawned by `TargetRule::PersistentGround`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroundZone {
    pub ability: AbilityId,
    pub source: EntityId,
    pub center: [i32; 3],
    pub radius_cm: i32,
    pub max_targets: u8,
    pub tick_amount: Centi,
    pub interval_ms: Ms,
    pub next_tick: Ms,
    pub ends: Ms,
    pub attack: Attack,
    pub damage_type: DamageType,
    pub can_crit: bool,
    pub is_heal: bool,
}

/// Incoming attack direction relative to defender facing, split at `45°` and `135°`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactQuadrant {
    Front,
    LeftFlank,
    RightFlank,
    Rear,
}

/// Classifies an attack coming from `attack_from_deg` against a defender facing
/// `defender_facing_deg` into SWTOR's four quadrants (`±45°` front, `±135°` rear).
pub fn impact_quadrant(defender_facing_deg: i32, attack_from_deg: i32) -> ImpactQuadrant {
    let mut rel = (attack_from_deg - defender_facing_deg).rem_euclid(360);
    if rel > 180 {
        rel -= 360;
    }
    let abs = rel.abs();
    if abs <= 45 {
        ImpactQuadrant::Front
    } else if abs > 135 {
        ImpactQuadrant::Rear
    } else if rel < 0 {
        ImpactQuadrant::LeftFlank
    } else {
        ImpactQuadrant::RightFlank
    }
}

/// Which rules the world plays by. The default is SWTOR's own; anything
/// the original doesn't have is opt-in here, so the faithful game is never
/// changed by an extra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rules {
    /// Players can roll out of the way (`Intent::Dodge`), and attacks miss
    /// them during the first part of the roll.
    pub dodge: bool,
    /// Players with a melee weapon can block (`Intent::Block`). A blocked hit
    /// costs their class resource. A blocked heavy blow staggers its attacker.
    pub block: bool,
    /// Players have light and heavy attacks outside the global cooldown.
    pub light_heavy: bool,
    /// Players can bash an enemy to interrupt its cast (`Intent::Bash`).
    pub bash: bool,
    /// Players can break out of a stun or a knockdown (`Intent::BreakFree`).
    pub break_free: bool,
    /// Interrupted and blocked enemies go off balance, and a full heavy
    /// attack against one of them deals more damage and knocks it down.
    pub off_balance: bool,
    /// Players can sprint in combat (`Intent::Sprint`).
    pub sprint: bool,
    /// An attack may go along a direction (`Aim::Facing`) and strike whatever
    /// is there, or nothing. Without this rule a direction means the current
    /// target.
    pub free_aim: bool,
    /// Aiming a ranged weapon (`Intent::Aim`) raises accuracy and critical
    /// chance, and halves movement speed.
    pub aim_bonus: bool,
    /// An attack made with the crosshair on its target's head has a higher
    /// critical chance.
    pub headshots: bool,
    /// A player's melee swing also hurts every other enemy that the weapon
    /// passes through (`Intent::SweepHit`), and hurts the others in front of
    /// a free attack in full.
    pub sweep: bool,
}

impl Rules {
    /// Every extra except headshots and the swings that hurt every enemy.
    pub const fn all_extras() -> Self {
        Rules {
            dodge: true,
            block: true,
            light_heavy: true,
            bash: true,
            break_free: true,
            off_balance: true,
            sprint: true,
            free_aim: true,
            aim_bonus: true,
            headshots: false,
            sweep: false,
        }
    }

    /// Whether any extra rule is on.
    pub fn any(self) -> bool {
        self != Rules::default()
    }
}

/// How much of its normal damage a kind of attack deals, in percent. These are
/// the player's settings, not SWTOR's rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageScale {
    /// The player's own weapon attacks.
    pub weapon: u32,
    /// The player's own Force and tech attacks.
    pub power: u32,
    /// Every attack of an enemy on the player's side.
    pub enemies: u32,
    /// Every attack of the player's companions and other allies on an enemy.
    pub allies: u32,
}

impl Default for DamageScale {
    fn default() -> Self {
        DamageScale {
            weapon: 100,
            power: 100,
            enemies: 100,
            allies: 100,
        }
    }
}

/// How far above its feet a standing unit sees from and is seen at, in cm.
pub const SIGHT_EYE_HEIGHT_CM: i32 = 180;
/// How far above its feet a unit in natural cover sees from, in cm. It is
/// also the higher of the two points at which it is seen.
pub const COVER_EYE_HEIGHT_CM: i32 = 140;
/// The lower point at which a unit in natural cover is seen, in cm above its
/// feet.
pub const COVER_LOW_POINT_CM: i32 = 50;
/// How far above its feet a unit in crouched (portable) cover sees from, in
/// cm. It is also the higher of the two points at which it is seen.
pub const CROUCH_EYE_HEIGHT_CM: i32 = 165;
/// The lower point at which a unit in crouched cover is seen, in cm above its
/// feet.
pub const CROUCH_LOW_POINT_CM: i32 = 80;
/// How far behind a unit in cover the lower point stands, in cm. Behind means
/// away from the side that the cover faces.
pub const LOW_POINT_BACK_CM: i32 = 20;
/// How far above the ground a way must be clear for a unit to walk along it,
/// in cm (inferred).
pub const WALK_CLEAR_HEIGHT_CM: i32 = 150;

/// How far a unit's body reaches from its centre when nothing else is known,
/// in cm. Every player and nearly every body in SWTOR has this radius.
pub const DEFAULT_BODY_RADIUS_CM: i32 = 100;

/// How far a shot flies from where it was fired before it ends, in cm.
pub const SHOT_MAX_CM: i32 = 10_000;

/// `at` raised by `cm`.
pub(crate) fn raised(at: [i32; 3], cm: i32) -> [i32; 3] {
    [at[0], at[1], at[2] + cm]
}

/// Whether a squared distance is no more than `cm`.
pub(crate) fn within(dist2_cm: i64, cm: i32) -> bool {
    cm >= 0 && dist2_cm <= i64::from(cm).pow(2)
}

/// A line-of-sight test between two points of the world, in centimetres. The
/// line runs exactly from `from` to `to`, and the test adds no height.
/// [`Unit::eye_point`] and [`Unit::sight_points`] give a unit's points. The
/// viewer supplies a test backed by the area's collision. A world without one
/// treats every line as clear.
pub trait Sight: Send + Sync {
    fn blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool;
}

impl<F> Sight for F
where
    F: Fn([i32; 3], [i32; 3]) -> bool + Send + Sync,
{
    fn blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
        self(from, to)
    }
}

/// The sight checker on a `World`; clones share the same checker.
#[derive(Clone)]
pub struct SightHook(Arc<dyn Sight>);

impl fmt::Debug for SightHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SightHook")
    }
}

impl Sight for SightHook {
    fn blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
        self.0.blocked(from, to)
    }
}

impl SightHook {
    pub fn new(sight: impl Sight + 'static) -> Self {
        SightHook(Arc::new(sight))
    }
}

/// What blocking does against an ability (`Rules::block` only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Defence {
    /// Force and tech attacks, area effects: blocking does nothing.
    Unblockable,
    /// Ordinary weapon attacks: blocking cuts the damage.
    #[default]
    Blockable,
    /// Heavy wound-up blows and charges: blocking cuts the damage and
    /// staggers the attacker.
    Staggers,
}

/// What a heal needs from the game's own data: the coefficient on the
/// caster's bonus healing, the standard health of the level the ability
/// trains at, and the share of it the heal restores, minimum to maximum
/// (`fmt_swtor::gom::known::Damage`, read by `swtor_world::combat`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heal {
    pub coefficient: f32,
    pub standard_health: f32,
    pub share: (f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AbilityDef {
    pub id: AbilityId,
    /// Hundredths of the caster's resource.
    pub cost: Centi,
    /// Which of its cost fields pays for it, for the HUD's cost slot.
    pub cost_slot: CostSlot,
    /// Secondary stacks it needs and spends (`None` when it needs none).
    pub stack_cost: Option<(StackKind, u32)>,
    /// Secondary stacks using it grants (`None` when it grants none).
    pub stack_gain: Option<(StackKind, u32)>,
    /// Resource given back when it lands (builders).
    pub builds: Centi,
    pub cooldown: Ms,
    /// Triggers the global cooldown (most abilities); off-GCD ones don't.
    pub on_gcd: bool,
    /// `None` is instant.
    pub activation: Option<Activation>,
    pub interruptible: bool,
    /// Per hit (per tick for a channel).
    pub damage: Centi,
    /// The share of the damage it deals that the attacker heals for, per
    /// mille (its damage action's `HealthStealPercentage`; 500 is half).
    pub lifesteal: i32,
    /// A heal it performs instead of striking (`Heal`); `None` for a
    /// damage ability.
    pub heal: Option<Heal>,
    /// Centimetres; 0 means self only.
    pub range: i32,
    /// Minimum range in centimetres (`ablMinRange`); 0 means no minimum.
    pub min_range: i32,
    /// SWTOR target rule (`ablTargetRule`).
    pub target_rule: TargetRule,
    /// Optional multi-target area-of-effect shape (`Sphere`, `Cone`, `GroundCircle`).
    pub aoe: AoE,
    /// Toggles stealth (`BecomeStealthed`, action 29).
    pub stealth: bool,
    /// Forces target onto caster and raises threat to top of threat table.
    pub taunt: bool,
    /// How long a taunt holds its target on the caster, in milliseconds
    /// (its effect's duration; 0 means [`TAUNT_MS`]).
    pub taunt_ms: Ms,
    /// Threat multiplier in percent (default `100`; action 11).
    pub threat_multiplier: i32,
    /// Optional periodic DoT/HoT applied when the ability lands.
    pub periodic: Option<PeriodicEffect>,
    /// A debuff it leaves on the target: (id, ms).
    pub debuff: Option<(AbilityId, Ms)>,
    /// `Rules::block` only: what a block does against it.
    pub defence: Defence,
    /// How it is resolved (`resolve`): weapon or Force/tech, and which
    /// damage type, for defence, resists and armour.
    pub attack: Attack,
    pub damage_type: DamageType,
    pub can_crit: bool,
    /// Interrupts the target's interruptible cast, locking that ability for
    /// this many ms (0: not an interrupt).
    pub interrupts: Ms,
    /// The tags of the effect that does the interrupting. An aura immune
    /// to one of them (Unshakable in cover, Force Barrier) stops it.
    pub interrupt_tags: Vec<i64>,
    /// The interrupt does nothing to a target that carries an aura with
    /// one of these tags (its record's `NotHasEffect` gate on the target).
    pub interrupt_unless: Vec<i64>,
    /// Stuns the target for this many ms when it lands (0: no stun). A
    /// stunned unit cannot act or move, and its cast breaks.
    pub stun: Ms,
    /// Slows the target to this percentage of its speed for this many ms.
    pub slow: Option<(u32, Ms)>,
    /// A guard it puts on its user when used (a defensive cooldown such as
    /// Saber Ward or Reactive Shield).
    pub guard: Option<Guard>,
    /// The user leaps to its target when it lands (Force Leap).
    pub leap: bool,
    /// It pulls its target to just short of the user when it lands
    /// (Harpoon).
    pub pull: bool,
    /// Each landing (each tick of a channel) restores this much of the
    /// user's maximum health, per mille (Introspection: 70). Such a rest
    /// cannot start while an enemy is fighting the user.
    pub regen: i32,
    /// Further strikes after the first, on the same target, each rolled on
    /// its own (Slash's weapon follow-up): per hit, as `damage` is.
    pub follow_ups: Vec<Centi>,
    /// Buffs and debuffs it leaves when it lands, from its effect records
    /// (`aura`): on its user, or on its target when the strike lands.
    pub auras: Vec<aura::AuraUse>,
    /// Its tags (its effect records' `SetTags`, each a tag's hash): what a
    /// talent's change or a proc's trigger names it by.
    pub tags: Vec<i64>,
    /// What it does at once besides striking (its records' actions that
    /// do not last: a cleanse, a cooldown finished, a charge, resource),
    /// each with whom it goes to: `Wearer` its target, `Source` its user.
    pub deeds: Vec<(aura::Whom, aura::Deed)>,
    /// Charges it holds, when more than one (Scamper's two, Force
    /// Clarity's four): the charges it starts with, the most it holds, and
    /// how long one takes to come back (0: only effects give them).
    pub charges: Option<(u32, u32, Ms)>,
    /// Its strike flies to the target (`effAction_InvokeProjectile`): it
    /// lands when the bolt arrives.
    pub travel: Option<Travel>,
    /// Total duration of a `PersistentGround` zone in milliseconds (`0` when none).
    pub ground_duration_ms: Ms,
    /// Tick interval of a `PersistentGround` zone in milliseconds (`0` uses default).
    pub ground_interval_ms: Ms,
    /// The record's flags that say when it may be used and what it ignores
    /// (`ablIgnoreAlacrity`, `ablUseableWhileStunned` and the rest).
    pub flags: AbilityFlags,
    /// The cooldown timers it shares with other abilities
    /// (`ablCooldownTimerSpecs`, without its own id). Using it starts each
    /// of them, and it is not ready while any of them runs. Empty for
    /// almost every ability.
    pub shared_timers: Vec<u64>,
    /// How wide an arc in front of its user its target must stand in, in
    /// degrees (`ablTargetArc`). 0 and 360 mean any direction.
    pub target_arc_deg: u16,
    /// How far that arc is turned from its user's facing, in degrees
    /// (`ablTargetArcOffset`).
    pub target_arc_offset_deg: i16,
    /// The radius of the circle shown while it is aimed at the ground, in
    /// centimetres (`ablGroundTargetReticuleRadius`; 0: none).
    pub ground_reticule_cm: i32,
    /// What it does to its target's threat table directly
    /// (`effAction_ModifyThreat`), such as a threat drop.
    pub threat_change: Option<ThreatChange>,
    /// How its first strike's damage is worked out when it lands, from the
    /// attacker's bonus damage at that moment. `None` keeps `damage` as it
    /// is. `damage` stays the formula's middle value, for the bar and the
    /// rotation.
    pub formula: Option<DamageFormula>,
    /// The same for each of `follow_ups`, in the same order. Empty when
    /// the follow-ups keep their fixed amounts.
    pub follow_up_formulas: Vec<DamageFormula>,
    /// Its off-hand strikes, for a dual-wielder: each lands after the
    /// main hand's strikes, rolls to hit [`OFF_HAND_ACCURACY_CUT`] lower,
    /// and adds no bonus damage.
    pub off_hand: Vec<DamageFormula>,
    /// The fewest and the most blows its swing lands, when that number
    /// changes from use to use. The first strike and the first follow-ups are
    /// the blows, and there are as many of them as the most blows. The number
    /// is rolled each time the ability lands, and the blows that land share
    /// the damage of them all. `None` always lands every blow.
    pub blows: Option<(u32, u32)>,
}

/// How much lower an off-hand strike's accuracy is, per mille. The game's
/// dual-wield weapon kinds (lightsabers, pistols, vibroblades) carry -0.22
/// in their weapon stats (`cbtWeaponPrototype`, stat 126).
pub const OFF_HAND_ACCURACY_CUT: i32 = 220;
/// The share of the off-hand weapon's damage an off-hand strike loses. The
/// same weapon kinds carry -0.75 (stat 127, "Dual Wield Damage Penalty").
pub const OFF_HAND_DAMAGE_CUT: f32 = 0.75;

/// An ability's damage formula, kept whole so each hit works it out anew
/// (`resolve::ability_damage`): coefficient × bonus damage + standard-health
/// share × standard health + (1 + amount modifier) × weapon damage. Each hit
/// rolls its own point inside the share's and the weapon's ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageFormula {
    pub coefficient: f32,
    /// The standard-health share, minimum and maximum.
    pub share: (f32, f32),
    pub amount_modifier: f32,
    /// The standard health of the level the ability is read at.
    pub standard_health: f32,
    /// The weapon's damage range (0 and 0 for no weapon).
    pub weapon: (f32, f32),
    /// A percentage applied last (100: none), such as the practice
    /// settings' scale on enemy damage.
    pub percent: i64,
}

impl DamageFormula {
    /// The amount for an attacker with `bonus_damage` (hundredths), at
    /// `roll` (0 to 1000) inside the ranges.
    pub fn amount(&self, bonus_damage: Centi, roll: i32) -> Centi {
        let raw = resolve::ability_damage(
            self.coefficient,
            self.share.0,
            self.share.1,
            self.amount_modifier,
            bonus_damage as f32 / 100.0,
            self.standard_health,
            self.weapon.0,
            self.weapon.1,
            roll,
        );
        raw * self.percent / 100
    }

    /// The middle of its range for an attacker with no bonus damage.
    pub fn middle(&self) -> Centi {
        (self.amount(0, 0) + self.amount(0, 1000)) / 2
    }
}

/// An ability record's yes-or-no rules (`abl*` booleans). All are off by
/// default, as for a record that does not set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AbilityFlags {
    /// Alacrity does not shorten its cast, channel, global cooldown or
    /// cooldown (`ablIgnoreAlacrity`).
    pub ignore_alacrity: bool,
    /// Its cast or channel goes on while its user moves
    /// (`ablCanCastWhileMoving`).
    pub cast_while_moving: bool,
    /// Its user must stand on the ground (`ablRequiresGroundedCaster`).
    pub requires_grounded: bool,
    /// It can be used while its user is stunned (`ablUseableWhileStunned`).
    pub useable_while_stunned: bool,
    /// It can be used while its user is silenced
    /// (`ablUseableWhileSilenced`).
    pub useable_while_silenced: bool,
    /// Using it ends its user's stealth (`ablBreaksStealth`).
    pub breaks_stealth: bool,
    /// Its target must be in its user's line of sight
    /// (`ablIsLineOfSightChecked`).
    pub requires_line_of_sight: bool,
    /// Damage its user takes pushes its cast back
    /// (`ablUsesSpellPushback`).
    pub uses_pushback: bool,
    /// Abilities with the same group are toggles, and only one of them is
    /// on for a user at a time (`ablModalGroup`).
    pub modal_group: Option<i64>,
    /// One of its effects ignores cover (`effIgnoresCover`): a target in
    /// cover gets no cover defense against it and can be leapt to or
    /// pulled.
    pub ignores_cover: bool,
    /// Requires the caster to be in cover (`COND_IS_IN_COVER`).
    pub requires_cover: bool,
    /// Requires the caster not to be in cover (`COND_IS_NOT_IN_COVER`).
    pub requires_not_in_cover: bool,
}

/// Maximum search radius for rolling into a nearby natural cover point
/// (15 m, `[inferred]`).
pub const COVER_ROLL_RANGE_CM: i32 = 1_500;
/// Minimum roll-to-cover travel time in ms (`[inferred]`).
pub const COVER_ROLL_MIN_MS: Ms = 250;
/// Maximum roll-to-cover travel time in ms (`[inferred]`).
pub const COVER_ROLL_MAX_MS: Ms = 750;
/// Roll-to-cover movement speed in cm/s (20 m/s, `[inferred]`).
pub const COVER_ROLL_SPEED_CM_S: i64 = 2_000;
/// How far above the ground the way to a cover point must be clear, in cm
/// (`[inferred]`).
pub const COVER_PATH_HEIGHT_CM: i32 = 50;
/// How long after taking cover a unit can take cover again, in ms. It is the
/// cooldown in the game's own cover ability.
pub const COVER_COOLDOWN_MS: Ms = 1_000;
/// The side of one square of the cover points' grid, in cm.
const COVER_CELL_CM: i32 = 1_000;

/// The place along `pt`'s edge nearest to `from`. The edge runs across the
/// point's facing and reaches `half_length_cm` to each side of its position.
pub fn cover_place(pt: &CoverPoint, from: [i32; 3]) -> [i32; 3] {
    let (fx, fy) = action::facing_vec_1000(pt.facing_deg);
    let (ex, ey) = (fy, -fx);
    let dx = i64::from(from[0]) - i64::from(pt.position[0]);
    let dy = i64::from(from[1]) - i64::from(pt.position[1]);
    let half = i64::from(pt.half_length_cm.max(0));
    let along = ((dx * ex + dy * ey) / 1_000).clamp(-half, half);
    [
        pt.position[0] + (ex * along / 1_000) as i32,
        pt.position[1] + (ey * along / 1_000) as i32,
        pt.position[2],
    ]
}

/// Which cover points stand in each square of the ground plane, so a search
/// near one place does not read the whole area's.
#[derive(Debug, Clone, Default)]
struct CoverGrid {
    cells: std::collections::HashMap<(i32, i32), Vec<u32>>,
    /// How many points it was built from.
    len: usize,
}

impl CoverGrid {
    fn new(points: &[CoverPoint]) -> Self {
        let mut cells: std::collections::HashMap<(i32, i32), Vec<u32>> = Default::default();
        for (i, pt) in points.iter().enumerate() {
            let cell = (
                pt.position[0].div_euclid(COVER_CELL_CM),
                pt.position[1].div_euclid(COVER_CELL_CM),
            );
            cells.entry(cell).or_default().push(i as u32);
        }
        CoverGrid {
            cells,
            len: points.len(),
        }
    }
}

/// A direct change to a threat table (`effAction_ModifyThreat`): a flat
/// amount (`AmountMin` and `AmountMax`) and a share of the current threat
/// (`AmountPercent`, per mille). Cloaking Screen's share is -990, a drop of
/// 99% of its user's threat. Countermeasures' share is -250.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ThreatChange {
    pub flat: Centi,
    pub share: i32,
}

/// How a projectile reaches its target: in a fixed time
/// (`TimedProjectile`, `TravelTime`), or at a speed (`TravelSpeed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travel {
    pub ms: Ms,
    /// Centimetres a second; 0 with a fixed time.
    pub cm_per_s: i64,
}

impl Travel {
    /// How long it flies over `cm`.
    pub fn flight(&self, cm: i64) -> Ms {
        if self.cm_per_s > 0 {
            (cm.max(0) * 1_000 / self.cm_per_s) as Ms
        } else {
            self.ms
        }
    }
}

/// What a strike in flight remembers of the unit that made it. The strike
/// uses it when that unit is no longer in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shooter {
    pub position: [i32; 3],
    pub facing_deg: i32,
    pub hostile: bool,
    pub alignment: Alignment,
    pub faction_id: Option<i64>,
    pub level: u8,
    pub toughness: u8,
    pub max_hp: Centi,
    pub stats: Stats,
    pub body_radius: i32,
    pub party: u32,
    pub master: Option<EntityId>,
    /// Whether an enemy's brain ran it. A player has none.
    pub has_brain: bool,
    /// Who had taunted it, and until when.
    pub taunted_by: Option<(EntityId, Ms)>,
    /// Its own damage for the ability, where it had one
    /// ([`Unit::own_damage`]).
    pub own_damage: Option<Centi>,
}

impl Shooter {
    fn of(u: &Unit, ability: AbilityId) -> Self {
        Shooter {
            position: u.position,
            facing_deg: u.facing_deg,
            hostile: u.hostile,
            alignment: u.alignment,
            faction_id: u.faction_id,
            level: u.level,
            toughness: u.toughness,
            max_hp: u.max_hp,
            stats: u.stats,
            body_radius: u.body_radius,
            party: u.party,
            master: u.master,
            has_brain: u.brain.is_some(),
            taunted_by: u
                .taunted_by
                .or_else(|| u.brain.as_ref().and_then(|b| b.forced)),
            own_damage: u
                .own_damage
                .iter()
                .find(|(id, _)| *id == ability)
                .map(|(_, amount)| *amount),
        }
    }

    /// A dead unit with these numbers, which stands in for the shooter while
    /// its strike lands.
    fn stand_in(&self, id: EntityId, ability: AbilityId) -> Unit {
        let mut u = Unit::new(id, self.max_hp, self.position, self.hostile);
        u.hp = 0;
        u.facing_deg = self.facing_deg;
        u.alignment = self.alignment;
        u.faction_id = self.faction_id;
        u.level = self.level;
        u.set_rank(self.toughness);
        u.stats = self.stats;
        u.body_radius = self.body_radius;
        u.party = self.party;
        u.master = self.master;
        u.taunted_by = self.taunted_by;
        if self.has_brain {
            u.brain = Some(ai::Brain::new(self.position, vec![], 0));
        }
        u.own_damage
            .extend(self.own_damage.map(|amount| (ability, amount)));
        u
    }
}

/// A strike on its way (`AbilityDef::travel`): it lands at `at`, whatever
/// becomes of the unit that made it.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    pub at: Ms,
    pub by: EntityId,
    pub ability: AbilityId,
    pub target: EntityId,
    /// How its user was aiming when the attack was made.
    pub shot: ShotAim,
    /// Where it was launched: its user's eyes at that moment.
    pub from: [i32; 3],
    /// Whether the line from `from` to the target was clear at the launch. A
    /// wall that is in the way later stops only such a strike.
    pub clear: bool,
    /// The unit that made it, as it was at the launch.
    pub shooter: Shooter,
}

/// How many blows a swing lands this time ([`AbilityDef::blows`]).
#[derive(Debug, Clone, Copy)]
struct RolledBlows {
    count: u32,
    /// The most it could have landed. Each blow's amount is worked out for
    /// this many.
    most: u32,
}

/// Whether follow-up `i` is one of the blows that land this time. The first
/// strike is the first blow, so follow-up 0 is the second. A follow-up past
/// the most blows is no blow of the swing and always lands.
fn follow_up_lands(i: usize, rolled: Option<RolledBlows>) -> bool {
    rolled.is_none_or(|r| i + 1 >= r.most as usize || i + 1 < r.count as usize)
}

impl RolledBlows {
    /// One blow's amount now: the blows that land share the damage of the
    /// most blows (inferred).
    fn share(self, amount: Centi) -> Centi {
        amount * i64::from(self.most) / i64::from(self.count.max(1))
    }
}

/// How long a leap takes, in ms. This is our choice ([verify]).
pub const LEAP_MS: Ms = 500;
/// How far short of its target a leap stops, in cm.
pub const LEAP_STOP_CM: i32 = 150;

/// A leap under way: from where, to where, and when it started and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leap {
    pub from: [i32; 3],
    pub to: [i32; 3],
    pub start: Ms,
    pub end: Ms,
}

impl Leap {
    /// Where the leaper is at `now`: a straight line, eased in and out.
    pub fn at(&self, now: Ms) -> [i32; 3] {
        let span = self.end.saturating_sub(self.start).max(1) as f32;
        let t = (now.saturating_sub(self.start) as f32 / span).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        std::array::from_fn(|i| {
            self.from[i] + ((self.to[i] - self.from[i]) as f32 * t).round() as i32
        })
    }
}

/// A defensive buff on its user: more defence and less damage taken, for a
/// time. All three numbers are per mille.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Guard {
    pub ms: Ms,
    /// Added to the chance to avoid a weapon attack.
    pub defence: i32,
    /// Weapon damage taken is cut by this much.
    pub weapon_cut: i32,
    /// Force and tech damage taken is cut by this much.
    pub force_cut: i32,
}

impl Guard {
    /// The aura it puts on its user: its defence against weapon attacks and
    /// its cuts to weapon and to Force and tech damage taken.
    pub fn aura(&self, id: AbilityId) -> aura::AuraDef {
        use aura::Stat;
        let mut a = aura::AuraDef::new(id, self.ms);
        a.positive = true;
        for kind in [Attack::Melee, Attack::Ranged] {
            if self.defence != 0 {
                a.stats.push((Stat::Defence(kind), self.defence));
            }
            if self.weapon_cut != 0 {
                a.stats
                    .push((Stat::KindDamageTaken(kind), -self.weapon_cut));
            }
        }
        if self.force_cut != 0 {
            for kind in [Attack::Force, Attack::Tech] {
                a.stats.push((Stat::KindDamageTaken(kind), -self.force_cut));
            }
        }
        a
    }
}

/// `aoe` with `add` centimetres added to its radius (a sphere's or ground
/// circle's radius, or a cone's reach).
fn add_aoe_radius(aoe: AoE, add: i32) -> AoE {
    match aoe {
        AoE::Sphere {
            radius_cm,
            max_targets,
        } => AoE::Sphere {
            radius_cm: (radius_cm + add).max(0),
            max_targets,
        },
        AoE::GroundCircle {
            radius_cm,
            max_targets,
        } => AoE::GroundCircle {
            radius_cm: (radius_cm + add).max(0),
            max_targets,
        },
        AoE::Cone {
            range_cm,
            half_arc_deg,
            max_targets,
        } => AoE::Cone {
            range_cm: (range_cm + add).max(0),
            half_arc_deg,
            max_targets,
        },
        AoE::None => AoE::None,
    }
}

impl AbilityDef {
    pub fn instant(id: AbilityId, damage: Centi, range: i32) -> Self {
        AbilityDef {
            id,
            cost: 0,
            cost_slot: CostSlot::None,
            stack_cost: None,
            stack_gain: None,
            builds: 0,
            cooldown: 0,
            on_gcd: true,
            activation: None,
            interruptible: false,
            damage,
            lifesteal: 0,
            heal: None,
            range,
            min_range: 0,
            target_rule: if range > 0 {
                TargetRule::Enemy
            } else {
                TargetRule::SelfOrNone
            },
            aoe: AoE::None,
            stealth: false,
            taunt: false,
            taunt_ms: 0,
            threat_multiplier: 100,
            periodic: None,
            debuff: None,
            defence: Defence::Blockable,
            attack: Attack::Melee,
            damage_type: DamageType::Kinetic,
            can_crit: true,
            interrupts: 0,
            interrupt_tags: vec![],
            interrupt_unless: vec![],
            stun: 0,
            slow: None,
            guard: None,
            leap: false,
            pull: false,
            regen: 0,
            follow_ups: vec![],
            auras: vec![],
            tags: vec![],
            deeds: vec![],
            charges: None,
            travel: None,
            ground_duration_ms: 0,
            ground_interval_ms: 0,
            flags: AbilityFlags::default(),
            shared_timers: vec![],
            target_arc_deg: 0,
            target_arc_offset_deg: 0,
            ground_reticule_cm: 0,
            threat_change: None,
            formula: None,
            follow_up_formulas: vec![],
            off_hand: vec![],
            blows: None,
        }
    }

    /// A defensive cooldown: a guard, or a buff on its user that strikes
    /// nothing (Saber Ward, Enure). The one-button rotation leaves these to
    /// the player.
    pub fn defensive(&self) -> bool {
        self.guard.is_some()
            || (self.damage == 0
                && self.heal.is_none()
                && self.auras.iter().any(|u| u.on_self && u.aura.positive))
    }

    /// Whether the ability is aimed at a point on the ground.
    fn goes_on_the_ground(&self) -> bool {
        matches!(
            self.target_rule,
            TargetRule::GroundAoE | TargetRule::PersistentGround
        ) && matches!(self.aoe, AoE::GroundCircle { .. })
    }

    /// Whether the ability's area lies around the target it is used on, and
    /// not around its user or a point on the ground.
    fn lands_on_its_target(&self) -> bool {
        self.range > 0
            && matches!(self.aoe, AoE::Sphere { .. } | AoE::GroundCircle { .. })
            && !self.goes_on_the_ground()
    }

    /// An ability that heals instead of striking: no damage, and with no
    /// reach it heals the caster.
    pub fn healing(id: AbilityId, heal: Heal, range: i32) -> Self {
        let mut def = AbilityDef::instant(id, 0, range);
        def.heal = Some(heal);
        def
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub id: EntityId,
    pub hp: Centi,
    pub max_hp: Centi,
    pub resource: Pool,
    /// Secondary class stacks, one pool per [`StackKind::ALL`].
    pub stacks: [StackPool; 4],
    pub caster: Caster,
    pub position: [i32; 3],
    /// How far its body reaches from its centre, in cm. Ranges are measured
    /// from the edge of the larger of two bodies ([`Unit::reaches`]). It is
    /// the radius of its body spec times its scale.
    pub body_radius: i32,
    /// Alacrity as a pace in percent (100 = none).
    pub pace: u32,
    pub gcd_until: Ms,
    pub hostile: bool,
    pub faction_id: Option<i64>,
    pub alignment: Alignment,
    pub engaged_by_player: bool,
    pub quest_protected: bool,
    pub target: Option<EntityId>,
    /// Centimetres a tick at full speed (18 is 7.2 m/s).
    pub speed: i32,
    pub blocking: bool,
    pub staggered_until: Ms,
    pub stagger_immune_until: Ms,
    /// Bosses: block cuts their damage but never staggers them, and a stun
    /// does not hold them either.
    pub staggerable: bool,
    /// Knockbacks do not throw the unit. Other crowd control still holds it.
    pub knockback_immune: bool,
    /// The ability the unit uses on itself when its fight ends in peace.
    pub combat_end_ability: Option<AbilityId>,
    /// A stun holds the unit still and silent until this time.
    pub stunned_until: Ms,
    /// The unit is in the air: jumping, falling or leaping. The viewer sets
    /// it for the player each step, from the player's movement.
    pub airborne: bool,
    /// Its level, for stealth detection. 0 means unknown, and counts as
    /// the same level as anyone.
    pub level: u8,
    /// What taking cover puts on it, from the game's cover effect as its
    /// talents and abilities switch it on (`swtor_world::auras::cover_aura`).
    /// It adds ranged defense only for a unit with Hold Position. With
    /// `None`, cover stops cast pushback and adds no defense to a player.
    pub cover_aura: Option<aura::AuraDef>,
    /// What an enemy's passive abilities keep on it while it fights. They go
    /// on when it is first struck or enters combat ([`World::rouse`]), so a
    /// crowd standing about carries none.
    pub passives: std::sync::Arc<[aura::AuraDef]>,
    /// Which of [`Unit::passives`] have gone on, a bit each.
    pub passives_on: u64,
    /// A knockdown holds the unit prone until this time.
    pub knocked_down_until: Ms,
    /// A leap under way. The unit does not move by itself until it lands.
    pub leaping: Option<Leap>,
    /// How an enemy decides what to do (`ai`); `None` for players.
    pub brain: Option<ai::Brain>,
    /// How a summoned companion decides what to do (`companion_ai`).
    pub companion_brain: Option<ai::CompanionBrain>,
    /// Accuracy, defence, criticals, shields, armour (`resolve`).
    pub stats: Stats,
    /// Raw armor rating before damage-reduction conversion (0 if unknown, in
    /// which case `Stat::Armour` modifiers fall back to scaling `stats.armour`).
    pub armour_rating: i64,
    /// When true, the unit cannot lose health or die from incoming hits.
    pub god_mode: bool,
    /// Facing yaw in integer degrees (`0..360`) for directional quadrant checks.
    pub facing_deg: i32,
    /// True while stealthed (reduces aggro radius; breaks on offensive action or damage).
    pub stealthed: bool,
    /// True while in cover. Leaps and pulls cannot reach the unit, and a unit
    /// that is not a player has +20% ranged defense.
    pub in_cover: bool,
    /// Index into `World::cover_points` when snapped to a natural cover node
    /// (`None` for portable crouch cover or when out of cover).
    pub cover_point: Option<usize>,
    /// Protected frontal facing direction in degrees (`0..360`) when in
    /// natural cover (`None` for omnidirectional portable cover).
    pub cover_facing_deg: Option<i32>,
    /// True while the unit fights with two weapons (`IsDualWielding`).
    pub dual_wielding: bool,
    /// The melee weapon the unit can turn attacks aside with, which picks
    /// whether a defended attack shows as a parry, a deflection or a dodge.
    pub blade: Blade,
    /// Position when the current cast or channel began, for `CHANNEL_MOVE_TOLERANCE_CM`.
    pub cast_origin: Option<[i32; 3]>,
    /// The ground point an aimed cast or channel started at.
    pub cast_ground: Option<[i32; 3]>,
    /// How the unit was aiming when its cast or channel started. It means
    /// nothing while the unit casts nothing.
    pub cast_shot: ShotAim,
    /// How far damage has pushed the active cast back, in ms (at most
    /// [`CAST_PUSHBACK_LIMIT_MS`]).
    pub cast_pushed_ms: Ms,
    /// Whether an enemy is fighting the unit, as of the last step.
    pub in_combat: bool,
    /// When the unit last left combat, for out-of-combat recovery.
    pub left_combat_at: Ms,
    /// What its resource loses each second out of combat, in hundredths:
    /// Focus and Rage drain away (`tuning::OUT_OF_COMBAT_FOCUS_DRAIN`);
    /// 0 for a pool that refills by itself.
    pub out_of_combat_drain: Centi,
    /// The unit's own damage for abilities that units of other levels and
    /// ranks share: one record (the generic NPC melee attack) is registered
    /// once in `World::abilities`, but a weak level-3 raider and a level-75
    /// champion strike it for their own amounts. Empty: the registered
    /// damage.
    pub own_damage: Vec<(AbilityId, Centi)>,
    /// Resolve (`aura::resolve_bar`): crowd control fills it, a full bar
    /// makes the unit immune until this time.
    pub resolve: i32,
    pub resolve_immune_until: Ms,
    /// When a full bar's grace ends and its white bar starts draining.
    pub resolve_grace_until: Ms,
    /// Fraction of a Resolve point carried between ticks, in thousandths.
    pub resolve_carry: i32,
    /// Its rank (`cbtToughness_*`): 2 weak, 3 standard, 4 strong, 5 elite,
    /// 6 and 9-11 bosses, 7 player, 8 companion. Effects gate on it
    /// (`IfToughness`).
    pub toughness: u8,
    /// Its group (0: none); units sharing one are each other's party
    /// (`PartyMembers`, `RaidMembers`).
    pub party: u32,
    /// Its companion out, if any (`effTargetOverride_Companion`).
    pub companion: Option<EntityId>,
    /// The player it is the companion of (`effTargetOverride_Master`).
    pub master: Option<EntityId>,
    /// Charges held by its abilities that hold more than one
    /// (`AbilityDef::charges`): the ability's index, the charges, and when
    /// the next comes back (0: not recharging).
    pub charges: Vec<(u32, u32, Ms)>,
    /// Active taunt on this unit (applies to both AI and PvP players):
    /// `(taunter, until)`.
    pub taunted_by: Option<(EntityId, Ms)>,
    /// True while an AI unit is evading back to its anchor after leashing:
    /// immune to damage, debuffs, and threat.
    pub evading: bool,
    /// When the shared 90-second Medpac cooldown expires.
    pub medpac_cooldown_until: Ms,
    /// Whether a Medpac has been used during the current combat encounter
    /// (once-per-fight lockout).
    pub medpac_used_in_combat: bool,
    /// When the shared 180-second Adrenal cooldown expires.
    pub adrenal_cooldown_until: Ms,
    /// Whether an Adrenal has been used during the current combat encounter
    /// (once-per-fight lockout).
    pub adrenal_used_in_combat: bool,
    /// True when at least one aura in `World::auras` targets this unit.
    /// Updated in `apply_aura`, `expire_auras`, and `scrub_unit_combat_state`
    /// so aura queries skip linear scans for unaffected units.
    pub has_active_auras: bool,
    /// The unit's basic attack reaches past [`MELEE_REACH`]. The client sets
    /// it when the basic attack changes. Such a unit can aim but not block.
    pub ranged_style: bool,
    /// The unit may roll to natural cover points (Snipers and Gunslingers).
    /// The client sets it. Any unit can still crouch where it stands.
    pub can_take_cover: bool,
    /// When the unit can take cover again ([`COVER_COOLDOWN_MS`]).
    pub cover_ready_at: Ms,
    // --- State of the extra combat rules (`Rules`) -------------------------
    /// Focus or Rage borrowed for blocked hits, in hundredths, at most
    /// [`BLOCK_DEBT_MAX`]. The next points the unit gains pay it back. A unit
    /// that owes any has none of the resource.
    pub resource_debt: Centi,
    /// The direction of the unit's latest attack, times 1000, if that attack
    /// has no target ([`World::free_shot`]).
    pub(crate) free_shot: Option<[i32; 3]>,
    /// True while the unit aims its ranged weapon.
    pub aiming: bool,
    /// Whose head or weak point the player's crosshair is on.
    pub head_aim: Option<EntityId>,
    /// When a blocked hit can cost or build something again (250 ms apart).
    pub block_cost_cd_until: Ms,
    /// When the latest Perfect Block window opened. A block that begins less
    /// than [`action::PERFECT_BLOCK_PAUSE_MS`] later opens none.
    pub block_started_at: Ms,
    /// Active timed Roll Dodge state (`None` when not rolling).
    pub dodge: Option<DodgeState>,
    /// Dodge invulnerability frames end timestamp.
    pub dodge_iframes_until: Ms,
    /// Roll Dodge slow immunity end timestamp.
    pub slow_immune_until: Ms,
    /// Roll Dodge cooldown expiry timestamp.
    pub dodge_cd_until: Ms,
    /// Bash cooldown expiry timestamp.
    pub bash_cd_until: Ms,
    /// Break Free cooldown expiry timestamp.
    pub break_free_cd_until: Ms,
    /// True while Combat Action Sprint is active.
    pub action_sprinting: bool,
    /// When the latest combat sprint began.
    pub(crate) sprint_started_at: Ms,
    /// When the unit has rested enough to sprint again.
    pub sprint_ready_at: Ms,
    /// Independent Light Attack cooldown expiry timestamp (off GCD).
    pub light_attack_cd_until: Ms,
    /// Light Attack follow-through recovery window (cancellable by GCD abilities).
    pub light_recovery_until: Ms,
    /// Timestamp when a Heavy Attack charge started (`None` when not charging).
    pub heavy_charge_started_at: Option<Ms>,
    /// The attack whose later swings wait to be asked for
    /// (`Intent::NextSwing`) instead of landing with the first. The shots of a
    /// ranged attack wait in the same way (`Intent::NextShot`). `None` lands
    /// everything at once, as in SWTOR.
    pub one_swing_at_a_time: Option<AbilityId>,
    /// Off-Balance debuff expiry timestamp (5000ms duration).
    pub off_balance_until: Ms,
    /// Off-Balance immunity expiry timestamp (15000ms window after Off-Balance).
    pub off_balance_immune_until: Ms,
    /// Its way around what stands between it and where it is walking.
    pub route: route::Route,
}

impl Unit {
    pub fn new(id: EntityId, max_hp: Centi, position: [i32; 3], hostile: bool) -> Self {
        Unit {
            id,
            hp: max_hp,
            max_hp,
            position,
            body_radius: DEFAULT_BODY_RADIUS_CM,
            hostile,
            faction_id: None,
            alignment: if hostile {
                Alignment::Mob
            } else {
                Alignment::Player
            },
            engaged_by_player: false,
            quest_protected: false,
            target: None,
            speed: 18,
            blocking: false,
            staggered_until: 0,
            stagger_immune_until: 0,
            staggerable: true,
            knockback_immune: false,
            combat_end_ability: None,
            stunned_until: 0,
            airborne: false,
            level: 0,
            cover_aura: None,
            passives: std::sync::Arc::from([]),
            passives_on: 0,
            knocked_down_until: 0,
            leaping: None,
            brain: None,
            companion_brain: None,
            stats: if hostile {
                Stats::STANDARD_ENEMY
            } else {
                Stats::PLAYER
            },
            armour_rating: 0,
            pace: 100,
            gcd_until: 0,
            resource: Pool::new(0, 10_000, 0, 0),
            stacks: [
                StackPool::new(StackKind::Centering.max()),
                StackPool::new(StackKind::UpperHand.max()),
                StackPool::new(StackKind::Supercharge.max()),
                StackPool::new(StackKind::EnergyLode.max()),
            ],
            caster: Caster::new(id.0),
            god_mode: false,
            facing_deg: 0,
            stealthed: false,
            in_cover: false,
            cover_point: None,
            cover_facing_deg: None,
            dual_wielding: false,
            blade: Blade::None,
            cast_origin: None,
            cast_ground: None,
            cast_shot: ShotAim::default(),
            cast_pushed_ms: 0,
            in_combat: false,
            left_combat_at: 0,
            out_of_combat_drain: 0,
            own_damage: vec![],
            resolve: 0,
            resolve_immune_until: 0,
            resolve_grace_until: 0,
            resolve_carry: 0,
            toughness: if hostile { 3 } else { 7 },
            party: 0,
            companion: None,
            master: None,
            charges: vec![],
            taunted_by: None,
            evading: false,
            medpac_cooldown_until: 0,
            medpac_used_in_combat: false,
            adrenal_cooldown_until: 0,
            adrenal_used_in_combat: false,
            has_active_auras: false,
            ranged_style: false,
            can_take_cover: false,
            cover_ready_at: 0,
            resource_debt: 0,
            free_shot: None,
            aiming: false,
            head_aim: None,
            block_cost_cd_until: 0,
            block_started_at: 0,
            dodge: None,
            dodge_iframes_until: 0,
            slow_immune_until: 0,
            dodge_cd_until: 0,
            bash_cd_until: 0,
            break_free_cd_until: 0,
            action_sprinting: false,
            sprint_started_at: 0,
            sprint_ready_at: 0,
            light_attack_cd_until: 0,
            light_recovery_until: 0,
            heavy_charge_started_at: None,
            one_swing_at_a_time: None,
            off_balance_until: 0,
            off_balance_immune_until: 0,
            route: route::Route::default(),
        }
    }
    /// The damage the unit strikes `def` for: its own amount where it has
    /// one, else the ability's registered damage.
    pub fn damage_of(&self, def: &AbilityDef) -> Centi {
        self.own_damage
            .iter()
            .find(|(id, _)| *id == def.id)
            .map_or(def.damage, |(_, amount)| *amount)
    }
    pub fn alive(&self) -> bool {
        self.hp > 0
    }
    /// Whether a stagger, a stun or a knockdown holds the unit at `now`: it
    /// cannot act or move.
    pub fn staggered(&self, now: Ms) -> bool {
        now < self.staggered_until || now < self.stunned_until || now < self.knocked_down_until
    }

    /// Sets the unit's rank (`cbtToughness_*`). Champions and Bosses (`6`
    /// and up) carry Boss Immunity: stuns, mezzes, knockbacks, pulls and
    /// staggers do not hold them. Values 7 and 8 are the game's player and
    /// companion toughness, which an enemy with them counts as standard
    /// (as `swtor_world::arsenal::rank_of_toughness` does), so they do not.
    pub fn set_rank(&mut self, toughness: u8) {
        self.toughness = toughness;
        if toughness >= 6 && !matches!(toughness, 7 | 8) {
            self.staggerable = false;
        }
    }

    /// Whether `other` is on the other side.
    pub fn opposes(&self, other: &Unit) -> bool {
        self.alignment.opposes(other.alignment)
    }

    /// How much of the distance between the centres of the two units their
    /// bodies take up, in cm. SWTOR counts only the larger body's radius.
    pub fn body_with(&self, other: &Unit) -> i32 {
        self.body_radius.max(other.body_radius).max(0)
    }

    /// The distance to `other` that ranges are measured with, in cm: the
    /// distance between the centres less the larger body's radius, and never
    /// below 0.
    pub fn gap_cm(&self, other: &Unit) -> i32 {
        (isqrt(dist2(self.position, other.position)) as i32 - self.body_with(other)).max(0)
    }

    /// The same distance to a point on the ground, in cm. Only this unit's
    /// own body counts.
    pub fn gap_to_point_cm(&self, point: [i32; 3]) -> i32 {
        (isqrt(dist2(self.position, point)) as i32 - self.body_radius.max(0)).max(0)
    }

    /// Whether `other` is within a range of `range` cm.
    pub fn reaches(&self, other: &Unit, range: i32) -> bool {
        within(
            dist2(self.position, other.position),
            range.saturating_add(self.body_with(other)),
        )
    }

    /// Whether the ground at `point` is within a range of `range` cm.
    pub fn reaches_point(&self, point: [i32; 3], range: i32) -> bool {
        within(
            dist2(self.position, point),
            range.saturating_add(self.body_radius.max(0)),
        )
    }

    /// Whether `other` is nearer than a minimum range of `min_range` cm. A
    /// minimum of 0 is none.
    pub fn too_close(&self, other: &Unit, min_range: i32) -> bool {
        min_range > 0
            && dist2(self.position, other.position)
                < i64::from(min_range.saturating_add(self.body_with(other))).pow(2)
    }

    /// Whether the ground at `point` is nearer than a minimum range of
    /// `min_range` cm.
    pub fn too_close_to_point(&self, point: [i32; 3], min_range: i32) -> bool {
        min_range > 0
            && dist2(self.position, point)
                < i64::from(min_range.saturating_add(self.body_radius.max(0))).pow(2)
    }

    /// Where the unit sees from: its eyes, which are lower in cover. Its
    /// ranged attacks are measured from here too.
    pub fn eye_point(&self) -> [i32; 3] {
        let height = match (self.in_cover, self.cover_facing_deg) {
            (false, _) => SIGHT_EYE_HEIGHT_CM,
            (true, Some(_)) => COVER_EYE_HEIGHT_CM,
            (true, None) => CROUCH_EYE_HEIGHT_CM,
        };
        raised(self.position, height)
    }

    /// The points at which the unit can be seen. It is in sight when the line
    /// to any one of them is clear. A standing unit has one, at its eyes. A
    /// unit in cover has a second, lower point a little behind it.
    pub fn sight_points(&self) -> [Option<[i32; 3]>; 2] {
        let low = self.in_cover.then(|| {
            let (height, facing) = match self.cover_facing_deg {
                Some(facing) => (COVER_LOW_POINT_CM, facing),
                None => (CROUCH_LOW_POINT_CM, self.facing_deg),
            };
            let (x, y) = action::facing_vec_1000(facing);
            let back = |v: i64| (v * i64::from(LOW_POINT_BACK_CM) / 1_000) as i32;
            [
                self.position[0] - back(x),
                self.position[1] - back(y),
                self.position[2] + height,
            ]
        });
        [Some(self.eye_point()), low]
    }
}

/// Why a use was refused: the HUD shows it, the rotation avoids it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Dead,
    UnknownAbility,
    Gcd,
    Busy,
    Cooling,
    Locked,
    NoTarget,
    OutOfRange,
    TooClose,
    TargetInCover,
    InvalidTarget,
    OutOfArc,
    NoLineOfSight,
    InCombat,
    Cost,
    /// It needs more secondary stacks than its user holds.
    Stacks,
    Staggered,
    Blocking,
    /// Its user is silenced, and the ability is not usable while silenced.
    Silenced,
    /// Its user is in the air, and the ability needs them on the ground.
    NotGrounded,
    /// A once-per-fight consumable (Medpac or Adrenal) has already been
    /// used in this combat encounter.
    CombatLockout,
}

/// The melee weapon a unit holds, for how it avoids an attack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Blade {
    /// No melee weapon: a gun, or bare hands.
    #[default]
    None,
    /// A melee weapon that is not a lightsaber (a vibroblade, an electrostaff).
    Melee,
    /// A lightsaber of any kind.
    Lightsaber,
}

/// How a weapon attack failed to land, as the combat result the client's
/// appearance scripts test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Avoided {
    /// The attacker's accuracy fell short (result 30).
    Miss,
    /// A melee weapon turned a melee attack aside (result 31).
    Parry,
    /// A lightsaber turned a ranged attack aside (result 53).
    Deflect,
    /// The target moved out of the way (result 62).
    Dodge,
}

impl Avoided {
    /// The combat result number (`effResult`) the appearance scripts test.
    pub fn eff_result(self) -> i64 {
        match self {
            Avoided::Miss => 30,
            Avoided::Parry => 31,
            Avoided::Deflect => 53,
            Avoided::Dodge => 62,
        }
    }

    /// How `blade` avoids an attack of kind `attack` that its defence
    /// turned aside. A melee weapon parries a melee attack, a lightsaber
    /// deflects a ranged one, and everything else is a dodge. The rule is
    /// the server emulator's (inferred, not confirmed against the game).
    pub fn by(blade: Blade, attack: Attack) -> Avoided {
        match (blade, attack) {
            (Blade::Melee | Blade::Lightsaber, Attack::Melee) => Avoided::Parry,
            (Blade::Lightsaber, Attack::Ranged) => Avoided::Deflect,
            _ => Avoided::Dodge,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Used {
        by: EntityId,
        ability: AbilityId,
        at: Ms,
    },
    Refused {
        by: EntityId,
        ability: AbilityId,
        why: Refusal,
    },
    /// The next swing of an attack whose swings land one at a time
    /// (`Unit::one_swing_at_a_time`). Its hits come after it.
    Swing {
        by: EntityId,
        ability: AbilityId,
    },
    /// The next shot of a ranged attack that fires one shot at a time
    /// (`Unit::one_swing_at_a_time`). Its hit comes after it. The first shot
    /// is number 0 and comes as [`Event::Used`], so `number` starts at 1.
    Shot {
        by: EntityId,
        ability: AbilityId,
        number: u32,
    },
    Hit {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        amount: Centi,
        critical: bool,
        shielded: bool,
        /// What absorbs on the target took before `amount` got through.
        absorbed: Centi,
        /// Whether an effect over time did it. Such a tick is no blow of an
        /// attack, so no shot belongs to it.
        periodic: bool,
    },
    /// Health restored: `amount` is what actually went back in, so an
    /// over-heal is trimmed at full health.
    Healed {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        amount: Centi,
        critical: bool,
    },
    /// An effect asks for a Hydra script's event (`ExecuteHydraHook`).
    Hook {
        by: EntityId,
        on: EntityId,
        /// The script's record id, when the effect names one.
        script: Option<u64>,
        event: String,
        /// The event may be `on`'s own script's.
        on_target: bool,
    },
    /// A weapon attack that did not land, and how the target avoided it.
    Defended {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        how: Avoided,
    },
    /// A Force or tech attack the target resisted.
    Resisted {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
    },
    CastBroken {
        by: EntityId,
        ability: AbilityId,
    },
    Died {
        who: EntityId,
    },
    /// Aimed at nothing in reach: it went off and hit nobody.
    Whiffed {
        by: EntityId,
        ability: AbilityId,
    },
    /// Landed on a blocker: `amount` is what got through, and `perfect` is
    /// true when the hit landed inside the Timed Perfect Block window.
    Blocked {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        amount: Centi,
        perfect: bool,
    },
    /// An attack avoided by a roll's invulnerability frames.
    Avoided {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        why: Avoided,
    },
    /// A blocker could neither pay nor borrow for a blocked hit, so the
    /// block broke and the hit landed in full.
    GuardBroken {
        who: EntityId,
        by: EntityId,
    },
    /// A well-timed block built Focus or Rage. `amount` is in hundredths, and
    /// counts what paid back borrowed points.
    BlockBuilt {
        who: EntityId,
        amount: Centi,
    },
    /// A unit rolled out of the way.
    Dodged {
        who: EntityId,
        dir: [i32; 2],
        duration_ms: Ms,
    },
    /// A unit bashed `on`.
    Bashed {
        by: EntityId,
        on: EntityId,
        interrupted: bool,
    },
    /// A unit used Break Free to escape crowd control and gain CC immunity.
    BrokeFree {
        who: EntityId,
        immune_until: Ms,
    },
    /// A unit became Off-Balance (vulnerable to a Fully Charged Heavy Attack).
    OffBalance {
        who: EntityId,
        by: EntityId,
        until: Ms,
    },
    /// A unit asked for a move that it has to wait for.
    ManeuverNotReady {
        who: EntityId,
        what: Maneuver,
    },
    /// A Medium or Fully Charged Heavy Attack impacted a target.
    HeavyImpact {
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        full: bool,
        off_balance_exploit: bool,
    },
    /// An attack made with the crosshair on `on`'s head landed, with the
    /// headshot's critical chance. It comes once for each time the attack
    /// lands, after its first hit.
    Headshot {
        by: EntityId,
        on: EntityId,
    },
    Staggered {
        who: EntityId,
        until: Ms,
    },
    Interrupted {
        who: EntityId,
        ability: AbilityId,
        by: EntityId,
    },
    /// A stun landed: `who` cannot act or move until `until`.
    Stunned {
        who: EntityId,
        by: EntityId,
        ability: AbilityId,
        until: Ms,
    },
    /// A silence landed: `who` cannot use abilities that are not usable
    /// while silenced until `until`, or until the silence is removed.
    Silenced {
        who: EntityId,
        by: EntityId,
        ability: AbilityId,
        until: Ms,
    },
    /// A knockdown landed: `who` is prone and cannot act or move until
    /// `until`.
    KnockedDown {
        who: EntityId,
        by: EntityId,
        ability: AbilityId,
        until: Ms,
    },
    /// A slow landed: `who` moves at `percent` of its speed until `until`.
    Slowed {
        who: EntityId,
        by: EntityId,
        ability: AbilityId,
        percent: u32,
        until: Ms,
    },
    /// A unit raised a guard (a defensive cooldown) on itself.
    Guarded {
        who: EntityId,
        ability: AbilityId,
        until: Ms,
    },
    /// A taunt forced `who` to focus on `by`.
    Taunted {
        who: EntityId,
        by: EntityId,
        ability: AbilityId,
    },
    /// An enemy stayed on `on` though `by` now has more threat on it:
    /// `by` is still short of 110% of `on`'s.
    ThreatHeld {
        who: EntityId,
        on: EntityId,
        by: EntityId,
        held_threat: i64,
        by_threat: i64,
    },
    /// An enemy turned from one foe to another: `to` passed 110% of
    /// `from`'s threat, or a taunt (`taunted`) made it.
    ThreatSwitch {
        who: EntityId,
        from: EntityId,
        to: EntityId,
        from_threat: i64,
        to_threat: i64,
        taunted: bool,
    },
    /// A unit entered or exited stealth.
    StealthChanged {
        who: EntityId,
        stealthed: bool,
    },
    /// A unit entered or exited cover.
    CoverChanged {
        who: EntityId,
        in_cover: bool,
    },
    /// An enemy became suspicious of a stealthed foe: it half noticed it
    /// and stops to watch it.
    Suspicious {
        who: EntityId,
        of: EntityId,
    },
    /// An enemy perceived a foe via proximity aggro.
    Perceived {
        who: EntityId,
        target: EntityId,
    },
    /// No enemy is fighting the unit any more.
    LeftCombat {
        who: EntityId,
    },
    /// An enemy gave up on a living target it may no longer chase (past
    /// its leash) and turns for home, with the health it had then.
    Leashed {
        who: EntityId,
        hp: Centi,
        max_hp: Centi,
    },
    /// An enemy that gave up is back at its post, healed to full: `hp` is
    /// what it had on arriving.
    ReturnedHome {
        who: EntityId,
        hp: Centi,
        max_hp: Centi,
    },
    /// A buff or debuff (`aura`) went on `who`, or was refreshed: its
    /// stacks now, and when it ends.
    AuraApplied {
        who: EntityId,
        by: EntityId,
        aura: AbilityId,
        stacks: u32,
        until: Ms,
    },
    /// A buff or debuff came off `who` (ran out, broke, used up).
    AuraRemoved {
        who: EntityId,
        aura: AbilityId,
    },
    /// `who`'s resolve bar filled: crowd control cannot hold it until
    /// `until`.
    ResolveFull {
        who: EntityId,
        until: Ms,
    },
    /// An enemy of the player started a telegraphed cast, channel, heavy
    /// wind-up, or AoE. The casts of the player and of allies never send it.
    Telegraph {
        by: EntityId,
        ability: AbilityId,
        kind: TelegraphKind,
        center: [i32; 3],
        radius_cm: i32,
        until: Ms,
    },
    /// A unit gained a level: stats were recalculated and HP/resource restored.
    LevelUp {
        who: EntityId,
        level: u8,
    },
}

#[derive(Debug, Clone, Default)]
struct WorldScratch {
    fired: Vec<CastEvent>,
    ended_buffs: Vec<combat::Buff>,
    periodics_due: Vec<PeriodicInstance>,
    ground_due: Vec<GroundZone>,
    flights_due: Vec<Flight>,
    combat_engaged: Vec<bool>,
    combat_left: Vec<EntityId>,
    combat_entered: Vec<EntityId>,
    heal_threat_targets: Vec<usize>,
    aoe_candidates: Vec<(i64, EntityId)>,
    aoe_targets: Vec<EntityId>,
    def_buf: Option<AbilityDef>,
    deflect_guards: Vec<(EntityId, aura::Redirect)>,
    reaction_auras: Vec<aura::Aura>,
    reaction_targets: Vec<EntityId>,
    aggro_grid: ai::AggroGrid,
    tier_candidates: Vec<(AbilityId, i64, u32)>,
}

/// Default non-lethal HP floor percentage for staged NPC-vs-NPC combat.
pub const DEFAULT_STAGED_FLOOR_PCT: u8 = 35;

/// Returns whether a hit from `attacker` onto `target` should be clamped to a
/// non-lethal HP floor because both units are non-player NPCs and `target` has
/// not been engaged by the player.
pub fn is_non_lethal_npc_hit(world: &World, attacker: &Unit, target: &Unit) -> bool {
    if target.engaged_by_player {
        return false;
    }
    if world.is_player_unit(attacker) || world.is_player_unit(target) {
        return false;
    }
    let attacker_non_lethal = attacker
        .faction_id
        .is_some_and(|fid| !world.factions.deals_real_damage(fid))
        || attacker
            .brain
            .as_ref()
            .and_then(|b| b.non_lethal_floor_pct)
            .is_some_and(|p| p > 0);
    let target_non_lethal = target
        .brain
        .as_ref()
        .and_then(|b| b.non_lethal_floor_pct)
        .is_some_and(|p| p > 0);
    attacker_non_lethal || target_non_lethal
}

#[derive(Debug, Clone, Default)]
pub struct World {
    pub rules: Rules,
    /// The player's damage settings.
    pub damage_scale: DamageScale,
    /// The area's line-of-sight test, when one is installed.
    pub sight: Option<SightHook>,
    /// The area's route finder, when one is installed.
    pub routes: Option<route::RouteHook>,
    /// Deterministic faction attitude, opposition, and defense matrix.
    pub factions: FactionMatrix,
    /// Every roll comes from here, in a fixed order: same seed and same
    /// intents, same world (`hash` includes it).
    pub rng: Rng,
    pub now: Ms,
    pub units: Vec<Unit>,
    pub abilities: Vec<AbilityDef>,
    pub buffs: Buffs,
    /// What happened in the last `step`.
    pub events: Vec<Event>,
    /// The player's quests and how far along each is (`hash` includes it).
    pub quests: quests::Log,
    /// Buffs and debuffs that are no ability of their own (a DoT's effect),
    /// numbered after the abilities for `swtor_prep::combat::Buffs`.
    effects: Vec<AbilityId>,
    /// Active periodic DoT/HoT instances ticked deterministically in `step`.
    pub periodics: Vec<PeriodicInstance>,
    /// Active persistent ground hazard/healing zones ticked in `step`.
    pub ground_zones: Vec<GroundZone>,
    /// Buffs and debuffs running (`aura`).
    pub auras: Vec<aura::Aura>,
    /// How deep auras' reactions are setting one another off now
    /// (`reaction::MAX_DEPTH`).
    react_depth: u8,
    /// Reactions resting after firing (`aura::Reaction::every`): the
    /// wearer, the aura, the reaction's place in it, and until when.
    pub proc_rests: Vec<(EntityId, AbilityId, u8, Ms)>,
    /// How many of `events` the last step reported; any after them came
    /// between steps.
    stepped: usize,
    /// Strikes in flight (`AbilityDef::travel`).
    pub flights: Vec<Flight>,
    /// Swings that wait to be asked for (`Unit::one_swing_at_a_time`), one
    /// entry for each target of the attack.
    waiting_swings: Vec<action::WaitingSwings>,
    /// The attacks whose weapon can still hurt those it passes through
    /// (`Rules::sweep`), one for each attacker.
    sweeps: Vec<action::Sweep>,
    /// Natural environment cover points in the current area. Fill it only
    /// through [`World::set_cover_points`], which also builds their grid.
    pub cover_points: Vec<CoverPoint>,
    cover_grid: CoverGrid,
    unit_index: std::collections::HashMap<EntityId, usize>,
    indexed_units_len: usize,
    indexed_units_ends: Option<(EntityId, EntityId)>,
    ability_index: std::collections::HashMap<AbilityId, usize>,
    indexed_abilities_len: usize,
    indexed_abilities_ends: Option<(AbilityId, AbilityId)>,
    scratch: WorldScratch,
}

/// `Buffs` numbers effects as u32: abilities by index, other effects from here.
const EFFECT_BASE: u32 = 1 << 31;

pub(crate) fn dist2(a: [i32; 3], b: [i32; 3]) -> i64 {
    (0..3)
        .map(|i| {
            let d = (a[i] - b[i]) as i64;
            d * d
        })
        .sum()
}

/// `swtor_prep::combat` numbers abilities as u32; ours are hashes. The
/// index into `World::abilities` is the bridge.
fn slot(w: &World, id: AbilityId) -> Option<u32> {
    w.ability_idx(id).map(|i| i as u32)
}

impl World {
    fn rebuild_unit_index(&mut self) {
        self.unit_index.clear();
        let len = self.units.len();
        if self.unit_index.capacity() < len {
            self.unit_index.reserve(len);
        }
        for (i, u) in self.units.iter().enumerate() {
            self.unit_index.entry(u.id).or_insert(i);
        }
        self.indexed_units_len = len;
        self.indexed_units_ends = self
            .units
            .first()
            .zip(self.units.last())
            .map(|(a, b)| (a.id, b.id));
    }

    pub(crate) fn ensure_unit_index(&mut self) {
        let ends = self
            .units
            .first()
            .zip(self.units.last())
            .map(|(a, b)| (a.id, b.id));
        if self.indexed_units_len != self.units.len() || self.indexed_units_ends != ends {
            self.rebuild_unit_index();
        }
    }

    fn rebuild_ability_index(&mut self) {
        self.ability_index.clear();
        let len = self.abilities.len();
        if self.ability_index.capacity() < len {
            self.ability_index.reserve(len);
        }
        for (i, a) in self.abilities.iter().enumerate() {
            self.ability_index.entry(a.id).or_insert(i);
        }
        self.indexed_abilities_len = len;
        self.indexed_abilities_ends = self
            .abilities
            .first()
            .zip(self.abilities.last())
            .map(|(a, b)| (a.id, b.id));
    }

    pub(crate) fn ensure_ability_index(&mut self) {
        let ends = self
            .abilities
            .first()
            .zip(self.abilities.last())
            .map(|(a, b)| (a.id, b.id));
        if self.indexed_abilities_len != self.abilities.len() || self.indexed_abilities_ends != ends
        {
            self.rebuild_ability_index();
        }
    }

    pub(crate) fn unit_idx(&self, id: EntityId) -> Option<usize> {
        if let Some(&idx) = self.unit_index.get(&id)
            && self.units.get(idx).is_some_and(|u| u.id == id)
        {
            return Some(idx);
        }
        self.units.iter().position(|u| u.id == id)
    }

    fn unit_idx_mut(&mut self, id: EntityId) -> Option<usize> {
        if let Some(&idx) = self.unit_index.get(&id)
            && self.units.get(idx).is_some_and(|u| u.id == id)
        {
            return Some(idx);
        }
        let ends = self
            .units
            .first()
            .zip(self.units.last())
            .map(|(a, b)| (a.id, b.id));
        if self.unit_index.contains_key(&id)
            || self.indexed_units_len != self.units.len()
            || self.indexed_units_ends != ends
        {
            self.rebuild_unit_index();
            return self
                .unit_index
                .get(&id)
                .copied()
                .filter(|&idx| self.units.get(idx).is_some_and(|u| u.id == id));
        }
        if let Some(pos) = self.units.iter().position(|u| u.id == id) {
            self.rebuild_unit_index();
            return Some(pos);
        }
        None
    }

    pub(crate) fn ability_idx(&self, id: AbilityId) -> Option<usize> {
        if let Some(&idx) = self.ability_index.get(&id)
            && self.abilities.get(idx).is_some_and(|a| a.id == id)
        {
            return Some(idx);
        }
        self.abilities.iter().position(|a| a.id == id)
    }

    pub(crate) fn ability_idx_mut(&mut self, id: AbilityId) -> Option<usize> {
        if let Some(&idx) = self.ability_index.get(&id)
            && self.abilities.get(idx).is_some_and(|a| a.id == id)
        {
            return Some(idx);
        }
        let ends = self
            .abilities
            .first()
            .zip(self.abilities.last())
            .map(|(a, b)| (a.id, b.id));
        if self.ability_index.contains_key(&id)
            || self.indexed_abilities_len != self.abilities.len()
            || self.indexed_abilities_ends != ends
        {
            self.rebuild_ability_index();
            return self
                .ability_index
                .get(&id)
                .copied()
                .filter(|&idx| self.abilities.get(idx).is_some_and(|a| a.id == id));
        }
        if let Some(pos) = self.abilities.iter().position(|a| a.id == id) {
            self.rebuild_ability_index();
            return Some(pos);
        }
        None
    }

    pub(crate) fn take_def_scratch(&mut self, idx: usize) -> AbilityDef {
        match self.scratch.def_buf.take() {
            Some(mut buf) => {
                buf.clone_from(&self.abilities[idx]);
                buf
            }
            None => self.abilities[idx].clone(),
        }
    }

    pub(crate) fn restore_def_scratch(&mut self, def: AbilityDef) {
        if self.scratch.def_buf.is_none() {
            self.scratch.def_buf = Some(def);
        }
    }

    pub fn unit(&self, id: EntityId) -> Option<&Unit> {
        self.unit_idx(id).map(|idx| &self.units[idx])
    }

    pub(crate) fn is_player_unit(&self, u: &Unit) -> bool {
        (u.alignment == Alignment::Player && u.brain.is_none() && u.faction_id.is_none())
            || u.master.is_some_and(|m| {
                m == demo::PLAYER
                    || self.unit(m).is_some_and(|owner| {
                        owner.alignment == Alignment::Player
                            && owner.brain.is_none()
                            && owner.faction_id.is_none()
                    })
            })
    }

    /// Whether unit `a` treats unit `b` as a hostile combatant according to
    /// [`FactionMatrix`], with `u.hostile` and [`Alignment::opposes`]
    /// fallbacks for units without a `faction_id`.
    pub fn opposes(&self, a: &Unit, b: &Unit) -> bool {
        if a.id == b.id {
            return false;
        }
        if a.alignment == Alignment::Crowd || b.alignment == Alignment::Crowd {
            return false;
        }
        let a_player = self.is_player_unit(a);
        let b_player = self.is_player_unit(b);
        if a_player && b_player {
            return false;
        }
        if a_player || b_player {
            let npc = if a_player { b } else { a };
            return match npc.faction_id {
                Some(fid) => self
                    .factions
                    .is_hostile_to_player(fid)
                    .unwrap_or(npc.hostile),
                None => npc.hostile,
            };
        }
        if let (Some(fa), Some(fb)) = (a.faction_id, b.faction_id) {
            if self.factions.opposes_faction(fa, fb) {
                return true;
            }
            let a_has_threat = a
                .brain
                .as_ref()
                .is_some_and(|br| br.threat.iter().any(|&(id, _)| id == b.id));
            if a_has_threat {
                return true;
            }
            if self.factions.opposes_faction(fb, fa) {
                return b.target == Some(a.id);
            }
            return false;
        }
        a.alignment.opposes(b.alignment)
    }

    /// Whether `helper` defends `ally` when `ally` is attacked or pulls aggro.
    pub fn defends(&self, helper: &Unit, ally: &Unit) -> bool {
        if helper.id == ally.id {
            return false;
        }
        if helper.alignment == Alignment::Crowd || ally.alignment == Alignment::Crowd {
            return false;
        }
        if self.is_player_unit(helper) && self.is_player_unit(ally) {
            return true;
        }
        match (helper.faction_id, ally.faction_id) {
            (Some(hf), Some(af)) => self.factions.defends_faction(hf, af),
            _ => false,
        }
    }

    pub(crate) fn npc_hit_floor_pct(
        &self,
        attacker_id: EntityId,
        target_id: EntityId,
    ) -> Option<u8> {
        let (Some(attacker), Some(target)) = (self.unit(attacker_id), self.unit(target_id)) else {
            return None;
        };
        if !is_non_lethal_npc_hit(self, attacker, target) {
            return None;
        }
        let target_floor = target
            .brain
            .as_ref()
            .and_then(|b| b.non_lethal_floor_pct)
            .filter(|&p| p > 0);
        let attacker_floor = attacker
            .brain
            .as_ref()
            .and_then(|b| b.non_lethal_floor_pct)
            .filter(|&p| p > 0);
        Some(
            target_floor
                .or(attacker_floor)
                .unwrap_or(DEFAULT_STAGED_FLOOR_PCT),
        )
    }

    /// Nearby idle allies whose `defended_factions` covers `on` enter combat
    /// against `by` when `on` takes damage.
    fn assist_defended_allies(&mut self, by: EntityId, on: EntityId, threat: i64) {
        if by == on || self.factions.entries.is_empty() {
            return;
        }
        let Some(victim) = self.unit(on) else {
            return;
        };
        let (victim_alignment, victim_faction, victim_pos, victim_is_player) = (
            victim.alignment,
            victim.faction_id,
            victim.position,
            self.is_player_unit(victim),
        );
        if victim_alignment == Alignment::Crowd || !self.unit(by).is_some_and(|u| u.alive()) {
            return;
        }
        let now = self.now;
        let add = threat.max(1);
        for i in 0..self.units.len() {
            let (id, alive, evading, has_target, pos, alignment, faction_id, radius) = {
                let u = &self.units[i];
                let Some(b) = &u.brain else {
                    continue;
                };
                let radius = if b.friend_aggro > 0 {
                    b.friend_aggro
                } else if b.aggro > 0 {
                    b.aggro.min(1_800)
                } else {
                    1_800
                };
                (
                    u.id,
                    u.alive(),
                    u.evading,
                    u.target.is_some(),
                    u.position,
                    u.alignment,
                    u.faction_id,
                    radius,
                )
            };
            if id == on || id == by || !alive || evading || has_target {
                continue;
            }
            if alignment == Alignment::Crowd {
                continue;
            }
            let defends = if self.is_player_unit(&self.units[i]) && victim_is_player {
                true
            } else {
                match (faction_id, victim_faction) {
                    (Some(hf), Some(af)) => self.factions.defends_faction(hf, af),
                    _ => false,
                }
            };
            if !defends || dist2(pos, victim_pos) > i64::from(radius).pow(2) {
                continue;
            }
            let u = &mut self.units[i];
            u.target = Some(by);
            if let Some(b) = &mut u.brain {
                b.add_threat(by, add);
                if b.pull_anchor.is_none() {
                    b.pull_anchor = Some(pos);
                }
                b.ready_at = now;
            }
        }
    }

    /// Marks enemies currently fighting `ally` as `engaged_by_player` when
    /// the player or a player-owned companion heals `ally`.
    fn tag_enemies_of_healed_ally(&mut self, by: EntityId, ally: EntityId) {
        if !self.unit(by).is_some_and(|u| self.is_player_unit(u)) {
            return;
        }
        if self.unit(ally).is_some_and(|u| self.is_player_unit(u)) {
            return;
        }
        let ally_target = self.unit(ally).and_then(|u| u.target);
        for i in 0..self.units.len() {
            let (id, alive, engaged, is_player, fighting_ally) = {
                let u = &self.units[i];
                let fighting = u.target == Some(ally)
                    || ally_target == Some(u.id)
                    || u.brain
                        .as_ref()
                        .is_some_and(|b| b.threat.iter().any(|&(tid, _)| tid == ally));
                (
                    u.id,
                    u.alive(),
                    u.engaged_by_player,
                    self.is_player_unit(u),
                    fighting,
                )
            };
            let _ = id;
            if alive && !is_player && !engaged && fighting_ally {
                self.units[i].engaged_by_player = true;
            }
        }
    }

    /// Marks `target` as `engaged_by_player` when a player or companion lands
    /// a taunt, stun, slow, debuff, or hostile target aura on it.
    fn tag_if_player_debuff(&mut self, by: EntityId, target: EntityId, def: &AbilityDef) {
        let is_player_attacker = self.unit(by).is_some_and(|u| self.is_player_unit(u));
        if !is_player_attacker {
            return;
        }
        let opposes_target = match (self.unit(by), self.unit(target)) {
            (Some(a), Some(b)) => !self.is_player_unit(b) && self.opposes(a, b),
            _ => false,
        };
        let has_debuff = def.taunt
            || def.stun > 0
            || def.slow.is_some()
            || def.debuff.is_some()
            || (opposes_target && def.auras.iter().any(|u| !u.on_self && u.whom.is_none()));
        let is_player_target = self.unit(target).is_some_and(|u| self.is_player_unit(u));
        if has_debuff
            && !is_player_target
            && let Some(tu) = self.unit_mut(target)
        {
            tu.engaged_by_player = true;
        }
    }

    fn unit_mut(&mut self, id: EntityId) -> Option<&mut Unit> {
        self.unit_idx_mut(id).map(|idx| &mut self.units[idx])
    }
    pub fn ability(&self, id: AbilityId) -> Option<&AbilityDef> {
        self.ability_idx(id).map(|idx| &self.abilities[idx])
    }

    /// A unit's cooldown on an ability while it runs: when the ability is
    /// ready again, and the cooldown's whole length after alacrity, both in
    /// ms. `None` once it is ready.
    pub fn cooldown_of(&self, unit: EntityId, ability: AbilityId) -> Option<(Ms, Ms)> {
        let u = self.unit(unit)?;
        let def = self.ability(ability)?;
        let idx = slot(self, ability)?;
        let pace = if def.flags.ignore_alacrity {
            100
        } else {
            self.effective_pace(unit)
        };
        // An ability with charges shows its recharge once none are left.
        if let Some((_, max, recharge)) = def.charges.filter(|c| c.1 > 1) {
            let (n, next) = self.charges_held(unit, idx);
            let _ = max;
            return (n == 0 && next > self.now).then(|| (next, combat::paced(recharge, pace)));
        }
        // A cooldown held by a shared timer can be longer than its own.
        u.caster
            .cooldowns
            .iter()
            .find(|(a, ready)| *a == idx && *ready > self.now)
            .map(|&(_, ready)| {
                let whole = combat::paced(def.cooldown, pace).max(ready - self.now);
                (ready, whole)
            })
    }

    /// A unit's global cooldown while it runs: when it ends, and its whole
    /// length at the unit's alacrity, both in ms. `None` once it is over.
    pub fn gcd_of(&self, unit: EntityId) -> Option<(Ms, Ms)> {
        let u = self.unit(unit)?;
        let pace = self.effective_pace(unit);
        (u.gcd_until > self.now).then(|| (u.gcd_until, combat::gcd_at_pace(pace)))
    }

    /// One tick: intents in the order given (the host's order in co-op),
    /// then casts, buffs and resources move on.
    pub fn step(&mut self, intents: &[(EntityId, Intent)]) {
        self.ensure_unit_index();
        self.ensure_ability_index();
        // What happened between steps (a buff cancelled from the HUD, a
        // kit's passives armed) is reported with this step.
        self.events.drain(..self.stepped.min(self.events.len()));
        self.now += TICK;
        for (who, intent) in intents {
            self.apply(*who, intent);
        }
        // Leaps carry their units along.
        let now = self.now;
        for u in &mut self.units {
            if let Some(leap) = u.leaping {
                u.position = leap.at(now);
                if now >= leap.end {
                    u.leaping = None;
                }
            }
        }
        self.step_action_mode(now);
        // Then every enemy, in a fixed order, through the same rules.
        ai::act(self);
        let now = self.now;
        let mut fired = std::mem::take(&mut self.scratch.fired);
        fired.clear();
        for i in 0..self.units.len() {
            let id = self.units[i].id;
            let pace = self.effective_pace(id);
            let u = &mut self.units[i];
            u.resource.advance_paced(now, pace);
            if u.caster.activating.is_some() {
                u.caster.advance_into(now, &mut fired);
            }
        }
        for e in fired.drain(..) {
            match e {
                CastEvent::Fired {
                    ability,
                    caster,
                    target,
                    ..
                }
                | CastEvent::Ticked {
                    ability,
                    caster,
                    target,
                    ..
                } => {
                    let def = self.take_def_scratch(ability as usize);
                    // A channel whose target has fallen stops
                    // (`AbilityCancel` in its record's `Else`).
                    if def.range > 0
                        && target
                            .is_some_and(|t| !self.unit(EntityId(t)).is_some_and(|u| u.alive()))
                    {
                        self.restore_def_scratch(def);
                        self.cancel_cast(EntityId(caster));
                        continue;
                    }
                    let (ground_cm, shot) = self
                        .unit(EntityId(caster))
                        .map_or((None, ShotAim::default()), |u| (u.cast_ground, u.cast_shot));
                    self.launch(
                        EntityId(caster),
                        &def,
                        target.map(EntityId),
                        ground_cm,
                        shot,
                    );
                    if self
                        .unit(EntityId(caster))
                        .is_some_and(|u| u.caster.activating.is_none())
                        && let Some(u) = self.unit_mut(EntityId(caster))
                    {
                        u.cast_ground = None;
                    }
                    self.restore_def_scratch(def);
                }
                CastEvent::Broken {
                    ability, caster, ..
                } => {
                    if let Some(u) = self.unit_mut(EntityId(caster)) {
                        u.cast_origin = None;
                        u.cast_ground = None;
                        u.cast_pushed_ms = 0;
                    }
                    let id = self.abilities[ability as usize].id;
                    self.events.push(Event::CastBroken {
                        by: EntityId(caster),
                        ability: id,
                    });
                }
            }
        }
        self.scratch.fired = fired;
        for u in &mut self.units {
            if u.caster.activating.is_none() {
                u.cast_origin = None;
                u.cast_ground = None;
                u.cast_pushed_ms = 0;
            }
        }
        self.land_flights(now);
        self.recharge(now);
        self.tick_auras(now);
        self.tick_periodics(now);
        self.tick_ground_zones(now);
        self.scratch.ended_buffs.clear();
        self.buffs.advance_into(now, &mut self.scratch.ended_buffs);
        self.track_combat(now);
        self.stepped = self.events.len();
    }

    /// Who is in combat now, and out-of-combat recovery for the rest: a
    /// player (no brain, not hostile) gets health back, and Focus or Rage
    /// drains, once `tuning::OUT_OF_COMBAT_DELAY_MS` have passed since the
    /// last enemy let go.
    fn track_combat(&mut self, now: Ms) {
        self.ensure_unit_index();
        let n = self.units.len();
        let mut engaged = std::mem::take(&mut self.scratch.combat_engaged);
        engaged.clear();
        engaged.resize(n, false);
        let mut stale = false;
        let mut checked_missing = false;
        for u in &self.units {
            if !u.alive() {
                continue;
            }
            let Some(tid) = u.target else {
                continue;
            };
            if let Some(&tidx) = self.unit_index.get(&tid) {
                if let Some(tu) = self.units.get(tidx)
                    && tu.id == tid
                {
                    if tu.alive() && tu.hostile != u.hostile {
                        engaged[tidx] = true;
                    }
                } else {
                    stale = true;
                    break;
                }
            } else if !checked_missing {
                checked_missing = true;
                if self.units.iter().any(|x| {
                    !self
                        .unit_index
                        .get(&x.id)
                        .is_some_and(|&idx| self.units.get(idx).is_some_and(|y| y.id == x.id))
                }) {
                    stale = true;
                    break;
                }
            }
        }
        if stale {
            self.rebuild_unit_index();
            engaged.fill(false);
            for u in &self.units {
                if !u.alive() {
                    continue;
                }
                let Some(tid) = u.target else {
                    continue;
                };
                if let Some(&tidx) = self.unit_index.get(&tid)
                    && let Some(tu) = self.units.get(tidx)
                    && tu.id == tid
                    && tu.alive()
                    && tu.hostile != u.hostile
                {
                    engaged[tidx] = true;
                }
            }
        }
        let mut left = std::mem::take(&mut self.scratch.combat_left);
        left.clear();
        let mut entered = std::mem::take(&mut self.scratch.combat_entered);
        entered.clear();
        for (u, &eng) in self.units.iter_mut().zip(engaged.iter()) {
            if u.in_combat && !eng {
                u.left_combat_at = now;
                u.medpac_used_in_combat = false;
                u.adrenal_used_in_combat = false;
                u.resource_debt = 0;
                left.push(u.id);
            }
            if !u.in_combat && eng {
                entered.push(u.id);
            }
            u.in_combat = eng;
            if eng
                || !u.alive()
                || u.brain.is_some()
                || u.hostile
                || u.alignment != Alignment::Player
            {
                continue;
            }
            if now.saturating_sub(u.left_combat_at) < tuning::OUT_OF_COMBAT_DELAY_MS {
                continue;
            }
            if u.hp < u.max_hp {
                let gain =
                    u.max_hp * tuning::OUT_OF_COMBAT_HEALTH_PER_MILLE * TICK as i64 / 1_000_000;
                u.hp = (u.hp + gain.max(1)).min(u.max_hp);
            }
            if u.out_of_combat_drain > 0 && u.resource.current > 0 {
                let loss = (u.out_of_combat_drain * TICK as i64 / 1_000).max(1);
                u.resource.current = (u.resource.current - loss).max(0);
            }
        }
        for &who in &left {
            self.events.push(Event::LeftCombat { who });
            self.react(who, aura::On::ExitCombat, reaction::Ctx::default());
            self.use_combat_end_ability(who);
        }
        for &who in &entered {
            // Entering combat cancels any active out-of-combat class rest channel.
            let resting = self
                .unit(who)
                .and_then(|u| u.caster.activating)
                .and_then(|c| self.abilities.get(c.ability as usize))
                .is_some_and(|d| d.regen > 0);
            if resting {
                let broken = self.unit_mut(who).and_then(|u| {
                    let ev = u.caster.break_off(now, combat::Break::Held);
                    u.cast_origin = None;
                    u.cast_ground = None;
                    u.cast_pushed_ms = 0;
                    ev
                });
                if let Some(CastEvent::Broken { ability, .. }) = broken {
                    let id = self.abilities[ability as usize].id;
                    self.events.push(Event::CastBroken {
                        by: who,
                        ability: id,
                    });
                }
            }
            self.rouse(who);
            self.react(who, aura::On::EnterCombat, reaction::Ctx::default());
        }
        engaged.clear();
        left.clear();
        entered.clear();
        self.scratch.combat_engaged = engaged;
        self.scratch.combat_left = left;
        self.scratch.combat_entered = entered;
    }

    /// `who` left combat, and uses the ability it keeps for that. The game's
    /// records give it to enemies that surrender. An enemy that still opposes
    /// the player only lost its target or beat them, so it does not use it
    /// (inferred: the game decides this on its server).
    fn use_combat_end_ability(&mut self, who: EntityId) {
        let Some(u) = self.unit(who).filter(|u| u.alive()) else {
            return;
        };
        let Some(ability) = u.combat_end_ability else {
            return;
        };
        let still_an_enemy = self
            .units
            .iter()
            .any(|o| self.is_player_unit(o) && self.opposes(u, o));
        if still_an_enemy || self.ability(ability).is_none() {
            return;
        }
        self.events.push(Event::Used {
            by: who,
            ability,
            at: self.now,
        });
        self.execute(who, who, ability);
    }

    /// Whether `who` is currently engaged in combat with any living opposing unit.
    pub fn in_combat(&self, who: EntityId) -> bool {
        let Some(me) = self.unit(who) else {
            return false;
        };
        self.units
            .iter()
            .any(|u| u.alive() && me.opposes(u) && u.target == Some(who))
    }

    /// Installs an area's natural cover points and builds their grid. Every
    /// unit in natural cover leaves it, because its spot belonged to the old
    /// list. An empty list clears the points.
    pub fn set_cover_points(&mut self, points: Vec<CoverPoint>) {
        self.cover_grid = CoverGrid::new(&points);
        self.cover_points = points;
        for i in 0..self.units.len() {
            if self.units[i].cover_point.is_some() {
                let id = self.units[i].id;
                self.leave_cover(id);
            }
        }
    }

    /// The natural cover points whose position is within `range_cm` of
    /// `pos`, each with its index in [`World::cover_points`]. The order is
    /// always the same for the same points and place.
    pub fn cover_points_near(
        &self,
        pos: [i32; 3],
        range_cm: i32,
    ) -> impl Iterator<Item = (usize, CoverPoint)> + '_ {
        let range = range_cm.max(0);
        let max_d2 = i64::from(range).pow(2);
        let cell = |v: i32| v.div_euclid(COVER_CELL_CM);
        let (x0, x1) = (
            cell(pos[0].saturating_sub(range)),
            cell(pos[0].saturating_add(range)),
        );
        let (y0, y1) = (
            cell(pos[1].saturating_sub(range)),
            cell(pos[1].saturating_add(range)),
        );
        let squares = (i64::from(x1 - x0) + 1) * (i64::from(y1 - y0) + 1);
        // A search wider than the area reads the list itself.
        let gridded = self.cover_grid.len == self.cover_points.len()
            && squares <= self.cover_points.len() as i64;
        let listed = (!gridded).then_some(0..self.cover_points.len());
        let squares = gridded.then_some(x0..=x1);
        let from_grid = squares
            .into_iter()
            .flatten()
            .flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
            .filter_map(move |c| self.cover_grid.cells.get(&c))
            .flatten()
            .map(|&i| i as usize);
        listed
            .into_iter()
            .flatten()
            .chain(from_grid)
            .filter_map(move |i| {
                let pt = *self.cover_points.get(i)?;
                (dist2(pos, pt.position) <= max_d2).then_some((i, pt))
            })
    }

    /// Finds the closest natural cover point within `max_range_cm` of `pos`.
    /// The range is measured to a point's position, and the closest is the
    /// one whose edge is nearest.
    pub fn nearest_cover_point(
        &self,
        pos: [i32; 3],
        max_range_cm: i32,
    ) -> Option<(usize, CoverPoint)> {
        self.cover_points_near(pos, max_range_cm)
            .min_by_key(|(idx, pt)| (dist2(pos, cover_place(pt, pos)), *idx))
    }

    /// Whether `u` could take cover of some kind now. A dead, stunned or
    /// knocked down unit cannot, nor can one that took cover less than
    /// [`COVER_COOLDOWN_MS`] ago.
    fn may_take_cover(&self, u: &Unit) -> bool {
        u.alive() && !u.staggered(self.now) && self.now >= u.cover_ready_at
    }

    /// Whether `who` could roll to the natural cover point at `idx` now. The
    /// unit must be able to use natural cover, be alive and free to move, not have
    /// taken cover in the last second, and stand within
    /// [`COVER_ROLL_RANGE_CM`]. Nothing may block the way.
    pub fn can_reach_cover(&self, who: EntityId, idx: usize) -> bool {
        let (Some(u), Some(pt)) = (self.unit(who), self.cover_points.get(idx)) else {
            return false;
        };
        if !u.can_take_cover
            || !self.may_take_cover(u)
            || u.leaping.is_some()
            || u.dodge.is_some()
            || dist2(u.position, pt.position) > i64::from(COVER_ROLL_RANGE_CM).pow(2)
            || self.rooted(who)
        {
            return false;
        }
        let low = |p| raised(p, COVER_PATH_HEIGHT_CM);
        let to = cover_place(pt, u.position);
        !self.line_blocked(low(u.position), low(to))
    }

    /// The natural cover point `who` would roll to with the plain cover key:
    /// the one with the nearest edge among those it can reach.
    fn nearest_reachable_cover(&self, who: EntityId) -> Option<usize> {
        let u = self.unit(who)?;
        if !u.can_take_cover {
            return None;
        }
        let pos = u.position;
        let mut near: Vec<(i64, usize)> = self
            .cover_points_near(pos, COVER_ROLL_RANGE_CM)
            .map(|(idx, pt)| (dist2(pos, cover_place(&pt, pos)), idx))
            .collect();
        near.sort_unstable();
        // The sight line is the slow part, so only the nearest ones pay it.
        near.into_iter()
            .map(|(_, idx)| idx)
            .find(|&idx| self.can_reach_cover(who, idx))
    }

    /// Carries out a cover order (`Intent::Cover`).
    pub fn order_cover(&mut self, who: EntityId, order: CoverOrder) {
        match order {
            CoverOrder::Toggle => self.toggle_cover(who),
            CoverOrder::Take(idx) => {
                let there = self
                    .unit(who)
                    .is_some_and(|u| u.in_cover && u.cover_point == Some(idx));
                if !there && self.can_reach_cover(who, idx) {
                    // From one spot to another the unit leaves the first.
                    self.leave_cover(who);
                    self.enter_cover(who, Some(idx));
                }
            }
            CoverOrder::Crouch => {
                if self
                    .unit(who)
                    .is_some_and(|u| !u.in_cover && self.may_take_cover(u))
                {
                    self.enter_cover(who, None);
                }
            }
            CoverOrder::Leave => self.leave_cover(who),
        }
    }

    /// Toggles cover state on `who`. A unit in cover leaves it. Otherwise it
    /// rolls to the nearest natural [`CoverPoint`] it can reach
    /// ([`World::can_reach_cover`]), or crouches where it stands when there
    /// is none.
    pub fn toggle_cover(&mut self, who: EntityId) {
        let Some(u) = self.unit(who) else { return };
        if !u.alive() {
            return;
        }
        if u.in_cover {
            self.leave_cover(who);
            return;
        }
        if !self.may_take_cover(u) {
            return;
        }
        let spot = self.nearest_reachable_cover(who);
        self.enter_cover(who, spot);
    }

    /// Takes `who` out of cover, if it is in cover.
    fn leave_cover(&mut self, who: EntityId) {
        if let Some(u) = self.unit_mut(who)
            && u.in_cover
        {
            u.in_cover = false;
            // A roll to the spot ends where the character is now. Its end
            // may even lie in an area that is no longer loaded.
            if u.cover_point.is_some() {
                u.leaping = None;
            }
            self.cover_changed(who, false);
        }
    }

    /// Puts `who` in cover: at the natural cover point `spot`, rolling to
    /// the nearest place along its edge, or crouched where it stands. The
    /// roll is movement, so it breaks a cast that moving breaks. Taking cover
    /// ends stealth, as the game's own cover ability does.
    fn enter_cover(&mut self, who: EntityId, spot: Option<usize>) {
        let now = self.now;
        let spot = spot.and_then(|i| self.cover_points.get(i).map(|pt| (i, *pt)));
        let keeps_going = self.casts_while_moving(who);
        let Some(u) = self.unit_mut(who) else { return };
        let mut broken = None;
        u.in_cover = true;
        u.cover_ready_at = now + COVER_COOLDOWN_MS;
        u.action_sprinting = false;
        u.cover_point = None;
        u.cover_facing_deg = None;
        if let Some((idx, pt)) = spot {
            let from = u.position;
            let to = cover_place(&pt, from);
            let facing = pt.facing_deg.rem_euclid(360);
            u.cover_point = Some(idx);
            u.cover_facing_deg = Some(facing);
            u.facing_deg = facing;
            let dist = isqrt(dist2(from, to));
            if dist > 0 {
                let ms = ((dist * 1_000 / COVER_ROLL_SPEED_CM_S) as Ms)
                    .clamp(COVER_ROLL_MIN_MS, COVER_ROLL_MAX_MS);
                u.leaping = Some(Leap {
                    from,
                    to,
                    start: now,
                    end: now + ms,
                });
            }
            if dist > i64::from(CHANNEL_MOVE_TOLERANCE_CM) && !keeps_going {
                let was_channel = matches!(
                    u.caster.activating.map(|a| a.activation),
                    Some(Activation::Channel { .. })
                );
                broken = u.caster.break_off(now, combat::Break::Moved);
                if broken.is_some() {
                    u.cast_origin = None;
                    u.cast_ground = None;
                    u.cast_pushed_ms = 0;
                    if was_channel {
                        u.gcd_until = u.gcd_until.min(now);
                    }
                }
            }
        }
        self.set_stealth(who, false);
        self.cover_changed(who, true);
        if let Some(CastEvent::Broken { ability, .. }) = broken {
            let ability = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken { by: who, ability });
        }
    }

    /// Tells the world `who` entered or left cover: the event, and the
    /// unit's cover aura put on or taken off.
    fn cover_changed(&mut self, who: EntityId, in_cover: bool) {
        if !in_cover && let Some(u) = self.unit_mut(who) {
            u.cover_point = None;
            u.cover_facing_deg = None;
        }
        self.events.push(Event::CoverChanged { who, in_cover });
        if in_cover {
            if let Some(def) = self.unit(who).and_then(|u| u.cover_aura.clone()) {
                self.apply_aura(who, who, &def);
            }
            return;
        }
        let now = self.now;
        let mut cut = false;
        for a in &mut self.auras {
            if a.target == who && a.def.cover && a.ends > now {
                a.ends = now;
                a.cut = true;
                cut = true;
            }
        }
        if cut {
            self.expire_auras(now);
        }
    }

    /// Sets stealth state on `who`, emitting `Event::StealthChanged` on change.
    pub fn set_stealth(&mut self, who: EntityId, stealthed: bool) {
        let Some(u) = self.unit_mut(who) else { return };
        if u.stealthed != stealthed {
            u.stealthed = stealthed;
            self.events.push(Event::StealthChanged { who, stealthed });
            // Leaving stealth takes off the effects that came with it,
            // such as the stealth levels a class stealth grants.
            if !stealthed {
                let now = self.now;
                let mut cut = false;
                for a in &mut self.auras {
                    if a.target == who && a.def.stealth && a.ends > now {
                        a.ends = now;
                        a.cut = true;
                        cut = true;
                    }
                }
                if cut {
                    self.expire_auras(now);
                }
            }
        }
    }

    fn tick_periodics(&mut self, now: Ms) {
        if self.periodics.is_empty() {
            return;
        }
        self.ensure_unit_index();
        let mut due = std::mem::take(&mut self.scratch.periodics_due);
        due.clear();
        for inst in &mut self.periodics {
            if now >= inst.next_tick && now <= inst.ends {
                due.push(*inst);
                inst.next_tick = inst.next_tick.saturating_add(inst.interval_ms.max(TICK));
            }
        }
        let units = &self.units;
        let unit_index = &self.unit_index;
        self.periodics.retain(|inst| {
            if now >= inst.ends {
                return false;
            }
            if let Some(&idx) = unit_index.get(&inst.target)
                && let Some(u) = units.get(idx)
                && u.id == inst.target
            {
                return u.alive();
            }
            units.iter().any(|u| u.id == inst.target && u.alive())
        });
        for &inst in &due {
            if !self.unit(inst.target).is_some_and(|u| u.alive()) {
                continue;
            }
            if inst.is_heal {
                self.periodic_heal(
                    inst.source,
                    inst.target,
                    inst.ability,
                    inst.tick_amount,
                    inst.attack,
                    inst.can_crit,
                );
            } else {
                self.periodic_hit(inst);
            }
        }
        due.clear();
        self.scratch.periodics_due = due;
    }

    fn tick_ground_zones(&mut self, now: Ms) {
        if self.ground_zones.is_empty() {
            return;
        }
        self.ensure_unit_index();
        let mut due = std::mem::take(&mut self.scratch.ground_due);
        due.clear();
        for zone in &mut self.ground_zones {
            if now >= zone.next_tick && now <= zone.ends {
                due.push(*zone);
                zone.next_tick = zone.next_tick.saturating_add(zone.interval_ms.max(TICK));
            }
        }
        let units = &self.units;
        let unit_index = &self.unit_index;
        self.ground_zones.retain(|zone| {
            if now >= zone.ends {
                return false;
            }
            if let Some(&idx) = unit_index.get(&zone.source)
                && let Some(u) = units.get(idx)
                && u.id == zone.source
            {
                return u.alive();
            }
            units.iter().any(|u| u.id == zone.source && u.alive())
        });
        for &zone in &due {
            if !self.unit(zone.source).is_some_and(|u| u.alive()) {
                continue;
            }
            self.apply_ground_zone_tick(zone);
        }
        due.clear();
        self.scratch.ground_due = due;
    }

    fn collect_circle_targets_into(
        &mut self,
        by: EntityId,
        center: [i32; 3],
        radius_cm: i32,
        max_targets: u8,
        allied: bool,
    ) {
        self.scratch.aoe_targets.clear();
        let Some(me_idx) = self.unit_idx(by) else {
            return;
        };
        let me_alignment = self.units[me_idx].alignment;
        let r2 = i64::from(radius_cm).pow(2);
        let list = &mut self.scratch.aoe_candidates;
        list.clear();
        for u in &self.units {
            if !u.alive() {
                continue;
            }
            let valid = if allied {
                !me_alignment.opposes(u.alignment) && u.alignment != Alignment::Crowd
            } else {
                me_alignment.opposes(u.alignment)
            };
            if valid {
                let d2 = dist2(u.position, center);
                if d2 <= r2 {
                    list.push((d2, u.id));
                }
            }
        }
        list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        list.truncate(usize::from(max_targets.max(1)));
        self.scratch
            .aoe_targets
            .extend(list.iter().map(|&(_, id)| id));
        list.clear();
    }

    fn apply_ground_zone_tick(&mut self, zone: GroundZone) {
        if zone.tick_amount <= 0 {
            return;
        }
        self.collect_circle_targets_into(
            zone.source,
            zone.center,
            zone.radius_cm,
            zone.max_targets,
            zone.is_heal,
        );
        let mut targets = std::mem::take(&mut self.scratch.aoe_targets);
        for &t in &targets {
            if !self.unit(t).is_some_and(|u| u.alive()) {
                continue;
            }
            if zone.is_heal {
                self.periodic_heal(
                    zone.source,
                    t,
                    zone.ability,
                    zone.tick_amount,
                    zone.attack,
                    zone.can_crit,
                );
            } else {
                self.periodic_hit(PeriodicInstance {
                    ability: zone.ability,
                    source: zone.source,
                    target: t,
                    tick_amount: zone.tick_amount,
                    interval_ms: zone.interval_ms,
                    next_tick: zone.next_tick,
                    ends: zone.ends,
                    is_heal: false,
                    attack: zone.attack,
                    damage_type: zone.damage_type,
                    can_crit: zone.can_crit,
                    lifesteal: 0,
                    threat_multiplier: 100,
                });
            }
        }
        targets.clear();
        if targets.capacity() >= self.scratch.aoe_targets.capacity() {
            self.scratch.aoe_targets = targets;
        }
    }

    /// One tick of healing over time: the tick's own amount, the caster's
    /// healing bonuses, and the caster's critical roll when the tick can
    /// critical (a critical tick adds the caster's surge).
    fn periodic_heal(
        &mut self,
        source: EntityId,
        target: EntityId,
        ability: AbilityId,
        tick_amount: Centi,
        attack: Attack,
        can_crit: bool,
    ) {
        let mut amount = self.aura_scaled_heal(source, target, tick_amount);
        let mut critical = false;
        if can_crit {
            let stats = self.effective_stats(source, attack);
            if self.rng.chance(stats.crit.max(0)) {
                critical = true;
                amount = amount * (1_000 + i64::from(stats.surge)) / 1_000;
            }
        }
        let (before, after) = {
            let Some(u) = self.unit_mut(target) else {
                return;
            };
            let before = u.hp;
            u.hp = (u.hp + amount).min(u.max_hp);
            (before, u.hp)
        };
        self.events.push(Event::Healed {
            by: source,
            on: target,
            ability,
            amount: after - before,
            critical,
        });
        self.record_heal_threat(source, after - before);
        self.tag_enemies_of_healed_ally(source, target);
        self.after_heal(source, target, ability, after - before, critical);
    }

    /// One tick of damage over time (or a proc's strike): resolved as a
    /// periodic strike, with both sides' auras and absorbs.
    pub(crate) fn periodic_hit(&mut self, inst: PeriodicInstance) {
        if !self.unit(inst.target).is_some_and(|u| u.alive()) {
            return;
        }
        self.rouse(inst.target);
        let strike = Strike {
            attack: inst.attack,
            damage_type: inst.damage_type,
            damage: inst.tick_amount,
            can_crit: inst.can_crit,
            periodic: true,
        };
        let attacker = self.effective_stats(inst.source, inst.attack);
        let target = self.effective_stats(inst.target, inst.attack);
        if let Outcome::Hit {
            amount,
            critical,
            shielded,
        } = resolve::resolve(strike, &attacker, &target, &mut self.rng)
        {
            let taunted = self.unit(inst.source).and_then(|u| u.taunted_by);
            let amount = match taunted {
                Some((on, until)) if self.now < until && on != inst.target => {
                    amount * (100 - TAUNT_DAMAGE_CUT) / 100
                }
                _ => amount,
            };
            let amount = self.aura_scaled_damage(
                inst.source,
                inst.target,
                amount,
                inst.attack,
                inst.damage_type,
            );
            let amount = self.deflect(
                inst.source,
                inst.target,
                amount,
                inst.attack,
                inst.ability,
                true,
            );
            let (amount, absorbed) = self.soak(inst.target, amount, inst.attack);
            if amount > 0 {
                self.break_on_damage(inst.target);
            }
            let is_player_attacker = self
                .unit(inst.source)
                .is_some_and(|u| self.is_player_unit(u));
            let floor_pct = self.npc_hit_floor_pct(inst.source, inst.target);
            let is_player_target = self
                .unit(inst.target)
                .is_some_and(|u| self.is_player_unit(u));
            let tu = self.unit_mut(inst.target).unwrap();
            if is_player_attacker && !is_player_target {
                tu.engaged_by_player = true;
            }
            if !tu.god_mode {
                tu.hp = pop::clamp_non_lethal_hp(
                    tu.hp - amount,
                    tu.max_hp,
                    floor_pct,
                    tu.engaged_by_player,
                );
            }
            let died = !tu.alive();
            if died {
                tu.blocking = false;
            }
            self.events.push(Event::Hit {
                by: inst.source,
                on: inst.target,
                ability: inst.ability,
                amount,
                critical,
                shielded,
                absorbed,
                periodic: true,
            });
            self.record_damage_threat(inst.source, inst.target, amount, inst.threat_multiplier);
            self.leech(inst.source, inst.ability, amount, inst.lifesteal);
            if died {
                self.falls(inst.target, inst.source);
            }
            self.after_hit(inst.source, inst.target, inst.ability, amount, critical);
        }
    }

    /// Whether `who` is below 30% of its maximum health, which the
    /// low-health damage talents count ("targets below 30% of max health").
    fn target_low_health(&self, who: EntityId) -> bool {
        self.unit(who)
            .is_some_and(|u| u.max_hp > 0 && u.hp * 100 < u.max_hp * 30)
    }

    /// Extra damage `by`'s talents grant for `ability` against `target`'s
    /// current state, per mille: more against targets below 30% of their
    /// maximum health, and against targets carrying the bleed, burn or
    /// accuracy-reduced debuff tag.
    fn conditional_damage(&self, by: EntityId, target: EntityId, ability: AbilityId) -> i32 {
        let mut sum = 0;
        if self.target_low_health(target) {
            sum += self.meta(by, ability, aura::MetaStat::DamageLowHealth);
        }
        let tagged = |tag: i64| self.auras_on(target).any(|a| a.def.tags.contains(&tag));
        if tagged(aura::TAG_DEBUFF_BLEED) {
            sum += self.meta(by, ability, aura::MetaStat::DamageVsBleeding);
        }
        if tagged(aura::TAG_DEBUFF_BURN) {
            sum += self.meta(by, ability, aura::MetaStat::DamageVsBurning);
        }
        if tagged(aura::TAG_DEBUFF_ACCURACY_REDUCED) {
            sum += self.meta(by, ability, aura::MetaStat::DamageVsAccuracyReduced);
        }
        sum
    }

    /// The share of the damage dealt that `by` heals for on `ability`, per
    /// mille: the ability's (or tick's) `base` plus its fixed lifesteal
    /// bonuses, then its percentage lifesteal bonuses.
    fn lifesteal_per_mille(&self, by: EntityId, ability: AbilityId, base: i32) -> i32 {
        let fixed = self.meta(by, ability, aura::MetaStat::LifestealFixed);
        let percent = self.meta(by, ability, aura::MetaStat::LifestealPercent);
        (base + fixed).max(0) * (1_000 + percent).max(0) / 1_000
    }

    /// Heals `by` for its lifesteal share of the damage `dealt` to its target.
    fn leech(&mut self, by: EntityId, ability: AbilityId, dealt: Centi, steal: i32) {
        if steal <= 0 || dealt <= 0 {
            return;
        }
        let amount = dealt * i64::from(steal) / 1_000;
        if amount <= 0 {
            return;
        }
        let Some(u) = self.unit_mut(by) else {
            return;
        };
        if !u.alive() {
            return;
        }
        let before = u.hp;
        u.hp = (u.hp + amount).min(u.max_hp);
        let healed = u.hp - before;
        if healed > 0 {
            self.events.push(Event::Healed {
                by,
                on: by,
                ability,
                amount: healed,
                critical: false,
            });
        }
    }

    /// The share of normal threat `by` makes, per mille: 1,000 plus its
    /// auras' threat stat (stat 81). A tank stance adds 2,000 there, which
    /// the stances' own tooltips give as "threat generation by 200%", so a
    /// tank makes three times the threat. Nothing else multiplies it.
    fn threat_per_mille(&self, by: EntityId) -> i64 {
        i64::from(1_000 + self.aura_stat(by, aura::Stat::Threat)).max(0)
    }

    /// Scrubs active combat state on `who` (threat, forced/taunt, active casts,
    /// periodics, and temporary or all auras).
    pub fn scrub_unit_combat_state(&mut self, who: EntityId, temporary_only: bool) {
        self.periodics.retain(|p| p.target != who);
        let mut removed = Vec::new();
        self.auras.retain(|a| {
            let drop = a.target == who && (!temporary_only || a.def.duration < aura::PERMANENT);
            if drop {
                removed.push(a.clone());
                false
            } else {
                true
            }
        });
        for a in removed {
            if a.health_added != 0
                && let Some(u) = self.unit_mut(who)
            {
                u.max_hp = (u.max_hp - a.health_added).max(1);
                u.hp = u.hp.min(u.max_hp);
            }
            self.events.push(Event::AuraRemoved {
                who,
                aura: a.def.id,
            });
        }
        let still_has_auras = self.auras.iter().any(|a| a.target == who);
        if let Some(u) = self.unit_mut(who) {
            u.has_active_auras = still_has_auras;
            if !temporary_only {
                u.passives_on = 0;
            }
            u.target = None;
            u.taunted_by = None;
            u.caster.activating = None;
            u.cast_origin = None;
            u.cast_ground = None;
            u.cast_pushed_ms = 0;
            u.off_balance_until = 0;
            u.off_balance_immune_until = 0;
            u.resource_debt = 0;
            if let Some(b) = &mut u.brain {
                b.threat.clear();
                b.forced = None;
                b.ready_at = 0;
                b.last_attack_at = 0;
                b.next_los_check = 0;
                b.next_chance_roll = 0;
                b.cached_los_target = None;
                b.cached_los_blocked = false;
                b.cached_flank_deg = None;
            }
        }
    }

    /// Puts on `who` the passives that are not on it yet: at the start of a
    /// fight, and again at the next one for any whose conditions failed.
    pub fn rouse(&mut self, who: EntityId) {
        let Some(u) = self.unit(who) else { return };
        let all = match u.passives.len() {
            0 => return,
            n if n >= 64 => u64::MAX,
            n => (1 << n) - 1,
        };
        if u.passives_on == all || !u.alive() {
            return;
        }
        let (passives, on) = (u.passives.clone(), u.passives_on);
        for (i, def) in passives.iter().take(64).enumerate() {
            if on & (1 << i) != 0 {
                continue;
            }
            self.apply_aura(who, who, def);
            if self.auras_on(who).any(|a| a.def.id == def.id)
                && let Some(u) = self.unit_mut(who)
            {
                u.passives_on |= 1 << i;
            }
        }
    }

    /// Takes `who`'s passives off, with what they counted, so its next fight
    /// starts them fresh.
    pub fn settle(&mut self, who: EntityId) {
        let Some(u) = self.unit_mut(who).filter(|u| u.passives_on != 0) else {
            return;
        };
        u.passives_on = 0;
        let passives = u.passives.clone();
        let mut health = 0;
        self.auras.retain(|a| {
            let mine = a.target == who
                && a.source == who
                && a.def.permanent()
                && passives.iter().any(|p| p.id == a.def.id);
            if mine {
                health += a.health_added;
            }
            !mine
        });
        self.proc_rests
            .retain(|&(w, id, _, _)| w != who || !passives.iter().any(|p| p.id == id));
        let left = self.auras.iter().any(|a| a.target == who);
        if let Some(u) = self.unit_mut(who) {
            u.has_active_auras = left;
            u.max_hp = (u.max_hp - health).max(1);
            u.hp = u.hp.min(u.max_hp);
        }
    }

    /// Resets a defeated unit back to its post for respawn.
    pub fn reset_unit_for_respawn(&mut self, who: EntityId) {
        self.leave_cover(who);
        self.scrub_unit_combat_state(who, false);
        if let Some(u) = self.unit_mut(who) {
            u.hp = u.max_hp;
            u.blocking = false;
            u.engaged_by_player = false;
            u.evading = false;
            u.clear_extra_state();
            if let Some(b) = &mut u.brain {
                b.pull_anchor = None;
                u.position = b.home;
            } else {
                u.position = [0, 0, 0];
            }
        }
    }

    /// Recalculates `who`'s stats for `new_level`, restores HP and class
    /// resource to 100%, and emits [`Event::LevelUp`].
    pub fn level_up_unit(
        &mut self,
        who: EntityId,
        new_level: u8,
        ratings: &swtor_prep::stats::Ratings,
        curves: &swtor_prep::stats::Curves,
    ) -> bool {
        let Some(u) = self.unit_mut(who) else {
            return false;
        };
        let ev = progression::recalculate_stats_and_restore(u, new_level, ratings, curves);
        self.events.push(ev);
        true
    }

    fn apply_threat_change(&mut self, by: EntityId, target: Option<EntityId>, tc: ThreatChange) {
        let apply_to = |brain: &mut ai::Brain| {
            if let Some(entry) = brain.threat.iter_mut().find(|(id, _)| *id == by) {
                entry.1 = (entry.1 * i64::from(1_000 + tc.share) / 1_000 + tc.flat).max(0);
            } else if tc.flat > 0 {
                brain.threat.push((by, tc.flat));
            }
        };
        if let Some(t) = target
            && t != by
            && self.unit(t).is_some_and(|u| u.brain.is_some())
        {
            if let Some(u) = self.unit_mut(t)
                && let Some(brain) = &mut u.brain
            {
                apply_to(brain);
            }
        } else {
            for u in &mut self.units {
                if u.alive()
                    && let Some(brain) = &mut u.brain
                {
                    apply_to(brain);
                }
            }
        }
    }

    fn record_damage_threat(&mut self, by: EntityId, on: EntityId, amount: Centi, mult_pct: i32) {
        let aura = self.threat_per_mille(by);
        let threat = amount.max(0) * i64::from(mult_pct.max(0)) / 100 * aura / 1_000;
        // Striking or being struck is combat: the out-of-combat delay
        // (`tuning::OUT_OF_COMBAT_DELAY_MS`) starts again for both, so a
        // builder's Focus does not drain in the moment before the rest of a
        // pull comes in.
        let now = self.now;
        // The dead fight nobody: a shot that lands after its shooter fell
        // makes no threat for them.
        let by_lives = self.unit(by).is_some_and(|u| u.alive());
        for id in [Some(on), by_lives.then_some(by)].into_iter().flatten() {
            if let Some(u) = self.unit_mut(id) {
                u.left_combat_at = now;
            }
        }
        if !by_lives {
            return;
        }
        if let Some(target_u) = self.unit_mut(on)
            && let Some(brain) = &mut target_u.brain
        {
            brain.add_threat(by, threat);
        }
        self.assist_defended_allies(by, on, threat);
        // Past the current target's threat but short of 110% (melee) or 130% (ranged):
        // the enemy stays on its target, and the log says so.
        let held = self.unit(on).and_then(|u| {
            let (b, current) = (u.brain.as_ref()?, u.target?);
            let of = |who: EntityId| {
                b.threat
                    .iter()
                    .find(|(id, _)| *id == who)
                    .map_or(0, |(_, t)| *t)
            };
            let (mine, theirs) = (of(by), of(current));
            let pct = self.unit(by).map_or(110, |a| {
                ai::threat_switch_pct(i64::from(u.gap_cm(a)).pow(2))
            });
            (current != by && mine > theirs && mine * 100 < theirs * pct)
                .then_some((current, theirs, mine))
        });
        if let Some((current, held_threat, by_threat)) = held {
            self.events.push(Event::ThreatHeld {
                who: on,
                on: current,
                by,
                held_threat,
                by_threat,
            });
        }
    }

    fn record_heal_threat(&mut self, by: EntityId, amount: Centi) {
        if amount <= 0 {
            return;
        }
        let by_alignment = self.unit(by).filter(|u| u.alive()).map(|u| u.alignment);
        let Some(by_alignment) = by_alignment else {
            return;
        };
        // SWTOR: a heal makes half its healing in threat, shared evenly
        // between every enemy in combat, not given whole to each.
        let targets = &mut self.scratch.heal_threat_targets;
        targets.clear();
        for (idx, u) in self.units.iter().enumerate() {
            if u.alive()
                && u.alignment.opposes(by_alignment)
                && u.target.is_some()
                && u.brain.is_some()
            {
                targets.push(idx);
            }
        }
        let enemies = targets.len() as i64;
        if enemies == 0 {
            return;
        }
        let threat = amount / 2 / enemies * self.threat_per_mille(by) / 1_000;
        let targets = &mut self.scratch.heal_threat_targets;
        for &idx in targets.iter() {
            if let Some(brain) = &mut self.units[idx].brain {
                brain.add_threat(by, threat);
            }
        }
        targets.clear();
    }

    fn apply(&mut self, who: EntityId, intent: &Intent) {
        match intent {
            Intent::Use { ability, aim } => {
                if let Err(why) = self.use_ability(who, *ability, *aim) {
                    self.events.push(Event::Refused {
                        by: who,
                        ability: *ability,
                        why,
                    });
                }
            }
            Intent::SetTarget(t) => {
                if let Some(u) = self.unit_mut(who) {
                    u.target = *t
                }
            }
            Intent::Move { x, y } => {
                let Some(u) = self.unit(who) else { return };
                if self.rules.dodge && u.dodge.is_some() {
                    return;
                }
                // A slow from an aura counts too.
                let speed = self.speed_of(who);
                let step = if self.rooted(who) {
                    0
                } else if u.blocking || (self.rules.aim_bonus && u.aiming) {
                    speed / 2
                } else {
                    speed
                };
                // Quantized at the boundary: floats never enter the world.
                let (dx, dy) = (
                    (x * step as f32).round() as i32,
                    (y * step as f32).round() as i32,
                );
                // Active movement input (pressing movement keys) cancels casts
                // and channels immediately, matching SWTOR's movement-cancel rule.
                if (dx, dy) != (0, 0)
                    && let Some(u) = self.unit_mut(who)
                {
                    u.cast_origin = None;
                    u.cast_ground = None;
                }
                self.move_by(who, dx, dy);
            }
            Intent::Dodge { x, y } => {
                if self.rules.dodge {
                    self.start_action_dodge(who, *x, *y);
                }
            }
            // SWTOR has no player block: only the block rule raises one.
            // Lowering one always works.
            Intent::Block(true) if !self.rules.block => {}
            Intent::Block(on) => {
                let now = self.now;
                if *on {
                    let Some(u) = self.unit(who) else { return };
                    // A ranged weapon aims instead of blocking.
                    if !u.alive() || u.staggered(now) || u.ranged_style {
                        return;
                    }
                    let already = u.blocking;
                    self.defensive_cancel(who, false);
                    if let Some(u) = self.unit_mut(who) {
                        u.blocking = true;
                        let last = u.block_started_at;
                        let opens = last == 0 || now >= last + action::PERFECT_BLOCK_PAUSE_MS;
                        if !already && opens {
                            u.block_started_at = now;
                        }
                    }
                } else if let Some(u) = self.unit_mut(who) {
                    u.blocking = false;
                }
            }
            Intent::Sprint(on) => {
                if !self.rules.sprint {
                    if !*on && let Some(u) = self.unit_mut(who) {
                        u.action_sprinting = false;
                    }
                    return;
                }
                if *on {
                    self.start_action_sprint(who);
                } else if let Some(u) = self.unit_mut(who) {
                    u.action_sprinting = false;
                }
            }
            Intent::Bash => {
                self.perform_bash(who);
            }
            Intent::BreakFree => {
                self.perform_break_free(who);
            }
            Intent::LightAttack { ability, aim } => {
                self.perform_light_attack(who, *ability, *aim);
            }
            Intent::HeavyChargeStart => {
                if !self.rules.light_heavy {
                    return;
                }
                let now = self.now;
                if let Some(u) = self.unit_mut(who)
                    && u.alive()
                    && !u.staggered(now)
                    && !u.blocking
                    && u.dodge.is_none()
                    && u.caster.activating.is_none()
                {
                    u.heavy_charge_started_at = Some(now);
                    u.light_recovery_until = 0;
                }
            }
            Intent::HeavyChargeCancel => {
                if let Some(u) = self.unit_mut(who) {
                    u.heavy_charge_started_at = None;
                }
            }
            Intent::NextSwing => self.next_swing(who),
            Intent::NextShot { aim } => self.next_shot(who, *aim),
            Intent::SweepHit(on) => self.sweep_hit(who, *on),
            Intent::HeavyAttack {
                ability,
                aim,
                charge_ms,
                full,
            } => {
                self.perform_heavy_attack(who, *ability, *aim, *charge_ms, *full);
            }
            Intent::Jump => {
                // Jumping cancels any active cast or channel, and releases the
                // remaining GCD when breaking a channel (matching SWTOR). A
                // cast that goes on while its user moves goes on through a
                // jump too (inferred).
                let now = self.now;
                let mut exited_cover = false;
                let mut broken_id = None;
                let keeps_going = self.casts_while_moving(who);
                if let Some(u) = self.unit_mut(who) {
                    if u.in_cover {
                        u.in_cover = false;
                        exited_cover = true;
                    }
                    let was_channel = matches!(
                        u.caster.activating.map(|a| a.activation),
                        Some(Activation::Channel { .. })
                    );
                    if !keeps_going
                        && let Some(CastEvent::Broken { ability, .. }) =
                            u.caster.break_off(now, combat::Break::Moved)
                    {
                        u.cast_origin = None;
                        u.cast_ground = None;
                        u.cast_pushed_ms = 0;
                        if was_channel {
                            u.gcd_until = u.gcd_until.min(now);
                        }
                        broken_id = Some(self.abilities[ability as usize].id);
                    }
                }
                if exited_cover {
                    self.cover_changed(who, false);
                }
                if let Some(ability) = broken_id {
                    self.events.push(Event::CastBroken { by: who, ability });
                }
            }
            Intent::Aim(on) => {
                let now = self.now;
                if let Some(u) = self.unit_mut(who) {
                    if !*on {
                        u.aiming = false;
                    } else if u.ranged_style && u.alive() && !u.staggered(now) && u.dodge.is_none()
                    {
                        u.aiming = true;
                        // Nobody aims and sprints at once.
                        u.action_sprinting = false;
                    }
                }
            }
            Intent::HeadAim(on) => {
                if let Some(u) = self.unit_mut(who) {
                    u.head_aim = *on;
                }
            }
            Intent::Cover(order) => self.order_cover(who, *order),
            Intent::Interact(_) => {}
        }
    }

    /// Moves a unit by whole centimetres; moving beyond `CHANNEL_MOVE_TOLERANCE_CM`
    /// (`50 cm`) breaks an active cast or channel and exits cover.
    pub fn move_by(&mut self, who: EntityId, dx: i32, dy: i32) {
        let now = self.now;
        let mut exited_cover = false;
        let mut broken_id = None;
        let mut moved = false;
        // A cast or channel of an ability with `ablCanCastWhileMoving` goes
        // on while its user moves.
        let keeps_going = self.casts_while_moving(who);
        if let Some(u) = self.unit_mut(who)
            && (dx, dy) != (0, 0)
            && u.alive()
            && !u.staggered(now)
            && u.leaping.is_none()
        {
            u.position[0] += dx;
            u.position[1] += dy;
            moved = true;
            if u.in_cover {
                u.in_cover = false;
                exited_cover = true;
            }
            let exceeded_tolerance = !keeps_going
                && u.cast_origin.is_none_or(|orig| {
                    let d2 = dist2(u.position, orig);
                    d2 > i64::from(CHANNEL_MOVE_TOLERANCE_CM).pow(2)
                });
            if exceeded_tolerance {
                let was_channel = matches!(
                    u.caster.activating.map(|a| a.activation),
                    Some(Activation::Channel { .. })
                );
                if let Some(CastEvent::Broken { ability, .. }) =
                    u.caster.break_off(now, combat::Break::Moved)
                {
                    u.cast_origin = None;
                    u.cast_ground = None;
                    u.cast_pushed_ms = 0;
                    if was_channel {
                        u.gcd_until = u.gcd_until.min(now);
                    }
                    broken_id = Some(self.abilities[ability as usize].id);
                }
            }
        }
        if exited_cover {
            self.cover_changed(who, false);
        }
        if let Some(ability) = broken_id {
            self.events.push(Event::CastBroken { by: who, ability });
        }
        // What breaks when its wearer moves (`OnMove`).
        if moved
            && self
                .auras
                .iter()
                .any(|a| a.target == who && a.def.reactions.iter().any(|r| r.on == aura::On::Moved))
        {
            self.react(who, aura::On::Moved, reaction::Ctx::default());
        }
    }

    /// Abilities that share a modal group (`ablModalGroup`) are toggles,
    /// and only one of them is on for a user at a time. Using one takes off
    /// the lasting effects `who` put on with the others. Using it again on
    /// the unit that already carries its effects takes them off instead,
    /// and the use puts nothing on: `true` then. Every Guard shares one
    /// group, each class's stealth has its own, and so do the location
    /// markers (Phase Walk, Hololocate, High Noon).
    fn switch_modal(&mut self, who: EntityId, def: &AbilityDef, target: Option<EntityId>) -> bool {
        let Some(group) = def.flags.modal_group else {
            return false;
        };
        let members: Vec<AbilityId> = self
            .abilities
            .iter()
            .filter(|d| d.flags.modal_group == Some(group))
            .map(|d| d.id)
            .collect();
        let now = self.now;
        let on = |u: &aura::AuraUse| {
            if u.on_self {
                who
            } else {
                target.unwrap_or(who)
            }
        };
        let again = self.auras.iter().any(|a| {
            a.source == who
                && a.ends > now
                && a.def.from == def.id
                && def
                    .auras
                    .iter()
                    .any(|u| u.aura.id == a.def.id && a.target == on(u))
        });
        let mut cut = false;
        for a in &mut self.auras {
            if a.source == who && a.ends > now && members.contains(&a.def.from) {
                a.ends = now;
                a.cut = true;
                cut = true;
            }
        }
        if cut {
            self.expire_auras(now);
        }
        again
    }

    /// Whether `who` is casting or channelling an ability that goes on
    /// while its user moves (`ablCanCastWhileMoving`).
    pub fn casts_while_moving(&self, who: EntityId) -> bool {
        let Some(d) = self
            .unit(who)
            .and_then(|u| u.caster.activating)
            .and_then(|a| self.abilities.get(a.ability as usize))
        else {
            return false;
        };
        d.flags.cast_while_moving || self.meta(who, d.id, aura::MetaStat::CastWhileMoving) != 0
    }

    /// Whether a step or a jump would break off `ability` if `who` started it
    /// now: it has a cast or channel that does not go on while they move.
    pub fn needs_standing(&self, who: EntityId, ability: AbilityId) -> bool {
        let Some(d) = self.ability(ability) else {
            return false;
        };
        let takes_time = match d.activation {
            None => false,
            Some(Activation::Cast { ms }) => {
                ms as i64 + i64::from(self.meta(who, ability, aura::MetaStat::CastTime)) > 0
            }
            Some(Activation::Channel { .. }) => true,
        };
        takes_time
            && !d.flags.cast_while_moving
            && self.meta(who, ability, aura::MetaStat::CastWhileMoving) == 0
    }

    /// Whether `who` could use `ability` at all now, wherever it is aimed.
    pub fn check_ready(&self, who: EntityId, ability: AbilityId) -> Result<(), Refusal> {
        let u = self.unit(who).ok_or(Refusal::Dead)?;
        if !u.alive() {
            return Err(Refusal::Dead);
        }
        let def = self.ability(ability).ok_or(Refusal::UnknownAbility)?;
        if u.staggered(self.now) && !def.flags.useable_while_stunned {
            return Err(Refusal::Staggered);
        }
        // The client refuses every ability of a silenced user except those
        // marked usable while silenced, whatever kind of attack it is.
        if !def.flags.useable_while_silenced && self.silenced(who) {
            return Err(Refusal::Silenced);
        }
        // Pacify / disarm refuses melee and ranged weapon attacks unless the
        // ability is exempt from silence.
        if def.attack.is_weapon() && !def.flags.useable_while_silenced && self.pacified(who) {
            return Err(Refusal::Silenced);
        }
        if self.ability_locked_by_aura(who, def) {
            return Err(Refusal::Locked);
        }
        if def.flags.requires_grounded && u.airborne {
            return Err(Refusal::NotGrounded);
        }
        if def.flags.requires_cover && !u.in_cover {
            return Err(Refusal::Locked);
        }
        if def.flags.requires_not_in_cover && u.in_cover {
            return Err(Refusal::Locked);
        }
        if u.blocking {
            return Err(Refusal::Blocking);
        }
        if self.rules.dodge && u.dodge.is_some() {
            return Err(Refusal::Busy);
        }
        let idx = slot(self, ability).unwrap();
        if def.on_gcd && self.now < u.gcd_until {
            return Err(Refusal::Gcd);
        }
        if u.caster.activating.is_some() {
            return Err(Refusal::Busy);
        }
        match u.caster.ready_at(idx, self.now) {
            Some(combat::Refused::Cooling { .. }) => return Err(Refusal::Cooling),
            Some(combat::Refused::Locked { .. }) => return Err(Refusal::Locked),
            _ => {}
        }
        if def.charges.is_some_and(|(_, max, _)| max > 1) && self.charges_held(who, idx).0 == 0 {
            return Err(Refusal::Cooling);
        }
        if !u.resource.can_spend(self.cost_of(who, def)) {
            return Err(Refusal::Cost);
        }
        if let Some((kind, n)) = def.stack_cost
            && !u.stacks[kind.index()].can(n)
        {
            return Err(Refusal::Stacks);
        }
        Ok(())
    }

    /// What `def` costs `who` now: its own cost, with its talents' and
    /// passives' changes.
    pub fn cost_of(&self, who: EntityId, def: &AbilityDef) -> Centi {
        if def.cost == 0 {
            return 0;
        }
        let flat = i64::from(self.meta(who, def.id, aura::MetaStat::CostFlat));
        let share = i64::from(1_000 + self.meta(who, def.id, aura::MetaStat::Cost)).max(0);
        ((def.cost + flat) * share / 1_000).max(0)
    }

    /// Why `who` couldn't use `ability` on `target` now, if it couldn't.
    /// The rotation's view and the HUD ask this too, so all three agree.
    pub fn check(
        &self,
        who: EntityId,
        ability: AbilityId,
        target: Option<EntityId>,
    ) -> Result<(), Refusal> {
        self.check_with_los(who, ability, target, None)
    }

    /// Same as [`World::check`], optionally reusing a precomputed line-of-sight
    /// result for `(who, target)` to avoid repeated BVH raycasts per ability.
    pub(crate) fn check_with_los(
        &self,
        who: EntityId,
        ability: AbilityId,
        target: Option<EntityId>,
        los_blocked: Option<bool>,
    ) -> Result<(), Refusal> {
        self.check_ready(who, ability)?;
        let u = self.unit(who).unwrap();
        let def = self.ability(ability).unwrap();
        // A heal's target is the caster or an ally, never an enemy.
        if def.heal.is_some() {
            if def.range == 0 {
                return Ok(());
            }
            let t = target
                .and_then(|t| self.unit(t))
                .filter(|t| t.alive() && !u.opposes(t))
                .ok_or(Refusal::NoTarget)?;
            if !u.reaches(t, def.range) {
                return Err(Refusal::OutOfRange);
            }
            if !self.target_in_arc(u, t, def) {
                return Err(Refusal::OutOfArc);
            }
            if def.flags.requires_line_of_sight
                && los_blocked.unwrap_or_else(|| self.sight_blocked(who, t.id))
            {
                return Err(Refusal::NoLineOfSight);
            }
            return Ok(());
        }
        if def.stealth && !u.stealthed && self.in_combat(who) {
            return Err(Refusal::InCombat);
        }
        // Ground-targeted AoEs validate range against the ground point rather
        // than requiring a selected unit target.
        if matches!(
            def.target_rule,
            TargetRule::GroundAoE | TargetRule::PersistentGround
        ) && matches!(def.aoe, AoE::GroundCircle { .. })
            && target.is_none()
        {
            return Ok(());
        }
        if def.range > 0 {
            let t = target
                .and_then(|t| self.unit(t))
                .filter(|t| t.alive())
                .ok_or(Refusal::NoTarget)?;
            match def.target_rule {
                TargetRule::Enemy if !u.opposes(t) => return Err(Refusal::InvalidTarget),
                TargetRule::Friendly if u.opposes(t) => return Err(Refusal::InvalidTarget),
                _ => {}
            }
            if !u.reaches(t, self.reach_of(who, def)) {
                return Err(Refusal::OutOfRange);
            }
            if u.too_close(t, def.min_range) {
                return Err(Refusal::TooClose);
            }
            if (def.leap || def.pull) && t.in_cover && !def.flags.ignores_cover {
                return Err(Refusal::TargetInCover);
            }
            if t.id != who && !self.target_in_arc(u, t, def) {
                return Err(Refusal::OutOfArc);
            }
            if def.flags.requires_line_of_sight
                && los_blocked.unwrap_or_else(|| self.sight_blocked(who, t.id))
            {
                return Err(Refusal::NoLineOfSight);
            }
        }
        Ok(())
    }

    /// Whether `t` stands in the arc `def` allows in front of `u`
    /// (`ablTargetArc`, turned by `ablTargetArcOffset`). 0 and 360 mean any
    /// direction.
    fn target_in_arc(&self, u: &Unit, t: &Unit, def: &AbilityDef) -> bool {
        let arc = def.target_arc_deg;
        if arc == 0 || arc >= 360 {
            return true;
        }
        let dx = (t.position[0] - u.position[0]) as f32;
        let dy = (t.position[1] - u.position[1]) as f32;
        if dx == 0.0 && dy == 0.0 {
            return true;
        }
        let bearing = dx.atan2(dy).to_degrees().rem_euclid(360.0);
        let center = (u.facing_deg as f32 + f32::from(def.target_arc_offset_deg)).rem_euclid(360.0);
        let mut rel = (bearing - center).rem_euclid(360.0);
        if rel > 180.0 {
            rel -= 360.0;
        }
        rel.abs() <= f32::from(arc) * 0.5 + 1e-3
    }

    /// Whether the world's sight checker says something blocks the line
    /// between `who` and `target`.
    fn sight_blocked(&self, who: EntityId, target: EntityId) -> bool {
        let (Some(a), Some(b)) = (self.unit(who), self.unit(target)) else {
            return false;
        };
        self.sight_to(a, b)
    }

    /// Whether something blocks `from`'s sight of `to`. The line runs from
    /// `from`'s eyes ([`Unit::eye_point`]), and one clear line to any of
    /// `to`'s points ([`Unit::sight_points`]) is enough. Friends and enemies
    /// see a unit in cover by the same rule.
    pub fn sight_to(&self, from: &Unit, to: &Unit) -> bool {
        self.sight_from(from.eye_point(), to)
    }

    /// Whether something blocks every line from the point `from` to `to`.
    fn sight_from(&self, from: [i32; 3], to: &Unit) -> bool {
        self.sight.as_ref().is_some_and(|s| {
            to.sight_points()
                .into_iter()
                .flatten()
                .all(|point| s.blocked(from, point))
        })
    }

    /// Whether something blocks the line between two points.
    fn line_blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
        self.sight.as_ref().is_some_and(|s| s.blocked(from, to))
    }

    /// Whether something stands in the way of a walk between two places on
    /// the ground.
    pub(crate) fn way_blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
        self.line_blocked(
            raised(from, WALK_CLEAR_HEIGHT_CM),
            raised(to, WALK_CLEAR_HEIGHT_CM),
        )
    }

    /// Who `who`'s heal with `ability` goes to. `asked` is the unit it was
    /// aimed at, and without one it is `who`'s own target. As in SWTOR, a
    /// heal with no friendly target heals its caster, so with an enemy, a
    /// dead unit or nothing targeted it goes to `who`. A heal with no reach
    /// always does.
    pub fn heal_recipient(
        &self,
        who: EntityId,
        ability: AbilityId,
        asked: Option<EntityId>,
    ) -> EntityId {
        let Some(me) = self.unit(who) else {
            return who;
        };
        if self.ability(ability).is_some_and(|d| d.range == 0) {
            return who;
        }
        asked
            .or(me.target)
            .filter(|t| self.unit(*t).is_some_and(|u| u.alive() && !me.opposes(u)))
            .unwrap_or(who)
    }

    /// Whether `who` is an enemy of a player or a player's companion.
    fn threatens_players(&self, who: EntityId) -> bool {
        self.unit(who).is_some_and(|u| {
            self.units
                .iter()
                .any(|o| self.is_player_unit(o) && self.opposes(u, o))
        })
    }

    /// Where an aimed ability goes: the target it would strike (`None` for
    /// a self-only ability, or a swing that will strike nothing), or why it
    /// can't be used. A direction never refuses for range: it goes off.
    pub fn check_aim(
        &self,
        who: EntityId,
        ability: AbilityId,
        aim: Aim,
    ) -> Result<Option<EntityId>, Refusal> {
        // A ground-targeted ability is aimed at a point, for heals as for
        // damage: it must be inside the ability's reach and outside its
        // minimum range.
        if let Aim::Ground(pos) = aim {
            self.check_ready(who, ability)?;
            let def = self.ability(ability).unwrap();
            let u = self.unit(who).unwrap();
            let ground_cm = [
                (pos[0] * 100.0).round() as i32,
                (pos[1] * 100.0).round() as i32,
                (pos[2] * 100.0).round() as i32,
            ];
            let reach = self.reach_of(who, def);
            if reach > 0 && !u.reaches_point(ground_cm, reach) {
                return Err(Refusal::OutOfRange);
            }
            if u.too_close_to_point(ground_cm, def.min_range) {
                return Err(Refusal::TooClose);
            }
            return Ok(None);
        }
        // A heal is never aimed: with no reach it goes to the caster, and
        // otherwise to the target asked for (a friendly one: `check` says).
        if self.ability(ability).is_some_and(|d| d.heal.is_some()) {
            if self.ability(ability).unwrap().range == 0 {
                self.check_ready(who, ability)?;
                return Ok(Some(who));
            }
            let asked = match aim {
                Aim::Target(t) => Some(t),
                _ => None,
            };
            let t = self.heal_recipient(who, ability, asked);
            return self.check(who, ability, Some(t)).map(|_| Some(t));
        }
        // Aiming along a direction is the free aim rule's; SWTOR always
        // needs a target, so without it a direction means the target. It does
        // so too for an ability used on friends, which strikes nobody.
        let friendly = self
            .ability(ability)
            .is_some_and(|d| d.target_rule == TargetRule::Friendly);
        let aim = match aim {
            Aim::Facing(_) if !self.rules.free_aim || friendly => Aim::None,
            other => other,
        };
        match aim {
            Aim::Facing(d) => {
                self.check_ready(who, ability)?;
                let def = self.ability(ability).unwrap();
                if def.stealth
                    && !self.unit(who).is_some_and(|u| u.stealthed)
                    && self.in_combat(who)
                {
                    return Err(Refusal::InCombat);
                }
                if def.range == 0 {
                    return Ok(None);
                }
                let reach = self.reach_of(who, def);
                if reach <= 0 {
                    return Ok(None);
                }
                let moves = def.leap || def.pull;
                // Only an enemy in sight counts as being there.
                if let Some(t) = self.along_with_min(who, reach, def.min_range, d) {
                    if moves && !def.flags.ignores_cover && self.unit(t).is_some_and(|u| u.in_cover)
                    {
                        return Err(Refusal::TargetInCover);
                    }
                    return Ok(Some(t));
                }
                // Nobody is there. An attack goes off all the same. A leap and
                // a pull need somebody, and so does an ability that does no
                // damage, such as a taunt.
                if def.goes_on_the_ground() || (!moves && self.does_damage(def)) {
                    Ok(None)
                } else {
                    Err(Refusal::NoTarget)
                }
            }
            Aim::Target(t) => self.check(who, ability, Some(t)).map(|_| Some(t)),
            Aim::Ground(_) => unreachable!("handled above"),
            Aim::None => {
                let t = self.unit(who).and_then(|u| u.target);
                self.check(who, ability, t).map(|_| t)
            }
        }
    }

    /// Whether `def` hurts whoever it strikes: with a hit, with damage over
    /// time, or with something it sets off.
    pub fn does_damage(&self, def: &AbilityDef) -> bool {
        self.does_damage_within(def, 3)
    }

    /// As [`World::does_damage`], following at most `depth` abilities that
    /// use one another.
    fn does_damage_within(&self, def: &AbilityDef, depth: u8) -> bool {
        def.damage > 0
            || def.formula.is_some()
            || !def.follow_ups.is_empty()
            || !def.off_hand.is_empty()
            || def.periodic.is_some_and(|p| !p.is_heal)
            || def
                .auras
                .iter()
                .any(|u| !u.on_self && u.whom.is_none() && self.aura_hurts(&u.aura, depth))
            || def.deeds.iter().any(|(_, d)| self.deed_hurts(d, depth))
    }

    fn aura_hurts(&self, aura: &aura::AuraDef, depth: u8) -> bool {
        !aura.positive
            && (aura.tick.is_some_and(|t| !t.heal)
                || aura
                    .reactions
                    .iter()
                    .flat_map(|r| &r.deeds)
                    .any(|d| self.deed_hurts(d, depth)))
    }

    fn deed_hurts(&self, deed: &aura::Deed, depth: u8) -> bool {
        match deed {
            aura::Deed::Damage(t) => !t.heal,
            aura::Deed::Apply(a) => self.aura_hurts(a, depth),
            aura::Deed::When { then, .. } => self.deed_hurts(then, depth),
            aura::Deed::Execute(id) => {
                depth > 0
                    && self
                        .ability(*id)
                        .is_some_and(|d| self.does_damage_within(d, depth - 1))
            }
            _ => false,
        }
    }

    /// Whether an attack `who` makes now along a direction strikes nobody.
    fn strikes_nobody(
        &mut self,
        who: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        shot: ShotAim,
    ) -> bool {
        if shot.dir.is_none() || !self.does_damage(def) {
            return false;
        }
        if def.aoe == AoE::None {
            return def.range > 0 && target.is_none();
        }
        self.collect_aoe_targets_into(who, def, target, None, shot.dir);
        let nobody = self.scratch.aoe_targets.is_empty();
        self.scratch.aoe_targets.clear();
        nobody
    }

    /// The first opposing unit an attack aimed along `dir` (play space,
    /// any length) would strike within `reach`: in a wide arc for melee, a
    /// narrow line for ranged. Integer maths, so peers agree.
    pub fn along(&self, who: EntityId, reach: i32, dir: [f32; 3]) -> Option<EntityId> {
        self.along_with_min(who, reach, 0, dir)
    }

    fn along_with_min(
        &self,
        who: EntityId,
        reach: i32,
        min_range: i32,
        dir: [f32; 3],
    ) -> Option<EntityId> {
        let me = self.unit(who)?;
        let is_melee = reach <= MELEE_REACH;

        if is_melee {
            // Horizontal aim direction quantized to 1000, ±45° (90° frontal arc),
            // ±250 cm vertical elevation tolerance, and LoS check.
            let len2d = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
            if len2d == 0.0 {
                return None;
            }
            let dx = (dir[0] / len2d * 1_000.0).round() as i64;
            let dy = (dir[1] / len2d * 1_000.0).round() as i64;
            let cos_min: i64 = action::MELEE_ARC_COS_1000;
            let mut best: Option<(i64, EntityId)> = None;
            for u in &self.units {
                if !u.alive() || !me.opposes(u) {
                    continue;
                }
                if (u.position[2] - me.position[2]).abs() > action::MELEE_VERTICAL_TOLERANCE_CM {
                    continue;
                }
                let ox = i64::from(u.position[0] - me.position[0]);
                let oy = i64::from(u.position[1] - me.position[1]);
                let d2 = ox * ox + oy * oy;
                let body = me.body_with(u);
                if !within(d2, reach + body) {
                    continue;
                }
                if min_range > 0 && d2 < i64::from(min_range + body).pow(2) {
                    continue;
                }
                let dot = ox * dx + oy * dy;
                let dist = isqrt(d2);
                if dist > 0 && dot < cos_min * dist {
                    continue;
                }
                if self.sight_to(me, u) {
                    continue;
                }
                if best.is_none_or(|(b, _)| d2 < b) {
                    best = Some((d2, u.id));
                }
            }
            best.map(|(_, id)| id)
        } else {
            // A line in all three dimensions from the shooter's eyes, tested
            // against the enemy's whole body. Positions are at the feet, and
            // the camera looks down at an enemy who stands near, so a line
            // from feet to feet would miss that enemy.
            let line = action::dir_1000(dir);
            if line == [0; 3] {
                return None;
            }
            let mut best: Option<(i64, EntityId)> = None;
            for u in &self.units {
                if !u.alive() || !me.opposes(u) {
                    continue;
                }
                let ox = i64::from(u.position[0] - me.position[0]);
                let oy = i64::from(u.position[1] - me.position[1]);
                let oz = i64::from(u.position[2] - me.position[2]);
                let d2 = ox * ox + oy * oy + oz * oz;
                if !me.reaches(u, reach) || me.too_close(u, min_range) {
                    continue;
                }
                if !action::line_strikes_body(me.position, line, u.position) {
                    continue;
                }
                if self.sight_to(me, u) {
                    continue;
                }
                if best.is_none_or(|(b, _)| d2 < b) {
                    best = Some((d2, u.id));
                }
            }
            best.map(|(_, id)| id)
        }
    }

    pub fn use_ability(
        &mut self,
        who: EntityId,
        ability: AbilityId,
        aim: Aim,
    ) -> Result<(), Refusal> {
        let target = self.check_aim(who, ability, aim)?;
        let ground_cm = match aim {
            Aim::Ground(pos) => Some([
                (pos[0] * 100.0).round() as i32,
                (pos[1] * 100.0).round() as i32,
                (pos[2] * 100.0).round() as i32,
            ]),
            _ => None,
        };
        let mut shot = self.shot_of(who, aim);
        let Some(idx) = self.ability_idx_mut(ability) else {
            return Err(Refusal::UnknownAbility);
        };
        let mut def = self.take_def_scratch(idx);
        let radius_bonus = self.meta(who, def.id, aura::MetaStat::AoeRadius);
        if radius_bonus != 0 {
            def.aoe = add_aoe_radius(def.aoe, radius_bonus);
        }
        // Only an attack goes along a direction.
        let for_friends = def.heal.is_some() || def.target_rule == TargetRule::Friendly;
        if for_friends {
            shot.dir = None;
        }
        let attacks = !for_friends && (def.range > 0 || self.does_damage(&def));
        let hits_nobody = self.strikes_nobody(who, &def, target, shot);
        let mut cast_until;
        // A rest (a channel that restores health) waits for the fight to end.
        if def.regen > 0 && self.in_combat(who) {
            self.restore_def_scratch(def);
            return Err(Refusal::Busy);
        }
        let idx = idx as u32;
        let now = self.now;
        // Talents and passives change its cost, cooldown, cast time and
        // global cooldown.
        let cost = self.cost_of(who, &def);
        let cooldown = (def.cooldown as i64
            + i64::from(self.meta(who, ability, aura::MetaStat::Cooldown)))
        .max(0) as Ms;
        if let Some(Activation::Cast { ms }) = def.activation {
            let cast = ms as i64 + i64::from(self.meta(who, ability, aura::MetaStat::CastTime));
            def.activation = (cast > 0).then_some(Activation::Cast { ms: cast as Ms });
        }
        // Talents shorten or lengthen a channel (`STAT_abl_time_channeling`).
        if let Some(Activation::Channel {
            interval,
            ticks,
            ms,
            at_once,
        }) = def.activation
        {
            let change = i64::from(self.meta(who, ability, aura::MetaStat::ChannelTime));
            if change != 0 {
                let ms = (ms as i64 + change).max(0) as Ms;
                let ticks = ms
                    .checked_div(interval)
                    .map_or(ticks, |n| n as u32 + u32::from(at_once));
                def.activation = Some(Activation::Channel {
                    interval,
                    ticks: ticks.max(1),
                    ms,
                    at_once,
                });
            }
        }
        let gcd_change = i64::from(self.meta(who, ability, aura::MetaStat::Gcd));
        let charged = def.charges.filter(|(_, max, _)| *max > 1);
        let held = self.charges_held(who, idx);
        // The abilities it shares a cooldown timer with (Shiv and Veiled
        // Strike): its cooldown holds them too.
        let sharing: Vec<u32> = if def.shared_timers.is_empty() {
            vec![]
        } else {
            self.abilities
                .iter()
                .enumerate()
                .filter(|&(j, d)| {
                    j as u32 != idx
                        && d.shared_timers
                            .iter()
                            .any(|t| def.shared_timers.contains(t))
                })
                .map(|(j, _)| j as u32)
                .collect()
        };
        // A modal toggle used again comes off at once, with no cast bar
        // (inferred: macrobinoculars and mounts end on a second use).
        let toggled_off = self.switch_modal(who, &def, target);
        if toggled_off {
            def.activation = None;
        }
        let eff_pace = self.effective_pace(who);
        if attacks {
            self.drop_waiting_swings(who);
        }
        let light_heavy = self.rules.light_heavy;
        let u = self.unit_mut(who).unwrap();
        // Light attack weaving: using a GCD ability cleanly cancels
        // Light Attack follow-through recovery and heavy charging on the same tick.
        if light_heavy {
            u.light_recovery_until = 0;
            u.heavy_charge_started_at = None;
        }
        // Alacrity does not shorten an ability that ignores it
        // (`ablIgnoreAlacrity`: the 15 second rests, Force Barrier).
        let pace = if def.flags.ignore_alacrity {
            100
        } else {
            eff_pace
        };
        // The cast first: its own check would see the cooldown as running.
        cast_until = None;
        if let Some(act) = def.activation {
            if u.caster
                .start(now, idx, target.map(|t| t.0), act, def.interruptible, pace)
                .is_err()
            {
                self.restore_def_scratch(def);
                return Err(Refusal::Busy);
            }
            u.cast_origin = Some(u.position);
            u.cast_ground = ground_cm;
            u.cast_shot = shot;
            u.cast_pushed_ms = 0;
            cast_until = u.caster.activating.map(|a| a.ends);
        }
        if attacks {
            // An area around its user goes in no direction.
            let directed = def.range > 0 || matches!(def.aoe, AoE::Cone { .. });
            u.free_shot = shot.dir.filter(|_| directed && target.is_none());
        }
        u.resource.spend(cost);
        if let Some((kind, n)) = def.stack_cost {
            u.stacks[kind.index()].spend(n);
        }
        if let Some((kind, n)) = def.stack_gain
            && !hits_nobody
        {
            u.stacks[kind.index()].add(n);
        }
        if def.on_gcd {
            // Alacrity shortens the cooldown in tenths of a second, so a
            // 7.15% gain is the first that reaches 1.4 s rather than 1.399 s.
            let gcd = combat::gcd_at_pace(pace) as i64 + gcd_change;
            if gcd > 0 {
                u.gcd_until = now + gcd as Ms;
            }
        }
        if let Some((_, _, recharge)) = charged {
            // One charge spent; it starts coming back if it was not already.
            let (n, next) = held;
            let next = if next == 0 && recharge > 0 {
                now + combat::paced(recharge, pace)
            } else {
                next
            };
            u.charges.retain(|(a, _, _)| *a != idx);
            u.charges.push((idx, n.saturating_sub(1), next));
        } else if cooldown > 0 {
            u.caster.start_cooldown(idx, now, cooldown, pace);
            let ready = now + combat::paced(cooldown, pace);
            for &j in &sharing {
                u.caster.hold_cooldown(j, ready);
            }
        }
        self.events.push(Event::Used {
            by: who,
            ability,
            at: now,
        });
        self.react(
            who,
            aura::On::AbilityUsed,
            reaction::Ctx {
                other: target,
                ability: Some(ability),
                critical: false,
                refresh: false,
                hit_nobody: hits_nobody,
            },
        );
        if def.stealth {
            let next = !self.unit(who).is_some_and(|u| u.stealthed);
            self.set_stealth(who, next);
        } else if def.flags.breaks_stealth || def.damage > 0 {
            // An ability marked `ablBreaksStealth` ends its user's stealth
            // when used, whether it harms or heals. So does any damaging
            // attack, though Backstab and Eviscerate lack the mark
            // (inferred).
            self.set_stealth(who, false);
        }
        // A defensive cooldown without effect records goes on as an aura
        // on its user, as the records' own guards do.
        if let Some(g) = def.guard {
            let aura = g.aura(def.id);
            self.apply_aura(who, who, &aura);
            self.events.push(Event::Guarded {
                who,
                ability,
                until: now + g.ms,
            });
        }
        if matches!(def.activation, Some(Activation::Channel { .. })) {
            for u in def
                .auras
                .iter()
                .filter(|u| u.aura.channel_bound && u.on_self)
            {
                self.apply_aura(who, who, &u.aura);
            }
        }
        if attacks {
            self.start_sweep(who, &def, 100, target);
        }
        if def.activation.is_none() && !toggled_off {
            if self.rules.free_aim && World::is_action_melee_cleave(&def, aim) {
                if let Aim::Facing(dir) = aim {
                    let reach = self.reach_of(who, &def);
                    let (targets, count) =
                        self.melee_cleave_targets(who, reach, def.min_range, dir);
                    if count == 0 {
                        self.land_inner_scaled(who, &def, None, true, 100, shot);
                    } else {
                        for i in 0..count {
                            self.spare_from_sweep(who, targets[i]);
                            let scale = if i == 0 { 100 } else { self.cleave_pct() };
                            // Only the first target can be a headshot.
                            let shot = if i == 0 { shot } else { shot.without_head() };
                            self.land_inner_scaled(who, &def, targets[i], i == 0, scale, shot);
                        }
                    }
                }
            } else {
                self.launch(who, &def, target, ground_cm, shot);
            }
            if attacks {
                self.swing_on(who, &def);
            }
        }
        // An area that needs a target and has none lands nowhere.
        let nowhere = shot.dir.is_some() && target.is_none() && def.lands_on_its_target();
        // A telegraph warns the player, so the player's own casts and those
        // of allies give none.
        if let Some(until) = cast_until
            && !nowhere
            && self.threatens_players(who)
        {
            if let Some(center) = self.ground_center_of(who, &def, target, ground_cm) {
                let radius_cm = match def.aoe {
                    AoE::GroundCircle { radius_cm, .. } => radius_cm,
                    _ => def.ground_reticule_cm,
                };
                self.events.push(Event::Telegraph {
                    by: who,
                    ability,
                    kind: TelegraphKind::GroundArea,
                    center,
                    radius_cm,
                    until,
                });
            } else if let AoE::Cone { range_cm, .. } = def.aoe {
                let center = self.unit(who).map_or([0, 0, 0], |u| u.position);
                self.events.push(Event::Telegraph {
                    by: who,
                    ability,
                    kind: TelegraphKind::ConeArea,
                    center,
                    radius_cm: range_cm,
                    until,
                });
            } else if let AoE::Sphere { radius_cm, .. } = def.aoe {
                let center = if def.range > 0 {
                    target
                        .and_then(|t| self.unit(t))
                        .map(|u| u.position)
                        .or_else(|| self.unit(who).map(|u| u.position))
                        .unwrap_or([0, 0, 0])
                } else {
                    self.unit(who).map_or([0, 0, 0], |u| u.position)
                };
                self.events.push(Event::Telegraph {
                    by: who,
                    ability,
                    kind: TelegraphKind::GroundArea,
                    center,
                    radius_cm,
                    until,
                });
            } else {
                // Yellow sparks tell the player to block, and red sparks to
                // bash, so each needs its own rule.
                let kind = if self.rules.block && def.defence == Defence::Staggers {
                    Some(TelegraphKind::YellowSparks)
                } else if self.rules.bash && def.interruptible {
                    Some(TelegraphKind::RedSparks)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    let center = self.unit(who).map_or([0, 0, 0], |u| u.position);
                    self.events.push(Event::Telegraph {
                        by: who,
                        ability,
                        kind,
                        center,
                        radius_cm: def.range,
                        until,
                    });
                }
            }
        }
        self.restore_def_scratch(def);
        Ok(())
    }

    /// Damage `who` took pushes its cast back. Only a cast whose ability
    /// uses pushback (`ablUsesSpellPushback`) moves, by
    /// [`CAST_PUSHBACK_MS`] a hit up to [`CAST_PUSHBACK_LIMIT_MS`] in all.
    /// Cover stops it: taking cover sets the pushback stat
    /// (`STAT_abl_time_pushback_modifier_percentage`) to 1.0, and so do
    /// Psychic Barrier, Polarity Shift and the like, which the sim reads as
    /// the stat's share of each push taken away.
    fn push_back_cast(&mut self, who: EntityId) {
        let Some(u) = self.unit(who) else { return };
        let Some(act) = u.caster.activating else {
            return;
        };
        // Its own talents may resist pushback (`STAT_abl_time_pushback_modifier_percentage`).
        let own = self
            .abilities
            .get(act.ability as usize)
            .map_or(0, |d| self.meta(who, d.id, aura::MetaStat::PushbackResist));
        let resist = (self.aura_stat(who, aura::Stat::PushbackResist) + own).clamp(0, 1_000);
        let flagged = self
            .abilities
            .get(act.ability as usize)
            .is_some_and(|d| d.flags.uses_pushback);
        // Cover stops pushback only by the old flat rule; a unit with the
        // game's cover aura gets the pushback stat from it when its talent
        // grants it.
        let cover_stops = u.in_cover && u.cover_aura.is_none();
        if !matches!(act.activation, Activation::Cast { .. }) || !flagged || cover_stops {
            return;
        }
        let push = (CAST_PUSHBACK_MS * (1_000 - resist) as Ms / 1_000)
            .min(CAST_PUSHBACK_LIMIT_MS.saturating_sub(u.cast_pushed_ms));
        if push == 0 {
            return;
        }
        let u = self.unit_mut(who).unwrap();
        if let Some(a) = u.caster.activating.as_mut() {
            a.ends = a.ends.saturating_add(push);
            u.cast_pushed_ms += push;
        }
    }

    /// `def`'s threat multiplier with its talents' change
    /// (`STAT_cbt_threat_generated_modifier_percentage`).
    fn threat_multiplier_of(&self, who: EntityId, def: &AbilityDef) -> i32 {
        let pct = self.meta(who, def.id, aura::MetaStat::Threat);
        if pct == 0 {
            def.threat_multiplier
        } else {
            (def.threat_multiplier * (1_000 + pct) / 1_000).max(0)
        }
    }

    /// `who`'s reach with `def` now, in cm: its range with its talents'
    /// change (`STAT_abl_range_max`). The bodies' radius comes on top of it
    /// ([`Unit::reaches`]).
    pub fn reach_of(&self, who: EntityId, def: &AbilityDef) -> i32 {
        if def.range == 0 {
            return 0;
        }
        (def.range + self.meta(who, def.id, aura::MetaStat::Range)).max(0)
    }

    /// The charges `who` holds of the ability at `idx` (`AbilityDef::charges`)
    /// and when the next comes back (0: none coming).
    pub fn charges_held(&self, who: EntityId, idx: u32) -> (u32, Ms) {
        let initial = self
            .abilities
            .get(idx as usize)
            .and_then(|d| d.charges)
            .map_or(0, |(initial, _, _)| initial);
        self.unit(who)
            .and_then(|u| u.charges.iter().find(|(a, _, _)| *a == idx))
            .map_or((initial, 0), |&(_, n, next)| (n, next))
    }

    /// The charges `who` holds of `ability`, and the most it can, when it
    /// holds more than one.
    pub fn ability_charges(&self, who: EntityId, ability: AbilityId) -> Option<(u32, u32)> {
        let idx = slot(self, ability)?;
        let (_, max, _) = self.abilities[idx as usize].charges.filter(|c| c.1 > 1)?;
        Some((self.charges_held(who, idx).0, max))
    }

    /// Gives (or takes) `n` charges of `ability` to `who`
    /// (`ModifyAbilityCharges`); an ability holding a single charge has its
    /// cooldown finished by a charge given.
    pub fn add_ability_charges(&mut self, who: EntityId, ability: AbilityId, n: i32) {
        let Some(idx) = slot(self, ability) else {
            return;
        };
        let def = &self.abilities[idx as usize];
        match def.charges.filter(|c| c.1 > 1) {
            Some((_, max, recharge)) => {
                let (held, next) = self.charges_held(who, idx);
                let now = self.now;
                let n = (i64::from(held) + i64::from(n)).clamp(0, i64::from(max)) as u32;
                let next = if n >= max {
                    0
                } else if next == 0 && recharge > 0 {
                    now + recharge
                } else {
                    next
                };
                if let Some(u) = self.unit_mut(who) {
                    u.charges.retain(|(a, _, _)| *a != idx);
                    u.charges.push((idx, n, next));
                }
            }
            None if n > 0 => self.move_cooldown(who, ability, None),
            None => {}
        }
    }

    /// Moves `who`'s recharge of `ability` on by `ms` (`ModifyRechargeTime`):
    /// the next charge of one with several, else its cooldown.
    pub fn move_recharge(&mut self, who: EntityId, ability: AbilityId, ms: i64) {
        let Some(idx) = slot(self, ability) else {
            return;
        };
        if self.abilities[idx as usize]
            .charges
            .is_some_and(|c| c.1 > 1)
        {
            let now = self.now;
            if let Some(u) = self.unit_mut(who)
                && let Some(e) = u.charges.iter_mut().find(|(a, _, _)| *a == idx)
                && e.2 > 0
            {
                e.2 = (e.2 as i64 + ms).max(now as i64) as Ms;
            }
        } else {
            self.move_cooldown(who, ability, Some(ms));
        }
    }

    /// Charges coming back as their recharge runs out.
    fn recharge(&mut self, now: Ms) {
        let abilities = &self.abilities;
        for u in &mut self.units {
            for e in &mut u.charges {
                let def = abilities.get(e.0 as usize);
                let (max, recharge) = def
                    .and_then(|d| d.charges)
                    .map_or((0, 0), |(_, max, r)| (max, r));
                let pace = if def.is_some_and(|d| d.flags.ignore_alacrity) {
                    100
                } else {
                    u.pace
                };
                while e.2 > 0 && now >= e.2 {
                    e.1 = (e.1 + 1).min(max);
                    e.2 = if e.1 < max && recharge > 0 {
                        e.2 + combat::paced(recharge, pace)
                    } else {
                        0
                    };
                }
            }
        }
    }

    /// An ability goes off: at once, or (a projectile) when it arrives.
    fn launch(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        ground_cm: Option<[i32; 3]>,
        shot: ShotAim,
    ) {
        if let (Some(travel), Some(t)) = (def.travel, target)
            && t != by
            && let (Some(me), Some(to)) = (self.unit(by), self.unit(t))
        {
            let at = self.now + travel.flight(isqrt(dist2(me.position, to.position)));
            if at > self.now {
                let from = me.eye_point();
                let flight = Flight {
                    at,
                    by,
                    ability: def.id,
                    target: t,
                    shot,
                    from,
                    clear: !self.sight_from(from, to),
                    shooter: Shooter::of(me, def.id),
                };
                self.flights.push(flight);
                return;
            }
        }
        self.land_with_ground(by, def, target, ground_cm, shot);
    }

    /// Whether `f` arrives at its target. It ends on the way when the target
    /// is gone from the world, when the target is more than [`SHOT_MAX_CM`]
    /// from where it was launched, and when something now stands on a line
    /// that was clear at the launch.
    fn flight_arrives(&self, f: &Flight) -> bool {
        self.unit(f.target).is_some_and(|t| {
            within(dist2(f.from, t.position), SHOT_MAX_CM)
                && !(f.clear && self.sight_from(f.from, t))
        })
    }

    /// Strikes in flight that have arrived land, in the order they were
    /// sent. They land though their shooter is dead by now. For a shooter
    /// that is gone from the world, a dead stand-in with its numbers makes
    /// the strike.
    fn land_flights(&mut self, now: Ms) {
        if self.flights.is_empty() {
            return;
        }
        let mut due = std::mem::take(&mut self.scratch.flights_due);
        due.clear();
        self.flights.retain(|f| {
            if f.at <= now {
                due.push(f.clone());
                false
            } else {
                true
            }
        });
        for f in due.drain(..) {
            if !self.flight_arrives(&f) {
                self.events.push(Event::Whiffed {
                    by: f.by,
                    ability: f.ability,
                });
                continue;
            }
            let Some(idx) = self.ability_idx_mut(f.ability) else {
                continue;
            };
            let gone = self.unit(f.by).is_none();
            if gone {
                self.units.push(f.shooter.stand_in(f.by, f.ability));
            }
            let def = self.take_def_scratch(idx);
            self.land_with_ground(f.by, &def, Some(f.target), None, f.shot);
            self.restore_def_scratch(def);
            if gone {
                self.units.retain(|u| u.id != f.by);
            }
        }
        self.scratch.flights_due = due;
    }

    /// Finds whom `def`'s area strikes. `dir` is the direction an attack was
    /// made along ([`ShotAim::dir`]).
    fn collect_aoe_targets_into(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        primary: Option<EntityId>,
        ground_cm: Option<[i32; 3]>,
        dir: Option<[i32; 3]>,
    ) {
        self.scratch.aoe_targets.clear();
        let Some(me_idx) = self.unit_idx(by) else {
            return;
        };
        let me_pos = self.units[me_idx].position;
        let me_alignment = self.units[me_idx].alignment;
        let me_facing_deg = self.units[me_idx].facing_deg;
        let allied = def.heal.is_some() || matches!(def.target_rule, TargetRule::Friendly);
        let valid = |u: &Unit| {
            if allied {
                !me_alignment.opposes(u.alignment) && u.alignment != Alignment::Crowd
            } else {
                me_alignment.opposes(u.alignment)
            }
        };
        let primary_pos = primary.and_then(|t| self.unit(t)).map(|u| u.position);
        // A direction counts only when no target gives a place.
        let dir = dir.filter(|_| primary_pos.is_none());
        if let Some([x, y, z]) = dir {
            // An area around a target needs one. Without it, the area must
            // not go off around its user.
            if def.lands_on_its_target() && ground_cm.is_none() {
                return;
            }
            // A cone lies flat, so one aimed more than 60 degrees up or down
            // goes over everybody's head or into the floor.
            if matches!(def.aoe, AoE::Cone { .. }) && z * z > 3 * (x * x + y * y) {
                return;
            }
        }
        match def.aoe {
            AoE::None => {
                if let Some(p) = primary {
                    self.scratch.aoe_targets.push(p);
                }
            }
            AoE::Sphere {
                radius_cm,
                max_targets,
            } => {
                let center = primary_pos.unwrap_or(me_pos);
                let r2 = i64::from(radius_cm).pow(2);
                let list = &mut self.scratch.aoe_candidates;
                list.clear();
                for u in &self.units {
                    if u.alive() && valid(u) {
                        let d2 = dist2(u.position, center);
                        if d2 <= r2 {
                            list.push((d2, u.id));
                        }
                    }
                }
                list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                list.truncate(usize::from(max_targets.max(1)));
                self.scratch
                    .aoe_targets
                    .extend(list.iter().map(|&(_, id)| id));
                list.clear();
            }
            AoE::GroundCircle {
                radius_cm,
                max_targets,
            } => {
                let center = ground_cm.or(primary_pos).unwrap_or(me_pos);
                let r2 = i64::from(radius_cm).pow(2);
                let list = &mut self.scratch.aoe_candidates;
                list.clear();
                for u in &self.units {
                    if u.alive() && valid(u) {
                        let d2 = dist2(u.position, center);
                        if d2 <= r2 {
                            list.push((d2, u.id));
                        }
                    }
                }
                list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                list.truncate(usize::from(max_targets.max(1)));
                self.scratch
                    .aoe_targets
                    .extend(list.iter().map(|&(_, id)| id));
                list.clear();
            }
            AoE::Cone {
                range_cm,
                half_arc_deg,
                max_targets,
            } => {
                let dir_vec = primary_pos
                    .map(|p| [(p[0] - me_pos[0]) as f32, (p[1] - me_pos[1]) as f32])
                    .or(dir.map(|d| [d[0] as f32, d[1] as f32]))
                    .filter(|v| v[0] * v[0] + v[1] * v[1] > 1.0)
                    .unwrap_or_else(|| {
                        let rad = (me_facing_deg as f32).to_radians();
                        [rad.sin(), rad.cos()]
                    });
                let len = (dir_vec[0] * dir_vec[0] + dir_vec[1] * dir_vec[1]).sqrt();
                let (fx, fy) = (dir_vec[0] / len, dir_vec[1] / len);
                let cos_min = (f32::from(half_arc_deg).to_radians()).cos();
                let r2 = i64::from(range_cm).pow(2);
                let list = &mut self.scratch.aoe_candidates;
                list.clear();
                for u in &self.units {
                    if !u.alive() || !valid(u) {
                        continue;
                    }
                    let ox = (u.position[0] - me_pos[0]) as i64;
                    let oy = (u.position[1] - me_pos[1]) as i64;
                    let d2 = ox * ox + oy * oy;
                    if d2 > r2 {
                        continue;
                    }
                    if d2 == 0 {
                        list.push((0, u.id));
                        continue;
                    }
                    let d = (d2 as f32).sqrt();
                    let dot = (ox as f32 * fx + oy as f32 * fy) / d;
                    if dot >= cos_min {
                        list.push((d2, u.id));
                    }
                }
                list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                list.truncate(usize::from(max_targets.max(1)));
                self.scratch
                    .aoe_targets
                    .extend(list.iter().map(|&(_, id)| id));
                list.clear();
            }
        }
    }

    fn land_with_ground(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        ground_cm: Option<[i32; 3]>,
        shot: ShotAim,
    ) {
        if def.target_rule == TargetRule::PersistentGround
            && let AoE::GroundCircle {
                radius_cm,
                max_targets,
            } = def.aoe
            && def.ground_duration_ms > 0
        {
            let me_pos = self.unit(by).map_or([0, 0, 0], |u| u.position);
            let primary_pos = target.and_then(|t| self.unit(t)).map(|u| u.position);
            let center = ground_cm.or(primary_pos).unwrap_or(me_pos);
            let interval = if def.ground_interval_ms > 0 {
                def.ground_interval_ms.max(TICK)
            } else {
                def.ground_duration_ms.max(TICK)
            };
            let (tick_amount, is_heal) = if let Some(p) = def.periodic {
                (p.tick_amount, p.is_heal)
            } else if let Some(h) = def.heal {
                let caster_stats = self.unit(by).map_or(Stats::PLAYER, |u| u.stats);
                let amt = resolve::ability_healing(
                    h.coefficient,
                    h.share.0,
                    h.share.1,
                    caster_stats.bonus_healing as f32 / 100.0,
                    h.standard_health,
                    500,
                );
                (amt, true)
            } else if def.damage > 0 {
                (
                    self.unit(by).map_or(def.damage, |u| u.damage_of(def)),
                    false,
                )
            } else if let Some(t) = def.auras.iter().find_map(|u| u.aura.tick) {
                (t.amount, t.heal)
            } else {
                (0, false)
            };
            let zone = GroundZone {
                ability: def.id,
                source: by,
                center,
                radius_cm,
                max_targets,
                tick_amount,
                interval_ms: interval,
                next_tick: self.now + interval,
                ends: self.now + def.ground_duration_ms,
                attack: def.attack,
                damage_type: def.damage_type,
                can_crit: def.can_crit,
                is_heal,
            };
            self.collect_circle_targets_into(
                by,
                center,
                radius_cm,
                max_targets,
                def.heal.is_some(),
            );
            // An attack along a direction builds nothing when it hits nobody.
            let builds =
                def.builds > 0 && (shot.dir.is_none() || !self.scratch.aoe_targets.is_empty());
            if def.damage > 0 || def.heal.is_some() {
                if self.scratch.aoe_targets.is_empty() {
                    if builds && let Some(u) = self.unit_mut(by) {
                        u.gain_resource(def.builds);
                    }
                } else {
                    let mut targets = std::mem::take(&mut self.scratch.aoe_targets);
                    for (i, &t) in targets.iter().enumerate() {
                        self.land_inner(by, def, Some(t), i == 0, shot);
                    }
                    targets.clear();
                    if targets.capacity() >= self.scratch.aoe_targets.capacity() {
                        self.scratch.aoe_targets = targets;
                    }
                }
            } else if def.periodic.is_some() {
                if builds && let Some(u) = self.unit_mut(by) {
                    u.gain_resource(def.builds);
                }
                self.apply_ground_zone_tick(zone);
            } else if builds && let Some(u) = self.unit_mut(by) {
                u.gain_resource(def.builds);
            }
            self.ground_zones.push(zone);
            return;
        }
        if def.aoe != AoE::None {
            self.collect_aoe_targets_into(by, def, target, ground_cm, shot.dir);
            if self.scratch.aoe_targets.is_empty() {
                // An attack along a direction builds nothing when it hits
                // nobody.
                if def.builds > 0
                    && shot.dir.is_none()
                    && let Some(u) = self.unit_mut(by)
                {
                    u.gain_resource(def.builds);
                }
                self.events.push(Event::Whiffed {
                    by,
                    ability: def.id,
                });
                return;
            }
            let mut targets = std::mem::take(&mut self.scratch.aoe_targets);
            for (i, &t) in targets.iter().enumerate() {
                self.land_inner(by, def, Some(t), i == 0, shot);
            }
            targets.clear();
            if targets.capacity() >= self.scratch.aoe_targets.capacity() {
                self.scratch.aoe_targets = targets;
            }
            return;
        }
        self.land_inner(by, def, target, true, shot);
    }

    /// An ability's strikes after its first (`AbilityDef::follow_ups`), on
    /// the same target: each rolls to hit and crit on its own and is cut by
    /// the target's guard, until the target falls. A unit with its own
    /// amount for the ability scales them as its first strike is scaled. The
    /// off-hand strikes come last. Answers whether any of them landed.
    fn follow_up_strikes(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        damage_scale_pct: i64,
        gain: AimGain,
        rolled: Option<RolledBlows>,
    ) -> bool {
        let mut landed = false;
        let mut attacker = self.effective_stats(by, def.attack);
        gain.apply(&mut attacker);
        for i in 0..def.follow_ups.len() {
            if !follow_up_lands(i, rolled) {
                continue;
            }
            if !self.unit(t).is_some_and(|u| u.alive()) {
                return landed;
            }
            landed |= self.follow_up_strike(by, t, def, i, damage_scale_pct, &attacker, rolled);
        }
        landed | self.off_hand_strikes(by, t, def, damage_scale_pct, gain)
    }

    /// Strike `i` of `AbilityDef::follow_ups` on `t`. Answers whether it
    /// landed.
    #[allow(clippy::too_many_arguments)]
    fn follow_up_strike(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        i: usize,
        damage_scale_pct: i64,
        attacker: &Stats,
        rolled: Option<RolledBlows>,
    ) -> bool {
        let mut damage = self.follow_up_amount(by, def, i, def.follow_ups[i]);
        if let Some(r) = rolled.filter(|r| i + 1 < r.most as usize) {
            damage = r.share(damage);
        }
        if damage_scale_pct != 100 {
            damage = damage * damage_scale_pct / 100;
        }
        self.extra_strike(by, t, def, attacker, damage)
    }

    /// Rolls how many blows `def`'s swing lands this time. Every number from
    /// the fewest to the most is as likely as any other (inferred). An
    /// ability that always lands the same number rolls nothing.
    fn roll_blows(&mut self, def: &AbilityDef) -> Option<RolledBlows> {
        let (fewest, most) = def.blows?;
        let fewest = fewest.max(1);
        if fewest >= most {
            return None;
        }
        let span = u64::from(most - fewest) + 1;
        let count = fewest + (self.rng.next_u64() % span) as u32;
        Some(RolledBlows { count, most })
    }

    /// A dual-wielder's off-hand strikes: each rolls to hit on its own, at
    /// the off-hand accuracy penalty, whether the main hand hit or not.
    /// Answers whether any of them landed.
    fn off_hand_strikes(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        damage_scale_pct: i64,
        gain: AimGain,
    ) -> bool {
        let mut landed = false;
        if def.off_hand.is_empty() {
            return landed;
        }
        let mut attacker = self.effective_stats(by, def.attack);
        attacker.surge += self.meta(by, def.id, aura::MetaStat::CritDamage);
        gain.apply(&mut attacker);
        let off_hand = Stats {
            accuracy: attacker.accuracy - OFF_HAND_ACCURACY_CUT,
            ..attacker
        };
        for f in &def.off_hand {
            if !self.unit(t).is_some_and(|u| u.alive()) {
                return landed;
            }
            let roll = (self.rng.next_u64() % 1001) as i32;
            let mut damage = f.amount(0, roll);
            if damage_scale_pct != 100 {
                damage = damage * damage_scale_pct / 100;
            }
            landed |= self.extra_strike(by, t, def, &off_hand, damage);
        }
        landed
    }

    /// What an attack still does when its first strike did not land. A ranged
    /// attack fires the rest of its shots, each with its own roll. Shots that
    /// wait to be asked for stay waiting. Of any other attack only the off
    /// hand still strikes. One of these strikes can be the headshot, or defeat
    /// the target.
    fn strikes_after_a_miss(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        damage_scale_pct: i64,
        gain: AimGain,
        rolled: Option<RolledBlows>,
    ) {
        let ranged = def.attack == Attack::Ranged;
        if ranged && self.lands_one_swing(by, def) {
            return;
        }
        let before = self.unit(t).map_or(0, |u| u.hp);
        let landed = if ranged {
            self.follow_up_strikes(by, t, def, damage_scale_pct, gain, rolled)
        } else {
            self.off_hand_strikes(by, t, def, damage_scale_pct, gain)
        };
        if landed && gain.headshot {
            self.events.push(Event::Headshot { by, on: t });
        }
        if ranged && landed {
            self.first_shot_landed(by, t, before);
        }
        if landed && !self.unit(t).is_some_and(|u| u.alive()) {
            self.falls(t, by);
        }
    }

    /// The first shot of `by` that lands on `t` does what an attack's first
    /// strike would have done for being hurt at all. `before` is the health
    /// that `t` had before the shot.
    fn first_shot_landed(&mut self, by: EntityId, t: EntityId, before: Centi) {
        let by_player = self.unit(by).is_some_and(|u| self.is_player_unit(u));
        let on_player = self.unit(t).is_some_and(|u| self.is_player_unit(u));
        if by_player
            && !on_player
            && let Some(u) = self.unit_mut(t)
        {
            u.engaged_by_player = true;
        }
        if self.unit(t).is_some_and(|u| u.hp < before) {
            self.break_on_damage(t);
            if self.unit(t).is_some_and(|u| u.alive()) {
                self.set_stealth(t, false);
                self.push_back_cast(t);
            }
        }
    }

    /// What `t`'s cover adds to its defense against `def`, on top of its
    /// auras. SWTOR defends a unit in cover only through its own cover
    /// record, which counts for ranged attacks from every side. A player's
    /// record is [`Unit::cover_aura`], so nothing is added here for a player.
    /// Any other unit has the +20% of [`COVER_RANGED_DEFENCE`]. An attack
    /// that ignores cover (`effIgnoresCover`) meets neither, so what the
    /// cover aura gives is taken off again.
    fn cover_defence(&self, t: EntityId, def: &AbilityDef) -> i32 {
        let Some(u) = self.unit(t).filter(|u| u.in_cover) else {
            return 0;
        };
        if def.attack != Attack::Ranged {
            return 0;
        }
        if def.flags.ignores_cover {
            return -self
                .auras
                .iter()
                .filter(|a| a.target == t && a.def.cover && a.ends > self.now)
                .flat_map(|a| {
                    a.def
                        .stats
                        .iter()
                        .map(move |(s, v)| (*s, *v * a.stacks as i32))
                })
                .filter(|(s, _)| *s == aura::Stat::Defence(Attack::Ranged))
                .map(|(_, v)| v)
                .sum::<i32>();
        }
        let player = self.is_player_unit(u) && u.master.is_none() && u.companion_brain.is_none();
        if player { 0 } else { COVER_RANGED_DEFENCE }
    }

    /// `t` blocks a strike of `amount` with `def`, if it can: what gets
    /// through, and whether the block was perfect. `None` when the strike is
    /// not blocked. A guard that `t` cannot pay for breaks.
    fn block_strike(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        amount: Centi,
    ) -> Option<(Centi, bool)> {
        if !self.rules.block || !self.unit(t).is_some_and(|u| u.blocking) {
            return None;
        }
        let is_weapon = self.action_blockable(def)?;
        let in_front = match (self.unit(t), self.unit(by)) {
            (Some(def_u), Some(att_u)) => {
                action::in_frontal_arc(def_u.position, def_u.facing_deg, att_u.position, 90)
            }
            _ => true,
        };
        if !in_front {
            return None;
        }
        let now = self.now;
        let perfect = self
            .unit(t)
            .is_some_and(|u| action::is_perfect_block(u, now));
        if !self.pay_for_blocked_hit(t, perfect) {
            self.events.push(Event::GuardBroken { who: t, by });
            return None;
        }
        let through_pct = if perfect {
            action::PERFECT_BLOCK_THROUGH_PCT
        } else if is_weapon {
            action::BLOCK_WEAPON_THROUGH_PCT
        } else {
            action::BLOCK_FORCE_TECH_THROUGH_PCT
        };
        Some((amount * through_pct / 100, perfect))
    }

    /// One strike after an ability's first hit on the same target (a
    /// follow-up or an off-hand strike), rolled on its own. A target that
    /// blocks also blocks each shot of a ranged attack by itself (inferred).
    /// Answers whether it landed.
    fn extra_strike(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        attacker: &Stats,
        damage: Centi,
    ) -> bool {
        self.rouse(t);
        let mut target = self.effective_stats(t, def.attack);
        target.defence += self.cover_defence(t, def);
        let pen = self
            .meta(by, def.id, aura::MetaStat::ArmorPen)
            .clamp(0, 1_000);
        if pen > 0 {
            target.armour = target.armour * (1_000 - pen) / 1_000;
        }
        let strike = Strike {
            attack: def.attack,
            damage_type: def.damage_type,
            damage,
            can_crit: def.can_crit,
            periodic: false,
        };
        let (amount, critical, shielded) =
            match resolve::resolve(strike, attacker, &target, &mut self.rng) {
                Outcome::Hit {
                    amount,
                    critical,
                    shielded,
                } => (amount, critical, shielded),
                Outcome::Defended { missed } => {
                    self.events.push(Event::Defended {
                        by,
                        on: t,
                        ability: def.id,
                        how: self.avoided_how(t, def.attack, missed),
                    });
                    return false;
                }
                Outcome::Resisted => {
                    self.events.push(Event::Resisted {
                        by,
                        on: t,
                        ability: def.id,
                    });
                    return false;
                }
            };
        let now = self.now;
        let taunted = self.unit(by).and_then(|u| u.taunted_by);
        let amount = match taunted {
            Some((on, until)) if now < until && on != t => amount * (100 - TAUNT_DAMAGE_CUT) / 100,
            _ => amount,
        };
        let mut scaled = self.aura_scaled_damage(by, t, amount, def.attack, def.damage_type);
        let block = if def.attack == Attack::Ranged {
            self.block_strike(by, t, def, scaled)
        } else {
            None
        };
        if let Some((through, _)) = block {
            scaled = through;
        }
        let scaled = self.deflect(by, t, scaled, def.attack, def.id, false);
        let (amount, absorbed) = self.soak(t, scaled, def.attack);
        let tu = self.unit_mut(t).unwrap();
        if !tu.god_mode {
            tu.hp = (tu.hp - amount).max(0);
        }
        if !tu.alive() {
            tu.blocking = false;
        }
        self.record_damage_threat(by, t, amount, self.threat_multiplier_of(by, def));
        self.events.push(match block {
            Some((_, perfect)) => Event::Blocked {
                by,
                on: t,
                ability: def.id,
                amount,
                perfect,
            },
            None => Event::Hit {
                by,
                on: t,
                ability: def.id,
                amount,
                critical,
                shielded,
                absorbed,
                periodic: false,
            },
        });
        let steal = self.lifesteal_per_mille(by, def.id, def.lifesteal);
        self.leech(by, def.id, amount, steal);
        self.after_hit(by, t, def.id, amount, critical);
        true
    }

    /// What `by` strikes `def`'s first hit for now, with the unit: its own
    /// fixed amount where it has one (`Unit::own_damage`), else the
    /// ability's formula worked out with its bonus damage now and a fresh
    /// roll, else the ability's fixed damage. `None` when `by` is gone.
    /// The unit's forced target (a taunt on it) comes back with the amount.
    fn strike_amount(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
    ) -> Option<(Option<(EntityId, Ms)>, Centi)> {
        let idx = self.unit_idx(by)?;
        let own = self.units[idx]
            .own_damage
            .iter()
            .any(|(id, _)| *id == def.id);
        let amount = match def.formula {
            Some(f) if !own => {
                let roll = (self.rng.next_u64() % 1001) as i32;
                f.amount(self.units[idx].stats.bonus_damage, roll)
            }
            _ => self.units[idx].damage_of(def),
        };
        let forced = self.units[idx]
            .taunted_by
            .or_else(|| self.units[idx].brain.as_ref().and_then(|b| b.forced));
        Some((forced, amount))
    }

    /// The amount of `def`'s follow-up `i` (fixed at `fixed`) for `by` now:
    /// worked out from its formula as [`World::strike_amount`] does, or
    /// scaled as the unit's own first-hit amount is to the ability's.
    fn follow_up_amount(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        i: usize,
        fixed: Centi,
    ) -> Centi {
        let Some(idx) = self.unit_idx(by) else {
            return fixed;
        };
        let u = &self.units[idx];
        let own = u
            .own_damage
            .iter()
            .find(|(id, _)| *id == def.id)
            .map(|(_, a)| *a);
        match (own, def.follow_up_formulas.get(i)) {
            (None, Some(f)) => {
                let f = *f;
                let bonus = u.stats.bonus_damage;
                let roll = (self.rng.next_u64() % 1001) as i32;
                f.amount(bonus, roll)
            }
            (Some(own), _) if def.damage > 0 => fixed * own / def.damage,
            _ => fixed,
        }
    }

    fn land_inner(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        primary_caster_effects: bool,
        shot: ShotAim,
    ) {
        self.land_inner_scaled(by, def, target, primary_caster_effects, 100, shot);
    }

    pub(crate) fn land_inner_scaled(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        primary_caster_effects: bool,
        damage_scale_pct: i64,
        shot: ShotAim,
    ) {
        // An attack along a direction that finds nobody does nothing at all:
        // it builds no resource and puts no aura on its user.
        if shot.dir.is_some()
            && def.range > 0
            && !target.is_some_and(|t| self.unit(t).is_some_and(|u| u.alive()))
        {
            self.events.push(Event::Whiffed {
                by,
                ability: def.id,
            });
            return;
        }
        let now = self.now;
        let regen = if primary_caster_effects { def.regen } else { 0 };
        let builds = if primary_caster_effects {
            def.builds
        } else {
            0
        };
        let leap = if primary_caster_effects {
            def.leap
        } else {
            false
        };
        if regen > 0
            && let Some(u) = self.unit_mut(by)
            && u.alive()
        {
            let before = u.hp;
            u.hp = (u.hp + u.max_hp * i64::from(regen) / 1_000).min(u.max_hp);
            let amount = u.hp - before;
            self.events.push(Event::Healed {
                by,
                on: by,
                ability: def.id,
                amount,
                critical: false,
            });
        }
        if builds > 0
            && let Some(u) = self.unit_mut(by)
        {
            u.gain_resource(builds)
        }
        // Its buffs on its user go on whatever it strikes; those for its
        // group, companion or master go to them. A channel's own state
        // went on when the channel started and is not put on again by
        // each tick.
        for u in def
            .auras
            .iter()
            .filter(|u| !u.aura.channel_bound && (u.on_self || u.whom.is_some()))
        {
            match u.whom {
                Some(w) => {
                    for to in self.reach(by, by, w, target) {
                        self.apply_aura(by, to, &u.aura);
                    }
                }
                None => self.apply_aura(by, by, &u.aura),
            }
        }
        let target = target.filter(|t| self.unit(*t).is_some_and(|u| u.alive()));
        if !def.deeds.is_empty() {
            self.run_deeds(by, target.unwrap_or(by), def.id, &def.deeds);
        }
        let Some(t) = target else {
            if def.range > 0 {
                self.events.push(Event::Whiffed {
                    by,
                    ability: def.id,
                });
            }
            return;
        };
        // A shooter may have fallen while the shot flew. The dead pull nobody,
        // leap nowhere and taunt nobody.
        let by_lives = self.unit(by).is_some_and(|u| u.alive());
        // A pull brings the target to just short of the user.
        if def.pull
            && by_lives
            && let (Some(to), Some(from)) = (
                self.unit(by).map(|u| u.position),
                self.unit(t).map(|u| u.position),
            )
        {
            let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let length = isqrt(d.iter().map(|v| (*v as i64).pow(2)).sum::<i64>()) as i32;
            if length > LEAP_STOP_CM {
                let keep = length - LEAP_STOP_CM;
                let end: [i32; 3] = std::array::from_fn(|i| {
                    from[i] + (d[i] as i64 * keep as i64 / length as i64) as i32
                });
                // Being moved ends cover, as moving does.
                self.leave_cover(t);
                if let Some(u) = self.unit_mut(t) {
                    u.leaping = Some(Leap {
                        from,
                        to: end,
                        start: now,
                        end: now + LEAP_MS,
                    });
                }
            }
        }
        // A leap carries the user to just short of its target.
        if leap
            && by_lives
            && let (Some(from), Some(to)) = (
                self.unit(by).map(|u| u.position),
                self.unit(t).map(|u| u.position),
            )
        {
            let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let length = isqrt(d.iter().map(|v| (*v as i64).pow(2)).sum::<i64>()) as i32;
            if length > LEAP_STOP_CM {
                let keep = length - LEAP_STOP_CM;
                let end: [i32; 3] = std::array::from_fn(|i| {
                    from[i] + (d[i] as i64 * keep as i64 / length as i64) as i32
                });
                self.leave_cover(by);
                if let Some(u) = self.unit_mut(by) {
                    u.leaping = Some(Leap {
                        from,
                        to: end,
                        start: now,
                        end: now + LEAP_MS,
                    });
                }
            }
        }
        // An interrupt breaks an interruptible cast and locks that ability,
        // unless the target is immune to it.
        if def.interrupts > 0
            && !self.interrupt_immune(t, def)
            && let Some(CastEvent::Broken { ability, .. }) = self
                .unit_mut(t)
                .unwrap()
                .caster
                .interrupt(now, def.interrupts)
        {
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::Interrupted {
                who: t,
                ability: id,
                by,
            });
        }
        // A heal: the formula with the caster's bonus healing, then its own
        // critical roll. It never misses and nothing cuts it.
        if let Some(h) = def.heal {
            let caster = self.unit(by).map_or(Stats::PLAYER, |u| u.stats);
            let (amount, critical) = resolve::heal(
                h.coefficient,
                h.share.0,
                h.share.1,
                h.standard_health,
                &caster,
                &mut self.rng,
            );
            let amount = self.aura_scaled_heal(by, t, amount);
            let amount = amount
                * i64::from(1_000 + self.meta(by, def.id, aura::MetaStat::Healing)).max(0)
                / 1_000;
            let (before, after) = {
                let u = self.unit_mut(t).unwrap();
                let before = u.hp;
                u.hp = (u.hp + amount).min(u.max_hp);
                (before, u.hp)
            };
            self.events.push(Event::Healed {
                by,
                on: t,
                ability: def.id,
                amount: after - before,
                critical,
            });
            self.record_heal_threat(by, after - before);
            self.tag_enemies_of_healed_ally(by, t);
            self.after_heal(by, t, def.id, after - before, critical);
            if let Some(p) = def.periodic {
                self.periodics.push(PeriodicInstance {
                    ability: def.id,
                    source: by,
                    target: t,
                    tick_amount: p.tick_amount,
                    interval_ms: p.interval_ms.max(TICK),
                    next_tick: now + p.interval_ms.max(TICK),
                    ends: now + p.duration_ms,
                    is_heal: p.is_heal,
                    attack: def.attack,
                    damage_type: def.damage_type,
                    can_crit: def.can_crit,
                    lifesteal: 0,
                    threat_multiplier: self.threat_multiplier_of(by, def),
                });
            }
            self.apply_target_auras(by, t, def);
            return;
        }
        if let Some(tc) = def.threat_change {
            self.apply_threat_change(by, (t != by).then_some(t), tc);
        }
        // A self-only ability that strikes nothing (a guard, a buff) leaves
        // its target alone.
        if def.range == 0 && def.damage == 0 && def.follow_ups.is_empty() && !def.taunt {
            return;
        }
        // One that strikes nothing on a friend (Guard) puts its auras on it.
        if def.damage == 0
            && def.follow_ups.is_empty()
            && !def.taunt
            && self
                .unit(by)
                .zip(self.unit(t))
                .is_some_and(|(me, them)| !me.opposes(them))
        {
            self.apply_target_auras(by, t, def);
            return;
        }
        if self.unit(t).is_some_and(|u| u.evading) {
            self.events.push(Event::Resisted {
                by,
                on: t,
                ability: def.id,
            });
            return;
        }
        // A roll's invulnerability frames avoid direct attacks.
        if self.rules.dodge
            && self
                .unit(t)
                .is_some_and(|u| self.now < u.dodge_iframes_until)
        {
            self.events.push(Event::Avoided {
                by,
                on: t,
                ability: def.id,
                why: Avoided::Dodge,
            });
            self.after_avoided(by, t, def.id);
            return;
        }
        // Taunt forces the target onto the caster and raises threat to top.
        if def.taunt {
            let now = self.now;
            let hold = if def.taunt_ms > 0 {
                def.taunt_ms
            } else {
                TAUNT_MS
            };
            let d2 = match (self.unit(by), self.unit(t)) {
                (Some(a), Some(b)) => i64::from(a.gap_cm(b)).pow(2),
                _ => 0,
            };
            // Nobody can be made to fight the dead.
            if by_lives {
                let is_player_attacker = self.unit(by).is_some_and(|u| self.is_player_unit(u));
                let is_player_target = self.unit(t).is_some_and(|u| self.is_player_unit(u));
                if let Some(tu) = self.unit_mut(t) {
                    if is_player_attacker && !is_player_target {
                        tu.engaged_by_player = true;
                    }
                    tu.taunted_by = Some((by, now + hold));
                    if let Some(brain) = &mut tu.brain {
                        tu.target = Some(by);
                        brain.taunt_at(by, now + hold, d2);
                    }
                }
                self.events.push(Event::Taunted {
                    who: t,
                    by,
                    ability: def.id,
                });
            }
            if def.damage == 0 {
                self.apply_target_auras(by, t, def);
                return;
            }
        }
        // SWTOR's own resolution first: hit, critical, shield, armour.
        let now = self.now;
        let damage = match self.strike_amount(by, def) {
            None => def.damage,
            // A taunted unit deals less damage to anyone but its taunter.
            Some((Some((on, until)), amount)) if now < until && on != t => {
                amount * (100 - TAUNT_DAMAGE_CUT) / 100
            }
            Some((_, amount)) => amount,
        };
        let strike = Strike {
            attack: def.attack,
            damage_type: def.damage_type,
            damage,
            can_crit: def.can_crit,
            periodic: false,
        };
        let mut strike = strike;
        // Every shot that the player asks for lands, so an attack that fires
        // one shot at a time rolls no number of blows. Its damage is the same
        // on average, because fewer blows would share the damage of all.
        let one_shot = def.attack == Attack::Ranged && self.lands_one_swing(by, def);
        let rolled = if one_shot { None } else { self.roll_blows(def) };
        if let Some(r) = rolled {
            strike.damage = r.share(strike.damage);
        }
        if damage_scale_pct != 100 {
            strike.damage = strike.damage * damage_scale_pct / 100;
        }
        let more = self.meta(by, def.id, aura::MetaStat::Damage)
            + self.cond_meta(by, t, def.id, aura::MetaStat::Damage)
            + self.conditional_damage(by, t, def.id);
        if more != 0 {
            strike.damage = strike.damage * i64::from(1_000 + more).max(0) / 1_000;
        }
        let mut attacker = self.effective_stats(by, def.attack);
        attacker.crit += self.meta(by, def.id, aura::MetaStat::Critical)
            + self.cond_meta(by, t, def.id, aura::MetaStat::Critical)
            + self.cond_stat(by, t, aura::Stat::Critical(def.attack));
        attacker.accuracy += self.meta(by, def.id, aura::MetaStat::Accuracy);
        attacker.surge += self.meta(by, def.id, aura::MetaStat::CritDamage);
        let gain = self.aim_gain(by, t, def, shot);
        gain.apply(&mut attacker);
        let cover = self.cover_defence(t, def);
        self.rouse(t);
        let mut target = self.effective_stats(t, def.attack);
        let pen = self
            .meta(by, def.id, aura::MetaStat::ArmorPen)
            .clamp(0, 1_000);
        if pen > 0 {
            target.armour = target.armour * (1_000 - pen) / 1_000;
        }
        target.defence += cover;
        let (mut amount, critical, shielded) =
            match resolve::resolve(strike, &attacker, &target, &mut self.rng) {
                Outcome::Defended { missed } => {
                    self.events.push(Event::Defended {
                        by,
                        on: t,
                        ability: def.id,
                        how: self.avoided_how(t, def.attack, missed),
                    });
                    self.after_avoided(by, t, def.id);
                    // A burst's other shots and the off hand roll on their
                    // own, hit or miss.
                    self.strikes_after_a_miss(by, t, def, damage_scale_pct, gain, rolled);
                    return;
                }
                Outcome::Resisted => {
                    self.events.push(Event::Resisted {
                        by,
                        on: t,
                        ability: def.id,
                    });
                    self.after_avoided(by, t, def.id);
                    // A burst's other shots and the off hand roll on their
                    // own, hit or miss.
                    self.strikes_after_a_miss(by, t, def, damage_scale_pct, gain, rolled);
                    return;
                }
                Outcome::Hit {
                    amount,
                    critical,
                    shielded,
                } => (amount, critical, shielded),
            };
        // Both sides' buffs and debuffs: damage done and taken, reductions.
        // A defensive cooldown's cut is one of the target's auras.
        amount = self.aura_scaled_damage(by, t, amount, def.attack, def.damage_type);
        // Directional block and Timed Perfect Block.
        let block = self.block_strike(by, t, def, amount);
        let blocked = block.is_some();
        let perfect_block = block.is_some_and(|(_, perfect)| perfect);
        if let Some((through, _)) = block {
            amount = through;
        }
        // Saber Reflect turns it back; Guard takes its share.
        amount = self.deflect(by, t, amount, def.attack, def.id, false);
        // An absorb takes its share; damage breaks what damage breaks.
        let (left, absorbed) = self.soak(t, amount, def.attack);
        amount = left;
        if amount > 0 {
            self.break_on_damage(t);
        }
        let is_player_attacker = self.unit(by).is_some_and(|u| self.is_player_unit(u));
        let floor_pct = self.npc_hit_floor_pct(by, t);
        let is_player_target = self.unit(t).is_some_and(|u| self.is_player_unit(u));
        let tu = self.unit_mut(t).unwrap();
        if is_player_attacker && !is_player_target {
            tu.engaged_by_player = true;
        }
        if !tu.god_mode {
            tu.hp = pop::clamp_non_lethal_hp(
                tu.hp - amount,
                tu.max_hp,
                floor_pct,
                tu.engaged_by_player,
            );
        }
        let died = !tu.alive();
        if died {
            tu.blocking = false;
        }
        if amount > 0 && !died {
            self.set_stealth(t, false);
            self.push_back_cast(t);
        }
        self.record_damage_threat(by, t, amount, self.threat_multiplier_of(by, def));
        self.events.push(if blocked {
            Event::Blocked {
                by,
                on: t,
                ability: def.id,
                amount,
                perfect: perfect_block,
            }
        } else {
            Event::Hit {
                by,
                on: t,
                ability: def.id,
                amount,
                critical,
                shielded,
                absorbed,
                periodic: false,
            }
        });
        if gain.headshot {
            self.events.push(Event::Headshot { by, on: t });
        }
        if blocked && def.defence == Defence::Staggers {
            self.stagger(by);
            self.apply_off_balance(by, t);
        }
        let steal = self.lifesteal_per_mille(by, def.id, def.lifesteal);
        self.leech(by, def.id, amount, steal);
        self.after_hit(by, t, def.id, amount, critical);
        // A block stops the rest of a melee attack. The other shots of a
        // ranged attack are on their way, and are blocked one by one.
        if !died && (!blocked || def.attack == Attack::Ranged) {
            if self.lands_one_swing(by, def) {
                self.wait_for_swings(by, t, def, damage_scale_pct, gain, rolled);
            } else {
                self.follow_up_strikes(by, t, def, damage_scale_pct, gain, rolled);
            }
        }
        let died = died || !self.unit(t).is_some_and(|u| u.alive());
        if def.stun > 0 && !died {
            self.stun(by, t, def.id, def.stun);
        }
        // A slow without effect records goes on as an aura, so resolve,
        // immunities and the strongest-slow rule treat it as the records'
        // own slows.
        if let Some((percent, ms)) = def.slow
            && !died
        {
            let until = now + ms;
            let mut aura = aura::AuraDef::new(def.id, ms);
            aura.slow = Some(percent);
            self.apply_aura(by, t, &aura);
            self.events.push(Event::Slowed {
                who: t,
                by,
                ability: def.id,
                percent,
                until,
            });
        }
        if let Some((d, ms)) = def.debuff {
            let idx = self.effect_slot(d).unwrap_or_else(|| {
                self.effects.push(d);
                EFFECT_BASE + self.effects.len() as u32 - 1
            });
            self.buffs.apply(now, idx, by.0, &[t.0], ms, 1);
        }
        if let Some(p) = def.periodic
            && !died
        {
            let lifesteal = if p.is_heal {
                0
            } else {
                self.lifesteal_per_mille(by, def.id, def.lifesteal)
            };
            self.periodics.push(PeriodicInstance {
                ability: def.id,
                source: by,
                target: t,
                tick_amount: p.tick_amount,
                interval_ms: p.interval_ms.max(TICK),
                next_tick: now + p.interval_ms.max(TICK),
                ends: now + p.duration_ms,
                is_heal: p.is_heal,
                attack: def.attack,
                damage_type: def.damage_type,
                can_crit: def.can_crit,
                lifesteal,
                threat_multiplier: self.threat_multiplier_of(by, def),
            });
        }
        if !died {
            self.tag_if_player_debuff(by, t, def);
            self.apply_target_auras(by, t, def);
        }
        if died {
            self.falls(t, by);
        }
    }

    /// `who` fell to `by`: its auras' last reactions (`OnPreDeath`), then
    /// its death.
    fn falls(&mut self, who: EntityId, by: EntityId) {
        self.react(
            who,
            aura::On::PreDeath,
            reaction::Ctx {
                other: Some(by),
                ..Default::default()
            },
        );
        self.leave_cover(who);
        self.scrub_unit_combat_state(who, true);
        if let Some(u) = self.unit_mut(who) {
            u.evading = false;
            u.dodge = None;
            u.aiming = false;
            u.action_sprinting = false;
            u.heavy_charge_started_at = None;
            u.light_recovery_until = 0;
            u.off_balance_until = 0;
            if let Some(b) = &mut u.brain {
                b.pull_anchor = None;
            }
        }
        self.events.push(Event::Died { who });
    }

    /// What reaches `on` of a hit of `amount` from `by` after its auras
    /// that turn damage away: a reflect sends a direct attack of a kind it
    /// lists back at the attacker (and, absorbing, spares the wearer); a
    /// redirect (Guard) hands a share to the guardian.
    fn deflect(
        &mut self,
        by: EntityId,
        on: EntityId,
        amount: Centi,
        attack: Attack,
        ability: AbilityId,
        periodic: bool,
    ) -> Centi {
        if amount <= 0 || by == on {
            return amount;
        }
        let now = self.now;
        let mut left = amount;
        // A reflect: the first one on that takes this kind of attack.
        if !periodic
            && let Some((id, r)) = self
                .auras
                .iter()
                .filter(|a| a.target == on && a.ends > now)
                .find_map(|a| {
                    a.def
                        .reflect
                        .filter(|r| r.takes(attack))
                        .map(|r| (a.def.id, r))
                })
        {
            // What goes back is the wearer's damage, so it is scaled as the
            // wearer's and not as the attacker's.
            let unscaled = amount * 100 / self.damage_share(by, on, attack).max(1);
            let back = (unscaled * i64::from(r.share) / 1_000).min(if r.cap > 0 {
                r.cap
            } else {
                Centi::MAX
            });
            let back = back * self.damage_share(on, by, attack) / 100;
            if r.absorb {
                left = 0;
            }
            if back > 0 && self.unit(by).is_some_and(|u| u.alive()) {
                let tu = self.unit_mut(by).unwrap();
                if !tu.god_mode {
                    tu.hp = (tu.hp - back).max(0);
                }
                let died = !tu.alive();
                self.events.push(Event::Hit {
                    by: on,
                    on: by,
                    ability: id,
                    amount: back,
                    critical: false,
                    shielded: false,
                    absorbed: 0,
                    periodic: false,
                });
                self.record_damage_threat(on, by, back, 100);
                if died {
                    self.falls(by, on);
                }
            }
        }
        // Redirects: each guardian in reach takes its share. Guard takes
        // only enemy players' attacks (PvP): a unit with no brain that is
        // on the other side from the ward.
        let from_player = match (self.unit(by), self.unit(on)) {
            (Some(b), Some(w)) => b.brain.is_none() && b.opposes(w),
            _ => false,
        };
        let mut guards = std::mem::take(&mut self.scratch.deflect_guards);
        guards.clear();
        for a in &self.auras {
            if a.target == on
                && a.ends > now
                && a.source != on
                && a.source != by
                && let Some(r) = a.def.redirect
            {
                guards.push((a.source, r));
            }
        }
        for &(guardian, r) in &guards {
            if left <= 0 || (r.players && !from_player) {
                continue;
            }
            let Some(g) = self.unit(guardian).filter(|g| g.alive()) else {
                continue;
            };
            if !self.unit(on).is_some_and(|ward| ward.reaches(g, r.range)) {
                continue;
            }
            let part = left * i64::from(r.share.clamp(0, 1_000)) / 1_000;
            if part <= 0 {
                continue;
            }
            left -= part;
            let gu = self.unit_mut(guardian).unwrap();
            if !gu.god_mode {
                gu.hp = (gu.hp - part).max(0);
            }
            let died = !gu.alive();
            self.events.push(Event::Hit {
                by,
                on: guardian,
                ability,
                amount: part,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            });
            // The guardian draws the threat of what it takes.
            self.record_damage_threat(by, guardian, part, 100);
            if died {
                self.falls(guardian, by);
            }
        }
        guards.clear();
        if guards.capacity() >= self.scratch.deflect_guards.capacity() {
            self.scratch.deflect_guards = guards;
        }
        left
    }

    /// Stuns `who` for `ms`: it cannot act or move, and its cast breaks. A
    /// boss (not staggerable) shrugs it off.
    pub fn stun(&mut self, by: EntityId, who: EntityId, ability: AbilityId, ms: Ms) {
        let now = self.now;
        let Some(u) = self.unit(who) else { return };
        if !u.staggerable || !u.alive() {
            return;
        }
        // A full resolve bar keeps it off; otherwise the stun fills the bar.
        if self.resolve_immune(who) {
            return;
        }
        if !self
            .auras
            .iter()
            .any(|a| a.target == who && a.def.id == ability && a.def.stun)
        {
            self.fill_resolve(who, ms, true);
        }
        let Some(u) = self.unit_mut(who) else { return };
        let until = (now + ms).max(u.stunned_until);
        u.stunned_until = until;
        u.blocking = false;
        u.dodge = None;
        u.aiming = false;
        u.action_sprinting = false;
        u.heavy_charge_started_at = None;
        u.light_recovery_until = 0;
        let broken = u.caster.break_off(now, combat::Break::Held);
        self.events.push(Event::Stunned {
            who,
            by,
            ability,
            until,
        });
        if let Some(CastEvent::Broken { ability, .. }) = broken {
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken {
                by: who,
                ability: id,
            });
        }
    }

    /// A silence lands on `who` until `until`. It breaks a cast or channel
    /// of an ability that is not usable while silenced (inferred: the
    /// client refuses such an ability to a silenced user, and a stun breaks
    /// casts the same way).
    pub(crate) fn silence(&mut self, by: EntityId, who: EntityId, ability: AbilityId, until: Ms) {
        let now = self.now;
        let keeps = self
            .unit(who)
            .and_then(|u| u.caster.activating)
            .and_then(|a| self.abilities.get(a.ability as usize))
            .is_some_and(|d| d.flags.useable_while_silenced);
        let Some(u) = self.unit_mut(who) else { return };
        if !u.alive() {
            return;
        }
        let broken = if keeps {
            None
        } else {
            u.caster.break_off(now, combat::Break::Held)
        };
        self.events.push(Event::Silenced {
            who,
            by,
            ability,
            until,
        });
        if let Some(CastEvent::Broken { ability, .. }) = broken {
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken {
                by: who,
                ability: id,
            });
        }
    }

    /// Stops `who` for `STAGGER` ms and breaks its cast, unless it is a boss
    /// or was staggered too recently.
    pub fn stagger(&mut self, who: EntityId) {
        let now = self.now;
        let Some(u) = self.unit_mut(who) else { return };
        if !u.staggerable || now < u.stagger_immune_until || !u.alive() {
            return;
        }
        u.staggered_until = now + STAGGER;
        u.stagger_immune_until = now + STAGGER_IMMUNITY;
        u.blocking = false;
        u.dodge = None;
        u.aiming = false;
        u.action_sprinting = false;
        u.heavy_charge_started_at = None;
        u.light_recovery_until = 0;
        let until = u.staggered_until;
        let broken = u.caster.break_off(now, combat::Break::Held);
        self.events.push(Event::Staggered { who, until });
        if let Some(CastEvent::Broken { ability, .. }) = broken {
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken {
                by: who,
                ability: id,
            });
        }
    }

    /// Whether `t` is immune to `def`'s interrupt: one of its auras is
    /// immune to the interrupting effect's tags, or carries a tag the
    /// interrupt's record refuses.
    pub fn interrupt_immune(&self, t: EntityId, def: &AbilityDef) -> bool {
        self.auras_on(t).any(|a| {
            a.def
                .immune_tags
                .iter()
                .any(|g| def.interrupt_tags.contains(g))
                || a.def.tags.iter().any(|g| def.interrupt_unless.contains(g))
        })
    }

    /// Whether `who` carries debuff `d` (from `AbilityDef::debuff`).
    pub fn has_debuff(&self, who: EntityId, d: AbilityId) -> bool {
        self.effect_slot(d)
            .is_some_and(|i| self.buffs.on(who.0, i).is_some())
    }

    fn effect_slot(&self, d: AbilityId) -> Option<u32> {
        slot(self, d).or_else(|| {
            self.effects
                .iter()
                .position(|e| *e == d)
                .map(|i| EFFECT_BASE + i as u32)
        })
    }

    /// The world's state as one number. Co-op peers compare it each second;
    /// a difference means they have diverged.
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: i64| {
            for b in v.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
        };
        eat(self.now as i64);
        eat(self.rng.0 as i64);
        if self.damage_scale != DamageScale::default() {
            let DamageScale {
                weapon,
                power,
                enemies,
                allies,
            } = self.damage_scale;
            for share in [weapon, power, enemies, allies] {
                eat(i64::from(share));
            }
        }
        for u in &self.units {
            eat(u.id.0 as i64);
            eat(u.hp);
            eat(u.resource.current);
            eat(u.gcd_until as i64);
            for p in u.position {
                eat(p as i64);
            }
            eat(u.caster.activating.map_or(-1, |a| a.ends as i64));
            eat(u.blocking as i64);
            eat(u.staggered_until as i64);
            eat(u.stunned_until as i64);
            eat(u.knocked_down_until as i64);
            eat(u.resolve as i64);
            eat(u.resolve_immune_until as i64);
            eat(u.leaping.map_or(-1, |l| {
                (l.end as i64) ^ i64::from(l.to[0]) ^ i64::from(l.to[1])
            }));
            eat(u.target.map_or(-1, |t| t.0 as i64));
            eat(i64::from(u.facing_deg));
            eat(u.stealthed as i64);
            eat(u.in_cover as i64);
            for &(a, n, next) in &u.charges {
                eat(i64::from(a) ^ (i64::from(n) << 32) ^ next as i64);
            }
            // The extra rules' state counts whichever rules are on. It stays
            // at rest while they are off.
            eat(u.resource_debt);
            eat(action::dir_bits(u.free_shot));
            eat(u.aiming as i64);
            eat(u.head_aim.map_or(-1, |t| i64::from(t.0)));
            eat(u.cover_point.map_or(-1, |i| i as i64));
            eat(u.cover_ready_at as i64);
            if u.caster.activating.is_some() {
                eat(u.cast_shot.bits());
                eat(u.cast_shot.dir_bits());
            }
            eat(u.block_cost_cd_until as i64);
            eat(u.block_started_at as i64);
            eat(u
                .dodge
                .map_or(-1, |d| (d.end as i64) ^ (i64::from(d.moved_cm) << 20)));
            eat(u.dodge_iframes_until as i64);
            eat(u.slow_immune_until as i64);
            eat(u.dodge_cd_until as i64);
            eat(u.bash_cd_until as i64);
            eat(u.break_free_cd_until as i64);
            eat(u.action_sprinting as i64);
            eat(u.sprint_started_at as i64);
            eat(u.sprint_ready_at as i64);
            eat(u.light_attack_cd_until as i64);
            eat(u.light_recovery_until as i64);
            eat(u.heavy_charge_started_at.map_or(-1, |t| t as i64));
            eat(u.one_swing_at_a_time.map_or(-1, |a| a.0 as i64));
            eat(u.off_balance_until as i64);
            eat(u.off_balance_immune_until as i64);
        }
        for f in &self.flights {
            eat(f.at as i64 ^ f.ability.0 as i64 ^ (f.target.0 as i64) << 40);
            eat(f.shot.bits());
            eat(f.shot.dir_bits());
            for p in f.from {
                eat(i64::from(p));
            }
            eat(f.clear as i64);
        }
        for s in &self.waiting_swings {
            s.hash_into(&mut eat);
        }
        for s in &self.sweeps {
            s.hash_into(&mut eat);
        }
        for z in &self.ground_zones {
            eat(z.ability.0 as i64);
            eat(z.source.0 as i64);
            for p in z.center {
                eat(i64::from(p));
            }
            eat(i64::from(z.radius_cm));
            eat(z.next_tick as i64);
            eat(z.ends as i64);
            eat(z.tick_amount);
            eat(i64::from(z.max_targets) ^ ((z.is_heal as i64) << 8));
        }
        for b in &self.buffs.running {
            eat(b.ability as i64);
            eat(b.target as i64);
            eat(b.ends as i64);
        }
        for a in &self.auras {
            eat(a.def.id.0 as i64);
            eat(a.target.0 as i64);
            eat(i64::from(a.stacks));
            eat(a.ends as i64);
            eat(a.absorb_left);
        }
        for (q, p) in self.quests.iter() {
            eat(q as i64);
            eat(match p {
                quests::Progress::At(s) => s,
                quests::Progress::Done => i64::MIN,
            });
        }
        for q in self.quests.finished_before() {
            eat(q as i64);
            eat(i64::MAX);
        }
        for c in self.quests.companions().iter() {
            eat(c.spec_id as i64);
            eat(i64::from(c.unlocked));
            eat(c.influence);
            eat(c.role as i64);
            eat(i64::from(c.summoned));
            eat(c.gear.len() as i64);
            for &g in &c.gear {
                eat(g as i64);
            }
        }
        h
    }

    pub fn companions(&self) -> &companions::CompanionRoster {
        self.quests.companions()
    }

    pub fn companions_mut(&mut self) -> &mut companions::CompanionRoster {
        self.quests.companions_mut()
    }

    /// What `who` can see, for the one-button rotation.
    pub fn view(&self, who: EntityId) -> View<'_> {
        View { world: self, who }
    }
}

/// Integer square root (floor), for distances without floats.
pub fn isqrt(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut x = (n as f64).sqrt() as i64;
    // Correct any float rounding, so every machine gets the same answer.
    while x * x > n {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= n {
        x += 1;
    }
    x
}

/// The rotation's window on the world: what the player's own UI shows,
/// answered by the same checks the sim makes (`World::check`).
pub struct View<'a> {
    world: &'a World,
    who: EntityId,
}

impl View<'_> {
    fn me(&self) -> Option<&Unit> {
        self.world.unit(self.who)
    }
    fn target(&self) -> Option<&Unit> {
        self.me()?
            .target
            .and_then(|t| self.world.unit(t))
            .filter(|t| t.alive())
    }
}

impl play::rotation::View for View<'_> {
    fn ready(&self, a: AbilityId) -> bool {
        // Busy and the GCD are `busy`'s business; range is `in_range`'s.
        !matches!(
            self.world
                .check(self.who, a, self.me().and_then(|m| m.target)),
            Err(Refusal::Cooling
                | Refusal::Locked
                | Refusal::Cost
                | Refusal::UnknownAbility
                | Refusal::Dead
                | Refusal::NoTarget
                | Refusal::InvalidTarget
                | Refusal::OutOfArc
                | Refusal::NoLineOfSight)
        )
    }
    fn in_range(&self, a: AbilityId) -> bool {
        self.world
            .check(self.who, a, self.me().and_then(|m| m.target))
            != Err(Refusal::OutOfRange)
    }
    fn resource(&self) -> f32 {
        self.me().map_or(0.0, |u| u.resource.current as f32 / 100.0)
    }
    fn self_health(&self) -> f32 {
        self.me()
            .map_or(0.0, |u| u.hp as f32 * 100.0 / u.max_hp as f32)
    }
    fn target_health(&self) -> Option<f32> {
        self.target().map(|t| t.hp as f32 * 100.0 / t.max_hp as f32)
    }
    fn has_buff(&self, b: AbilityId) -> bool {
        self.world.has_debuff(self.who, b)
    }
    fn target_has_debuff(&self, d: AbilityId) -> bool {
        self.target()
            .is_some_and(|t| self.world.has_debuff(t.id, d))
    }
    fn enemies_near_target(&self) -> u32 {
        let Some(me) = self.me() else { return 0 };
        let Some(t) = self.target() else { return 0 };
        self.world
            .units
            .iter()
            .filter(|u| u.alive() && me.opposes(u) && dist2(u.position, t.position) <= 500 * 500)
            .count() as u32
    }
    fn busy(&self) -> bool {
        self.me().is_none_or(|u| {
            self.world.now < u.gcd_until
                || u.caster.activating.is_some()
                || u.staggered(self.world.now)
                || u.blocking
        })
    }
}

impl World {
    /// How unit `t` avoided a weapon attack of kind `attack`: a miss when
    /// the attacker's accuracy fell short, otherwise by the target's blade.
    fn avoided_how(&self, t: EntityId, attack: Attack, missed: bool) -> Avoided {
        if missed {
            return Avoided::Miss;
        }
        Avoided::by(self.unit(t).map_or(Blade::None, |u| u.blade), attack)
    }

    /// Whether the weapon of `who` turns a shot of `ability` aside when `who`
    /// blocks it. Only a lightsaber does that, and only with a ranged weapon
    /// attack. It changes how the block looks and sounds, and not what the block
    /// costs or how much damage it lets through.
    pub fn turns_bolt(&self, who: EntityId, ability: AbilityId) -> bool {
        self.unit(who).is_some_and(|u| u.blade == Blade::Lightsaber)
            && self
                .ability(ability)
                .is_some_and(|d| d.attack == Attack::Ranged && d.heal.is_none())
    }
}

#[cfg(test)]
mod aura_tests;
#[cfg(test)]
mod avoided_tests {
    use super::{Attack, Avoided, Blade};

    #[test]
    fn a_blade_picks_the_kind_of_defence() {
        assert_eq!(
            Avoided::by(Blade::Lightsaber, Attack::Melee),
            Avoided::Parry
        );
        assert_eq!(
            Avoided::by(Blade::Lightsaber, Attack::Ranged),
            Avoided::Deflect
        );
        assert_eq!(Avoided::by(Blade::Melee, Attack::Melee), Avoided::Parry);
        assert_eq!(Avoided::by(Blade::Melee, Attack::Ranged), Avoided::Dodge);
        assert_eq!(Avoided::by(Blade::None, Attack::Melee), Avoided::Dodge);
        assert_eq!(Avoided::Deflect.eff_result(), 53);
    }
}

#[cfg(test)]
mod action_tests;
#[cfg(test)]
mod rules_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod m1_tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    static ALLOC_TEST_MUTEX: Mutex<()> = Mutex::new(());
    static ALLOC_ACTIVE: AtomicBool = AtomicBool::new(false);
    static ALLOC_OWNER_TID: AtomicU64 = AtomicU64::new(0);
    static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
    static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

    #[cfg(unix)]
    #[inline]
    fn current_tid() -> u64 {
        unsafe extern "C" {
            fn pthread_self() -> usize;
        }
        unsafe { pthread_self() as u64 }
    }

    #[cfg(windows)]
    #[inline]
    fn current_tid() -> u64 {
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }
        u64::from(unsafe { GetCurrentThreadId() })
    }

    #[cfg(not(any(unix, windows)))]
    #[inline]
    fn current_tid() -> u64 {
        1
    }

    struct CountingAlloc;

    #[global_allocator]
    static GLOBAL: CountingAlloc = CountingAlloc;

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if ALLOC_ACTIVE.load(Ordering::Relaxed)
                && ALLOC_OWNER_TID.load(Ordering::Relaxed) == current_tid()
            {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            }
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if ALLOC_ACTIVE.load(Ordering::Relaxed)
                && ALLOC_OWNER_TID.load(Ordering::Relaxed) == current_tid()
            {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            }
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            if ALLOC_ACTIVE.load(Ordering::Relaxed)
                && ALLOC_OWNER_TID.load(Ordering::Relaxed) == current_tid()
            {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
            }
            unsafe { System.realloc(ptr, layout, new_size) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    struct AllocScope {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl AllocScope {
        fn start() -> Self {
            let guard = ALLOC_TEST_MUTEX.lock().unwrap();
            ALLOC_COUNT.store(0, Ordering::SeqCst);
            ALLOC_BYTES.store(0, Ordering::SeqCst);
            ALLOC_OWNER_TID.store(current_tid(), Ordering::SeqCst);
            ALLOC_ACTIVE.store(true, Ordering::SeqCst);
            Self { _guard: guard }
        }

        fn counts(&self) -> (usize, usize) {
            (
                ALLOC_COUNT.load(Ordering::SeqCst),
                ALLOC_BYTES.load(Ordering::SeqCst),
            )
        }
    }

    impl Drop for AllocScope {
        fn drop(&mut self) {
            ALLOC_ACTIVE.store(false, Ordering::SeqCst);
        }
    }

    #[test]
    fn world_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<World>();
    }

    #[test]
    fn self_healing_lookups_handle_direct_external_mutations() {
        let mut w = World::default();
        let u1 = EntityId(1);
        let u2 = EntityId(2);
        let u3 = EntityId(3);
        let u4 = EntityId(4);
        let a1 = AbilityId(101);
        let a2 = AbilityId(102);
        let a3 = AbilityId(103);
        let a4 = AbilityId(104);

        w.units.push(Unit::new(u1, 1_000, [0, 0, 0], false));
        w.units.push(Unit::new(u2, 2_000, [100, 0, 0], true));
        w.abilities.push(AbilityDef::instant(a1, 100, 500));
        w.abilities.push(AbilityDef::instant(a2, 200, 500));
        w.step(&[]);

        // Direct push without calling `step`: `&self` and `&mut self` lookups must find them immediately.
        w.units.push(Unit::new(u3, 3_000, [200, 0, 0], true));
        w.abilities.push(AbilityDef::instant(a3, 300, 500));
        assert_eq!(w.unit(u3).unwrap().max_hp, 3_000);
        assert_eq!(w.ability(a3).unwrap().damage, 300);
        assert_eq!(slot(&w, a3), Some(2));
        assert_eq!(w.unit_mut(u3).unwrap().hp, 3_000);

        // Swap units & abilities in-place without changing lengths.
        w.units.swap(0, 2);
        w.abilities.swap(0, 2);
        assert_eq!(w.unit(u1).unwrap().max_hp, 1_000);
        assert_eq!(w.unit(u3).unwrap().max_hp, 3_000);
        assert_eq!(w.ability(a1).unwrap().damage, 100);
        assert_eq!(w.ability(a3).unwrap().damage, 300);
        assert_eq!(slot(&w, a1), Some(2));
        assert_eq!(slot(&w, a3), Some(0));

        // Replace middle element in-place (same length and same ends).
        w.units[1] = Unit::new(u4, 4_000, [300, 0, 0], false);
        w.abilities[1] = AbilityDef::instant(a4, 400, 500);
        assert!(w.unit(u2).is_none(), "removed unit must never alias");
        assert!(w.ability(a2).is_none(), "removed ability must never alias");
        assert_eq!(w.unit(u4).unwrap().max_hp, 4_000);
        assert_eq!(w.ability(a4).unwrap().damage, 400);
        assert_eq!(slot(&w, a4), Some(1));

        // Mutating lookups repair the index cleanly.
        assert!(w.unit_mut(u2).is_none());
        assert_eq!(w.unit_mut(u4).unwrap().hp, 4_000);
        w.move_cooldown(u4, a4, None);
        w.move_cooldown_share(u4, a4, -500);

        // Sync index via step, then replace interior element in-place (preserving len and ends)
        // and immediately call `step` / `track_combat` before calling `unit_mut` on the new ID.
        w.step(&[]);
        let u5 = EntityId(5);
        let mut replacement = Unit::new(u5, 5_000, [10_000, 0, 0], false);
        replacement.hostile = false;
        w.units[1] = replacement;
        w.units[0].target = Some(u5);
        w.step(&[]);
        assert!(
            w.unit(u5).unwrap().in_combat,
            "interior in-place unit replacement must self-heal in track_combat/step"
        );
    }

    fn brute_force_in_combat(w: &World, who: EntityId) -> bool {
        let Some(me) = w.units.iter().find(|u| u.id == who) else {
            return false;
        };
        w.units
            .iter()
            .any(|u| u.alive() && u.hostile != me.hostile && u.target == Some(who))
    }

    fn brute_force_aggro_target(w: &World, idx: usize) -> Option<EntityId> {
        let me = &w.units[idx];
        let b = me.brain.as_ref()?;
        if !me.alive() || b.aggro <= 0 {
            return None;
        }
        let leash_sq = (b.leash as i64).pow(2);
        let aggro_sq = (b.aggro as i64).pow(2);
        w.units
            .iter()
            .filter(|u| {
                u.alive() && u.hostile != me.hostile && dist2(u.position, b.home) <= leash_sq
            })
            .map(|u| (dist2(u.position, me.position), u))
            .filter(|&(d, u)| d <= aggro_sq && w.detects(me, u, d))
            .min_by_key(|&(d, u)| (d, u.id))
            .map(|(_, u)| u.id)
    }

    #[test]
    fn spatial_aggro_and_o_n_combat_match_brute_force_reference() {
        let mut w = World::default();
        let strike_id = AbilityId(1);
        let dot_id = AbilityId(2);
        let hot_id = AbilityId(3);
        let aoe_id = AbilityId(4);

        let mut strike = AbilityDef::instant(strike_id, 500, 1_000);
        strike.cooldown = 1_500;
        strike.travel = Some(Travel {
            ms: 50,
            cm_per_s: 0,
        });

        let mut dot = AbilityDef::instant(dot_id, 200, 1_500);
        dot.cooldown = 2_000;
        dot.periodic = Some(PeriodicEffect {
            tick_amount: 100,
            interval_ms: 100,
            duration_ms: 1_000,
            is_heal: false,
        });

        let mut hot = AbilityDef::healing(
            hot_id,
            Heal {
                coefficient: 1.0,
                standard_health: 1_000.0,
                share: (0.2, 0.2),
            },
            2_000,
        );
        hot.cooldown = 2_000;
        hot.periodic = Some(PeriodicEffect {
            tick_amount: 150,
            interval_ms: 100,
            duration_ms: 1_000,
            is_heal: true,
        });

        let mut aoe = AbilityDef::instant(aoe_id, 300, 1_500);
        aoe.cooldown = 2_000;
        aoe.aoe = AoE::Sphere {
            radius_cm: 800,
            max_targets: 4,
        };

        w.abilities = vec![strike, dot, hot, aoe];

        // Mixed-faction AI + players across negative/positive coords, stealth, distant aggro, ties, large aggro.
        for i in 0..40u32 {
            let x = ((i as i32 % 8) - 4) * 900;
            let y = ((i as i32 / 8) - 2) * 900;
            let mut u = Unit::new(EntityId(100 + i), 100_000, [x, y, 0], false);
            u.stealthed = i % 5 == 0;
            if i % 3 == 0 {
                // Friendly AI unit so opposing AI units can move during `ai::act`.
                let aggro = if i % 6 == 0 { 3_500 } else { 1_200 };
                u.brain = Some(ai::Brain::swtor(
                    [x, y, 0],
                    vec![strike_id, aoe_id],
                    400,
                    aggro,
                    None,
                ));
            }
            w.units.push(u);
        }
        for i in 0..40u32 {
            let x = ((i as i32 % 8) - 4) * 900 + 250;
            let y = ((i as i32 / 8) - 2) * 900 + 250;
            let mut u = Unit::new(EntityId(200 + i), 100_000, [x, y, 0], true);
            let aggro = match i % 4 {
                0 => 0,      // zero aggro
                1 => 600,    // clamped cell_size = 1_000
                2 => 4_200,  // r_cells = 1 or 2
                _ => 12_500, // large aggro (> 10_000 clamp)
            };
            u.brain = Some(ai::Brain::swtor(
                [x, y, 0],
                vec![strike_id, dot_id],
                400,
                aggro,
                None,
            ));
            w.units.push(u);
        }

        // Distant combat pair 50,000 cm apart: `in_combat` has no distance cap.
        let mut far_friend = Unit::new(EntityId(900), 100_000, [-25_000, 0, 0], false);
        far_friend.target = Some(EntityId(901));
        let mut far_foe = Unit::new(EntityId(901), 100_000, [25_000, 0, 0], true);
        far_foe.target = Some(EntityId(900));
        w.units.push(far_friend);
        w.units.push(far_foe);

        // Verify aggro selection on every idle AI unit against brute-force reference before mutations.
        let mut grid = ai::AggroGrid::default();
        assert!(grid.rebuild(&w.units));
        let mut w_for_ref = w.clone();
        // Run single-step AI on an idle copy and check every newly acquired target against brute force.
        for idx in 0..w_for_ref.units.len() {
            if w_for_ref.units[idx].brain.is_some()
                && w_for_ref.units[idx].target.is_none()
                && w_for_ref.units[idx].alive()
            {
                let expected = brute_force_aggro_target(&w_for_ref, idx);
                // Temporarily isolate only this unit's aggro selection via a single-turn copy:
                let mut single = w_for_ref.clone();
                // Keep units stationary for pure aggro comparison on the initial frame.
                for u in &mut single.units {
                    if let Some(b) = &mut u.brain {
                        b.ready_at = Ms::MAX;
                    }
                }
                if let Some(b) = &mut single.units[idx].brain {
                    b.ready_at = Ms::MAX;
                }
                ai::act(&mut single);
                assert_eq!(
                    single.units[idx].target, expected,
                    "aggro mismatch at unit index {idx}"
                );
            }
        }
        w_for_ref.units.clear();

        // Run multi-tick simulation with DoTs, HoTs, AoE, heal threat, and direct `units.push`.
        for tick in 0..30 {
            let mut intents = Vec::new();
            if tick == 0 {
                intents.push((
                    EntityId(101),
                    Intent::Use {
                        ability: dot_id,
                        aim: Aim::Target(EntityId(201)),
                    },
                ));
                intents.push((
                    EntityId(102),
                    Intent::Use {
                        ability: hot_id,
                        aim: Aim::Target(EntityId(101)),
                    },
                ));
                intents.push((
                    EntityId(104),
                    Intent::Use {
                        ability: aoe_id,
                        aim: Aim::Target(EntityId(202)),
                    },
                ));
            }
            if tick == 10 {
                // External direct push mid-combat.
                let mut extra = Unit::new(EntityId(999), 80_000, [500, 500, 0], true);
                extra.brain = Some(ai::Brain::swtor(
                    [500, 500, 0],
                    vec![strike_id],
                    400,
                    2_500,
                    None,
                ));
                w.units.push(extra);
            }
            w.step(&intents);
            for u in &w.units {
                let expected_combat = u.alive() && brute_force_in_combat(&w, u.id);
                assert_eq!(
                    u.in_combat, expected_combat,
                    "in_combat mismatch for {:?} at tick {tick}",
                    u.id
                );
            }
        }
        assert!(w.unit(EntityId(900)).unwrap().in_combat);
        assert!(w.unit(EntityId(901)).unwrap().in_combat);
        assert!(w.unit(EntityId(999)).is_some());
    }

    #[test]
    fn zero_steady_state_allocations_in_64_unit_combat_with_periodics() {
        let mut w = World::default();
        let instant_hit = AbilityId(10);
        let aoe_hit = AbilityId(11);
        let bolt = AbilityId(12);

        let mut hit_def = AbilityDef::instant(instant_hit, 100, 2_000);
        hit_def.cooldown = 1_000;
        let mut aoe_def = AbilityDef::instant(aoe_hit, 50, 2_000);
        aoe_def.cooldown = 1_500;
        aoe_def.aoe = AoE::Sphere {
            radius_cm: 600,
            max_targets: 4,
        };
        let mut bolt_def = AbilityDef::instant(bolt, 80, 2_000);
        bolt_def.cooldown = 1_000;
        bolt_def.travel = Some(Travel {
            ms: 50,
            cm_per_s: 0,
        });
        w.abilities = vec![hit_def, aoe_def, bolt_def];

        // 32 friendly units + 32 hostile AI units = 64 units in active combat.
        for i in 0..32u32 {
            let x = (i as i32 % 8) * 300;
            let y = (i as i32 / 8) * 300;
            let mut f = Unit::new(EntityId(1 + i), 10_000_000, [x, y, 0], false);
            f.target = Some(EntityId(101 + i));
            w.units.push(f);

            let mut e = Unit::new(EntityId(101 + i), 10_000_000, [x + 100, y, 0], true);
            e.target = Some(EntityId(1 + i));
            let mut brain = ai::Brain::swtor(
                [x + 100, y, 0],
                vec![instant_hit, bolt, aoe_hit],
                500,
                2_000,
                None,
            );
            brain.ready_at = 0;
            brain.pull_delay_ms = 0;
            e.brain = Some(brain);
            w.units.push(e);
        }
        assert_eq!(w.units.len(), 64);

        // Long-lived active DoTs & HoTs across all 64 units so `tick_periodics` & `record_heal_threat` run every tick.
        for i in 0..32u32 {
            w.periodics.push(PeriodicInstance {
                ability: instant_hit,
                source: EntityId(1 + i),
                target: EntityId(101 + i),
                tick_amount: 50,
                interval_ms: TICK,
                next_tick: TICK,
                ends: 100_000,
                is_heal: false,
                attack: Attack::Force,
                damage_type: DamageType::Internal,
                can_crit: true,
                lifesteal: 0,
                threat_multiplier: 100,
            });
            w.periodics.push(PeriodicInstance {
                ability: instant_hit,
                source: EntityId(1 + i),
                target: EntityId(1 + i),
                tick_amount: 40,
                interval_ms: TICK,
                next_tick: TICK,
                ends: 100_000,
                is_heal: true,
                attack: Attack::Force,
                damage_type: DamageType::Internal,
                can_crit: false,
                lifesteal: 0,
                threat_multiplier: 100,
            });
            // Pre-populate unit hp slightly below max so HoTs actually heal and trigger `record_heal_threat`.
            w.units[(i * 2) as usize].hp = 9_000_000;
        }

        // Warmup ticks: saturate `events`, `flights`, `brain.threat`, `caster.cooldowns`, `WorldScratch`, `AggroGrid`.
        for _ in 0..80 {
            w.step(&[]);
        }
        // Keep friendly units slightly below max_hp before measurement window.
        for i in 0..32usize {
            w.units[i * 2].hp = 9_000_000;
        }

        // Measure steady-state ticks with allocation-free counting allocator.
        let mut saw_periodic_events = false;
        let scope = AllocScope::start();
        for _ in 0..20 {
            w.step(&[]);
            if w.events
                .iter()
                .any(|e| matches!(e, Event::Hit { .. } | Event::Healed { .. }))
            {
                saw_periodic_events = true;
            }
            ai::act(&mut w);
        }
        let (alloc_count, alloc_bytes) = scope.counts();
        drop(scope);

        assert!(
            saw_periodic_events,
            "expected active combat/periodic events during steady state"
        );
        assert_eq!(
            alloc_count, 0,
            "expected 0 steady-state allocations during 64-unit World::step + ai::act, got {alloc_count} ({alloc_bytes} bytes)"
        );
    }

    #[test]
    fn ai_and_track_combat_scale_near_linearly_from_32_to_512_units() {
        fn build_world(n: u32) -> World {
            let mut w = World::default();
            let hit = AbilityId(1);
            let mut def = AbilityDef::instant(hit, 100, 400);
            def.cooldown = 1_500;
            w.abilities.push(def);
            let cols = (n as f64).sqrt().ceil() as i32;
            for i in 0..n {
                let gx = (i as i32 % cols) * 1_500;
                let gy = (i as i32 / cols) * 1_500;
                let hostile = i % 2 == 1;
                let mut u = Unit::new(EntityId(1 + i), 100_000, [gx, gy, 0], hostile);
                u.brain = Some(ai::Brain::swtor([gx, gy, 0], vec![hit], 300, 2_000, None));
                w.units.push(u);
            }
            w.ensure_unit_index();
            w.ensure_ability_index();
            w
        }

        let mut w32 = build_world(32);
        let mut w512 = build_world(512);

        // Warm up caches/buffers.
        ai::act(&mut w32);
        w32.track_combat(TICK);
        ai::act(&mut w512);
        w512.track_combat(TICK);

        let iters = 100;
        let t0 = std::time::Instant::now();
        for step in 1..=iters {
            w32.now = step * TICK;
            ai::act(&mut w32);
            w32.track_combat(w32.now);
        }
        let d32 = t0.elapsed().as_nanos().max(1) as f64;

        let t1 = std::time::Instant::now();
        for step in 1..=iters {
            w512.now = step * TICK;
            ai::act(&mut w512);
            w512.track_combat(w512.now);
        }
        let d512 = t1.elapsed().as_nanos().max(1) as f64;

        let ratio = d512 / d32;
        // 16x unit increase: O(N) expects ~16x (vs O(N^2) ~256x).
        assert!(
            ratio < 64.0,
            "expected near-linear scaling from N=32 to N=512 (ratio={ratio:.2}x, d32={d32:.0}ns, d512={d512:.0}ns)"
        );
    }
}

#[cfg(test)]
mod ground_zone_tests {
    use super::*;

    const ME: EntityId = EntityId(1);
    const FOE1: EntityId = EntityId(2);
    const FOE2: EntityId = EntityId(3);

    fn zone_world() -> World {
        let mut w = World::default();
        let mut me = Unit::new(ME, 50_000, [0, 0, 0], false);
        me.stats = Stats {
            defence: 0,
            crit: 0,
            armour: 0,
            resist: 0,
            shield: 0,
            ..Stats::PLAYER
        };
        let mut foe1 = Unit::new(FOE1, 50_000, [2_000, 0, 0], true);
        foe1.stats = me.stats;
        let mut foe2 = Unit::new(FOE2, 50_000, [500, 0, 0], true);
        foe2.stats = me.stats;
        w.units = vec![me, foe1, foe2];
        w
    }

    #[test]
    fn persistent_ground_spawns_when_empty_ticks_entering_units_expires_and_hashes() {
        let mut w = zone_world();
        let puddle_id = AbilityId(901);
        let mut puddle = AbilityDef::instant(puddle_id, 1_000, 3_000);
        puddle.target_rule = TargetRule::PersistentGround;
        puddle.aoe = AoE::GroundCircle {
            radius_cm: 300,
            max_targets: 1,
        };
        puddle.ground_duration_ms = 2_000;
        puddle.ground_interval_ms = 500;
        puddle.attack = Attack::Force;
        puddle.damage_type = DamageType::Internal;
        puddle.can_crit = false;
        w.abilities.push(puddle);

        let hash_before = w.hash();
        // Cast onto empty ground at [10.0m, 0, 0] = [1000, 0, 0] cm.
        w.step(&[(
            ME,
            Intent::Use {
                ability: puddle_id,
                aim: Aim::Ground([10.0, 0.0, 0.0]),
            },
        )]);
        assert!(
            !w.events.iter().any(|e| matches!(e, Event::Whiffed { .. })),
            "PersistentGround must not emit Whiffed when cast on empty ground"
        );
        assert_eq!(w.ground_zones.len(), 1);
        assert_eq!(w.ground_zones[0].center, [1_000, 0, 0]);
        assert_ne!(w.hash(), hash_before, "GroundZone must affect World::hash");

        // Move FOE2 inside at [1000, 0, 0] and FOE1 at [1200, 0, 0] (radius 300, max_targets 1 -> FOE2 closer).
        w.unit_mut(FOE2).unwrap().position = [1_000, 0, 0];
        w.unit_mut(FOE1).unwrap().position = [1_200, 0, 0];

        // Advance past first tick at t = 525 ms (cast happened at t = 25 ms, next_tick = 525 ms).
        let mut foe2_hits = 0;
        let mut foe1_hits = 0;
        for _ in 0..(500 / TICK) {
            w.step(&[]);
            for e in &w.events {
                if let Event::Hit { on, amount, .. } = *e {
                    assert_eq!(amount, 1_000);
                    if on == FOE2 {
                        foe2_hits += 1;
                    } else if on == FOE1 {
                        foe1_hits += 1;
                    }
                }
            }
        }
        assert_eq!(foe2_hits, 1, "closer unit takes the 500 ms tick");
        assert_eq!(foe1_hits, 0, "max_targets=1 excludes farther unit");

        // Move FOE2 out of the circle, leaving only FOE1 inside for the remaining duration.
        w.unit_mut(FOE2).unwrap().position = [5_000, 0, 0];
        for _ in 0..(1_500 / TICK) {
            w.step(&[]);
            for e in &w.events {
                if let Event::Hit { on, .. } = *e {
                    if on == FOE2 {
                        foe2_hits += 1;
                    } else if on == FOE1 {
                        foe1_hits += 1;
                    }
                }
            }
        }
        assert_eq!(foe2_hits, 1, "unit that left stops taking ticks");
        assert_eq!(foe1_hits, 3, "FOE1 takes ticks at 1025, 1525, 2025 ms");
        assert!(
            w.ground_zones.is_empty(),
            "ground zone expires naturally after ends"
        );
    }

    #[test]
    fn persistent_ground_cleans_up_when_source_dies() {
        let mut w = zone_world();
        let puddle_id = AbilityId(902);
        let mut puddle = AbilityDef::instant(puddle_id, 500, 3_000);
        puddle.target_rule = TargetRule::PersistentGround;
        puddle.aoe = AoE::GroundCircle {
            radius_cm: 500,
            max_targets: 8,
        };
        puddle.ground_duration_ms = 5_000;
        puddle.ground_interval_ms = 500;
        w.abilities.push(puddle);

        w.step(&[(
            FOE1,
            Intent::Use {
                ability: puddle_id,
                aim: Aim::Target(ME),
            },
        )]);
        assert_eq!(w.ground_zones.len(), 1);
        let me_hp_after_cast = w.unit(ME).unwrap().hp;

        // Kill FOE1 before next tick.
        w.unit_mut(FOE1).unwrap().hp = 0;
        for _ in 0..(1_000 / TICK) {
            w.step(&[]);
        }
        assert!(
            w.ground_zones.is_empty(),
            "ground zone vanishes when source dies"
        );
        assert_eq!(
            w.unit(ME).unwrap().hp,
            me_hp_after_cast,
            "dead source's zone must not tick"
        );
    }

    #[test]
    fn persistent_ground_periodic_and_heal_zones_work() {
        let mut w = zone_world();
        let heal_zone_id = AbilityId(903);
        let mut hz = AbilityDef::healing(
            heal_zone_id,
            Heal {
                coefficient: 1.0,
                standard_health: 1_000.0,
                share: (0.1, 0.1),
            },
            3_000,
        );
        hz.target_rule = TargetRule::PersistentGround;
        hz.aoe = AoE::GroundCircle {
            radius_cm: 400,
            max_targets: 4,
        };
        hz.ground_duration_ms = 1_500;
        hz.ground_interval_ms = 500;
        w.abilities.push(hz);

        w.unit_mut(ME).unwrap().hp = 10_000;
        w.step(&[(
            ME,
            Intent::Use {
                ability: heal_zone_id,
                aim: Aim::Ground([0.0, 0.0, 0.0]),
            },
        )]);
        let after_initial = w.unit(ME).unwrap().hp;
        assert!(after_initial > 10_000, "initial heal tick applied");
        assert_eq!(w.ground_zones.len(), 1);
        assert!(w.ground_zones[0].is_heal);

        for _ in 0..(1_500 / TICK) {
            w.step(&[]);
        }
        assert!(
            w.unit(ME).unwrap().hp > after_initial,
            "periodic ground heal ticks continue"
        );
        assert!(w.ground_zones.is_empty());
    }
}
