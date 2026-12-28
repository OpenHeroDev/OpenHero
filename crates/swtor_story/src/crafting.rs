//! Crafting schematics, crew-skill mission generation, reverse engineering,
//! and per-character crafting persistence.
//!
//! Indexes `schem.*` GOM records once using [`FieldCursor`] alongside
//! [`ItemCatalog`], caches the compiled [`SchematicCatalog`] in `crates/store`,
//! loads tuning from `data/crafting/rules.txt`, and persists learned
//! schematics, skill levels (`1..=700`), and active craft queues in
//! `saves/<char_id>/crafting.txt` via [`crate::save`].

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fmt_swtor::gom::fields::{FieldCursor, Value};
use fmt_swtor::gom::known::{
    PRF_PROFESSION_LEVEL_REQ, PRF_PROFESSION_REQ, PRF_SCHEMATIC_DEPRECATED,
    PRF_SCHEMATIC_ITEM_NUMBER, PRF_SCHEMATIC_ITEM_SPEC, PRF_SCHEMATIC_MATERIALS, PRF_TRAINING_COST,
};
use fmt_swtor::gom::{Node, bucket, prototype};
use store::{Key, Store};
use tor_vfs::Install;

use crate::item_catalog::{ItemCatalog, ItemCategory};
use crate::save::{SCHEMA_VERSION, SaveError, atomic_write_str, char_dir};

/// Store kind for serialized [`SchematicCatalog`] caches.
pub const SCHEMATIC_CATALOG_STORE_KIND: &str = "schematic_catalog-v1";

/// Maximum number of decompressed `PBUK` buckets kept in the bounded cache.
const MAX_CACHED_BUCKETS: usize = 32;

/// Maximum crew-skill level in SWTOR crafting (`1..=700`).
pub const MAX_CREW_SKILL_LEVEL: u16 = 700;

/// Minimum crew-skill grade (`1..=11`).
pub const MIN_GRADE: u8 = 1;

/// Maximum crew-skill grade (`1..=11`).
pub const MAX_GRADE: u8 = 11;

const MAGIC: &[u8; 4] = b"OHSC";
const FORMAT_VERSION: u32 = 1;

/// All crafting, gathering, and mission crew skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum CrewSkill {
    // Crafting skills
    Armormech = 0,
    Armstech = 1,
    Artifice = 2,
    Biochem = 3,
    Cybertech = 4,
    Synthweaving = 5,
    // Gathering skills
    Archaeology = 6,
    Bioanalysis = 7,
    Scavenging = 8,
    Slicing = 9,
    // Mission skills
    Diplomacy = 10,
    Investigation = 11,
    TreasureHunting = 12,
    UnderworldTrading = 13,
}

impl CrewSkill {
    pub const ALL: [Self; 14] = [
        Self::Armormech,
        Self::Armstech,
        Self::Artifice,
        Self::Biochem,
        Self::Cybertech,
        Self::Synthweaving,
        Self::Archaeology,
        Self::Bioanalysis,
        Self::Scavenging,
        Self::Slicing,
        Self::Diplomacy,
        Self::Investigation,
        Self::TreasureHunting,
        Self::UnderworldTrading,
    ];

    pub const GATHERING_AND_MISSION: [Self; 8] = [
        Self::Archaeology,
        Self::Bioanalysis,
        Self::Scavenging,
        Self::Slicing,
        Self::Diplomacy,
        Self::Investigation,
        Self::TreasureHunting,
        Self::UnderworldTrading,
    ];

    /// Stable lowercase identifier used in `crafting.txt` and mission ids.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Armormech => "armormech",
            Self::Armstech => "armstech",
            Self::Artifice => "artifice",
            Self::Biochem => "biochem",
            Self::Cybertech => "cybertech",
            Self::Synthweaving => "synthweaving",
            Self::Archaeology => "archaeology",
            Self::Bioanalysis => "bioanalysis",
            Self::Scavenging => "scavenging",
            Self::Slicing => "slicing",
            Self::Diplomacy => "diplomacy",
            Self::Investigation => "investigation",
            Self::TreasureHunting => "treasure_hunting",
            Self::UnderworldTrading => "underworld_trading",
        }
    }

    /// Human-readable crew skill name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Armormech => "Armormech",
            Self::Armstech => "Armstech",
            Self::Artifice => "Artifice",
            Self::Biochem => "Biochem",
            Self::Cybertech => "Cybertech",
            Self::Synthweaving => "Synthweaving",
            Self::Archaeology => "Archaeology",
            Self::Bioanalysis => "Bioanalysis",
            Self::Scavenging => "Scavenging",
            Self::Slicing => "Slicing",
            Self::Diplomacy => "Diplomacy",
            Self::Investigation => "Investigation",
            Self::TreasureHunting => "Treasure Hunting",
            Self::UnderworldTrading => "Underworld Trading",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "armormech" => Some(Self::Armormech),
            "armstech" => Some(Self::Armstech),
            "artifice" => Some(Self::Artifice),
            "biochem" => Some(Self::Biochem),
            "cybertech" => Some(Self::Cybertech),
            "synthweaving" => Some(Self::Synthweaving),
            "archaeology" => Some(Self::Archaeology),
            "bioanalysis" => Some(Self::Bioanalysis),
            "scavenging" => Some(Self::Scavenging),
            "slicing" => Some(Self::Slicing),
            "diplomacy" => Some(Self::Diplomacy),
            "investigation" => Some(Self::Investigation),
            "treasure_hunting" | "treasurehunting" => Some(Self::TreasureHunting),
            "underworld_trading" | "underworldtrading" => Some(Self::UnderworldTrading),
            _ => None,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.get(v as usize).copied()
    }

    /// True if this skill has crew-skill missions that gather materials or gifts.
    pub fn has_missions(self) -> bool {
        matches!(
            self,
            Self::Archaeology
                | Self::Bioanalysis
                | Self::Scavenging
                | Self::Slicing
                | Self::Diplomacy
                | Self::Investigation
                | Self::TreasureHunting
                | Self::UnderworldTrading
        )
    }

    /// True if this skill is a mission-only skill that also yields companion gifts.
    pub fn is_mission_skill(self) -> bool {
        matches!(
            self,
            Self::Diplomacy | Self::Investigation | Self::TreasureHunting | Self::UnderworldTrading
        )
    }

    /// Infers a crew skill from a schematic or material FQN when possible.
    pub fn from_fqn(fqn: &str) -> Option<Self> {
        let lower = fqn.to_ascii_lowercase();
        for skill in Self::ALL {
            let key = skill.as_str();
            if lower.contains(key) {
                return Some(skill);
            }
        }
        if lower.contains("treasurehunting") || lower.contains("treasure") {
            return Some(Self::TreasureHunting);
        }
        if lower.contains("underworld") {
            return Some(Self::UnderworldTrading);
        }
        if lower.contains("biochem") || lower.contains("medical") {
            return Some(Self::Biochem);
        }
        None
    }
}

/// Output quality tier for crafting duration and reverse-engineering chains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum CraftTier {
    /// Premium (Green, `itmBaseQuality <= 3`).
    Green = 0,
    /// Prototype (Blue, `itmBaseQuality == 4`).
    Blue = 1,
    /// Artifact (Purple, `itmBaseQuality == 5`).
    Purple = 2,
    /// Legendary (Gold, `itmBaseQuality >= 6`).
    Gold = 3,
}

impl CraftTier {
    /// Maps a SWTOR `itmBaseQuality` value to a [`CraftTier`].
    pub fn from_item_quality(quality: u8) -> Self {
        match quality {
            0..=3 => Self::Green,
            4 => Self::Blue,
            5 => Self::Purple,
            _ => Self::Gold,
        }
    }

