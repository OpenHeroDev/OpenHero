//! The combat numbers the install's own tables hold, joined to the abilities
//! that use them.
//!
//! Two things here are read rather than written down: the per-level standard
//! damage and healing tables (`cbtStandardDamageInfo`, `cbtStandardHealingInfo`),
//! and the level an ability's standard-health share is read at, which is the
//! level the ability is trainable at — the second number of its `/22/7` name
//! suffix — and not the attacker's level.
//!
//! One thing is still a guess, and says so: which of a table's ten keys an
//! attacker uses. Nothing in the install names it yet, so it is a setting
//! (`Keys`, `data/combat/standard_keys.txt`) with a printed probe, the way
//! `swtor_prep` keeps every convention the files leave open.
//!
//! `tor combat <ability>` joins the two with a character sheet's bonus damage
//! (`swtor_prep::stats`) and prints the range `sim::resolve` would roll
//! between, so the whole chain is checked on a real install before the sim's
//! abilities are built from it. `definition` is that build: a record and its
//! tables become a `sim::AbilityDef`, and only what no field names — the cast
//! shape, the global cooldown, interruptibility — is the caller's setting.

use crate::abilities::Ability;
use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{self, StandardTable};
use std::path::Path;
use swtor_prep::combat::{Activation, Centi};
use swtor_prep::stats::NpcRank;
use swtor_world::catalog::{PrototypeCatalog, PrototypeSource};

/// Which of the two per-level tables a number comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Damage,
    Healing,
}

impl Kind {
    /// The install's own name for the table.
    pub fn object(self) -> &'static str {
        match self {
            Kind::Damage => known::STANDARD_DAMAGE,
            Kind::Healing => known::STANDARD_HEALING,
        }
    }
}

/// The install's standard damage and healing tables, and its shields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tables {
    pub damage: StandardTable,
    pub healing: StandardTable,
    /// Each shield tier's avoidance and absorb, from `cbtShieldPerLevel`
    /// (`known::ShieldTable`).
    pub shield: known::ShieldTable,
    /// What a rating buys in a stat, in bonus damage and in bonus healing,
    /// from `cbtStandardRatingInfo` (`known::RatingTable`).
    pub rating: known::RatingTable,
    /// The client's own rules for turning a rating into a stat, which is how
    /// the percentage stats get their numbers (`known::DerivedStats`).
    pub derived: known::DerivedStats,
    /// The install's names for the stats those rules name
    /// (`known::StatNames`, from `modStatData`).
    pub names: known::StatNames,
    /// Weapon damage by weapon kind, quality and item level, from
    /// `cbtWeaponPerLevelPrototype` (`known::WeaponTable`).
    pub weapon: known::WeaponTable,
    /// Armour ratings by weight, quality, level and slot, from
    /// `cbtArmorPerLevel` (`known::ArmorTable`).
    pub armor: known::ArmorTable,
    /// Item ratings by level and quality, from `itmRatingTablePrototype`
    /// (`known::ItemRatings`): what level sync holds gear to.
    pub item_ratings: known::ItemRatings,
    /// Each area's level limit, from `sysAreaInfoTablePrototype`
    /// (`known::AreaInfos`).
    pub areas: known::AreaInfos,
}

/// What a character wears, and the ratings the whole set adds up to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loadout {
    /// The slot the file names, and the item object's name.
    pub items: Vec<(String, String)>,
    pub ratings: swtor_prep::stats::Ratings,
}

/// The stat values an item carries when worn (`itmEquipModStats`), one pair
/// per stat id.
pub fn item_stats(fields: &Fields) -> Vec<(i64, f32)> {
    item_stats_in(&fields.fields)
}

fn item_stats_in(fields: &[fmt_swtor::gom::fields::Field]) -> Vec<(i64, f32)> {
    let Some(field) = fields.iter().find(|field| field.id == known::ITEM_STATS) else {
        return Vec::new();
    };
    let Value::Map(entries) = &field.value else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(stat, value)| match (stat, value) {
            (Value::Int(stat) | Value::Enum(stat), Value::Float(value)) => Some((*stat, *value)),
            _ => None,
        })
        .collect()
}

/// The slot and item name on each line of a loadout file.
fn loadout_lines(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some(slot), Some(item)) => out.push((slot.to_string(), item.to_string())),
            _ => problems.push(format!(
                "line {}: expected a slot and an item name",
                number + 1
            )),
        }
    }
    (out, problems)
}

/// A set of worn items, read from lines of `slot item.object.name`. What
/// could not be read is returned rather than skipped; a line with no item
/// after the slot, or an item the install does not hold, is a problem.
pub fn read_loadout(source: &dyn PrototypeSource, text: &str, level: u8) -> (Loadout, Vec<String>) {
    let (wanted, mut problems) = loadout_lines(text);
    let mut loadout = Loadout {
        ratings: swtor_prep::stats::Ratings {
            level,
            ..Default::default()
        },
        ..Default::default()
    };
    for (slot, item) in wanted {
        match source.fields_by_name(&item) {
            Ok(fields) => {
                for (stat, value) in item_stats(&fields) {
                    loadout.ratings.add_stat(stat, value);
                }
                loadout.items.push((slot, item));
            }
            Err(error) => problems.push(format!("{item}: {error}")),
        }
    }
    (loadout, problems)
}

/// The same, read straight from the install. The catalog keeps names for the
/// record kinds the rest of the game looks up, and the 131,000 item names
/// are not among them, so this walks the buckets once and decodes only the
/// items the file names.
pub fn read_loadout_from_install(
    install: &tor_vfs::Install,
    text: &str,
    level: u8,
) -> (Loadout, Vec<String>) {
    use std::collections::{HashMap, HashSet};
    let (wanted, mut problems) = loadout_lines(text);
    let names: HashSet<String> = wanted.iter().map(|(_, item)| item.clone()).collect();
    let mut found: HashMap<String, Vec<fmt_swtor::gom::fields::Field>> = HashMap::new();
    if install.has_node_overrides() {
        for name in &names {
            if let Some(Ok(ov_bytes)) = install.read_node_override(name)
                && let Ok(fields) =
                    fmt_swtor::gom::find_fields_node_override(&ov_bytes, &[known::ITEM_STATS])
            {
                found.insert(name.clone(), fields);
            }
        }
    }
    if found.len() < names.len() {
        for hash in install.sweep_order() {
            let Some(Ok(head)) = install.read_hash_prefix(hash, 4) else {
                continue;
            };
            // Items live in buckets; reading anything else would be 800,000
            // files for nothing.
            if &head[..] != fmt_swtor::gom::bucket::MAGIC {
                continue;
            }
            let Some(Ok(bytes)) = install.read_hash(hash) else {
                continue;
            };
            let Ok(nodes) = fmt_swtor::gom::bucket::read(&bytes) else {
                continue;
            };
            for node in nodes {
                if !names.contains(node.name) || found.contains_key(node.name) {
                    continue;
                }
                if let Ok(fields) = node.find_fields(&[known::ITEM_STATS]) {
                    found.insert(node.name.to_string(), fields);
                }
            }
        }
    }
    let mut loadout = Loadout {
        ratings: swtor_prep::stats::Ratings {
            level,
            ..Default::default()
        },
        ..Default::default()
    };
    for (slot, item) in wanted {
        match found.get(&item) {
            Some(fields) => {
                for (stat, value) in item_stats_in(fields) {
                    loadout.ratings.add_stat(stat, value);
                }
                loadout.items.push((slot, item));
            }
            None => problems.push(format!("{item}: no such object in the install")),
        }
    }
    (loadout, problems)
}

/// One table, or nothing with the reason it was not read.
fn table(source: &dyn PrototypeSource, kind: Kind, problems: &mut Vec<String>) -> StandardTable {
    match source.fields_by_name(kind.object()) {
        Ok(fields) => StandardTable::from_fields(&fields),
        Err(error) => {
            problems.push(format!("{}: {error}", kind.object()));
            StandardTable::default()
        }
    }
}

