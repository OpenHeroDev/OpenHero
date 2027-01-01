//! The sim's abilities for a fight, built from the install: the player's
//! class loadout and each enemy's own ability package.
//!
//! [`crate::loadout`] reads which abilities a class or an NPC has, and
//! [`crate::combat::definition`] turns one ability record into a
//! `sim::AbilityDef`. This module joins the two for a whole character, and
//! adds what the records do not say: the level the fight is played at, the
//! health each side has ([`Practice`], `data/combat/practice.txt`), and which
//! ability is a class's interrupt.

use crate::abilities::Ability;
use crate::combat::{self, Attacker, Caster, Keys, Tables};
use crate::loadout;
use fmt_swtor::gom::fields::Fields;
use fmt_swtor::gom::known;
use play::AbilityId;
use swtor_prep::combat::Centi;
use swtor_prep::stats::NpcRank;
use swtor_world::catalog::PrototypeSource;

/// How long an interrupt locks the interrupted ability, in milliseconds.
/// SWTOR's interrupts lock the school of the cast for 4 seconds.
pub const INTERRUPT_LOCK_MS: u64 = 4_000;

/// The numbers a practice fight is played at (`data/combat/practice.txt`):
/// the level, the health of each side, the Trooper's energy rates and a
/// scale on enemy damage. They are [verify] settings, because no record
/// has been read for them yet. The rank ratios are swtor-dx12-emu's
/// measured ones (`NpcHealthCurve.kt`); its base health above level 10 is
/// an estimate, so the base here is a setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Practice {
    pub level: u8,
    /// The player's health, in whole points.
    pub player_health: i64,
    /// A standard enemy's health at this level, in whole points.
    pub npc_base_health: i64,
    /// Each rank's health as a percentage of `npc_base_health`, weakest to
    /// boss.
    pub rank_percent: [i64; 6],
    /// A scale on every enemy hit, in percent.
    pub npc_damage_percent: i64,
    /// Energy and Energy Cells come back faster the more is left: at or
    /// above `energy_steps[0]` percent it returns `energy_rates[0]` a second,
    /// at or above `energy_steps[1]` percent `energy_rates[1]`, at or above
    /// `energy_steps[2]` percent `energy_rates[2]`, and below that
    /// `energy_rates[3]`. Whole points out of 100. Heat uses the same four
    /// rates in reverse order ([verify] the slowest, in `energy_rates[3]`).
    pub energy_steps: [i64; 3],
    pub energy_rates: [i64; 4],
}

impl Default for Practice {
    fn default() -> Practice {
        Practice {
            level: 75,
            player_health: 52_295,
            npc_base_health: 40_000,
            rank_percent: [40, 100, 310, 600, 4_000, 4_000],
            npc_damage_percent: 100,
            // Four tiers: 60% and up at 5 a second, 40..59% at 3, 20..39%
            // at 2, under 20% at 1 ([verify] the slowest rate).
            energy_steps: [60, 40, 20],
            energy_rates: [5, 3, 2, 1],
        }
    }
}

impl Practice {
    /// Reads the settings text: one `name value` line each, `#` for
    /// comments. A name it does not know is an error, so a typo is caught.
    pub fn parse(text: &str) -> Result<Practice, String> {
        let mut out = Practice::default();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let name = parts.next().unwrap_or_default();
            let values: Vec<i64> = parts.map_while(|v| v.parse().ok()).collect();
            let wanted = match name {
                "energy_steps" => 3,
                "energy_rates" => 4,
                _ => 1,
            };
            if values.len() != wanted {
                return Err(format!(
                    "line {}: `{name}` needs {wanted} whole number(s)",
                    index + 1
                ));
            }
            let value = values[0];
            let rank = |r: NpcRank| r as usize;
            match name {
                "level" => out.level = value.clamp(1, 99) as u8,
                "player_health" => out.player_health = value.max(1),
                "npc_base_health" => out.npc_base_health = value.max(1),
                "npc_damage_percent" => out.npc_damage_percent = value.max(0),
                "weak" => out.rank_percent[rank(NpcRank::Weak)] = value.max(1),
                "standard" => out.rank_percent[rank(NpcRank::Standard)] = value.max(1),
                "strong" => out.rank_percent[rank(NpcRank::Strong)] = value.max(1),
                "elite" => out.rank_percent[rank(NpcRank::Elite)] = value.max(1),
                "champion" => out.rank_percent[rank(NpcRank::Champion)] = value.max(1),
                "boss" => out.rank_percent[rank(NpcRank::Boss)] = value.max(1),
                "energy_steps" => out.energy_steps = [values[0], values[1], values[2]],
                "energy_rates" => out.energy_rates = [values[0], values[1], values[2], values[3]],
                other => {
                    return Err(format!("line {}: `{other}` is not a setting", index + 1));
                }
            }
        }
        Ok(out)
    }

    /// The health an enemy of `rank` has, in the sim's hundredths: the base
    /// health times the rank's percentage, rounded to 5 points as the game's
    /// health field reads.
    pub fn health(&self, rank: NpcRank) -> Centi {
        self.health_at(self.npc_base_health, rank)
    }

    /// The same for a base read from the game itself (an NPC's level in the
    /// install's standard table) rather than from this file.
    pub fn health_at(&self, base: i64, rank: NpcRank) -> Centi {
        let points = base.max(1) * self.rank_percent[rank as usize] / 100;
        ((points + 2) / 5 * 5).max(5) * 100
    }

    /// A Smuggler's, Agent's or Trooper's energy pool: 100 points, full,
    /// refilling by the four steps.
    pub fn energy_pool(&self, now: u64) -> swtor_prep::combat::Pool {
        let [high, mid, low] = self.energy_steps;
        let [fast, moderate, slow, very_slow] = self.energy_rates;
        swtor_prep::combat::Pool::new(10_000, 10_000, very_slow * 100, now).with_steps([
            (high, fast * 100),
            (mid, moderate * 100),
            (low, slow * 100),
        ])
    }

    /// A Bounty Hunter's Heat: 0 at rest, 100 overheated. Abilities add heat
    /// and it cools back down, fastest when coolest: 5 a second under 40
    /// heat, 3 from 40 to 59, 2 from 60 to 79, and the slowest rate from
    /// 80 up.
    pub fn heat_pool(&self, now: u64) -> swtor_prep::combat::Pool {
        let [fast, moderate, slow, very_slow] = self.energy_rates;
        swtor_prep::combat::Pool::new(0, 10_000, -fast * 100, now)
            .with_steps([
                (80, -very_slow * 100),
                (60, -slow * 100),
                (40, -moderate * 100),
            ])
            .inverted()
    }
}

/// An enemy's rank from its record's toughness. The values were matched by
/// looking at records whose role is plain: a trash trooper is 3, a Sith
/// Warrior 4, minibosses and droids 5, and a flashpoint boss 11 ([verify]).
pub fn rank_of_toughness(toughness: Option<i64>) -> NpcRank {
    match toughness.unwrap_or(3) {
        i64::MIN..=2 => NpcRank::Weak,
        3 => NpcRank::Standard,
        4 => NpcRank::Strong,
        5 => NpcRank::Elite,
        // The player and companion toughness values: the emulator gives an
        // enemy with one of them a standard enemy's health.
        7 | 8 => NpcRank::Standard,
        6..=10 => NpcRank::Champion,
        _ => NpcRank::Boss,
    }
}

/// A loadout the player can fight with: a class and the advanced class it
/// fights as. Everything else is read from the install's package names:
/// `apc.<class>.base` is the class's shared package,
/// `apc.<class>.<advanced>.base` the advanced class's, and every other
/// `apc.<class>.<advanced>.<name>` package, except `utility` and the
/// `_mods` path tiers, is one of its disciplines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassKit {
    pub class: &'static str,
    /// The advanced class, by its install name. The Vanguard is
    /// `specialist`.
    pub advanced: &'static str,
    /// The weapon it fights with. This is one of two facts the packages do
    /// not give, so it is set here.
    pub weapon: Weapon,
    /// The resource its abilities spend or build. This is the other.
    pub resource: Resource,
}

/// The resource a class's abilities use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    /// The Jedi Knight's Focus: starts empty, attacks build it, holds at
    /// most 12 points, and drains away out of combat.
    Focus,
    /// The Sith Warrior's Rage: as Focus.
    Rage,
    /// The Jedi Consular's and Sith Inquisitor's Force: starts full and
    /// comes back every second. `max` is 600 for the Sage and Sorcerer and
    /// 100 for the Shadow and Assassin.
    Force { max: u16 },
    /// A Smuggler's or Imperial Agent's energy: starts full at 100 points
    /// and comes back by four tiers, faster the more is left.
    Energy,
    /// A Bounty Hunter's heat: starts at 0, abilities add to it up to 100,
    /// and it cools down by four tiers, faster the cooler it is.
    Heat,
    /// A Trooper's energy cells: 100 points shown as 12 cells, regenerating
    /// by the same four tiers as energy.
    Cells,
}

impl Resource {
    /// The HUD resource style (`ENERGY_STYLE_*` in the HUD's ActionScript),
    /// for a Trooper discipline (`""` when none is chosen).
    ///
    /// The Trooper bar has four ammo styles. Each maps to the cell passive
    /// its discipline grants: Plasma Cell (all base Troopers, so Plasma and
    /// Assault Specialist), Ion Cell (Shield Specialist), Armor-piercing
    /// Cell (Gunnery) and High Energy Cell (Tactics, which uses the
    /// armor-piercing clip). Combat Support Cell (Combat Medic) and the
    /// default show the normal style. Which style Combat Support, High
    /// Energy and Hyper Assault Cells show is inferred from the cell names
    /// and clips; the game sets the style itself from the client side.
    pub fn energy_style_for(self, discipline: &str) -> f64 {
        match self {
            Resource::Force { .. } => 1.0,
            Resource::Focus => 2.0,
            Resource::Rage => 3.0,
            Resource::Energy => 4.0,
            Resource::Heat => 5.0,
            Resource::Cells => match discipline {
                "shield_specialist" => 7.0,
                "gunnery" | "tactics" => 8.0,
                "plasmatech" | "assault_specialist" => 6.0,
                _ => 9.0,
            },
        }
    }
}

impl ClassKit {
    /// Whether this class belongs to the Sith Empire (otherwise Galactic Republic).
    pub fn is_empire(self) -> bool {
        matches!(
            self.class,
            "sith_warrior" | "sith_inquisitor" | "bounty_hunter" | "agent"
        )
    }

    /// The class's shared package. Its marked abilities are the ones both
    /// advanced classes get.
    pub fn base(self) -> String {
        format!("apc.{}.base", self.class)
    }

    /// The advanced class's base package, read after [`ClassKit::base`].
    pub fn package(self) -> String {
        format!("apc.{}.{}.base", self.class, self.advanced)
    }

    /// The package a discipline's abilities are listed in.
    pub fn discipline_package(self, key: &str) -> String {
        format!("apc.{}.{}.{key}", self.class, self.advanced)
    }

    /// The discipline path's automatic tiers (`..._mods`). The Operative
    /// Medic's package is `medicine_mods`, not `medic_mods`.
    pub fn discipline_mods_package(self, key: &str) -> String {
        let key = match (self.class, self.advanced, key) {
            ("agent", "operative", "medic") => "medicine",
            _ => key,
        };
        format!("apc.{}.{}.{key}_mods", self.class, self.advanced)
    }

    /// The advanced class's utility choice package.
    pub fn utility_package(self) -> String {
        format!("apc.{}.{}.utility", self.class, self.advanced)
    }

    /// The advanced class's disciplines, in name order, from the package
    /// names in `names` (all names, or those starting with
    /// `apc.<class>.<advanced>.`).
    pub fn disciplines(self, names: &[String]) -> Vec<String> {
        let prefix = format!("apc.{}.{}.", self.class, self.advanced);
        let mut out: Vec<String> = names
            .iter()
            .filter_map(|n| n.strip_prefix(&prefix))
            .filter(|rest| {
                !rest.contains('.')
                    && !rest.ends_with("_mods")
                    && *rest != "base"
                    && *rest != "utility"
            })
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The item quality the player's weapon is read at in the weapon table
/// (`cbtWeaponPerLevelPrototype`, 1 the lowest): premium, the green gear a
/// character levels in. Our choice; the item level is the character's.
pub const PLAYER_WEAPON_QUALITY: i64 = 3;

/// Every record of the weapons and off-hand items new characters start with.
pub const STARTING_ITEMS: &str = "itm.gen.quest.starting_items.";

/// What a new character of the advanced class `advanced` holds: the main-hand
/// weapon's record and the off-hand item's. They are the ones the style's
/// starting package lists (`swtor_world::starting_items` reads it, and a test
/// below compares the two). Force users start with a training blade or an
/// electrostaff, not with a lightsaber.
pub fn starter_weapons(advanced: &str) -> (&'static str, &'static str) {
    const BLADE: &str = "itm.gen.quest.starting_items.mainhand_vibroblade";
    const STAFF: &str = "itm.gen.quest.starting_items.mainhand_electrostaff";
    const PISTOL: &str = "itm.gen.quest.starting_items.mainhand_blaster";
    const RIFLE: &str = "itm.gen.quest.starting_items.mainhand_rifle";
    const SNIPER: &str = "itm.gen.quest.starting_items.mainhand_sniper_rifle";
    const CANNON: &str = "itm.gen.quest.starting_items.mainhand_cannon";
    const FOCUS: &str = "itm.gen.quest.starting_items.offhand_force_focus";
    const GENERATOR: &str = "itm.gen.quest.starting_items.offhand_tech_generator";
    const SHOTGUN: &str = "itm.gen.quest.starting_items.offhand_shotgun";
    const KNIFE: &str = "itm.gen.quest.starting_items.offhand_vibroknife";
    match advanced {
        "sentinel" | "marauder" => (BLADE, BLADE),
        "shadow" | "assassin" => (STAFF, FOCUS),
        "commando" => (CANNON, GENERATOR),
        "specialist" | "vanguard" => (RIFLE, GENERATOR),
        "gunslinger" | "mercenary" => (PISTOL, PISTOL),
        "powertech" => (PISTOL, GENERATOR),
        "scoundrel" => (PISTOL, SHOTGUN),
        "sniper" => (SNIPER, KNIFE),
        "operative" => (RIFLE, KNIFE),
        // The Guardian, the Juggernaut, the Sage and the Sorcerer.
        _ => (BLADE, FOCUS),
    }
}

/// The weapon damage a player of `level` strikes with: the class's starter
/// weapon at its own kind, quality and item level while the character is no
/// higher than that item level, then levelling gear (premium, at the
/// character's level).
pub fn player_weapon(
    source: &dyn PrototypeSource,
    tables: &Tables,
    kit: ClassKit,
    level: u8,
) -> Option<known::WeaponDamage> {
    let level = i64::from(level);
    let starter = source
        .fields_by_name(starter_weapons(kit.advanced).0)
        .ok()
        .and_then(|f| known::WeaponItem::from_fields(&f));
    match starter {
        Some(item) if level <= item.item_level => {
            tables
                .weapon
                .damage(item.spec, item.quality, item.item_level)
        }
        _ => tables
            .weapon
            .damage(kit.weapon.spec(), PLAYER_WEAPON_QUALITY, level),
    }
}

/// Reads an equipped weapon item's damage range from its `itm.*` record name
/// and the archive weapon table (`cbtWeaponPerLevelPrototype`), held to the
/// item rating `limit` when level sync sets one.
pub fn weapon_damage_for_record(
    source: &dyn PrototypeSource,
    tables: &Tables,
    record_name: &str,
    limit: Option<i64>,
) -> Option<known::WeaponDamage> {
    let fields = source.fields_by_name(record_name).ok()?;
    let item = known::WeaponItem::from_fields(&fields)?;
    let grade = known::ItemGrade::from_fields(&fields);
    let grade = limit.map_or(grade, |limit| tables.item_ratings.limited(grade, limit));
    tables
        .weapon
        .damage(item.spec, item.quality, grade.item_level)
}

impl Weapon {
    /// Whether this weapon setup holds a second weapon in the off hand.
    pub fn dual_wielding(self) -> bool {
        matches!(self, Weapon::DualLightsabers | Weapon::DualBlasterPistols)
    }

    /// The weapon kind the install's weapon items name in `cbtWeaponSpec`,
    /// which keys the weapon table: read from the items themselves (a
    /// `mainhand_lightsaber` names the first, a `mainhand_polesaber` the
    /// second, and so on). The main hand only.
    pub fn spec(self) -> u64 {
        match self {
            Weapon::Lightsaber | Weapon::DualLightsabers => 0xe000_34eb_16dd_a0f6,
            Weapon::DoubleBladedLightsaber => 0xe000_0360_0e8d_d7f9,
            Weapon::BlasterRifle => 0xe000_230f_1541_7122,
            Weapon::AssaultCannon => 0xe000_8b25_34d9_50e1,
            Weapon::SniperRifle => 0xe000_28a8_c471_f254,
            Weapon::BlasterPistol | Weapon::DualBlasterPistols => 0xe000_2aab_e8b7_0fa9,
        }
    }
}

/// The weapon a loadout fights with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weapon {
    Lightsaber,
    DualLightsabers,
    DoubleBladedLightsaber,
    BlasterRifle,
    AssaultCannon,
    SniperRifle,
    BlasterPistol,
    DualBlasterPistols,
}

use std::sync::OnceLock;

/// Canonical static string for a known base class key, leaking only if an
/// unknown modded class key is encountered.
fn static_class_key(key: &str) -> &'static str {
    match crate::classes::ClassRoster::options_story_key(key) {
        "jedi_knight" => "jedi_knight",
        "trooper" => "trooper",
        "sith_warrior" => "sith_warrior",
        "bounty_hunter" => "bounty_hunter",
        "jedi_consular" => "jedi_consular",
        "smuggler" => "smuggler",
        "sith_inquisitor" => "sith_inquisitor",
        "agent" => "agent",
        other => Box::leak(other.to_string().into_boxed_str()),
    }
}

