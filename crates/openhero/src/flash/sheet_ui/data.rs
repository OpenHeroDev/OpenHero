//! What the character sheet and the inventory window say: the abilities of
//! the ability tree, the numbers of the Details list and the tooltips.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::Color;
use flash_hud::panels::ItemEntry;

use super::super::char_stats::Inputs;
use super::super::discipline::{self, StyleSheet};
use super::super::inventory_ui::PlayerInventory;
use super::super::kit::Tip;
use super::super::ui_theme;
use crate::taxi::credits_text;

/// The colour SWTOR rings an item of this quality with.
pub(in crate::flash) fn quality_colour(quality: u32) -> Color {
    match quality {
        1 => Color::srgb_u8(0x00, 0xBE, 0xFF),
        3 => Color::srgb_u8(0x02, 0xAF, 0x02),
        4 => Color::srgb_u8(0x0F, 0x6E, 0xFF),
        5 => Color::srgb_u8(0x76, 0x04, 0xF7),
        6.. => Color::srgb_u8(0xFD, 0xD5, 0x4D),
        _ => Color::WHITE,
    }
}

/// An ability of the ability tree.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TreeAbility {
    pub name: String,
    pub icon: String,
    pub description: String,
    pub passive: bool,
    pub cooldown: f32,
    /// It belongs to a discipline, not to the whole class.
    pub special: bool,
    /// It is the discipline's form, stance or the like.
    pub form: bool,
}

/// A talent record's icon, a file name in `/resources/gfx/icons/`.
const TALENT_ICON: u64 = 0x4000_0040_d96e_c4a2;

/// The COMBAT STYLE tab as read from the install.
#[derive(Debug, Clone, Default)]
pub(super) struct Styles {
    pub sheet: StyleSheet,
    pub abilities: HashMap<u64, TreeAbility>,
}

/// What decides the COMBAT STYLE tab.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StylesKey {
    pub class: String,
    pub chosen: input::options::Discipline,
    /// The character's first and second combat styles.
    pub own: [Option<String>; 2],
    pub second_unlocked: bool,
    pub slots: [u8; 8],
}

/// Reads the COMBAT STYLE tab. `None` while the classes are still read.
pub(super) fn read_styles(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    key: &StylesKey,
) -> Option<Styles> {
    let sheet = discipline::style_sheet(
        install,
        catalog,
        &key.class,
        key.chosen,
        key.own.each_ref().map(Option::as_deref),
        key.second_unlocked,
        &key.slots,
    )?;
    let mut ids: Vec<u64> = sheet
        .tree
        .iter()
        .flat_map(|r| r.granted.iter().chain(&r.choices))
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut talent_icons = HashMap::new();
    let records: Vec<(u64, swtor_world::abilities::Ability)> = ids
        .into_iter()
        .filter_map(|id| {
            let (name, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
            if name.starts_with("tal.")
                && let Some(icon) = fields.fields.iter().find(|f| f.id == TALENT_ICON)
                && let fmt_swtor::gom::fields::Value::Str(icon) = &icon.value
            {
                talent_icons.insert(id, icon.to_string());
            }
            Some((
                id,
                swtor_world::abilities::Ability::from_record(&name, &fields),
            ))
        })
        .collect();
    let refs: Vec<_> = records
        .iter()
        .filter_map(|(_, a)| a.name_ref.clone().map(|r| (a.id, r)))
        .collect();
    let names = swtor_world::abilities::english_names(install, &refs);
    let descriptions = swtor_world::abilities::english_descriptions(install, &refs);
    let abilities = records
        .into_iter()
        .map(|(id, a)| {
            let duration = a.meta.duration_ms.map(|ms| ms as f64 / 1000.0);
            let cooldown = a.numbers.cooldown_seconds.unwrap_or(0.0);
            let description = swtor_world::abilities::format_description(
                descriptions.get(&a.id).map_or("", String::as_str),
                &a.description_tokens,
                None,
                None,
                duration,
                (cooldown > 0.0).then_some(f64::from(cooldown)),
            );
            let read = TreeAbility {
                name: names.get(&a.id).cloned().unwrap_or_default(),
                icon: (a.numbers.animation.clone())
                    .or_else(|| talent_icons.get(&id).cloned())
                    .unwrap_or_default(),
                description,
                passive: a.numbers.passive || a.name.starts_with("tal."),
                cooldown,
                special: a.name.contains(".skill."),
                form: [
                    "_form",
                    "_stance",
                    "_cell",
                    "_technique",
                    "_cylinder",
                    "_charge",
                ]
                .iter()
                .any(|end| a.name.ends_with(end)),
            };
            (id, read)
        })
        .collect();
    Some(Styles { sheet, abilities })
}

/// The places of a tree row's abilities: the three columns and the right one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct TreePlaces {
    pub columns: [Option<u64>; 3],
    pub right: Option<u64>,
}