impl Tables {
    /// Reads both tables from a record source (the install, or a test's own
    /// records). What could not be read is returned rather than skipped.
    pub fn read(source: &dyn PrototypeSource) -> (Tables, Vec<String>) {
        let mut problems = Vec::new();
        let damage = table(source, Kind::Damage, &mut problems);
        let healing = table(source, Kind::Healing, &mut problems);
        let shield = match source.fields_by_name(known::SHIELD_TABLE) {
            Ok(fields) => known::ShieldTable::from_fields(&fields),
            Err(error) => {
                problems.push(format!("{}: {error}", known::SHIELD_TABLE));
                known::ShieldTable::default()
            }
        };
        let rating = match source.fields_by_name(known::RATING_TABLE) {
            Ok(fields) => known::RatingTable::from_fields(&fields),
            Err(error) => {
                problems.push(format!("{}: {error}", known::RATING_TABLE));
                known::RatingTable::default()
            }
        };
        let read = |name: &str, problems: &mut Vec<String>| match source.fields_by_name(name) {
            Ok(fields) => Some(fields),
            Err(error) => {
                problems.push(format!("{name}: {error}"));
                None
            }
        };
        let mapping = read(known::DERIVED_MAPPING, &mut problems);
        let modifiers = read(known::DERIVED_MODIFIERS, &mut problems);
        let derived = match (mapping, modifiers) {
            (Some(mapping), Some(modifiers)) => {
                known::DerivedStats::from_fields(&mapping, &modifiers)
            }
            _ => known::DerivedStats::default(),
        };
        // Without the weapon table, a weapon attack keeps the share that
        // stands in for its weapon (`PLAYER_WEAPON_SHARE`), so it is not a
        // problem.
        let mut weapon = source
            .fields_by_name(known::WEAPON_TABLE)
            .map(|fields| known::WeaponTable::from_fields(&fields))
            .unwrap_or_default();
        // Which weapon kinds hit with energy (lightsabers, blasters).
        weapon.energy = source
            .fields_by_name(known::WEAPON_KINDS)
            .map(|fields| known::energy_weapons(&fields))
            .unwrap_or_default();
        let armor = source
            .fields_by_name(known::ARMOR_TABLE)
            .map(|fields| known::ArmorTable::from_fields(&fields))
            .unwrap_or_default();
        // Without these two, no area holds a character's level down.
        let item_ratings = source
            .fields_by_name(known::ITEM_RATING_TABLE)
            .map(|fields| known::ItemRatings::from_fields(&fields))
            .unwrap_or_default();
        let areas = source
            .fields_by_name(known::AREA_INFO_TABLE)
            .map(|fields| known::AreaInfos::from_fields(&fields))
            .unwrap_or_default();
        let names = match source.fields_by_name(known::STAT_DATA) {
            Ok(fields) => known::StatNames::from_fields(&fields),
            Err(error) => {
                problems.push(format!("{}: {error}", known::STAT_DATA));
                known::StatNames::default()
            }
        };
        (
            Tables {
                damage,
                healing,
                shield,
                rating,
                derived,
                names,
                weapon,
                armor,
                item_ratings,
                areas,
            },
            problems,
        )
    }

    /// The amount for `key` at `level`, from one of the tables.
    pub fn at(&self, kind: Kind, key: i64, level: i64) -> Option<i64> {
        match kind {
            Kind::Damage => self.damage.at(key, level),
            Kind::Healing => self.healing.at(key, level),
        }
    }

    /// The keys either table holds, in order (both tables carry the same
    /// ones in the 32-bit client).
    pub fn keys(&self) -> Vec<i64> {
        let mut keys = self.damage.keys();
        for key in self.healing.keys() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys.sort();
        keys
    }
}

/// Reads the tables from an install, through the names the catalog indexes.
pub fn read_tables(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
) -> (Tables, Vec<String>) {
    struct Source<'a> {
        install: &'a tor_vfs::Install,
        catalog: &'a PrototypeCatalog,
    }
    impl PrototypeSource for Source<'_> {
        fn fields_by_name(&self, name: &str) -> Result<fmt_swtor::gom::fields::Fields, String> {
            self.catalog.fields_by_name(self.install, name)
        }
        fn fields_and_name_by_id(
            &self,
            id: u64,
        ) -> Result<(String, fmt_swtor::gom::fields::Fields), String> {
            self.catalog.fields_and_name_by_id(self.install, id)
        }
    }
    Tables::read(&Source { install, catalog })
}

/// The level an ability's standard-health share is read at: the level the
/// ability is trainable at, the second number of its record name's `/22/7`
/// suffix (level 22, rank 7).
///
/// The published formula list is the source: the lookup table's "level is
/// the level the ability is trainable, not the level of the player", and an
/// ability from a skill tree, whose name carries no suffix, uses the
/// character's own level. `None` therefore means "the attacker's level".
pub fn ability_level(name: &str) -> Option<i64> {
    let mut parts = name.rsplit('/');
    let rank = parts.next()?;
    let level = parts.next()?;
    if rank.parse::<i64>().is_err() {
        return None;
    }
    level.parse::<i64>().ok().filter(|level| *level > 0)
}

/// Who is attacking, as the key rule sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attacker {
    Player,
    Rank(NpcRank),
    /// An enemy by its record's own toughness value (`cbtToughness`),
    /// which is its table key (see [`Keys::key`]).
    Toughness(i64),
}

/// Which standard-damage table key each kind of attacker uses.
///
/// The tables' keys are the game's toughness values (`cbtToughness` in
/// `client.gom`, counted from 1): 2 weak, 3 standard, 4 strong, 5 the first
/// boss tier, 6 raid boss, 7 player, 8 companion and 9 to 11 the later boss
/// tiers. A player reads key 7, as the emulator (swtor-dx12-emu) does for
/// both damage and health. The ranks' keys are still a `[verify]` setting.
/// `data/combat/standard_keys.txt` overrides them without a rebuild, and
/// `tor combat` prints every key's amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub player: i64,
    pub ranks: [i64; 6],
}

impl Default for Keys {
    fn default() -> Keys {
        Keys {
            player: 7,
            ranks: [2, 3, 4, 5, 6, 7],
        }
    }
}

impl Keys {
    /// The key an attacker's standard health is read from.
    pub fn key(&self, attacker: Attacker) -> i64 {
        match attacker {
            Attacker::Player => self.player,
            Attacker::Rank(rank) => self.ranks[rank as usize],
            // An enemy reads the row of its own toughness, as the emulator
            // (swtor-dx12-emu) does. Toughness 12 to 14 have no row and
            // read the raid boss row, 6. A toughness the tables do not hold
            // reads the standard row, 3.
            Attacker::Toughness(t) => match t {
                2..=11 => t,
                12..=14 => 6,
                _ => 3,
            },
        }
    }

    /// Reads the setting's text: one `name key` line per attacker, `#` for
    /// comments. A name it does not know is an error, so a typo is caught;
    /// an attacker it leaves out keeps its default.
    pub fn parse(text: &str) -> Result<Keys, String> {
        let mut keys = Keys::default();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let name = parts.next().unwrap_or_default().to_ascii_lowercase();
            let value = parts
                .next()
                .ok_or_else(|| format!("line {}: `{name}` has no key", index + 1))?;
            let key: i64 = value
                .parse()
                .map_err(|_| format!("line {}: `{value}` is not a table key", index + 1))?;
            match name.as_str() {
                "player" => keys.player = key,
                "weak" => keys.ranks[NpcRank::Weak as usize] = key,
                "standard" => keys.ranks[NpcRank::Standard as usize] = key,
                "strong" => keys.ranks[NpcRank::Strong as usize] = key,
                "elite" => keys.ranks[NpcRank::Elite as usize] = key,
                "champion" => keys.ranks[NpcRank::Champion as usize] = key,
                "boss" => keys.ranks[NpcRank::Boss as usize] = key,
                other => {
                    return Err(format!(
                        "line {}: `{other}` is not a kind of attacker",
                        index + 1
                    ));
                }
            }
        }
        Ok(keys)
    }

    /// Reads a keys file, saying which one failed rather than using the
    /// defaults silently.
    pub fn load(path: &Path) -> Result<Keys, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Keys::parse(&text),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }
}

/// An ability's numbers at one level, as the tables and a sheet give them:
/// the range before the attack roll, so `sim::resolve` decides what lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Worked {
    /// The level the standard-health amount was read at.
    pub level: i64,
    pub key: i64,
    pub standard_health: i64,
    pub min: Centi,
    pub max: Centi,
}

impl Worked {
    /// One tick of an over-time effect that deals this much over `ticks`,
    /// as the game divides it.
    pub fn per_tick(&self, ticks: u32) -> (Centi, Centi) {
        (
            swtor_prep::combat::per_tick(self.min, ticks),
            swtor_prep::combat::per_tick(self.max, ticks),
        )
    }
}

