//! Estimated credits, junk and gear drops for defeated foes.
//!
//! SWTOR decides ordinary drops on its servers: an npc record names loot
//! packages (`npcLootPackages`) whose tables the install does not hold. What
//! the install does hold is the items those tables draw from, named by what
//! they are:
//!
//! - grey junk (vendor trash) by the kind of body it comes off, one per
//!   level step: `itm.loot.global.junk.<category>.level_NNN` (`beastclaws`,
//!   `droidassassin`, `npctribal`, `weaponblaster`, ...);
//! - random gear by slot, armour weight, quality and level:
//!   `itm.eq.random.<slot>.<light|medium|heavy>.<quality>.level_NNN[_force]`
//!   for armour, `itm.eq.random.<weapon>.<quality>.level_NNN` for weapons
//!   and off-hands, `itm.eq.random.<mdps1|cdps1>.<lightsaber|polesaber>.
//!   <quality>.level_NN[_light|_dark]` for sabers. Quality is `standard`
//!   (white, 2), `premium` (green, 3) or `prototype` (blue, 4); a `_force`
//!   item is its slot's Force-user version.
//!
//! This module builds an estimate on them, the way a SWTOR developer
//! described the random loot: four tables by rarity (grey junk, white,
//! green, blue), items tagged with what may drop them (blue only from elites
//! and up, as the "boss-only" tag), a table picked, the level adjusted to
//! the foe's, then the valid items weighted. Every number is a tunable
//! constant below, logged in `docs/decisions.md` (LOOT-2).

use std::collections::HashMap;
use std::path::Path;

use swtor_world::arsenal::rank_of_toughness;
use swtor_world::item_catalog::{ItemCatalog, ItemCategory};

/// The item quality values `as.HSLEnums.Enums` names (`ITM_QUALITY_*`).
pub(crate) const QUALITY_CHEAP: u32 = 1;

const LOOT_TABLES_PATH: &str = "data/combat/loot_tables.txt";
const BOSS_LOOT_PATH: &str = "data/combat/boss_loot.txt";

/// Data-driven loot probabilities and weights loaded from `data/combat/loot_tables.txt`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LootConfig {
    pub(crate) credit_share: f64,
    pub(crate) credits_per_level: f64,
    pub(crate) credit_spread: f64,
    pub(crate) credit_rank: [f64; 6],
    pub(crate) credit_chance: f64,
    pub(crate) beast_credit_chance: f64,
    pub(crate) beast_credit_factor: f64,
    pub(crate) junk_chance: [f64; 3],
    pub(crate) gear_chance: [f64; 6],
    pub(crate) gear_rolls: [u32; 6],
    pub(crate) rarity_weights: [[u32; 3]; 6],
    pub(crate) class_gear_share: f64,
    pub(crate) smart_loot_bias: f64,
    pub(crate) area_loot_radius_m: f32,
}

impl Default for LootConfig {
    fn default() -> Self {
        Self {
            credit_share: 0.03,
            credits_per_level: 1.5,
            credit_spread: 0.25,
            credit_rank: [0.5, 1.0, 2.0, 4.0, 8.0, 16.0],
            credit_chance: 0.85,
            beast_credit_chance: 0.1,
            beast_credit_factor: 0.5,
            junk_chance: [0.3, 0.35, 0.6],
            gear_chance: [0.02, 0.06, 0.12, 0.35, 1.0, 1.0],
            gear_rolls: [1, 1, 1, 1, 1, 2],
            rarity_weights: [
                [85, 15, 0],
                [75, 25, 0],
                [60, 40, 0],
                [25, 55, 20],
                [0, 60, 40],
                [0, 30, 70],
            ],
            class_gear_share: 0.5,
            smart_loot_bias: 0.8,
            area_loot_radius_m: 20.0,
        }
    }
}

impl LootConfig {
    pub(crate) fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(Path::new(LOOT_TABLES_PATH)) else {
            return Self::default();
        };
        Self::from_str(&text)
    }

    pub(crate) fn from_str(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let vals: Vec<&str> = parts.collect();
            match key {
                "credit_share" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.credit_share = v;
                    }
                }
                "credits_per_level" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.credits_per_level = v;
                    }
                }
                "credit_spread" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.credit_spread = v;
                    }
                }
                "credit_rank" if vals.len() == 6 => {
                    if let Some(arr) = parse_f64_arr::<6>(&vals) {
                        cfg.credit_rank = arr;
                    }
                }
                "credit_chance" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.credit_chance = v;
                    }
                }
                "beast_credit_chance" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.beast_credit_chance = v;
                    }
                }
                "beast_credit_factor" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.beast_credit_factor = v;
                    }
                }
                "junk_chance" if vals.len() == 3 => {
                    if let Some(arr) = parse_f64_arr::<3>(&vals) {
                        cfg.junk_chance = arr;
                    }
                }
                "gear_chance" if vals.len() == 6 => {
                    if let Some(arr) = parse_f64_arr::<6>(&vals) {
                        cfg.gear_chance = arr;
                    }
                }
                "gear_rolls" if vals.len() == 6 => {
                    if let Some(arr) = parse_u32_arr::<6>(&vals) {
                        cfg.gear_rolls = arr;
                    }
                }
                "rarity_weights_weak" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[0] = arr;
                    }
                }
                "rarity_weights_standard" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[1] = arr;
                    }
                }
                "rarity_weights_strong" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[2] = arr;
                    }
                }
                "rarity_weights_elite" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[3] = arr;
                    }
                }
                "rarity_weights_champion" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[4] = arr;
                    }
                }
                "rarity_weights_boss" if vals.len() == 3 => {
                    if let Some(arr) = parse_u32_arr::<3>(&vals) {
                        cfg.rarity_weights[5] = arr;
                    }
                }
                "class_gear_share" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.class_gear_share = v;
                    }
                }
                "smart_loot_bias" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.smart_loot_bias = v;
                    }
                }
                "area_loot_radius_m" => {
                    if let Some(v) = vals.first().and_then(|s| s.parse().ok()) {
                        cfg.area_loot_radius_m = v;
                    }
                }
                _ => {}
            }
        }
        cfg
    }
}

