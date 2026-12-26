//! Consumables (Medpacs, Stims, Adrenals), Relics (proc & click), Tacticals,
//! and Legendary Implants.
//!
//! - **Medpacs:** 90-second shared cooldown, once-per-fight combat lockout
//!   (resets on leaving combat or revive), level-scaled flat healing with an
//!   optional 15-second heal-over-time component on prototype/artifact/reusable
//!   tiers, and `Event::Healed` emission.
//! - **Stims:** 8-hour persistent stat buffs (`ignore_alacrity`,
//!   `persists_through_defeat`) that replace any previously active Stim.
//! - **Adrenals:** 15-second burst stat buffs with a shared 180-second
//!   cooldown and once-per-fight combat lockout.
//! - **Relics:** Proc relics (`Serendipitous Assault`, `Focused Retribution`,
//!   `Devastating Vengeance`, `Shield Amplification`, `Fortunate Redoubt`)
//!   with 20-second internal cooldowns (`Reaction::every`), and on-use Click
//!   relics (`Boundless Ages`, `Primeval Fatesealer`, `Imperiling Serenity`,
//!   `Ephemeral Mending`) with a shared 120-second cooldown.
//! - **Tacticals & Legendary Implants:** Permanent passive auras applied while
//!   equipped in the Tactical (`15`) or Implant (`2`, `3`) slots.

use crate::aura::{
    AuraDef, AuraUse, Check, Deed, MetaMod, MetaStat, On, PERMANENT, Reaction, Stat, Whom,
};
use crate::resolve::{self, Attack, DamageType};
use crate::{AbilityDef, Event, Refusal, TargetRule, World};
use play::{AbilityId, EntityId};
use swtor_prep::combat::{Centi, Ms};

/// Shared 90-second Medpac cooldown.
pub const MEDPAC_COOLDOWN_MS: Ms = 90_000;
/// Shared 180-second Adrenal cooldown.
pub const ADRENAL_COOLDOWN_MS: Ms = 180_000;
/// Burst duration for Adrenals (15 seconds).
pub const ADRENAL_DURATION_MS: Ms = 15_000;
/// Persistent duration for Stims (8 hours).
pub const STIM_DURATION_MS: Ms = 8 * 60 * 60 * 1_000;
/// Proc relic buff duration (6 seconds).
pub const RELIC_PROC_DURATION_MS: Ms = 6_000;
/// Proc relic internal cooldown (20 seconds).
pub const RELIC_PROC_ICD_MS: Ms = 20_000;
/// Click relic buff duration (20 seconds).
pub const RELIC_CLICK_DURATION_MS: Ms = 20_000;
/// Click relic shared cooldown (120 seconds).
pub const RELIC_CLICK_COOLDOWN_MS: Ms = 120_000;
/// Shared timer id for on-use Click Relics.
pub const SHARED_CLICK_RELIC_TIMER: u64 = 0x5245_4c49_435f_4344;
/// Exclusive category tag for Stims (only one Stim active at a time).
pub const TAG_STIM: i64 = 0x5354_494d_5f43_4154;

/// What a used item is, for the kinds a character uses up on themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumableKind {
    Medpac,
    Stim,
    Adrenal,
}

impl ConsumableKind {
    /// Where the game's records keep them. Schematics, decorations and other
    /// items named after one are filed elsewhere.
    const FAMILIES: [&'static str; 6] = [
        "itm.potion.",
        "itm.medpac.",
        "itm.stim.",
        "itm.adrenal.",
        "itm.consumable.",
        "itm.med.",
    ];

    /// The kind of an item by its `itm.*` record and its name, or by its name
    /// alone when it has no record. `None` for everything else.
    pub fn of(record: Option<&str>, name: &str) -> Option<Self> {
        let record = record.map(str::to_ascii_lowercase);
        if let Some(record) = &record
            && !Self::FAMILIES.iter().any(|f| record.starts_with(f))
        {
            return None;
        }
        let kind = |text: &str| {
            [
                ("adrenal", Self::Adrenal),
                ("stim", Self::Stim),
                ("medpac", Self::Medpac),
            ]
            .into_iter()
            .find_map(|(word, kind)| text.contains(word).then_some(kind))
        };
        kind(&name.to_ascii_lowercase()).or_else(|| kind(record.as_deref()?))
    }
}