/// The level a record's numbers are read at: its own trainable level, else
/// the attacker's, as the formula list says of skill-tree abilities.
pub(crate) fn read_level(a: &Ability, attacker_level: u8) -> i64 {
    let level = ability_level(&a.name).unwrap_or(i64::from(attacker_level.max(1)));
    a.level_ceiling
        .map_or(level, |ceiling| level.min(i64::from(ceiling.max(1))))
}

/// An ability's numbers for one kind at an explicit key and level, not the
/// settings' choice: what `tor combat <ability>` prints key by key, so one
/// tooltip can say which key the game used.
pub fn worked(
    a: &Ability,
    tables: &Tables,
    kind: Kind,
    key: i64,
    level: i64,
    bonus: f32,
) -> Result<Worked, String> {
    worked_with(
        a,
        tables,
        kind,
        key,
        level,
        bonus,
        PLAYER_WEAPON_SHARE,
        None,
    )
}

/// The standard-health share a player's weapon attack is given when its
/// record has none: a tenth of its coefficient, because abilities that give
/// both carry a share that size (Slash: 1.66 and 0.166). The weapon's own
/// damage is not read yet ([verify] against a tooltip).
pub const PLAYER_WEAPON_SHARE: f32 = 0.1;

/// The same share for an enemy: also a tenth of its coefficient.
/// swtor-dx12-emu measured 0.4 on the generic NPC basic attack, but only in
/// a level 1 capture (`NpcDamageTable.hit`). At level 75 the table has grown
/// so fast (tier 3 is 3,651 at level 50 and 52,906 at 75) that 0.4 makes a
/// basic attack hit 21,000, harder than the enemies' own authored specials
/// (Rifle Shot 7,935, Hilt Strike 11,706). A tenth keeps the basic below
/// them ([verify]); `npc_damage_percent` in the practice settings scales
/// every enemy hit.
pub const NPC_WEAPON_SHARE: f32 = 0.1;

/// As [`worked`], with the attacker's weapon damage, and the share a weapon
/// attack is given in its place when no weapon is known, as a fraction of
/// its coefficient.
#[allow(clippy::too_many_arguments)]
pub fn worked_with(
    a: &Ability,
    tables: &Tables,
    kind: Kind,
    key: i64,
    level: i64,
    bonus: f32,
    weapon_share: f32,
    weapon: Option<known::WeaponDamage>,
) -> Result<Worked, String> {
    let action = match kind {
        Kind::Damage => a.damage.first(),
        Kind::Healing => a.heal.first(),
    };
    let action = *action.ok_or_else(|| match kind {
        Kind::Damage => format!("{} has no direct-damage action", a.name),
        Kind::Healing => format!("{} has no healing action known yet", a.name),
    })?;
    worked_action(
        a,
        action,
        tables,
        kind,
        key,
        level,
        bonus,
        weapon_share,
        weapon,
    )
}

/// One damage action's formula inputs, as [`worked_action`] reads them: the
/// table's standard health at `level`, the weapon's range for a weapon
/// strike, and the stand-in share a weapon attack gets when no weapon is
/// known. The sim works each hit out from it ([`sim::DamageFormula`]).
#[allow(clippy::too_many_arguments)]
pub fn damage_formula(
    a: &Ability,
    action: known::Damage,
    tables: &Tables,
    key: i64,
    level: i64,
    weapon_share: f32,
    weapon: Option<known::WeaponDamage>,
) -> Result<sim::DamageFormula, String> {
    let w = worked_inputs(
        a,
        action,
        tables,
        Kind::Damage,
        key,
        level,
        weapon_share,
        weapon,
    )?;
    Ok(sim::DamageFormula {
        coefficient: w.action.coefficient,
        share: (w.action.standard_health_min, w.action.standard_health_max),
        amount_modifier: w.action.amount_modifier,
        standard_health: w.standard_health,
        weapon: (w.weapon_min, w.weapon_max),
        percent: 100,
    })
}

/// What [`worked_action`] and [`damage_formula`] read before working the
/// formula.
struct Inputs {
    action: known::Damage,
    standard_health: f32,
    weapon_min: f32,
    weapon_max: f32,
}

#[allow(clippy::too_many_arguments)]
fn worked_inputs(
    a: &Ability,
    mut action: known::Damage,
    tables: &Tables,
    kind: Kind,
    key: i64,
    level: i64,
    weapon_share: f32,
    weapon: Option<known::WeaponDamage>,
) -> Result<Inputs, String> {
    let object = match kind {
        Kind::Damage => known::STANDARD_DAMAGE,
        Kind::Healing => known::STANDARD_HEALING,
    };
    let standard_health = tables
        .at(kind, key, level)
        .ok_or_else(|| format!("{} has no key {key} at level {level}", object))?
        as f32;
    // A weapon ability (no Force or tech spell type) adds the wielded
    // weapon's damage, scaled by its amount modifier. A weapon attack
    // (action 8) gives no standard-health share: with no weapon known, a
    // share of its coefficient stands in for the weapon (see
    // `PLAYER_WEAPON_SHARE` and `NPC_WEAPON_SHARE`).
    let strikes_with_weapon = kind == Kind::Damage
        && a.meta.spell_type == known::SpellType::None
        && action.amount_modifier > -1.0;
    let (mut weapon_min, mut weapon_max) = match (strikes_with_weapon, weapon) {
        (true, Some(w)) => (w.min, w.max),
        _ => (0.0, 0.0),
    };
    if action.standard_health_min == 0.0
        && action.standard_health_max == 0.0
        && action.coefficient > 0.0
        && kind == Kind::Damage
        && weapon_max == 0.0
    {
        let stand_in = action.coefficient * weapon_share * standard_health;
        if strikes_with_weapon {
            (weapon_min, weapon_max) = (stand_in, stand_in);
        } else {
            let share = action.coefficient * weapon_share;
            (action.standard_health_min, action.standard_health_max) = (share, share);
        }
    }
    Ok(Inputs {
        action,
        standard_health,
        weapon_min,
        weapon_max,
    })
}

/// As [`worked_with`], for one given action of the ability rather than its
/// first: a follow-up strike (`Ability::follow_ups`) is worked the same way.
#[allow(clippy::too_many_arguments)]
pub fn worked_action(
    a: &Ability,
    action: known::Damage,
    tables: &Tables,
    kind: Kind,
    key: i64,
    level: i64,
    bonus: f32,
    weapon_share: f32,
    weapon: Option<known::WeaponDamage>,
) -> Result<Worked, String> {
    let Inputs {
        action,
        standard_health,
        weapon_min,
        weapon_max,
    } = worked_inputs(a, action, tables, kind, key, level, weapon_share, weapon)?;
    let at = |roll: i32| -> Centi {
        match kind {
            Kind::Damage => sim::resolve::ability_damage(
                action.coefficient,
                action.standard_health_min,
                action.standard_health_max,
                action.amount_modifier,
                bonus,
                standard_health,
                weapon_min,
                weapon_max,
                roll,
            ),
            Kind::Healing => sim::resolve::ability_healing(
                action.coefficient,
                action.standard_health_min,
                action.standard_health_max,
                bonus,
                standard_health,
                roll,
            ),
        }
    };
    Ok(Worked {
        level,
        key,
        standard_health: standard_health as i64,
        min: at(0),
        max: at(1000),
    })
}

/// An ability's direct damage, before the attack roll.
pub fn damage(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    attacker: Attacker,
    attacker_level: u8,
    bonus_damage: f32,
) -> Result<Worked, String> {
    damage_with_weapon(
        a,
        tables,
        keys,
        attacker,
        attacker_level,
        bonus_damage,
        None,
    )
}

/// As [`damage`], with the attacker's wielded weapon's damage range.
pub fn damage_with_weapon(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    attacker: Attacker,
    attacker_level: u8,
    bonus_damage: f32,
    weapon: Option<known::WeaponDamage>,
) -> Result<Worked, String> {
    let share = match attacker {
        Attacker::Player => PLAYER_WEAPON_SHARE,
        Attacker::Rank(_) | Attacker::Toughness(_) => NPC_WEAPON_SHARE,
    };
    worked_with(
        a,
        tables,
        Kind::Damage,
        keys.key(attacker),
        read_level(a, attacker_level),
        bonus_damage,
        share,
        weapon,
    )
}

/// An ability's healing, before the roll: the same table read, the healing
/// column and the healing formula (no amount modifier).
pub fn healing(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    attacker: Attacker,
    attacker_level: u8,
    bonus_healing: f32,
) -> Result<Worked, String> {
    worked(
        a,
        tables,
        Kind::Healing,
        keys.key(attacker),
        read_level(a, attacker_level),
        bonus_healing,
    )
}

