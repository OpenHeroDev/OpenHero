//! Buffs and debuffs from the game's own effect records: what an ability
//! leaves on its target or its user for a time. Each is an [`AuraDef`]
//! (built from the effect record by `swtor_world::abilities`): its stat
//! modifiers, a stun, root or slow, a damage or heal over time, an absorb.
//! The world keeps the ones running ([`Aura`]), ticks them, and folds their
//! stats into every hit and heal.
//!
//! Stacking follows the record: applying an aura again refreshes its time
//! and adds a stack up to its stack limit; stacks are per caster, as SWTOR
//! keeps two players' copies of one debuff apart.

use crate::resolve::{Attack, DamageType};
use crate::{Event, World};
use play::{AbilityId, EntityId};
use swtor_prep::combat::{Centi, Ms};

/// A stat an aura changes, as the effect records' `ModifyStat` names them
/// (`STAT_cbt_*`). Every value is per mille (100 = 10%).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    /// `cbt_damage_done_modifier_percentage`: damage the unit deals.
    DamageDone,
    /// `cbt_damage_received_modifier_percentage`: damage the unit takes.
    DamageTaken,
    /// `cbt_healing_done_modifier_percentage`.
    HealingDone,
    /// `cbt_healing_received_modifier_percentage` (Trauma: -200).
    HealingTaken,
    /// `cbt_melee_defense`, `cbt_ranged_defense`, `cbt_force_defense`,
    /// `cbt_tech_defense`: avoiding (or resisting) that kind of attack.
    Defence(Attack),
    /// Damage taken from one kind of attack. No effect record names it;
    /// it holds the cuts of a defensive cooldown read without effect
    /// records (`Guard`).
    KindDamageTaken(Attack),
    /// `cbt_damage_reduction_<type>`: damage of that type taken.
    Reduction(DamageType),
    /// `cbt_<kind>_critical_chance`, for that kind of attack.
    Critical(Attack),
    /// `cbt_<kind>_accuracy`.
    Accuracy(Attack),
    /// `cbt_health_max`, as a share of the unit's maximum health.
    MaxHealth,
    /// `cbt_threat_generated_modifier_percentage`.
    Threat,
    /// `rtg_armor` as a share (Sundered: armour down).
    Armour,
    /// `abl_time_pushback_modifier_percentage`: the share of cast pushback
    /// taken away (1000: none at all, as in cover).
    PushbackResist,
    /// `cbtStealthEffectiveLevel` (stat 49), in levels per mille: a class
    /// stealth gives 15, a vanish 100 (`stealth`).
    StealthLevel,
    /// `cbtStealthDetectEffectiveLevel` (stat 50), in levels per mille.
    DetectionLevel,
    /// Flat bonus damage added to ability damage, in hundredths (`Centi`).
    BonusDamage,
    /// Flat bonus healing added to ability healing, in hundredths (`Centi`).
    BonusHealing,
    /// Critical multiplier (`Surge`) added in per mille (100 = +10%).
    Surge,
    /// Shield chance added in per mille (100 = +10%).
    Shield,
    /// Shield absorption added in per mille (100 = +10%).
    Absorb,
    /// Alacrity pace added in per mille (100 = +10% pace).
    Alacrity,
}

/// What an aura does each tick: damage (or healing) per tick, from the
/// tables at the caster's level as a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuraTick {
    pub every: Ms,
    pub amount: Centi,
    pub heal: bool,
    pub attack: Attack,
    pub damage_type: DamageType,
    pub can_crit: bool,
    /// The share of the damage a tick deals that the aura's source heals
    /// for, per mille (the action's `HealthStealPercentage`).
    pub lifesteal: i32,
    /// The share of the wearer's maximum health a healing tick restores,
    /// per mille (`Heal` with `AmountPercent`: Force Barrier heals 1% a
    /// tick). 0 for a flat heal or a damage tick.
    pub max_health_share: i32,
}

/// `tag.abl.debuff.bleed` (FNV-1a 64-bit, upper case), carried by bleed
/// debuffs: a talent that grants extra damage against bleeding targets
/// checks for it.
pub const TAG_DEBUFF_BLEED: i64 = -5_643_010_121_147_927_334;
/// `tag.abl.debuff.burn`: carried by burning debuffs.
pub const TAG_DEBUFF_BURN: i64 = -6_420_945_024_899_329_533;
/// `tag.abl.debuff.accuracy_reduced`: carried by accuracy debuffs, Unsteady
/// among them.
pub const TAG_DEBUFF_ACCURACY_REDUCED: i64 = -1_328_232_926_306_458_186;

/// A shield on its wearer (`effAction_AbsorbDamage`): it takes `cut` per
/// mille of each hit (of Force and tech attacks only, when `force_tech`),
/// up to `amount` in all (0: no limit while it lasts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Absorb {
    pub amount: Centi,
    pub cut: i32,
    pub force_tech: bool,
}

/// The kind of debuff a cleanse removes (`CleanseKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanseKind {
    Physical,
    Tech,
    Force,
    Mental,
}

/// One buff or debuff, as its effect record sets it up.
#[derive(Debug, Clone, PartialEq)]
pub struct AuraDef {
    /// The effect record's own id (its name hashed as an ability's is), for
    /// its name and icon on the HUD and in the combat log.
    pub id: AbilityId,
    /// The ability whose record it is: a `Dispel` or `HasEffect` naming an
    /// ability means its effects.
    pub from: AbilityId,
    /// Shown in the buff tray (true) or the debuff tray.
    pub positive: bool,
    /// Kept off the HUD (`SetHidden`): it still works.
    pub hidden: bool,
    pub duration: Ms,
    pub max_stacks: u32,
    /// Per stack, per mille.
    pub stats: Vec<(Stat, i32)>,
    /// The wearer cannot act or move while it lasts.
    pub stun: bool,
    /// The wearer cannot move while it lasts, but can act.
    pub root: bool,
    /// The wearer cannot use abilities while it lasts, except those marked
    /// usable while silenced (`effAction_Silence`).
    pub silence: bool,
    /// The wearer cannot use melee or ranged weapon attacks while it lasts
    /// (pacify / disarm crowd control).
    pub pacify: bool,
    /// Specific abilities locked out while this aura lasts.
    pub lockout_abilities: Vec<AbilityId>,
    /// Abilities carrying any of these tags are locked out while this aura
    /// lasts.
    pub lockout_tags: Vec<i64>,
    /// It came with stealth (`effAction_BecomeStealthed`), so leaving
    /// stealth takes it off.
    pub stealth: bool,
    /// It came with cover, so leaving cover takes it off.
    pub cover: bool,
    /// Its movement speed bonus only applies while the wearer is out of
    /// combat (e.g. `abl.player.sprint` suspends in combat and resumes out
    /// of combat).
    pub out_of_combat_only: bool,
    /// The wearer moves at this percentage of its speed.
    pub slow: Option<u32>,
    pub tick: Option<AuraTick>,
    /// Restored at once on applying, per mille of the wearer's maximum
    /// health after the aura's own `MaxHealth` (Enure).
    pub heal_on_apply: i32,
    pub absorb: Option<Absorb>,
    /// Ends when its wearer takes damage (`OnDamageTaken` removes it): the
    /// crowd control that damage breaks.
    pub breaks_on_damage: bool,
    /// Its record's `ImmuneByResolve` gate: `Some(false)` goes on only
    /// while the wearer is not immune by Resolve (a root), `Some(true)`
    /// only while it is (the slow the same ability leaves instead).
    pub resolve_gate: Option<bool>,
    /// Throws the wearer this far from its source, in cm, when applied
    /// (`effAction_BallisticImpulse`: Force Push).
    pub knockback: i32,
    /// How long that throw is in the air (0: [`KNOCKBACK_MS`]).
    pub knockback_ms: Ms,
    /// The wearer moves at this percentage of its speed when it is faster
    /// than 100 (`ModifyMovementSpeed` above 100%: Nimble Master, sprints).
    pub speed: Option<u32>,
    /// Percentage points it adds to the wearer's speed on top of the
    /// strongest speed buff, for each stack
    /// (`MovementSpeedModificationIsAdditive`: Swiftness's 5).
    pub speed_add: u32,
    /// Charges it starts with and can hold (`SetCharges`): procs that build
    /// up, or are spent a charge at a time. It comes off at none left,
    /// unless it keeps at zero (`SetPersistAtZeroCharge`).
    pub charges: Option<(u32, u32)>,
    pub persist_at_zero: bool,
    /// What it shrugs off while it lasts (`GrantImmunity`).
    pub immune: Immunity,
    /// What it does when something happens to its wearer (its sub-effects
    /// with triggers: procs, charges, clean-up when it ends).
    pub reactions: Vec<Reaction>,
    /// Abilities whose bar slots glow while it lasts (`SetEffectProcs`),
    /// each once it holds at least that many charges (0: at once).
    pub procs: Vec<(AbilityId, u32)>,
    /// Its tags (`SetTags`, each a tag's hash): what a `Dispel`, a
    /// `GrantImmunity` or a charge change by tag names.
    pub tags: Vec<i64>,
    /// Auras carrying any of these tags cannot go on its wearer while it
    /// lasts (`GrantImmunity` by tag).
    pub immune_tags: Vec<i64>,
    /// Changes to abilities' numbers while it lasts (`ModifyMetaStat`):
    /// talents and passives.
    pub meta: Vec<MetaMod>,
    /// What must hold of its wearer for it to go on (its record's gate on
    /// the target's rank: `IfToughness`); judged when it is applied.
    pub requires: Vec<Check>,
    /// Its record's conditions that depend on the moment (combat, cover,
    /// stealth, range, the target's life); checked when it goes on and
    /// before each of its periodic ticks (`effCondition_*`).
    pub runtime: Vec<Check>,
    /// A share of the damage its wearer takes goes to whoever put it on
    /// (`effAction_RedirectDamage`: Guard).
    pub redirect: Option<Redirect>,
    /// The record of the same ability whose icon and description show
    /// while the wearer is out of the redirect's range (`Guard`'s
    /// "Out of range." record, `guard_desat`).
    pub out_of_range: Option<AbilityId>,
    /// Hidden look records that play while the wearer is at the range each
    /// one's gate checks (`Guard`'s `/24/4` `guard_aura` and `/24/6`
    /// `guard_caster_aura`).
    pub looks: Vec<AuraLook>,
    /// This aura is a channel's own state: it lasts while its wearer is
    /// activating the ability it came from (`from`), and comes off when
    /// the channel ends.
    pub channel_bound: bool,
    /// Attacks on its wearer come back at the attacker
    /// (`effAction_ReflectDamage`: Saber Reflect).
    pub reflect: Option<Reflect>,
    /// Stat changes that hold only against a unit carrying a tagged aura
    /// (`effAction_ApplyConditionalStatMod`, `...MetaStatMod`).
    pub conditional: Vec<Conditional>,
    /// Alacrity does not shorten its duration or ticks
    /// (`effIgnoreAlacrity`).
    pub ignore_alacrity: bool,
    /// Whether its knockback also knocks the wearer down
    /// (`effParam_Knockdown`).
    pub knockdown: Knockdown,
    /// Whose applications share its stacks, and what the stack limit
    /// counts (`effStackLimitIs*`).
    pub stacking: Stacking,
    /// Which debuff category a cleanse removes this aura as; `None` for a
    /// buff or an untyped debuff.
    pub cleanse_kind: Option<CleanseKind>,
    /// Whether this aura stays on its wearer through defeat and revive
    /// (Stims, passive gear/implant/tactical effects).
    pub persists_through_defeat: bool,
    /// When `Some(tag)`, applying this aura removes any existing aura on the
    /// target that carries `tag` (e.g. only one Stim active at a time).
    pub exclusive_tag: Option<i64>,
}