    /// Infers a [`CraftTier`] from a schematic or item FQN.
    pub fn from_fqn(fqn: &str) -> Self {
        let lower = fqn.to_ascii_lowercase();
        if lower.contains(".legendary.") || lower.contains(".gold.") || lower.contains("_gold") {
            Self::Gold
        } else if lower.contains(".artifact.")
            || lower.contains(".purple.")
            || lower.contains("_purple")
        {
            Self::Purple
        } else if lower.contains(".prototype.")
            || lower.contains(".blue.")
            || lower.contains("_blue")
        {
            Self::Blue
        } else {
            Self::Green
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Green),
            1 => Some(Self::Blue),
            2 => Some(Self::Purple),
            3 => Some(Self::Gold),
            _ => None,
        }
    }

    /// Returns the next tier unlocked by reverse engineering, if any.
    pub fn reverse_engineer_target(self) -> Option<Self> {
        match self {
            Self::Green => Some(Self::Blue),
            Self::Blue => Some(Self::Purple),
            Self::Purple | Self::Gold => None,
        }
    }
}

/// Maps a crew-skill level (`1..=700`) to a crafting/mission grade (`1..=11`).
pub fn grade_for_skill_level(skill_level: u16) -> u8 {
    let clamped = skill_level.clamp(1, MAX_CREW_SKILL_LEVEL);
    let grade = ((clamped - 1) / 60) + 1;
    (grade as u8).clamp(MIN_GRADE, MAX_GRADE)
}

/// Returns the minimum crew-skill level required for a grade (`1..=11`).
pub fn min_skill_level_for_grade(grade: u8) -> u16 {
    let g = grade.clamp(MIN_GRADE, MAX_GRADE) as u16;
    (g - 1) * 60 + 1
}

/// Returns the inclusive `(min_item_level, max_item_level)` range for grade `1..=11`.
pub fn item_level_range_for_grade(grade: u8) -> (u16, u16) {
    match grade.clamp(MIN_GRADE, MAX_GRADE) {
        1 => (1, 10),
        2 => (11, 16),
        3 => (17, 24),
        4 => (25, 32),
        5 => (33, 40),
        6 => (41, 48),
        7 => (49, 50),
        8 => (51, 55),
        9 => (56, 60),
        10 => (61, 68),
        _ => (69, 80),
    }
}

/// Tuning parameters loaded from `data/crafting/rules.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct CraftingRules {
    pub craft_duration_green_secs: f32,
    pub craft_duration_blue_secs: f32,
    pub craft_duration_purple_secs: f32,
    pub craft_duration_gold_secs: f32,
    pub craft_duration_grade_step_secs: f32,
    pub instant_craft: bool,
    pub influence_max_rank: u8,
    pub influence_efficiency_per_rank: f32,
    pub influence_crit_base: f32,
    pub influence_crit_per_rank: f32,
    pub re_chance_green_to_blue: f32,
    pub re_chance_blue_to_purple: f32,
    pub re_refund_fraction: f32,
    pub mission_base_duration_secs: f32,
    pub mission_grade_duration_step_secs: f32,
    pub mission_base_cost: u32,
    pub mission_grade_cost_step: u32,
    pub gathering_respawn_secs: f32,
    pub gathering_yield_min: u32,
    pub gathering_yield_max: u32,
}

impl Default for CraftingRules {
    fn default() -> Self {
        Self {
            craft_duration_green_secs: 60.0,
            craft_duration_blue_secs: 120.0,
            craft_duration_purple_secs: 240.0,
            craft_duration_gold_secs: 360.0,
            craft_duration_grade_step_secs: 15.0,
            instant_craft: false,
            influence_max_rank: 50,
            influence_efficiency_per_rank: 0.015,
            influence_crit_base: 0.05,
            influence_crit_per_rank: 0.005,
            re_chance_green_to_blue: 0.20,
            re_chance_blue_to_purple: 0.10,
            re_refund_fraction: 0.50,
            mission_base_duration_secs: 120.0,
            mission_grade_duration_step_secs: 45.0,
            mission_base_cost: 100,
            mission_grade_cost_step: 150,
            gathering_respawn_secs: 180.0,
            gathering_yield_min: 2,
            gathering_yield_max: 6,
        }
    }
}

impl CraftingRules {
    /// Loads rules from `path`, returning [`Self::default`] if the file is missing.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::default(),
        }
    }

    /// Parses key-value lines from `data/crafting/rules.txt` format.
    pub fn from_text(text: &str) -> Self {
        let mut rules = Self::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, val)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let val = val.trim();
            match key {
                "craft_duration_green_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.craft_duration_green_secs = v.max(0.0);
                    }
                }
                "craft_duration_blue_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.craft_duration_blue_secs = v.max(0.0);
                    }
                }
                "craft_duration_purple_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.craft_duration_purple_secs = v.max(0.0);
                    }
                }
                "craft_duration_gold_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.craft_duration_gold_secs = v.max(0.0);
                    }
                }
                "craft_duration_grade_step_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.craft_duration_grade_step_secs = v.max(0.0);
                    }
                }
                "instant_craft" => {
                    rules.instant_craft = matches!(val, "1" | "true" | "yes");
                }
                "influence_max_rank" => {
                    if let Ok(v) = val.parse::<u8>() {
                        rules.influence_max_rank = v.max(1);
                    }
                }
                "influence_efficiency_per_rank" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.influence_efficiency_per_rank = v.max(0.0);
                    }
                }
                "influence_crit_base" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.influence_crit_base = v.clamp(0.0, 1.0);
                    }
                }
                "influence_crit_per_rank" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.influence_crit_per_rank = v.max(0.0);
                    }
                }
                "re_chance_green_to_blue" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.re_chance_green_to_blue = v.clamp(0.0, 1.0);
                    }
                }
                "re_chance_blue_to_purple" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.re_chance_blue_to_purple = v.clamp(0.0, 1.0);
                    }
                }
                "re_refund_fraction" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.re_refund_fraction = v.clamp(0.0, 1.0);
                    }
                }
                "mission_base_duration_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.mission_base_duration_secs = v.max(0.0);
                    }
                }
                "mission_grade_duration_step_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.mission_grade_duration_step_secs = v.max(0.0);
                    }
                }
                "mission_base_cost" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.mission_base_cost = v;
                    }
                }
                "mission_grade_cost_step" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.mission_grade_cost_step = v;
                    }
                }
                "gathering_respawn_secs" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.gathering_respawn_secs = v.max(0.0);
                    }
                }
                "gathering_yield_min" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.gathering_yield_min = v;
                    }
                }
                "gathering_yield_max" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.gathering_yield_max = v;
                    }
                }
                _ => {}
            }
        }
        if rules.gathering_yield_max < rules.gathering_yield_min {
            rules.gathering_yield_max = rules.gathering_yield_min;
        }
        rules
    }

    /// Time reduction fraction `[0.0, 0.75]` for a companion at `influence_rank`.
    pub fn efficiency_bonus(&self, influence_rank: u8) -> f32 {
        let rank = influence_rank.clamp(1, self.influence_max_rank) as f32;
        (rank * self.influence_efficiency_per_rank).clamp(0.0, 0.75)
    }

    /// Critical crafting/mission chance `[0.0, 1.0]` for `influence_rank`.
    pub fn crit_chance(&self, influence_rank: u8) -> f32 {
        let rank = influence_rank.clamp(1, self.influence_max_rank) as f32;
        (self.influence_crit_base + rank * self.influence_crit_per_rank).clamp(0.0, 1.0)
    }

    /// Effective craft duration in seconds for a schematic tier, grade, and companion influence.
    pub fn craft_duration_secs(&self, tier: CraftTier, grade: u8, influence_rank: u8) -> f32 {
        if self.instant_craft {
            return 0.0;
        }
        let base = match tier {
            CraftTier::Green => self.craft_duration_green_secs,
            CraftTier::Blue => self.craft_duration_blue_secs,
            CraftTier::Purple => self.craft_duration_purple_secs,
            CraftTier::Gold => self.craft_duration_gold_secs,
        };
        let grade_offset = grade.saturating_sub(1) as f32 * self.craft_duration_grade_step_secs;
        let multiplier = 1.0 - self.efficiency_bonus(influence_rank);
        ((base + grade_offset) * multiplier).max(1.0)
    }

    /// Effective crew-skill mission duration in seconds for a grade and yield multiplier.
    pub fn mission_duration_secs(
        &self,
        grade: u8,
        yield_multiplier: f32,
        influence_rank: u8,
    ) -> f32 {
        if self.instant_craft {
            return 0.0;
        }
        let base = self.mission_base_duration_secs
            + grade.saturating_sub(1) as f32 * self.mission_grade_duration_step_secs;
        let multiplier = 1.0 - self.efficiency_bonus(influence_rank);
        (base * yield_multiplier.max(0.25) * multiplier).max(1.0)
    }

    /// Reverse-engineering schematic unlock probability for `tier`.
    pub fn reverse_engineer_chance(&self, tier: CraftTier) -> f32 {
        match tier {
            CraftTier::Green => self.re_chance_green_to_blue,
            CraftTier::Blue => self.re_chance_blue_to_purple,
            CraftTier::Purple | CraftTier::Gold => 0.0,
        }
    }

    /// Computes refunded `(item_id, quantity)` pairs when reverse-engineering a schematic.
    pub fn reverse_engineer_refunds(&self, materials: &[(u64, u32)]) -> Vec<(u64, u32)> {
        materials
            .iter()
            .filter_map(|&(item_id, qty)| {
                if qty == 0 || self.re_refund_fraction <= 0.0 {
                    return None;
                }
                let refunded = ((qty as f32) * self.re_refund_fraction).ceil() as u32;
                let refunded = refunded.clamp(1, qty);
                Some((item_id, refunded))
            })
            .collect()
    }
}