/// What the install does not say about an ability yet, so the caller chooses:
/// whether it triggers the global cooldown, how it is activated, and whether
/// that activation can be interrupted. No field has been identified for any of
/// them ([verify]), so they are settings rather than readings, like `Keys`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// Most abilities do; off-GCD ones (interrupts, some cooldowns) don't.
    pub on_gcd: bool,
    /// `None` is instant.
    pub activation: Option<Activation>,
    /// Only a cast can be interrupted: an instant one is never.
    pub interruptible: bool,
}

impl Default for Shape {
    fn default() -> Shape {
        Shape {
            on_gcd: true,
            activation: None,
            interruptible: false,
        }
    }
}

/// The character an ability is read for: which table key its kind of attacker
/// uses, the level to fall back on when its name carries no trainable one, and
/// the bonus damage its damage formula adds. A heal's bonus healing is not
/// here: it is applied when the heal lands, from the caster's own stats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caster {
    pub attacker: Attacker,
    pub level: u8,
    pub bonus_damage: f32,
    /// The wielded weapon's damage range (`Tables::weapon`), if known.
    pub weapon: Option<known::WeaponDamage>,
    /// The off-hand weapon's damage range, for a dual-wielder. Abilities
    /// with off-hand strikes land them only when it is set.
    pub off_hand: Option<known::WeaponDamage>,
}