/// Level-scaled healing parameters for a Medpac.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MedpacSpec {
    /// Immediate flat heal in hundredths (`Centi`), before critical/healing-taken modifiers.
    pub flat_heal: Centi,
    /// Optional heal-over-time amount per tick (`Centi`). 0 for instant-only medpacs.
    pub hot_per_tick: Centi,
    /// Total duration of the HoT component in ms (typically 15,000 ms).
    pub hot_duration_ms: Ms,
    /// Tick interval of the HoT component in ms (typically 3,000 ms).
    pub hot_tick_ms: Ms,
    /// Whether the medpac is reusable (not consumed from the bag on use).
    pub reusable: bool,
}

impl MedpacSpec {
    /// Builds a level-scaled Medpac specification.
    ///
    /// Uses a quadratic level curve calibrated to SWTOR's standard medpac tiers
    /// (around 450 HP at level 1, ~14,000 HP at level 50, ~48,000 HP at level 80)
    /// scaled by item quality (`1`..=`4`), with a 15-second HoT on prototype (`3`)
    /// and artifact/reusable (`4`+) medpacs.
    pub fn for_level(level: u8, quality: u32, reusable: bool) -> Self {
        let lvl = i64::from(level.max(1));
        // Base HP restored in whole points: 400 + 40*lvl + 7*lvl^2
        let base_hp = 400 + 40 * lvl + 7 * lvl * lvl;
        let q_mult = match quality {
            0..=1 => 85,
            2 => 100,
            3 => 115,
            _ => 130,
        };
        let flat_heal = (base_hp * q_mult / 100) * 100;
        let hot_per_tick = if quality >= 3 || reusable {
            (flat_heal * 12 / 100).max(100)
        } else {
            0
        };
        Self {
            flat_heal,
            hot_per_tick,
            hot_duration_ms: if hot_per_tick > 0 { 15_000 } else { 0 },
            hot_tick_ms: if hot_per_tick > 0 { 3_000 } else { 0 },
            reusable,
        }
    }
}

/// Category of 8-hour Stim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StimKind {
    /// Mastery + Power (DPS / Healers).
    Versatile,
    /// Accuracy + Critical (DPS).
    Proficient,
    /// Endurance (Max Health) + Defense (Tanks).
    Fortitude,
}

/// Category of 15-second burst Adrenal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdrenalKind {
    /// Power burst (Bonus Damage & Bonus Healing).
    Attack,
    /// Critical & Surge burst.
    Critical,
    /// Healing Done & Bonus Healing burst.
    Triage,
    /// Armor & Shield/Absorb burst.
    Absorb,
}

/// Category of internal-cooldown Proc Relic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcRelicKind {
    /// Power proc on damage/healing dealt.
    SerendipitousAssault,
    /// Mastery proc on damage/healing dealt.
    FocusedRetribution,
    /// Critical & Surge proc on damage/healing dealt.
    DevastatingVengeance,
    /// Absorb proc on damage taken.
    ShieldAmplification,
    /// Defense proc on damage taken.
    FortunateRedoubt,
}

/// Category of on-use Click Relic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickRelicKind {
    /// Power on-use.
    BoundlessAges,
    /// Alacrity on-use.
    PrimevalFatesealer,
    /// Defense on-use.
    ImperilingSerenity,
    /// Healing on-use.
    EphemeralMending,
}

/// Representative Tactical item effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TacticalKind {
    /// +1% stacking damage/healing per attack up to 5 stacks (simplified as +5% DamageDone).
    OverwhelmingOffense,
    /// +5% Defense and +5% Damage Reduction (Kinetic/Energy).
    GritTeeth,
    /// +10% Healing Done and +5% Max Health.
    LifeWarden,
    /// +10% Critical chance on periodic/tech damage (+50 per mille crit).
    CauterizedCoronary,
    /// +5% Alacrity pace.
    Spitfire,
}