/// Whether a knockback knocks its target down (`cbtKnockdown_*`). The
/// install's knockbacks hold `Never` or `Immediately`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Knockdown {
    /// No knockback, or one that leaves the target on their feet.
    #[default]
    Never,
    Immediately,
    Possibly,
    Eventually,
}

impl Knockdown {
    /// From the record's `cbtKnockdown` value (1 to 4).
    pub fn from_gom(v: i64) -> Self {
        match v {
            2 => Knockdown::Immediately,
            3 => Knockdown::Possibly,
            4 => Knockdown::Eventually,
            _ => Knockdown::Never,
        }
    }
}

/// How an aura's stacks are shared (`effStackLimitIsByCaster`,
/// `effStackLimitIsByTag`, `effStackLimitRelevantTags` and
/// `effStackLimitIsMultiTarget`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stacking {
    /// Each caster's applications stack apart from other casters'.
    pub by_caster: bool,
    /// The limit counts every aura on the wearer that carries one of
    /// `tags`, not only this one.
    pub by_tag: bool,
    pub tags: Vec<i64>,
    /// The limit counts the aura across all its wearers.
    pub multi_target: bool,
}

/// `effAction_RedirectDamage`: `share` per mille of each hit on the wearer
/// goes to the aura's source instead (`ReduceDamage`: the wearer is spared
/// it), when the source is alive and within `range` cm, and (`players`)
/// only of attacks by players, as Guard's own description has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redirect {
    pub share: i32,
    pub players: bool,
    pub range: i32,
}

/// A hidden look record an aura plays by range: Guard's tether on the ward
/// (`guard_aura`) while its guardian is near, and its mark on the guardian
/// (`guard_caster_aura`) while it is far. The range is the record's own
/// `InRange` gate on the distance from the aura's source to its wearer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuraLook {
    pub id: AbilityId,
    pub min_cm: Option<i32>,
    pub max_cm: Option<i32>,
}

impl AuraLook {
    /// Whether the look plays at this squared distance in cm.
    pub fn holds_at(&self, dist2: i64) -> bool {
        self.min_cm.is_none_or(|m| dist2 >= i64::from(m).pow(2))
            && self.max_cm.is_none_or(|m| dist2 <= i64::from(m).pow(2))
    }
}

/// `effAction_ReflectDamage`: `share` per mille of each attack of a kind it
/// lists comes back at the attacker, at most `cap` a hit; with `absorb` the
/// wearer takes none of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reflect {
    pub share: i32,
    pub absorb: bool,
    pub melee: bool,
    pub ranged: bool,
    pub force: bool,
    pub tech: bool,
    pub cap: Centi,
}

impl Reflect {
    /// Whether it turns back an attack of this kind.
    pub fn takes(&self, attack: Attack) -> bool {
        match attack {
            Attack::Melee => self.melee,
            Attack::Ranged => self.ranged,
            Attack::Force => self.force,
            Attack::Tech => self.tech,
        }
    }
}

/// A stat change that holds only while the other side of a hit or heal (or,
/// `on_wearer`, the wearer itself) carries an aura with `tag`, put on by
/// the wearer when `own`.
#[derive(Debug, Clone, PartialEq)]
pub struct Conditional {
    pub tag: i64,
    pub own: bool,
    pub on_wearer: bool,
    pub change: CondChange,
}

/// What a conditional change changes.
#[derive(Debug, Clone, PartialEq)]
pub enum CondChange {
    Stat(Stat, i32),
    Meta(MetaMod),
}

/// Whether a rank (`cbtToughness_*`) compares to `value` as `cmp`
/// (`cbtComparison_*`) says.
pub fn toughness_holds(rank: u8, cmp: u8, value: u8) -> bool {
    match cmp {
        2 => rank < value,
        3 => rank > value,
        4 => rank == value,
        5 => rank <= value,
        6 => rank >= value,
        _ => true,
    }
}

/// How long a passive lasts: as long as its wearer has it.
pub const PERMANENT: Ms = Ms::MAX / 4;

/// What an aura makes its wearer immune to (`effAction_GrantImmunity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Immunity {
    /// Stuns, roots, slows and knockbacks.
    pub control: bool,
    /// All damage.
    pub damage: bool,
}

/// When an aura's reaction runs (`effTrigger_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    /// The wearer's attack or damage over time landed (`OnDamageDealt`).
    DamageDealt,
    /// The wearer took damage (`OnDamageTaken`).
    DamageTaken,
    /// The wearer avoided an attack: it missed, or was parried, deflected,
    /// dodged or resisted (`OnDamageTaken` with those results).
    Avoided,
    /// The wearer healed someone (`OnHealingDealt`).
    HealingDealt,
    /// The wearer was healed (`OnHealingTaken`).
    HealingTaken,
    /// The wearer used an ability (`OnAbilityActivate`,
    /// `OnAbilityPostActivate`).
    AbilityUsed,
    /// The aura comes off, however it ends (`OnPreRemove`).
    Removed,
    /// The aura ran its whole time (`OnTimerExpired`).
    Expired,
    /// The wearer went into, or out of, combat.
    EnterCombat,
    ExitCombat,
    /// The wearer's attack killed something (`OnKill`).
    Kill,
    /// The aura gained, or lost, charges (`OnChargesIncreased`,
    /// `OnChargesDecreased`).
    ChargesUp,
    ChargesDown,
    /// Another aura went on the wearer (`OnEffectReceived`): the checks
    /// name its tags (`Check::Received`).
    EffectReceived,
    /// The wearer is about to die (`OnPreDeath`): what its auras do as it
    /// falls (a damage over time spreading, a last proc).
    PreDeath,
    /// The wearer moved (`OnMove`): what breaks when it moves.
    Moved,
    /// The aura made one of its periodic ticks (`OnTick`).
    Tick,
}

/// Whom a reaction's check or deed is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whom {
    /// The aura's wearer.
    Wearer,
    /// Who put the aura on (`effTargetOverride_Caster` of a debuff).
    Source,
    /// The other side of what happened: what the wearer hit, who hit it
    /// (`TriggerTarget`, `TriggerCaster`).
    Other,
    /// The wearer's companion (`effTargetOverride_Companion`); nobody when
    /// it has none out.
    Companion,
    /// The player whose companion the wearer is (`Master`).
    Master,
    /// The wearer and the members of its group (`PartyMembers`,
    /// `RaidMembers`); the wearer alone when it has no group.
    Group,
}

