//! The played combat style and discipline as the HUD asks for them, from
//! the install's `class.pc.advanced.*` and `dis.*` records:
//! `getsActiveDisciplineInfo` (id, name, icon), the COMBAT STYLE tab's
//! styles (`getsAvailableCombatStyles`) and disciplines
//! (`getsDisciplineSelectionInfoByAdvancedClass`), and the Loadouts tab's
//! list (`getsPlayerLoadouts`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use flash_hud::Value;

/// A `dis.*` record's short line ("Tank + Melee"), into `str/gui/disciplines`.
const DIS_LINE: u64 = 0x4000_0044_b8f3_9070;

/// What the install says about the classes, read once.
struct Data {
    roster: swtor_world::classes::ClassRoster,
    /// Each discipline's short line, by its record name.
    lines: HashMap<String, String>,
}

static DATA: OnceLock<Data> = OnceLock::new();
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The install's classes and disciplines, read once on a thread of its own
/// so no frame waits for it; `None` until read.
fn data(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
) -> Option<&'static Data> {
    if let Some(d) = DATA.get() {
        return Some(d);
    }
    if !STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let (install, catalog) = (install.clone(), catalog.clone());
        std::thread::spawn(move || {
            let roster = swtor_world::classes::ClassRoster::load(&install, &catalog, "en-us");
            let mut strings = HashMap::new();
            if let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path("en-us", "gui.disciplines"))
                && let Ok(entries) = fmt_swtor::stb::read(&bytes)
            {
                for e in entries {
                    strings.insert(e.id, e.text.to_string());
                }
            }
            let mut lines = HashMap::new();
            for (_, name, fields) in catalog.records_starting_with(&install, "dis.") {
                use fmt_swtor::gom::fields::Value as V;
                let id = fields.fields.iter().find_map(|f| match (f.id, &f.value) {
                    (DIS_LINE, V::Ref(id) | V::Ref2(id)) => Some(*id),
                    (DIS_LINE, V::Int(id)) => Some(*id as u64),
                    _ => None,
                });
                if let Some(line) = id.and_then(|id| strings.get(&id)) {
                    lines.insert(name, line.clone());
                }
            }
            let _ = DATA.set(Data { roster, lines });
        });
    }
    None
}

/// `getsActiveDisciplineInfo`' answer for the discipline `advanced`/`key`
/// (the play settings' choice): `[id, name, icon]`, as `VariablesPlayer`
/// reads it into `charDisciplineID`, `charDisciplineTitle` and
/// `charDisciplineImage`. `None` while the install is still being read.
pub(super) fn active_info(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    advanced: &str,
    key: &str,
) -> Option<Value> {
    let data = data(install, catalog)?;
    let fqn = swtor_world::conditions::discipline_record(advanced, key);
    let d = data.roster.disciplines.iter().find(|d| d.fqn == fqn)?;
    Some(Value::List(vec![
        Value::Number(d.id as f64),
        Value::String(d.display_name.clone()),
        Value::String(d.ui_icon.clone().unwrap_or_default()),
    ]))
}

/// The class roster once its background read has finished.
pub(super) fn roster(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
) -> Option<&'static swtor_world::classes::ClassRoster> {
    data(install, catalog).map(|d| &d.roster)
}

/// The story class key a loadout key names (`jedi_wizard` for
/// `jedi_consular`), as `ClassRoster` keeps it.
fn story_class_key(class: &str) -> &str {
    match class {
        "jedi_consular" => "jedi_wizard",
        "sith_inquisitor" => "sith_sorcerer",
        "agent" => "spy",
        other => other,
    }
}

/// An advanced class's install name as the options use it: the Sage's
/// record is `force_wizard`.
fn style_key(roster_key: &str) -> &str {
    match roster_key {
        "force_wizard" => "sage",
        other => other,
    }
}

/// The advanced class record the options call `style`.
pub(super) fn advanced_for_style<'a>(
    roster: &'a swtor_world::classes::ClassRoster,
    style: &str,
) -> Option<&'a swtor_world::classes::AdvancedClass> {
    roster
        .advanced_classes
        .iter()
        .find(|a| style_key(a.key.as_str()) == style)
}

