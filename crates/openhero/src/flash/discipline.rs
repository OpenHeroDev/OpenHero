//! The played combat style and discipline as the HUD asks for them, from
//! the install's `class.pc.advanced.*` and `dis.*` records:
//! `getsActiveDisciplineInfo` (id, name, icon), the COMBAT STYLE tab's
//! styles (`getsAvailableCombatStyles`) and disciplines
//! (`getsDisciplineSelectionInfoByAdvancedClass`), and the Loadouts tab's
//! list (`getsPlayerLoadouts`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use bevy::prelude::*;
use flash_hud::Value;
use viewer_area::hydra_runner::character_requests::{self, CharacterRequest};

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
            swtor_world::arsenal::register_roster(&roster);
            register_options_roster(&roster);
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

/// Normalizes an install discipline key to its options/loadout key
/// (`dis.powertech.firebug` -> `pyrotech`).
fn options_discipline_key<'a>(adv_key: &str, roster_key: &'a str) -> &'a str {
    match (adv_key, roster_key) {
        ("powertech", "firebug") => "pyrotech",
        (_, other) => other,
    }
}

/// Builds `input::options::RosterLoadout` entries from the install's
/// `ClassRoster` while keeping saved loadout and discipline index order.
fn build_options_roster(
    roster: &swtor_world::classes::ClassRoster,
) -> Vec<input::options::RosterLoadout> {
    if roster.base_classes.is_empty() || roster.advanced_classes.is_empty() {
        return Vec::new();
    }
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let mut entries = Vec::new();
    let mut seen_keys = Vec::new();
    let mut push_base = |key: &str, default_name: &str| {
        if seen_keys.contains(&key) {
            return;
        }
        let story = story_class_key(key);
        let base_name = roster
            .base_classes
            .iter()
            .find(|b| b.key == story)
            .map(|b| leak(b.display_name.clone()))
            .unwrap_or_else(|| leak(default_name.to_string()));
        let mut advs: Vec<_> = roster
            .advanced_classes
            .iter()
            .filter(|a| a.story_class_key == story)
            .collect();
        // Order advanced classes and disciplines to match saved option indices.
        let fallback_dis = input::options::disciplines_of(key);
        advs.sort_by_key(|a| {
            let sk = style_key(&a.key);
            fallback_dis
                .iter()
                .position(|d| d.advanced == sk)
                .unwrap_or(usize::MAX)
        });
        let mut disciplines = Vec::new();
        for adv in advs {
            let adv_key = style_key(&adv.key);
            let adv_name = leak(adv.display_name.clone());
            let prefix = format!("dis.{adv_key}.");
            let mut list: Vec<_> = roster
                .disciplines
                .iter()
                .filter(|d| d.fqn.starts_with(&prefix))
                .collect();
            list.sort_by_key(|d| {
                let d_key = options_discipline_key(adv_key, &d.key);
                fallback_dis
                    .iter()
                    .position(|o| o.advanced == adv_key && o.key == d_key)
                    .unwrap_or(usize::MAX)
            });
            for d in list {
                let d_key = options_discipline_key(adv_key, &d.key);
                let d_name =
                    if adv_key == "shadow" && d_key == "combat" && d.display_name == "Combat" {
                        "Kinetic Combat"
                    } else {
                        d.display_name.as_str()
                    };
                disciplines.push(input::options::Discipline {
                    advanced: leak(adv_key.to_string()),
                    advanced_name: adv_name,
                    key: leak(d_key.to_string()),
                    name: leak(d_name.to_string()),
                });
            }
        }
        if !disciplines.is_empty() {
            seen_keys.push(leak(key.to_string()));
            entries.push(input::options::RosterLoadout {
                key: leak(key.to_string()),
                name: base_name,
                disciplines: Box::leak(disciplines.into_boxed_slice()),
            });
        }
    };
    for &(key, name) in input::options::loadouts() {
        push_base(key, name);
    }
    for b in &roster.base_classes {
        let opt_key = swtor_world::classes::ClassRoster::options_story_key(&b.key);
        push_base(opt_key, &b.display_name);
    }
    entries
}