/// A condition a reaction checks when it runs (`effCondition_*`).
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// The hit or heal behind it was a critical.
    Critical,
    /// A roll under this many per mille (`RandomChance`).
    Chance(u32),
    /// `who` carries an aura of this record, or (negated) does not
    /// (`HasEffect`, `NotHasEffect`).
    Has {
        who: Whom,
        aura: AbilityId,
        negated: bool,
    },
    /// The ability behind it is one of these.
    Ability(Vec<AbilityId>),
    /// The ability behind it carries one of these tags.
    AbilityTag(Vec<i64>),
    /// `who` carries an aura with one of these tags, or (negated) none.
    HasTag {
        who: Whom,
        tags: Vec<i64>,
        negated: bool,
    },
    /// The aura holds exactly this many charges (`IfCharges`).
    Charges(u32),
    /// The aura is on this periodic tick (`OnTick` with `TickNumber`, 1 for
    /// the first tick).
    TickNumber(u32),
    /// `who`'s health compares to this many per mille of its maximum as
    /// `cmp` says (`cbtComparison_*`), or (negated) does not (`IfHealth`).
    Health {
        who: Whom,
        cmp: u8,
        per_mille: i32,
        negated: bool,
    },
    /// The other side is an enemy of the wearer (`IsEnemy`), or (false) a
    /// friend (`IsFriend`).
    Enemy(bool),
    /// `who`'s rank (`cbtToughness_*`, as `Unit::toughness`) compares to
    /// `value` by `cmp` (`cbtComparison_*`: 2 <, 3 >, 4 =, 5 <=, 6 >=), or
    /// (negated) does not (`IfToughness`).
    Toughness {
        who: Whom,
        cmp: u8,
        value: u8,
        negated: bool,
    },
    /// The aura that just went on (`On::EffectReceived`) carries one of
    /// these tags, and (`from_source`) came from this aura's source; a
    /// refresh counts only with `refreshes`.
    Received {
        tags: Vec<i64>,
        from_source: bool,
        refreshes: bool,
    },
    /// `who`'s resource compares to `amount` (hundredths) as `cmp` says
    /// (`HasSpecifiedResourceAmount`).
    Resource { who: Whom, cmp: u8, amount: Centi },
    /// `who` is the aura's source, or (negated) is not (`IsTargetCaster`).
    IsSource { who: Whom, negated: bool },
    /// `who` is in the wearer's group (the wearer itself counts), or
    /// (negated) is not (`IsPartyMember`).
    InGroup { who: Whom, negated: bool },
    /// Every check in the list holds (conditions joined with AND).
    All(Vec<Check>),
    /// At least one check in the list holds (conditions joined with OR).
    Any(Vec<Check>),
    /// The check does not hold (`Else`, or a negated compound condition).
    Not(Box<Check>),
    /// `who` is alive (`IsAlive`), or (negated) dead (`IsDead`).
    Alive { who: Whom, negated: bool },
    /// `who` is in combat (`IsInCombat`, `IsNotInCombat`).
    InCombat { who: Whom, negated: bool },
    /// `who` is crouched in cover (`IsInCover`, `IsNotInCover`).
    InCover { who: Whom, negated: bool },
    /// `who` is stealthed (`IsStealthed`, `IsNotStealthed`).
    Stealthed { who: Whom, negated: bool },
    /// `who` holds two weapons (`IsDualWielding`, `IsNotDualWielding`).
    DualWielding { who: Whom, negated: bool },
    /// `who` is a player (`IsPlayer`, `IsNotPlayer`).
    Player { who: Whom, negated: bool },
    /// The distance from the aura's source to its wearer lies within the
    /// bounds (`InRange`), in cm. `range_type` is `cbtRangeCheckType`: 1
    /// the target's center, 2 to melee distance (the center less the larger
    /// body's radius), 3 the ground target center.
    InRange {
        min_cm: Option<i32>,
        max_cm: Option<i32>,
        range_type: i64,
        negated: bool,
    },
    /// `who` is the source's primary target (`IfPrimaryTarget`).
    PrimaryTarget { who: Whom, negated: bool },
    /// The strike landed (`IfSpellHit`). Target auras are applied only
    /// after a hit lands, so it holds unless negated.
    SpellHit { negated: bool },
}

/// What a reaction does (its actions).
#[derive(Debug, Clone, PartialEq)]
pub enum Deed {
    /// Puts an aura on (`CallEffect` of a lasting record).
    Apply(Box<AuraDef>),
    /// Takes this aura itself off (`RemoveEffect`).
    RemoveSelf,
    /// Takes every aura of this record off (`Dispel` by ability or effect).
    Remove(AbilityId),
    /// Takes every aura with one of these tags off (`Dispel` by tag).
    RemoveTagged(Vec<i64>),
    /// Adds (or spends) charges (`ModifyCharges`): on this aura, or (tags
    /// given) on the auras with one of these tags.
    Charges { tags: Vec<i64>, n: i32 },
    /// Moves an ability's cooldown on by this many ms; `None` finishes it
    /// (`ModifyCooldown`, `ResetTimer`).
    Cooldown(AbilityId, Option<i64>),
    /// Restores this many per mille of the maximum health (`Heal`).
    Heal(i32),
    /// Restores (or spends) this much resource, in hundredths
    /// (`RestoreForce`, `RestoreEnergy`, `RestoreActionPoints`).
    Resource(Centi),
    /// Strikes for this much (`SpellDamage`, `WeaponDamage` in a proc).
    Damage(AuraTick),
    /// The aura starts its whole time again (`ResetTimer`: Rebuke
    /// "refreshes to its full duration when attacked").
    ResetTimer,
    /// Its source uses this ability on the deed's target at once, free and
    /// off the global cooldown (`ExecuteAbility`).
    Execute(AbilityId),
    /// The target's cast or channel stops (`AbilityCancel`).
    CancelCast,
    /// Moves an ability's cooldown on by this share of what is left, per
    /// mille (`ModifyCooldown` with `IsPercentage`; -1000 finishes it).
    CooldownShare(AbilityId, i32),
    /// Gives (or takes) charges of an ability that holds them
    /// (`ModifyAbilityCharges`); on one that holds a single charge, a
    /// charge given finishes its cooldown.
    AbilityCharges(AbilityId, i32),
    /// Moves an ability's recharge (the next charge of one holding several,
    /// else its cooldown) on by this many ms (`ModifyRechargeTime`).
    Recharge(AbilityId, i64),
    /// Lengthens (or shortens) the auras on the target carrying one of
    /// these tags by this many ms (`ModifyActiveDuration`).
    Extend { tags: Vec<i64>, ms: i64 },
    /// Costs the target health, per mille of what it has and of its
    /// maximum (`SpendHealth`); it never kills.
    SpendHealth { of_current: i32, of_max: i32 },
    /// Starts an ability's cooldown for this many ms, before alacrity
    /// unless `paced` is false (`effAction_Cooldown`: stealth's cooldown
    /// as it breaks).
    StartCooldown {
        ability: AbilityId,
        ms: Ms,
        paced: bool,
    },
    /// Does `then` only when every check holds at the moment it runs
    /// (a land deed whose record's conditions depend on the moment).
    When { checks: Vec<Check>, then: Box<Deed> },
    /// Removes matching debuffs from the target; an empty list removes every
    /// debuff.
    Cleanse(Vec<CleanseKind>),
    /// Runs a Hydra script's event (`ExecuteHydraHook`): the game does it,
    /// from [`crate::Event::Hook`].
    Hook {
        /// The script's record id; `None` when the effect names none.
        script: Option<u64>,
        event: String,
        /// The event may be the target's own script's.
        on_target: bool,
    },
    /// Breaks the target out of any stun, root, knockdown or stagger and
    /// drains its Resolve bar.
    BreakCrowdControl,
}

/// One of an aura's reactions: when it runs, what it checks, whom its
/// deeds go to and what they are.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaction {
    pub on: On,
    /// It fires at most once in this many ms (`effParam_RateLimitInterval`:
    /// a proc's internal cooldown); 0 for no limit.
    pub every: Ms,
    pub checks: Vec<Check>,
    pub to: Whom,
    pub deeds: Vec<Deed>,
}

/// A change to abilities' numbers (`effAction_ModifyMetaStat`): to every
/// ability, or to the ones listed.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaMod {
    pub abilities: Vec<AbilityId>,
    /// Or the abilities carrying one of these tags.
    pub tags: Vec<i64>,
    pub stat: MetaStat,
    /// Per mille for shares, ms for times.
    pub value: i32,
}

/// The ability numbers a talent changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaStat {
    /// Damage it deals, per mille more.
    Damage,
    /// Healing it does, per mille more.
    Healing,
    /// Chance it criticals, per mille added.
    Critical,
    /// Its cooldown, ms (negative shorter).
    Cooldown,
    /// Its cost, per mille more (negative cheaper).
    Cost,
    /// Its cost, in hundredths of the resource more (negative cheaper): a
    /// talent's "costs 1 less Focus".
    CostFlat,
    /// Its accuracy, per mille added.
    Accuracy,
    /// How long its auras last, ms (`STAT_eff_time_duration`).
    Duration,
    /// Its cast time, ms (`STAT_abl_time_casting`); at none left it is
    /// instant.
    CastTime,
    /// Its reach, cm (`STAT_abl_range_max`).
    Range,
    /// Its global cooldown, ms (`STAT_abl_time_global_cooldown`); at none
    /// left it is off the global cooldown.
    Gcd,
    /// The internal cooldown of its auras' procs, ms
    /// (`STAT_eff_trigger_rate_limit_modifier_fixed`).
    ProcRest,
    /// The chance of its auras' procs, per mille added
    /// (`STAT_eff_trigger_proc_chance_percent_modifier_fixed`).
    ProcChance,
    /// Its channel's length, ms (`STAT_abl_time_channeling`; negative
    /// shorter).
    ChannelTime,
    /// Its auras' tick interval, ms (`STAT_eff_time_tick`; negative
    /// shorter).
    TickTime,
    /// Extra damage on a critical hit, per mille added
    /// (`STAT_cbt_*_critical_damage`): adds to the caster's surge.
    CritDamage,
    /// Armour penetration, per mille (`STAT_cbt_armor_penetration`): that
    /// share of the target's armour reduction is taken away.
    ArmorPen,
    /// Its cast's pushback resistance, per mille added
    /// (`STAT_abl_time_pushback_modifier_percentage`).
    PushbackResist,
    /// Nonzero lets it be used while its user moves
    /// (`STAT_abl_cast_while_moving`).
    CastWhileMoving,
    /// Threat it generates, per mille more
    /// (`STAT_cbt_threat_generated_modifier_percentage`).
    Threat,
    /// How much its auras' absorb can take, per mille more
    /// (`STAT_eff_action_absorb_damage_max_modifier_percentage`).
    AbsorbMax,
    /// How far its knockback throws, per mille more
    /// (`STAT_eff_action_ballistic_impulse_momentum_modifier_fixed`).
    Knockback,
    /// How many charges its auras start with, added
    /// (`STAT_eff_charges_initial`).
    AuraChargesInitial,
    /// How many charges its auras can hold, added
    /// (`STAT_eff_charges_max`).
    AuraChargesMax,
    /// Its area-of-effect radius, cm added
    /// (`STAT_eff_target_aoe_sphere_radius_modifier_fixed`: 0.1 is one metre).
    AoeRadius,
    /// More damage against targets below 30% of their maximum health, per
    /// mille (`STAT_cbt_damage_done_if_target_health_low_modifier_percentage`).
    DamageLowHealth,
    /// More damage against bleeding targets, per mille
    /// (`STAT_cbt_damage_done_if_target_bleeding_modifier_percentage`).
    DamageVsBleeding,
    /// More damage against burning targets, per mille
    /// (`STAT_cbt_damage_done_if_target_on_fire_modifier_percentage`).
    DamageVsBurning,
    /// More damage against targets whose accuracy is reduced, per mille
    /// (`STAT_cbt_damage_done_if_target_accuracy_reduced_modifier_percentage`).
    DamageVsAccuracyReduced,
    /// The share of damage dealt that its attacker heals for, per mille
    /// added (`STAT_abl_lifesteal_modifier_fixed`).
    LifestealFixed,
    /// That share, per mille more
    /// (`STAT_abl_lifesteal_modifier_percentage`).
    LifestealPercent,
}