/// The combat styles a class's origin can fight as: its faction's four
/// Force or four tech styles (`input::options` keys), its own two first,
/// read from the install's class roster.
pub(super) fn styles_of<'a>(
    roster: &'a swtor_world::classes::ClassRoster,
    class: &str,
) -> Vec<&'a str> {
    const GROUPS: [[&str; 2]; 4] = [
        ["jedi_knight", "jedi_consular"],
        ["trooper", "smuggler"],
        ["sith_warrior", "sith_inquisitor"],
        ["bounty_hunter", "agent"],
    ];
    let Some(group) = GROUPS.iter().find(|g| g.contains(&class)) else {
        return Vec::new();
    };
    let mut classes = vec![class];
    classes.extend(group.iter().copied().filter(|c| *c != class));
    let mut out: Vec<&str> = Vec::new();
    for c in classes {
        let story = story_class_key(c);
        let mut keys: Vec<&str> = roster
            .advanced_classes
            .iter()
            .filter(|a| a.story_class_key == story)
            .map(|a| style_key(a.key.as_str()))
            .collect();
        keys.sort_unstable();
        for key in keys {
            if !out.contains(&key) {
                out.push(key);
            }
        }
    }
    out
}

/// A combat style's `class.pc.advanced.*` record name: the Sage's is
/// `force_wizard`.
fn record_key(advanced: &str) -> &str {
    match advanced {
        "sage" => "force_wizard",
        other => other,
    }
}

/// The movie's number for a combat style (`HSLEnums.CHR_ADV_MAP`), by its
/// install key.
fn style_number(advanced: &str) -> Option<f64> {
    Some(match advanced {
        "assassin" => 1.0,
        "sorcerer" => 2.0,
        "shadow" => 4.0,
        "sage" => 5.0,
        "sentinel" => 7.0,
        "guardian" => 8.0,
        "marauder" => 10.0,
        "juggernaut" => 11.0,
        "gunslinger" => 13.0,
        "scoundrel" => 14.0,
        "sniper" => 16.0,
        "operative" => 17.0,
        "mercenary" => 19.0,
        "powertech" => 20.0,
        "commando" => 22.0,
        "specialist" => 23.0,
        _ => return None,
    })
}

/// The COMBAT STYLE tab's answers for a character of `class` fighting as
/// `chosen`: `getsAvailableCombatStyles` (the second style's unlock state
/// and its reason, then each style's id, name, icon, description and
/// number; `None` when `class` cannot take `chosen`'s style), the active style's record id (`VariablesPlayer.advClassId`),
/// and each style's `getsDisciplineSelectionInfoByAdvancedClass` (each
/// discipline's id, name, icon, role, short line and long description).
/// `None` while the install is still being read.
pub(super) struct CombatStyles {
    pub styles: Value,
    pub active: f64,
    pub disciplines: Vec<(f64, Value)>,
}

pub(super) fn combat_styles(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    class: &str,
    chosen: input::options::Discipline,
) -> Option<CombatStyles> {
    /// `ADVCLASS_UNLOCKSTATE_UNMET`: a second style is not open yet.
    const SECOND_STYLE_UNMET: f64 = 2.0;
    let data = data(install, catalog)?;
    let mut styles = vec![
        Value::Number(SECOND_STYLE_UNMET),
        Value::String(String::new()),
    ];
    let mut disciplines = Vec::new();
    let mut active = 0.0;
    // The character fights as one style: the tab lists it, and its second
    // slot shows locked until a second style is earned.
    for key in styles_of(&data.roster, class)
        .into_iter()
        .filter(|key| *key == chosen.advanced)
    {
        let Some(style) = advanced_for_style(&data.roster, key).filter(|a| {
            a.fqn == format!("class.pc.advanced.{}", record_key(key))
        }) else {
            continue;
        };
        let Some(number) = style_number(key) else {
            continue;
        };
        let id = style.id as f64;
        if key == chosen.advanced {
            active = id;
        }
        styles.extend([
            Value::Number(id),
            Value::String(style.display_name.clone()),
            Value::String(style.display_name.to_ascii_lowercase()),
            Value::String(String::new()),
            Value::Number(number),
        ]);
        let prefix = format!("dis.{key}.");
        let mut list: Vec<_> = data
            .roster
            .disciplines
            .iter()
            .filter(|d| d.fqn.starts_with(&prefix))
            .collect();
        // Tanks, then healers, then damage, as the game lists them.
        list.sort_by_key(|d| match d.role {
            Some(3) => 0,
            Some(2) => 1,
            _ => 2,
        });
        let mut out = Vec::new();
        for d in list {
            out.extend([
                Value::Number(d.id as f64),
                Value::String(d.display_name.clone()),
                Value::String(d.ui_icon.clone().unwrap_or_default()),
                Value::Number(d.role.unwrap_or(4) as f64),
                Value::String(data.lines.get(&d.fqn).cloned().unwrap_or_default()),
                Value::String(String::new()),
            ]);
        }
        disciplines.push((id, Value::List(out)));
    }
    (active != 0.0).then_some(CombatStyles {
        styles: Value::List(styles),
        active,
        disciplines,
    })
}