/// Populates `input::options` from the install's `ClassRoster` while
/// keeping the existing loadout and discipline index order for saved settings.
fn register_options_roster(roster: &swtor_world::classes::ClassRoster) {
    let entries = build_options_roster(roster);
    if !entries.is_empty() {
        input::options::set_roster(entries);
    }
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
pub(super) fn story_class_key(class: &str) -> &str {
    match class {
        "jedi_consular" => "jedi_wizard",
        "sith_inquisitor" => "sith_sorcerer",
        "agent" => "spy",
        other => other,
    }
}

/// The last part of a record's name.
fn tail(record: &str) -> &str {
    record.rsplit('.').next().unwrap_or(record)
}

/// Carries out what mission scripts change about the character's combat
/// styles, discipline and level. It waits while the kit cannot change, and
/// until the character's own level is read.
pub(super) fn apply_script_requests(
    commands: &mut Commands,
    o: &mut super::Overlay,
    game: &mut crate::Game,
    inventory: Option<&mut super::inventory_ui::PlayerInventory>,
) {
    let toon = crate::story::current_toon();
    if character_requests::is_empty()
        || (toon.is_some() && game.progress_toon != toon)
        || super::commands::kit_locked(game).is_some()
    {
        return;
    }
    let mut rebuild = false;
    for request in character_requests::take(toon) {
        let done = match &request {
            CharacterRequest::AddStyle(record) => {
                crate::charselect::add_second_style(game, style_key(tail(record)))
            }
            CharacterRequest::MirrorStyle(record) => {
                let changed = crate::charselect::mirror_style(game, style_key(tail(record)));
                rebuild |= changed == Some(true);
                changed.is_some()
            }
            CharacterRequest::SetDiscipline(record) => {
                let mut parts = record.trim_start_matches("dis.").splitn(2, '.');
                let style = parts.next().unwrap_or_default();
                let key = options_discipline_key(style, parts.next().unwrap_or_default());
                let changed = crate::charselect::set_discipline(game, style, key);
                rebuild |= changed;
                changed
            }
            CharacterRequest::ReloadAbilities => {
                rebuild = true;
                true
            }
            CharacterRequest::RaiseLevel(level) => {
                crate::charselect::raise_level(game, *level);
                true
            }
        };
        info!("hydra_runner: {request:?}: done: {done}");
    }
    crate::charselect::save_loadouts(game);
    o.last_discipline = None;
    if rebuild {
        o.last_ability_tree = None;
        if let Some(inventory) = inventory {
            inventory.dirty = true;
        }
        commands.insert_resource(crate::LoadoutRequest);
    }
}

/// An advanced class's install name as the options use it: the Sage's
/// record is `force_wizard`.
pub(super) fn style_key(roster_key: &str) -> &str {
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

/// Whether `class` (origin or loadout key) is a Force-using origin.
pub(crate) fn is_force_origin(class: &str) -> bool {
    matches!(
        class,
        "jedi_knight"
            | "jedi_consular"
            | "jedi_wizard"
            | "sith_warrior"
            | "sith_inquisitor"
            | "sith_sorcerer"
    )
}

/// Whether `advanced` (combat style key) is a Force combat style.
pub(crate) fn is_force_style(advanced: &str) -> bool {
    matches!(
        advanced,
        "guardian"
            | "sentinel"
            | "sage"
            | "force_wizard"
            | "shadow"
            | "juggernaut"
            | "marauder"
            | "sorcerer"
            | "assassin"
    )
}

/// Whether `origin` is allowed to use `advanced` under SWTOR 7.x Force vs Tech rules.
pub(crate) fn style_matches_origin(origin: &str, advanced: &str) -> bool {
    if is_force_origin(origin) {
        is_force_style(advanced)
    } else {
        !is_force_style(advanced)
    }
}

/// The combat styles a class's origin can fight as: all 8 Force styles for a
/// Force origin or all 8 Tech styles for a Tech origin (`input::options` keys),
/// with its own origin's two first, read from the install's class roster.
pub(super) fn styles_of<'a>(
    roster: &'a swtor_world::classes::ClassRoster,
    class: &str,
) -> Vec<&'a str> {
    const FORCE_ORIGINS: [&str; 4] = [
        "jedi_knight",
        "jedi_consular",
        "sith_warrior",
        "sith_inquisitor",
    ];
    const TECH_ORIGINS: [&str; 4] = ["trooper", "smuggler", "bounty_hunter", "agent"];
    let canonical = match class {
        "jedi_wizard" => "jedi_consular",
        "sith_sorcerer" => "sith_inquisitor",
        "spy" => "agent",
        other => other,
    };
    let group: &[&str] = if FORCE_ORIGINS.contains(&canonical) {
        &FORCE_ORIGINS
    } else if TECH_ORIGINS.contains(&canonical) {
        &TECH_ORIGINS
    } else {
        return Vec::new();
    };
    let mut classes = vec![canonical];
    classes.extend(group.iter().copied().filter(|c| *c != canonical));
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
    own_styles: [Option<&str>; 2],
    second_style_unlocked: bool,
) -> Option<CombatStyles> {
    /// `ADVCLASS_UNLOCKSTATE_UNMET`: a second style is not open yet.
    const SECOND_STYLE_UNMET: f64 = 2.0;
    /// `ADVCLASS_UNLOCKSTATE_UNLOCKQUEST`: second style slot is available to select.
    const SECOND_STYLE_UNLOCKQUEST: f64 = 3.0;
    /// `ADVCLASS_UNLOCKSTATE_SELECTED`: both combat styles are unlocked and selected.
    const SECOND_STYLE_SELECTED: f64 = 4.0;
    let data = data(install, catalog)?;
    let unlock_state = if own_styles[1].is_some() {
        SECOND_STYLE_SELECTED
    } else if second_style_unlocked {
        SECOND_STYLE_UNLOCKQUEST
    } else {
        SECOND_STYLE_UNMET
    };
    let mut styles = vec![Value::Number(unlock_state), Value::String(String::new())];
    let mut disciplines = Vec::new();
    let mut active = 0.0;
    let mut all_keys: Vec<&str> = styles_of(&data.roster, class);
    if !all_keys.contains(&chosen.advanced) {
        all_keys.push(chosen.advanced);
    }
    for key in all_keys {
        let Some(style) = advanced_for_style(&data.roster, key)
            .filter(|a| a.fqn == format!("class.pc.advanced.{}", record_key(key)))
        else {
            continue;
        };
        let Some(number) = style_number(key) else {
            continue;
        };
        let id = style.id as f64;
        if key == chosen.advanced {
            active = id;
        }
        let show_in_tab = key == chosen.advanced || own_styles.contains(&Some(key));
        if show_in_tab {
            styles.extend([
                Value::Number(id),
                Value::String(style.display_name.clone()),
                Value::String(style.display_name.to_ascii_lowercase()),
                Value::String(String::new()),
                Value::Number(number),
            ]);
        }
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

/// A combat style the character has, for the character sheet window.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StyleRow {
    pub id: u64,
    pub name: String,
    pub active: bool,
}

/// One of the played style's disciplines.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DisciplineRow {
    pub id: u64,
    pub name: String,
    /// What it does, such as "Damage Over Time + Melee".
    pub line: String,
    /// 2 is healer, 3 is tank and 4 is damage.
    pub role: i64,
    pub active: bool,
}