/// Canonical static string for a known advanced class key, leaking only if an
/// unknown modded key is encountered.
fn static_advanced_key(key: &str) -> &'static str {
    match crate::classes::ClassRoster::options_advanced_key(key) {
        "guardian" => "guardian",
        "sentinel" => "sentinel",
        "specialist" => "specialist",
        "commando" => "commando",
        "juggernaut" => "juggernaut",
        "marauder" => "marauder",
        "powertech" => "powertech",
        "mercenary" => "mercenary",
        "sage" => "sage",
        "shadow" => "shadow",
        "gunslinger" => "gunslinger",
        "scoundrel" => "scoundrel",
        "sorcerer" => "sorcerer",
        "assassin" => "assassin",
        "operative" => "operative",
        "sniper" => "sniper",
        other => Box::leak(other.to_string().into_boxed_str()),
    }
}

/// The heaviest armor a style wears. The style records carry no field for it,
/// so this table stands in.
pub fn armor_weight(advanced: &str) -> i64 {
    match crate::classes::ClassRoster::options_advanced_key(advanced) {
        "guardian" | "juggernaut" | "specialist" | "powertech" | "commando" | "mercenary" => {
            known::ARMOR_HEAVY_STANDARD
        }
        "sentinel" | "marauder" | "gunslinger" | "scoundrel" | "operative" | "sniper" => {
            known::ARMOR_MEDIUM
        }
        _ => known::ARMOR_LIGHT,
    }
}

/// The main-hand weapon setup for an advanced class key.
pub fn weapon_for_advanced(advanced: &str) -> Weapon {
    match crate::classes::ClassRoster::options_advanced_key(advanced) {
        "guardian" | "juggernaut" | "sage" | "sorcerer" => Weapon::Lightsaber,
        "sentinel" | "marauder" => Weapon::DualLightsabers,
        "shadow" | "assassin" => Weapon::DoubleBladedLightsaber,
        "specialist" | "operative" => Weapon::BlasterRifle,
        "commando" => Weapon::AssaultCannon,
        "sniper" => Weapon::SniperRifle,
        "powertech" | "scoundrel" => Weapon::BlasterPistol,
        "mercenary" | "gunslinger" => Weapon::DualBlasterPistols,
        _ => Weapon::Lightsaber,
    }
}

/// The primary resource pool for an advanced class key.
pub fn resource_for_advanced(advanced: &str) -> Resource {
    match crate::classes::ClassRoster::options_advanced_key(advanced) {
        "guardian" | "sentinel" => Resource::Focus,
        "juggernaut" | "marauder" => Resource::Rage,
        "specialist" | "commando" => Resource::Cells,
        "powertech" | "mercenary" => Resource::Heat,
        "sage" | "sorcerer" => Resource::Force { max: 600 },
        "shadow" | "assassin" => Resource::Force { max: 100 },
        "gunslinger" | "scoundrel" | "operative" | "sniper" => Resource::Energy,
        _ => Resource::Focus,
    }
}

/// The default advanced class key for a base story class key.
pub fn default_advanced_for_class(class: &str) -> &'static str {
    match crate::classes::ClassRoster::options_story_key(class) {
        "jedi_knight" => "guardian",
        "trooper" => "specialist",
        "sith_warrior" => "juggernaut",
        "bounty_hunter" => "powertech",
        "jedi_consular" => "sage",
        "smuggler" => "gunslinger",
        "sith_inquisitor" => "sorcerer",
        "agent" => "operative",
        _ => "guardian",
    }
}

static ROSTER_KITS: OnceLock<Vec<ClassKit>> = OnceLock::new();

/// Builds the list of [`ClassKit`]s from a loaded [`ClassRoster`].
pub fn kits_from_roster(roster: &crate::classes::ClassRoster) -> Vec<ClassKit> {
    let mut kits: Vec<ClassKit> = roster
        .advanced_classes
        .iter()
        .map(|a| {
            let class = static_class_key(&a.story_class_key);
            let advanced = static_advanced_key(&a.key);
            ClassKit {
                class,
                advanced,
                weapon: weapon_for_advanced(advanced),
                resource: resource_for_advanced(advanced),
            }
        })
        .collect();
    // Sort so each class's default advanced class comes first when scanning.
    kits.sort_by_key(|k| {
        let is_default = k.advanced != default_advanced_for_class(k.class);
        (k.class, is_default, k.advanced)
    });
    kits
}

/// Registers the install's [`ClassRoster`] so [`class_kit`] and
/// [`advanced_kit`] resolve from live roster data instead of static tables.
pub fn register_roster(roster: &crate::classes::ClassRoster) {
    let kits = kits_from_roster(roster);
    if !kits.is_empty() {
        let _ = ROSTER_KITS.set(kits);
    }
}

fn kit_for_known_pair(class: &str, advanced: &str) -> ClassKit {
    let class_opt = crate::classes::ClassRoster::options_story_key(class);
    let known_class = matches!(
        class_opt,
        "jedi_knight"
            | "trooper"
            | "sith_warrior"
            | "bounty_hunter"
            | "jedi_consular"
            | "smuggler"
            | "sith_inquisitor"
            | "agent"
    );
    let class_key = if known_class {
        static_class_key(class_opt)
    } else {
        "jedi_knight"
    };
    let adv_opt = crate::classes::ClassRoster::options_advanced_key(advanced);
    let known_adv = matches!(
        adv_opt,
        "guardian"
            | "sentinel"
            | "specialist"
            | "commando"
            | "juggernaut"
            | "marauder"
            | "powertech"
            | "mercenary"
            | "sage"
            | "shadow"
            | "gunslinger"
            | "scoundrel"
            | "sorcerer"
            | "assassin"
            | "operative"
            | "sniper"
    );
    let adv_key = if known_adv {
        static_advanced_key(adv_opt)
    } else {
        default_advanced_for_class(class_key)
    };
    ClassKit {
        class: class_key,
        advanced: adv_key,
        weapon: weapon_for_advanced(adv_key),
        resource: resource_for_advanced(adv_key),
    }
}

/// The kit for a class and one of its advanced classes, resolved from the
/// given [`ClassRoster`].
pub fn advanced_kit_in_roster(
    roster: &crate::classes::ClassRoster,
    class: &str,
    advanced: &str,
) -> ClassKit {
    let kits = kits_from_roster(roster);
    let class_opt = crate::classes::ClassRoster::options_story_key(class);
    let adv_opt = crate::classes::ClassRoster::options_advanced_key(advanced);
    kits.iter()
        .copied()
        .find(|k| k.class == class_opt && k.advanced == adv_opt)
        .unwrap_or_else(|| class_kit_in_roster(roster, class))
}

/// The default kit for a base class key, resolved from the given [`ClassRoster`].
pub fn class_kit_in_roster(roster: &crate::classes::ClassRoster, class: &str) -> ClassKit {
    let kits = kits_from_roster(roster);
    let class_opt = crate::classes::ClassRoster::options_story_key(class);
    kits.iter()
        .copied()
        .find(|k| k.class == class_opt)
        .or_else(|| kits.first().copied())
        .unwrap_or_else(|| kit_for_known_pair(class, ""))
}

/// The kit for a class and one of its advanced classes, or the class's
/// first advanced class when the second name is unknown. Uses the registered
/// [`ClassRoster`] when loaded.
pub fn advanced_kit(class: &str, advanced: &str) -> ClassKit {
    let class_opt = crate::classes::ClassRoster::options_story_key(class);
    let adv_opt = crate::classes::ClassRoster::options_advanced_key(advanced);
    if let Some(kits) = ROSTER_KITS.get()
        && let Some(found) = kits
            .iter()
            .copied()
            .find(|k| k.class == class_opt && k.advanced == adv_opt)
    {
        return found;
    }
    if let Some(kits) = ROSTER_KITS.get()
        && let Some(found) = kits.iter().copied().find(|k| k.class == class_opt)
        && adv_opt != default_advanced_for_class(class_opt)
    {
        return found;
    }
    kit_for_known_pair(class, advanced)
}

impl ClassKit {
    /// Whether the class fights for the Empire. It picks which side's
    /// weapon the player carries, such as a red or a blue lightsaber.
    pub fn imperial(self) -> bool {
        matches!(
            self.class,
            "sith_warrior" | "bounty_hunter" | "sith_inquisitor" | "agent"
        )
    }
}

/// The kit for a class key, or the Jedi Knight's when the key is unknown.
/// Uses the registered [`ClassRoster`] when loaded.
pub fn class_kit(class: &str) -> ClassKit {
    let class_opt = crate::classes::ClassRoster::options_story_key(class);
    if let Some(kits) = ROSTER_KITS.get() {
        if let Some(found) = kits.iter().copied().find(|k| k.class == class_opt) {
            return found;
        }
        if let Some(first) = kits.first().copied() {
            return first;
        }
    }
    kit_for_known_pair(class, default_advanced_for_class(class))
}

/// One character's abilities as the sim plays them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kit {
    /// Every ability, with its install name, in bar order.
    pub abilities: Vec<(sim::AbilityDef, String)>,
    /// The bar: the abilities a key or a brain uses, in order.
    pub bar: Vec<AbilityId>,
    /// The basic attack, when the kit has one.
    pub basic: Option<AbilityId>,
    /// The interrupt, when the kit has one.
    pub interrupt: Option<AbilityId>,
    /// Where each ability's on-screen name is (see
    /// [`crate::abilities::english_names`]).
    pub name_refs: Vec<(AbilityId, (String, u64))>,
    /// Each ability's icon: a file name in `/resources/gfx/icons/`, without
    /// `.dds`, from the record's `ablIconSpec`.
    pub icons: Vec<(AbilityId, String)>,
    /// Each ability's parsed `ablDescriptionTokens` entries for tooltip formatting.
    pub desc_tokens: Vec<(AbilityId, Vec<crate::abilities::DescriptionToken>)>,
    /// Where each of its buffs' and debuffs' on-screen name, tooltip
    /// and icon are (`crate::auras`).
    pub aura_texts: Vec<crate::auras::AuraText>,
    /// What the character's passive abilities, talents and discipline
    /// passives keep on it for good (`crate::auras::passives`): their stat
    /// changes, changes to abilities' numbers, and procs.
    pub passives: Vec<sim::aura::AuraDef>,
    /// What taking cover keeps on the character while it stays in cover
    /// (`crate::auras::cover_aura`), with its talents and abilities.
    pub cover: Option<sim::aura::AuraDef>,
    /// The ability each passive aura after the talents' comes from, in
    /// order, for reports.
    pub passive_sources: Vec<String>,
    /// The talents it has at its level (`tal.…`), with the level each
    /// comes at.
    pub talents: Vec<(String, i64)>,
    /// For an enemy: each bar ability's selection weight (`1..=250`), in
    /// bar order.
    pub chances: Vec<u32>,
    /// For an enemy: each bar ability's priority tier, in bar order.
    pub priorities: Vec<i64>,
    /// For an enemy: the health percentage each bar ability waits for, in
    /// bar order. 0 means the ability has no threshold.
    pub thresholds: Vec<u32>,
    /// For an enemy: whether `thresholds[i]` applies to the target's HP
    /// (`true` for execute strikes) rather than the caster's HP.
    pub target_thresholds: Vec<bool>,
    /// For an enemy: attack waves during which each ability is active.
    pub attack_waves: Vec<Vec<i64>>,
    /// What could not be built, with the reason.
    pub problems: Vec<String>,
    /// For a player: the weapon they strike with ([`player_weapon`]), whose
    /// Force or tech power counts toward their bonus damage.
    pub weapon: Option<known::WeaponDamage>,
}

/// The health percentage at which an enemy starts using an ability: 0 when
/// the package sets none, and otherwise a number from 1 to 100. The client
/// field is `ablAbilityDataAIHealthThreshold`.
pub fn threshold_of(entry: &loadout::Entry) -> u32 {
    entry.health_threshold.map_or(0, |t| t.clamp(0, 100) as u32)
}