impl AuraDef {
    /// An aura that does nothing yet, shown as a buff, for `duration`.
    pub fn new(id: AbilityId, duration: Ms) -> AuraDef {
        AuraDef {
            id,
            from: id,
            positive: true,
            hidden: false,
            duration,
            max_stacks: 1,
            stats: vec![],
            stun: false,
            root: false,
            silence: false,
            pacify: false,
            lockout_abilities: vec![],
            lockout_tags: vec![],
            stealth: false,
            cover: false,
            out_of_combat_only: false,
            slow: None,
            tick: None,
            heal_on_apply: 0,
            absorb: None,
            breaks_on_damage: false,
            resolve_gate: None,
            knockback: 0,
            knockback_ms: 0,
            speed_add: 0,
            speed: None,
            charges: None,
            persist_at_zero: false,
            immune: Immunity::default(),
            reactions: vec![],
            procs: vec![],
            tags: vec![],
            immune_tags: vec![],
            meta: vec![],
            requires: vec![],
            runtime: vec![],
            redirect: None,
            out_of_range: None,
            looks: vec![],
            channel_bound: false,
            reflect: None,
            conditional: vec![],
            ignore_alacrity: false,
            knockdown: Knockdown::Never,
            stacking: Stacking::default(),
            cleanse_kind: None,
            persists_through_defeat: false,
            exclusive_tag: None,
        }
    }

    /// Whether it lasts as long as its wearer has it (a passive).
    pub fn permanent(&self) -> bool {
        self.duration >= PERMANENT
    }
}

/// Builds the toggleable out-of-combat Sprint aura (`abl.player.sprint`) at
/// `speed_pct` percent of base run speed (135 = +35% base Sprint; talents
/// grant 150, 165, or 180).
pub fn sprint_aura(speed_pct: u32) -> AuraDef {
    let mut def = AuraDef::new(play::rotation::ability("abl.player.sprint"), PERMANENT);
    def.positive = true;
    def.speed = Some(speed_pct.max(100));
    def.out_of_combat_only = true;
    def.ignore_alacrity = true;
    def
}

/// An aura an ability leaves when it lands: on its user or on its target.
#[derive(Debug, Clone, PartialEq)]
pub struct AuraUse {
    pub aura: AuraDef,
    pub on_self: bool,
    /// Who else it goes to, as its record's target filter names them
    /// (`Whom::Group`, `Whom::Companion`, `Whom::Master`, from the user);
    /// `None`: the user or the target, as `on_self` says.
    pub whom: Option<Whom>,
}

/// An aura running on a unit.
#[derive(Debug, Clone, PartialEq)]
pub struct Aura {
    pub def: AuraDef,
    pub source: EntityId,
    pub target: EntityId,
    pub stacks: u32,
    pub started: Ms,
    pub ends: Ms,
    pub next_tick: Ms,
    /// What its absorb can still take.
    pub absorb_left: Centi,
    /// Maximum health it added, taken away again when it ends.
    pub health_added: Centi,
    /// Charges it holds now (`AuraDef::charges`).
    pub charges: u32,
    /// Periodic ticks it has made since it went on (`OnTick`'s
    /// `TickNumber`, 1 for the first).
    pub ticks: u32,
    /// Taken off before its time (removed, broken, used up, cancelled),
    /// rather than run out.
    pub cut: bool,
}

impl Aura {
    /// The number on its tray icon: its charges, or its stacks when it can
    /// hold more than one; 0 shows none.
    pub fn quantity(&self) -> u32 {
        if self.def.charges.is_some() {
            self.charges
        } else if self.def.max_stacks > 1 {
            self.stacks
        } else {
            0
        }
    }
}

/// Resolve, as SWTOR's server runs it (no client data; community
/// description, the constants are estimates): each stun fills a bar by its
/// length, a full bar makes the unit immune to stuns and roots for a while,
/// and the bar drains.
pub mod resolve_bar {
    use swtor_prep::combat::Ms;
    /// A full bar.
    pub const FULL: i32 = 1_000;
    /// Points a hard stun adds per second it holds.
    pub const PER_STUN_SECOND: i32 = 200;
    /// Points a mezz or a knockdown adds per second it holds.
    pub const PER_MEZZ_SECOND: i32 = 100;
    /// Points a knockback or pull adds.
    pub const KNOCKBACK_RESOLVE: i32 = 200;
    /// How long a full bar holds before its white bar starts draining.
    pub const GRACE_MS: Ms = 5_000;
    /// Points the bar loses each second while not full.
    pub const DRAIN_PER_SECOND: i32 = 25;
    /// Points a full white bar loses each second after its grace.
    pub const WHITE_BAR_DRAIN_PER_SECOND: i32 = 100;
    /// How long a full bar with no overflow keeps the unit immune.
    pub const IMMUNE_MS: Ms = GRACE_MS + FULL as u64 * 1_000 / WHITE_BAR_DRAIN_PER_SECOND as u64;
    /// A root under a full white bar slows by this percentage instead.
    pub const ROOT_SLOW_PERCENT: u32 = 50;
}

impl World {
    fn unit_has_auras(&self, who: EntityId) -> bool {
        self.unit(who).is_none_or(|u| u.has_active_auras)
    }

    /// The sum of a stat over every aura on `who`, per mille.
    pub fn aura_stat(&self, who: EntityId, stat: Stat) -> i32 {
        if !self.unit_has_auras(who) {
            return 0;
        }
        self.auras
            .iter()
            .filter(|a| a.target == who && a.ends > self.now)
            .flat_map(|a| {
                a.def
                    .stats
                    .iter()
                    .filter(move |(s, _)| *s == stat)
                    .map(move |(_, v)| *v * a.stacks as i32)
            })
            .sum()
    }

    /// Whether an aura holds `who` in place.
    pub fn rooted(&self, who: EntityId) -> bool {
        if !self.unit_has_auras(who) {
            return false;
        }
        self.auras
            .iter()
            .any(|a| a.target == who && a.def.root && a.ends > self.now)
    }

    /// Whether an aura silences `who`.
    pub fn silenced(&self, who: EntityId) -> bool {
        if !self.unit_has_auras(who) {
            return false;
        }
        self.auras
            .iter()
            .any(|a| a.target == who && a.def.silence && a.ends > self.now)
    }

    /// Whether an aura pacifies / disarms `who` (blocking weapon attacks).
    pub fn pacified(&self, who: EntityId) -> bool {
        if !self.unit_has_auras(who) {
            return false;
        }
        self.auras
            .iter()
            .any(|a| a.target == who && a.def.pacify && a.ends > self.now)
    }

    /// Whether an active aura locks out `def` by ability id or ability tag.
    pub fn ability_locked_by_aura(&self, who: EntityId, def: &crate::AbilityDef) -> bool {
        if !self.unit_has_auras(who) {
            return false;
        }
        self.auras.iter().any(|a| {
            a.target == who
                && a.ends > self.now
                && (a.def.lockout_abilities.contains(&def.id)
                    || (!a.def.lockout_tags.is_empty()
                        && def.tags.iter().any(|t| a.def.lockout_tags.contains(t))))
        })
    }

    /// The strongest slow an aura puts on `who`, in percent of its speed.
    pub fn aura_slow(&self, who: EntityId) -> Option<u32> {
        if self.rules.dodge
            && self
                .unit(who)
                .is_some_and(|u| self.now < u.slow_immune_until)
        {
            return None;
        }
        if !self.unit_has_auras(who) {
            return None;
        }
        self.auras
            .iter()
            .filter(|a| a.target == who && a.ends > self.now)
            .filter_map(|a| a.def.slow)
            .min()
    }

    /// The auras running on `who`.
    pub fn auras_on(&self, who: EntityId) -> impl Iterator<Item = &Aura> {
        let slice: &[Aura] = if self.unit_has_auras(who) {
            &self.auras
        } else {
            &[]
        };
        slice
            .iter()
            .filter(move |a| a.target == who && a.ends > self.now)
    }

    /// Whether resolve keeps crowd control off `who` now.
    pub fn resolve_immune(&self, who: EntityId) -> bool {
        self.unit(who)
            .is_some_and(|u| self.now < u.resolve_immune_until)
    }