/// One level of a discipline's ability tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct TreeRow {
    pub level: i64,
    /// The abilities the discipline gives at this level.
    pub granted: Vec<u64>,
    /// The abilities offered at this level, one of which is picked.
    pub choices: Vec<u64>,
    /// The place of the picked one in `choices`.
    pub picked: usize,
}

/// What the COMBAT STYLE tab shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct StyleSheet {
    /// The styles the character has: one, or two.
    pub styles: Vec<StyleRow>,
    /// The styles they could take as a second one, while they have none.
    pub offered: Vec<StyleRow>,
    pub disciplines: Vec<DisciplineRow>,
    /// The played discipline's levels, highest first.
    pub tree: Vec<TreeRow>,
}

/// The COMBAT STYLE tab for a character of `class` fighting as `chosen`.
/// `None` while the install is still being read.
#[allow(clippy::too_many_arguments)]
pub(super) fn style_sheet(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    class: &str,
    chosen: input::options::Discipline,
    own_styles: [Option<&str>; 2],
    second_style_unlocked: bool,
    slots: &[u8; 8],
) -> Option<StyleSheet> {
    let data = data(install, catalog)?;
    let mut out = StyleSheet::default();
    let mut keys = styles_of(&data.roster, class);
    if !keys.contains(&chosen.advanced) {
        keys.insert(0, chosen.advanced);
    }
    for key in keys {
        let Some(style) = advanced_for_style(&data.roster, key)
            .filter(|a| a.fqn == format!("class.pc.advanced.{}", record_key(key)))
        else {
            continue;
        };
        let row = StyleRow {
            id: style.id,
            name: style.display_name.clone(),
            active: key == chosen.advanced,
        };
        if row.active || own_styles.contains(&Some(key)) {
            out.styles.push(row);
        } else if own_styles[1].is_none() && second_style_unlocked {
            out.offered.push(row);
        }
    }
    let prefix = format!("dis.{}.", chosen.advanced);
    let played = swtor_world::conditions::discipline_record(chosen.advanced, chosen.key);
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
    out.disciplines = list
        .iter()
        .map(|d| DisciplineRow {
            id: d.id,
            name: d.display_name.clone(),
            line: data.lines.get(&d.fqn).cloned().unwrap_or_default(),
            role: d.role.unwrap_or(4),
            active: d.fqn == played,
        })
        .collect();
    if let Some(d) = list.iter().find(|d| d.fqn == played) {
        let levels = |fields: &fmt_swtor::gom::fields::Fields| -> Vec<(u64, i64)> {
            swtor_world::loadout::entries(fields)
                .iter()
                .filter_map(|e| Some((e.id, e.level?)))
                .collect()
        };
        let own: Vec<_> = d
            .ability_package_ids
            .iter()
            .filter_map(|id| catalog.fields_and_name_by_id(install, *id).ok())
            .flat_map(|(_, fields)| levels(&fields))
            .collect();
        out.tree = tree_rows(d, slots, &own);
    }
    Some(out)
}