/// Places one row of the tree. The records do not say which column an ability
/// stands in, so this follows SWTOR's screenshots: choices fill the three
/// columns, a new ability stands in the middle, and a new passive on the
/// right. The first row has the discipline's form on the left, its first
/// ability in the third column and an ability of the whole class on the
/// right. Abilities without a name or a picture are the game's hidden ones.
pub(super) fn tree_places(styles: &Styles, at: usize) -> TreePlaces {
    let Some(row) = styles.sheet.tree.get(at) else {
        return TreePlaces::default();
    };
    let shown = |id: &&u64| {
        styles
            .abilities
            .get(id)
            .is_some_and(|a| !a.name.is_empty() && !a.icon.is_empty())
    };
    let passive = |id: &u64| styles.abilities.get(id).is_some_and(|a| a.passive);
    let own: Vec<u64> = row.granted.iter().filter(shown).copied().collect();
    let mut out = TreePlaces::default();
    let special = |id: &u64| styles.abilities.get(id).is_some_and(|a| a.special);
    let form = |id: &u64| styles.abilities.get(id).is_some_and(|a| a.form);
    // The discipline's own before the class's, and its form before the rest.
    let form = own.iter().copied().find(form);
    let active = own
        .iter()
        .copied()
        .filter(|id| !passive(id) && Some(*id) != form)
        .min_by_key(|id| !special(id));
    let quiet = form.or_else(|| own.iter().copied().find(|id| passive(id)));
    if !row.choices.is_empty() {
        for (column, id) in out.columns.iter_mut().zip(&row.choices) {
            *column = Some(*id);
        }
        out.right = quiet.or(active);
    } else if at + 1 == styles.sheet.tree.len() {
        out.columns = [quiet, None, active];
        out.right = own
            .iter()
            .copied()
            .find(|id| !passive(id) && !special(id) && Some(*id) != active);
    } else {
        out.columns[1] = active;
        out.right = quiet;
    }
    out
}