    /// The total stacks of `def` counted toward its limit: its own stacks on
    /// `on` (or per caster, or across all targets), or every aura carrying one
    /// of its stacking tags.
    fn aura_stack_total(&self, def: &AuraDef, on: EntityId, by: EntityId, now: Ms) -> u32 {
        let st = &def.stacking;
        self.auras
            .iter()
            .filter(|a| a.ends > now)
            .filter(|a| {
                if st.by_tag && !st.tags.is_empty() {
                    a.def.tags.iter().any(|t| st.tags.contains(t))
                } else {
                    a.def.id == def.id
                }
            })
            .filter(|a| !st.by_caster || a.source == by)
            .filter(|a| st.multi_target || a.target == on)
            .map(|a| a.stacks)
            .sum()
    }

    /// Puts `def` on `on`, from `by`: refreshed and stacked when `by`'s copy
    /// is already there.
    pub fn apply_aura(&mut self, by: EntityId, on: EntityId, def: &AuraDef) {
        let now = self.now;
        // Its record's conditions that depend on the moment (in combat,
        // in cover, in range, alive): judged when it goes on.
        if !def.runtime.is_empty() {
            let ctx = crate::reaction::Ctx {
                other: (by != on).then_some(by),
                ..Default::default()
            };
            if !def
                .runtime
                .iter()
                .all(|c| self.eval_check(on, by, ctx, c, None))
            {
                return;
            }
        }
        let Some(u) = self.unit(on) else { return };
        if !u.alive() {
            return;
        }
        if def
            .resolve_gate
            .is_some_and(|immune| immune != self.resolve_immune(on))
        {
            return;
        }
        // Talents may change its tick, absorb, knockback or charges.
        let tuned = self.tuned_aura(by, def);
        let def = tuned.as_ref().unwrap_or(def);
        // A root under a full white bar slows by half instead of holding.
        let softened;
        let def = if def.root && !def.stun && self.resolve_immune(on) {
            softened = AuraDef {
                root: false,
                slow: Some(def.slow.map_or(resolve_bar::ROOT_SLOW_PERCENT, |s| {
                    s.min(resolve_bar::ROOT_SLOW_PERCENT)
                })),
                ..def.clone()
            };
            &softened
        } else {
            def
        };
        let cc = def.stun || def.root;
        if cc && self.resolve_immune(on) {
            return;
        }
        // An immunity keeps crowd control from anyone else off.
        let control = cc || def.slow.is_some() || def.knockback > 0;
        if control && by != on && self.immune(on).control {
            return;
        }
        if !def.tags.is_empty()
            && self
                .auras_on(on)
                .any(|a| a.def.immune_tags.iter().any(|t| def.tags.contains(t)))
        {
            return;
        }
        // A boss shrugs off a stun, as `World::stun` has it.
        if def.stun && !u.staggerable {
            return;
        }
        // Its record's gate on the wearer's rank.
        if !def.requires.iter().all(|c| match c {
            Check::Toughness {
                cmp,
                value,
                negated,
                ..
            } => toughness_holds(u.toughness, *cmp, *value) != *negated,
            _ => true,
        }) {
            return;
        }
        // Talents lengthen what an ability leaves (`STAT_eff_time_duration`),
        // and alacrity shortens periodic ticking auras (DoTs and HoTs) unless
        // `effIgnoreAlacrity` freezes their base duration and tick interval.
        let base_duration = if def.permanent() {
            def.duration
        } else {
            (def.duration as i64 + i64::from(self.meta(by, def.from, MetaStat::Duration))).max(0)
                as Ms
        };
        let duration =
            if def.permanent() || base_duration == 0 || def.tick.is_none() || def.ignore_alacrity {
                base_duration
            } else {
                let pace = self.effective_pace(by);
                swtor_prep::combat::paced(base_duration, pace).max(crate::TICK)
            };
        let ends = if def.permanent() {
            PERMANENT
        } else {
            now + duration.max(crate::TICK)
        };
        // One guard at a time: a redirect its source put on someone else
        // comes off.
        if def.redirect.is_some() {
            let others: Vec<(EntityId, AbilityId)> = self
                .auras
                .iter()
                .filter(|a| {
                    a.source == by && a.target != on && a.def.redirect.is_some() && a.ends > now
                })
                .map(|a| (a.target, a.def.id))
                .collect();
            for (who, id) in others {
                self.remove_aura(who, id);
            }
        }
        // Exclusive category: applying a Stim replaces any previous Stim.
        if let Some(ex_tag) = def.exclusive_tag {
            let mut to_remove = Vec::new();
            for a in &self.auras {
                if a.target == on
                    && a.def.id != def.id
                    && (a.def.tags.contains(&ex_tag) || a.def.exclusive_tag == Some(ex_tag))
                {
                    to_remove.push(a.def.id);
                }
            }
            for id in to_remove {
                self.remove_aura(on, id);
            }
        }
        let initial_charges = def.charges.map_or(0, |(initial, _)| initial);
        let cap = def.max_stacks.max(1);
        let total_before = self.aura_stack_total(def, on, by, now);
        let existing = self.auras.iter().position(|a| {
            a.def.id == def.id
                && a.target == on
                && a.ends > now
                && (!def.stacking.by_caster || a.source == by)
        });
        if existing.is_none() && total_before >= cap {
            if def.stacking.multi_target {
                let st = &def.stacking;
                let oldest = self
                    .auras
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.ends > now)
                    .filter(|(_, a)| {
                        if st.by_tag && !st.tags.is_empty() {
                            a.def.tags.iter().any(|t| st.tags.contains(t))
                        } else {
                            a.def.id == def.id
                        }
                    })
                    .filter(|(_, a)| !st.by_caster || a.source == by)
                    .min_by_key(|(_, a)| (a.started, a.ends))
                    .map(|(idx, _)| idx);
                if let Some(idx) = oldest {
                    if self.auras[idx].stacks > 1 {
                        self.auras[idx].stacks -= 1;
                    } else {
                        self.auras[idx].ends = now;
                        self.auras[idx].cut = true;
                        self.expire_auras(now);
                    }
                }
            } else if def.stacking.by_tag && !def.stacking.tags.is_empty() {
                for a in &mut self.auras {
                    if a.target == on
                        && a.ends > now
                        && a.def.tags.iter().any(|t| def.stacking.tags.contains(t))
                        && (!def.stacking.by_caster || a.source == by)
                        && a.ends < ends
                    {
                        a.ends = ends;
                    }
                }
                return;
            }
        }
        let stacks = match existing {
            Some(i) => {
                let a = &mut self.auras[i];
                if total_before < cap {
                    a.stacks = (a.stacks + 1).min(cap);
                }
                a.source = by;
                a.ends = ends;
                if let Some(ab) = def.absorb {
                    a.absorb_left = ab.amount;
                }
                a.charges = a.charges.max(initial_charges);
                a.stacks
            }
            None => {
                let mut health_added = 0;
                let share = def
                    .stats
                    .iter()
                    .filter(|(s, _)| *s == Stat::MaxHealth)
                    .map(|(_, v)| *v)
                    .sum::<i32>();
                if let Some(u) = self.unit_mut(on)
                    && share != 0
                {
                    health_added = u.max_hp * i64::from(share) / 1_000;
                    u.max_hp += health_added;
                    if health_added > 0 {
                        u.hp += health_added;
                    }
                    u.hp = u.hp.clamp(1, u.max_hp);
                }
                self.auras.push(Aura {
                    def: def.clone(),
                    source: by,
                    target: on,
                    stacks: 1,
                    started: now,
                    ends,
                    next_tick: now + def.tick.map_or(Ms::MAX / 2, |t| t.every.max(crate::TICK)),
                    absorb_left: def.absorb.map_or(0, |a| a.amount),
                    health_added,
                    charges: initial_charges,
                    ticks: 0,
                    cut: false,
                });
                1
            }
        };
        if let Some(u) = self.unit_mut(on) {
            u.has_active_auras = true;
        }
        self.events.push(Event::AuraApplied {
            who: on,
            by,
            aura: def.id,
            stacks,
            until: ends,
        });
        // The wearer's other auras that wait for an effect to arrive.
        self.react(
            on,
            On::EffectReceived,
            crate::reaction::Ctx {
                other: Some(by),
                ability: Some(def.id),
                refresh: existing.is_some(),
                ..Default::default()
            },
        );
        if def.heal_on_apply > 0
            && let Some(u) = self.unit_mut(on)
        {
            let before = u.hp;
            u.hp = (u.hp + u.max_hp * i64::from(def.heal_on_apply) / 1_000).min(u.max_hp);
            let amount = u.hp - before;
            self.events.push(Event::Healed {
                by,
                on,
                ability: def.id,
                amount,
                critical: false,
            });
        }
        if def.knockback > 0 && by != on {
            let flight = if def.knockback_ms > 0 {
                def.knockback_ms
            } else {
                KNOCKBACK_MS
            };
            let moved = self.knock_back(by, on, def.knockback, flight);
            if moved && def.knockdown != Knockdown::Never {
                // An instant throw keeps its target down for its flight;
                // a lasting one for the aura's time.
                let down = if duration == 0 { flight } else { duration };
                self.knock_down(by, on, def.id, down);
            }
        }
        if def.stun {
            self.stun(by, on, def.id, duration);
        }
        if def.silence {
            let until = self.now.saturating_add(duration);
            self.silence(by, on, def.id, until);
        }
        if def.pacify {
            let casting_weapon = self
                .unit(on)
                .and_then(|u| u.caster.activating)
                .and_then(|c| self.abilities.get(c.ability as usize))
                .is_some_and(|d| d.attack.is_weapon() && !d.flags.useable_while_silenced);
            if casting_weapon {
                let until = self.now.saturating_add(duration);
                self.silence(by, on, def.id, until);
            }
        }
        // A hard stun fills Resolve at 200 a second and a mezz (a stun that
        // damage breaks) at 100. A root fills none, even one damage breaks.
        if def.stun {
            self.fill_resolve(on, duration, !def.breaks_on_damage);
        }
    }

    /// A hard stun or a mezz fills `who`'s resolve bar; a full one makes it
    /// immune.
    pub(crate) fn fill_resolve(&mut self, who: EntityId, ms: Ms, hard_stun: bool) {
        let per = if hard_stun {
            resolve_bar::PER_STUN_SECOND
        } else {
            resolve_bar::PER_MEZZ_SECOND
        };
        let points = per * ms as i32 / 1_000;
        self.fill_resolve_points(who, points);
    }

    /// Adds `points` to `who`'s resolve bar. Overflow past a full bar
    /// extends its white bar, and the bar makes the unit immune to crowd
    /// control until the white bar drains away.
    pub(crate) fn fill_resolve_points(&mut self, who: EntityId, points: i32) {
        let now = self.now;
        let until = {
            let Some(u) = self.unit_mut(who) else { return };
            if points <= 0 || now < u.resolve_immune_until {
                return;
            }
            let total = u.resolve + points;
            let overflow = (total - resolve_bar::FULL).max(0);
            u.resolve = total.min(resolve_bar::FULL);
            if u.resolve < resolve_bar::FULL {
                return;
            }
            // Immunity starts once the crowd control now on it ends, and
            // overflow adds to the white bar's length.
            let held = u.stunned_until.max(u.knocked_down_until).max(now);
            let overflow_ms =
                overflow as u64 * 1_000 / resolve_bar::WHITE_BAR_DRAIN_PER_SECOND as u64;
            let grace = held + resolve_bar::GRACE_MS + overflow_ms;
            u.resolve_grace_until = u.resolve_grace_until.max(grace);
            let drain =
                resolve_bar::FULL as u64 * 1_000 / resolve_bar::WHITE_BAR_DRAIN_PER_SECOND as u64;
            u.resolve_immune_until = u.resolve_immune_until.max(u.resolve_grace_until + drain);
            u.resolve_immune_until
        };
        self.events.push(Event::ResolveFull { who, until });
    }

    /// Takes off every aura of `id` on `who` (a break on damage, a cleanse).
    pub fn remove_aura(&mut self, who: EntityId, id: AbilityId) {
        let now = self.now;
        for a in &mut self.auras {
            if a.target == who && (a.def.id == id || a.def.from == id) && a.ends > now {
                a.ends = now;
                a.cut = true;
            }
        }
        self.expire_auras(now);
    }

    /// The player takes one of their own buffs off (a right-click in the
    /// buff tray): only a buff that shows, never a debuff or a passive.
    pub fn cancel_aura(&mut self, who: EntityId, id: AbilityId) {
        let cancellable = self
            .auras_on(who)
            .any(|a| a.def.id == id && a.def.positive && !a.def.hidden && !a.def.permanent());
        if cancellable {
            self.remove_aura(who, id);
        }
    }

    /// What the auras on `who` make it immune to.
    pub fn immune(&self, who: EntityId) -> Immunity {
        let mut out = Immunity::default();
        for a in self.auras_on(who) {
            out.control |= a.def.immune.control;
            out.damage |= a.def.immune.damage;
        }
        out
    }

    /// The sum of a talent's or passive's change to one of `ability`'s
    /// numbers over the auras on `who` (`MetaMod`).
    pub fn meta(&self, who: EntityId, ability: AbilityId, stat: MetaStat) -> i32 {
        let tags: &[i64] = self.ability(ability).map_or(&[], |d| d.tags.as_slice());
        self.auras_on(who)
            .flat_map(|a| {
                a.def
                    .meta
                    .iter()
                    .filter(move |m| {
                        m.stat == stat
                            && if m.abilities.is_empty() && m.tags.is_empty() {
                                true
                            } else {
                                m.abilities.contains(&ability)
                                    || m.tags.iter().any(|t| tags.contains(t))
                            }
                    })
                    .map(move |m| m.value * a.stacks.max(1) as i32)
            })
            .sum()
    }

    /// `def` with the talent changes to the ability that leaves it
    /// (`STAT_eff_time_tick`, `STAT_eff_action_absorb_damage_max_modifier_percentage`,
    /// `STAT_eff_action_ballistic_impulse_momentum_modifier_fixed`, `STAT_eff_charges_*`).
    /// `None` when no talent changes it.
    fn tuned_aura(&self, by: EntityId, def: &AuraDef) -> Option<AuraDef> {
        let mut out: Option<AuraDef> = None;
        let get = |stat: MetaStat| self.meta(by, def.from, stat);
        if let Some(t) = def.tick {
            let change = get(MetaStat::TickTime);
            let pace = if def.ignore_alacrity {
                100
            } else {
                self.effective_pace(by)
            };
            if change != 0 || pace != 100 {
                let base_every = (t.every as i64 + i64::from(change))
                    .clamp(crate::TICK as i64, (Ms::MAX / 4) as i64)
                    as Ms;
                let every = if pace != 100 {
                    swtor_prep::combat::paced(base_every, pace).max(crate::TICK)
                } else {
                    base_every
                };
                if every != t.every {
                    let a = out.get_or_insert_with(|| def.clone());
                    if let Some(tick) = a.tick.as_mut() {
                        tick.every = every;
                    }
                }
            }
        }
        if let Some(ab) = def.absorb {
            let pct = get(MetaStat::AbsorbMax);
            if pct != 0 {
                let a = out.get_or_insert_with(|| def.clone());
                if let Some(absorb) = a.absorb.as_mut() {
                    absorb.amount = (ab.amount * i64::from(1_000 + pct).max(0) / 1_000).max(0);
                }
            }
        }
        if def.knockback > 0 {
            let pct = get(MetaStat::Knockback);
            if pct != 0 {
                let a = out.get_or_insert_with(|| def.clone());
                a.knockback = (def.knockback * (1_000 + pct) / 1_000).max(0);
            }
        }
        if let Some((initial, max)) = def.charges {
            let di = get(MetaStat::AuraChargesInitial);
            let dm = get(MetaStat::AuraChargesMax);
            if di != 0 || dm != 0 {
                let a = out.get_or_insert_with(|| def.clone());
                a.charges = Some((
                    (initial as i32 + di).max(0) as u32,
                    (max as i32 + dm).max(1) as u32,
                ));
            }
        }
        out
    }

    /// Whether a conditional change on an aura `who` wears holds against
    /// `other`: the unit it asks about carries an aura with its tag (put on
    /// by `who` when it must be its own).
    fn cond_holds(&self, who: EntityId, other: Option<EntityId>, c: &Conditional) -> bool {
        let Some(about) = (if c.on_wearer { Some(who) } else { other }) else {
            return false;
        };
        self.auras_on(about)
            .any(|x| x.def.tags.contains(&c.tag) && (!c.own || x.source == who))
    }

    /// A stat's conditional changes (`ApplyConditionalStatMod`) on `who`'s
    /// auras that hold against `other`, per mille.
    pub fn cond_stat(&self, who: EntityId, other: EntityId, stat: Stat) -> i32 {
        let mut sum = 0;
        for a in self.auras_on(who) {
            for c in &a.def.conditional {
                if let CondChange::Stat(s, v) = &c.change
                    && *s == stat
                    && self.cond_holds(who, Some(other), c)
                {
                    sum += *v * a.stacks.max(1) as i32;
                }
            }
        }
        sum
    }

    /// An ability number's conditional changes
    /// (`ApplyConditionalMetaStatMod`) on `who`'s auras that hold against
    /// `other`.
    pub fn cond_meta(
        &self,
        who: EntityId,
        other: EntityId,
        ability: AbilityId,
        stat: MetaStat,
    ) -> i32 {
        let tags: &[i64] = self.ability(ability).map_or(&[], |d| d.tags.as_slice());
        let mut sum = 0;
        for a in self.auras_on(who) {
            for c in &a.def.conditional {
                if let CondChange::Meta(m) = &c.change
                    && m.stat == stat
                    && (m.abilities.is_empty() && m.tags.is_empty()
                        || m.abilities.contains(&ability)
                        || m.tags.iter().any(|t| tags.contains(t)))
                    && self.cond_holds(who, Some(other), c)
                {
                    sum += m.value * a.stacks.max(1) as i32;
                }
            }
        }
        sum
    }

    /// The abilities whose bar slots glow for `who` now (`SetEffectProcs`),
    /// each with the aura that lights it.
    pub fn proc_glows(&self, who: EntityId) -> Vec<(AbilityId, AbilityId)> {
        let mut out = vec![];
        for a in self.auras_on(who) {
            for &(p, charges) in &a.def.procs {
                if a.charges >= charges {
                    out.push((a.def.id, p));
                }
            }
        }
        out
    }

    /// Ends the channel state auras whose wearer is no longer activating
    /// the ability they came from.
    fn end_channel_auras(&mut self, now: Ms) {
        if !self.auras.iter().any(|a| a.def.channel_bound) {
            return;
        }
        let units = &self.units;
        let abilities = &self.abilities;
        for a in &mut self.auras {
            if !a.def.channel_bound || a.ends <= now {
                continue;
            }
            let still = units.iter().find(|u| u.id == a.target).is_some_and(|u| {
                u.caster.activating.is_some_and(|c| {
                    abilities
                        .get(c.ability as usize)
                        .is_some_and(|d| d.id == a.def.from)
                })
            });
            if !still {
                a.ends = now;
                a.cut = true;
            }
        }
    }

    /// Whether the source of `a` is alive and within `range` cm of its
    /// wearer, as its redirect (Guard) reads the distance.
    pub fn aura_in_range(&self, a: &Aura, range: i32) -> bool {
        let (Some(s), Some(t)) = (self.unit(a.source), self.unit(a.target)) else {
            return false;
        };
        s.alive() && s.reaches(t, range)
    }

    /// Damage and healing over time, then the auras that ran out.
    pub(crate) fn tick_auras(&mut self, now: Ms) {
        self.end_channel_auras(now);
        // Resolve drains at 25/s while not full; a full bar holds its 5 s
        // grace, then its white bar drains at 100/s.
        for u in &mut self.units {
            if u.resolve <= 0 {
                continue;
            }
            if u.resolve_grace_until > 0 {
                if now >= u.resolve_grace_until {
                    u.resolve_carry += resolve_bar::WHITE_BAR_DRAIN_PER_SECOND * crate::TICK as i32;
                    let loss = u.resolve_carry / 1_000;
                    u.resolve_carry %= 1_000;
                    u.resolve = (u.resolve - loss).max(0);
                    if u.resolve == 0 {
                        u.resolve_immune_until = 0;
                        u.resolve_grace_until = 0;
                        u.resolve_carry = 0;
                    }
                }
            } else if now >= u.stunned_until && now >= u.knocked_down_until {
                // It drains only once the unit is free again.
                u.resolve_carry += resolve_bar::DRAIN_PER_SECOND * crate::TICK as i32;
                let loss = u.resolve_carry / 1_000;
                u.resolve_carry %= 1_000;
                u.resolve = (u.resolve - loss).max(0);
                if u.resolve == 0 {
                    u.resolve_carry = 0;
                }
            }
        }
        let mut due = vec![];
        for (i, a) in self.auras.iter_mut().enumerate() {
            if let Some(t) = a.def.tick
                && now >= a.next_tick
                && now <= a.ends
            {
                due.push(i);
                a.ticks += 1;
                a.next_tick += t.every.max(crate::TICK);
            }
        }
        for i in due {
            let a = self.auras[i].clone();
            let Some(t) = a.def.tick else { continue };
            if !self.unit(a.target).is_some_and(|u| u.alive()) {
                continue;
            }
            // Conditions that depend on the moment are judged again on each
            // tick; a tick they fail is skipped and may resume later.
            if !a.def.runtime.is_empty() {
                let ctx = crate::reaction::Ctx {
                    other: (a.source != a.target).then_some(a.source),
                    ..Default::default()
                };
                if !a
                    .def
                    .runtime
                    .iter()
                    .all(|c| self.eval_check(a.target, a.source, ctx, c, Some(&a)))
                {
                    continue;
                }
            }
            self.over_time(a.source, a.target, a.def.id, a.def.from, t, a.stacks);
            if a.def.reactions.iter().any(|r| r.on == On::Tick) {
                self.react_aura(&a, On::Tick, crate::reaction::Ctx::default());
            }
        }
        self.expire_auras(now);
    }

    /// One tick of damage or healing over time. The tick is worked out
    /// when it lands, not when the aura went on: the caster's buffs, its
    /// talents' changes to the ability that put the aura on (`from`), the
    /// target's debuffs and the critical roll are all read at the tick
    /// ([inferred]: SWTOR's over-time effects follow the caster's stat
    /// changes while they run).
    fn over_time(
        &mut self,
        by: EntityId,
        on: EntityId,
        id: AbilityId,
        from: AbilityId,
        t: AuraTick,
        stacks: u32,
    ) {
        let mut amount = t.amount * i64::from(stacks.max(1));
        if t.max_health_share > 0 {
            let max_hp = self.unit(on).map_or(0, |u| u.max_hp);
            amount = amount.saturating_add(
                (max_hp.saturating_mul(i64::from(t.max_health_share)) / 1_000).max(0),
            );
        }
        let stat = if t.heal {
            MetaStat::Healing
        } else {
            MetaStat::Damage
        };
        let mut more = self.meta(by, from, stat);
        if !t.heal && self.target_low_health(on) {
            more += self.meta(by, from, MetaStat::DamageLowHealth);
        }
        if more != 0 {
            amount = amount * i64::from(1_000 + more).max(0) / 1_000;
        }
        let lifesteal = if t.heal {
            0
        } else {
            self.lifesteal_per_mille(by, from, t.lifesteal)
        };
        let inst = crate::PeriodicInstance {
            ability: id,
            source: by,
            target: on,
            tick_amount: amount,
            interval_ms: t.every,
            next_tick: self.now,
            ends: self.now + 1,
            is_heal: t.heal,
            attack: t.attack,
            damage_type: t.damage_type,
            can_crit: t.can_crit,
            lifesteal,
            threat_multiplier: 100,
        };
        // `tick_periodics`, which runs next this step, applies it with every
        // multiplier, as it does the ability-borne ones.
        self.periodics.push(inst);
    }

    /// Takes off the auras whose time is up now.
    pub(crate) fn expire_now(&mut self) {
        self.expire_auras(self.now);
    }

    pub(crate) fn expire_auras(&mut self, now: Ms) {
        if !self.auras.iter().any(|a| a.ends <= now) {
            return;
        }
        let mut ended = vec![];
        self.auras.retain(|a| {
            if a.ends <= now {
                ended.push(a.clone());
                false
            } else {
                true
            }
        });
        for a in ended {
            let still_has = self.auras.iter().any(|x| x.target == a.target);
            if let Some(u) = self.unit_mut(a.target) {
                u.has_active_auras = still_has;
            }
            if a.health_added != 0
                && let Some(u) = self.unit_mut(a.target)
            {
                u.max_hp = (u.max_hp - a.health_added).max(1);
                if u.hp > 0 {
                    u.hp = u.hp.min(u.max_hp);
                }
            }
            if a.def.stun
                && let Some(u) = self.unit_mut(a.target)
                && u.stunned_until > now
            {
                u.stunned_until = now;
            }
            self.events.push(Event::AuraRemoved {
                who: a.target,
                aura: a.def.id,
            });
            // What it does as it goes: its clean-up, or what it leaves when
            // it runs its time.
            if !a.def.reactions.is_empty() {
                let ctx = crate::reaction::Ctx::default();
                if !a.cut {
                    self.react_aura(&a, On::Expired, ctx);
                }
                self.react_aura(&a, On::Removed, ctx);
            }
        }
    }

    /// The percentage of its damage that an attack of `by` on `on` deals under
    /// the player's damage settings ([`crate::DamageScale`]).
    pub(crate) fn damage_share(&self, by: EntityId, on: EntityId, attack: Attack) -> i64 {
        let scale = self.damage_scale;
        if by == on || scale == crate::DamageScale::default() {
            return 100;
        }
        if by == crate::demo::PLAYER {
            return i64::from(if attack.is_weapon() {
                scale.weapon
            } else {
                scale.power
            });
        }
        let ours = |id| self.unit(id).is_some_and(|u| self.is_player_unit(u));
        match (ours(by), ours(on)) {
            (false, true) => i64::from(scale.enemies),
            (true, false) => i64::from(scale.allies),
            _ => 100,
        }
    }

    /// Damage `by` deals to `on` after both sides' auras: damage done and
    /// taken, and the target's reduction for the damage type. The player's
    /// damage settings count here too, because every strike comes through.
    pub(crate) fn aura_scaled_damage(
        &self,
        by: EntityId,
        on: EntityId,
        amount: Centi,
        attack: Attack,
        damage_type: DamageType,
    ) -> Centi {
        if self.immune(on).damage {
            return 0;
        }
        let done = i64::from(
            1_000 + self.aura_stat(by, Stat::DamageDone) + self.cond_stat(by, on, Stat::DamageDone),
        )
        .max(0);
        let taken = i64::from(
            1_000
                + self.aura_stat(on, Stat::DamageTaken)
                + self.cond_stat(on, by, Stat::DamageTaken),
        )
        .max(0);
        let kind = i64::from(1_000 + self.aura_stat(on, Stat::KindDamageTaken(attack))).max(0);
        let cut = i64::from(
            self.aura_stat(on, Stat::Reduction(damage_type))
                .clamp(0, 1_000),
        );
        let amount = amount * done / 1_000 * taken / 1_000 * kind / 1_000 * (1_000 - cut) / 1_000;
        amount * self.damage_share(by, on, attack) / 100
    }

    /// Healing `by` gives `on` after both sides' auras.
    pub(crate) fn aura_scaled_heal(&self, by: EntityId, on: EntityId, amount: Centi) -> Centi {
        let done = i64::from(
            1_000
                + self.aura_stat(by, Stat::HealingDone)
                + self.cond_stat(by, on, Stat::HealingDone),
        )
        .max(0);
        let taken = i64::from(1_000 + self.aura_stat(on, Stat::HealingTaken)).max(0);
        amount * done / 1_000 * taken / 1_000
    }

    /// What `on`'s absorbs take from a hit of `amount`, used up as they
    /// go: the rest gets through.
    pub(crate) fn soak(&mut self, on: EntityId, amount: Centi, attack: Attack) -> (Centi, Centi) {
        let now = self.now;
        let mut left = amount;
        let mut spent = vec![];
        for a in &mut self.auras {
            if left <= 0 || a.target != on || a.ends <= now {
                continue;
            }
            let Some(ab) = a.def.absorb else { continue };
            if ab.force_tech && attack.is_weapon() {
                continue;
            }
            let mut take = left * i64::from(ab.cut.clamp(0, 1_000)) / 1_000;
            if ab.amount > 0 {
                take = take.min(a.absorb_left);
                a.absorb_left -= take;
                if a.absorb_left <= 0 {
                    spent.push(a.def.id);
                    a.ends = now;
                    a.cut = true;
                }
            }
            left -= take;
        }
        if !spent.is_empty() {
            self.expire_auras(now);
        }
        (left, amount - left)
    }

    /// The crowd control that damage breaks, broken: called when `on` takes
    /// damage.
    pub(crate) fn break_on_damage(&mut self, on: EntityId) {
        let now = self.now;
        let mut any = false;
        for a in &mut self.auras {
            if a.target == on && a.def.breaks_on_damage && a.ends > now {
                a.ends = now;
                a.cut = true;
                any = true;
            }
        }
        if any {
            self.expire_auras(now);
        }
    }
}