/// The levels the ability tree shows: a discipline is chosen well before its
/// first row, and no character passes level 80.
const TREE_LEVELS: std::ops::RangeInclusive<i64> = 15..=80;

/// A discipline's levels, highest first, from the abilities its own packages
/// teach, each with its level.
fn tree_rows(
    d: &swtor_world::classes::Discipline,
    slots: &[u8; 8],
    own: &[(u64, i64)],
) -> Vec<TreeRow> {
    let mut rows = std::collections::BTreeMap::<i64, TreeRow>::new();
    let choices: std::collections::HashSet<u64> =
        d.utility_bit_to_unlocked_asset.values().copied().collect();
    for (id, level) in own {
        if !TREE_LEVELS.contains(level) || choices.contains(id) {
            continue;
        }
        let row = rows.entry(*level).or_default();
        if !row.granted.contains(id) {
            row.granted.push(*id);
        }
    }
    for (tier, (level, bits)) in d.unlock_level_to_utility_choices.iter().enumerate() {
        let row = rows.entry(*level).or_default();
        row.choices = bits
            .iter()
            .take(3)
            .filter_map(|bit| d.utility_bit_to_unlocked_asset.get(bit).copied())
            .collect();
        let slot = usize::from(slots.get(tier).copied().unwrap_or(u8::MAX));
        row.picked = if slot < bits.len() {
            slot
        } else {
            d.unlock_level_to_default_utility_bit
                .get(level)
                .and_then(|default| bits.iter().position(|bit| bit == default))
                .unwrap_or(0)
        };
    }
    rows.into_iter()
        .rev()
        .map(|(level, row)| TreeRow { level, ..row })
        .collect()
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
    choice_slot_in_discipline(d, asset, level)
}

pub(super) fn choice_slot_in_discipline(
    d: &swtor_world::classes::Discipline,
    asset: u64,
    level: i64,
) -> Option<(usize, u8)> {
    let (tier, (_, bits)) = d
        .unlock_level_to_utility_choices
        .iter()
        .enumerate()
        .find(|(_, (l, _))| **l == level)?;
    // Utility asset ids are 64-bit GOM ids sent through ActionScript Number
    // (`f64`), which rounds bits below 2^53. Prefer an exact `u64` match and
    // fall back to matching the rounded `f64` value cast back to `u64`.
    let slot = bits
        .iter()
        .position(|bit| d.utility_bit_to_unlocked_asset.get(bit).copied() == Some(asset))
        .or_else(|| {
            bits.iter().position(|bit| {
                d.utility_bit_to_unlocked_asset
                    .get(bit)
                    .is_some_and(|&a| (a as f64) as u64 == asset)
            })
        })?;
    (slot < 3).then_some((tier, slot as u8))
}