fn parse_f64_arr<const N: usize>(vals: &[&str]) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for (i, s) in vals.iter().enumerate() {
        out[i] = s.parse().ok()?;
    }
    Some(out)
}

fn parse_u32_arr<const N: usize>(vals: &[&str]) -> Option<[u32; N]> {
    let mut out = [0; N];
    for (i, s) in vals.iter().enumerate() {
        out[i] = s.parse().ok()?;
    }
    Some(out)
}

/// Curated Champion/Boss drop override from `data/combat/boss_loot.txt`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BossOverride {
    pub(crate) npc_pattern: String,
    pub(crate) chance: f64,
    pub(crate) item_fqn: String,
}

/// Zone or flashpoint boss pool rule mapping an NPC prefix to an `itm.*` prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZonePoolRule {
    pub(crate) npc_prefix: String,
    pub(crate) item_prefix: String,
}

/// Curated Champion/Boss overrides and zone/flashpoint pools loaded from `data/combat/boss_loot.txt`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BossLootTable {
    pub(crate) zone_pools: Vec<ZonePoolRule>,
    pub(crate) overrides: Vec<BossOverride>,
}

impl BossLootTable {
    pub(crate) fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(Path::new(BOSS_LOOT_PATH)) else {
            return Self::default();
        };
        Self::from_str(&text)
    }

    pub(crate) fn from_str(text: &str) -> Self {
        let mut out = Self::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            match parts.as_slice() {
                ["zone_pool", npc_prefix, item_prefix] => {
                    out.zone_pools.push(ZonePoolRule {
                        npc_prefix: (*npc_prefix).to_string(),
                        item_prefix: (*item_prefix).to_string(),
                    });
                }
                ["boss", npc_pattern, chance, item_fqn] => {
                    if let Ok(chance) = chance.parse::<f64>() {
                        out.overrides.push(BossOverride {
                            npc_pattern: (*npc_pattern).to_string(),
                            chance: chance.clamp(0.0, 1.0),
                            item_fqn: (*item_fqn).to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// A small seeded generator (SplitMix64): drops are rolled once per death.
#[derive(Debug, Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

/// What a foe's body is, as its record's blueprint names it
/// (`npc.blueprints.<humanoid|droid|creature>.…`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FoeKind {
    Humanoid,
    Droid,
    Beast,
}

impl FoeKind {
    /// From the record's blueprint (`0x4000_000f_3bba_9abc`) and, without
    /// one, its class package (`class.npc.<kind>.…`). Neither: humanoid.
    pub(crate) fn of(blueprint: &str, class_package: &str) -> Self {
        let kind = |name: &str| {
            if name.contains(".creature.") {
                Some(FoeKind::Beast)
            } else if name.contains(".droid.") {
                Some(FoeKind::Droid)
            } else if name.contains(".humanoid.") {
                Some(FoeKind::Humanoid)
            } else {
                None
            }
        };
        kind(blueprint)
            .or_else(|| kind(class_package))
            .unwrap_or(FoeKind::Humanoid)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The junk category (`itm.loot.global.junk.<category>`) a foe's body
/// drops, from its blueprint's family (`npc.blueprints.<kind>.<family>`).
/// The install ties no family to a category; this is a reading of the
/// names (estimate).
pub(crate) fn junk_category(kind: FoeKind, blueprint: &str) -> &'static str {
    let family = blueprint
        .strip_prefix("npc.blueprints.")
        .and_then(|rest| rest.split('.').nth(1))
        .unwrap_or("");
    match kind {
        FoeKind::Beast => match family {
            "cat" => "beastclaws",
            "dog" | "ortolan" => "beastfurlight",
            "wampa" | "tauntaun" | "bantha" => "beastfurheavy",
            "rakghoul" => "beastdiseased",
            "wraid" | "lizard" | "dewback" => "beastscaled",
            "dragonbat" | "mynock" | "manta" => "beastleathery",
            "terentatek" => "beastspikes",
            "rancor" => "beasttusks",
            "acklay" => "beastarmored",
            "colicoid" => "beastinsectoid",
            "klorslug" => "beastlarva",
            "gree" | "hutt" => "beastamphibian",
            "bull" => "beasthorned",
            "tentacle" => "beasttoxic",
            _ => "beast",
        },
        FoeKind::Droid => match family {
            "assassin_droid" => "droidassassin",
            "astromech_droid" | "gonkdroid" => "droidastromech",
            "probe_droid" => "droidfloater",
            "protocol_droid" => "droidprotocol",
            "atst" | "dino" | "scorpio" | "acklay_droid" | "colicoid_droid" => "droidwalker",
            _ => "droid",
        },
        FoeKind::Humanoid => match family {
            "flesh_raider" | "gormak" | "talz" | "wookiee" | "jawa" | "gendai" | "rakata"
            | "geonosian" | "voss" | "gamorrean" | "chevin" | "drall" | "ugnaught" => "npctribal",
            "force" => "weaponforce",
            "ranged" | "short_range" => "weaponblaster",
            "melee" => "weaponmelee",
            _ => "npchumanoid",
        },
    }
}

/// A gear table's rarity: SWTOR's white, green and blue random-loot tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rarity {
    Standard,
    Premium,
    Prototype,
}

impl Rarity {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "standard" => Rarity::Standard,
            "premium" => Rarity::Premium,
            "prototype" => Rarity::Prototype,
            _ => return None,
        })
    }

    /// The item quality the HUD colours it by (`ITM_QUALITY_*`).
    #[cfg(test)]
    pub(crate) fn quality(self) -> u32 {
        self as u32 + 2
    }
}

/// Armour weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Weight {
    Light,
    Medium,
    Heavy,
}

/// What a piece of gear is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GearKind {
    /// An armour piece: its slot name (`chest`, `feet`, ...) and weight.
    Armour(String, Weight),
    /// A weapon or off-hand by its name (`blaster`, `rifle`, `lightsaber`,
    /// `focus`, `generator`, ...).
    Weapon(String),
}