/// Representative Legendary Implant set-bonus passive effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendaryImplantKind {
    /// +5% Mastery / Force & Tech damage (`+50` DamageDone, `+30` Crit).
    ForceTraining,
    /// +5% Ranged/Tech damage and +2% Accuracy.
    BallisticConcentrator,
    /// +5% Shield Chance and +5% Absorb.
    Retaliators,
    /// +5% Alacrity pace.
    DynamicForce,
    /// +5% Critical Multiplier (Surge) and +3% Critical Chance.
    LockedAndLoaded,
    /// +5% Healing Done and +3% Alacrity.
    Overclocked,
}

fn level_power_centi(level: u8) -> i32 {
    let lvl = i32::from(level.max(1));
    // Scales smoothly from ~15.00 at level 1 to ~250.00 at level 80.
    (12 + lvl * 3) * 100
}

/// Builds the 8-hour persistent [`AuraDef`] for a Stim.
pub fn stim_aura(ability: AbilityId, kind: StimKind, level: u8) -> AuraDef {
    let power = level_power_centi(level);
    let mut def = AuraDef::new(ability, STIM_DURATION_MS);
    def.positive = true;
    def.ignore_alacrity = true;
    def.persists_through_defeat = true;
    def.exclusive_tag = Some(TAG_STIM);
    def.tags = vec![TAG_STIM];
    def.stats = match kind {
        StimKind::Versatile => vec![
            (Stat::BonusDamage, power),
            (Stat::BonusHealing, power),
            (Stat::Critical(Attack::Melee), 15),
            (Stat::Critical(Attack::Ranged), 15),
            (Stat::Critical(Attack::Force), 15),
            (Stat::Critical(Attack::Tech), 15),
        ],
        StimKind::Proficient => vec![
            (Stat::Accuracy(Attack::Melee), 30),
            (Stat::Accuracy(Attack::Ranged), 30),
            (Stat::Accuracy(Attack::Force), 30),
            (Stat::Accuracy(Attack::Tech), 30),
            (Stat::Critical(Attack::Melee), 25),
            (Stat::Critical(Attack::Ranged), 25),
            (Stat::Critical(Attack::Force), 25),
            (Stat::Critical(Attack::Tech), 25),
        ],
        StimKind::Fortitude => vec![
            (Stat::MaxHealth, 50),
            (Stat::Defence(Attack::Melee), 25),
            (Stat::Defence(Attack::Ranged), 25),
        ],
    };
    def
}

/// Builds the 15-second burst [`AuraDef`] for an Adrenal.
pub fn adrenal_aura(ability: AbilityId, kind: AdrenalKind, level: u8) -> AuraDef {
    let burst_power = level_power_centi(level) * 3;
    let mut def = AuraDef::new(ability, ADRENAL_DURATION_MS);
    def.positive = true;
    def.ignore_alacrity = true;
    def.stats = match kind {
        AdrenalKind::Attack => vec![
            (Stat::BonusDamage, burst_power),
            (Stat::BonusHealing, burst_power),
        ],
        AdrenalKind::Critical => vec![
            (Stat::Critical(Attack::Melee), 100),
            (Stat::Critical(Attack::Ranged), 100),
            (Stat::Critical(Attack::Force), 100),
            (Stat::Critical(Attack::Tech), 100),
            (Stat::Surge, 150),
        ],
        AdrenalKind::Triage => vec![(Stat::HealingDone, 150), (Stat::BonusHealing, burst_power)],
        AdrenalKind::Absorb => vec![
            (Stat::Armour, 300),
            (Stat::Shield, 100),
            (Stat::Absorb, 100),
        ],
    };
    def
}