/// Resolves a discipline record id `id` across all playable loadouts,
/// returning `(loadout_idx, discipline_idx, advanced_key)`.
pub(super) fn resolve_discipline_id(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    id: u64,
) -> Option<(usize, usize, &'static str)> {
    let data = data(install, catalog)?;
    // Live `dis.*` GOM record ids are 64-bit (`0xe000_xxxx_xxxx_xxxx`) and lose
    // their bottom 11 bits when sent to Flash as `Value::Number(d.id as f64)`.
    // Match exact `u64` ids first, then fall back to the `f64`-rounded id.
    let d = data
        .roster
        .disciplines
        .iter()
        .find(|d| d.id == id)
        .or_else(|| {
            data.roster
                .disciplines
                .iter()
                .find(|d| (d.id as f64) as u64 == id)
        })?;
    for (li, &(class, _)) in input::options::loadouts().iter().enumerate() {
        if let Some(di) = input::options::disciplines_of(class)
            .iter()
            .position(|o| swtor_world::conditions::discipline_record(o.advanced, o.key) == d.fqn)
        {
            let adv = input::options::disciplines_for(li)[di].advanced;
            return Some((li, di, adv));
        }
    }
    None
}

#[cfg(test)]
pub(super) fn discipline_index_in_roster(
    roster: &swtor_world::classes::ClassRoster,
    loadout: usize,
    id: u64,
) -> Option<usize> {
    let d = roster.disciplines.iter().find(|d| d.id == id).or_else(|| {
        roster
            .disciplines
            .iter()
            .find(|d| (d.id as f64) as u64 == id)
    })?;
    let class = input::options::loadouts().get(loadout)?.0;
    input::options::disciplines_of(class)
        .iter()
        .position(|o| swtor_world::conditions::discipline_record(o.advanced, o.key) == d.fqn)
}

/// Resolves an advanced class (Combat Style) record id `id` to
/// `(loadout_idx, first_discipline_idx, style_key)`.
pub(super) fn resolve_advanced_class_id(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    id: u64,
) -> Option<(usize, usize, &'static str)> {
    let data = data(install, catalog)?;
    let adv = data
        .roster
        .advanced_classes
        .iter()
        .find(|a| a.id == id)
        .or_else(|| {
            data.roster
                .advanced_classes
                .iter()
                .find(|a| (a.id as f64) as u64 == id)
        })?;
    let key = style_key(adv.key.as_str());
    for li in 0..input::options::loadouts().len() {
        let list = input::options::disciplines_for(li);
        if let Some(di) = list.iter().position(|d| d.advanced == key) {
            return Some((li, di, list[di].advanced));
        }
    }
    None
}

/// Maps a 1-based index within the active combat style's 3 disciplines to
/// its index in `input::options::disciplines_for(loadout)`.
pub(super) fn discipline_index_in_style(
    loadout: usize,
    active_advanced: &str,
    one_based: usize,
) -> Option<usize> {
    if loadout >= input::options::loadouts().len() {
        return None;
    }
    let list = input::options::disciplines_for(loadout);
    let pos = one_based.checked_sub(1)?;
    list.iter()
        .enumerate()
        .filter(|(_, d)| d.advanced == active_advanced)
        .nth(pos)
        .map(|(idx, _)| idx)
}

/// The Loadouts tab's slots (its list shows ten), and how many of them a
/// character has open before any are bought or earned.
const LOADOUT_SLOTS: usize = 10;
const OPEN_SLOTS: usize = 4;

fn discipline_place_in_style(chosen: input::options::Discipline) -> usize {
    (0..input::options::loadouts().len())
        .find_map(|li| {
            let list = input::options::disciplines_for(li);
            let style: Vec<_> = list
                .iter()
                .filter(|d| d.advanced == chosen.advanced)
                .collect();
            style.iter().position(|d| d.key == chosen.key)
        })
        .unwrap_or(0)
}

fn slot_tuple(
    slot: usize,
    entry: Option<&crate::charselect::LoadoutSlot>,
    item_rating: u32,
) -> [Value; 12] {
    const VALID: f64 = 1.0;
    const LOCKED: f64 = 3.0;
    const EMPTY_CREATE: f64 = 4.0;
    if let Some(s) = entry {
        let (li, di) = crate::charselect::indices_for_keys(&s.loadout_key, &s.discipline_key);
        let chosen = input::options::disciplines_for(li)[di];
        let place = discipline_place_in_style(chosen);
        [
            Value::Number(slot as f64),
            Value::Number(VALID),
            Value::String(s.name.clone()),
            Value::String(String::new()),
            Value::String(chosen.advanced_name.to_string()),
            Value::String(chosen.advanced_name.to_ascii_lowercase()),
            Value::String(String::new()),
            Value::String(chosen.name.to_string()),
            Value::Number(place as f64 + 1.0),
            Value::String(String::new()),
            Value::String(item_rating.to_string()),
            Value::Bool(false),
        ]
    } else {
        [
            Value::Number(slot as f64),
            Value::Number(if slot <= OPEN_SLOTS {
                EMPTY_CREATE
            } else {
                LOCKED
            }),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::Number(0.0),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::Bool(false),
        ]
    }
}