/// One item of a random gear table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GearEntry {
    pub(crate) record: String,
    pub(crate) level: u32,
    pub(crate) rarity: Rarity,
    pub(crate) kind: GearKind,
    /// The Force-user version of its slot (`_force`).
    pub(crate) force: bool,
    /// Light- or dark-side saber (`_light` / `_dark`); `None` for either.
    pub(crate) side: Option<bool>,
    /// A plain item that has a `_force` sibling: for tech users only.
    pub(crate) tech: bool,
}

/// One piece of grey junk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JunkEntry {
    pub(crate) record: String,
    pub(crate) category: String,
    pub(crate) level: u32,
}

const ARMOUR_SLOTS: &[&str] = &["chest", "feet", "hands", "head", "legs", "waist", "wrists"];
const WEAPONS: &[&str] = &[
    "blaster",
    "cannon",
    "rifle",
    "rifle_sniper",
    "shotgun",
    "vibroblade",
    "vibroknife",
    "electrostaff",
    "focus",
    "generator",
    "shield",
];

fn level_of(part: &str) -> Option<(u32, &str)> {
    let rest = part.strip_prefix("level_")?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    Some((rest[..digits].parse().ok()?, &rest[digits..]))
}

/// Reads one `itm.eq.random.…` name. `_bol` and other variants are left out.
fn gear_entry(name: &str) -> Option<GearEntry> {
    let parts: Vec<&str> = name.strip_prefix("itm.eq.random.")?.split('.').collect();
    let (kind, rarity, level_part) = match parts.as_slice() {
        [slot, weight, quality, level] if ARMOUR_SLOTS.contains(slot) => {
            let weight = match *weight {
                "light" => Weight::Light,
                "medium" => Weight::Medium,
                "heavy" => Weight::Heavy,
                _ => return None,
            };
            (
                GearKind::Armour(slot.to_string(), weight),
                Rarity::from_name(quality)?,
                *level,
            )
        }
        [weapon, quality, level] if WEAPONS.contains(weapon) => (
            GearKind::Weapon(weapon.to_string()),
            Rarity::from_name(quality)?,
            *level,
        ),
        [
            "mdps1" | "cdps1",
            saber @ ("lightsaber" | "polesaber"),
            quality,
            level,
        ] => (
            GearKind::Weapon(saber.to_string()),
            Rarity::from_name(quality)?,
            *level,
        ),
        _ => return None,
    };
    let (level, suffix) = level_of(level_part)?;
    let (force, side) = match suffix {
        "" => (false, None),
        "_force" => (true, None),
        "_light" => (false, Some(true)),
        "_dark" => (false, Some(false)),
        _ => return None,
    };
    Some(GearEntry {
        record: name.to_string(),
        level,
        rarity,
        kind,
        force,
        side,
        tech: false,
    })
}

/// Reads one `itm.loot.global.junk.…` name (`_bol` variants left out).
fn junk_entry(name: &str) -> Option<JunkEntry> {
    let rest = name.strip_prefix("itm.loot.global.junk.")?;
    let (category, level_part) = rest.split_once('.')?;
    let (level, suffix) = level_of(level_part)?;
    suffix.is_empty().then(|| JunkEntry {
        record: name.to_string(),
        category: category.to_string(),
        level,
    })
}

/// What the player's class and active discipline wear and wield, for
/// class/smart-loot gear weighting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlayerGear {
    pub(crate) weight: Weight,
    pub(crate) weapons: &'static [&'static str],
    pub(crate) force: bool,
    /// Republic (light-side sabers) or Empire (dark).
    pub(crate) light: bool,
    /// Active discipline name when Personal / Discipline Smart-Loot is enabled.
    pub(crate) discipline: Option<String>,
    /// Whether Personal / Discipline Smart-Loot bias is active.
    pub(crate) smart_loot: bool,
}

