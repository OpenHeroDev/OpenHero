//! Dynamic player classes, advanced classes, and disciplines loaded from
//! `class.*` and `dis.*` GOM objects and the install's string tables.

use std::collections::{BTreeMap, HashMap};

use fmt_swtor::gom::known::{AdvancedClassRequirement, ClassRecord, DisciplineRecord};
use fmt_swtor::stb;
use tor_vfs::Install;

use swtor_world::catalog::PrototypeCatalog;

/// A playable base story class (such as Jedi Knight or Imperial Agent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseClass {
    pub id: u64,
    pub fqn: String,
    pub key: String,
    pub display_name: String,
    pub prefer_ranged: bool,
}

/// An advanced class (such as Guardian, Sentinel, or Vanguard).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancedClass {
    pub id: u64,
    pub fqn: String,
    pub key: String,
    pub display_name: String,
    pub story_class_id: u64,
    pub story_class_key: String,
    pub pool_package_id: Option<u64>,
    pub weapon_lockbox: Option<String>,
    pub is_tank: bool,
    pub is_healer: bool,
    pub is_dps: bool,
    /// The id of the advanced class with the same kit on the other faction.
    pub mirror_advanced_class_id: Option<u64>,
    /// The key of that mirror advanced class, such as `mercenary` for
    /// `commando`. It is empty when the mirror is not in the roster.
    pub mirror_advanced_class_key: String,
    /// The picture path the character sheet shows for this advanced class.
    pub class_image: Option<String>,
    /// The story classes that may take this advanced class as a combat
    /// style, and the legacy unlock each one needs, if any.
    pub requirements: Vec<AdvancedClassRequirement>,
}

/// One of the 48 playable disciplines loaded from `dis.*` GOM records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discipline {
    pub id: u64,
    pub fqn: String,
    pub key: String,
    pub display_name: String,
    pub tab_name: String,
    pub ui_icon: Option<String>,
    pub role: Option<i64>,
    pub ability_package_ids: Vec<u64>,
    pub is_ranged: bool,
    pub uses_tech: bool,
    /// The `apc.*` package that holds the discipline's utility abilities.
    pub utility_package_id: Option<u64>,
    /// The three utility bits offered at each choice level, keyed by level.
    pub unlock_level_to_utility_choices: BTreeMap<i64, Vec<i64>>,
    /// The ability that each utility bit grants.
    pub utility_bit_to_unlocked_asset: BTreeMap<i64, u64>,
    /// The utility bit for each granted ability.
    pub unlocked_asset_to_utility_bit: BTreeMap<u64, i64>,
    /// The level at which each utility bit can be chosen.
    pub utility_bit_to_unlock_level: BTreeMap<i64, i64>,
    /// The utility bit used at each choice level when the player has not
    /// picked one.
    pub unlock_level_to_default_utility_bit: BTreeMap<i64, i64>,
    /// The abilities this discipline upgrades.
    pub upgraded_ability_ids: Vec<u64>,
    /// The secondary role. It uses the same values as `role`, where 2 is
    /// healer, 3 is tank and 4 is damage.
    pub off_role: Option<i64>,
    /// The string table id of the role description.
    pub role_details_id: Option<u64>,
}

/// Complete class and discipline roster read dynamically from the install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassRoster {
    pub base_classes: Vec<BaseClass>,
    pub advanced_classes: Vec<AdvancedClass>,
    pub disciplines: Vec<Discipline>,
}

const CLASS_STRING_TABLES: &[&str] = &[
    "class",
    "dis",
    "chr",
    "chr.class",
    "pc.class",
    "sys.class",
    "gui.charactercreation",
    "gui.characterdetails",
    "gui.disciplines",
    "gui.tooltips",
];

fn load_string_tables(install: &Install, lang: &str) -> HashMap<u64, String> {
    let mut map = HashMap::new();
    for t in CLASS_STRING_TABLES {
        let Some(Ok(bytes)) = install.read(&stb::path(lang, t)) else {
            continue;
        };
        let Ok(entries) = stb::read(&bytes) else {
            continue;
        };
        for entry in entries {
            if !entry.text.trim().is_empty() {
                map.entry(entry.id)
                    .or_insert_with(|| entry.text.to_string());
                // Also index by base id (low 32 bits cleared) if not already set.
                let base = entry.id & !0xffff_ffff;
                if base != entry.id {
                    map.entry(base).or_insert_with(|| entry.text.to_string());
                }
            }
        }
    }
    map
}