/// Compact schematic descriptor extracted from a `schem.*` GOM record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchematicCatalogEntry {
    pub id: u64,
    pub fqn: String,
    pub profession_id: i64,
    pub skill: Option<CrewSkill>,
    pub level_required: u16,
    pub grade: u8,
    pub tier: CraftTier,
    pub output_item: Option<u64>,
    pub output_count: u32,
    pub materials: Vec<(u64, u32)>,
    pub training_cost: u32,
    pub deprecated: bool,
    /// Normalized family key shared across Green -> Blue -> Purple variants.
    pub output_family: String,
}

/// Persistent index of `schem.*` prototypes, keyed by ID, FQN, output item,
/// and reverse-engineering output family.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchematicCatalog {
    pub entries: Vec<SchematicCatalogEntry>,
    by_id: HashMap<u64, u32>,
    by_fqn: HashMap<String, u32>,
    by_output_item: HashMap<u64, Vec<u32>>,
    by_family: HashMap<String, Vec<u32>>,
}

impl SchematicCatalog {
    /// Loads the compiled catalog from `store` for `(install_fingerprint,
    /// profile_fingerprint)`, or builds it in a single [`FieldCursor`] pass and
    /// persists it to `store`.
    pub fn load_or_build(
        install: &Install,
        store: &Store,
        items: &ItemCatalog,
        profile_fingerprint: &str,
    ) -> Result<Self, String> {
        let install_fingerprint = install.manifest();
        let key = Key::for_profile(
            SCHEMATIC_CATALOG_STORE_KIND,
            &install_fingerprint,
            profile_fingerprint,
        );
        if let Some(bytes) = store.get(SCHEMATIC_CATALOG_STORE_KIND, &key)
            && let Ok(catalog) = Self::from_bytes(&bytes)
        {
            return Ok(catalog);
        }
        let catalog = Self::build(install, items)?;
        let bytes = catalog.to_bytes();
        let _ = store.put(SCHEMATIC_CATALOG_STORE_KIND, &key, &bytes);
        Ok(catalog)
    }

    /// Loads via the default environment [`Store::open`], falling back to an
    /// uncached [`Self::build`] when no store directory is configured.
    pub fn load_or_build_default(
        install: &Install,
        items: &ItemCatalog,
        profile_fingerprint: &str,
    ) -> Result<Self, String> {
        match Store::open() {
            Some(store) => Self::load_or_build(install, &store, items, profile_fingerprint),
            None => Self::build(install, items),
        }
    }

    /// Scans all `schem.*` prototypes in `install` once using [`FieldCursor`].
    pub fn build(install: &Install, items: &ItemCatalog) -> Result<Self, String> {
        let (proto_hashes, bucket_hashes) = discover_sources(install);
        let mut catalog = Self::default();
        let mut bucket_cache = BoundedBucketCache::default();

        for hash in proto_hashes {
            let Some(Ok(bytes)) = install.read_hash(hash) else {
                continue;
            };
            let Ok(node) = prototype::read(&bytes) else {
                continue;
            };
            if node.kind() != "schem" {
                continue;
            }
            if let Some(entry) = scan_schematic_with_override(install, &node, items) {
                catalog.insert_entry(entry);
            }
        }

        for hash in bucket_hashes {
            let Some(bytes) = bucket_cache.get_or_read(install, hash) else {
                continue;
            };
            let Ok(nodes) = bucket::read(&bytes) else {
                continue;
            };
            for node in nodes {
                if node.kind() != "schem" {
                    continue;
                }
                if let Some(entry) = scan_schematic_with_override(install, &node, items) {
                    catalog.insert_entry(entry);
                }
            }
        }

        Ok(catalog)
    }

    /// Inserts one schematic entry and updates all lookup indices.
    pub fn insert_entry(&mut self, entry: SchematicCatalogEntry) {
        if self.by_id.contains_key(&entry.id) {
            return;
        }
        let idx = self.entries.len() as u32;
        if let Some(output_id) = entry.output_item {
            self.by_output_item.entry(output_id).or_default().push(idx);
        }
        if !entry.output_family.is_empty() {
            self.by_family
                .entry(entry.output_family.clone())
                .or_default()
                .push(idx);
        }
        self.by_id.insert(entry.id, idx);
        self.by_fqn.insert(entry.fqn.clone(), idx);
        self.entries.push(entry);
    }

    pub fn get(&self, id: u64) -> Option<&SchematicCatalogEntry> {
        self.by_id
            .get(&id)
            .and_then(|&idx| self.entries.get(idx as usize))
    }

    pub fn get_by_fqn(&self, fqn: &str) -> Option<&SchematicCatalogEntry> {
        self.by_fqn
            .get(fqn)
            .and_then(|&idx| self.entries.get(idx as usize))
    }