/// Builds the permanent passive [`AuraDef`] for a Proc Relic with a 20-second
/// internal cooldown (`RELIC_PROC_ICD_MS`) and 30% proc chance.
pub fn proc_relic_aura(
    passive_id: AbilityId,
    buff_id: AbilityId,
    kind: ProcRelicKind,
    level: u8,
) -> AuraDef {
    let proc_power = level_power_centi(level) * 2;
    let mut buff = AuraDef::new(buff_id, RELIC_PROC_DURATION_MS);
    buff.from = passive_id;
    buff.positive = true;
    buff.ignore_alacrity = true;
    buff.stats = match kind {
        ProcRelicKind::SerendipitousAssault => vec![
            (Stat::BonusDamage, proc_power),
            (Stat::BonusHealing, proc_power),
        ],
        ProcRelicKind::FocusedRetribution => vec![
            (Stat::BonusDamage, proc_power * 4 / 5),
            (Stat::BonusHealing, proc_power * 4 / 5),
            (Stat::Critical(Attack::Melee), 25),
            (Stat::Critical(Attack::Ranged), 25),
            (Stat::Critical(Attack::Force), 25),
            (Stat::Critical(Attack::Tech), 25),
        ],
        ProcRelicKind::DevastatingVengeance => vec![
            (Stat::Critical(Attack::Melee), 60),
            (Stat::Critical(Attack::Ranged), 60),
            (Stat::Critical(Attack::Force), 60),
            (Stat::Critical(Attack::Tech), 60),
            (Stat::Surge, 100),
        ],
        ProcRelicKind::ShieldAmplification => vec![(Stat::Absorb, 120)],
        ProcRelicKind::FortunateRedoubt => vec![
            (Stat::Defence(Attack::Melee), 80),
            (Stat::Defence(Attack::Ranged), 80),
        ],
    };

    let trigger = match kind {
        ProcRelicKind::SerendipitousAssault
        | ProcRelicKind::FocusedRetribution
        | ProcRelicKind::DevastatingVengeance => On::DamageDealt,
        ProcRelicKind::ShieldAmplification | ProcRelicKind::FortunateRedoubt => On::DamageTaken,
    };

    let mut passive = AuraDef::new(passive_id, PERMANENT);
    passive.positive = true;
    passive.hidden = true;
    passive.persists_through_defeat = true;
    passive.reactions = vec![Reaction {
        on: trigger,
        every: RELIC_PROC_ICD_MS,
        checks: vec![Check::Chance(300)],
        to: Whom::Wearer,
        deeds: vec![Deed::Apply(Box::new(buff))],
    }];
    passive
}

/// Builds an on-use Click Relic [`AbilityDef`] with a 120-second shared cooldown
/// (`SHARED_CLICK_RELIC_TIMER`) and a 20-second active buff.
pub fn click_relic_ability(
    ability_id: AbilityId,
    buff_id: AbilityId,
    kind: ClickRelicKind,
    level: u8,
) -> AbilityDef {
    let click_power = level_power_centi(level) * 2;
    let mut buff = AuraDef::new(buff_id, RELIC_CLICK_DURATION_MS);
    buff.from = ability_id;
    buff.positive = true;
    buff.ignore_alacrity = true;
    buff.stats = match kind {
        ClickRelicKind::BoundlessAges => vec![
            (Stat::BonusDamage, click_power),
            (Stat::BonusHealing, click_power),
        ],
        ClickRelicKind::PrimevalFatesealer => vec![(Stat::Alacrity, 100)],
        ClickRelicKind::ImperilingSerenity => vec![
            (Stat::Defence(Attack::Melee), 100),
            (Stat::Defence(Attack::Ranged), 100),
        ],
        ClickRelicKind::EphemeralMending => {
            vec![(Stat::HealingDone, 100), (Stat::BonusHealing, click_power)]
        }
    };

    let mut def = AbilityDef::instant(ability_id, 0, 0);
    def.target_rule = TargetRule::SelfOrNone;
    def.on_gcd = false;
    def.cooldown = RELIC_CLICK_COOLDOWN_MS;
    def.shared_timers = vec![SHARED_CLICK_RELIC_TIMER];
    def.flags.ignore_alacrity = true;
    def.auras = vec![AuraUse {
        aura: buff,
        on_self: true,
        whom: None,
    }];
    def
}