/// A record's on-screen name in words: `abl.jedi_knight.blade_barrage`
/// becomes "Blade Barrage". The string tables would give the game's own
/// name; this is the stand-in until they are read for abilities.
pub fn display_name(name: &str) -> String {
    let tail = name.rsplit('.').next().unwrap_or(name);
    let tail = tail.split('/').next().unwrap_or(tail);
    tail.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One ability as the sim's definition, with the fixes the records leave to
/// the caller:
/// - an area ability with no range of its own reaches as far as a melee
///   swing (5 m), so the sim does not read it as self-only;
/// - an interrupt locks the target's cast for [`INTERRUPT_LOCK_MS`].
fn build(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
    interrupt: bool,
) -> Result<sim::AbilityDef, String> {
    let mut def = combat::definition_from_record(a, tables, keys, caster)?;
    // A channel's damage is not shared out over its ticks: the record's
    // amount is one tick's. Force Lightning's tooltip multiplies its 0.69
    // coefficient by its 4 ticks.
    if def.range == 0 && (!a.meta.areas.is_empty() || !a.damage.is_empty()) {
        def.range = sim::MELEE_REACH;
    }
    if interrupt {
        def.interrupts = INTERRUPT_LOCK_MS;
        def.on_gcd = false;
        if def.range == 0 {
            def.range = sim::MELEE_REACH;
        }
    }
    Ok(def)
}

/// Sets the secondary stacks an ability costs and grants. The records
/// encode stack counts as tags and charge effects that the sim does not
/// evaluate as counters yet, so the rules here come from the audit
/// (`docs/COMBAT-AUDIT-CLASSES-AND-RESOURCES.md`) and are inferred where
/// the data does not settle how fast a stack builds:
///
/// - Focus and Rage spenders grant Centering/Fury, one per point spent;
///   Zen, Berserk, Transcendence, Predation, Inspiration and Bloodthirst
///   need all 30.
/// - Blaster Whip and Backstab grant Upper Hand/Tactical Advantage (one),
///   and Sucker Punch and Laceration need and spend one.
/// - Commando and Mercenary Supercharge builds one per energy-cost ability
///   and needs 10 for Supercharged Cell and Gas. Vanguard and Powertech
///   Energy Lode builds one per energy-cost strike and Cell Burst and
///   Energy Burst need and spend one.
fn assign_stacks(kit: ClassKit, discipline: Option<&str>, a: &Ability, def: &mut sim::AbilityDef) {
    use sim::StackKind::*;
    let _ = discipline;
    let tail = a.name.rsplit('.').next().unwrap_or("");
    let tail = tail.split('/').next().unwrap_or(tail);
    let energy = def.cost_slot == sim::CostSlot::Energy && def.cost > 0;
    let points = def.cost_slot == sim::CostSlot::ActionPoints && def.cost > 0;
    match kit.class {
        "jedi_knight" | "sith_warrior" => {
            if matches!(
                tail,
                "zen" | "berserk" | "transcendence" | "predation" | "inspiration" | "bloodthirst"
            ) {
                def.stack_cost = Some((Centering, 30));
            } else if points {
                def.stack_gain = Some((Centering, (def.cost / 100).max(1) as u32));
            }
        }
        "smuggler" | "agent" if matches!(kit.advanced, "scoundrel" | "operative") => {
            if matches!(tail, "sucker_punch" | "laceration") {
                def.stack_cost = Some((UpperHand, 1));
            } else if matches!(tail, "blaster_whip" | "backstab") {
                def.stack_gain = Some((UpperHand, 1));
            }
        }
        "trooper" => {
            if tail.starts_with("supercharged_") {
                def.stack_cost = Some((Supercharge, 10));
            } else if tail == "cell_burst" {
                def.stack_cost = Some((EnergyLode, 1));
            } else if energy && kit.advanced == "commando" {
                def.stack_gain = Some((Supercharge, 1));
            } else if energy && kit.advanced == "specialist" && def.damage > 0 {
                def.stack_gain = Some((EnergyLode, 1));
            }
        }
        "bounty_hunter" => {
            if tail.starts_with("supercharged_") {
                def.stack_cost = Some((Supercharge, 10));
            } else if tail == "energy_burst" {
                def.stack_cost = Some((EnergyLode, 1));
            } else if energy && kit.advanced == "mercenary" {
                def.stack_gain = Some((Supercharge, 1));
            } else if energy && kit.advanced == "powertech" && def.damage > 0 {
                def.stack_gain = Some((EnergyLode, 1));
            }
        }
        _ => {}
    }
}

/// Scales every strike of `def` by `percent` (the practice settings' enemy
/// damage): its fixed amounts, its follow-ups and their formulas.
fn scale_damage(def: &mut sim::AbilityDef, percent: i64) {
    def.damage = def.damage * percent / 100;
    for f in &mut def.follow_ups {
        *f = *f * percent / 100;
    }
    for f in def
        .formula
        .iter_mut()
        .chain(def.follow_up_formulas.iter_mut())
    {
        f.percent = f.percent * percent / 100;
    }
}

/// How many attacks the player's bar holds. The keyboard bar has 12 slots,
/// and the twelfth is kept for the interrupt.
pub const BAR_ATTACKS: usize = 11;
/// Total quickbar slots built for a player kit (`BAR_ATTACKS` plus the
/// interrupt slot).
pub const BAR_SLOTS: usize = BAR_ATTACKS + 1;
/// At most this many self-only abilities (the rest, then defensive
/// cooldowns such as Saber Ward) share those slots, so the bar keeps most
/// of its attacks. This is our choice.
pub const BAR_DEFENSIVES: usize = 3;

/// The player's kit for a class: the basic attack in slot 1, then its
/// packages' striking abilities ordered by the level they are learned at,
/// up to [`BAR_ATTACKS`] slots total (including the basic attack and up to
/// [`BAR_DEFENSIVES`] self-only defensives), and finally the interrupt in the
/// last slot.
///
/// The class's shared package is read first, the advanced class's second and
/// the discipline's third. An ability several list is kept once, at the level
/// its marked entry gives. `discipline` names one of the advanced class's
/// disciplines (see [`ClassKit::disciplines`]); `None` reads the class and
/// advanced class packages only. `level` is the character's level: an
/// ability whose name carries no trained level, and the weapon, strike at it
/// (the practice arena passes [`Practice::level`]).
pub fn player_kit(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    kit: ClassKit,
    discipline: Option<&str>,
    level: u8,
) -> Kit {
    player_kit_with_utilities(source, tables, keys, kit, discipline, level, None)
}

/// [`player_kit`], with the Ability Tree's utility choices. `utility_slots`
/// holds the chosen slot (`0` to `2`) at each of the discipline's eight
/// unlock tiers, in unlock-level order; `255` (or a missing slot) keeps the
/// game's default choice, and `None` keeps every utility in the package.
pub fn player_kit_with_utilities(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    kit: ClassKit,
    discipline: Option<&str>,
    level: u8,
    utility_slots: Option<&[u8; 8]>,
) -> Kit {
    player_kit_with_weapon(
        source,
        tables,
        keys,
        kit,
        discipline,
        level,
        level,
        utility_slots,
        None,
        None,
    )
}

/// What a kit's conditions are asked about: a character of `level` who fights
/// at `combat_level` in the area `area_id` and has `abilities`.
fn condition_context(
    source: &dyn PrototypeSource,
    kit: ClassKit,
    discipline_id: Option<u64>,
    (level, combat_level): (u8, u8),
    abilities: &std::collections::BTreeSet<u64>,
    area_id: Option<u64>,
) -> crate::conditions::PlayerContext {
    crate::conditions::PlayerContext {
        filled: vec![crate::conditions::Fact::Abilities],
        class_id: source.id_by_name(&crate::conditions::class_record(kit.class)),
        advanced_class_id: source.id_by_name(&crate::conditions::style_record(kit.advanced)),
        discipline_id,
        faction: Some(crate::conditions::faction_id(!kit.is_empire())),
        level,
        level_lowered: Some(combat_level < level),
        area_id,
        abilities: abilities.iter().copied().collect(),
        ..Default::default()
    }
}

/// [`player_kit_with_utilities`], optionally overriding the mainhand weapon
/// damage with an equipped item's [`known::WeaponDamage`].
///
/// `level` is the character's own level, which decides what they have
/// learned. `combat_level` is the level they fight at: the same, or lower
/// where an area holds them down (`crate::level_sync`). `area_id` is the area
/// they are in, because some abilities do more in a flashpoint or an
/// operation. Without one, a condition that asks for the area is not met.
#[allow(clippy::too_many_arguments)]
pub fn player_kit_with_weapon(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    kit: ClassKit,
    discipline: Option<&str>,
    level: u8,
    combat_level: u8,
    utility_slots: Option<&[u8; 8]>,
    mainhand_weapon: Option<known::WeaponDamage>,
    area_id: Option<u64>,
) -> Kit {
    player_kit_learned(
        source,
        tables,
        keys,
        kit,
        discipline,
        level,
        combat_level,
        utility_slots,
        mainhand_weapon,
        area_id,
        None,
    )
}

/// [`player_kit_with_weapon`] for a character who has learned their abilities
/// up to the level `learned`. One the package puts at a higher level is left
/// out, except the basic attack, which nobody is without. `None` hands over
/// every ability at once.
#[allow(clippy::too_many_arguments)]
pub fn player_kit_learned(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    kit: ClassKit,
    discipline: Option<&str>,
    level: u8,
    combat_level: u8,
    utility_slots: Option<&[u8; 8]>,
    mainhand_weapon: Option<known::WeaponDamage>,
    area_id: Option<u64>,
    learned: Option<u8>,
) -> Kit {
    let mut out = Kit::default();
    let mut packages = vec![];
    let discipline_id = discipline.and_then(|key| {
        source.id_by_name(&crate::conditions::discipline_record(kit.advanced, key))
    });
    for name in [kit.base(), kit.package()] {
        match source.fields_by_name(&name) {
            Ok(fields) => packages.push(fields),
            Err(error) => out.problems.push(format!("{name}: {error}")),
        }
    }
    if let Some(key) = discipline {
        for name in [
            kit.discipline_package(key),
            kit.discipline_mods_package(key),
            kit.utility_package(),
        ] {
            match source.fields_by_name(&name) {
                Ok(fields) => packages.push(fields),
                Err(error) => out.problems.push(format!("{name}: {error}")),
            }
        }
    }
    if packages.is_empty() {
        return out;
    }
    // The Ability Tree's utility choices: the assets of every choice the
    // discipline offers, and the ones picked. A utility the player has not
    // reached the level for is left out even when picked. An unreadable
    // discipline record keeps every utility.
    let utility_filter: Option<(
        std::collections::BTreeSet<u64>,
        std::collections::BTreeSet<u64>,
    )> = utility_slots.and_then(|slots| {
        let fields = source.fields_by_id(discipline_id?).ok()?;
        let rec = fmt_swtor::gom::known::DisciplineRecord::from_fields(&fields);
        let mut offered = std::collections::BTreeSet::new();
        for bits in rec.unlock_level_to_utility_choices.values() {
            for bit in bits {
                if let Some(asset) = rec.utility_bit_to_unlocked_asset.get(bit) {
                    offered.insert(*asset);
                }
            }
        }
        if offered.is_empty() {
            return Some((offered, std::collections::BTreeSet::new()));
        }
        let mut picked = std::collections::BTreeSet::new();
        for (tier, (unlock, bits)) in rec.unlock_level_to_utility_choices.iter().enumerate() {
            if bits.is_empty() {
                continue;
            }
            let slot = usize::from(slots.get(tier).copied().unwrap_or(255));
            let bit = if slot < bits.len() {
                bits[slot]
            } else {
                rec.unlock_level_to_default_utility_bit
                    .get(unlock)
                    .copied()
                    .unwrap_or(bits[0])
            };
            if *unlock <= i64::from(level)
                && let Some(asset) = rec.utility_bit_to_unlocked_asset.get(&bit)
            {
                picked.insert(*asset);
            }
        }
        Some((offered, picked))
    });
    let weapon = mainhand_weapon.or_else(|| player_weapon(source, tables, kit, combat_level));
    out.weapon = weapon;
    let caster = Caster {
        // A dual-wielder's off-hand weapon is the main hand's twin: the
        // game's off-hand sabers and pistols share the main hand's table.
        off_hand: weapon.filter(|_| kit.weapon.dual_wielding()),
        attacker: Attacker::Player,
        level: combat_level,
        bonus_damage: 0.0,
        weapon,
    };
    let (mut read, unread) = loadout::read_packages(source, &packages);
    if combat_level < level {
        for (a, _) in &mut read {
            a.level_ceiling = Some(combat_level);
        }
    }
    if let Some((offered, picked)) = &utility_filter {
        read.retain(|(_, e)| !offered.contains(&e.id) || picked.contains(&e.id));
    }
    // The talents its packages hand over at its level (a discipline's
    // passives, class traits).
    let talents: Vec<loadout::Talent> = loadout::talents(source, &packages)
        .into_iter()
        .filter(|t| t.level <= i64::from(level))
        .filter(|t| {
            utility_filter
                .as_ref()
                .is_none_or(|(offered, picked)| !offered.contains(&t.id) || picked.contains(&t.id))
        })
        .collect();
    // What the character has at its level, passives and talents too: the
    // effect records' `HasAbility` conditions switch effects on by it. Its
    // discipline (`dis.<advanced>.<discipline>`) goes in too, for
    // `IsDiscipline`, and the `cnd.*` conditionals it passes, for
    // `PassesConditional`.
    let mut known_set: std::collections::BTreeSet<u64> = read
        .iter()
        .filter(|(_, e)| e.level.is_none_or(|l| l <= i64::from(level)))
        .map(|(_, e)| e.id)
        .chain(talents.iter().map(|t| t.id))
        .collect();
    known_set.extend(discipline_id);
    let conditionals: std::collections::BTreeSet<u64> = read
        .iter()
        .flat_map(|(a, _)| a.effect_records.iter())
        .flat_map(|(_, _, r)| r.subs.iter())
        .flat_map(|s| s.checks.iter())
        .filter(|c| c.kind == fmt_swtor::gom::effect::COND_PASSES_CONDITIONAL)
        .filter_map(|c| c.conditional)
        .collect();
    if !conditionals.is_empty() {
        let ctx = condition_context(
            source,
            kit,
            discipline_id,
            (level, combat_level),
            &known_set,
            area_id,
        );
        for id in conditionals {
            // A bonus the character may not have is left off, and the kit's
            // problems name the condition.
            match crate::conditions::evaluate_known_in(source, id, &ctx) {
                Ok(true) => {
                    known_set.insert(id);
                }
                Ok(false) => {}
                Err(why) => out.problems.push(format!("condition {why}")),
            }
        }
    }
    let known: std::sync::Arc<std::collections::BTreeSet<u64>> = std::sync::Arc::new(known_set);
    for (a, _) in &mut read {
        a.known_abilities = known.clone();
    }
    // Taking cover is one shared ability; its effects depend on what the
    // character knows.
    const TAKE_COVER: &str = "abl.state.take_cover";
    match source.fields_by_name(TAKE_COVER) {
        Ok(fields) => {
            let mut cover =
                crate::abilities::Ability::from_record(TAKE_COVER, &fields).with_effects(source);
            cover.known_abilities = known.clone();
            out.cover = crate::auras::cover_aura(&cover);
        }
        Err(error) => out.problems.push(format!("{TAKE_COVER}: {error}")),
    }
    // What its talents change in its abilities' numbers.
    let charge_changes = read
        .first()
        .map(|(a, _)| crate::auras::talent_charges(&talents, &a.ability_ids))
        .unwrap_or_default();
    if let Some((a, _)) = read.first() {
        let (talent_aura, unplayed) = crate::auras::talent_aura(&talents, &a.ability_ids);
        if let Some(t) = &talent_aura {
            out.aura_texts.push(crate::auras::AuraText {
                id: t.id,
                name: None,
                description: None,
                icon: None,
                fallback: "Talents".into(),
            });
        }
        out.passives.extend(talent_aura);
        out.problems.extend(unplayed);
    }
    out.talents = talents.iter().map(|t| (t.name.clone(), t.level)).collect();
    // What its passives at this level keep on it.
    for (a, _) in read
        .iter()
        .filter(|(a, e)| a.numbers.passive && known.contains(&e.id))
    {
        for p in crate::auras::passives(a, tables, keys, caster) {
            // A passive's records carry no name: it goes by its ability's.
            out.aura_texts.push(crate::auras::AuraText {
                id: p.id,
                name: a.name_ref.clone(),
                description: None,
                icon: a.numbers.animation.clone(),
                fallback: display_name(&a.name),
            });
            out.passives.push(p);
            out.passive_sources.push(a.name.clone());
        }
        // The buffs its procs put on show with their own names.
        out.aura_texts.extend(crate::auras::texts(a));
    }
    out.problems.extend(
        unread
            .into_iter()
            .map(|(id, why)| format!("{id:016x}: {why}")),
    );
    read.sort_by_key(|(a, e)| (e.level.unwrap_or(0), a.name.clone()));
    let basic = basic_attack(read.iter().map(|(a, _)| a)).map(|a| a.name.clone());
    if let Some(learned) = learned {
        read.retain(|(a, e)| {
            Some(&a.name) == basic.as_ref() || e.level.is_none_or(|l| l <= i64::from(learned))
        });
    }
    let interrupt = interrupt_of(read.iter().map(|(a, _)| a)).map(|a| a.name.clone());
    let (mut attacks, mut rests, mut combat_heals, mut other_defensives) =
        (vec![], vec![], vec![], vec![]);
    // The first taunt the class learns keeps a slot of its own, as the
    // interrupt does: a tank needs it however many attacks there are.
    let mut taunt_slot = None;
    for (a, _) in &read {
        let is_basic = Some(&a.name) == basic.as_ref();
        let is_interrupt = Some(&a.name) == interrupt.as_ref();
        let has_action = |kind: i64| {
            a.effect_records
                .iter()
                .flat_map(|(_, _, r)| r.actions())
                .any(|(_, act)| act.kind == kind)
        };
        // A self-only ability that guards, rests or restores the resource
        // (Saber Ward, Introspection, Recharge Cells) goes on the bar too,
        // though it strikes nothing.
        let guards = a
            .controls
            .guard
            .and_then(crate::combat::sim_guard)
            .is_some()
            || has_action(fmt_swtor::gom::effect::ACTION_REDIRECT_DAMAGE)
            || (a.numbers.max_range_metres.unwrap_or(0.0) <= 0.0
                && (a.meta.regen_share.is_some() || a.meta.restore.is_some()));
        // Utility abilities the class keeps: cleanses, CC-breakers, mezzes,
        // threat drops and class buffs.
        let cleanse = has_action(10);
        let breaker = a.numbers.useable_while_stunned;
        let mezz = a.controls.stun_ms.is_some() || a.meta.has_stun;
        let threat_drop = a.meta.threat_change.is_some();
        let class_buff = !a.meta.stat_mods.is_empty() && a.damage.is_empty();
        let utility = cleanse || breaker || mezz || threat_drop || class_buff;
        // A taunt strikes nothing either, but a tank fights with it.
        let taunts = a.controls.taunt_ms.is_some();
        let heals = !a.heal.is_empty() && !a.numbers.passive;
        if !(is_basic
            || is_interrupt
            || loadout::strikes(a)
            || guards
            || taunts
            || heals
            || utility)
            || a.numbers.passive
        {
            continue;
        }
        match build(a, tables, keys, caster, is_interrupt) {
            Ok(mut def) => {
                if let Some(&(max_add, recharge_add)) = charge_changes.get(&def.id) {
                    let (initial, max, recharge) = def.charges.unwrap_or((1, 1, 0));
                    let max = (max as i32 + max_add).max(1) as u32;
                    let initial = (initial as i32 + max_add).clamp(1, max as i32) as u32;
                    let recharge = (recharge as i64 + i64::from(recharge_add)).max(0) as u64;
                    def.charges = Some((initial, max, recharge));
                }
                assign_stacks(kit, discipline, a, &mut def);
                let id = def.id;
                let striking = (!guards && !heals) || loadout::strikes(a) || taunts;
                out.abilities.push((def, a.name.clone()));
                if let Some(r) = &a.name_ref {
                    out.name_refs.push((id, r.clone()));
                }
                out.aura_texts.extend(crate::auras::texts(a));
                if let Some(icon) = &a.numbers.animation {
                    out.icons.push((id, icon.clone()));
                }
                if !a.description_tokens.is_empty() {
                    out.desc_tokens.push((id, a.description_tokens.clone()));
                }
                if is_basic {
                    out.basic = Some(id);
                } else if is_interrupt {
                    out.interrupt = Some(id);
                } else if taunts && !loadout::strikes(a) && taunt_slot.is_none() {
                    taunt_slot = Some(id);
                } else if striking {
                    attacks.push(id);
                } else if a.meta.regen_share.is_some() {
                    // The rest first: a player reaches for it after every fight.
                    rests.push(id);
                } else if heals {
                    combat_heals.push(id);
                } else {
                    other_defensives.push(id);
                }
            }
            Err(error) => out.problems.push(format!("{}: {error}", a.name)),
        }
    }
    // The basic attack goes in slot 1 (key 1), matching SWTOR's default
    // quickbar layout. Rest stays at defensive index 0, active combat heals
    // follow immediately ahead of non-heal defensives/restores, and any
    // overflow combat heals route into remaining quickbar slots after attacks
    // within `BAR_SLOTS` without displacing `basic` or `interrupt`.
    let mut defensives = rests;
    let heal_slots_in_defensives = BAR_DEFENSIVES.saturating_sub(defensives.len());
    let overflow_start = combat_heals.len().min(heal_slots_in_defensives);
    let mut overflow_heals = combat_heals.split_off(overflow_start);
    defensives.extend(combat_heals);
    defensives.extend(other_defensives);
    defensives.truncate(BAR_DEFENSIVES);

    let basic_slots = usize::from(out.basic.is_some());
    let taunt_slots = usize::from(taunt_slot.is_some());
    let interrupt_slots = usize::from(out.interrupt.is_some());
    let slot_budget = BAR_ATTACKS
        .min(BAR_SLOTS.saturating_sub(interrupt_slots))
        .saturating_sub(basic_slots + defensives.len() + taunt_slots);
    attacks.truncate(slot_budget.saturating_sub(overflow_heals.len()));
    overflow_heals.truncate(slot_budget.saturating_sub(attacks.len()));
    if let Some(id) = out.basic {
        out.bar.push(id);
    }
    out.bar.extend(attacks);
    out.bar.extend(overflow_heals);
    out.bar.extend(defensives);
    out.bar.extend(taunt_slot);
    // The interrupt goes last on the bar, where a player looks for it.
    if let Some(id) = out.interrupt {
        out.bar.push(id);
    }
    out
}

/// The basic attack among a class's abilities, in package order: the
/// first free attack with no cooldown and no cast, preferring the game's
/// own `abl.flurry.` basic attacks. The Jedi Knight's is Strike Optimize
/// (Saber Strike on screen), and the Trooper's is Hammer Shot.
pub fn basic_attack<'a>(
    mut abilities: impl Iterator<Item = &'a Ability> + Clone,
) -> Option<&'a Ability> {
    let free = |a: &&Ability| {
        loadout::strikes(a)
            && !a.numbers.passive
            && a.cost().is_none()
            && a.cooldown_ms().unwrap_or(0) == 0
            && a.numbers.casting_seconds.unwrap_or(0.0) <= 0.0
            && a.numbers.channeling_seconds.unwrap_or(0.0) <= 0.0
    };
    abilities
        .clone()
        .filter(free)
        .find(|a| a.name.starts_with("abl.flurry."))
        .or_else(|| abilities.find(free))
}