impl World {
    /// `who`'s stats for one roll of an `attack`, with its auras' defence
    /// (or resist), critical chance, accuracy and armour folded in: as the
    /// attacker its critical chance and accuracy count, as the target its
    /// defence and armour.
    pub fn effective_stats(&self, who: EntityId, attack: Attack) -> crate::resolve::Stats {
        let Some(u) = self.unit(who) else {
            return crate::resolve::Stats::PLAYER;
        };
        let mut s = u.stats;
        if !self.auras.iter().any(|a| a.target == who) {
            return s;
        }
        let defence = self.aura_stat(who, Stat::Defence(attack));
        if attack.is_weapon() {
            s.defence += defence;
        } else {
            s.resist += defence;
        }
        s.crit += self.aura_stat(who, Stat::Critical(attack));
        s.accuracy += self.aura_stat(who, Stat::Accuracy(attack));
        s.surge += self.aura_stat(who, Stat::Surge);
        s.shield += self.aura_stat(who, Stat::Shield);
        s.absorb += self.aura_stat(who, Stat::Absorb);
        s.bonus_damage += i64::from(self.aura_stat(who, Stat::BonusDamage));
        s.bonus_healing += i64::from(self.aura_stat(who, Stat::BonusHealing));
        let armour = self.aura_stat(who, Stat::Armour);
        if armour != 0 {
            s.armour = crate::resolve::scaled_armour_reduction(
                s.armour,
                u.armour_rating,
                i64::from(u.level),
                armour,
            );
        }
        s
    }