/// `getsPlayerLoadouts`' answer from the multi-slot `LoadoutState`.
pub(super) fn loadouts_answer_from_state(
    state: &crate::charselect::LoadoutState,
    item_rating: u32,
) -> Value {
    let active = state.active_loadout.clamp(1, LOADOUT_SLOTS as u8);
    let mut out = vec![Value::Number(f64::from(active))];
    for slot in 1..=LOADOUT_SLOTS {
        let entry = state.slots.iter().find(|s| usize::from(s.slot) == slot);
        out.extend(slot_tuple(slot, entry, item_rating));
    }
    Value::List(out)
}

/// `getsPlayerActiveLoadout`'s 12-field answer for `LoadoutItemRenderer.parseLoadout`.
pub(super) fn active_loadout_answer(
    state: &crate::charselect::LoadoutState,
    item_rating: u32,
) -> Value {
    let active = usize::from(state.active_loadout.clamp(1, LOADOUT_SLOTS as u8));
    let entry = state.slots.iter().find(|s| usize::from(s.slot) == active);
    Value::List(slot_tuple(active, entry, item_rating).to_vec())
}

/// Active loadout's display name for `getsPlayerActiveLoadoutName`.
pub(super) fn active_loadout_name(state: &crate::charselect::LoadoutState) -> String {
    let active = state.active_loadout;
    state
        .slots
        .iter()
        .find(|s| s.slot == active)
        .map_or_else(|| format!("Loadout {active}"), |s| s.name.clone())
}