/// Whether an ability helps only its user: a self-only guard (Saber Ward)
/// or a heal with no range. Enemies use these as well as their attacks.
pub fn self_help(a: &Ability) -> bool {
    a.numbers.max_range_metres.unwrap_or(0.0) <= 0.0
        && (a
            .controls
            .guard
            .and_then(crate::combat::sim_guard)
            .is_some()
            || !a.heal.is_empty())
}

/// Whether an ability runs an event of a script (`ExecuteHydraHook`). Some of
/// an enemy's abilities do nothing else, such as Lieutenant Ironfist's call for
/// helpers.
pub fn runs_script(a: &Ability) -> bool {
    a.effect_records
        .iter()
        .flat_map(|(_, _, r)| r.actions())
        .any(|(_, x)| x.kind == fmt_swtor::gom::effect::ACTION_EXECUTE_HYDRA_HOOK)
}

/// The health percentage its user must have fallen to before an ability can be
/// used, from the health its record number 0 asks of the user. That record
/// holds the ability's own conditions. 0 stands for no limit.
pub fn own_health_limit(a: &Ability) -> u32 {
    use fmt_swtor::gom::effect;
    // 2 is "less than" and 5 is "at most". A record without one means 2.
    a.effect_records
        .iter()
        .filter(|(n, _, _)| *n == 0)
        .flat_map(|(_, _, r)| r.subs.iter())
        .flat_map(|s| s.checks.iter())
        .filter(|c| {
            c.kind == effect::COND_IF_HEALTH
                && c.actor == Some(effect::ACTOR_CASTER)
                && !c.negated
                && matches!(c.comparison.unwrap_or(2), 2 | 5)
        })
        .find_map(|c| c.per_mille)
        .map_or(0, |p| (p / 10).clamp(0, 100) as u32)
}

/// The health percentage at which an enemy starts using a guard or a heal
/// whose package entry sets no threshold. This is our choice.
pub const NPC_SELF_HELP_THRESHOLD: u32 = 70;

/// The class's interrupt: the first ability whose effects break a cast
/// (action 25), that deals no damage of its own and reaches a target.
/// Force Leap also interrupts, but it is an attack, and Recharge and
/// Reload breaks only its own channel. The Jedi Knight's is Force Kick,
/// and the Trooper's is Riot Strike.
pub fn interrupt_of<'a>(mut abilities: impl Iterator<Item = &'a Ability>) -> Option<&'a Ability> {
    abilities.find(|a| {
        a.meta.interrupts
            && !a.numbers.passive
            && a.damage.is_empty()
            && a.numbers.max_range_metres.unwrap_or(0.0) > 0.0
    })
}

/// The highest level the install's standard tables hold.
pub const MAX_LEVEL: u8 = 80;

/// Everything a fight needs from an `npc.…` record: the abilities its
/// package gives it, its rank, the level it fights at, and the health it
/// has.
#[derive(Debug, Clone, PartialEq)]
pub struct NpcFight {
    pub kit: Kit,
    pub rank: NpcRank,
    /// Its record's toughness (`cbtToughness_*`: 2 weak, 3 standard, 4
    /// strong, 5 elite, higher for champions and bosses), as the target
    /// frame's rank border shows it (`setCharacterToughness`).
    pub toughness: i64,
    pub level: u8,
    pub max_hp: Centi,
    /// Its armour's damage reduction against an attacker of its own level,
    /// per mille: a whole set at `sim::tuning::NPC_ARMOUR_WEIGHT` (0 without
    /// the armour table).
    pub armour: i32,
}

/// The level an NPC fights at: the highest level its record names, its
/// minimum when it names no maximum, or the practice level when it names
/// neither. The tables run from level 1 to [`MAX_LEVEL`].
pub fn npc_level(record: &known::Npc, practice: &Practice) -> u8 {
    let level = record
        .max_level
        .or(record.min_level)
        .unwrap_or(i64::from(practice.level));
    level.clamp(1, i64::from(MAX_LEVEL)) as u8
}

/// A player character's own ratings before any gear, by level. These are
/// server-side numbers the game data does not hold; the emulator
/// (swtor-dx12-emu) records them from the live game: Endurance 45 + 3.6
/// per level and Mastery 50 + 4 per level.
pub fn base_ratings(level: u8) -> swtor_prep::stats::Ratings {
    let l = f32::from(level.max(1));
    swtor_prep::stats::Ratings {
        level: level.max(1),
        endurance: 45.0 + 3.6 * l,
        mastery: 50.0 + 4.0 * l,
        ..Default::default()
    }
}

/// A player character's ratings: their base ratings at `level`, plus every
/// stat their worn items carry (`gear`, stat id and value, as
/// `combat::item_stats` reads them), plus the armour rating of their worn
/// armour. An item's own armour stat (48) is left out, because
/// `armour_rating` already counts the whole set's armour.
pub fn player_ratings(
    level: u8,
    gear: impl IntoIterator<Item = (i64, f32)>,
    armour_rating: f32,
) -> swtor_prep::stats::Ratings {
    let mut ratings = base_ratings(level.clamp(1, MAX_LEVEL));
    for (stat, value) in gear {
        if stat != 48 {
            ratings.add_stat(stat, value);
        }
    }
    ratings.armour = armour_rating.max(0.0);
    ratings
}

/// A player character's base health at levels 1 to 10, before Endurance.
/// The emulator (swtor-dx12-emu) recorded these from the live game's
/// starting characters. From level 11 on, the base is the game's standard
/// healing table at the player's key.
const STARTER_BASE_HEALTH: [f32; 10] = [
    130.0, 140.0, 150.0, 165.0, 180.0, 195.0, 215.0, 235.0, 255.0, 280.0,
];

/// A player character's combat sheet from their ratings
/// ([`player_ratings`]), through the game's own curves for their level.
///
/// Maximum health is a base for the level plus the health each point of
/// Endurance gives at that level (10 up to level 55, rising to 14 from level
/// 71). The base is [`STARTER_BASE_HEALTH`] up to level 10, and the game's
/// standard healing at the player's table key after that. The emulator
/// builds a player's health the same way. It has not been checked against
/// a live character's health ([verify]). Without the table, the practice
/// settings' player health stands in for the base.
pub fn player_sheet(
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
    ratings: &swtor_prep::stats::Ratings,
) -> swtor_prep::stats::Sheet {
    let level = ratings.level.clamp(1, MAX_LEVEL);
    // Class 0 holds the rating rules every class shares.
    let mut curves = swtor_prep::stats::Curves::from_derived(&tables.derived, 0, level);
    curves.base_health = match STARTER_BASE_HEALTH.get(usize::from(level) - 1) {
        Some(base) => *base,
        None => tables
            .at(
                combat::Kind::Healing,
                keys.key(Attacker::Player),
                i64::from(level),
            )
            .map_or(practice.player_health as f32, |h| h as f32),
    };
    swtor_prep::stats::sheet(&swtor_prep::stats::Ratings { level, ..*ratings }, &curves)
}

/// A standard enemy's health at levels 1 to 10. The emulator
/// (swtor-dx12-emu) measured these as the median health of standard enemies
/// in a live capture of 222 kills, and the rank factors in the practice
/// settings reproduce its weak, strong, elite and boss samples.
const NPC_STANDARD_HEALTH_1_TO_10: [f32; 10] = [
    75.0, 88.0, 100.0, 115.0, 130.0, 158.0, 165.0, 230.0, 355.0, 450.0,
];
/// Above level 10, a standard enemy has this share of the player's base
/// health row: 450 ÷ 1,270 at level 10, falling evenly to 0.22 at level 50
/// and flat after it. The emulator uses this as an interim curve, because
/// its capture has no enemy above level 10 ([verify]).
const NPC_HEALTH_SHARE_AT_10: f32 = 450.0 / 1_270.0;
const NPC_HEALTH_SHARE_FROM_50: f32 = 0.22;

/// A standard enemy's health at `level`, before its rank: the measured
/// health up to level 10, then the player's base health row (standard
/// healing at the player's key) times a share that falls from 0.354 to
/// 0.22 by level 50. It never drops from one level to the next. Without the
/// table, the practice settings' base health stands in.
pub fn npc_base_health(tables: &Tables, keys: &Keys, practice: &Practice, level: u8) -> i64 {
    let level = level.clamp(1, MAX_LEVEL);
    if let Some(h) = NPC_STANDARD_HEALTH_1_TO_10.get(usize::from(level) - 1) {
        return *h as i64;
    }
    let mut best = NPC_STANDARD_HEALTH_1_TO_10[9];
    for l in 11..=level {
        let Some(row) = tables.at(
            combat::Kind::Healing,
            keys.key(Attacker::Player),
            i64::from(l),
        ) else {
            return practice.npc_base_health;
        };
        let t = (f32::from(l - 10) / 40.0).min(1.0);
        let share =
            NPC_HEALTH_SHARE_AT_10 - (NPC_HEALTH_SHARE_AT_10 - NPC_HEALTH_SHARE_FROM_50) * t;
        best = best.max(row as f32 * share);
    }
    best.round() as i64
}

/// An NPC's maximum health: a standard enemy's health at its level
/// ([`npc_base_health`]) times its rank's share of that, rounded to 5 the
/// way the client's health field reads.
pub fn npc_health(
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
    level: u8,
    rank: NpcRank,
) -> Centi {
    practice.health_at(npc_base_health(tables, keys, practice, level), rank)
}

/// Flashpoint / encounter difficulty mode for dynamic NPC HP scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DifficultyMode {
    #[default]
    OpenWorld,
    Story,
    Veteran,
    Master,
}

/// Percentage HP multiplier applied for `toughness` under `mode`.
pub fn difficulty_hp_scale(toughness: i64, mode: DifficultyMode) -> i64 {
    match mode {
        DifficultyMode::OpenWorld | DifficultyMode::Veteran => 100,
        DifficultyMode::Story if toughness >= 6 => 25,
        DifficultyMode::Story => 100,
        DifficultyMode::Master if toughness >= 6 => 150,
        DifficultyMode::Master => 125,
    }
}

/// Percentage HP multiplier applied in solo Story Mode flashpoints (`100`
/// means unscaled open-world or group HP).
///
/// Open-world zones (`solo_flashpoint == false`) and non-boss tiers
/// (`toughness < 6`: Weak, Standard, Strong, and Elite) always remain at
/// `100%`. Champion (`6..=10`) and Boss (`>= 11`) tiers in solo Story Mode
/// flashpoints scale down from raw 4-player group toughness (`40x` standard
/// HP) to `25%` (`10x` standard HP) so a solo character can clear them.
pub fn story_mode_hp_scale(toughness: i64, solo_flashpoint: bool) -> i64 {
    let mode = if solo_flashpoint {
        DifficultyMode::Story
    } else {
        DifficultyMode::OpenWorld
    };
    difficulty_hp_scale(toughness, mode)
}