    /// Returns all schematics that craft `output_item_id`.
    pub fn for_output_item(&self, output_item_id: u64) -> Vec<&SchematicCatalogEntry> {
        self.by_output_item
            .get(&output_item_id)
            .map(|idxs| {
                idxs.iter()
                    .filter_map(|&idx| self.entries.get(idx as usize))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns candidate next-tier upgrade schematics in the same output family
    /// for reverse engineering (`Green -> Blue -> Purple`).
    pub fn reverse_engineer_upgrades(&self, schematic_id: u64) -> Vec<&SchematicCatalogEntry> {
        let Some(base) = self.get(schematic_id) else {
            return Vec::new();
        };
        let Some(next_tier) = base.tier.reverse_engineer_target() else {
            return Vec::new();
        };
        let Some(indices) = self.by_family.get(&base.output_family) else {
            return Vec::new();
        };
        indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx as usize))
            .filter(|cand| !cand.deprecated && cand.id != base.id && cand.tier == next_tier)
            .collect()
    }

    /// Serializes the catalog into a compact versioned binary blob for `crates/store`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.entries.len() * 64 + 16);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for entry in &self.entries {
            out.extend_from_slice(&entry.id.to_le_bytes());
            write_str(&mut out, &entry.fqn);
            out.extend_from_slice(&entry.profession_id.to_le_bytes());
            out.push(entry.skill.map_or(u8::MAX, |s| s as u8));
            out.extend_from_slice(&entry.level_required.to_le_bytes());
            out.push(entry.grade);
            out.push(entry.tier as u8);
            write_opt_u64(&mut out, entry.output_item);
            out.extend_from_slice(&entry.output_count.to_le_bytes());
            out.extend_from_slice(&(entry.materials.len() as u16).to_le_bytes());
            for &(mat_id, qty) in &entry.materials {
                out.extend_from_slice(&mat_id.to_le_bytes());
                out.extend_from_slice(&qty.to_le_bytes());
            }
            out.extend_from_slice(&entry.training_cost.to_le_bytes());
            out.push(u8::from(entry.deprecated));
            write_str(&mut out, &entry.output_family);
        }
        out
    }

    /// Deserializes a catalog previously written by [`Self::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut r = ByteReader { b: bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err("invalid SchematicCatalog magic".to_string());
        }
        let version = r.u32()?;
        if version != FORMAT_VERSION {
            return Err(format!("unsupported SchematicCatalog version {version}"));
        }
        let count = r.u32()? as usize;
        let mut catalog = Self {
            entries: Vec::with_capacity(count),
            by_id: HashMap::with_capacity(count),
            by_fqn: HashMap::with_capacity(count),
            by_output_item: HashMap::new(),
            by_family: HashMap::new(),
        };
        for _ in 0..count {
            let id = r.u64()?;
            let fqn = r.str()?;
            let profession_id = r.i64()?;
            let skill = match r.u8()? {
                u8::MAX => None,
                v => CrewSkill::from_u8(v),
            };
            let level_required = r.u16()?;
            let grade = r.u8()?;
            let tier = CraftTier::from_u8(r.u8()?).unwrap_or(CraftTier::Green);
            let output_item = r.opt_u64()?;
            let output_count = r.u32()?;
            let mat_count = r.u16()? as usize;
            let mut materials = Vec::with_capacity(mat_count);
            for _ in 0..mat_count {
                let mat_id = r.u64()?;
                let qty = r.u32()?;
                materials.push((mat_id, qty));
            }
            let training_cost = r.u32()?;
            let deprecated = r.u8()? != 0;
            let output_family = r.str()?;
            catalog.insert_entry(SchematicCatalogEntry {
                id,
                fqn,
                profession_id,
                skill,
                level_required,
                grade,
                tier,
                output_item,
                output_count,
                materials,
                training_cost,
                deprecated,
                output_family,
            });
        }
        if r.at != bytes.len() {
            return Err("trailing bytes in SchematicCatalog".to_string());
        }
        Ok(catalog)
    }
}

fn scan_schematic_with_override(
    install: &Install,
    node: &Node<'_>,
    items: &ItemCatalog,
) -> Option<SchematicCatalogEntry> {
    if install.has_node_overrides()
        && let Some(res) = install.read_node_override(node.name)
    {
        let ov_bytes = res.ok()?;
        let ov_node = if ov_bytes.starts_with(prototype::MAGIC) {
            let mut parsed = prototype::read(&ov_bytes).ok()?;
            parsed.id = node.id;
            parsed.name = node.name;
            parsed
        } else {
            Node {
                id: node.id,
                name: node.name,
                raw: &ov_bytes,
                compressed: true,
                layout: Some((0, 0)),
            }
        };
        return scan_schematic_node(&ov_node, items);
    }
    scan_schematic_node(node, items)
}

/// Scans one `schem.*` GOM node using [`FieldCursor`] and links it against `items`.
pub fn scan_schematic_node(node: &Node<'_>, items: &ItemCatalog) -> Option<SchematicCatalogEntry> {
    let (data_at, header_ids) = node.layout?;
    let stream = node.stream_cow().ok()?;
    let mut cursor = FieldCursor::new(&stream, data_at, header_ids).ok()?;

    let mut profession_id: i64 = 0;
    let mut level_required: i64 = 1;
    let mut output_item: Option<u64> = None;
    let mut output_count: i64 = 1;
    let mut materials: Vec<(u64, u32)> = Vec::new();
    let mut training_cost: i64 = 0;
    let mut deprecated = false;

    while let Some(field) = cursor.next_field().ok()? {
        match field.id {
            PRF_PROFESSION_REQ => {
                if let Some(v) = field.as_int() {
                    profession_id = v;
                }
            }
            PRF_PROFESSION_LEVEL_REQ => {
                if let Some(v) = field.as_int() {
                    level_required = v;
                }
            }
            PRF_SCHEMATIC_ITEM_SPEC => {
                output_item = field.as_ref_id();
            }
            PRF_SCHEMATIC_ITEM_NUMBER => {
                if let Some(v) = field.as_int() {
                    output_count = v;
                }
            }
            PRF_SCHEMATIC_MATERIALS => {
                if let Ok(Value::Map(entries)) = field.decode() {
                    for (k, v) in entries {
                        let mat_id = match k {
                            Value::Ref(id) | Value::Ref2(id) => Some(id),
                            _ => None,
                        };
                        let qty = match v {
                            Value::Int(n) | Value::Enum(n) if n > 0 => Some(n as u32),
                            _ => None,
                        };
                        if let (Some(id), Some(q)) = (mat_id, qty) {
                            materials.push((id, q));
                        }
                    }
                }
            }
            PRF_TRAINING_COST => {
                if let Some(v) = field.as_int() {
                    training_cost = v;
                }
            }
            PRF_SCHEMATIC_DEPRECATED if field.kind == 3 => {
                deprecated = field.raw.first().copied().unwrap_or(0) != 0;
            }
            _ => {}
        }
    }

    let level_required = level_required.clamp(1, MAX_CREW_SKILL_LEVEL as i64) as u16;
    let grade = grade_for_skill_level(level_required);
    let output_entry = output_item.and_then(|id| items.get(id));
    let tier = output_entry
        .map(|item| CraftTier::from_item_quality(item.quality))
        .unwrap_or_else(|| CraftTier::from_fqn(node.name));
    let output_family = normalize_output_family(
        output_entry
            .map(|item| item.fqn.as_str())
            .unwrap_or(node.name),
    );
    let skill = CrewSkill::from_fqn(node.name);

    Some(SchematicCatalogEntry {
        id: node.id,
        fqn: node.name.to_string(),
        profession_id,
        skill,
        level_required,
        grade,
        tier,
        output_item,
        output_count: output_count.max(1) as u32,
        materials,
        training_cost: training_cost.max(0) as u32,
        deprecated,
        output_family,
    })
}

/// Normalizes a schematic or output item FQN into a shared family key by
/// stripping quality-tier tokens (`green`/`blue`/`purple`/`premium`/`prototype`/`artifact`).
pub fn normalize_output_family(fqn: &str) -> String {
    let lower = fqn.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split('.')
        .filter(|seg| {
            !matches!(
                *seg,
                "standard"
                    | "premium"
                    | "prototype"
                    | "artifact"
                    | "legendary"
                    | "green"
                    | "blue"
                    | "purple"
                    | "gold"
            )
        })
        .map(|seg| {
            seg.trim_end_matches("_green")
                .trim_end_matches("_blue")
                .trim_end_matches("_purple")
                .trim_end_matches("_gold")
                .trim_end_matches("_premium")
                .trim_end_matches("_prototype")
                .trim_end_matches("_artifact")
        })
        .filter(|seg| !seg.is_empty())
        .collect();
    tokens.join(".")
}