/// Single-slot `getsPlayerLoadouts` helper kept for unit tests.
#[cfg(test)]
pub(super) fn loadouts_answer(chosen: input::options::Discipline, item_rating: u32) -> Value {
    let (lk, _) = input::options::loadouts()
        .iter()
        .enumerate()
        .find(|(li, _)| {
            input::options::disciplines_for(*li)
                .iter()
                .any(|d| d.key == chosen.key && d.advanced == chosen.advanced)
        })
        .map(|(_, (k, _))| (*k, ()))
        .unwrap_or(("jedi_knight", ()));
    let state = crate::charselect::LoadoutState {
        first_style: None,
        second_style: None,
        second_style_unlocked: false,
        active_loadout: 1,
        slots: vec![crate::charselect::LoadoutSlot {
            slot: 1,
            name: "Loadout 1".to_string(),
            loadout_key: lk.to_string(),
            discipline_key: chosen.key.to_string(),
            utilities: [input::options::UTILITY_DEFAULT; 8],
            quickbar: Vec::new(),
            wheel: Vec::new(),
            gear: Vec::new(),
            outfit: None,
        }],
    };
    loadouts_answer_from_state(&state, item_rating)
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
            [
                "guardian",
                "sentinel",
                "sage",
                "shadow",
                "juggernaut",
                "marauder",
                "assassin",
                "sorcerer",
            ]
        );
        assert_eq!(styles_of(&roster, "agent").len(), 8);
        for class in ["trooper", "sith_inquisitor", "bounty_hunter", "smuggler"] {
            let list = styles_of(&roster, class);
            assert_eq!(list.len(), 8, "{class}");
            for key in list {
                assert!(style_number(key).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn discipline_index_in_style_respects_second_style_offset() {
        // Under jedi_knight (loadout 0), Guardian is indices 0..3 and Sentinel is 3..6.
        assert_eq!(discipline_index_in_style(0, "guardian", 2), Some(1));
        assert_eq!(discipline_index_in_style(0, "sentinel", 1), Some(3));
        assert_eq!(discipline_index_in_style(0, "sentinel", 2), Some(4));
        assert_eq!(discipline_index_in_style(0, "sentinel", 3), Some(5));
        assert_eq!(discipline_index_in_style(0, "sentinel", 4), None);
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

    fn discipline_stub(id: u64, fqn: &str) -> swtor_world::classes::Discipline {
        let key = fqn.rsplit('.').next().unwrap_or(fqn).to_string();
        swtor_world::classes::Discipline {
            id,
            fqn: fqn.to_string(),
            key: key.clone(),
            display_name: key,
            tab_name: String::new(),
            ui_icon: None,
            role: Some(4),
            ability_package_ids: Vec::new(),
            is_ranged: false,
            uses_tech: false,
            utility_package_id: None,
            unlock_level_to_utility_choices: std::collections::BTreeMap::new(),
            utility_bit_to_unlocked_asset: std::collections::BTreeMap::new(),
            unlocked_asset_to_utility_bit: std::collections::BTreeMap::new(),
            utility_bit_to_unlock_level: std::collections::BTreeMap::new(),
            unlock_level_to_default_utility_bit: std::collections::BTreeMap::new(),
            upgraded_ability_ids: Vec::new(),
            off_role: None,
            role_details_id: None,
        }
    }

    #[test]
    fn discipline_index_round_trips_64bit_gom_ids_through_flash_f64() {
        let cases = [
            (0xe000_1269_e21e_3999_u64, "dis.guardian.defense", 0_usize),
            (0xe000_8006_1598_aefb_u64, "dis.guardian.focus", 1_usize),
            (0xe000_e356_f0de_87e4_u64, "dis.guardian.vigilance", 2_usize),
            (0xe000_bcce_d729_186c_u64, "dis.sentinel.combat", 3_usize),
            (
                0xe000_d017_df5c_81fb_u64,
                "dis.sentinel.concentration",
                4_usize,
            ),
            (0xe000_bc90_d858_98fa_u64, "dis.sentinel.watchman", 5_usize),
        ];
        let roster = swtor_world::classes::ClassRoster {
            base_classes: Vec::new(),
            advanced_classes: Vec::new(),
            disciplines: cases
                .iter()
                .map(|(id, fqn, _)| discipline_stub(*id, fqn))
                .collect(),
        };
        for (id, _, expected_idx) in cases {
            assert_ne!(id & 0x7ff, 0, "test id must have non-zero bottom 11 bits");
            assert_ne!((id as f64) as u64, id, "test id must lose precision in f64");
            let Value::Number(n) = Value::Number(id as f64) else {
                panic!("expected number");
            };
            assert!(n.is_finite() && n >= 1.0);
            assert_eq!(
                discipline_index_in_roster(&roster, 0, id),
                Some(expected_idx)
            );
            assert_eq!(
                discipline_index_in_roster(&roster, 0, n as u64),
                Some(expected_idx)
            );
        }

        let mut util_disc = discipline_stub(0xe000_1269_e21e_3999, "dis.guardian.defense");
        let asset_id = 0xe000_009b_ed15_bfe7_u64;
        assert_ne!((asset_id as f64) as u64, asset_id);
        util_disc
            .unlock_level_to_utility_choices
            .insert(23, vec![10, 11, 12]);
        util_disc
            .utility_bit_to_unlocked_asset
            .insert(10, 0xe000_0137_17e9_08e8);
        util_disc.utility_bit_to_unlocked_asset.insert(11, asset_id);
        util_disc
            .utility_bit_to_unlocked_asset
            .insert(12, 0xe000_0a57_ffb3_7de2);
        let Value::Number(asset_n) = Value::Number(asset_id as f64) else {
            panic!("expected number");
        };
        assert_eq!(
            choice_slot_in_discipline(&util_disc, asset_n.max(0.0) as u64, 23),
            Some((0, 1))
        );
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

    #[test]
    fn force_and_tech_restrictions_enforce_origin_kind() {
        assert!(style_matches_origin("jedi_knight", "sorcerer"));
        assert!(style_matches_origin("sith_inquisitor", "guardian"));
        assert!(!style_matches_origin("jedi_knight", "commando"));
        assert!(style_matches_origin("trooper", "operative"));
        assert!(!style_matches_origin("bounty_hunter", "sage"));
    }

    #[test]
    fn multi_slot_loadouts_and_active_loadout_answer_reflect_active_slot() {
        let state = crate::charselect::LoadoutState {
            first_style: Some("guardian".into()),
            second_style: Some("sorcerer".into()),
            second_style_unlocked: true,
            active_loadout: 2,
            slots: vec![
                crate::charselect::LoadoutSlot {
                    slot: 1,
                    name: "Guardian Tank".into(),
                    loadout_key: "jedi_knight".into(),
                    discipline_key: "defense".into(),
                    utilities: [input::options::UTILITY_DEFAULT; 8],
                    quickbar: Vec::new(),
                    wheel: Vec::new(),
                    gear: Vec::new(),
                    outfit: None,
                },
                crate::charselect::LoadoutSlot {
                    slot: 2,
                    name: "Sorc Heals".into(),
                    loadout_key: "sith_inquisitor".into(),
                    discipline_key: "corruption".into(),
                    utilities: [input::options::UTILITY_DEFAULT; 8],
                    quickbar: Vec::new(),
                    wheel: Vec::new(),
                    gear: Vec::new(),
                    outfit: None,
                },
            ],
        };
        assert_eq!(active_loadout_name(&state), "Sorc Heals");
        let Value::List(active) = active_loadout_answer(&state, 336) else {
            panic!("not a list");
        };
        assert_eq!(active.len(), 12);
        assert_eq!(active[0], Value::Number(2.0));
        assert_eq!(active[1], Value::Number(1.0));
        assert_eq!(active[2], Value::String("Sorc Heals".into()));
        assert_eq!(active[4], Value::String("Sorcerer".into()));
        assert_eq!(active[7], Value::String("Corruption".into()));
        assert_eq!(active[10], Value::String("336".into()));

        let Value::List(all) = loadouts_answer_from_state(&state, 336) else {
            panic!("not a list");
        };
        assert_eq!(all[0], Value::Number(2.0));
        assert_eq!(all[1 + 12 + 1], Value::Number(1.0));
        assert_eq!(all[1 + 12 + 2], Value::String("Sorc Heals".into()));
        assert_eq!(all[1 + 24 + 1], Value::Number(4.0));
    }

    #[test]
    fn build_options_roster_normalizes_firebug_and_shadow_combat() {
        use swtor_world::classes::{AdvancedClass, BaseClass, ClassRoster, Discipline};
        let base = |id: u64, key: &str, name: &str| BaseClass {
            id,
            fqn: format!("class.pc.{key}"),
            key: key.to_string(),
            display_name: name.to_string(),
            prefer_ranged: false,
        };
        let adv = |id: u64, key: &str, name: &str, story: &str| AdvancedClass {
            id,
            fqn: format!("class.pc.advanced.{key}"),
            key: key.to_string(),
            display_name: name.to_string(),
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
        let dis = |id: u64, adv_key: &str, key: &str, name: &str| Discipline {
            id,
            fqn: format!("dis.{adv_key}.{key}"),
            key: key.to_string(),
            display_name: name.to_string(),
            tab_name: String::new(),
            ui_icon: None,
            role: None,
            ability_package_ids: vec![],
            is_ranged: false,
            uses_tech: false,
            utility_package_id: None,
            unlock_level_to_utility_choices: Default::default(),
            utility_bit_to_unlocked_asset: Default::default(),
            unlocked_asset_to_utility_bit: Default::default(),
            utility_bit_to_unlock_level: Default::default(),
            unlock_level_to_default_utility_bit: Default::default(),
            upgraded_ability_ids: vec![],
            off_role: None,
            role_details_id: None,
        };
        let roster = ClassRoster {
            base_classes: vec![
                base(1, "bounty_hunter", "Bounty Hunter"),
                base(2, "jedi_wizard", "Jedi Consular"),
            ],
            advanced_classes: vec![
                adv(10, "powertech", "Powertech", "bounty_hunter"),
                adv(11, "shadow", "Shadow", "jedi_wizard"),
            ],
            disciplines: vec![
                dis(100, "powertech", "advanced_prototype", "Advanced Prototype"),
                dis(101, "powertech", "firebug", "Pyrotech"),
                dis(102, "powertech", "shield_tech", "Shield Tech"),
                dis(200, "shadow", "combat", "Combat"),
                dis(201, "shadow", "infiltration", "Infiltration"),
                dis(202, "shadow", "balance", "Serenity"),
            ],
        };
        let entries = build_options_roster(&roster);
        let bh = entries
            .iter()
            .find(|e| e.key == "bounty_hunter")
            .expect("bounty_hunter");
        let pyro = bh
            .disciplines
            .iter()
            .find(|d| d.advanced == "powertech" && d.name == "Pyrotech")
            .expect("pyrotech");
        assert_eq!(pyro.key, "pyrotech");
        assert_eq!(bh.disciplines[1].key, "pyrotech");

        let jc = entries
            .iter()
            .find(|e| e.key == "jedi_consular")
            .expect("jedi_consular");
        let kc = jc
            .disciplines
            .iter()
            .find(|d| d.advanced == "shadow" && d.key == "combat")
            .expect("kinetic combat");
        assert_eq!(kc.name, "Kinetic Combat");
    }
}