/// Builds the permanent passive [`AuraDef`] for a Tactical item.
pub fn tactical_aura(id: AbilityId, kind: TacticalKind) -> AuraDef {
    let mut def = AuraDef::new(id, PERMANENT);
    def.positive = true;
    def.hidden = true;
    def.persists_through_defeat = true;
    match kind {
        TacticalKind::OverwhelmingOffense => {
            def.stats = vec![(Stat::DamageDone, 50), (Stat::HealingDone, 50)];
        }
        TacticalKind::GritTeeth => {
            def.stats = vec![
                (Stat::Defence(Attack::Melee), 50),
                (Stat::Defence(Attack::Ranged), 50),
                (Stat::Reduction(DamageType::Kinetic), 50),
                (Stat::Reduction(DamageType::Energy), 50),
            ];
        }
        TacticalKind::LifeWarden => {
            def.stats = vec![(Stat::HealingDone, 100), (Stat::MaxHealth, 50)];
        }
        TacticalKind::CauterizedCoronary => {
            def.stats = vec![
                (Stat::Critical(Attack::Tech), 50),
                (Stat::Critical(Attack::Force), 50),
            ];
            def.meta = vec![MetaMod {
                abilities: vec![],
                tags: vec![],
                stat: MetaStat::Critical,
                value: 50,
            }];
        }
        TacticalKind::Spitfire => {
            def.stats = vec![(Stat::Alacrity, 50)];
        }
    }
    def
}

/// Builds the permanent passive [`AuraDef`] for a Legendary Implant set bonus.
pub fn legendary_implant_aura(id: AbilityId, kind: LegendaryImplantKind) -> AuraDef {
    let mut def = AuraDef::new(id, PERMANENT);
    def.positive = true;
    def.hidden = true;
    def.persists_through_defeat = true;
    def.stats = match kind {
        LegendaryImplantKind::ForceTraining => vec![
            (Stat::DamageDone, 50),
            (Stat::Critical(Attack::Force), 30),
            (Stat::Critical(Attack::Tech), 30),
        ],
        LegendaryImplantKind::BallisticConcentrator => vec![
            (Stat::DamageDone, 50),
            (Stat::Accuracy(Attack::Ranged), 20),
            (Stat::Accuracy(Attack::Tech), 20),
        ],
        LegendaryImplantKind::Retaliators => vec![(Stat::Shield, 50), (Stat::Absorb, 50)],
        LegendaryImplantKind::DynamicForce => vec![(Stat::Alacrity, 50)],
        LegendaryImplantKind::LockedAndLoaded => vec![
            (Stat::Surge, 50),
            (Stat::Critical(Attack::Melee), 30),
            (Stat::Critical(Attack::Ranged), 30),
        ],
        LegendaryImplantKind::Overclocked => {
            vec![(Stat::HealingDone, 50), (Stat::Alacrity, 30)]
        }
    };
    def
}

impl World {
    /// Uses a Medpac on `who`: enforces the 90-second shared Medpac cooldown
    /// and once-per-fight combat lockout, heals with level-scaled flat + crit
    /// math (`Event::Healed`), and applies an optional HoT aura.
    pub fn use_medpac(
        &mut self,
        who: EntityId,
        ability: AbilityId,
        spec: MedpacSpec,
    ) -> Result<Centi, Refusal> {
        let now = self.now;
        let Some(u) = self.unit(who) else {
            return Err(Refusal::Dead);
        };
        if !u.alive() {
            return Err(Refusal::Dead);
        }
        if u.in_combat && u.medpac_used_in_combat {
            return Err(Refusal::CombatLockout);
        }
        if now < u.medpac_cooldown_until {
            return Err(Refusal::Cooling);
        }

        let stats = self.effective_stats(who, Attack::Tech);
        let healing_mod = 1_000 + self.aura_stat(who, Stat::HealingDone);
        let taken_mod = (1_000 + self.aura_stat(who, Stat::HealingTaken)).max(0);
        let flat_points = (spec.flat_heal / 100) as f32;
        let (raw_heal, critical) =
            resolve::heal(1.0, flat_points, flat_points, 0.0, &stats, &mut self.rng);
        let heal_amount =
            ((raw_heal * i64::from(healing_mod) / 1_000) * i64::from(taken_mod) / 1_000).max(1);

        let u = self.unit_mut(who).unwrap();
        u.medpac_cooldown_until = now + MEDPAC_COOLDOWN_MS;
        if u.in_combat {
            u.medpac_used_in_combat = true;
        }
        let actual = heal_amount.min((u.max_hp - u.hp).max(0));
        u.hp = (u.hp + heal_amount).min(u.max_hp);
        self.events.push(Event::Healed {
            by: who,
            on: who,
            ability,
            amount: actual,
            critical,
        });

        if spec.hot_per_tick > 0 && spec.hot_duration_ms > 0 && spec.hot_tick_ms > 0 {
            let mut hot = AuraDef::new(ability, spec.hot_duration_ms);
            hot.positive = true;
            hot.tick = Some(crate::aura::AuraTick {
                every: spec.hot_tick_ms,
                amount: spec.hot_per_tick,
                heal: true,
                attack: Attack::Tech,
                damage_type: DamageType::Kinetic,
                can_crit: true,
                lifesteal: 0,
                max_health_share: 0,
            });
            self.apply_aura(who, who, &hot);
        }

        Ok(actual)
    }