/// Yield tier for generated crew-skill missions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissionYieldTier {
    Moderate,
    Abundant,
    Bountiful,
    Rich,
}

impl MissionYieldTier {
    pub const ALL: [Self; 4] = [Self::Moderate, Self::Abundant, Self::Bountiful, Self::Rich];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Moderate => "moderate",
            Self::Abundant => "abundant",
            Self::Bountiful => "bountiful",
            Self::Rich => "rich",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Moderate => "Moderate",
            Self::Abundant => "Abundant",
            Self::Bountiful => "Bountiful",
            Self::Rich => "Rich",
        }
    }

    pub fn duration_multiplier(self) -> f32 {
        match self {
            Self::Moderate => 0.85,
            Self::Abundant => 1.0,
            Self::Bountiful => 1.20,
            Self::Rich => 1.45,
        }
    }

    pub fn cost_multiplier(self) -> f32 {
        match self {
            Self::Moderate => 0.85,
            Self::Abundant => 1.0,
            Self::Bountiful => 1.25,
            Self::Rich => 1.60,
        }
    }

    pub fn yield_bounds(self) -> (u32, u32) {
        match self {
            Self::Moderate => (2, 4),
            Self::Abundant => (4, 6),
            Self::Bountiful => (6, 8),
            Self::Rich => (8, 12),
        }
    }
}

/// Generated Crew-Skill mission entry backed by [`ItemCatalog`] material and
/// companion-gift buckets.
#[derive(Debug, Clone, PartialEq)]
pub struct CrewMission {
    pub id: String,
    pub skill: CrewSkill,
    pub grade: u8,
    pub required_skill_level: u16,
    pub yield_tier: MissionYieldTier,
    pub title: String,
    pub credit_cost: u32,
    pub base_duration_secs: f32,
    pub reward_items: Vec<u64>,
    pub reward_quantity_min: u32,
    pub reward_quantity_max: u32,
}

/// Generates Crew-Skill missions for all gathering and mission skills across
/// grades 1 through 11 from [`ItemCatalog`] material and companion-gift buckets.
pub fn generate_crew_missions(items: &ItemCatalog, rules: &CraftingRules) -> Vec<CrewMission> {
    let mut missions = Vec::new();
    for skill in CrewSkill::GATHERING_AND_MISSION {
        for grade in MIN_GRADE..=MAX_GRADE {
            let reward_items = collect_grade_rewards(items, skill, grade);
            let required_skill_level = min_skill_level_for_grade(grade);
            let base_cost = rules.mission_base_cost
                + (grade.saturating_sub(1) as u32) * rules.mission_grade_cost_step;

            for yield_tier in MissionYieldTier::ALL {
                let (min_qty, max_qty) = yield_tier.yield_bounds();
                let credit_cost =
                    ((base_cost as f32) * yield_tier.cost_multiplier()).round() as u32;
                let base_duration_secs =
                    rules.mission_duration_secs(grade, yield_tier.duration_multiplier(), 1);
                missions.push(CrewMission {
                    id: format!(
                        "mission.{}.g{}.{}",
                        skill.as_str(),
                        grade,
                        yield_tier.as_str()
                    ),
                    skill,
                    grade,
                    required_skill_level,
                    yield_tier,
                    title: format!(
                        "Grade {} {}: {} Yield",
                        grade,
                        skill.display_name(),
                        yield_tier.label()
                    ),
                    credit_cost,
                    base_duration_secs,
                    reward_items: reward_items.clone(),
                    reward_quantity_min: min_qty,
                    reward_quantity_max: max_qty,
                });
            }
        }
    }
    missions
}

fn collect_grade_rewards(items: &ItemCatalog, skill: CrewSkill, grade: u8) -> Vec<u64> {
    let (min_lvl, max_lvl) = item_level_range_for_grade(grade);
    let mut skill_matched = Vec::new();
    let mut grade_fallback = Vec::new();

    for entry in &items.entries {
        if entry.level < min_lvl || entry.level > max_lvl {
            continue;
        }
        let is_mat = entry.category == Some(ItemCategory::CraftingMat);
        let is_gift =
            skill.is_mission_skill() && entry.category == Some(ItemCategory::CompanionGift);
        if !is_mat && !is_gift {
            continue;
        }
        grade_fallback.push(entry.id);
        if is_gift || item_matches_skill(&entry.fqn, skill) {
            skill_matched.push(entry.id);
        }
    }

    let mut chosen = if !skill_matched.is_empty() {
        skill_matched
    } else {
        grade_fallback
    };
    chosen.sort_unstable();
    chosen.dedup();
    chosen
}

fn item_matches_skill(fqn: &str, skill: CrewSkill) -> bool {
    let lower = fqn.to_ascii_lowercase();
    match skill {
        CrewSkill::Archaeology => {
            lower.contains("archaeology") || lower.contains("crystal") || lower.contains("artifact")
        }
        CrewSkill::Bioanalysis => {
            lower.contains("bioanalysis") || lower.contains("biochem") || lower.contains("compound")
        }
        CrewSkill::Scavenging => {
            lower.contains("scavenging") || lower.contains("metal") || lower.contains("flux")
        }
        CrewSkill::Slicing => {
            lower.contains("slicing") || lower.contains("lockbox") || lower.contains("tech_parts")
        }
        CrewSkill::Diplomacy => lower.contains("diplomacy") || lower.contains("medical"),
        CrewSkill::Investigation => lower.contains("investigation") || lower.contains("research"),
        CrewSkill::TreasureHunting => lower.contains("treasure") || lower.contains("gemstone"),
        CrewSkill::UnderworldTrading => {
            lower.contains("underworld") || lower.contains("luxury") || lower.contains("fabric")
        }
        _ => false,
    }
}

/// Kind of queued crew-skill job in `crafting.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CraftJobKind {
    Schematic,
    CrewMission,
}

impl CraftJobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Schematic => "schematic",
            Self::CrewMission => "mission",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "schematic" => Some(Self::Schematic),
            "mission" => Some(Self::CrewMission),
            _ => None,
        }
    }
}

/// Active craft or crew-skill mission job persisted in `crafting.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedCraftJob {
    pub job_id: u64,
    pub kind: CraftJobKind,
    pub target: String,
    pub companion_id: String,
    pub started_at_secs: f64,
    pub duration_secs: f32,
    pub quantity: u32,
    pub influence_rank: u8,
}

impl QueuedCraftJob {
    /// Returns remaining seconds until completion at `now_secs`.
    pub fn remaining_secs(&self, now_secs: f64) -> f32 {
        let elapsed = (now_secs - self.started_at_secs).max(0.0) as f32;
        (self.duration_secs - elapsed).max(0.0)
    }

    /// True once `now_secs` has reached or passed completion time.
    pub fn is_complete(&self, now_secs: f64) -> bool {
        now_secs >= self.started_at_secs + self.duration_secs as f64
    }
}

/// Result of a reverse-engineering attempt on a crafted schematic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseEngineerOutcome {
    pub unlocked_schematic_id: Option<u64>,
    pub unlocked_schematic_fqn: Option<String>,
    pub refunded_materials: Vec<(u64, u32)>,
}

/// Returns `saves/<char_id>/crafting.txt` under `settings_dir`.
pub fn crafting_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("crafting.txt")
}

/// Per-character crafting state persisted in `saves/<char_id>/crafting.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct CraftingState {
    pub schema_version: u32,
    pub skills: BTreeMap<CrewSkill, u16>,
    pub learned_schematics: BTreeSet<String>,
    pub active_queue: Vec<QueuedCraftJob>,
    next_job_id: u64,
}