/// Applies [`story_mode_hp_scale`] to `max_hp` (in centi-points), keeping
/// open-world and sub-Champion HP unchanged and rounding scaled HP to whole
/// points with a 1-point (`100` centi) floor.
pub fn scale_story_mode_hp(max_hp: Centi, toughness: i64, solo_flashpoint: bool) -> Centi {
    let pct = story_mode_hp_scale(toughness, solo_flashpoint);
    if pct == 100 {
        return max_hp;
    }
    ((max_hp / 100) * pct / 100).max(1) * 100
}

/// As [`npc_fight`], optionally scaling Champion and Boss HP when
/// `solo_flashpoint` is `true` for a Story Mode flashpoint encounter.
/// Leaves open-world and non-Champion/Boss tiers unchanged.
pub fn npc_fight_scaled(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    npc: &Fields,
    practice: &Practice,
    solo_flashpoint: bool,
) -> NpcFight {
    let mut fight = npc_fight(source, tables, keys, npc, practice);
    fight.max_hp = scale_story_mode_hp(fight.max_hp, fight.toughness, solo_flashpoint);
    fight
}

/// An enemy's fight in a flashpoint's story mode. It fights at the level the
/// player fights at, `player_level`, and never above its own record's level.
/// Its Champion and Boss health is scaled for one player as well
/// ([`scale_story_mode_hp`]).
pub fn npc_fight_in_story(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    npc: &Fields,
    practice: &Practice,
    player_level: u8,
) -> NpcFight {
    let mut fight = npc_fight_up_to(source, tables, keys, npc, practice, player_level);
    fight.max_hp = scale_story_mode_hp(fight.max_hp, fight.toughness, true);
    fight
}

/// An enemy's fight from its `npc.…` record: its package's striking
/// abilities, highest priority first, read for its rank and at its own
/// level, with the health its level and rank give it.
pub fn npc_fight(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    npc: &Fields,
    practice: &Practice,
) -> NpcFight {
    npc_fight_up_to(source, tables, keys, npc, practice, MAX_LEVEL)
}

/// As [`npc_fight`], at `highest` when the enemy's own level is over it. Its
/// health, armour and abilities are all read at that level.
fn npc_fight_up_to(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    npc: &Fields,
    practice: &Practice,
    highest: u8,
) -> NpcFight {
    let mut out = Kit::default();
    let record = known::Npc::from_fields(npc);
    let rank = rank_of_toughness(record.toughness);
    let level = npc_level(&record, practice).min(highest.max(1));
    let caster = Caster {
        off_hand: None,
        attacker: Attacker::Toughness(record.toughness.unwrap_or(3)),
        level,
        bonus_damage: 0.0,
        weapon: None,
    };
    // An NPC with no ability package (a civilian, a creature) still fights
    // with the generic NPC basic attack added below.
    let packages = loadout::npc_packages(source, npc, &mut out.problems).unwrap_or_else(|error| {
        out.problems.push(error);
        vec![]
    });
    // The class package comes first, and says what kind of fighter it is.
    let name = packages
        .first()
        .map(|(name, _)| name.clone())
        .unwrap_or_default();
    let packages: Vec<Fields> = packages.into_iter().map(|(_, fields)| fields).collect();
    let (mut read, unread) = loadout::read_packages(source, &packages);
    out.problems.extend(
        unread
            .into_iter()
            .map(|(id, why)| format!("{name}: {id:016x}: {why}")),
    );
    // Highest priority first. Within one priority the lower-weight specials
    // come before the 100+ weight ones, so the basic attack never starves them.
    read.sort_by_key(|(a, e)| (-e.priority.unwrap_or(0), e.chance_weight(), a.name.clone()));
    let npc_toughness = record.toughness.unwrap_or(3);
    for (a, entry) in read.iter().filter(|(a, entry)| {
        (loadout::strikes(a) || ((self_help(a) || runs_script(a)) && !a.numbers.passive))
            && entry
                .required_toughness
                .is_none_or(|req| npc_toughness >= req)
    }) {
        match build(a, tables, keys, caster, a.meta.interrupts) {
            Ok(mut def) => {
                scale_damage(&mut def, practice.npc_damage_percent);
                def.cost = 0; // An enemy has no resource to pay with.
                out.bar.push(def.id);
                out.chances.push(entry.chance_weight());
                out.priorities.push(entry.priority.unwrap_or(0));
                // A guard or a heal with no threshold of its own waits until
                // the enemy is hurt, so it is not spent at the pull.
                // One that only runs a script's event waits for the health its
                // own record asks for.
                let threshold = match threshold_of(entry) {
                    0 if !loadout::strikes(a) && self_help(a) => NPC_SELF_HELP_THRESHOLD,
                    0 if !loadout::strikes(a) => own_health_limit(a),
                    t => t,
                };
                out.thresholds.push(threshold);
                out.target_thresholds
                    .push(loadout::strikes(a) && !self_help(a) && threshold > 0);
                out.attack_waves
                    .push(entry.active_during_attack_waves.clone());
                if let Some(r) = &a.name_ref {
                    out.name_refs.push((def.id, r.clone()));
                }
                out.aura_texts.extend(crate::auras::texts(a));
                if let Some(icon) = &a.numbers.animation {
                    out.icons.push((def.id, icon.clone()));
                }
                if !a.description_tokens.is_empty() {
                    out.desc_tokens.push((def.id, a.description_tokens.clone()));
                }
                out.abilities.push((def, a.name.clone()));
            }
            Err(error) => out.problems.push(format!("{}: {error}", a.name)),
        }
    }
    // An enemy with no sure attack (priority 0 at 100%) also gets the
    // generic NPC basic attack, last in line, so it keeps fighting between
    // its chance-gated specials. The Foundry trooper's only attack, Rifle
    // Shot, has a 10% chance.
    let sure = read.iter().any(|(a, e)| {
        loadout::strikes(a)
            && e.priority.unwrap_or(0) == 0
            && e.chance_weight() >= 100
            && e.required_toughness.is_none_or(|req| npc_toughness >= req)
    });
    if !sure {
        let basic = if name.contains("ranged") {
            NPC_RANGED_BASIC
        } else {
            NPC_MELEE_BASIC
        };
        match source
            .fields_by_name(basic)
            .map(|fields| Ability::from_record(basic, &fields).with_effects(source))
            .and_then(|a| build(&a, tables, keys, caster, false))
        {
            Ok(mut def) => {
                scale_damage(&mut def, practice.npc_damage_percent);
                def.cost = 0; // An enemy has no resource to pay with.
                out.bar.push(def.id);
                out.chances.push(100);
                out.priorities.push(0);
                out.thresholds.push(0);
                out.target_thresholds.push(false);
                out.attack_waves.push(vec![]);
                out.abilities.push((def, basic.to_string()));
            }
            Err(error) => out.problems.push(format!("{basic}: {error}")),
        }
    }
    npc_passives(
        source,
        tables,
        keys,
        caster,
        npc_toughness,
        &mut read,
        practice.npc_damage_percent,
        &mut out,
    );
    let max_hp = npc_health(tables, keys, practice, level, rank);
    let armour = tables
        .armor
        .set_rating(
            sim::tuning::npc_armour_weight(record.toughness.unwrap_or(3).max(0) as u8),
            sim::tuning::NPC_ARMOUR_QUALITY,
            i64::from(level),
        )
        .map_or(0, |rating| {
            sim::resolve::armour_reduction(rating, i64::from(level))
        });
    NpcFight {
        kit: out,
        rank,
        toughness: record.toughness.unwrap_or(3),
        level,
        max_hp,
        armour,
    }
}

/// What an enemy's passive abilities keep on it (`Kit::passives`), and the
/// abilities they set off that its bar does not hold.
#[allow(clippy::too_many_arguments)]
fn npc_passives(
    source: &dyn PrototypeSource,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
    toughness: i64,
    read: &mut [(Ability, loadout::Entry)],
    damage_percent: i64,
    out: &mut Kit,
) {
    let mut set_off: Vec<Ability> = vec![];
    for (a, _) in read.iter_mut().filter(|(a, e)| {
        a.numbers.passive && e.required_toughness.is_none_or(|req| toughness >= req)
    }) {
        // An ability a passive sets off (`ExecuteAbility`) is often in no
        // package: it is read here, so the passive can name it.
        let named: Vec<u64> = a
            .effect_records
            .iter()
            .flat_map(|(_, _, r)| r.actions())
            .filter(|(_, x)| x.kind == fmt_swtor::gom::effect::ACTION_EXECUTE_ABILITY)
            .filter_map(|(_, x)| x.int(fmt_swtor::gom::effect::P_ABILITY_SPEC))
            .filter(|id| *id != 0)
            .map(|id| id as u64)
            .collect();
        for id in named {
            match source.fields_and_name_by_id(id) {
                Ok((name, fields)) if name.starts_with("abl.") => {
                    let ability = Ability::from_record(&name, &fields).with_effects(source);
                    std::sync::Arc::make_mut(&mut a.ability_ids).insert(id, ability.id);
                    if !set_off.iter().any(|x| x.id == ability.id) {
                        set_off.push(ability);
                    }
                }
                Ok((name, _)) => out
                    .problems
                    .push(format!("{}: {name} is not an ability", a.name)),
                Err(error) => out.problems.push(format!("{}: {error}", a.name)),
            }
        }
        for mut p in crate::auras::passives(a, tables, keys, caster) {
            // Damage a passive gives off is for those near it; the sim has
            // only the wearer to give it to, so it is left out.
            if p.tick.is_some_and(|t| !t.heal) {
                p.tick = None;
            }
            if out.passives.iter().any(|x| x.id == p.id) {
                continue;
            }
            out.passives.push(p);
            out.passive_sources.push(a.name.clone());
        }
        out.aura_texts.extend(crate::auras::texts(a));
    }
    for a in set_off {
        if out.abilities.iter().any(|(d, _)| d.id == a.id) {
            continue;
        }
        match build(&a, tables, keys, caster, a.meta.interrupts) {
            Ok(mut def) => {
                scale_damage(&mut def, damage_percent);
                def.cost = 0;
                if let Some(r) = &a.name_ref {
                    out.name_refs.push((def.id, r.clone()));
                }
                out.aura_texts.extend(crate::auras::texts(&a));
                out.abilities.push((def, a.name.clone()));
            }
            Err(error) => out.problems.push(format!("{}: {error}", a.name)),
        }
    }
}

/// The generic basic attacks an enemy falls back on, as swtor-dx12-emu's
/// `CachedPopulation.basicAttack` picks them.
pub const NPC_MELEE_BASIC: &str = "abl.flurry.npc.melee";
pub const NPC_RANGED_BASIC: &str = "abl.flurry.npc.ranged";