/// The sim's own definition of an ability (`sim::AbilityDef`), built from the
/// install: its cooldown, cost, range and direct damage or heal are the
/// record's and the tables' own numbers, and its cast time, GCD and
/// interruptibility are the [`Shape`] the caller chose.
///
/// Damage is the middle of the range its numbers come to at the level it
/// trains at: `sim::resolve` rolls the attack around it. A heal keeps the
/// record's coefficient and share and the table's standard health, so it is
/// resolved with the caster's bonus healing when it lands, not before. An
/// ability that both strikes and heals plays as its heal, as `sim` does.
///
/// Left at the definition's own defaults, because no field has been identified
/// for them yet ([verify]): the delivery and damage type (kinetic melee for
/// now, so armour and defence apply as they would to a weapon), what it gives
/// back, and its debuffs and interrupts.
pub fn definition(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
    shape: Shape,
) -> Result<sim::AbilityDef, String> {
    let range = a
        .numbers
        .max_range_metres
        .map_or(0, |metres| (metres * 100.0).round() as i32);
    let mut def = sim::AbilityDef::instant(a.id, 0, range);
    def.min_range = a
        .numbers
        .min_range_metres
        .map_or(0, |metres| (metres.max(0.0) * 100.0).round() as i32);
    def.target_rule = a
        .numbers
        .target_rule
        .map_or(def.target_rule, sim::TargetRule::from_gom_enum);
    def.stealth = a.meta.has_stealth;
    if let Some(area) = a.meta.areas.first() {
        def.aoe = match *area {
            known::AreaShape::Sphere {
                radius_metres,
                max_targets,
            } => {
                let radius_cm = (radius_metres.max(0.0) * 100.0).round() as i32;
                let cap = max_targets.clamp(1, 255) as u8;
                if matches!(
                    def.target_rule,
                    sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
                ) {
                    sim::AoE::GroundCircle {
                        radius_cm,
                        max_targets: cap,
                    }
                } else {
                    sim::AoE::Sphere {
                        radius_cm,
                        max_targets: cap,
                    }
                }
            }
            known::AreaShape::Cone {
                range_metres,
                arc_degrees,
                max_targets,
            } => sim::AoE::Cone {
                range_cm: (range_metres.max(0.0) * 100.0).round() as i32,
                half_arc_deg: (arc_degrees.max(1.0) * 0.5).round() as u16,
                max_targets: max_targets.clamp(1, 255) as u8,
            },
        };
    }
    if def.target_rule == sim::TargetRule::PersistentGround
        && let Some(duration_ms) = a.meta.duration_ms.filter(|&d| d > 0)
    {
        def.ground_duration_ms = duration_ms as u64;
        def.ground_interval_ms = a.meta.tick_interval_ms.filter(|&t| t > 0).unwrap_or(0) as u64;
    }
    def.cooldown = u64::from(a.cooldown_ms().unwrap_or(0));
    // Force and the class resource both live in the sim's one pool.
    def.cost = a
        .cost()
        .map_or(0, |(_, amount)| (amount.max(0.0) * 100.0).round() as Centi);
    def.cost_slot = match a.cost() {
        Some(("Force", _)) => sim::CostSlot::Force,
        Some(("energy", _)) => sim::CostSlot::Energy,
        Some(("action points", _)) => sim::CostSlot::ActionPoints,
        _ => sim::CostSlot::None,
    };
    def.on_gcd = shape.on_gcd;
    def.activation = shape.activation;
    def.stun = a.controls.stun_ms.map_or(0, u64::from);
    def.taunt = a.controls.taunt_ms.is_some();
    def.taunt_ms = a.controls.taunt_ms.map_or(0, u64::from);
    def.slow = a
        .controls
        .slow
        .map(|(percent, ms)| (percent, u64::from(ms)));
    def.interruptible = shape.interruptible && shape.activation.is_some();
    def.guard = a.controls.guard.and_then(sim_guard);
    def.leap = a.controls.to_target;
    def.pull = a.meta.pulls;
    def.regen = a
        .meta
        .regen_share
        .map_or(0, |s| (s.clamp(0.0, 1.0) * 1000.0).round() as i32);
    // An ability that restores its user's resource (Recharge Cells) gives
    // it back when it lands, as a builder does.
    if let Some(amount) = a.meta.restore {
        def.builds += (amount * 100.0).round() as Centi;
    }
    if a.meta.action_point_gain > 0.0 {
        def.builds = (a.meta.action_point_gain * 100.0).round() as Centi;
    }
    def.attack = match a.meta.spell_type {
        known::SpellType::Force => sim::resolve::Attack::Force,
        known::SpellType::Tech => sim::resolve::Attack::Tech,
        known::SpellType::None => {
            if range > sim::MELEE_REACH {
                sim::resolve::Attack::Ranged
            } else {
                sim::resolve::Attack::Melee
            }
        }
    };
    // Its damage type: the record's own on a Force, tech or standard-health
    // strike, else the weapon's for a weapon strike.
    def.damage_type = match a.meta.damage_type {
        Some(known::DAMAGE_ENERGY) => sim::resolve::DamageType::Energy,
        Some(known::DAMAGE_ELEMENTAL) => sim::resolve::DamageType::Elemental,
        Some(known::DAMAGE_INTERNAL) => sim::resolve::DamageType::Internal,
        Some(_) => sim::resolve::DamageType::Kinetic,
        None if caster.weapon.is_some_and(|w| w.energy) => sim::resolve::DamageType::Energy,
        None => sim::resolve::DamageType::Kinetic,
    };
    def.defence = if !def.attack.is_weapon() || !a.meta.areas.is_empty() {
        sim::Defence::Unblockable
    } else {
        sim::Defence::Blockable
    };
    // The share of its damage its attacker heals for (Leeching Strike's
    // action has HealthStealPercentage 0.5); talents add to it or raise it.
    def.lifesteal = a
        .damage
        .first()
        .map_or(0, |d| (d.health_steal.max(0.0) * 1000.0).round() as i32);
    if !a.damage.is_empty() {
        let hit = damage_with_weapon(
            a,
            tables,
            keys,
            caster.attacker,
            caster.level,
            caster.bonus_damage,
            caster.weapon,
        )?;
        def.damage = (hit.min + hit.max) / 2;
        // Its weapon follow-ups land after the first hit on the same
        // target, each rolled on its own (Slash, Cyclone Slash).
        let share = match caster.attacker {
            Attacker::Player => PLAYER_WEAPON_SHARE,
            Attacker::Rank(_) | Attacker::Toughness(_) => NPC_WEAPON_SHARE,
        };
        let key = keys.key(caster.attacker);
        let level = read_level(a, caster.level);
        // The formula itself, so each hit adds the attacker's bonus damage
        // at that moment and rolls inside the ranges. Only an attacker with
        // no bonus damage baked in uses it: a caller that bakes a bonus in
        // keeps its fixed amount.
        if caster.bonus_damage == 0.0 {
            def.formula = Some(damage_formula(
                a,
                a.damage[0],
                tables,
                key,
                level,
                share,
                caster.weapon,
            )?);
        }
        // A flurry's blows (Strike's three) land as the first hit and
        // follow-ups, each rolled on its own, the way the emulator lands
        // them. A basic attack's opening reaction is the first hit, and
        // its main swing's blows each deal an equal share of the swing.
        // A flurry with no opening shares its one swing among all its
        // blows, the first hit included. The split applies only when the
        // first damage action is the opening or the swing itself.
        if let Some(f) = a.flurry {
            let blows = f.blows.max(2);
            let percent = (100 / blows as i64).max(1);
            let first_is = |d: known::Damage| a.damage.first() == Some(&d);
            let (follow_ups, split_first) = match f.opening {
                Some(o) if first_is(o) => (blows, false),
                None if first_is(f.main) => (blows - 1, true),
                _ => (0, false),
            };
            if split_first {
                def.damage = def.damage * percent / 100;
                if let Some(formula) = def.formula.as_mut() {
                    formula.percent = formula.percent * percent / 100;
                }
            }
            // A swing whose number of blows changes rolls it on each use. The
            // shares above are those of the most blows, and the sim raises
            // them when it rolls fewer.
            if split_first && f.fewest_blows < blows {
                def.blows = Some((f.fewest_blows.max(1), blows));
            }
            if follow_ups > 0 {
                let hit = worked_action(
                    a,
                    f.main,
                    tables,
                    Kind::Damage,
                    key,
                    level,
                    caster.bonus_damage,
                    share,
                    caster.weapon,
                )?;
                let amount = (hit.min + hit.max) / 2 * percent / 100;
                let formula = if def.formula.is_some() {
                    let mut m =
                        damage_formula(a, f.main, tables, key, level, share, caster.weapon)?;
                    m.percent = m.percent * percent / 100;
                    Some(m)
                } else {
                    None
                };
                for _ in 0..follow_ups {
                    def.follow_ups.push(amount.max(1));
                    if let Some(m) = formula {
                        def.follow_up_formulas.push(m);
                    }
                }
            }
        }
        for strike in &a.follow_ups {
            let hit = worked_action(
                a,
                *strike,
                tables,
                Kind::Damage,
                keys.key(caster.attacker),
                read_level(a, caster.level),
                caster.bonus_damage,
                share,
                caster.weapon,
            )?;
            let amount = (hit.min + hit.max) / 2;
            if amount > 0 {
                def.follow_ups.push(amount);
                if def.formula.is_some() {
                    def.follow_up_formulas.push(damage_formula(
                        a,
                        *strike,
                        tables,
                        key,
                        level,
                        share,
                        caster.weapon,
                    )?);
                }
            }
        }
    }
    // A dual-wielder's off-hand strikes: the off-hand weapon's roll, times
    // (1 + the strike's amount modifier), less the off-hand damage cut.
    if let Some(w) = caster.off_hand
        && !a.damage.is_empty()
    {
        for strike in &a.off_hand {
            let scale = (1.0 + strike.amount_modifier).max(0.0) * (1.0 - sim::OFF_HAND_DAMAGE_CUT);
            def.off_hand.push(sim::DamageFormula {
                coefficient: 0.0,
                share: (0.0, 0.0),
                amount_modifier: scale - 1.0,
                standard_health: 0.0,
                weapon: (w.min, w.max),
                percent: 100,
            });
        }
    }
    // Its buffs and debuffs, from its effect records: they carry its stuns,
    // roots, slows and self guards, gated as the records gate them, so the
    // older single-number readings step aside.
    if !a.effect_records.is_empty() {
        let plan = crate::auras::plan(a);
        def.auras = crate::auras::uses(a, tables, keys, caster);
        def.tags = crate::auras::ability_tags(a);
        def.deeds = crate::auras::deeds_on_land(a, tables, keys, caster);
        if plan.controls {
            def.stun = 0;
            def.slow = None;
        }
        def.guard = None;
        // A channel's ticks are its own damage already (each tick lands
        // the strike), so the ticking effect read as an aura adds none.
        if matches!(
            def.activation,
            Some(swtor_prep::combat::Activation::Channel { .. })
        ) {
            for u in &mut def.auras {
                if u.aura.tick.is_some_and(|t| !t.heal) {
                    u.aura.tick = None;
                }
            }
        }
        if let Some(ms) = plan.interrupt_ms
            && def.interrupts == 0
        {
            def.interrupts = ms;
        }
        def.interrupt_tags = plan.interrupt_tags.clone();
        def.interrupt_unless = plan.interrupt_unless.clone();
    }
    // Heals that live only in lasting records (Enure's on-apply heal, a
    // talent's heal on damage taken) are the auras' to play, not a heal
    // the ability lands at once.
    let heals_in = |lasting: bool| {
        a.effect_records
            .iter()
            .filter(|(_, _, r)| r.lasts() == lasting)
            .flat_map(|(_, _, r)| r.actions())
            .filter(|(_, x)| x.kind == known::ACTION_HEAL)
            .count()
    };
    let aura_heals_only =
        !a.effect_records.is_empty() && heals_in(false) == 0 && heals_in(true) >= a.heal.len();
    if !a.heal.is_empty() && !aura_heals_only {
        let level = read_level(a, caster.level);
        let key = keys.key(caster.attacker);
        let standard_health = tables.at(Kind::Healing, key, level).ok_or_else(|| {
            format!(
                "{} has no key {key} at level {level}",
                known::STANDARD_HEALING
            )
        })? as f32;
        let action = a.heal[0];
        def.heal = Some(sim::Heal {
            coefficient: action.coefficient,
            standard_health,
            share: (action.standard_health_min, action.standard_health_max),
        });
    }
    // The record's own rules, carried for the checks that honour them.
    let n = &a.numbers;
    let (requires_cover, requires_not_in_cover) = a
        .effect_records
        .first()
        .map(|(_, _, r)| {
            let mut req_in = false;
            let mut req_out = false;
            for sub in &r.subs {
                if !sub.actions.is_empty() || !sub.triggers.is_empty() {
                    continue;
                }
                if sub.conditions.contains(&fmt_swtor::gom::effect::COND_ELSE) {
                    continue;
                }
                for c in &sub.checks {
                    if c.kind == fmt_swtor::gom::effect::COND_IS_IN_COVER && !c.negated {
                        req_in = true;
                    } else if (c.kind == fmt_swtor::gom::effect::COND_IS_NOT_IN_COVER && !c.negated)
                        || (c.kind == fmt_swtor::gom::effect::COND_IS_IN_COVER && c.negated)
                    {
                        req_out = true;
                    }
                }
            }
            (req_in, req_out)
        })
        .unwrap_or((false, false));
    def.flags = sim::AbilityFlags {
        ignore_alacrity: n.ignore_alacrity,
        cast_while_moving: n.can_cast_while_moving,
        requires_grounded: n.requires_grounded_caster,
        useable_while_stunned: n.useable_while_stunned,
        useable_while_silenced: n.useable_while_silenced,
        breaks_stealth: n.breaks_stealth,
        modal_group: n.modal_group,
        requires_line_of_sight: n.line_of_sight_checked,
        uses_pushback: n.uses_spell_pushback,
        ignores_cover: a.effect_records.iter().any(|(_, _, r)| r.ignores_cover),
        requires_cover,
        requires_not_in_cover,
    };
    // Every timer id but its own: the ones it shares with other abilities.
    def.shared_timers = n
        .cooldown_timer_specs
        .iter()
        .copied()
        .filter(|t| Some(*t) != n.self_id)
        .collect();
    def.target_arc_deg = n
        .target_arc_degrees
        .map_or(0, |d| d.clamp(0.0, 360.0).round() as u16);
    def.target_arc_offset_deg = n
        .target_arc_offset_degrees
        .map_or(0, |d| d.clamp(-180.0, 180.0).round() as i16);
    def.ground_reticule_cm = n
        .ground_reticule_radius_metres
        .map_or(0, |m| (m.max(0.0) * 100.0).round() as i32);
    // Its damage or heal's threat share: 1 plus the record's percent.
    if let Some(p) = a.meta.threat_percent {
        def.threat_multiplier = ((1.0 + p).max(0.0) * 100.0).round() as i32;
    }
    def.threat_change = a.meta.threat_change.map(|(flat, share)| sim::ThreatChange {
        flat: (flat * 100.0).round() as Centi,
        share: (share * 1000.0).round() as i32,
    });
    // A bolt or a thrown saber flies to its target (`InvokeProjectile`).
    def.travel = crate::auras::travel(a);
    // Charges, when it holds more than one; a single charge is its cooldown.
    if let Some(max) = a.numbers.charges_max.filter(|m| *m > 1) {
        let recharge = a
            .numbers
            .charge_recharge_seconds
            .filter(|s| *s > 0)
            .map_or(def.cooldown, |s| s as u64 * 1_000);
        def.charges = Some((
            a.numbers.charges_initial.unwrap_or(0).clamp(0, max) as u32,
            max as u32,
            recharge,
        ));
    }
    Ok(def)
}