impl Default for CraftingState {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            skills: BTreeMap::new(),
            learned_schematics: BTreeSet::new(),
            active_queue: Vec::new(),
            next_job_id: 1,
        }
    }
}

impl CraftingState {
    /// Sets a crew skill level, clamped to `1..=700`.
    pub fn set_skill_level(&mut self, skill: CrewSkill, level: u16) {
        self.skills
            .insert(skill, level.clamp(1, MAX_CREW_SKILL_LEVEL));
    }

    /// Returns the character's current level (`0` if unlearned) for `skill`.
    pub fn skill_level(&self, skill: CrewSkill) -> u16 {
        self.skills.get(&skill).copied().unwrap_or(0)
    }

    /// Grants one skill point up to `700` when the skill is already learned.
    pub fn increment_skill(&mut self, skill: CrewSkill) -> u16 {
        let next = self
            .skill_level(skill)
            .saturating_add(1)
            .clamp(1, MAX_CREW_SKILL_LEVEL);
        self.skills.insert(skill, next);
        next
    }

    /// Marks a schematic FQN as learned.
    pub fn learn_schematic(&mut self, schematic_fqn: impl Into<String>) {
        self.learned_schematics.insert(schematic_fqn.into());
    }

    pub fn knows_schematic(&self, schematic_fqn: &str) -> bool {
        self.learned_schematics.contains(schematic_fqn)
    }

    /// Enqueues a schematic craft job using `rules` for duration calculation.
    pub fn enqueue_schematic(
        &mut self,
        schematic: &SchematicCatalogEntry,
        companion_id: impl Into<String>,
        influence_rank: u8,
        quantity: u32,
        now_secs: f64,
        rules: &CraftingRules,
    ) -> u64 {
        let qty = quantity.max(1);
        let unit_secs = rules.craft_duration_secs(schematic.tier, schematic.grade, influence_rank);
        let total_secs = if rules.instant_craft {
            0.0
        } else {
            unit_secs * qty as f32
        };
        let job_id = self.next_job_id;
        self.next_job_id += 1;
        self.active_queue.push(QueuedCraftJob {
            job_id,
            kind: CraftJobKind::Schematic,
            target: schematic.fqn.clone(),
            companion_id: companion_id.into(),
            started_at_secs: now_secs,
            duration_secs: total_secs,
            quantity: qty,
            influence_rank,
        });
        job_id
    }

    /// Enqueues a crew-skill mission job using `rules` for duration calculation.
    pub fn enqueue_mission(
        &mut self,
        mission: &CrewMission,
        companion_id: impl Into<String>,
        influence_rank: u8,
        now_secs: f64,
        rules: &CraftingRules,
    ) -> u64 {
        let duration_secs = rules.mission_duration_secs(
            mission.grade,
            mission.yield_tier.duration_multiplier(),
            influence_rank,
        );
        let job_id = self.next_job_id;
        self.next_job_id += 1;
        self.active_queue.push(QueuedCraftJob {
            job_id,
            kind: CraftJobKind::CrewMission,
            target: mission.id.clone(),
            companion_id: companion_id.into(),
            started_at_secs: now_secs,
            duration_secs,
            quantity: 1,
            influence_rank,
        });
        job_id
    }

    /// Removes and returns all jobs completed at or before `now_secs`.
    pub fn collect_completed(&mut self, now_secs: f64) -> Vec<QueuedCraftJob> {
        let mut completed = Vec::new();
        let mut remaining = Vec::with_capacity(self.active_queue.len());
        for job in self.active_queue.drain(..) {
            if job.is_complete(now_secs) {
                completed.push(job);
            } else {
                remaining.push(job);
            }
        }
        self.active_queue = remaining;
        completed
    }

    /// Evaluates a reverse-engineering attempt using `roll` in `[0.0, 1.0)`.
    pub fn reverse_engineer_attempt(
        &mut self,
        catalog: &SchematicCatalog,
        schematic_id: u64,
        roll: f32,
        rules: &CraftingRules,
    ) -> Option<ReverseEngineerOutcome> {
        let base = catalog.get(schematic_id)?;
        let refunded_materials = rules.reverse_engineer_refunds(&base.materials);
        let chance = rules.reverse_engineer_chance(base.tier);
        let mut unlocked_id = None;
        let mut unlocked_fqn = None;

        if chance > 0.0
            && roll < chance
            && let Some(next) = catalog
                .reverse_engineer_upgrades(schematic_id)
                .into_iter()
                .find(|cand| !self.knows_schematic(&cand.fqn))
        {
            self.learn_schematic(next.fqn.clone());
            unlocked_id = Some(next.id);
            unlocked_fqn = Some(next.fqn.clone());
        }

        Some(ReverseEngineerOutcome {
            unlocked_schematic_id: unlocked_id,
            unlocked_schematic_fqn: unlocked_fqn,
            refunded_materials,
        })
    }

    /// Serializes crafting state into `crafting.txt` format.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {}\n", self.schema_version);
        for (&skill, &level) in &self.skills {
            out.push_str(&format!("skill {} {}\n", skill.as_str(), level));
        }
        for fqn in &self.learned_schematics {
            out.push_str(&format!("learned {fqn}\n"));
        }
        for job in &self.active_queue {
            out.push_str(&format!(
                "queue {} | {} | {} | {} | {:.3} | {:.3} | {} | {}\n",
                job.job_id,
                job.kind.as_str(),
                job.target,
                job.companion_id,
                job.started_at_secs,
                job.duration_secs,
                job.quantity,
                job.influence_rank
            ));
        }
        out
    }

    /// Parses `crafting.txt` text into a [`CraftingState`].
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut state = Self::default();
        let mut seen_version = false;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("schema_version") {
                let trimmed = rest.trim().trim_start_matches('=').trim();
                let v = trimmed.parse::<u32>().map_err(|_| {
                    SaveError::Malformed(format!("invalid schema_version '{trimmed}'"))
                })?;
                if v == 0 || v > SCHEMA_VERSION {
                    return Err(SaveError::UnsupportedSchemaVersion(v));
                }
                state.schema_version = v;
                seen_version = true;
            } else if let Some(rest) = line.strip_prefix("skill ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return Err(SaveError::Malformed(format!("invalid skill line '{line}'")));
                }
                let skill = CrewSkill::from_str(parts[0]).ok_or_else(|| {
                    SaveError::Malformed(format!("unknown crew skill '{}'", parts[0]))
                })?;
                let level = parts[1].parse::<u16>().map_err(|_| {
                    SaveError::Malformed(format!("invalid skill level '{}'", parts[1]))
                })?;
                state.set_skill_level(skill, level);
            } else if let Some(rest) = line.strip_prefix("learned ") {
                let fqn = rest.trim();
                if !fqn.is_empty() {
                    state.learned_schematics.insert(fqn.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("queue ") {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if parts.len() != 8 {
                    return Err(SaveError::Malformed(format!("invalid queue line '{line}'")));
                }
                let job_id = parts[0]
                    .parse::<u64>()
                    .map_err(|_| SaveError::Malformed(format!("invalid job_id '{}'", parts[0])))?;
                let kind = CraftJobKind::from_str(parts[1]).ok_or_else(|| {
                    SaveError::Malformed(format!("invalid job kind '{}'", parts[1]))
                })?;
                let target = parts[2].to_string();
                let companion_id = parts[3].to_string();
                let started_at_secs = parts[4].parse::<f64>().map_err(|_| {
                    SaveError::Malformed(format!("invalid started_at_secs '{}'", parts[4]))
                })?;
                let duration_secs = parts[5].parse::<f32>().map_err(|_| {
                    SaveError::Malformed(format!("invalid duration_secs '{}'", parts[5]))
                })?;
                let quantity = parts[6].parse::<u32>().map_err(|_| {
                    SaveError::Malformed(format!("invalid quantity '{}'", parts[6]))
                })?;
                let influence_rank = parts[7].parse::<u8>().map_err(|_| {
                    SaveError::Malformed(format!("invalid influence_rank '{}'", parts[7]))
                })?;
                state.next_job_id = state.next_job_id.max(job_id.saturating_add(1));
                state.active_queue.push(QueuedCraftJob {
                    job_id,
                    kind,
                    target,
                    companion_id,
                    started_at_secs,
                    duration_secs,
                    quantity,
                    influence_rank,
                });
            }
        }

        if !seen_version && !text.trim().is_empty() {
            return Err(SaveError::Malformed(
                "missing schema_version in crafting.txt".to_string(),
            ));
        }

        Ok(state)
    }

    /// Atomically saves `saves/<char_id>/crafting.txt` via [`crate::save::atomic_write_str`].
    pub fn save(&self, settings_dir: &Path, char_id: &str) -> std::io::Result<()> {
        let path = crafting_path(settings_dir, char_id);
        atomic_write_str(&path, &self.to_text())
    }

    /// Loads `saves/<char_id>/crafting.txt`, returning default state if missing.
    pub fn load(settings_dir: &Path, char_id: &str) -> Result<Self, SaveError> {
        let path = crafting_path(settings_dir, char_id);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::from_text(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(SaveError::Malformed(err.to_string())),
        }
    }
}