/// How near an enemy comes to its target, in centimetres. Its brain closes to
/// 85% of this, measured from the edge of the larger body, before it attacks.
///
/// - An enemy that shoots as its ordinary attack stands off at the range of
///   its shortest-range shot, about 25 m for a rifleman. It still strikes a
///   target that comes to it, because its brain picks any attack that is in
///   range.
/// - Any other enemy closes to its shortest-range attack, about 3.4 m for a
///   swordsman.
///
/// Shooting is its ordinary attack when it has a shot whose cooldown is no
/// longer than the global cooldown (inferred). A swordsman with one pistol
/// shot on a long cooldown still closes in, and so does a Force user, whose
/// attacks are no shots.
pub fn reach(kit: &Kit) -> i32 {
    let on_bar = || {
        kit.abilities
            .iter()
            .map(|(d, _)| d)
            .filter(move |d| kit.bar.contains(&d.id) && d.range > 0)
    };
    let shots = || {
        on_bar().filter(|d| d.attack == sim::resolve::Attack::Ranged && d.range > sim::MELEE_REACH)
    };
    let shooter = shots().any(|d| d.cooldown <= sim::GCD);
    let nearest = if shooter {
        shots().map(|d| d.range).min()
    } else {
        on_bar().map(|d| d.range).min()
    };
    nearest.unwrap_or(sim::MELEE_REACH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::{Field, Value};

    #[test]
    fn only_an_enemy_that_shoots_as_a_rule_stands_off() {
        use sim::resolve::Attack::{self, Force, Melee, Ranged};
        // Each attack's kind, range and cooldown.
        let near = |attacks: &[(Attack, i32, u64)]| {
            let mut kit = Kit::default();
            for (i, &(attack, range, cooldown)) in attacks.iter().enumerate() {
                let mut def = sim::AbilityDef::instant(AbilityId(i as u64 + 1), 100, range);
                def.attack = attack;
                def.cooldown = cooldown;
                kit.bar.push(def.id);
                kit.abilities.push((def, String::new()));
            }
            reach(&kit)
        };
        assert_eq!(near(&[]), sim::MELEE_REACH);
        assert_eq!(near(&[(Melee, 400, 0), (Melee, 500, 6_000)]), 400);
        // A rifleman with a rifle butt holds where all of its shots reach.
        let rifleman = [
            (Melee, 400, 9_000),
            (Ranged, 3_000, 0),
            (Ranged, 2_000, 9_000),
        ];
        assert_eq!(near(&rifleman), 2_000);
        // One pistol shot now and then makes no rifleman of a swordsman.
        assert_eq!(near(&[(Melee, 400, 0), (Ranged, 3_000, 15_000)]), 400);
        assert_eq!(near(&[(Melee, 400, 0), (Force, 3_000, 0)]), 400);
    }

    struct Starter(Fields);

    impl PrototypeSource for Starter {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            if name == starter_weapons("guardian").0 {
                Ok(self.0.clone())
            } else {
                Err(format!("no fixture {name}"))
            }
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("no fixture id {id:#x}"))
        }
    }

    #[test]
    fn a_new_character_strikes_with_its_starter_weapon_then_levelling_gear() {
        const TRAINING: u64 = 0xe000_5423_10e1_2851;
        let wd = |min: f32, max: f32| known::WeaponDamage {
            min,
            max,
            ..Default::default()
        };
        let mut tables = Tables::default();
        tables.weapon.by_spec = vec![
            (TRAINING, vec![(2, vec![(1, wd(22.0, 32.0))])]),
            (
                Weapon::Lightsaber.spec(),
                vec![(3, vec![(1, wd(27.0, 41.0)), (2, wd(27.5, 41.5))])],
            ),
        ];
        let fl = |id: u64, value: Value| Field { id, kind: 0, value };
        let source = Starter(Fields {
            header_ids: vec![],
            class: 161,
            fields: vec![
                fl(known::ITEM_LEVEL, Value::Int(1)),
                fl(known::ITEM_QUALITY, Value::Enum(2)),
                fl(known::ITEM_WEAPON_SPEC, Value::Ref(TRAINING)),
            ],
        });
        let knight = class_kit("jedi_knight");
        assert_eq!(
            player_weapon(&source, &tables, knight, 1),
            Some(wd(22.0, 32.0)),
            "level 1: the training saber, standard quality"
        );
        assert_eq!(
            player_weapon(&source, &tables, knight, 2),
            Some(wd(27.5, 41.5)),
            "past the starter's item level: levelling gear"
        );
    }

    #[test]
    fn the_practice_file_reads_its_settings_and_refuses_a_typo() {
        let p = Practice::parse(
            "# c\nlevel 50\nplayer_health 9000\nnpc_base_health 1000\nelite 250\nenergy_steps 60 40 20\nenergy_rates 6 4 3 1\n",
        )
        .unwrap();
        assert_eq!(p.level, 50);
        assert_eq!(p.player_health, 9_000);
        assert_eq!(p.health(NpcRank::Elite), 250_000);
        assert_eq!(p.health(NpcRank::Standard), 100_000);
        assert_eq!(p.energy_steps, [60, 40, 20]);
        assert_eq!(p.energy_rates, [6, 4, 3, 1]);
        assert!(Practice::parse("helth 5\n").is_err());
        assert!(Practice::parse("level many\n").is_err());
        assert!(Practice::parse("energy_steps 60\n").is_err());
        assert!(Practice::parse("energy_rates 5 3 2\n").is_err());
    }

    #[test]
    fn an_npc_fights_at_the_level_its_record_names() {
        let p = Practice::default();
        let high = known::Npc {
            max_level: Some(43),
            min_level: Some(40),
            ..Default::default()
        };
        assert_eq!(npc_level(&high, &p), 43, "the highest level wins");
        let low = known::Npc {
            min_level: Some(12),
            ..Default::default()
        };
        assert_eq!(npc_level(&low, &p), 12);
        assert_eq!(npc_level(&known::Npc::default(), &p), p.level);
        let past = known::Npc {
            max_level: Some(500),
            ..Default::default()
        };
        assert_eq!(npc_level(&past, &p), MAX_LEVEL, "the tables stop at 80");
    }

    /// An enemy's health follows its level and rank on the emulator's
    /// curve, and its damage reads the table row of its own toughness.
    #[test]
    fn npc_rank_and_difficulty_stat_scaling() {
        // The player's base health row: 1,000 per level from level 11.
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Int(7),
                    Value::Map(
                        (11..=60)
                            .map(|l| (Value::Int(l), Value::Int(1_000 * l)))
                            .collect(),
                    ),
                )]),
            }],
        };
        let tables = Tables {
            healing: fmt_swtor::gom::known::StandardTable::from_fields(&fields),
            ..Tables::default()
        };
        let (practice, keys) = (Practice::default(), Keys::default());
        let health = |level, rank| npc_health(&tables, &keys, &practice, level, rank) / 100;
        // The measured levels: 130 at level 5, an elite 6 times 230 at
        // level 8, a boss 40 times 355 at level 9, a weak enemy 40% of 75.
        assert_eq!(health(5, NpcRank::Standard), 130);
        assert_eq!(health(8, NpcRank::Elite), 1_380);
        assert_eq!(health(9, NpcRank::Boss), 14_200);
        assert_eq!(health(1, NpcRank::Weak), 30);
        // Level 50 is 22% of the player row's 50,000; a strong enemy 3.1
        // times that.
        assert_eq!(health(50, NpcRank::Standard), 11_000);
        assert_eq!(health(50, NpcRank::Strong), 34_100);
        // Level 30 is between: 30,000 at a share of 0.354 - 0.134 / 2.
        let at_30 = health(30, NpcRank::Standard);
        assert!((8_590..=8_640).contains(&at_30), "{at_30}");
        // Never less than the level below.
        for level in 11..60 {
            assert!(health(level + 1, NpcRank::Standard) >= health(level, NpcRank::Standard));
        }
        // With no row above level 10, the practice base stands in.
        let empty = Tables::default();
        assert_eq!(
            npc_health(&empty, &keys, &practice, 30, NpcRank::Standard),
            practice.health(NpcRank::Standard)
        );
        // Damage keys: an enemy's own toughness row, 12 to 14 the raid boss
        // row, anything else the standard row.
        let key = |t| keys.key(Attacker::Toughness(t));
        assert_eq!(key(2), 2);
        assert_eq!(key(5), 5);
        assert_eq!(key(9), 9);
        assert_eq!(key(11), 11);
        assert_eq!(key(13), 6);
        assert_eq!(key(1), 3);
        assert_eq!(key(40), 3);
        // A player or companion toughness on an enemy is a standard rank.
        assert_eq!(rank_of_toughness(Some(7)), NpcRank::Standard);
        assert_eq!(rank_of_toughness(Some(8)), NpcRank::Standard);
        assert_eq!(rank_of_toughness(Some(11)), NpcRank::Boss);
    }

    #[test]
    fn health_follows_the_rank_ratio_and_rounds_to_five() {
        let p = Practice::default();
        assert_eq!(p.health(NpcRank::Standard), 4_000_000);
        assert_eq!(p.health(NpcRank::Strong), 12_400_000);
        assert_eq!(p.health(NpcRank::Weak), 1_600_000);
        let odd = Practice {
            npc_base_health: 10_473,
            ..Practice::default()
        };
        assert_eq!(odd.health(NpcRank::Standard), 1_047_500);
    }

    #[test]
    fn a_trooper_starts_with_full_energy() {
        let mut pool = Practice::default().energy_pool(0);
        assert_eq!((pool.current, pool.max), (10_000, 10_000));
        assert_eq!(pool.rate(), 500);
        // The four tiers: 60% and up, 40..59%, 20..39%, under 20%.
        pool.current = 5_000;
        assert_eq!(pool.rate(), 300);
        pool.current = 3_000;
        assert_eq!(pool.rate(), 200);
        pool.current = 1_000;
        assert_eq!(pool.rate(), 100);
    }

    #[test]
    fn heat_runs_0_to_100_with_4_regen_brackets() {
        let practice = Practice::default();
        let mut heat = practice.heat_pool(0);
        assert_eq!((heat.current, heat.max), (0, 10_000));
        assert!(heat.inverted);
        // A 20-heat ability (2,000 hundredths) adds 20 heat.
        assert!(heat.spend(2_000));
        assert_eq!(heat.current, 2_000);
        // Cooling tiers, from under 40 heat to 80 and up.
        heat.current = 2_000;
        assert_eq!(heat.rate(), -500);
        heat.current = 5_000;
        assert_eq!(heat.rate(), -300);
        heat.current = 7_000;
        assert_eq!(heat.rate(), -200);
        heat.current = 9_000;
        assert_eq!(heat.rate(), -100);
        // It cools as time passes, faster at low heat.
        let mut cool = practice.heat_pool(0);
        cool.current = 2_000;
        cool.advance(1_000);
        assert_eq!(cool.current, 1_500);
        // At 95 heat, a 10-heat ability would overheat and is refused.
        heat.current = 9_500;
        assert!(!heat.can_spend(1_000));
        assert!(heat.spend(500));
        assert_eq!(heat.current, 10_000);
    }

    #[test]
    fn shadow_assassin_100_force_cap() {
        let shadow = advanced_kit("jedi_consular", "shadow").resource;
        let assassin = advanced_kit("sith_inquisitor", "assassin").resource;
        let sage = advanced_kit("jedi_consular", "sage").resource;
        let sorcerer = advanced_kit("sith_inquisitor", "sorcerer").resource;
        assert_eq!(shadow, Resource::Force { max: 100 });
        assert_eq!(assassin, Resource::Force { max: 100 });
        assert_eq!(sage, Resource::Force { max: 600 });
        assert_eq!(sorcerer, Resource::Force { max: 600 });
        assert_eq!(
            advanced_kit("jedi_knight", "guardian").resource,
            Resource::Focus
        );
        assert_eq!(
            advanced_kit("sith_warrior", "marauder").resource,
            Resource::Rage
        );
        assert_eq!(
            advanced_kit("trooper", "commando").resource,
            Resource::Cells
        );
        assert_eq!(
            advanced_kit("bounty_hunter", "powertech").resource,
            Resource::Heat
        );
        assert_eq!(advanced_kit("agent", "sniper").resource, Resource::Energy);
        // The HUD style codes follow the HUD's ENERGY_STYLE_* list.
        // Trooper cells pick their ammo style by discipline.
        assert_eq!(Resource::Cells.energy_style_for(""), 9.0);
        assert_eq!(Resource::Cells.energy_style_for("plasmatech"), 6.0);
        assert_eq!(Resource::Cells.energy_style_for("shield_specialist"), 7.0);
        assert_eq!(Resource::Cells.energy_style_for("gunnery"), 8.0);
        assert_eq!(Resource::Cells.energy_style_for("tactics"), 8.0);
        assert_eq!(Resource::Cells.energy_style_for("combat_medic"), 9.0);
        assert_eq!(sage.energy_style_for(""), 1.0);
        assert_eq!(Resource::Focus.energy_style_for(""), 2.0);
        assert_eq!(Resource::Rage.energy_style_for(""), 3.0);
        assert_eq!(Resource::Energy.energy_style_for(""), 4.0);
        assert_eq!(Resource::Heat.energy_style_for(""), 5.0);
    }

    #[test]
    fn the_shipped_practice_file_reads() {
        let text = include_str!("../../../data/combat/practice.txt");
        assert_eq!(Practice::parse(text).unwrap(), Practice::default());
    }

    #[test]
    fn toughness_maps_to_ranks() {
        assert_eq!(rank_of_toughness(Some(3)), NpcRank::Standard);
        assert_eq!(rank_of_toughness(Some(4)), NpcRank::Strong);
        assert_eq!(rank_of_toughness(Some(5)), NpcRank::Elite);
        assert_eq!(rank_of_toughness(Some(11)), NpcRank::Boss);
        assert_eq!(rank_of_toughness(None), NpcRank::Standard);
    }

    #[test]
    fn names_read_as_words() {
        assert_eq!(
            display_name("abl.jedi_knight.blade_barrage"),
            "Blade Barrage"
        );
        assert_eq!(
            display_name("abl.npc.ability.rifle.rifle_shot"),
            "Rifle Shot"
        );
    }

    /// The Ability Tree's utility choices pick which utility abilities and
    /// talents the kit holds, and a choice above the character's level is
    /// not granted.
    #[test]
    #[ignore = "reads the game install"]
    fn utility_choices_pick_the_granted_utilities() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let (tables, _) = crate::combat::Tables::read(&source);
        let keys = Keys::default();
        let kit = advanced_kit("agent", "operative");
        let has = |k: &Kit, name: &str| {
            k.abilities.iter().any(|(_, n)| n == name)
                || k.talents.iter().any(|(n, _)| n == name)
                || k.passive_sources.iter().any(|n| n == name)
        };
        let all = player_kit(&source, &tables, &keys, kit, Some("concealment"), 75);
        assert!(has(&all, "abl.agent.skill.utility.infiltrator"));
        assert!(has(&all, "abl.agent.skill.utility.advanced_cloaking"));
        // Unlock tier 5 (level 51): choice 1 is Authentic Infiltrator
        // (`infiltrator`), choice 2 is Advanced Cloaking.
        let mut slots = [255u8; 8];
        slots[4] = 1;
        let picked = player_kit_with_utilities(
            &source,
            &tables,
            &keys,
            kit,
            Some("concealment"),
            75,
            Some(&slots),
        );
        assert!(!has(&picked, "abl.agent.skill.utility.infiltrator"));
        assert!(has(&picked, "abl.agent.skill.utility.advanced_cloaking"));
        let low = player_kit_with_utilities(
            &source,
            &tables,
            &keys,
            kit,
            Some("concealment"),
            40,
            Some(&slots),
        );
        assert!(!has(&low, "abl.agent.skill.utility.advanced_cloaking"));
    }

    /// The health an ability's own record asks of its user.
    #[test]
    fn an_ability_that_calls_for_helpers_waits_for_its_own_health() {
        use fmt_swtor::gom::effect::{self, Condition, EffectRecord, SubEffect};
        use fmt_swtor::gom::known::Action;
        let health = |actor, comparison| Condition {
            kind: effect::COND_IF_HEALTH,
            actor: Some(actor),
            comparison: Some(comparison),
            per_mille: Some(600),
            ..Condition::default()
        };
        let of = |checks: Vec<Condition>| {
            let mut a = Ability::from_record("abl.test.call", &ability_fields(vec![]));
            let gate = EffectRecord {
                subs: vec![SubEffect {
                    checks,
                    ..SubEffect::default()
                }],
                ..EffectRecord::default()
            };
            let runs = EffectRecord {
                subs: vec![SubEffect {
                    actions: vec![Action {
                        kind: effect::ACTION_EXECUTE_HYDRA_HOOK,
                        ..Action::default()
                    }],
                    ..SubEffect::default()
                }],
                ..EffectRecord::default()
            };
            a.effect_records = vec![
                (0, "abl.test.call/0/0".into(), gate),
                (1, "abl.test.call/1/1".into(), runs),
            ];
            a
        };
        let caster = effect::ACTOR_CASTER;
        let calls = of(vec![health(caster, 5)]);
        assert!(runs_script(&calls));
        assert_eq!(own_health_limit(&calls), 60);
        // Another actor's health, and a lower limit, set no such threshold.
        assert_eq!(own_health_limit(&of(vec![health(caster + 1, 5)])), 0);
        assert_eq!(own_health_limit(&of(vec![health(caster, 3)])), 0);
        assert_eq!(own_health_limit(&of(vec![])), 0);
    }

    /// Lieutenant Ironfist fights with the abilities the game gives them, and
    /// calls for helpers once, after losing enough health.
    #[test]
    #[ignore = "reads the game install"]
    fn live_ironfist_calls_for_helpers_when_hurt() {
        use play::EntityId;
        const CALL: &str = "abl.npc.ability.custom.boss.ironfist.logic.spawn_adds";
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let (tables, _) = crate::combat::Tables::read(&source);
        let npc = source
            .fields_by_name("npc.location.flashpoint.republic.act_one.capital.multi.ironfist")
            .expect("Ironfist");
        let fight = npc_fight(
            &source,
            &tables,
            &Keys::default(),
            &npc,
            &Practice::default(),
        );
        let kit = &fight.kit;
        let at = kit
            .bar
            .iter()
            .position(|id| *id == play::rotation::ability(CALL))
            .expect("the call for helpers is on the bar");
        let limit = i64::from(kit.thresholds[at]);
        println!("Ironfist calls for helpers at {limit}% health");
        assert!((1..100).contains(&limit));

        let (me, boss) = (EntityId(1), EntityId(2));
        let mut w = sim::World::default();
        w.abilities = kit.abilities.iter().map(|(d, _)| d.clone()).collect();
        let player = sim::Unit::new(me, 1_000_000_000_000, [0, 0, 0], false);
        let mut unit = sim::Unit::new(boss, 1_000_000, [0, 400, 0], true);
        let mut brain = sim::ai::Brain::swtor(unit.position, kit.bar.clone(), 300, 3_000, None);
        brain.chances = kit.chances.clone();
        brain.priorities = kit.priorities.clone();
        brain.thresholds = kit.thresholds.clone();
        brain.target_thresholds = kit.target_thresholds.clone();
        brain.attack_waves = kit.attack_waves.clone();
        brain.add_threat(me, 1);
        unit.brain = Some(brain);
        w.units = vec![player, unit];
        let mut calls_in_a_minute = |percent: i64| {
            let mut calls = 0;
            for _ in 0..60_000 / sim::TICK {
                if let Some(u) = w.units.iter_mut().find(|u| u.id == boss) {
                    u.hp = u.max_hp * percent / 100;
                }
                w.step(&[]);
                calls += w
                    .events
                    .iter()
                    .filter(|e| {
                        matches!(e, sim::Event::Hook { by, event, script: Some(_), .. }
                            if *by == boss && event == "spawn_adds")
                    })
                    .count();
            }
            calls
        };
        assert_eq!(calls_in_a_minute(limit + 5), 0, "not while in good health");
        assert_eq!(calls_in_a_minute(limit - 5), 1, "once when hurt");
        assert_eq!(calls_in_a_minute(limit - 5), 0, "and never again");
    }

    #[test]
    fn two_weapon_styles_are_the_dual_wielding_ones() {
        assert!(Weapon::DualLightsabers.dual_wielding());
        assert!(Weapon::DualBlasterPistols.dual_wielding());
        for weapon in [
            Weapon::Lightsaber,
            Weapon::DoubleBladedLightsaber,
            Weapon::BlasterRifle,
            Weapon::AssaultCannon,
            Weapon::SniperRifle,
            Weapon::BlasterPistol,
        ] {
            assert!(!weapon.dual_wielding());
        }
    }

    #[test]
    fn an_unknown_class_gets_the_jedi_knight() {
        assert_eq!(class_kit("trooper").weapon, Weapon::BlasterRifle);
        assert_eq!(
            class_kit("jedi_consular").resource,
            Resource::Force { max: 600 }
        );
        assert!(class_kit("agent").imperial());
        assert!(!class_kit("smuggler").imperial());
        assert_eq!(advanced_kit("agent", "sniper").advanced, "sniper");
        assert_eq!(advanced_kit("agent", "nobody").advanced, "operative");
        assert_eq!(class_kit("sith_warrior").advanced, "juggernaut");
        assert_eq!(class_kit("nobody").class, "jedi_knight");
    }

    #[test]
    fn kits_build_from_class_roster() {
        use crate::classes::{AdvancedClass, ClassRoster};
        let adv = |id: u64, key: &str, story: &str| AdvancedClass {
            id,
            fqn: format!("class.pc.advanced.{key}"),
            key: key.to_string(),
            display_name: key.to_string(),
            story_class_id: 0,
            story_class_key: story.to_string(),
            pool_package_id: None,
            weapon_lockbox: None,
            is_tank: false,
            is_healer: false,
            is_dps: true,
            mirror_advanced_class_id: None,
            mirror_advanced_class_key: String::new(),
            class_image: None,
            requirements: vec![],
        };
        let roster = ClassRoster {
            base_classes: vec![],
            advanced_classes: vec![
                adv(1, "force_wizard", "jedi_wizard"),
                adv(2, "shadow", "jedi_wizard"),
                adv(3, "specialist", "trooper"),
                adv(4, "commando", "trooper"),
            ],
            disciplines: vec![],
        };
        let kits = kits_from_roster(&roster);
        assert_eq!(kits.len(), 4);
        let sage = advanced_kit_in_roster(&roster, "jedi_consular", "sage");
        assert_eq!(sage.class, "jedi_consular");
        assert_eq!(sage.advanced, "sage");
        assert_eq!(sage.weapon, Weapon::Lightsaber);
        assert_eq!(sage.resource, Resource::Force { max: 600 });

        let shadow = advanced_kit_in_roster(&roster, "jedi_wizard", "shadow");
        assert_eq!(shadow.class, "jedi_consular");
        assert_eq!(shadow.weapon, Weapon::DoubleBladedLightsaber);
        assert_eq!(shadow.resource, Resource::Force { max: 100 });

        let trooper = class_kit_in_roster(&roster, "trooper");
        assert_eq!(trooper.advanced, "specialist");
        assert_eq!(trooper.weapon, Weapon::BlasterRifle);
        assert_eq!(trooper.resource, Resource::Cells);
    }

    #[test]
    fn a_health_threshold_reads_as_a_percentage_or_none() {
        let entry = |threshold: Option<i64>| loadout::Entry {
            health_threshold: threshold,
            ..loadout::Entry::default()
        };
        assert_eq!(threshold_of(&entry(None)), 0);
        assert_eq!(threshold_of(&entry(Some(-1))), 0);
        assert_eq!(threshold_of(&entry(Some(50))), 50);
        assert_eq!(threshold_of(&entry(Some(150))), 100);
    }

    #[test]
    fn disciplines_come_from_the_package_names() {
        let names: Vec<String> = [
            "apc.jedi_knight.base",
            "apc.jedi_knight.guardian.base",
            "apc.jedi_knight.guardian.vigilance",
            "apc.jedi_knight.guardian.defense",
            "apc.jedi_knight.guardian.defense_mods",
            "apc.jedi_knight.guardian.utility",
            "apc.jedi_knight.guardian.focus",
            "apc.jedi_knight.sentinel.combat",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let knight = class_kit("jedi_knight");
        assert_eq!(
            knight.disciplines(&names),
            vec!["defense", "focus", "vigilance"]
        );
        assert_eq!(knight.package(), "apc.jedi_knight.guardian.base");
        assert_eq!(
            knight.discipline_package("defense"),
            "apc.jedi_knight.guardian.defense"
        );
    }

    struct KitSource {
        by_name: std::collections::HashMap<String, Fields>,
        by_id: std::collections::HashMap<u64, (String, Fields)>,
    }

    impl PrototypeSource for KitSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no fixture {name}"))
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            self.by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("no fixture id {id:#x}"))
        }
    }

    fn kit_tables() -> Tables {
        let mut level_rows = Vec::new();
        for level in 1..=80 {
            level_rows.push((Value::Int(level), Value::Int(100 * level)));
        }
        let table_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(
                    [2, 3, 4, 5, 6, 7, 10]
                        .into_iter()
                        .map(|key| (Value::Int(key), Value::Map(level_rows.clone())))
                        .collect(),
                ),
            }],
        };
        Tables {
            damage: known::StandardTable::from_fields(&table_fields),
            healing: known::StandardTable::from_fields(&table_fields),
            shield: Default::default(),
            rating: Default::default(),
            derived: Default::default(),
            names: Default::default(),
            weapon: Default::default(),
            armor: Default::default(),
            ..Default::default()
        }
    }

    fn ability_fields(fields: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    fn action_entry(kind: i64, floats: Vec<(i64, f32)>) -> Value {
        let mut sub = vec![Field {
            id: known::ACTION_TYPE,
            kind: 0,
            value: Value::Enum(kind),
        }];
        if !floats.is_empty() {
            sub.push(Field {
                id: known::FLOAT_PARAMS,
                kind: 0,
                value: Value::Map(
                    floats
                        .into_iter()
                        .map(|(k, v)| (Value::Int(k), Value::Float(v)))
                        .collect(),
                ),
            });
        }
        Value::Object(sub)
    }

    fn effect_list(actions: Vec<Value>) -> Field {
        Field {
            id: known::EFFECTS,
            kind: 0,
            value: Value::List(vec![Value::Object(vec![Field {
                id: known::ACTIONS,
                kind: 0,
                value: Value::List(actions),
            }])]),
        }
    }

    fn attack_fields(cost: f32, cooldown: f32) -> Fields {
        let mut f = vec![
            Field {
                id: 0x4000_0000_3d2e_4226, // target_rule = Enemy (2)
                kind: 0,
                value: Value::Enum(2),
            },
            Field {
                id: 0x4000_0000_3d2e_4220, // max_range = 3.0 (30 m)
                kind: 0,
                value: Value::Float(3.0),
            },
            effect_list(vec![action_entry(
                known::ACTION_DAMAGE,
                vec![
                    (known::PARAM_COEFFICIENT, 1.0),
                    (known::PARAM_STANDARD_HEALTH_MIN, 0.1),
                    (known::PARAM_STANDARD_HEALTH_MAX, 0.1),
                ],
            )]),
        ];
        if cost > 0.0 {
            f.push(Field {
                id: 0x4000_0000_3d2e_421d, // energy_cost
                kind: 0,
                value: Value::Float(cost),
            });
        }
        if cooldown > 0.0 {
            f.push(Field {
                id: 0x4000_0000_3d2e_41ff, // cooldown
                kind: 0,
                value: Value::Float(cooldown),
            });
        }
        ability_fields(f)
    }

    fn heal_fields(passive: bool) -> Fields {
        let mut f = vec![
            Field {
                id: 0x4000_0000_3d2e_4226, // target_rule = Friendly (3)
                kind: 0,
                value: Value::Enum(3),
            },
            Field {
                id: 0x4000_0000_3d2e_4220, // max_range = 3.0 (30 m)
                kind: 0,
                value: Value::Float(3.0),
            },
            effect_list(vec![action_entry(
                known::ACTION_HEAL,
                vec![
                    (known::PARAM_COEFFICIENT, 1.5),
                    (known::PARAM_STANDARD_HEALTH_MIN, 0.12),
                    (known::PARAM_STANDARD_HEALTH_MAX, 0.15),
                ],
            )]),
        ];
        if passive {
            f.push(Field {
                id: 0x4000_0000_3d2e_41ef, // is_passive
                kind: 0,
                value: Value::Bool(true),
            });
        }
        ability_fields(f)
    }

    fn rest_fields() -> Fields {
        ability_fields(vec![
            Field {
                id: 0x4000_0000_3d2e_4226,
                kind: 0,
                value: Value::Enum(0),
            },
            effect_list(vec![action_entry(
                known::ACTION_REGEN_HEALTH,
                vec![(known::PARAM_REGEN_SHARE, 0.07)],
            )]),
        ])
    }

    fn restore_fields() -> Fields {
        ability_fields(vec![
            Field {
                id: 0x4000_0000_3d2e_4226,
                kind: 0,
                value: Value::Enum(0),
            },
            effect_list(vec![action_entry(
                known::ACTION_RESTORE_ENERGY,
                vec![(known::PARAM_AMOUNT, 50.0)],
            )]),
        ])
    }

    fn interrupt_fields() -> Fields {
        ability_fields(vec![
            Field {
                id: 0x4000_0000_3d2e_4226,
                kind: 0,
                value: Value::Enum(2),
            },
            Field {
                id: 0x4000_0000_3d2e_4220,
                kind: 0,
                value: Value::Float(3.0),
            },
            effect_list(vec![action_entry(known::ACTION_ABILITY_INTERRUPT, vec![])]),
        ])
    }

    fn pkg_entry(level: i64) -> Value {
        Value::Object(vec![
            Field {
                id: loadout::ENTRY_LEVEL,
                kind: 0,
                value: Value::Int(level),
            },
            Field {
                id: loadout::ENTRY_AUTO_ACQUIRE,
                kind: 0,
                value: Value::Bool(true),
            },
        ])
    }

    #[test]
    fn player_kit_prioritizes_combat_heals_and_routes_overflow_without_dropping_basic_or_interrupt()
    {
        let tables = kit_tables();
        let keys = Keys::default();
        let knight = class_kit("jedi_knight");
        let mut by_name = std::collections::HashMap::new();
        let mut by_id = std::collections::HashMap::new();
        let mut pkg_map = Vec::new();
        let mut next_id = 1000u64;
        let mut add = |name: &str, level: i64, fields: Fields| -> AbilityId {
            let id = next_id;
            next_id += 1;
            by_id.insert(id, (name.to_string(), fields));
            pkg_map.push((Value::Ref(id), pkg_entry(level)));
            play::rotation::ability(name)
        };

        let basic_id = add("abl.flurry.strike", 1, attack_fields(0.0, 0.0));
        let rest_id = add("abl.jedi_knight.introspection", 1, rest_fields());
        let restore1 = add("abl.jedi_knight.restore_a", 2, restore_fields());
        let restore2 = add("abl.jedi_knight.restore_b", 3, restore_fields());
        let restore3 = add("abl.jedi_knight.restore_c", 4, restore_fields());
        let heal1 = add("abl.jedi_knight.heal_one", 5, heal_fields(false));
        let heal2 = add("abl.jedi_knight.heal_two", 6, heal_fields(false));
        let heal3 = add("abl.jedi_knight.heal_three", 7, heal_fields(false));
        let heal4 = add("abl.jedi_knight.heal_four", 8, heal_fields(false));
        let passive_heal = add("abl.jedi_knight.passive_heal", 9, heal_fields(true));
        let interrupt_id = add("abl.jedi_knight.force_kick", 18, interrupt_fields());
        for i in 0..8 {
            add(
                &format!("abl.jedi_knight.attack_{i}"),
                10 + i,
                attack_fields(20.0, 6.0),
            );
        }

        let pkg = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::ABL_PACKAGE_ABILITIES_LIST,
                kind: 8,
                value: Value::Map(pkg_map),
            }],
        };
        by_name.insert(knight.base(), pkg);
        by_name.insert(knight.package(), ability_fields(vec![]));

        let src = KitSource { by_name, by_id };
        let kit = player_kit(&src, &tables, &keys, knight, None, 20);

        assert_eq!(kit.bar.first().copied(), Some(basic_id));
        assert_eq!(kit.bar.last().copied(), Some(interrupt_id));
        assert!(kit.bar.len() <= BAR_SLOTS);
        // Passive heal must stay excluded.
        assert!(!kit.bar.contains(&passive_heal));
        // Rest and all four active combat heals must stay on the bar despite 3 earlier restores.
        assert!(kit.bar.contains(&rest_id));
        for h in [heal1, heal2, heal3, heal4] {
            assert!(kit.bar.contains(&h), "missing combat heal {h:?} from bar");
            let def = &kit.abilities.iter().find(|(d, _)| d.id == h).unwrap().0;
            assert!(def.heal.is_some());
            assert_eq!(def.damage, 0);
        }
        // Rest stays ahead of heals in defensives, and non-heal restores did not crowd out heals.
        let rest_pos = kit.bar.iter().position(|&id| id == rest_id).unwrap();
        let heal1_pos = kit.bar.iter().position(|&id| id == heal1).unwrap();
        assert!(rest_pos < heal1_pos);
        assert!(
            !kit.bar.contains(&restore1)
                || !kit.bar.contains(&restore2)
                || !kit.bar.contains(&restore3)
        );

        // Level sync: a level 60 held to 20 keeps every ability, and strikes
        // for less than at 60.
        let at = |combat_level| {
            player_kit_with_weapon(
                &src,
                &tables,
                &keys,
                knight,
                None,
                60,
                combat_level,
                None,
                None,
                None,
            )
        };
        let (own, held) = (at(60), at(20));
        assert_eq!(own.bar, held.bar);
        let hit = |kit: &Kit| kit.abilities.iter().map(|(d, _)| d.damage).max();
        assert!(hit(&held) < hit(&own), "{:?} {:?}", hit(&held), hit(&own));

        // Learned by level: only the abilities up to that level are there,
        // each level adds to the one before, and the basic attack always is.
        let learned = |top| {
            player_kit_learned(
                &src, &tables, &keys, knight, None, 20, 20, None, None, None, top,
            )
        };
        let ids =
            |kit: &Kit| -> Vec<AbilityId> { kit.abilities.iter().map(|(d, _)| d.id).collect() };
        let young = learned(Some(5));
        assert_eq!(young.basic, Some(basic_id));
        assert!(ids(&young).contains(&heal1), "level 5");
        assert!(!ids(&young).contains(&heal2), "level 6");
        assert_eq!(young.interrupt, None, "level 18");
        assert!(young.bar.iter().all(|id| ids(&young).contains(id)));
        let mut before = 0;
        for level in 0..=20 {
            let now = learned(Some(level));
            assert_eq!(now.bar.first().copied(), Some(basic_id), "level {level}");
            assert!(ids(&now).len() >= before, "level {level}");
            before = ids(&now).len();
        }
        assert_eq!(ids(&learned(Some(20))), ids(&kit));
        assert_eq!(learned(None).bar, kit.bar);
    }

    fn effect_record_fields(actions: Vec<Value>) -> Fields {
        ability_fields(vec![Field {
            id: known::EFFECTS,
            kind: 0,
            value: Value::List(vec![Value::Object(vec![Field {
                id: known::ACTIONS,
                kind: 0,
                value: Value::List(actions),
            }])]),
        }])
    }

    fn effect_ids_fields(effect: u64) -> Fields {
        ability_fields(vec![Field {
            id: 0x4000_000a_1d6b_4918,
            kind: 0,
            value: Value::List(vec![Value::Ref(effect)]),
        }])
    }

    fn stat_mod_action(stat: i64, amount: f32) -> Value {
        Value::Object(vec![
            Field {
                id: known::ACTION_TYPE,
                kind: 0,
                value: Value::Enum(known::ACTION_STAT_MODIFIER),
            },
            Field {
                id: known::INT_PARAMS,
                kind: 0,
                value: Value::Map(vec![(Value::Int(known::PARAM_STAT_ID), Value::Int(stat))]),
            },
            Field {
                id: known::FLOAT_PARAMS,
                kind: 0,
                value: Value::Map(vec![(
                    Value::Int(known::PARAM_AMOUNT),
                    Value::Float(amount),
                )]),
            },
        ])
    }

    #[test]
    fn player_kit_retains_guard_cleanse_breaker() {
        let tables = kit_tables();
        let keys = Keys::default();
        let knight = class_kit("jedi_knight");
        let mut by_name = std::collections::HashMap::new();
        let mut by_id = std::collections::HashMap::new();
        let mut pkg_map = Vec::new();
        let mut next_id = 1000u64;
        by_id.insert(
            900,
            (
                "abl.jedi_knight.guard/1/1".to_string(),
                effect_record_fields(vec![action_entry(
                    fmt_swtor::gom::effect::ACTION_REDIRECT_DAMAGE,
                    vec![(fmt_swtor::gom::effect::P_AMOUNT_PERCENT, 0.5)],
                )]),
            ),
        );
        by_id.insert(
            901,
            (
                "abl.jedi_knight.purge/1/1".to_string(),
                effect_record_fields(vec![action_entry(10, vec![])]),
            ),
        );
        let mut add = |name: &str, level: i64, fields: Fields| -> AbilityId {
            let id = next_id;
            next_id += 1;
            by_id.insert(id, (name.to_string(), fields));
            pkg_map.push((Value::Ref(id), pkg_entry(level)));
            play::rotation::ability(name)
        };

        let basic_id = add("abl.flurry.strike", 1, attack_fields(0.0, 0.0));
        let guard_id = add("abl.jedi_knight.guard", 1, effect_ids_fields(900));
        let cleanse_id = add("abl.jedi_knight.purge", 2, effect_ids_fields(901));
        let breaker_fields = ability_fields(vec![Field {
            id: 0x4000_004c_bb27_9988,
            kind: 0,
            value: Value::Bool(true),
        }]);
        let breaker_id = add("abl.jedi_knight.escape", 3, breaker_fields);
        let mezz_id = add(
            "abl.jedi_knight.sleep",
            4,
            ability_fields(vec![effect_list(vec![action_entry(
                known::ACTION_STUN,
                vec![],
            )])]),
        );
        let threat_id = add(
            "abl.jedi_knight.detaunt",
            5,
            ability_fields(vec![effect_list(vec![action_entry(
                known::ACTION_THREAT,
                vec![(known::PARAM_AMOUNT, -500.0)],
            )])]),
        );
        let buff_id = add(
            "abl.jedi_knight.might",
            6,
            ability_fields(vec![effect_list(vec![stat_mod_action(
                known::STAT_MELEE_DEFENCE,
                0.05,
            )])]),
        );

        let pkg = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::ABL_PACKAGE_ABILITIES_LIST,
                kind: 8,
                value: Value::Map(pkg_map),
            }],
        };
        by_name.insert(knight.base(), pkg);
        by_name.insert(knight.package(), ability_fields(vec![]));
        let src = KitSource { by_name, by_id };
        let kit = player_kit(&src, &tables, &keys, knight, None, 20);
        assert!(kit.bar.first().copied() == Some(basic_id));
        let kept =
            |id: AbilityId| kit.abilities.iter().any(|(d, _)| d.id == id) && kit.bar.contains(&id);
        for (name, id) in [
            ("guard", guard_id),
            ("cleanse", cleanse_id),
            ("cc breaker", breaker_id),
            ("mezz", mezz_id),
            ("threat drop", threat_id),
            ("class buff", buff_id),
        ] {
            assert!(kept(id), "{name} missing from kit: {:?}", kit.bar);
        }
    }

    #[test]
    fn an_npc_fights_with_its_class_and_its_own_packages_and_keeps_its_passives() {
        use fmt_swtor::gom::effect;
        let int_map = |list: Vec<(i64, i64)>| {
            Value::Map(
                list.into_iter()
                    .map(|(k, v)| (Value::Int(k), Value::Int(v)))
                    .collect(),
            )
        };
        let field = |id: u64, value: Value| Field { id, kind: 0, value };
        let package = |id: u64| {
            ability_fields(vec![field(
                known::ABL_PACKAGE_ABILITIES_LIST,
                Value::Map(vec![(Value::Ref(id), pkg_entry(10))]),
            )])
        };
        // The passive's record: struck under half health, it runs its
        // script's event and uses an ability no package lists.
        let sub = vec![
            field(
                known::EFF_TRIGGERS,
                Value::List(vec![Value::Object(vec![field(
                    known::EFF_TRIGGER_NAME,
                    Value::Enum(effect::TRIGGER_ON_DAMAGE_TAKEN),
                )])]),
            ),
            field(
                effect::CONDITIONS,
                Value::Map(vec![(
                    Value::Ref(1),
                    Value::Object(vec![
                        field(effect::CONDITION_NAME, Value::Enum(effect::COND_IF_HEALTH)),
                        field(known::INT_PARAMS, int_map(vec![(effect::P_COMPARISON, 5)])),
                        field(
                            known::FLOAT_PARAMS,
                            Value::Map(vec![(
                                Value::Int(effect::P_HEALTH_PERCENT),
                                Value::Float(50.0),
                            )]),
                        ),
                    ]),
                )]),
            ),
            field(
                known::ACTIONS,
                Value::List(vec![
                    Value::Object(vec![
                        field(
                            known::ACTION_TYPE,
                            Value::Enum(effect::ACTION_EXECUTE_HYDRA_HOOK),
                        ),
                        field(known::INT_PARAMS, int_map(vec![(effect::P_HOOK_OWNER, 1)])),
                        field(
                            known::STRING_PARAMS,
                            Value::Map(vec![(
                                Value::Int(effect::P_HOOK_EVENT),
                                Value::Str("phase_two".into()),
                            )]),
                        ),
                    ]),
                    Value::Object(vec![
                        field(
                            known::ACTION_TYPE,
                            Value::Enum(effect::ACTION_EXECUTE_ABILITY),
                        ),
                        field(
                            known::INT_PARAMS,
                            int_map(vec![(effect::P_ABILITY_SPEC, 14)]),
                        ),
                    ]),
                ]),
            ),
        ];
        let mut passive = effect_ids_fields(20);
        passive
            .fields
            .push(field(0x4000_0000_3d2e_41ef, Value::Bool(true)));
        let mut by_id = std::collections::HashMap::new();
        for (id, name, fields) in [
            (
                1,
                "class.npc.test",
                ability_fields(vec![field(known::CHR_ABILITY_PACKAGE, Value::Ref(2))]),
            ),
            (2, "apn.test.class", package(11)),
            (3, "apn.test.boss", package(12)),
            (4, "apn.test.passive", package(13)),
            (11, "abl.test.class_strike", attack_fields(0.0, 0.0)),
            (12, "abl.test.boss_strike", attack_fields(0.0, 0.0)),
            (13, "abl.test.boss_phase", passive),
            (14, "abl.test.set_off", attack_fields(0.0, 0.0)),
            (
                20,
                "abl.test.boss_phase/1/1",
                ability_fields(vec![
                    field(effect::EFF_HYDRA, Value::Ref(77)),
                    field(known::EFFECTS, Value::List(vec![Value::Object(sub)])),
                ]),
            ),
        ] {
            by_id.insert(id, (name.to_string(), fields));
        }
        let src = KitSource {
            by_name: Default::default(),
            by_id,
        };
        let npc = ability_fields(vec![
            field(known::NPC_CLASS_PACKAGE, Value::Ref(1)),
            field(
                known::NPC_ABILITY_PACKAGES,
                Value::List(vec![Value::Ref(3), Value::Ref(4)]),
            ),
        ]);
        let kit = npc_fight(
            &src,
            &kit_tables(),
            &Keys::default(),
            &npc,
            &Practice::default(),
        )
        .kit;
        let id = play::rotation::ability;
        assert!(kit.bar.contains(&id("abl.test.class_strike")));
        assert!(kit.bar.contains(&id("abl.test.boss_strike")));
        // What the passive sets off is known, but not on the bar.
        assert!(!kit.bar.contains(&id("abl.test.set_off")));
        assert!(
            kit.abilities
                .iter()
                .any(|(d, _)| d.id == id("abl.test.set_off"))
        );
        assert_eq!(kit.passives.len(), 1, "{:?}", kit.problems);
        let r = &kit.passives[0].reactions[0];
        assert_eq!(r.on, sim::aura::On::DamageTaken);
        assert_eq!(
            r.checks,
            vec![sim::aura::Check::Health {
                who: sim::aura::Whom::Wearer,
                cmp: 5,
                per_mille: 500,
                negated: false,
            }]
        );
        assert_eq!(
            r.deeds,
            vec![
                sim::aura::Deed::Hook {
                    script: Some(77),
                    event: "phase_two".into(),
                    on_target: false,
                },
                sim::aura::Deed::Execute(id("abl.test.set_off")),
            ]
        );
    }

    #[test]
    fn story_mode_hp_scale_and_npc_fight_scaled_keep_open_world_unchanged() {
        assert_eq!(story_mode_hp_scale(3, false), 100);
        assert_eq!(story_mode_hp_scale(6, false), 100);
        assert_eq!(story_mode_hp_scale(11, false), 100);
        assert_eq!(story_mode_hp_scale(2, true), 100);
        assert_eq!(story_mode_hp_scale(3, true), 100);
        assert_eq!(story_mode_hp_scale(4, true), 100);
        assert_eq!(story_mode_hp_scale(5, true), 100);
        assert!(story_mode_hp_scale(6, true) < 100);
        assert!(story_mode_hp_scale(11, true) < 100);

        let tables = kit_tables();
        let keys = Keys::default();
        let practice = Practice::default();
        let mut by_name = std::collections::HashMap::new();
        let mut by_id = std::collections::HashMap::new();
        let basic_id = 5001u64;
        by_id.insert(
            basic_id,
            ("abl.flurry.npc.melee".to_string(), attack_fields(0.0, 0.0)),
        );
        by_name.insert("abl.flurry.npc.melee".to_string(), attack_fields(0.0, 0.0));
        let apn_id = 5002u64;
        by_id.insert(
            apn_id,
            (
                "apn.test.boss".to_string(),
                Fields {
                    header_ids: vec![],
                    class: 0,
                    fields: vec![Field {
                        id: known::ABL_PACKAGE_ABILITIES_LIST,
                        kind: 8,
                        value: Value::Map(vec![(Value::Ref(basic_id), pkg_entry(10))]),
                    }],
                },
            ),
        );
        let src = KitSource { by_name, by_id };

        let npc_fields = |toughness: i64| Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                Field {
                    id: known::NPC_TOUGHNESS,
                    kind: 0,
                    value: Value::Int(toughness),
                },
                Field {
                    id: known::NPC_MIN_LEVEL,
                    kind: 0,
                    value: Value::Int(10),
                },
                Field {
                    id: known::CHR_ABILITY_PACKAGE,
                    kind: 0,
                    value: Value::Ref(apn_id),
                },
            ],
        };

        let boss = npc_fields(11);
        let open_world = npc_fight(&src, &tables, &keys, &boss, &practice);
        let unscaled = npc_fight_scaled(&src, &tables, &keys, &boss, &practice, false);
        assert_eq!(unscaled.max_hp, open_world.max_hp);

        let story_boss = npc_fight_scaled(&src, &tables, &keys, &boss, &practice, true);
        assert!(story_boss.max_hp < open_world.max_hp);
        assert_eq!(
            story_boss.max_hp,
            scale_story_mode_hp(open_world.max_hp, 11, true)
        );

        let elite = npc_fields(5);
        let open_elite = npc_fight(&src, &tables, &keys, &elite, &practice);
        let story_elite = npc_fight_scaled(&src, &tables, &keys, &elite, &practice, true);
        assert_eq!(story_elite.max_hp, open_elite.max_hp);

        // In the story mode the enemy, of level 10, follows the player down
        // and not up, and its health is that of the level it fights at.
        for (npc, toughness) in [(&boss, 11), (&elite, 5)] {
            for (player, level) in [(4, 4), (10, 10), (30, 10), (0, 1)] {
                let fight = npc_fight_in_story(&src, &tables, &keys, npc, &practice, player);
                assert_eq!(fight.level, level, "a level {player} player");
                let health = npc_health(&tables, &keys, &practice, level, fight.rank);
                assert_eq!(fight.max_hp, scale_story_mode_hp(health, toughness, true));
            }
        }
        assert_eq!(open_world.level, 10);
    }

    #[test]
    fn player_kit_with_weapon_uses_equipped_weapon_damage() {
        let tables = kit_tables();
        let keys = Keys::default();
        let knight = class_kit("jedi_knight");
        let mut by_name = std::collections::HashMap::new();
        by_name.insert(knight.base(), ability_fields(vec![]));
        let by_id = std::collections::HashMap::new();
        let src = KitSource { by_name, by_id };
        let custom = known::WeaponDamage {
            min: 420.0,
            max: 680.0,
            force_power: 1_500.0,
            tech_power: 0.0,
            energy: true,
        };
        let kit = player_kit_with_weapon(
            &src,
            &tables,
            &keys,
            knight,
            None,
            20,
            20,
            None,
            Some(custom),
            None,
        );
        let w = kit.weapon.expect("equipped weapon applied");
        assert_eq!(w.min, 420.0);
        assert_eq!(w.max, 680.0);
        assert_eq!(w.force_power, 1_500.0);
    }

    /// Kaon Under Siege, which is a flashpoint, and an open planet.
    const FLASHPOINT: u64 = 4611686059528731402;
    const PLANET: u64 = 4611686022825732973;

    #[test]
    fn a_kits_conditions_know_the_area() {
        const CONDITION: u64 = 0xe000_0000_0000_0077;
        const PHASE_TYPE: u64 = 0x4000_004f_2fb0_c048;
        let field = |id, value| Field { id, kind: 0, value };
        // Kind 46 asks for the kind of phase, and 4 is a flashpoint.
        let in_flashpoint = Value::Object(vec![
            field(known::CND_CONDITION_TYPE, Value::Enum(46)),
            field(PHASE_TYPE, Value::Enum(4)),
        ]);
        let record = ability_fields(vec![field(
            known::CND_CONDITIONS,
            Value::List(vec![in_flashpoint]),
        )]);
        let src = KitSource {
            by_name: Default::default(),
            by_id: [(CONDITION, ("cnd.test.in_flashpoint".to_string(), record))].into(),
        };
        let met = |area| {
            let kit = class_kit("jedi_knight");
            let ctx = condition_context(&src, kit, None, (20, 20), &Default::default(), area);
            crate::conditions::evaluate_known_in(&src, CONDITION, &ctx)
        };
        assert_eq!(met(Some(FLASHPOINT)), Ok(true));
        assert_eq!(met(Some(PLANET)), Ok(false));
        assert!(met(None).is_err());
    }

    /// The cloak of these four styles does more in a flashpoint or an
    /// operation. Its condition can only be answered with the area.
    #[test]
    fn live_a_kit_read_with_its_area_answers_the_flashpoint_condition() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let (tables, _) = crate::combat::Tables::read(&source);
        for (class, advanced) in [
            ("jedi_consular", "shadow"),
            ("sith_inquisitor", "assassin"),
            ("smuggler", "scoundrel"),
            ("agent", "operative"),
        ] {
            let kit = advanced_kit(class, advanced);
            let unanswered = |area| {
                player_kit_with_weapon(
                    &source,
                    &tables,
                    &Keys::default(),
                    kit,
                    None,
                    80,
                    80,
                    None,
                    None,
                    area,
                )
                .problems
                .iter()
                .any(|p| p.contains("cnd.global.is_in_flashpoint_operation"))
            };
            assert!(unanswered(None), "{advanced} asks for the area");
            assert!(!unanswered(Some(FLASHPOINT)), "{advanced}");
            assert!(!unanswered(Some(PLANET)), "{advanced}");
        }
    }

    #[test]
    fn an_ability_that_names_its_level_is_read_no_higher_than_the_ceiling() {
        let mut a = crate::abilities::Ability::from_record(
            "abl.jedi_knight.strike/60/5",
            &ability_fields(vec![]),
        );
        assert_eq!(crate::combat::read_level(&a, 10), 60);
        a.level_ceiling = Some(10);
        assert_eq!(crate::combat::read_level(&a, 10), 10);
    }

    #[test]
    fn live_every_style_holds_what_its_package_lists() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("open install"));
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        for style in swtor_world::starting_items::STYLES {
            let mut listed: Vec<String> =
                swtor_world::starting_items::package(&install, &catalog, style)
                    .into_iter()
                    .flat_map(|(id, count)| {
                        let (name, _) = catalog.fields_and_name_by_id(&install, id).unwrap();
                        std::iter::repeat_n(name, count as usize)
                    })
                    .filter(|name| name.starts_with(STARTING_ITEMS))
                    .collect();
            listed.sort();
            let (main, off) = starter_weapons(style);
            assert_eq!(listed, [main, off], "{style}");
            let id = catalog.id_by_name(&install, main).expect(main);
            use swtor_world::appearance as look;
            assert!(
                look::weapon_mesh_from_item(&install, &catalog, id).is_some(),
                "{style}"
            );
            assert!(
                look::weapon_sound_type_from_item(&install, &catalog, id).is_some(),
                "{style}"
            );
            assert!(
                look::weapon_stow_from_item(&install, &catalog, id, false).is_some(),
                "{style}"
            );
        }
    }
}