    /// Uses an 8-hour Stim on `who`: replaces any active Stim and persists
    /// through defeat.
    pub fn use_stim(&mut self, who: EntityId, mut stim: AuraDef) -> Result<(), Refusal> {
        let Some(u) = self.unit(who) else {
            return Err(Refusal::Dead);
        };
        if !u.alive() {
            return Err(Refusal::Dead);
        }
        stim.positive = true;
        stim.persists_through_defeat = true;
        stim.ignore_alacrity = true;
        if stim.exclusive_tag.is_none() {
            stim.exclusive_tag = Some(TAG_STIM);
        }
        if !stim.tags.contains(&TAG_STIM) {
            stim.tags.push(TAG_STIM);
        }
        self.apply_aura(who, who, &stim);
        Ok(())
    }

    /// Uses a 15-second burst Adrenal on `who`: enforces the 180-second shared
    /// Adrenal cooldown and once-per-fight combat lockout.
    pub fn use_adrenal(&mut self, who: EntityId, mut adrenal: AuraDef) -> Result<(), Refusal> {
        let now = self.now;
        let Some(u) = self.unit(who) else {
            return Err(Refusal::Dead);
        };
        if !u.alive() {
            return Err(Refusal::Dead);
        }
        if u.in_combat && u.adrenal_used_in_combat {
            return Err(Refusal::CombatLockout);
        }
        if now < u.adrenal_cooldown_until {
            return Err(Refusal::Cooling);
        }
        let u = self.unit_mut(who).unwrap();
        u.adrenal_cooldown_until = now + ADRENAL_COOLDOWN_MS;
        if u.in_combat {
            u.adrenal_used_in_combat = true;
        }
        adrenal.positive = true;
        adrenal.ignore_alacrity = true;
        self.apply_aura(who, who, &adrenal);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TICK, Unit};
    use play::Aim;
    use play::rotation::ability;

    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);

    fn world() -> World {
        let mut w = World::default();
        let mut me = Unit::new(ME, 20_000, [0, 0, 0], false);
        me.hp = 20_000;
        let mut foe = Unit::new(FOE, 50_000, [200, 0, 0], true);
        foe.hp = 50_000;
        w.units.push(me);
        w.units.push(foe);
        w
    }

    fn run(w: &mut World, ms: Ms) {
        let steps = ms.div_ceil(TICK);
        for _ in 0..steps {
            w.step(&[]);
        }
    }

    #[test]
    fn only_medpacs_stims_and_adrenals_are_consumables() {
        use ConsumableKind as K;
        for (record, name, want) in [
            (
                Some("itm.potion.medpac.medpac_tier01a"),
                "",
                Some(K::Medpac),
            ),
            (Some("itm.potion.stimpack.str_tier01"), "", Some(K::Stim)),
            // Its name wins over the family it is filed in.
            (
                Some("itm.potion.stimpack.x"),
                "Attack Adrenal",
                Some(K::Adrenal),
            ),
            (None, "Reusable Advanced Medpac", Some(K::Medpac)),
            (Some("itm.potion.food.a"), "Rations", None),
            (Some("itm.mat.craft.a"), "Green Goo", None),
            (Some("itm.schem.medpac.a"), "Schematic: Medpac", None),
            (None, "Green Goo", None),
        ] {
            assert_eq!(K::of(record, name), want, "{record:?} {name}");
        }
    }

    #[test]
    fn medpac_once_per_combat_lockout() {
        let mut w = world();
        let medpac_id = ability("itm.medpac.test");
        let spec = MedpacSpec::for_level(50, 3, false);

        // Engage in combat by striking FOE.
        let hit = AbilityDef::instant(ability("t.poke"), 100, 3_000);
        w.abilities.push(hit);
        assert!(
            w.use_ability(ME, ability("t.poke"), Aim::Target(FOE))
                .is_ok()
        );
        w.unit_mut(FOE).unwrap().target = Some(ME);
        run(&mut w, 100);
        assert!(w.unit(ME).unwrap().in_combat);

        // Hurt the player so the medpac actually heals.
        w.unit_mut(ME).unwrap().hp = 1_000;
        let healed = w
            .use_medpac(ME, medpac_id, spec)
            .expect("first medpac succeeds");
        assert!(healed > 0);
        assert!(w.events.iter().any(|e| matches!(e, Event::Healed { by, on, ability: a, .. } if *by == ME && *on == ME && *a == medpac_id)));

        // Second medpac in the same combat is blocked by CombatLockout, even after 90s.
        assert_eq!(
            w.use_medpac(ME, medpac_id, spec),
            Err(Refusal::CombatLockout)
        );
        run(&mut w, MEDPAC_COOLDOWN_MS + 100);
        // Still in combat with FOE alive and targeting/engaged? Let's keep FOE targeting ME.
        if w.unit(ME).unwrap().in_combat {
            assert_eq!(
                w.use_medpac(ME, medpac_id, spec),
                Err(Refusal::CombatLockout)
            );
        }

        // Kill FOE so combat ends, resetting the combat lockout.
        w.unit_mut(FOE).unwrap().hp = 0;
        run(&mut w, 200);
        assert!(!w.unit(ME).unwrap().in_combat);
        assert!(!w.unit(ME).unwrap().medpac_used_in_combat);

        // Now a medpac can be used again.
        w.unit_mut(ME).unwrap().hp = 1_000;
        assert!(w.use_medpac(ME, medpac_id, spec).is_ok());
        // Immediate second use out of combat is blocked by the 90s cooldown.
        assert_eq!(w.use_medpac(ME, medpac_id, spec), Err(Refusal::Cooling));
    }

    #[test]
    fn relic_internal_cooldown_proc() {
        let mut w = world();
        let passive_id = ability("itm.relic.sa.passive");
        let buff_id = ability("itm.relic.sa.buff");
        let passive = proc_relic_aura(passive_id, buff_id, ProcRelicKind::SerendipitousAssault, 80);
        w.apply_aura(ME, ME, &passive);

        // Force 100% proc chance for deterministic test by cloning with Chance(1000).
        let mut guaranteed = passive.clone();
        guaranteed.reactions[0].checks = vec![Check::Chance(1_000)];
        w.remove_aura(ME, passive_id);
        w.apply_aura(ME, ME, &guaranteed);

        let strike = AbilityDef::instant(ability("t.strike"), 500, 3_000);
        w.abilities.push(strike);
        let base_bd = w.effective_stats(ME, Attack::Melee).bonus_damage;

        assert!(
            w.use_ability(ME, ability("t.strike"), Aim::Target(FOE))
                .is_ok()
        );
        run(&mut w, 100);
        // Proc buff should now be active!
        assert!(w.auras_on(ME).any(|a| a.def.id == buff_id));
        assert!(w.effective_stats(ME, Attack::Melee).bonus_damage > base_bd);

        // Wait 7s: buff (6s) expires, but 20s ICD has NOT expired.
        run(&mut w, 7_000);
        assert!(!w.auras_on(ME).any(|a| a.def.id == buff_id));

        // Striking again inside the 20s ICD must NOT re-proc.
        assert!(
            w.use_ability(ME, ability("t.strike"), Aim::Target(FOE))
                .is_ok()
        );
        run(&mut w, 100);
        assert!(!w.auras_on(ME).any(|a| a.def.id == buff_id));

        // Wait past the 20s ICD and strike again: it procs again.
        run(&mut w, 14_000);
        assert!(
            w.use_ability(ME, ability("t.strike"), Aim::Target(FOE))
                .is_ok()
        );
        run(&mut w, 100);
        assert!(w.auras_on(ME).any(|a| a.def.id == buff_id));
    }

    #[test]
    fn stim_persists_through_defeat_and_replaces_previous() {
        let mut w = world();
        let stim_v = stim_aura(ability("itm.stim.versatile"), StimKind::Versatile, 80);
        let stim_f = stim_aura(ability("itm.stim.fortitude"), StimKind::Fortitude, 80);

        assert!(w.use_stim(ME, stim_v.clone()).is_ok());
        assert!(w.auras_on(ME).any(|a| a.def.id == stim_v.id));

        // Defeat and revive: Stim must persist!
        w.unit_mut(ME).unwrap().hp = 0;
        assert!(crate::defeat::revive(&mut w, ME, [0, 0, 0]));
        assert!(w.auras_on(ME).any(|a| a.def.id == stim_v.id));

        // Using Fortitude Stim replaces Versatile Stim.
        assert!(w.use_stim(ME, stim_f.clone()).is_ok());
        assert!(!w.auras_on(ME).any(|a| a.def.id == stim_v.id));
        assert!(w.auras_on(ME).any(|a| a.def.id == stim_f.id));
    }

    #[test]
    fn adrenal_15s_burst_and_combat_lockout() {
        let mut w = world();
        let adr_id = ability("itm.adrenal.attack");
        let adr = adrenal_aura(adr_id, AdrenalKind::Attack, 80);

        let hit = AbilityDef::instant(ability("t.poke2"), 100, 3_000);
        w.abilities.push(hit);
        assert!(
            w.use_ability(ME, ability("t.poke2"), Aim::Target(FOE))
                .is_ok()
        );
        w.unit_mut(FOE).unwrap().target = Some(ME);
        run(&mut w, 100);
        assert!(w.unit(ME).unwrap().in_combat);

        let base_bd = w.effective_stats(ME, Attack::Melee).bonus_damage;
        assert!(w.use_adrenal(ME, adr.clone()).is_ok());
        assert!(w.effective_stats(ME, Attack::Melee).bonus_damage > base_bd);
        assert_eq!(w.use_adrenal(ME, adr), Err(Refusal::CombatLockout));

        run(&mut w, ADRENAL_DURATION_MS + 100);
        assert_eq!(w.effective_stats(ME, Attack::Melee).bonus_damage, base_bd);
    }

    #[test]
    fn click_relic_shared_cooldown_and_alacrity_buff() {
        let mut w = world();
        let r1 = click_relic_ability(
            ability("itm.relic.fatesealer"),
            ability("itm.relic.fatesealer.buff"),
            ClickRelicKind::PrimevalFatesealer,
            80,
        );
        let r2 = click_relic_ability(
            ability("itm.relic.ages"),
            ability("itm.relic.ages.buff"),
            ClickRelicKind::BoundlessAges,
            80,
        );
        w.abilities.extend([r1, r2]);
        assert_eq!(w.effective_pace(ME), 100);
        assert!(
            w.use_ability(ME, ability("itm.relic.fatesealer"), Aim::None)
                .is_ok()
        );
        run(&mut w, 100);
        assert_eq!(w.effective_pace(ME), 110);
        // Second click relic is locked by the shared 120s cooldown.
        assert_eq!(
            w.check_ready(ME, ability("itm.relic.ages")),
            Err(Refusal::Cooling)
        );
    }

    #[test]
    fn tactical_and_legendary_implant_effects() {
        let mut w = world();
        let tac = tactical_aura(ability("itm.tac.spitfire"), TacticalKind::Spitfire);
        let imp = legendary_implant_aura(
            ability("itm.imp.retaliators"),
            LegendaryImplantKind::Retaliators,
        );
        w.apply_aura(ME, ME, &tac);
        w.apply_aura(ME, ME, &imp);

        assert_eq!(w.effective_pace(ME), 105);
        let s = w.effective_stats(ME, Attack::Melee);
        assert_eq!(s.shield, 50);
        assert_eq!(s.absorb, 50);
    }
}