/// Bounded LRU cache of raw `PBUK` bucket bytes so sequential scans never
/// pin unbounded bucket data in memory.
#[derive(Default)]
struct BoundedBucketCache {
    entries: HashMap<u64, Arc<[u8]>>,
    order: VecDeque<u64>,
}

impl BoundedBucketCache {
    fn get_or_read(&mut self, install: &Install, hash: u64) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.entries.get(&hash) {
            return Some(Arc::clone(bytes));
        }
        let raw = install.read_hash(hash)?.ok()?;
        let arc: Arc<[u8]> = raw.into_owned().into();
        if self.entries.len() >= MAX_CACHED_BUCKETS
            && let Some(evict) = self.order.pop_front()
        {
            self.entries.remove(&evict);
        }
        self.entries.insert(hash, Arc::clone(&arc));
        self.order.push_back(hash);
        Some(arc)
    }
}

fn discover_sources(install: &Install) -> (Vec<u64>, Vec<u64>) {
    let mut proto_hashes = Vec::new();
    let mut bucket_hashes = Vec::new();
    for hash in install.sweep_order() {
        let Some(Ok(head)) = install.read_hash_prefix(hash, 4) else {
            continue;
        };
        if &head[..] == prototype::MAGIC {
            proto_hashes.push(hash);
        } else if &head[..] == bucket::MAGIC {
            bucket_hashes.push(hash);
        }
    }
    (proto_hashes, bucket_hashes)
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn write_opt_u64(out: &mut Vec<u8>, v: Option<u64>) {
    match v {
        Some(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
        None => out.push(0),
    }
}

struct ByteReader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> ByteReader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let slice = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| format!("unexpected EOF at {}", self.at))?;
        self.at += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn opt_u64(&mut self) -> Result<Option<u64>, String> {
        match self.u8()? {
            0 => Ok(None),
            _ => Ok(Some(self.u64()?)),
        }
    }

    fn str(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_catalog::{ItemCatalogEntry, level_band};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(prefix: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("openhero_{prefix}_{}_{}", std::process::id(), seq));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn push_varint_u64(out: &mut Vec<u8>, v: u64) {
        if v < 0xc0 {
            out.push(v as u8);
        } else {
            let bytes = v.to_be_bytes();
            let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
            let slice = &bytes[first..];
            out.push(0xc7 + slice.len() as u8);
            out.extend_from_slice(slice);
        }
    }

    fn push_varint_i64(out: &mut Vec<u8>, v: i64) {
        if v >= 0 {
            push_varint_u64(out, v as u64);
        } else {
            let mag = v.wrapping_neg() as u64;
            let bytes = mag.to_be_bytes();
            let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
            let slice = &bytes[first..];
            out.push(0xbf + slice.len() as u8);
            out.extend_from_slice(slice);
        }
    }

    fn encode_stream(fields: &[(u64, u8, Vec<u8>)]) -> Vec<u8> {
        let mut sorted: Vec<_> = fields.to_vec();
        sorted.sort_by_key(|(id, _, _)| *id);
        let mut stream = Vec::new();
        stream.push(1); // class
        push_varint_u64(&mut stream, sorted.len() as u64);
        let mut prev_id = 0u64;
        for (id, kind, val_bytes) in sorted {
            push_varint_u64(&mut stream, id - prev_id);
            prev_id = id;
            stream.push(kind);
            stream.extend_from_slice(&val_bytes);
        }
        stream
    }

    fn enc_int(v: i64) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_i64(&mut b, v);
        b
    }

    fn enc_ref(v: u64) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_u64(&mut b, v);
        b
    }

    fn enc_bool(v: bool) -> Vec<u8> {
        vec![u8::from(v)]
    }

    fn enc_ref_int_map(entries: &[(u64, i64)]) -> Vec<u8> {
        let mut b = Vec::new();
        b.push(1); // key kind = Ref
        b.push(2); // val kind = Int
        push_varint_u64(&mut b, entries.len() as u64);
        push_varint_u64(&mut b, entries.len() as u64);
        for &(k, v) in entries {
            push_varint_u64(&mut b, k);
            push_varint_i64(&mut b, v);
        }
        b
    }

    fn make_item(
        id: u64,
        fqn: &str,
        level: u16,
        quality: u8,
        cat: ItemCategory,
    ) -> ItemCatalogEntry {
        ItemCatalogEntry {
            id,
            fqn: fqn.to_string(),
            level,
            quality,
            binding_rule: 0,
            value: 100,
            slot_types: Vec::new(),
            armor_spec: None,
            weapon_spec: None,
            appearance_spec: None,
            icon: String::new(),
            category: Some(cat),
            level_band: level_band(level),
            world_drop_eligible: true,
        }
    }

    fn scan_synthetic_schem(
        id: u64,
        fqn: &str,
        items: &ItemCatalog,
        fields: &[(u64, u8, Vec<u8>)],
    ) -> SchematicCatalogEntry {
        let stream = encode_stream(fields);
        let node = Node {
            id,
            name: fqn,
            raw: &stream,
            compressed: false,
            layout: Some((0, 0)),
        };
        scan_schematic_node(&node, items).unwrap()
    }

    #[test]
    fn schematic_catalog_construction_and_store_round_trip() {
        let mut items = ItemCatalog::default();
        items.insert_entry(make_item(
            1001,
            "itm.gen.craft.cybertech.earpiece_01.premium",
            15,
            3,
            ItemCategory::ModEnhancement,
        ));
        items.insert_entry(make_item(
            2001,
            "itm.craft.scavenging.metal_01",
            10,
            2,
            ItemCategory::CraftingMat,
        ));

        let entry = scan_synthetic_schem(
            9001,
            "schem.cybertech.earpiece_01.green",
            &items,
            &[
                (PRF_PROFESSION_REQ, 2, enc_int(4)),
                (PRF_PROFESSION_LEVEL_REQ, 2, enc_int(80)),
                (PRF_SCHEMATIC_ITEM_SPEC, 1, enc_ref(1001)),
                (PRF_SCHEMATIC_ITEM_NUMBER, 2, enc_int(1)),
                (PRF_SCHEMATIC_MATERIALS, 8, enc_ref_int_map(&[(2001, 4)])),
                (PRF_TRAINING_COST, 2, enc_int(250)),
                (PRF_SCHEMATIC_DEPRECATED, 3, enc_bool(false)),
            ],
        );

        let mut catalog = SchematicCatalog::default();
        catalog.insert_entry(entry);

        let store_dir = temp_dir("schem_store");
        let store = Store::at(&store_dir);
        let key = Key::for_profile(SCHEMATIC_CATALOG_STORE_KIND, "install-1", "default");
        store
            .put(SCHEMATIC_CATALOG_STORE_KIND, &key, &catalog.to_bytes())
            .unwrap();
        let loaded_bytes = store.get(SCHEMATIC_CATALOG_STORE_KIND, &key).unwrap();
        let loaded = SchematicCatalog::from_bytes(&loaded_bytes).unwrap();
        let _ = std::fs::remove_dir_all(&store_dir);

        let got = loaded.get(9001).unwrap();
        assert_eq!(got.skill, Some(CrewSkill::Cybertech));
        assert_eq!(got.level_required, 80);
        assert_eq!(got.grade, 2);
        assert_eq!(got.tier, CraftTier::Green);
        assert_eq!(got.output_item, Some(1001));
        assert_eq!(got.materials, vec![(2001, 4)]);
        assert_eq!(got.training_cost, 250);
        assert!(!got.deprecated);
    }

    #[test]
    fn reverse_engineering_matches_same_family_and_refunds_materials() {
        let mut items = ItemCatalog::default();
        items.insert_entry(make_item(
            101,
            "itm.armormech.chest_01.premium",
            20,
            3,
            ItemCategory::Armor,
        ));
        items.insert_entry(make_item(
            102,
            "itm.armormech.chest_01.prototype",
            20,
            4,
            ItemCategory::Armor,
        ));
        items.insert_entry(make_item(
            103,
            "itm.armormech.chest_01.artifact",
            20,
            5,
            ItemCategory::Armor,
        ));

        let mut catalog = SchematicCatalog::default();
        catalog.insert_entry(scan_synthetic_schem(
            1,
            "schem.armormech.chest_01.green",
            &items,
            &[
                (PRF_SCHEMATIC_ITEM_SPEC, 1, enc_ref(101)),
                (
                    PRF_SCHEMATIC_MATERIALS,
                    8,
                    enc_ref_int_map(&[(500, 5), (501, 1)]),
                ),
            ],
        ));
        catalog.insert_entry(scan_synthetic_schem(
            2,
            "schem.armormech.chest_01.blue",
            &items,
            &[(PRF_SCHEMATIC_ITEM_SPEC, 1, enc_ref(102))],
        ));
        catalog.insert_entry(scan_synthetic_schem(
            3,
            "schem.armormech.chest_01.purple",
            &items,
            &[(PRF_SCHEMATIC_ITEM_SPEC, 1, enc_ref(103))],
        ));

        let green_upgrades = catalog.reverse_engineer_upgrades(1);
        assert_eq!(green_upgrades.len(), 1);
        assert_eq!(green_upgrades[0].id, 2);

        let blue_upgrades = catalog.reverse_engineer_upgrades(2);
        assert_eq!(blue_upgrades.len(), 1);
        assert_eq!(blue_upgrades[0].id, 3);

        assert!(catalog.reverse_engineer_upgrades(3).is_empty());

        let rules = CraftingRules::default();
        let mut state = CraftingState::default();
        state.learn_schematic("schem.armormech.chest_01.green");

        let outcome = state
            .reverse_engineer_attempt(&catalog, 1, 0.10, &rules)
            .unwrap();
        assert_eq!(outcome.unlocked_schematic_id, Some(2));
        assert!(state.knows_schematic("schem.armormech.chest_01.blue"));
        assert_eq!(outcome.refunded_materials, vec![(500, 3), (501, 1)]);
    }

    #[test]
    fn craft_queue_timing_respects_influence_and_instant_craft() {
        let mut rules = CraftingRules::default();
        let base_secs = rules.craft_duration_secs(CraftTier::Green, 1, 1);
        let rank50_secs = rules.craft_duration_secs(CraftTier::Green, 1, 50);
        assert!(rank50_secs < base_secs);
        assert!((rank50_secs - 15.0).abs() < 0.01);

        let items = ItemCatalog::default();
        let schem = scan_synthetic_schem(
            42,
            "schem.biochem.medpac_01",
            &items,
            &[(PRF_PROFESSION_LEVEL_REQ, 2, enc_int(1))],
        );

        let mut state = CraftingState::default();
        let job_id = state.enqueue_schematic(&schem, "kira_carsen", 50, 2, 100.0, &rules);
        assert_eq!(state.active_queue.len(), 1);
        assert!(!state.active_queue[0].is_complete(120.0));
        assert!(state.active_queue[0].is_complete(130.0));

        let done = state.collect_completed(130.0);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].job_id, job_id);
        assert!(state.active_queue.is_empty());

        rules.instant_craft = true;
        state.enqueue_schematic(&schem, "kira_carsen", 1, 1, 200.0, &rules);
        assert!(state.active_queue[0].is_complete(200.0));
    }

    #[test]
    fn crew_missions_cover_all_gathering_and_mission_skills_grades_1_to_11() {
        let mut items = ItemCatalog::default();
        items.insert_entry(make_item(
            3001,
            "itm.craft.scavenging.desh",
            5,
            2,
            ItemCategory::CraftingMat,
        ));
        items.insert_entry(make_item(
            3002,
            "itm.gift.republic_memorabilia",
            72,
            3,
            ItemCategory::CompanionGift,
        ));

        let rules = CraftingRules::default();
        let missions = generate_crew_missions(&items, &rules);
        assert_eq!(missions.len(), 8 * 11 * 4);
        assert!(missions.iter().any(|m| {
            m.skill == CrewSkill::Scavenging && m.grade == 1 && m.reward_items.contains(&3001)
        }));
        assert!(missions.iter().any(|m| {
            m.skill == CrewSkill::Diplomacy && m.grade == 11 && m.reward_items.contains(&3002)
        }));
    }

    #[test]
    fn crafting_txt_round_trip_persistence() {
        let dir = temp_dir("crafting_save");
        let rules = CraftingRules::default();
        let items = ItemCatalog::default();
        let schem = scan_synthetic_schem(
            77,
            "schem.artifice.hilt_01",
            &items,
            &[(PRF_PROFESSION_LEVEL_REQ, 2, enc_int(1))],
        );

        let mut state = CraftingState::default();
        state.set_skill_level(CrewSkill::Artifice, 700);
        state.set_skill_level(CrewSkill::Archaeology, 420);
        state.learn_schematic("schem.artifice.hilt_01");
        state.enqueue_schematic(&schem, "t7_o1", 25, 1, 50.0, &rules);

        state.save(&dir, "char_1").unwrap();
        let loaded = CraftingState::load(&dir, "char_1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert_eq!(loaded.skill_level(CrewSkill::Artifice), 700);
        assert_eq!(loaded.skill_level(CrewSkill::Archaeology), 420);
        assert!(loaded.knows_schematic("schem.artifice.hilt_01"));
        assert_eq!(loaded.active_queue.len(), 1);
        assert_eq!(loaded.active_queue[0].target, "schem.artifice.hilt_01");
        assert_eq!(loaded.active_queue[0].companion_id, "t7_o1");
        assert_eq!(loaded.active_queue[0].influence_rank, 25);
    }

    #[test]
    fn rules_txt_parses_repository_file() {
        let rules_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("data/crafting/rules.txt");
        let rules = CraftingRules::load(&rules_path);
        assert!(!rules.instant_craft);
        assert_eq!(rules.influence_max_rank, 50);
        assert!((rules.re_chance_green_to_blue - 0.20).abs() < 1e-6);
        assert!((rules.gathering_respawn_secs - 180.0).abs() < 1e-6);
    }
}