/// The Ability Tree's answers for the discipline the character plays as:
/// `getsDisciplineChoices` (per unlock tier: its level, the chosen choice's
/// asset, then the three offered assets), `getsDisciplineUtilityInfo` (each
/// offered utility's asset and unlock level) and
/// `getsDisciplineProgressionTreeInfo` (each ability the discipline's own
/// package teaches and its level). Each answer is keyed by the discipline's
/// record id, which the movie passes to the getter. `None` while the
/// install is still being read.
pub(super) fn ability_tree_answers(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    advanced: &str,
    key: &str,
    slots: &[u8; 8],
) -> Option<Vec<(String, Value)>> {
    let data = data(install, catalog)?;
    let fqn = swtor_world::conditions::discipline_record(advanced, key);
    let d = data.roster.disciplines.iter().find(|d| d.fqn == fqn)?;
    let id = d.id;
    let asset = |bit: i64| -> f64 {
        d.utility_bit_to_unlocked_asset
            .get(&bit)
            .copied()
            .unwrap_or(0) as f64
    };
    let mut out = Vec::new();
    let mut choices = Vec::new();
    for (tier, (level, bits)) in d.unlock_level_to_utility_choices.iter().enumerate() {
        let slot = usize::from(slots.get(tier).copied().unwrap_or(u8::MAX));
        let chosen = if slot < bits.len() {
            bits[slot]
        } else {
            d.unlock_level_to_default_utility_bit
                .get(level)
                .copied()
                .unwrap_or_else(|| bits.first().copied().unwrap_or(0))
        };
        choices.push(Value::Number(*level as f64));
        choices.push(Value::Number(asset(chosen)));
        for i in 0..3 {
            let bit = bits.get(i).copied().unwrap_or(0);
            choices.push(Value::Number(asset(bit)));
        }
    }
    out.push((format!("getsDisciplineChoices:{id}"), Value::List(choices)));
    let mut utility = Vec::new();
    for (level, bits) in &d.unlock_level_to_utility_choices {
        for bit in bits {
            if let Some(a) = d.utility_bit_to_unlocked_asset.get(bit) {
                utility.push(Value::Number(*a as f64));
                utility.push(Value::Number(*level as f64));
            }
        }
    }
    out.push((
        format!("getsDisciplineUtilityInfo:{id}"),
        Value::List(utility),
    ));
    let mut progression = Vec::new();
    for package in &d.ability_package_ids {
        let Ok((_, fields)) = catalog.fields_and_name_by_id(install, *package) else {
            continue;
        };
        for e in swtor_world::loadout::entries(&fields) {
            if let Some(level) = e.level {
                progression.push(Value::Number(e.id as f64));
                progression.push(Value::Number(level as f64));
            }
        }
    }
    out.push((
        format!("getsDisciplineProgressionTreeInfo:{id}"),
        Value::List(progression),
    ));
    out.push((
        format!("getsDisciplineTreeLevels:{id}"),
        Value::List(vec![Value::String(d.display_name.clone())]),
    ));
    Some(out)
}

/// `getsDisciplineModifyStatus`' answer: the status of each change (the
/// discipline, its utilities, its combat style) and the error text for one
/// that cannot be made. Every entry is `DISMODIFYSTATUS_OK` (2) with an
/// empty message, because OpenHero allows each change at once. The movie
/// reads it into `VariablesPlayer.parseDisciplineModifyStatus`, six values
/// in this order.
pub(super) fn modify_status_answer() -> Value {
    const DISMODIFYSTATUS_OK: f64 = 2.0;
    Value::List(vec![
        Value::Number(DISMODIFYSTATUS_OK),
        Value::String(String::new()),
        Value::Number(DISMODIFYSTATUS_OK),
        Value::String(String::new()),
        Value::Number(DISMODIFYSTATUS_OK),
        Value::String(String::new()),
    ])
}