/// The longest guard the sim plays, in milliseconds. A longer one (an
/// hour-long class buff such as Force Might) is left out.
pub const GUARD_LONGEST_MS: u32 = 60_000;

/// A record's guard as the sim plays it, in per mille. The absorb amount
/// cuts Force and tech damage, because the emulator reads Saber Ward's
/// absorb from a trigger on Force and tech attacks ([verify]).
pub fn sim_guard(g: crate::abilities::Guard) -> Option<sim::Guard> {
    if g.ms == 0 || g.ms > GUARD_LONGEST_MS {
        return None;
    }
    let per_mille = |f: f32| (f.clamp(0.0, 1.0) * 1000.0).round() as i32;
    Some(sim::Guard {
        ms: u64::from(g.ms),
        defence: per_mille(g.defence),
        weapon_cut: per_mille(g.weapon_reduction),
        force_cut: per_mille(g.force_reduction.max(g.absorb)),
    })
}

/// Builds a [`sim::AbilityDef`] using the cast, channel, and GCD shape derived
/// directly from the ability record's GOM fields ([`Ability::derived_shape`]).
pub fn definition_from_record(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
) -> Result<sim::AbilityDef, String> {
    definition(a, tables, keys, caster, a.derived_shape())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use std::collections::HashMap;

    fn levels(base: i64) -> Value {
        Value::Map(
            (1..=5)
                .map(|level| (Value::Int(level), Value::Int(base * level)))
                .collect(),
        )
    }

    fn table_fields(rows: &[(i64, i64)]) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(
                    rows.iter()
                        .map(|(key, base)| (Value::Int(*key), levels(*base)))
                        .collect(),
                ),
            }],
        }
    }

    struct Fixture(HashMap<String, Fields>);

    impl PrototypeSource for Fixture {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no fixture {name}"))
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("no fixture id {id:#x}"))
        }
    }

    /// One shield tier as the install stores it: a stat, then a tier, then a
    /// level, then the row of numbers.
    fn shield_fields(absorb: f32) -> Fields {
        let row = Value::Object(vec![
            Field {
                id: known::SHIELD_MELEE_CHANCE,
                kind: 4,
                value: Value::Float(0.05),
            },
            Field {
                id: known::SHIELD_RANGE_CHANCE,
                kind: 4,
                value: Value::Float(0.05),
            },
            Field {
                id: known::SHIELD_MELEE_ABSORB,
                kind: 4,
                value: Value::Float(absorb),
            },
            Field {
                id: known::SHIELD_RANGE_ABSORB,
                kind: 4,
                value: Value::Float(absorb),
            },
            Field {
                id: known::SHIELD_TECH_CHANCE,
                kind: 4,
                value: Value::Float(0.05),
            },
            Field {
                id: known::SHIELD_FORCE_CHANCE,
                kind: 4,
                value: Value::Float(0.05),
            },
            Field {
                id: known::SHIELD_TECH_ABSORB,
                kind: 4,
                value: Value::Float(absorb),
            },
            Field {
                id: known::SHIELD_FORCE_ABSORB,
                kind: 4,
                value: Value::Float(absorb),
            },
        ]);
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::SHIELD_STAT_MAP,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Int(-3325415850905959312),
                    Value::Map(vec![(
                        Value::Int(1),
                        Value::Map(vec![(Value::Int(50), row)]),
                    )]),
                )]),
            }],
        }
    }

    fn stat_name_fields() -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::STAT_FQN_MAP,
                kind: 8,
                value: Value::Map(vec![
                    (
                        Value::Str("stat.rtg.accuracy".to_string()),
                        Value::Enum(154),
                    ),
                    (
                        Value::Str("stat.cbt.melee.critical_chance".to_string()),
                        Value::Enum(116),
                    ),
                ]),
            }],
        }
    }

    /// Items add up their own stats, and what the install does not hold is
    /// named rather than dropped quietly.
    fn item_fields(stats: &[(i64, f32)]) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::ITEM_STATS,
                kind: 8,
                value: Value::Map(
                    stats
                        .iter()
                        .map(|(stat, value)| (Value::Enum(*stat), Value::Float(*value)))
                        .collect(),
                ),
            }],
        }
    }

    #[test]
    fn a_loadout_adds_up_the_stats_of_what_it_wears() {
        let items = Fixture(HashMap::from([
            (
                "itm.head".to_string(),
                item_fields(&[(5, 100.0), (414, 200.0)]),
            ),
            (
                "itm.chest".to_string(),
                item_fields(&[(5, 50.0), (156, 40.0), (128, 30.0)]),
            ),
        ]));
        let text =
            "head itm.head\nchest itm.chest   # a comment\nboots itm.boots\n# nothing after this\n";
        let (loadout, problems) = read_loadout(&items, text, 80);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("itm.boots"));
        assert_eq!(loadout.items.len(), 2);
        assert_eq!(loadout.ratings.level, 80);
        assert_eq!(loadout.ratings.endurance, 150.0);
        assert_eq!(loadout.ratings.mastery, 200.0);
        assert_eq!(loadout.ratings.crit, 40.0);
        assert_eq!(loadout.ratings.shield, 30.0);
        assert_eq!(loadout.ratings.accuracy, 0.0);
    }

    /// One class, one rating and the two stats it feeds: Mastery to bonus
    /// damage by a plain factor, and a percentage stat by a capped rule.
    fn derived_mapping_fields() -> Fields {
        let link = |stat: i64, rule: i64| {
            Value::Object(vec![
                Field {
                    id: known::DERIVED_MAP_TARGET,
                    kind: 5,
                    value: Value::Enum(stat),
                },
                Field {
                    id: known::DERIVED_MAP_RULE,
                    kind: 2,
                    value: Value::Int(rule),
                },
            ])
        };
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::DERIVED_MAP_TABLE,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Enum(414),
                    Value::Map(vec![(
                        Value::Ref(0xe000_0000_0000_0001),
                        Value::List(vec![link(25, 1), link(116, 2)]),
                    )]),
                )]),
            }],
        }
    }

    fn derived_modifier_fields() -> Fields {
        let row = |fields: Vec<Field>| Value::Object(fields);
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::DERIVED_MOD_RULES,
                kind: 8,
                value: Value::Map(vec![
                    (
                        Value::Int(1),
                        Value::Map(vec![(
                            Value::Int(80),
                            row(vec![Field {
                                id: known::DERIVED_MOD_FACTOR,
                                kind: 4,
                                value: Value::Float(0.2),
                            }]),
                        )]),
                    ),
                    (
                        Value::Int(2),
                        Value::Map(vec![(
                            Value::Int(1),
                            row(vec![
                                Field {
                                    id: known::DERIVED_MOD_COEFFICIENT,
                                    kind: 4,
                                    value: Value::Float(0.5),
                                },
                                Field {
                                    id: known::DERIVED_MOD_CAP,
                                    kind: 4,
                                    value: Value::Float(0.3),
                                },
                            ]),
                        )]),
                    ),
                ]),
            }],
        }
    }

    /// The three rating lists as the install stores them, three steps each.
    fn rating_fields() -> Fields {
        let list = |values: [f32; 3]| Value::List(values.map(Value::Float).to_vec());
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                Field {
                    id: known::RATING_STAT_VALUE,
                    kind: 7,
                    value: list([1.0, 2.0, 3.0]),
                },
                Field {
                    id: known::RATING_DAMAGE_VALUE,
                    kind: 7,
                    value: list([2.3, 4.6, 6.9]),
                },
                Field {
                    id: known::RATING_HEALING_VALUE,
                    kind: 7,
                    value: list([3.4, 6.8, 10.2]),
                },
            ],
        }
    }

    fn fixture() -> Fixture {
        Fixture(HashMap::from([
            (
                known::STANDARD_DAMAGE.to_string(),
                table_fields(&[(3, 100), (7, 200)]),
            ),
            (
                known::STANDARD_HEALING.to_string(),
                table_fields(&[(3, 150), (7, 300)]),
            ),
            (known::SHIELD_TABLE.to_string(), shield_fields(0.15)),
            (known::RATING_TABLE.to_string(), rating_fields()),
            (known::DERIVED_MAPPING.to_string(), derived_mapping_fields()),
            (
                known::DERIVED_MODIFIERS.to_string(),
                derived_modifier_fields(),
            ),
            (known::STAT_DATA.to_string(), stat_name_fields()),
        ]))
    }

    fn action(kind: i64, coefficient: f32, min: f32, max: f32) -> Value {
        let params = Value::Map(vec![
            (
                Value::Int(known::PARAM_COEFFICIENT),
                Value::Float(coefficient),
            ),
            (
                Value::Int(known::PARAM_STANDARD_HEALTH_MIN),
                Value::Float(min),
            ),
            (
                Value::Int(known::PARAM_STANDARD_HEALTH_MAX),
                Value::Float(max),
            ),
        ]);
        Value::List(vec![Value::Object(vec![
            Field {
                id: known::ACTION_TYPE,
                kind: 0,
                value: Value::Enum(kind),
            },
            Field {
                id: known::FLOAT_PARAMS,
                kind: 0,
                value: params,
            },
        ])])
    }

    fn ability(name: &str, kind: i64) -> Ability {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::EFFECTS,
                kind: 0,
                value: action(kind, 1.0, 0.1, 0.2),
            }],
        };
        Ability::from_record_with(name, &fields, &known::ActionKinds::default())
    }

    #[test]
    fn the_abilitys_trainable_level_is_read_from_its_name() {
        assert_eq!(ability_level("abl.knight.force_sweep/22/7"), Some(22));
        assert_eq!(ability_level("abl.knight.force_sweep/1/1"), Some(1));
        assert_eq!(ability_level("abl.knight.force_sweep"), None);
        assert_eq!(ability_level("abl.knight.variant/abc/7"), None);
        assert_eq!(ability_level("abl.knight.variant/22/abc"), None);
        assert_eq!(ability_level("abl.knight.variant/0/1"), None);
    }

    #[test]
    fn both_tables_are_read_with_their_keys() {
        let (tables, problems) = Tables::read(&fixture());
        assert!(problems.is_empty());
        assert_eq!(tables.keys(), vec![3, 7]);
        assert_eq!(tables.at(Kind::Damage, 3, 2), Some(200));
        assert_eq!(tables.at(Kind::Healing, 7, 5), Some(1_500));
        assert_eq!(tables.at(Kind::Damage, 9, 2), None);
        let row = tables.shield.first().expect("a shield tier");
        assert_eq!(row.melee_chance, 0.05);
        assert_eq!(row.range_chance, 0.05);
        assert_eq!(row.melee_absorb, 0.15);
        assert_eq!(row.range_absorb, 0.15);
        let step = tables.rating.at(1).expect("the first rating step");
        assert_eq!(step.stat, 1.0);
        assert_eq!(step.damage, 2.3);
        assert_eq!(step.healing, 3.4);
        assert_eq!(tables.rating.at(3).map(|s| s.stat), Some(3.0));
        assert_eq!(
            tables.rating.at(9).map(|s| s.stat),
            Some(3.0),
            "past the end takes the last step"
        );
        assert_eq!(tables.rating.at(0), None);
        // A rating feeds two stats for the one class the fixture names.
        let class = 0xe000_0000_0000_0001;
        let links: Vec<i64> = tables
            .derived
            .targets(class, 414)
            .map(|l| l.target)
            .collect();
        assert_eq!(links, vec![25, 116]);
        assert_eq!(
            tables.derived.targets(0xe000_0000_0000_0002, 414).count(),
            0
        );
        // A plain factor multiplies.
        assert_eq!(tables.derived.value(1, 80, 100.0), Some(20.0));
        assert_eq!(
            tables.derived.value(1, 1, 100.0),
            None,
            "the rule's only row is level 80, so level 1 has none"
        );
        // A capped rule lands under its cap and rises with the rating.
        let low = tables.derived.value(2, 1, 10.0).expect("a percentage");
        let high = tables.derived.value(2, 1, 100.0).expect("a percentage");
        assert!(low > 0.0 && low < 0.3, "{low}");
        assert!(high > low && high < 0.3, "{high}");
        // The install's names, without their `stat.` prefix.
        assert_eq!(tables.names.short(154), Some("rtg.accuracy"));
        assert_eq!(tables.names.short(116), Some("cbt.melee.critical_chance"));
        assert_eq!(tables.names.short(999), None);
    }

    #[test]
    fn a_missing_table_is_named_not_guessed() {
        let empty = Fixture(HashMap::new());
        let (tables, problems) = Tables::read(&empty);
        assert_eq!(problems.len(), 7);
        assert!(problems[0].contains(known::STANDARD_DAMAGE));
        assert!(problems[2].contains(known::SHIELD_TABLE));
        assert!(problems[3].contains(known::RATING_TABLE));
        assert!(problems[4].contains(known::DERIVED_MAPPING));
        assert!(problems[5].contains(known::DERIVED_MODIFIERS));
        assert!(problems[6].contains(known::STAT_DATA));
        assert!(tables.keys().is_empty());
        assert!(tables.shield.tiers.is_empty());
        assert!(tables.rating.steps.is_empty());
        assert!(tables.derived.links.is_empty());
        assert!(tables.names.by_id.is_empty());
    }

    #[test]
    fn the_key_setting_reads_and_refuses_typos() {
        let keys =
            Keys::parse("# a comment\nplayer 4\nboss 9\n\nweak 2   # beside a comment\n").unwrap();
        assert_eq!(keys.key(Attacker::Player), 4);
        assert_eq!(keys.key(Attacker::Rank(NpcRank::Boss)), 9);
        assert_eq!(keys.key(Attacker::Rank(NpcRank::Weak)), 2);
        assert_eq!(
            keys.key(Attacker::Rank(NpcRank::Elite)),
            Keys::default().key(Attacker::Rank(NpcRank::Elite)),
            "an attacker left out keeps its default"
        );
        assert!(Keys::parse("player").is_err());
        assert!(Keys::parse("player two").is_err());
        assert!(Keys::parse("wizzard 3").is_err());
        // Every rank is a distinct key in the default order.
        let default = Keys::default();
        let ranks: Vec<i64> = [
            NpcRank::Weak,
            NpcRank::Standard,
            NpcRank::Strong,
            NpcRank::Elite,
            NpcRank::Champion,
            NpcRank::Boss,
        ]
        .into_iter()
        .map(|rank| default.key(Attacker::Rank(rank)))
        .collect();
        assert_eq!(ranks, vec![2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn an_abilitys_number_comes_from_its_levels_row() {
        let (tables, _) = Tables::read(&fixture());
        let mut ranks = Keys::default().ranks;
        ranks[NpcRank::Strong as usize] = 3;
        let keys = Keys {
            ranks,
            ..Keys::default()
        };
        // Trainable at level 2, so level 2's amount: 100 x 2.
        let a = ability("abl.fixture.hit/2/1", known::ACTION_DAMAGE);
        let w = damage(&a, &tables, &keys, Attacker::Rank(NpcRank::Strong), 50, 0.0).unwrap();
        assert_eq!(w.level, 2);
        assert_eq!(w.key, 3);
        assert_eq!(w.standard_health, 200);
        assert_eq!(w.min, 2_000, "0.1 of 200, in hundredths");
        assert_eq!(w.max, 4_000, "0.2 of 200");
        assert_eq!(w.per_tick(2), (1_000, 2_000));
        // With bonus damage, the coefficient multiplies it in.
        let with_bonus = damage(
            &a,
            &tables,
            &keys,
            Attacker::Rank(NpcRank::Strong),
            50,
            100.0,
        )
        .unwrap();
        assert_eq!(with_bonus.min, 12_000, "100 x 1.0 + 0.1 of 200");
        // No suffix: the attacker's own level, as a skill-tree ability.
        let untrained = ability("abl.fixture.skill", known::ACTION_DAMAGE);
        let w = damage(
            &untrained,
            &tables,
            &keys,
            Attacker::Rank(NpcRank::Strong),
            4,
            0.0,
        )
        .unwrap();
        assert_eq!(w.level, 4);
        assert_eq!(w.standard_health, 400);
    }

    #[test]
    fn a_missing_action_or_a_missing_row_is_an_error() {
        let (tables, _) = Tables::read(&fixture());
        let keys = Keys::default();
        let nothing = ability("abl.fixture.plain/2/1", 5);
        assert!(damage(&nothing, &tables, &keys, Attacker::Player, 50, 0.0).is_err());
        assert!(healing(&nothing, &tables, &keys, Attacker::Player, 50, 0.0).is_err());
        // A key the table lacks says so rather than reading key 0.
        let a = ability("abl.fixture.hit/2/1", known::ACTION_DAMAGE);
        let keys = Keys {
            player: 11,
            ..Keys::default()
        };
        let error = damage(&a, &tables, &keys, Attacker::Player, 50, 0.0).unwrap_err();
        assert!(error.contains("key 11"), "{error}");
    }

    // The fields an ability's record holds its numbers in
    // (`fmt_swtor::gom::known`, checked on real abilities).
    const COOLDOWN: u64 = 0x4000_0000_3d2e_41ff;
    const FORCE_COST: u64 = 0x4000_0000_3d2e_421c;
    const RANGE: u64 = 0x4000_0000_3d2e_4220;
    /// An action type that heals, named only by this test: the reader claims
    /// none until `tor ability --actions` finds the real one.
    const HEALS: i64 = 92;

    fn record(name: &str, kind: i64, numbers: &[(u64, Value)]) -> Ability {
        let mut fields = vec![Field {
            id: known::EFFECTS,
            kind: 0,
            value: action(kind, 1.0, 0.1, 0.2),
        }];
        fields.extend(numbers.iter().map(|(id, value)| Field {
            id: *id,
            kind: 0,
            value: value.clone(),
        }));
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields,
        };
        let kinds = known::ActionKinds {
            damage: &[known::ACTION_DAMAGE],
            heal: &[HEALS],
        };
        Ability::from_record_with(name, &fields, &kinds)
    }

    fn keyed() -> Keys {
        Keys {
            player: 3,
            ..Keys::default()
        }
    }

    fn player() -> Caster {
        Caster {
            off_hand: None,
            attacker: Attacker::Player,
            level: 50,
            bonus_damage: 0.0,
            weapon: None,
        }
    }

    #[test]
    fn a_record_becomes_the_sims_ability() {
        let (tables, _) = Tables::read(&fixture());
        let a = record(
            "abl.fixture.hit/2/1",
            known::ACTION_DAMAGE,
            &[
                (COOLDOWN, Value::Float(15.0)),
                (FORCE_COST, Value::Float(20.0)),
                (RANGE, Value::Float(3.0)),
            ],
        );
        let def = definition(&a, &tables, &keyed(), player(), Shape::default()).unwrap();
        assert_eq!(def.id, a.id);
        assert_eq!(def.cooldown, 15_000);
        assert_eq!(def.cost, 2_000, "20 Force in hundredths");
        assert_eq!(def.range, 3_000, "3 units of 10 m is 30 m");
        assert!(def.on_gcd);
        assert_eq!(def.activation, None);
        assert!(!def.interruptible);
        // Level 2's row for key 3 is 200: 0.1..0.2 of it, the middle kept.
        assert_eq!(def.damage, 3_000);
        assert!(def.heal.is_none());
    }

    #[test]
    fn a_heal_keeps_the_records_share_and_the_tables_standard_health() {
        let (tables, _) = Tables::read(&fixture());
        let a = record("abl.fixture.mend/2/1", HEALS, &[]);
        let def = definition(&a, &tables, &keyed(), player(), Shape::default()).unwrap();
        assert_eq!(def.damage, 0);
        let heal = def.heal.expect("a heal");
        assert_eq!(heal.coefficient, 1.0);
        assert_eq!(heal.standard_health, 300.0, "level 2 for key 3: 150 x 2");
        assert_eq!(heal.share, (0.1, 0.2));
    }

    #[test]
    fn the_caster_sets_the_gcd_the_cast_and_whether_it_interrupts() {
        let (tables, _) = Tables::read(&fixture());
        let a = record("abl.fixture.cast/2/1", known::ACTION_DAMAGE, &[]);
        let shape = Shape {
            activation: Some(Activation::Cast { ms: 2_000 }),
            interruptible: true,
            ..Shape::default()
        };
        let def = definition(&a, &tables, &keyed(), player(), shape).unwrap();
        assert_eq!(def.activation, Some(Activation::Cast { ms: 2_000 }));
        assert!(def.interruptible);

        let instant = Shape {
            interruptible: true,
            ..Shape::default()
        };
        let def = definition(&a, &tables, &keyed(), player(), instant).unwrap();
        assert!(!def.interruptible, "an instant is never interrupted");

        let off = Shape {
            on_gcd: false,
            ..Shape::default()
        };
        let def = definition(&a, &tables, &keyed(), player(), off).unwrap();
        assert!(!def.on_gcd);
    }

    #[test]
    fn the_casters_bonus_damage_is_in_the_definition() {
        let (tables, _) = Tables::read(&fixture());
        let a = record("abl.fixture.hit/2/1", known::ACTION_DAMAGE, &[]);
        let caster = Caster {
            off_hand: None,
            bonus_damage: 100.0,
            ..player()
        };
        let def = definition(&a, &tables, &keyed(), caster, Shape::default()).unwrap();
        // (100 x 1.0 + 0.1 x 200) .. (100 x 1.0 + 0.2 x 200), middled.
        assert_eq!(def.damage, 13_000);
    }

    #[test]
    fn a_missing_row_is_named_when_building_the_definition() {
        let (tables, _) = Tables::read(&fixture());
        // The fixture holds keys 3 and 7, so a player read from key 10
        // finds no row.
        let missing = Keys {
            player: 10,
            ..Keys::default()
        };
        let a = record("abl.fixture.hit/2/1", known::ACTION_DAMAGE, &[]);
        let error = definition(&a, &tables, &missing, player(), Shape::default()).unwrap_err();
        assert!(error.contains("key 10"), "{error}");

        let mend = record("abl.fixture.mend/2/1", HEALS, &[]);
        let error = definition(&mend, &tables, &missing, player(), Shape::default()).unwrap_err();
        assert!(error.contains(known::STANDARD_HEALING), "{error}");
    }

    #[test]
    fn a_record_with_no_damage_or_heal_still_builds() {
        let (tables, _) = Tables::read(&fixture());
        let a = record("abl.fixture.buff/2/1", 5, &[(RANGE, Value::Float(0.0))]);
        let def = definition(&a, &tables, &keyed(), player(), Shape::default()).unwrap();
        assert_eq!((def.damage, def.heal), (0, None));
        assert_eq!(def.range, 0);
    }

    #[test]
    fn persistent_ground_populates_duration_and_interval() {
        let (tables, _) = Tables::read(&fixture());
        let mut a = record(
            "abl.fixture.puddle/2/1",
            known::ACTION_DAMAGE,
            &[(RANGE, Value::Float(3.0))],
        );
        a.numbers.target_rule = Some(21);
        a.meta.duration_ms = Some(6_000);
        a.meta.tick_interval_ms = Some(1_000);
        a.meta.areas.push(known::AreaShape::Sphere {
            radius_metres: 5.0,
            max_targets: 8,
        });
        let def = definition(&a, &tables, &keyed(), player(), Shape::default()).unwrap();
        assert_eq!(def.target_rule, sim::TargetRule::PersistentGround);
        assert_eq!(
            def.aoe,
            sim::AoE::GroundCircle {
                radius_cm: 500,
                max_targets: 8
            }
        );
        assert_eq!(def.ground_duration_ms, 6_000);
        assert_eq!(def.ground_interval_ms, 1_000);
    }

    #[test]
    fn definition_propagates_interruptible_from_shape_and_ability_record() {
        let (tables, _) = Tables::read(&fixture());
        let a = record(
            "abl.fixture.cast/2/1",
            known::ACTION_DAMAGE,
            &[(RANGE, Value::Float(10.0))],
        );

        let interruptible = definition(
            &a,
            &tables,
            &keyed(),
            player(),
            Shape {
                on_gcd: true,
                activation: Some(Activation::Cast { ms: 2_000 }),
                interruptible: true,
            },
        )
        .unwrap();
        assert!(interruptible.interruptible);

        let uninterruptible = definition(
            &a,
            &tables,
            &keyed(),
            player(),
            Shape {
                on_gcd: true,
                activation: Some(Activation::Cast { ms: 2_000 }),
                interruptible: false,
            },
        )
        .unwrap();
        assert!(!uninterruptible.interruptible);
    }
}