    /// `who`'s effective alacrity pace in percent (100 = none), including any
    /// active `Stat::Alacrity` auras (per mille, so 100 = +10% pace).
    pub fn effective_pace(&self, who: EntityId) -> u32 {
        let Some(u) = self.unit(who) else {
            return 100;
        };
        let bonus = self.aura_stat(who, Stat::Alacrity) / 10;
        (u.pace as i32 + bonus).max(1) as u32
    }

    /// `who`'s speed now: nothing while rooted, its slowest slow otherwise.
    pub fn speed_of(&self, who: EntityId) -> i32 {
        let Some(u) = self.unit(who) else { return 0 };
        if self.rooted(who) {
            return 0;
        }
        let mut base = u.speed;
        // The fastest speed buff, plus the points of every additive one
        // ([inferred]: the 311 non-additive speed changes in the install do
        // not stack with each other), then the strongest slow. Out-of-combat
        // speed auras (Sprint) suspend while in combat and resume out of it.
        let in_combat = self.in_combat(who);
        let fastest = self
            .auras_on(who)
            .filter(|a| !a.def.out_of_combat_only || !in_combat)
            .filter_map(|a| a.def.speed)
            .max()
            .filter(|p| *p > 100)
            .unwrap_or(100);
        let added: u32 = self
            .auras_on(who)
            .filter(|a| !a.def.out_of_combat_only || !in_combat)
            .map(|a| a.def.speed_add * a.stacks.max(1))
            .sum();
        let p = fastest + added;
        if p > 100 {
            base = base * p as i32 / 100;
        }
        if self.rules.sprint && u.action_sprinting {
            base = base * (100 + crate::action::ACTION_SPRINT_BONUS_PCT) / 100;
        }
        match self.aura_slow(who) {
            Some(p) => base.min(u.speed * p as i32 / 100),
            None => base,
        }
    }
}