fn lookup_name(tables: &HashMap<u64, String>, id: Option<i64>) -> Option<String> {
    let id = u64::try_from(id?).ok()?;
    tables
        .get(&id)
        .or_else(|| tables.get(&(id & !0xffff_ffff)))
        .cloned()
}

fn fallback_title(key: &str) -> String {
    key.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl ClassRoster {
    /// Reads every playable base class, advanced class, and discipline from
    /// the GOM catalog and resolves their display names in `lang`.
    pub fn load(install: &Install, catalog: &PrototypeCatalog, lang: &str) -> Self {
        let tables = load_string_tables(install, lang);
        let mut class_records: HashMap<u64, (String, ClassRecord)> = HashMap::new();
        let mut story_ids: Vec<u64> = Vec::new();
        let mut adv_ids: Vec<u64> = Vec::new();

        for (id, name, fields) in catalog.records_starting_with(install, "class.") {
            let rec = ClassRecord::from_fields(&fields);
            if let Some(story_id) = rec.default_story_class_id
                && rec.advanced_name_id.is_some()
            {
                adv_ids.push(id);
                if !story_ids.contains(&story_id) {
                    story_ids.push(story_id);
                }
            }
            class_records.insert(id, (name, rec));
        }

        let mut base_classes: Vec<BaseClass> = story_ids
            .iter()
            .filter_map(|id| {
                let (fqn, rec) = class_records.get(id)?;
                let key = fqn.rsplit('.').next().unwrap_or(fqn).to_string();
                let display_name = lookup_name(&tables, rec.name_id)
                    .or_else(|| rec.name.clone().filter(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| fallback_title(&key));
                Some(BaseClass {
                    id: *id,
                    fqn: fqn.clone(),
                    key,
                    display_name,
                    prefer_ranged: rec.prefer_ranged,
                })
            })
            .collect();
        base_classes.sort_by(|a, b| a.key.cmp(&b.key));

        let story_key_by_id: HashMap<u64, String> =
            base_classes.iter().map(|c| (c.id, c.key.clone())).collect();

        let mut advanced_classes: Vec<AdvancedClass> = adv_ids
            .iter()
            .filter_map(|id| {
                let (fqn, rec) = class_records.get(id)?;
                let story_class_id = rec.default_story_class_id?;
                let key = fqn.rsplit('.').next().unwrap_or(fqn).to_string();
                let display_name = lookup_name(&tables, rec.advanced_name_id)
                    .or_else(|| lookup_name(&tables, rec.name_id))
                    .or_else(|| {
                        rec.public_name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(fallback_title)
                    })
                    .unwrap_or_else(|| fallback_title(&key));
                let story_class_key = story_key_by_id
                    .get(&story_class_id)
                    .cloned()
                    .unwrap_or_default();
                Some(AdvancedClass {
                    id: *id,
                    fqn: fqn.clone(),
                    key,
                    display_name,
                    story_class_id,
                    story_class_key,
                    pool_package_id: rec.pool_package_id,
                    weapon_lockbox: rec.weapon_lockbox.clone(),
                    is_tank: rec.is_tank,
                    is_healer: rec.is_healer,
                    is_dps: rec.is_dps,
                    mirror_advanced_class_id: rec.mirror_advanced_class_id,
                    mirror_advanced_class_key: String::new(),
                    class_image: rec.class_image.clone(),
                    requirements: rec.requirements.clone(),
                })
            })
            .collect();
        advanced_classes.sort_by(|a, b| a.key.cmp(&b.key));
        let advanced_key_by_id: HashMap<u64, String> = advanced_classes
            .iter()
            .map(|a| (a.id, a.key.clone()))
            .collect();
        for advanced in &mut advanced_classes {
            if let Some(key) = advanced
                .mirror_advanced_class_id
                .and_then(|id| advanced_key_by_id.get(&id))
            {
                advanced.mirror_advanced_class_key = key.clone();
            }
        }

        let mut disciplines: Vec<Discipline> = catalog
            .records_starting_with(install, "dis.")
            .into_iter()
            .map(|(id, name, fields)| {
                let rec = DisciplineRecord::from_fields(&fields);
                let key = name.rsplit('.').next().unwrap_or(&name).to_string();
                let display_name =
                    lookup_name(&tables, rec.name_id).unwrap_or_else(|| fallback_title(&key));
                let tab_name = lookup_name(&tables, rec.tab_name_id).unwrap_or_default();
                Discipline {
                    id,
                    fqn: name,
                    key,
                    display_name,
                    tab_name,
                    ui_icon: rec.ui_icon,
                    role: rec.role,
                    ability_package_ids: rec.package_ids,
                    is_ranged: rec.is_ranged,
                    uses_tech: rec.uses_tech,
                    utility_package_id: rec.utility_package_id,
                    unlock_level_to_utility_choices: rec.unlock_level_to_utility_choices,
                    utility_bit_to_unlocked_asset: rec.utility_bit_to_unlocked_asset,
                    unlocked_asset_to_utility_bit: rec.unlocked_asset_to_utility_bit,
                    utility_bit_to_unlock_level: rec.utility_bit_to_unlock_level,
                    unlock_level_to_default_utility_bit: rec.unlock_level_to_default_utility_bit,
                    upgraded_ability_ids: rec.upgraded_ability_ids,
                    off_role: rec.off_role,
                    role_details_id: rec.role_details_id,
                }
            })
            .collect();
        disciplines.sort_by(|a, b| a.fqn.cmp(&b.fqn));

        Self {
            base_classes,
            advanced_classes,
            disciplines,
        }
    }

    /// Maps an options/loadout base class key (`jedi_consular`, `sith_inquisitor`,
    /// `agent`) to the install's story class key (`jedi_wizard`, `sith_sorcerer`, `spy`).
    pub fn roster_story_key(key: &str) -> &str {
        match key {
            "jedi_consular" => "jedi_wizard",
            "sith_inquisitor" => "sith_sorcerer",
            "agent" => "spy",
            other => other,
        }
    }

    /// Maps an install story class key (`jedi_wizard`, `sith_sorcerer`, `spy`)
    /// to the options/loadout base class key (`jedi_consular`, `sith_inquisitor`, `agent`).
    pub fn options_story_key(key: &str) -> &str {
        match key {
            "jedi_wizard" => "jedi_consular",
            "sith_sorcerer" => "sith_inquisitor",
            "spy" => "agent",
            other => other,
        }
    }

    /// Maps an install advanced class key (`force_wizard`) to the options/combat-style
    /// key (`sage`).
    pub fn options_advanced_key(key: &str) -> &str {
        match key {
            "force_wizard" => "sage",
            other => other,
        }
    }

    /// Maps an options/combat-style advanced class key (`sage`) to the install
    /// advanced class key (`force_wizard`).
    pub fn roster_advanced_key(key: &str) -> &str {
        match key {
            "sage" => "force_wizard",
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_title_formats_snake_case() {
        assert_eq!(fallback_title("jedi_knight"), "Jedi Knight");
        assert_eq!(fallback_title("bounty_hunter"), "Bounty Hunter");
    }

    #[test]
    #[ignore]
    fn loads_real_class_roster_from_install() {
        let root = Install::find().expect("no install");
        let install = Install::open(&root).expect("open install");
        let catalog = PrototypeCatalog::new(&install);
        let roster = ClassRoster::load(&install, &catalog, "en-us");
        assert_eq!(roster.base_classes.len(), 8);
        assert_eq!(roster.advanced_classes.len(), 16);
        assert_eq!(roster.disciplines.len(), 48);
        assert!(
            roster
                .base_classes
                .iter()
                .any(|c| c.key == "jedi_wizard" && c.display_name == "Jedi Consular")
        );
        assert!(
            roster
                .advanced_classes
                .iter()
                .any(|a| a.key == "specialist" && a.display_name == "Vanguard")
        );
        let commando = roster
            .advanced_classes
            .iter()
            .find(|a| a.key == "commando")
            .expect("commando");
        assert_eq!(commando.mirror_advanced_class_key, "mercenary");
        assert_eq!(
            commando.class_image.as_deref(),
            Some("characterdetails/disc_commando")
        );
        assert_eq!(commando.requirements.len(), 4);
        assert!(
            roster
                .advanced_classes
                .iter()
                .all(|a| !a.mirror_advanced_class_key.is_empty())
        );
        for d in &roster.disciplines {
            assert!(d.utility_package_id.is_some(), "{}", d.fqn);
            assert_eq!(d.unlock_level_to_utility_choices.len(), 8, "{}", d.fqn);
            assert_eq!(d.utility_bit_to_unlocked_asset.len(), 24, "{}", d.fqn);
            assert_eq!(d.unlocked_asset_to_utility_bit.len(), 24, "{}", d.fqn);
            assert_eq!(d.utility_bit_to_unlock_level.len(), 24, "{}", d.fqn);
            assert_eq!(d.unlock_level_to_default_utility_bit.len(), 8, "{}", d.fqn);
            assert_eq!(d.upgraded_ability_ids.len(), 1, "{}", d.fqn);
            assert!(matches!(d.off_role, Some(2..=4)), "{}", d.fqn);
            assert!(d.role_details_id.is_some(), "{}", d.fqn);
        }
    }
}