/// `getsDisciplineAbandonCost`' answer: 0 credits. Changing the discipline
/// and the combat style costs nothing in OpenHero. The movie compares the
/// number with the player's money (`VariablesPlayer.canAfford`).
pub(super) fn abandon_cost_answer() -> Value {
    Value::Number(0.0)
}

/// `getsPlayerLoadoutDisciplineUtilities`' answer for the discipline the
/// character plays as: each picked utility's asset id and its unlock level,
/// as flat pairs. The Loadouts tab reads the same pair shape as
/// `getsDisciplineUtilityInfo`, one entry per unlock tier in the game's
/// default choice when the player has not picked one.
pub(super) fn loadout_utilities_answer(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    advanced: &str,
    key: &str,
    slots: &[u8; 8],
) -> Option<Value> {
    let data = data(install, catalog)?;
    let fqn = swtor_world::conditions::discipline_record(advanced, key);
    let d = data.roster.disciplines.iter().find(|d| d.fqn == fqn)?;
    let mut out = Vec::new();
    for (tier, (level, bits)) in d.unlock_level_to_utility_choices.iter().enumerate() {
        let slot = usize::from(slots.get(tier).copied().unwrap_or(u8::MAX));
        let bit = if slot < bits.len() {
            bits[slot]
        } else {
            d.unlock_level_to_default_utility_bit
                .get(level)
                .copied()
                .unwrap_or_else(|| bits.first().copied().unwrap_or(0))
        };
        if let Some(asset) = d.utility_bit_to_unlocked_asset.get(&bit) {
            out.push(Value::Number(*asset as f64));
            out.push(Value::Number(*level as f64));
        }
    }
    Some(Value::List(out))
}

/// `getsDisciplineWindowInfo`' answer. The wrapper exists in the shared
/// movie classes, but no dumped movie calls it, so its shape is unverified;
/// an empty list is a safe array.
pub(super) fn window_info_answer() -> Value {
    Value::List(Vec::new())
}

/// The Ability Tree's unlock tier and choice slot that grant `asset` at
/// `level`, for the discipline `advanced`/`key`. `None` when the install is
/// not read yet, the discipline has no such choice, or the asset is not one
/// of that tier's three.
pub(super) fn choice_slot(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    advanced: &str,
    key: &str,
    asset: u64,
    level: i64,
) -> Option<(usize, u8)> {
    let data = data(install, catalog)?;
    let fqn = swtor_world::conditions::discipline_record(advanced, key);
    let d = data.roster.disciplines.iter().find(|d| d.fqn == fqn)?;
    let (tier, (_, bits)) = d
        .unlock_level_to_utility_choices
        .iter()
        .enumerate()
        .find(|(_, (l, _))| **l == level)?;
    let slot = bits.iter().position(|bit| {
        d.utility_bit_to_unlocked_asset.get(bit).copied() == Some(asset)
    })?;
    (slot < 3).then_some((tier, slot as u8))
}

/// The options list's place of the discipline with record id `id`, among
/// `loadout`'s six choices. `None` while the install is still being read or
/// when no choice matches.
pub(super) fn discipline_index_by_id(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    loadout: usize,
    id: u64,
) -> Option<usize> {
    let data = data(install, catalog)?;
    let d = data.roster.disciplines.iter().find(|d| d.id == id)?;
    let class = input::options::LOADOUTS.get(loadout)?.0;
    input::options::disciplines_of(class)
        .iter()
        .position(|o| swtor_world::conditions::discipline_record(o.advanced, o.key) == d.fqn)
}

/// The Loadouts tab's slots (its list shows ten), and how many of them a
/// character has open before any are bought or earned.
const LOADOUT_SLOTS: usize = 10;
const OPEN_SLOTS: usize = 4;