impl PlayerGear {
    /// By the origin class (`OPENHERO_CLASS`): each class's starting armour
    /// weight and weapons (SWTOR's class pages).
    pub(crate) fn of_class(class: &str) -> Self {
        Self::of_class_and_discipline(class, None, false)
    }

    /// By origin class and optional active discipline with Personal Smart-Loot toggle.
    pub(crate) fn of_class_and_discipline(
        class: &str,
        discipline: Option<&str>,
        smart_loot: bool,
    ) -> Self {
        let (weight, default_weapons, force, light): (Weight, &'static [&'static str], bool, bool) =
            match class {
                "jedi_knight" => (Weight::Medium, &["lightsaber"], true, true),
                "sith_warrior" => (Weight::Medium, &["lightsaber"], true, false),
                "jedi_consular" | "jedi_wizard" => (
                    Weight::Light,
                    &["lightsaber", "polesaber", "focus"],
                    true,
                    true,
                ),
                "sith_inquisitor" | "sith_sorcerer" => (
                    Weight::Light,
                    &["lightsaber", "polesaber", "focus"],
                    true,
                    false,
                ),
                "trooper" => (
                    Weight::Heavy,
                    &["rifle", "cannon", "generator"],
                    false,
                    true,
                ),
                "bounty_hunter" => (Weight::Medium, &["blaster", "generator"], false, false),
                "smuggler" => (Weight::Medium, &["blaster", "shotgun"], false, true),
                _ => (
                    Weight::Medium,
                    &["rifle", "rifle_sniper", "vibroknife"],
                    false,
                    false,
                ),
            };
        let weapons = discipline
            .and_then(discipline_weapons)
            .unwrap_or(default_weapons);
        Self {
            weight,
            weapons,
            force,
            light,
            discipline: discipline.map(str::to_string),
            smart_loot,
        }
    }

    fn fits(&self, e: &GearEntry) -> bool {
        let kind = match &e.kind {
            GearKind::Armour(_, w) => *w == self.weight,
            GearKind::Weapon(w) => self.weapons.contains(&w.as_str()),
        };
        kind && (if self.force { !e.tech } else { !e.force })
            && e.side.is_none_or(|light| light == self.light)
    }
}

fn discipline_weapons(discipline: &str) -> Option<&'static [&'static str]> {
    match discipline.to_ascii_lowercase().as_str() {
        "infiltration" | "serenity" | "kinetic_combat" | "deception" | "hatred" | "darkness" => {
            Some(&["polesaber", "focus", "shield"])
        }
        "telekinetics" | "balance" | "seer" | "lightning" | "madness" | "corruption" => {
            Some(&["lightsaber", "focus"])
        }
        "defense" | "immortal" => Some(&["lightsaber", "shield"]),
        "vigilance" | "focus" | "watchman" | "combat" | "concentration" | "vengeance" | "rage"
        | "annihilation" | "carnage" | "fury" => Some(&["lightsaber"]),
        "gunnery" | "assault_specialist" | "combat_medic" => Some(&["cannon", "generator"]),
        "plasmatech" | "tactics" | "shield_specialist" => Some(&["rifle", "shield", "generator"]),
        "marksmanship" | "engineering" | "virulence" => Some(&["rifle_sniper", "vibroknife"]),
        "concealment" | "lethality" | "medicine" => Some(&["rifle", "vibroknife"]),
        "scrapper" | "ruffian" | "sawbones" => Some(&["blaster", "shotgun"]),
        "sharpshooter" | "saboteur" | "dirty_fighting" => Some(&["blaster"]),
        "arsenal" | "innovative_ordnance" | "bodyguard" | "pyrotech" | "advanced_prototype"
        | "shield_tech" => Some(&["blaster", "generator", "shield"]),
        _ => None,
    }
}

/// The foe a body belongs to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Foe {
    pub(crate) level: u32,
    /// The record's toughness (rank), as `rank_of_toughness` reads it.
    pub(crate) toughness: i64,
    pub(crate) kind: FoeKind,
    pub(crate) junk: &'static str,
}

impl Foe {
    fn rank(&self) -> usize {
        (rank_of_toughness(Some(self.toughness)) as usize).min(5)
    }
}

/// What a body holds once rolled.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Rolled {
    pub(crate) credits: u32,
    /// Item records (`itm.*`), gear first.
    pub(crate) items: Vec<String>,
}

/// The random tables, read once from the catalog's item names.
#[derive(Debug, Clone, Default)]
pub(crate) struct LootTables {
    pub(crate) gear: Vec<GearEntry>,
    pub(crate) junk: Vec<JunkEntry>,
    pub(crate) config: LootConfig,
    pub(crate) boss_loot: BossLootTable,
    pub(crate) zone_pools: HashMap<String, Vec<String>>,
}

/// The entries at the level nearest `level` from below (or the lowest there
/// is): SWTOR's "level adjusted" step. Gear is made every other level.
fn at_level<'a, T>(entries: Vec<&'a T>, level: u32, of: impl Fn(&T) -> u32) -> Vec<&'a T> {
    let below = entries.iter().map(|e| of(e)).filter(|l| *l <= level).max();
    let pick = below.or_else(|| entries.iter().map(|e| of(e)).min());
    entries
        .into_iter()
        .filter(|e| Some(of(e)) == pick)
        .collect()
}