impl World {
    /// The auras an ability leaves on its target, once its strike landed.
    pub(crate) fn apply_target_auras(
        &mut self,
        by: EntityId,
        t: EntityId,
        def: &crate::AbilityDef,
    ) {
        for u in def.auras.iter().filter(|u| !u.on_self && u.whom.is_none()) {
            self.apply_aura(by, t, &u.aura);
        }
    }
}

/// How long a knockback's flight takes when its aura names no time of its
/// own ([estimate]).
pub const KNOCKBACK_MS: Ms = 600;
/// How long a knocked-down unit takes to stand up after its knockdown
/// ends ([estimate]).
pub const KNOCKDOWN_STAND_MS: Ms = 800;

impl World {
    /// Throws `on` straight away from `by`, `cm` further off, along the
    /// ground: a boss, a unit in cover, one immune to knockbacks or one with
    /// a full white bar stays put. A knockback adds Resolve.
    pub fn knock_back(&mut self, by: EntityId, on: EntityId, cm: i32, flight: Ms) -> bool {
        let now = self.now;
        let (Some(from), Some(to)) = (
            self.unit(by).map(|u| u.position),
            self.unit(on)
                .map(|u| (u.position, u.staggerable && !u.knockback_immune, u.in_cover)),
        ) else {
            return false;
        };
        let (at, movable, in_cover) = to;
        if !movable || in_cover || self.resolve_immune(on) {
            return false;
        }
        self.fill_resolve_points(on, resolve_bar::KNOCKBACK_RESOLVE);
        let (dx, dy) = ((at[0] - from[0]) as i64, (at[1] - from[1]) as i64);
        let len = crate::isqrt(dx * dx + dy * dy).max(1);
        let end = [
            at[0] + (dx * i64::from(cm) / len) as i32,
            at[1] + (dy * i64::from(cm) / len) as i32,
            at[2],
        ];
        if let Some(u) = self.unit_mut(on) {
            u.leaping = Some(crate::Leap {
                from: at,
                to: end,
                start: now,
                end: now + flight.max(crate::TICK),
            });
        }
        true
    }

    /// Knocks `who` down for `ms`, plus a short stand-up delay: it cannot
    /// act or move, and its cast breaks. A boss or a unit with a full white
    /// bar shrugs it off.
    pub fn knock_down(&mut self, by: EntityId, who: EntityId, ability: AbilityId, ms: Ms) -> bool {
        let now = self.now;
        let Some(u) = self.unit(who) else {
            return false;
        };
        if !u.staggerable || !u.alive() || self.resolve_immune(who) {
            return false;
        }
        let until = (now + ms + KNOCKDOWN_STAND_MS).max(u.knocked_down_until);
        let broken = {
            let u = self.unit_mut(who).unwrap();
            u.knocked_down_until = until;
            u.blocking = false;
            u.dodge = None;
            u.aiming = false;
            u.action_sprinting = false;
            u.heavy_charge_started_at = None;
            u.light_recovery_until = 0;
            u.caster.break_off(now, swtor_prep::combat::Break::Held)
        };
        self.fill_resolve(who, ms, false);
        self.events.push(Event::KnockedDown {
            who,
            by,
            ability,
            until,
        });
        if let Some(swtor_prep::combat::CastEvent::Broken { ability, .. }) = broken {
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken {
                by: who,
                ability: id,
            });
        }
        true
    }
}

#[cfg(test)]
mod has_active_auras_tests {
    use super::*;
    use crate::{Unit, World};
    use play::{AbilityId, EntityId};

    #[test]
    fn has_active_auras_flag_matches_linear_scan_across_lifecycle() {
        let mut w = World::default();
        let a = EntityId(1);
        let b = EntityId(2);
        w.units = vec![
            Unit::new(a, 10_000, [0, 0, 0], false),
            Unit::new(b, 10_000, [100, 0, 0], true),
        ];

        assert!(!w.unit(a).unwrap().has_active_auras);
        assert!(!w.unit(b).unwrap().has_active_auras);
        assert_eq!(w.aura_stat(a, Stat::Alacrity), 0);
        assert!(!w.rooted(a));
        assert!(!w.silenced(a));
        assert_eq!(w.aura_slow(a), None);
        assert_eq!(w.auras_on(a).count(), 0);

        let mut def = AuraDef::new(AbilityId(42), 1_000);
        def.stats = vec![(Stat::Alacrity, 150)];
        def.root = true;
        def.silence = true;
        def.slow = Some(50);
        w.apply_aura(b, a, &def);

        assert!(w.unit(a).unwrap().has_active_auras);
        assert!(!w.unit(b).unwrap().has_active_auras);
        assert_eq!(w.aura_stat(a, Stat::Alacrity), 150);
        assert!(w.rooted(a));
        assert!(w.silenced(a));
        assert_eq!(w.aura_slow(a), Some(50));
        assert_eq!(w.auras_on(a).count(), 1);
        assert_eq!(w.aura_stat(b, Stat::Alacrity), 0);

        // Expire the aura and verify the flag clears and queries match.
        w.now += 1_500;
        w.expire_now();
        assert!(!w.unit(a).unwrap().has_active_auras);
        assert_eq!(w.aura_stat(a, Stat::Alacrity), 0);
        assert!(!w.rooted(a));
        assert!(!w.silenced(a));
        assert_eq!(w.aura_slow(a), None);
        assert_eq!(w.auras_on(a).count(), 0);

        // Re-apply and scrub combat state; flag must clear again.
        w.apply_aura(b, a, &def);
        assert!(w.unit(a).unwrap().has_active_auras);
        w.scrub_unit_combat_state(a, true);
        assert!(!w.unit(a).unwrap().has_active_auras);
        assert_eq!(w.auras_on(a).count(), 0);
    }
}