/// `getsPlayerLoadouts`' answer: the active loadout's number, then each
/// slot's twelve fields as the Loadouts tab's list reads them (number,
/// state, name, -, combat style, its icon, -, discipline, its place among
/// the style's disciplines from 1, stat, item rating, missing gear). The
/// game keeps one loadout, the play settings' kit; the other open slots
/// are free to create, the rest locked.
pub(super) fn loadouts_answer(chosen: input::options::Discipline, item_rating: u32) -> Value {
    const VALID: f64 = 1.0;
    const LOCKED: f64 = 3.0;
    const EMPTY_CREATE: f64 = 4.0;
    let place = input::options::DISCIPLINES
        .iter()
        .find_map(|list| {
            let style: Vec<_> = list
                .iter()
                .filter(|d| d.advanced == chosen.advanced)
                .collect();
            style.iter().position(|d| d.key == chosen.key)
        })
        .unwrap_or(0);
    let mut out = vec![Value::Number(1.0)];
    for slot in 1..=LOADOUT_SLOTS {
        let used = slot == 1;
        let text = |s: &str| Value::String(if used { s.to_string() } else { String::new() });
        out.extend([
            Value::Number(slot as f64),
            Value::Number(if used {
                VALID
            } else if slot <= OPEN_SLOTS {
                EMPTY_CREATE
            } else {
                LOCKED
            }),
            text(&format!("Loadout {slot}")),
            Value::String(String::new()),
            text(chosen.advanced_name),
            text(&chosen.advanced_name.to_ascii_lowercase()),
            Value::String(String::new()),
            text(chosen.name),
            Value::Number(if used { place as f64 + 1.0 } else { 0.0 }),
            Value::String(String::new()),
            text(&item_rating.to_string()),
            Value::Bool(false),
        ]);
    }
    Value::List(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advanced_class(key: &str, story: &str) -> swtor_world::classes::AdvancedClass {
        swtor_world::classes::AdvancedClass {
            id: 0,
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
        }
    }

    #[test]
    fn an_origin_offers_its_factions_four_styles_its_own_first() {
        let roster = swtor_world::classes::ClassRoster {
            base_classes: vec![],
            disciplines: vec![],
            advanced_classes: vec![
                advanced_class("guardian", "jedi_knight"),
                advanced_class("sentinel", "jedi_knight"),
                advanced_class("force_wizard", "jedi_wizard"),
                advanced_class("shadow", "jedi_wizard"),
                advanced_class("commando", "trooper"),
                advanced_class("specialist", "trooper"),
                advanced_class("gunslinger", "smuggler"),
                advanced_class("scoundrel", "smuggler"),
                advanced_class("juggernaut", "sith_warrior"),
                advanced_class("marauder", "sith_warrior"),
                advanced_class("sorcerer", "sith_sorcerer"),
                advanced_class("assassin", "sith_sorcerer"),
                advanced_class("powertech", "bounty_hunter"),
                advanced_class("mercenary", "bounty_hunter"),
                advanced_class("operative", "spy"),
                advanced_class("sniper", "spy"),
            ],
        };
        assert_eq!(
            styles_of(&roster, "jedi_knight"),
            ["guardian", "sentinel", "sage", "shadow"]
        );
        assert_eq!(styles_of(&roster, "agent").len(), 4);
        for class in ["trooper", "sith_inquisitor", "bounty_hunter", "smuggler"] {
            for key in styles_of(&roster, class) {
                assert!(style_number(key).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn modify_status_allows_each_change_and_abandon_is_free() {
        let Value::List(v) = modify_status_answer() else {
            panic!("not a list");
        };
        assert_eq!(v.len(), 6);
        assert_eq!(v[0], Value::Number(2.0));
        assert_eq!(v[1], Value::String(String::new()));
        assert_eq!(abandon_cost_answer(), Value::Number(0.0));
        assert_eq!(window_info_answer(), Value::List(Vec::new()));
    }

    #[test]
    fn loadouts_list_the_kit_first_then_free_slots() {
        let chosen = input::options::DISCIPLINES[0][4];
        let Value::List(v) = loadouts_answer(chosen, 12) else {
            panic!("not a list");
        };
        assert_eq!(v.len(), 1 + 12 * LOADOUT_SLOTS);
        assert_eq!(v[0], Value::Number(1.0));
        assert_eq!(v[3], Value::String("Loadout 1".into()));
        assert_eq!(v[5], Value::String("Sentinel".into()));
        assert_eq!(v[8], Value::String("Concentration".into()));
        assert_eq!(v[9], Value::Number(2.0));
        assert_eq!(v[13 + 1], Value::Number(4.0));
        assert_eq!(v[1 + 12 * OPEN_SLOTS + 1], Value::Number(3.0));
    }
}