impl LootTables {
    pub(crate) fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut out = Self::default();
        for name in names {
            if let Some(g) = gear_entry(name) {
                out.gear.push(g);
            } else if let Some(j) = junk_entry(name) {
                out.junk.push(j);
            }
        }
        let with_force: std::collections::HashSet<String> = out
            .gear
            .iter()
            .filter(|g| g.force)
            .map(|g| g.record.trim_end_matches("_force").to_string())
            .collect();
        for g in &mut out.gear {
            g.tech = !g.force && with_force.contains(&g.record);
        }
        out
    }

    /// Builds `LootTables` from a shared [`ItemCatalog`], `LootConfig`, and `BossLootTable`.
    pub(crate) fn from_item_catalog(
        catalog: &ItemCatalog,
        config: LootConfig,
        boss_loot: BossLootTable,
    ) -> Self {
        let mut out = Self::from_names(
            catalog
                .entries
                .iter()
                .filter(|e| e.world_drop_eligible)
                .map(|e| e.fqn.as_str()),
        );
        out.config = config;
        for rule in &boss_loot.zone_pools {
            let mut pool: Vec<String> = catalog
                .entries_with_prefix(&rule.item_prefix)
                .filter(|e| {
                    matches!(
                        e.category,
                        Some(
                            ItemCategory::Armor
                                | ItemCategory::Weapon
                                | ItemCategory::ModEnhancement
                        )
                    )
                })
                .map(|e| e.fqn.clone())
                .collect();
            pool.sort();
            pool.dedup();
            if !pool.is_empty() {
                out.zone_pools.insert(rule.npc_prefix.clone(), pool);
            }
        }
        out.boss_loot = boss_loot;
        out
    }

    /// One piece of junk of the foe's category at its level (its kind's
    /// plain category when the install has none of that name).
    fn junk_for(&self, foe: &Foe, rng: &mut Rng) -> Option<String> {
        let fallback = match foe.kind {
            FoeKind::Humanoid => "npchumanoid",
            FoeKind::Droid => "droid",
            FoeKind::Beast => "beast",
        };
        let of = |category: &str| -> Vec<&JunkEntry> {
            self.junk
                .iter()
                .filter(|j| j.category == category)
                .collect()
        };
        let mut pool = of(foe.junk);
        if pool.is_empty() {
            pool = of(fallback);
        }
        let pool = at_level(pool, foe.level, |j| j.level);
        (!pool.is_empty()).then(|| pool[rng.below(pool.len())].record.clone())
    }

    /// One piece of gear: a rarity table by the foe's rank, the level
    /// adjusted to the foe's, then an even pick among the valid items.
    fn gear_for(&self, foe: &Foe, player: &PlayerGear, rng: &mut Rng) -> Option<String> {
        let weights = self.config.rarity_weights[foe.rank()];
        let total: u32 = weights.iter().sum();
        let mut roll = (rng.unit() * f64::from(total)) as u32;
        let mut rarity = Rarity::Standard;
        for (i, w) in weights.iter().enumerate() {
            if roll < *w {
                rarity = [Rarity::Standard, Rarity::Premium, Rarity::Prototype][i];
                break;
            }
            roll -= w;
        }
        let bias = if player.smart_loot {
            self.config.smart_loot_bias
        } else {
            self.config.class_gear_share
        };
        let for_class = rng.chance(bias);
        // Down to a lower table when one has nothing valid at this level.
        for r in [Rarity::Prototype, Rarity::Premium, Rarity::Standard] {
            if r > rarity {
                continue;
            }
            let pool: Vec<&GearEntry> = self
                .gear
                .iter()
                .filter(|g| g.rarity == r && (!for_class || player.fits(g)))
                .collect();
            let pool = at_level(pool, foe.level, |g| g.level);
            if !pool.is_empty() {
                return Some(pool[rng.below(pool.len())].record.clone());
            }
        }
        None
    }

    /// What a foe's body holds. `mission_credits` is a normal mission's
    /// credits at the foe's level (0 without the table); `always` makes
    /// every chance come up (tests).
    pub(crate) fn roll(
        &self,
        foe: &Foe,
        player: &PlayerGear,
        mission_credits: f64,
        always: bool,
        rng: &mut Rng,
    ) -> Rolled {
        self.roll_for_npc(None, foe, player, mission_credits, always, rng)
    }

    /// Rolls drops for a foe, checking curated `boss_loot.txt` overrides and
    /// zone/flashpoint boss pools on Champions and Bosses (`rank >= 4`).
    pub(crate) fn roll_for_npc(
        &self,
        npc_fqn: Option<&str>,
        foe: &Foe,
        player: &PlayerGear,
        mission_credits: f64,
        always: bool,
        rng: &mut Rng,
    ) -> Rolled {
        let rank = foe.rank();
        let mut out = Rolled::default();
        let beast = foe.kind == FoeKind::Beast;
        let (chance, factor) = if beast {
            (
                self.config.beast_credit_chance,
                self.config.beast_credit_factor,
            )
        } else {
            (self.config.credit_chance, 1.0)
        };
        if rng.chance(chance) || always {
            let base = if mission_credits > 0.0 {
                mission_credits * self.config.credit_share
            } else {
                f64::from(foe.level.max(1)) * self.config.credits_per_level
            };
            let spread = 1.0 + self.config.credit_spread * (2.0 * rng.unit() - 1.0);
            out.credits = (base * self.config.credit_rank[rank] * factor * spread)
                .round()
                .max(1.0) as u32;
        }
        if let Some(fqn) = npc_fqn {
            for ov in &self.boss_loot.overrides {
                if fqn.starts_with(&ov.npc_pattern) && (rng.chance(ov.chance) || always) {
                    out.items.push(ov.item_fqn.clone());
                }
            }
            if rank >= 4 {
                for (prefix, pool) in &self.zone_pools {
                    if fqn.starts_with(prefix) && !pool.is_empty() {
                        out.items.push(pool[rng.below(pool.len())].clone());
                        break;
                    }
                }
            }
        }
        if !beast && (rng.chance(self.config.gear_chance[rank]) || always) {
            for _ in 0..self.config.gear_rolls[rank] {
                if let Some(g) = self.gear_for(foe, player, rng) {
                    out.items.push(g);
                }
            }
        }
        if (rng.chance(self.config.junk_chance[foe.kind.index()]) || always)
            && let Some(j) = self.junk_for(foe, rng)
        {
            out.items.push(j);
        }
        out
    }

    /// The rarity of a gear record, `None` for junk or anything else.
    pub(crate) fn rarity_of(&self, record: &str) -> Option<Rarity> {
        self.gear
            .iter()
            .find(|g| g.record == record)
            .map(|g| g.rarity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> LootTables {
        let mut names = Vec::new();
        for level in [2, 4, 6, 8, 10, 12] {
            for slot in ARMOUR_SLOTS {
                for weight in ["light", "medium", "heavy"] {
                    for q in ["standard", "premium", "prototype"] {
                        names.push(format!(
                            "itm.eq.random.{slot}.{weight}.{q}.level_{level:03}"
                        ));
                        if weight != "light" && q != "standard" {
                            names.push(format!(
                                "itm.eq.random.{slot}.{weight}.{q}.level_{level:03}_force"
                            ));
                        }
                    }
                }
            }
            for q in ["standard", "premium", "prototype"] {
                names.push(format!("itm.eq.random.blaster.{q}.level_{level:03}"));
            }
            names.push(format!(
                "itm.eq.random.chest.heavy.standard.level_{level:03}_bol"
            ));
            for c in ["npctribal", "npchumanoid", "beastclaws", "beast", "droid"] {
                names.push(format!("itm.loot.global.junk.{c}.level_{level:03}"));
            }
        }
        names.push("itm.eq.random.mdps1.lightsaber.premium.level_10_light".into());
        names.push("itm.eq.random.mdps1.lightsaber.premium.level_10_dark".into());
        names.push("itm.eq.random.weapon.saber.low03.a01_v01".into());
        names.push("itm.loot.global.junk.droidprotocol.level_050_bol".into());
        LootTables::from_names(names.iter().map(String::as_str))
    }

    fn foe(level: u32, toughness: i64, kind: FoeKind) -> Foe {
        let blueprint = match kind {
            FoeKind::Beast => "npc.blueprints.creature.cat.manka_cat.standard",
            FoeKind::Droid => "npc.blueprints.droid.battle_droid.x",
            FoeKind::Humanoid => "npc.blueprints.humanoid.flesh_raider.x",
        };
        Foe {
            level,
            toughness,
            kind,
            junk: junk_category(kind, blueprint),
        }
    }

    fn knight() -> PlayerGear {
        PlayerGear::of_class("jedi_knight")
    }

    #[test]
    fn names_are_read_into_tables_and_variants_left_out() {
        let t = tables();
        assert!(t.gear.iter().all(|g| !g.record.ends_with("_bol")));
        assert!(t.junk.iter().all(|j| !j.record.ends_with("_bol")));
        assert!(!t.gear.iter().any(|g| g.record.contains(".weapon.")));
        let saber = t
            .gear
            .iter()
            .find(|g| g.record.ends_with("level_10_light"))
            .unwrap();
        assert_eq!(saber.kind, GearKind::Weapon("lightsaber".into()));
        assert_eq!((saber.level, saber.side), (10, Some(true)));
        let plain = t
            .gear
            .iter()
            .find(|g| g.record == "itm.eq.random.chest.heavy.premium.level_004")
            .unwrap();
        assert!(
            plain.tech,
            "a plain item with a _force sibling is for tech users"
        );
        let light = t
            .gear
            .iter()
            .find(|g| g.record == "itm.eq.random.chest.light.premium.level_004")
            .unwrap();
        assert!(!light.tech && !light.force);
        assert_eq!(Rarity::Premium.quality(), 3);
        assert_eq!(Rarity::Prototype.quality(), 4);
    }

    #[test]
    fn blueprints_tell_beasts_droids_and_humanoids_apart() {
        assert_eq!(
            FoeKind::of("npc.blueprints.creature.cat.manka_cat.standard", ""),
            FoeKind::Beast
        );
        assert_eq!(
            FoeKind::of(
                "npc.blueprints.droid.assassin_droid.ancient_vindicator.strong",
                ""
            ),
            FoeKind::Droid
        );
        assert_eq!(
            FoeKind::of("", "class.npc.droid.melee.ability.tank"),
            FoeKind::Droid
        );
        assert_eq!(FoeKind::of("", ""), FoeKind::Humanoid);
        assert_eq!(
            junk_category(
                FoeKind::Droid,
                "npc.blueprints.droid.assassin_droid.x.strong"
            ),
            "droidassassin"
        );
        assert_eq!(
            junk_category(
                FoeKind::Humanoid,
                "npc.blueprints.humanoid.flesh_raider.boss"
            ),
            "npctribal"
        );
        assert_eq!(
            junk_category(FoeKind::Beast, "npc.blueprints.creature.cat.manka"),
            "beastclaws"
        );
    }

    #[test]
    fn credits_stay_in_their_range_by_level_and_rank() {
        let t = tables();
        let mut rng = Rng::new(7);
        for (toughness, rank) in [(2, 0usize), (3, 1), (4, 2), (5, 3), (6, 4), (11, 5)] {
            for level in [1u32, 5, 10] {
                let mission = 100.0 + 40.0 * f64::from(level);
                let base = mission * t.config.credit_share * t.config.credit_rank[rank];
                let (lo, hi) = (
                    (base * (1.0 - t.config.credit_spread)).round().max(1.0) as u32,
                    (base * (1.0 + t.config.credit_spread)).round().max(1.0) as u32,
                );
                let mut seen = 0;
                for _ in 0..200 {
                    let r = t.roll(
                        &foe(level, toughness, FoeKind::Humanoid),
                        &knight(),
                        mission,
                        false,
                        &mut rng,
                    );
                    if r.credits > 0 {
                        seen += 1;
                        assert!(
                            (lo..=hi).contains(&r.credits),
                            "{} not in {lo}..={hi}",
                            r.credits
                        );
                    }
                }
                assert!(
                    seen > 140,
                    "humanoids nearly always drop credits ({seen}/200)"
                );
            }
        }
        // Without the mission table: by level.
        let r = (0..50)
            .map(|_| {
                t.roll(
                    &foe(4, 3, FoeKind::Humanoid),
                    &knight(),
                    0.0,
                    false,
                    &mut rng,
                )
                .credits
            })
            .max()
            .unwrap();
        assert!((5..=8).contains(&r), "{r}");
    }

    #[test]
    fn beasts_drop_no_gear_and_credits_rarely() {
        let t = tables();
        let mut rng = Rng::new(42);
        let (mut credits, mut junk) = (0, 0);
        for _ in 0..1000 {
            let r = t.roll(
                &foe(5, 6, FoeKind::Beast),
                &knight(),
                200.0,
                false,
                &mut rng,
            );
            assert!(
                r.items
                    .iter()
                    .all(|i| i.starts_with("itm.loot.global.junk.beastclaws."))
            );
            credits += usize::from(r.credits > 0);
            junk += r.items.len();
        }
        assert!(credits < 200, "beasts rarely drop credits ({credits}/1000)");
        assert!(
            junk > 450,
            "beasts often drop hides and claws ({junk}/1000)"
        );
    }

    #[test]
    fn rarity_weights_follow_rank_and_blue_is_elite_only() {
        let t = tables();
        let mut rng = Rng::new(3);
        let count = |toughness: i64, rng: &mut Rng| {
            let mut by = [0usize; 3];
            for _ in 0..2000 {
                let f = foe(6, toughness, FoeKind::Humanoid);
                if let Some(g) = t.gear_for(&f, &knight(), rng) {
                    by[t.rarity_of(&g).unwrap() as usize] += 1;
                }
            }
            by
        };
        let standard = count(3, &mut rng);
        assert_eq!(standard[2], 0, "no blue off a standard foe");
        assert!(standard[0] > standard[1] * 2, "{standard:?}");
        let elite = count(5, &mut rng);
        assert!(elite[2] > 200 && elite[1] > elite[0], "{elite:?}");
        let boss = count(11, &mut rng);
        assert_eq!(boss[0], 0);
        assert!(boss[2] > boss[1], "{boss:?}");
    }

    #[test]
    fn gear_is_level_adjusted_and_class_share_fits_the_class() {
        let t = tables();
        let mut rng = Rng::new(11);
        let knight = knight();
        let mut fitting = 0;
        for _ in 0..500 {
            let f = foe(5, 3, FoeKind::Humanoid);
            let g = t.gear_for(&f, &knight, &mut rng).unwrap();
            let e = t.gear.iter().find(|e| e.record == g).unwrap();
            assert_eq!(e.level, 4, "level 5 takes the level 4 items");
            fitting += usize::from(knight.fits(e));
        }
        assert!(
            fitting > 250,
            "at least the class share fits ({fitting}/500)"
        );
        // Below the lowest level: the lowest there is.
        let g = t
            .gear_for(&foe(1, 3, FoeKind::Humanoid), &knight, &mut rng)
            .unwrap();
        assert!(g.contains("level_002"), "{g}");
        // A knight's class pick: medium Force armour or a light saber.
        let saber = t
            .gear
            .iter()
            .find(|e| e.record.ends_with("level_10_dark"))
            .unwrap();
        assert!(!knight.fits(saber));
        let tech = t
            .gear
            .iter()
            .find(|e| e.record == "itm.eq.random.chest.medium.premium.level_004")
            .unwrap();
        assert!(!knight.fits(tech), "a knight takes the _force version");
    }

    #[test]
    fn not_every_kill_drops_gear_and_bosses_always_do() {
        let t = tables();
        let mut rng = Rng::new(5);
        let gear = |r: &Rolled| r.items.iter().filter(|i| i.starts_with("itm.eq.")).count();
        let standard: usize = (0..1000)
            .map(|_| {
                gear(&t.roll(
                    &foe(4, 3, FoeKind::Humanoid),
                    &knight(),
                    150.0,
                    false,
                    &mut rng,
                ))
            })
            .sum();
        assert!((20..=110).contains(&standard), "{standard}/1000");
        for _ in 0..50 {
            let r = t.roll(
                &foe(8, 11, FoeKind::Humanoid),
                &knight(),
                150.0,
                false,
                &mut rng,
            );
            assert_eq!(gear(&r), 2);
            let r = t.roll(
                &foe(8, 6, FoeKind::Droid),
                &knight(),
                150.0,
                false,
                &mut rng,
            );
            assert_eq!(gear(&r), 1);
        }
    }

    #[test]
    fn the_same_seed_rolls_the_same_drops() {
        let t = tables();
        let f = foe(6, 5, FoeKind::Humanoid);
        let a = t.roll(&f, &knight(), 180.0, false, &mut Rng::new(99));
        let b = t.roll(&f, &knight(), 180.0, false, &mut Rng::new(99));
        assert_eq!(a, b);
    }

    #[test]
    fn parses_loot_tables_and_boss_loot_configs() {
        let cfg = LootConfig::from_str(
            "
            # comment
            credit_share 0.05
            credit_rank 1.0 2.0 3.0 4.0 5.0 6.0
            smart_loot_bias 0.9
            area_loot_radius_m 25.0
            rarity_weights_boss 0 20 80
            ",
        );
        assert_eq!(cfg.credit_share, 0.05);
        assert_eq!(cfg.credit_rank, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(cfg.smart_loot_bias, 0.9);
        assert_eq!(cfg.area_loot_radius_m, 25.0);
        assert_eq!(cfg.rarity_weights[5], [0, 20, 80]);

        let boss = BossLootTable::from_str(
            "
            zone_pool npc.fp.esseles. itm.fp.esseles.
            boss npc.fp.esseles.ironfist 1.0 itm.fp.esseles.chest.prototype
            ",
        );
        assert_eq!(boss.zone_pools.len(), 1);
        assert_eq!(boss.zone_pools[0].npc_prefix, "npc.fp.esseles.");
        assert_eq!(boss.zone_pools[0].item_prefix, "itm.fp.esseles.");
        assert_eq!(boss.overrides.len(), 1);
        assert_eq!(boss.overrides[0].npc_pattern, "npc.fp.esseles.ironfist");
    }

    #[test]
    fn item_catalog_zone_boss_pools_and_smart_loot_weighting() {
        use swtor_world::item_catalog::ItemCatalogEntry;

        let mut catalog = ItemCatalog::default();
        catalog.insert_entry(ItemCatalogEntry {
            id: 1,
            fqn: "itm.fp.esseles.chest.prototype".into(),
            level: 10,
            quality: 4,
            binding_rule: 4,
            value: 500,
            slot_types: vec![7],
            armor_spec: Some(589_686_270_506_543_030),
            weapon_spec: None,
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::Armor),
            level_band: 1,
            world_drop_eligible: false,
        });
        catalog.insert_entry(ItemCatalogEntry {
            id: 2,
            fqn: "itm.eq.random.cannon.premium.level_010".into(),
            level: 10,
            quality: 3,
            binding_rule: 3,
            value: 100,
            slot_types: vec![3],
            armor_spec: None,
            weapon_spec: Some(1),
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::Weapon),
            level_band: 1,
            world_drop_eligible: true,
        });
        catalog.insert_entry(ItemCatalogEntry {
            id: 3,
            fqn: "itm.eq.random.rifle.premium.level_010".into(),
            level: 10,
            quality: 3,
            binding_rule: 3,
            value: 100,
            slot_types: vec![3],
            armor_spec: None,
            weapon_spec: Some(2),
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::Weapon),
            level_band: 1,
            world_drop_eligible: true,
        });

        let boss = BossLootTable::from_str(
            "
            zone_pool npc.fp.esseles. itm.fp.esseles.
            boss npc.fp.esseles.ironfist 1.0 itm.fp.esseles.chest.prototype
            ",
        );
        let tables = LootTables::from_item_catalog(&catalog, LootConfig::default(), boss);

        // Esseles boss rolls both the curated override and zone pool item.
        let trooper_gunnery =
            PlayerGear::of_class_and_discipline("trooper", Some("gunnery"), true);
        let mut rng = Rng::new(7);
        let rolled = tables.roll_for_npc(
            Some("npc.fp.esseles.ironfist"),
            &foe(10, 11, FoeKind::Humanoid),
            &trooper_gunnery,
            200.0,
            true,
            &mut rng,
        );
        assert!(
            rolled
                .items
                .iter()
                .any(|i| i == "itm.fp.esseles.chest.prototype"),
            "{:?}",
            rolled.items
        );

        // Smart-Loot weights weapon drops toward Gunnery's cannon over rifle.
        let mut cannons = 0usize;
        for _ in 0..400 {
            if let Some(item) =
                tables.gear_for(&foe(10, 6, FoeKind::Humanoid), &trooper_gunnery, &mut rng)
                && item.contains(".cannon.")
            {
                cannons += 1;
            }
        }
        assert!(
            cannons >= 320,
            "smart-loot should heavily favor discipline weapon ({cannons}/400)"
        );
    }
}