/// One line of the Details list.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Detail {
    Heading(&'static str),
    Row(&'static str, String),
}

/// The Details list of a character who uses the Force or weapons and tech.
pub(super) fn details(i: &Inputs, force: bool) -> Vec<Detail> {
    use super::super::char_stats::grouped;
    use Detail::{Heading, Row};
    let pct = |v: f64| format!("{v:.2}%");
    let whole = |v: f32| grouped(f64::from(v));
    let r = &i.ratings;
    let attack = |out: &mut Vec<Detail>, heading| {
        out.extend([
            Heading(heading),
            Row("Bonus Damage:", format!("{:.1}", i.bonus_damage)),
            Row("Accuracy:", pct(i.accuracy)),
            Row("Critical Chance:", pct(i.crit)),
            Row("Critical Multiplier:", pct(i.surge)),
        ]);
    };
    let mut out = vec![
        Heading("MAIN"),
        Row("Health:", grouped(i.max_health)),
        Row("Mastery:", whole(r.mastery)),
        Row("Endurance:", whole(r.endurance)),
        Row("Power:", whole(r.power)),
        Row("Critical:", whole(r.crit)),
        Row("Alacrity:", whole(r.alacrity)),
        Row("Accuracy:", whole(r.accuracy)),
        Row("Defense:", whole(r.defence)),
        Row("Shield:", whole(r.shield)),
        Row("Absorb:", whole(r.absorb)),
    ];
    attack(&mut out, if force { "MELEE" } else { "RANGED" });
    attack(&mut out, if force { "FORCE" } else { "TECH" });
    out.extend([
        Row("Bonus Healing:", format!("{:.1}", i.bonus_healing)),
        Row("Alacrity:", pct(i.alacrity)),
        Heading("DEFENSE"),
        Row("Armor Rating:", grouped(i.armour_rating)),
        Row("Damage Reduction:", pct(i.damage_reduction)),
        Row("Defense Chance:", pct(i.defence)),
        Row("Shield Chance:", pct(i.shield)),
        Row("Shield Absorption:", pct(i.absorb)),
    ]);
    out
}

/// The tooltip of an item the player has.
pub(in crate::flash) fn item_tip(item: &ItemEntry, inventory: &PlayerInventory, hint: &str) -> Tip {
    let armour = inventory
        .item_armor_types
        .get(&item.id)
        .map_or("", String::as_str);
    let worth = i64::from(inventory.sell_value_of(item)) * i64::from(item.stack_count.max(1));
    let state = Some(inventory.durability_of(item.id));
    let unmet = inventory.unmet(item);
    // Nothing to right-click for when it cannot go on.
    let hint = if unmet.is_empty() || inventory.find_equipped(item.id).is_some() {
        hint
    } else {
        ""
    };
    let tip = item_tip_with(item, armour, state, ("Sell Price", worth), hint);
    with_unmet(tip, &unmet)
}

/// `tip` with what the character lacks to equip the item, in red.
pub(in crate::flash) fn with_unmet(mut tip: Tip, unmet: &[swtor_world::gear_rules::Unmet]) -> Tip {
    let lines = unmet.iter().map(|why| (why.text(), ui_theme::TEXT_DANGER));
    tip.lines.extend(lines);
    tip
}

/// An item's tooltip: its armour type, its durability when it has one, and a
/// price with its name.
pub(in crate::flash) fn item_tip_with(
    item: &ItemEntry,
    armour: &str,
    durability: Option<(u32, u32)>,
    (price, credits): (&str, i64),
    hint: &str,
) -> Tip {
    use flash_hud::ext::gets_item::{item_description, slot_display_name};
    let mut lines = Vec::new();
    let mut say = |text: String, colour| {
        if !text.is_empty() {
            lines.push((text, colour));
        }
    };
    if let Some(slot) = item.equip_slot {
        say(
            format!("{} {armour}", slot_display_name(slot))
                .trim()
                .to_string(),
            ui_theme::TEXT_COUNT,
        );
    }
    if let Some(w) = &item.weapon {
        say(
            format!("{}-{} {} Damage", w.min, w.max, w.damage_type),
            ui_theme::TEXT_PRIMARY,
        );
    }
    if item.armor_rating > 0 {
        say(
            format!("{} Armor Rating", item.armor_rating),
            ui_theme::TEXT_PRIMARY,
        );
    }
    if let (Some(_), Some((now, most))) = (item.equip_slot, durability) {
        say(format!("Durability: {now}/{most}"), ui_theme::TEXT_MUTED);
    }
    say(item_description(item), ui_theme::TEXT_SUCCESS);
    say(
        format!("{price}: {} credits", credits_text(credits)),
        ui_theme::TEXT_MUTED,
    );
    say(hint.to_string(), ui_theme::TEXT_HEADER_CYAN);
    Tip {
        title: item.name.clone(),
        colour: quality_colour(item.quality),
        lines,
    }
}

/// An ability's tooltip.
pub(in crate::flash) fn ability_tip(
    name: &str,
    description: &str,
    passive: bool,
    cooldown: f64,
    hint: &str,
) -> Tip {
    let mut lines = vec![(
        if passive { "Passive" } else { "Active" }.to_string(),
        ui_theme::TEXT_COUNT,
    )];
    if cooldown > 0.0 {
        lines.push((format!("Cooldown: {cooldown:.0}s"), ui_theme::TEXT_COUNT));
    }
    if !description.is_empty() {
        lines.push((description.to_string(), ui_theme::TEXT_PRIMARY));
    }
    if !hint.is_empty() {
        lines.push((hint.to_string(), ui_theme::TEXT_HEADER_CYAN));
    }
    Tip {
        title: name.to_string(),
        colour: ui_theme::TEXT_HEADER_GOLD,
        lines,
    }
}
