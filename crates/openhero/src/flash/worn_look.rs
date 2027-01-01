//! The player's body wears what the character has on: the gear in its
//! slots, or the outfit shown over it (`outfitter`).
//!
//! Each armour piece's look is its item record's appearance (`ipp.*`,
//! the class's own when the item names one per class), read into the
//! appearance's gear slot the way the character creator reads its preview
//! gear. An empty slot shows the undersuit (`appdefaultparts`), an empty
//! head nothing. The player is dressed through
//! [`viewer_bodies::player_appearance`], which passes the look through
//! [`filter`]: the arrival dresses them in their gear from the start, and a
//! change rebuilds the body ([`redress`]).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use fmt_swtor::appearance::{Appearance, Slot};

use super::outfitter::{Colours, OUTFIT_SLOTS, SavedGear};

/// What a body part shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// The look the character was dressed in (a made-up item has none).
    Keep,
    /// Nothing: the undersuit, a bare head, an empty hand.
    Empty,
    /// The item record's look.
    Item(String),
}

/// The appearance slot of each armour outfit slot (head, hands, waist,
/// legs, feet, wrists, chest); the last two outfit slots are the weapons.
pub(crate) const APP_SLOTS: [&str; 7] = ["face", "hand", "waist", "leg", "boot", "bracer", "chest"];

/// What the character wears, for whom ([`super::inventory_ui::seed_key`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Worn {
    pub key: String,
    pub parts: [Part; OUTFIT_SLOTS],
    /// The parts that show an outfit's style, not the gear's own look.
    pub styled: [bool; OUTFIT_SLOTS],
    /// The outfit's colours over the items' own.
    pub colours: Colours,
    pub hide_helmet: bool,
}

/// The worn state the HUD side last set.
static WORN: Mutex<Option<Worn>> = Mutex::new(None);
/// The worn state the body was last dressed in.
static APPLIED: Mutex<Option<Worn>> = Mutex::new(None);
/// Set when an addon hot-reload requires the player body to be re-dressed.
static REDRESS_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Schedules the player's body to be dressed again on the next frame.
pub(crate) fn request_redress() {
    REDRESS_REQUESTED.store(true, Ordering::Release);
}

pub(crate) fn set_worn(worn: Worn) {
    if let Ok(mut w) = WORN.lock()
        && w.as_ref() != Some(&worn)
    {
        *w = Some(worn);
    }
}

/// What the character wears now: the HUD side's state, else (before the
/// bag is filled, as the arrival dresses them) their saved gear or a new
/// character's starter gear.
fn current() -> Worn {
    let key = super::inventory_ui::seed_key();
    if let Some(w) = WORN.lock().ok().and_then(|w| w.clone())
        && w.key == key
    {
        return w;
    }
    // Read from the file once per character.
    let Ok(mut initial) = INITIAL.lock() else {
        return super::outfitter::worn_from_saved(key, None);
    };
    match initial.as_ref() {
        Some(w) if w.key == key => w.clone(),
        _ => {
            let w = super::outfitter::worn_from_saved(key, SavedGear::load());
            *initial = Some(w.clone());
            w
        }
    }
}

static INITIAL: Mutex<Option<Worn>> = Mutex::new(None);

/// Installs [`filter`] as the player's look filter and [`weapon_filter`]
/// as the one for what they hold.
pub(crate) fn install_filter() {
    viewer_bodies::set_player_look_filter(filter);
    viewer_bodies::set_player_weapon_filter(weapon_filter);
}

/// The weapons the player's body holds: their equipped main and off hand
/// (at character select, those of the character being dressed), in the world,
/// the sheet's preview and at select alike.
fn weapon_filter(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
) -> Option<String> {
    if crate::ccs::active() {
        return None;
    }
    let id = |record: &str| super::inventory_ui::item_id(install, catalog, record);
    if !crate::charselect::dresses_for_select() {
        return weapons_of(&current(), None, id);
    }
    let toon = crate::charselect::load_toon_by_id(crate::charselect::being_dressed()?)?;
    weapons_of(&select_worn()?.0, Some(toon.style()), id)
}

/// The player's appearance with the worn gear in its gear slots.
fn filter(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    appearance: &mut Appearance,
) {
    if crate::ccs::active() {
        return;
    }
    // Character select dresses each character in what they last wore in
    // the world (their own saved gear), else keeps their look as made.
    let select = crate::charselect::dresses_for_select();
    let (worn, origin) = if select {
        match select_worn() {
            Some(theirs) => theirs,
            None => return,
        }
    } else {
        (current(), super::inventory_ui::origin())
    };
    let class = class_id(install, catalog, origin);
    let looks: Vec<(&str, Look)> = APP_SLOTS
        .iter()
        .zip(worn.parts.iter().zip(worn.styled))
        .map(|(slot, (part, styled))| {
            let look = match part {
                Part::Keep => Look::Keep,
                Part::Empty => Look::Bare,
                Part::Item(record) => match item_look(install, catalog, record, class) {
                    Some(Some(s)) if styled => Look::Style(s),
                    Some(Some(s)) => Look::Slot(s),
                    Some(None) => Look::Bare,
                    None => Look::Keep,
                },
            };
            (*slot, look)
        })
        .collect();
    let female = appearance.body_type.starts_with("bf");
    let undersuit = undersuit(install, catalog, female);
    dress_in(
        appearance,
        &looks,
        &undersuit,
        &worn.colours,
        worn.hide_helmet,
    );
    if !select {
        // The helmet that the body shows also changes the player's voice.
        viewer_talk::voice::set_player_helmet(match &worn.parts[0] {
            Part::Item(record) if !worn.hide_helmet => Some((record.clone(), class)),
            _ => None,
        });
        if let Ok(mut a) = APPLIED.lock() {
            *a = Some(worn);
        }
    }
}

/// What the character who is dressed for character select wears, and their
/// origin: their own saved gear. None for a character without a gear file
/// (they keep the look as made, the origin kit).
fn select_worn() -> Option<(Worn, &'static str)> {
    let id = crate::charselect::being_dressed()?;
    let class = crate::charselect::roster()
        .into_iter()
        .find(|t| t.id == id)?
        .class;
    let origin = crate::charselect::origin_key_of(&class)?;
    let worn = worn_of_saved(id, SavedGear::load_of(id))?;
    Some((worn, origin))
}

/// The worn state of character `id` from their saved gear, if they have
/// any.
fn worn_of_saved(id: u32, saved: Option<SavedGear>) -> Option<Worn> {
    Some(super::outfitter::worn_from_saved(
        format!("select#{id}"),
        Some(saved?),
    ))
}

/// What one gear slot shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    Keep,
    Bare,
    /// A worn item's piece.
    Slot(Slot),
    /// A piece picked for its look, which shows just as it is made.
    Style(Slot),
}

/// Puts `looks` in `appearance`'s gear slots. A piece whose model the look
/// already wears keeps the look's own slot (its dyes), unless the piece is
/// an outfit's style; a bare slot takes
/// the undersuit's piece, or nothing. The outfit's colours go over the
/// pieces worn, and a hidden helmet comes off.
pub(crate) fn dress_in(
    appearance: &mut Appearance,
    looks: &[(&str, Look)],
    undersuit: &[Slot],
    colours: &Colours,
    hide_helmet: bool,
) {
    for (name, look) in looks {
        let at = appearance.slots.iter().position(|s| s.slot == *name);
        match look {
            Look::Keep => {}
            Look::Slot(piece) | Look::Style(piece) => {
                let same = at.is_some_and(|i| {
                    let s = &appearance.slots[i];
                    s.model == piece.model && s.material == piece.material
                });
                if same && matches!(look, Look::Slot(_)) {
                    continue;
                }
                if let Some(i) = at {
                    appearance.slots.remove(i);
                }
                let mut piece = piece.clone();
                piece.slot = name.to_string();
                appearance.slots.push(piece);
            }
            Look::Bare => {
                if let Some(i) = at {
                    appearance.slots.remove(i);
                }
                if let Some(under) = undersuit.iter().find(|s| s.slot == *name) {
                    appearance.slots.push(under.clone());
                }
            }
        }
    }
    dye(appearance, looks, colours);
    if hide_helmet {
        appearance.slots.retain(|s| s.slot != "face");
    }
}

/// Puts an outfit's colours on the pieces worn (not on the undersuit): the
/// chest's on every other piece when they match it, then each piece's own.
/// A half with no colour of its own stays as the item is made.
fn dye(appearance: &mut Appearance, looks: &[(&str, Look)], colours: &Colours) {
    use swtor_world::appearance::HUE_KEEP;
    if *colours == Colours::default() {
        return;
    }
    let bare = |name: &str| looks.iter().any(|(n, l)| *n == name && *l == Look::Bare);
    let halves = |slot: &Slot| match slot.hues[..] {
        [] => [HUE_KEEP; 2],
        [both] => [both; 2],
        [primary, secondary, ..] => [primary, secondary],
    };
    let tinted = |mut hues: [u32; 2], at: usize| {
        for (hue, tint) in hues.iter_mut().zip(colours.tints[at]) {
            *hue = tint.hue().unwrap_or(*hue);
        }
        hues
    };
    let chest = APP_SLOTS.iter().position(|s| *s == "chest").unwrap_or(6);
    let chest_hues = appearance
        .slot("chest")
        .filter(|_| colours.match_chest && !bare("chest"))
        .map(|s| tinted(halves(s), chest))
        // A chest in its material's own colours has none to give.
        .filter(|hues| *hues != [HUE_KEEP; 2]);
    for (at, name) in APP_SLOTS.iter().enumerate() {
        if bare(name) {
            continue;
        }
        let Some(slot) = appearance.slots.iter_mut().find(|s| s.slot == *name) else {
            continue;
        };
        let own = halves(slot);
        let new = tinted(chest_hues.unwrap_or(own), at);
        if new != own {
            slot.hues = new.to_vec();
        }
    }
}

/// The class record (`class.pc.<origin>`) items pick their per-class look
/// by.
pub(super) fn class_id(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    origin: &str,
) -> Option<u64> {
    catalog.id_by_name(install, &swtor_world::conditions::class_record(origin))
}

type LookCache = HashMap<(String, Option<u64>), Option<Option<Slot>>>;
static LOOKS: Mutex<Option<LookCache>> = Mutex::new(None);

/// An item record's look: `Some(Some(slot))` its appearance's piece,
/// `Some(None)` an appearance with nothing to draw, `None` when the record
/// or its appearance cannot be read.
fn item_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    record: &str,
    class: Option<u64>,
) -> Option<Option<Slot>> {
    let key = (record.to_string(), class);
    if let Some(hit) = LOOKS
        .lock()
        .ok()
        .and_then(|c| c.as_ref()?.get(&key).cloned())
    {
        return hit;
    }
    let read = (|| {
        let fields = super::inventory_ui::item_fields(install, catalog, record)?;
        let item = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
        let ipp = item.appearance_for_class(class)?;
        let (_, ipp) = catalog.fields_and_name_by_id(install, ipp).ok()?;
        Some(swtor_world::appearance::item_appearance_slot(install, &ipp))
    })();
    if let Ok(mut c) = LOOKS.lock() {
        c.get_or_insert_with(HashMap::new).insert(key, read.clone());
    }
    read
}

static UNDERSUIT: Mutex<Option<Vec<swtor_world::creator::Undersuit>>> = Mutex::new(None);

fn undersuit(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    female: bool,
) -> Vec<Slot> {
    let Ok(mut cached) = UNDERSUIT.lock() else {
        return Vec::new();
    };
    let rows = cached.get_or_insert_with(|| {
        catalog
            .fields_by_name(install, "appdefaultparts")
            .map(|f| swtor_world::creator::read_undersuit(&f))
            .unwrap_or_default()
    });
    rows.iter()
        .map(|r| {
            let (model, material) = if female { r.female } else { r.male };
            Slot {
                slot: r.slot.clone(),
                model,
                material,
                attachments: vec![],
                hues: vec![],
            }
        })
        .collect()
}

/// The weapons the player carries: the main-hand (and off-hand) item's own,
/// or `"none"` with an empty main hand. A starting weapon is the one of the
/// style they fight as now: `style`'s when it is given, else `None`, which
/// keeps the kit's. An off-hand item of their own is drawn with either.
fn weapons_of(
    worn: &Worn,
    style: Option<&str>,
    id: impl Fn(&str) -> Option<u64>,
) -> Option<String> {
    use swtor_world::arsenal::{STARTING_ITEMS, starter_weapons};
    let starter = |r: &str| r.starts_with(STARTING_ITEMS);
    let main = match &worn.parts[7] {
        Part::Empty => return Some("none".into()),
        Part::Item(main) => main,
        Part::Keep => return None,
    };
    let off = match &worn.parts[8] {
        Part::Item(off) => Some(off),
        _ => None,
    };
    if starter(main) && off.is_none_or(|o| starter(o)) {
        let (main, off) = starter_weapons(style?);
        return Some(format!("item:{main}+{off}"));
    }
    let main = id(main)?;
    Some(match off.and_then(|o| id(o)) {
        Some(off) => format!("item:{main}+{off}"),
        None => format!("item:{main}"),
    })
}

/// Rebuilds the player's body when what they wear changed since it was
/// dressed, as the options screen's model switch does: the new body takes
/// the old one's place and the old one goes.
#[allow(clippy::too_many_arguments)]
pub(super) fn redress(
    mut commands: Commands,
    mut players: Option<ResMut<viewer_bodies::TestPlayers>>,
    mut builder: Option<ResMut<viewer_bodies::TestBodyBuilder>>,
    area: Option<Res<viewer::AreaMaterials>>,
    bodies: Query<(
        Entity,
        &viewer_bodies::Body,
        Has<viewer::look_swap::StandsIn>,
    )>,
    mut game: ResMut<crate::Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    preview: Option<Res<crate::portrait::VirtualRoomState>>,
) {
    if crate::ccs::active() || crate::charselect::active() {
        return;
    }
    let (Some(players), Some(builder), Some(area)) = (
        players.as_deref_mut(),
        builder.as_deref_mut(),
        area.as_deref(),
    ) else {
        return;
    };
    let Some(index) = players.active else { return };
    let worn = current();
    // The body is dressed through the filters, weapons included: it is
    // built again only when what is worn changed since.
    let applied = APPLIED.lock().ok().and_then(|a| a.clone());
    let rebuilt_saber = super::built_saber::take_changed();
    let forced = REDRESS_REQUESTED.swap(false, Ordering::AcqRel);
    if applied.as_ref() == Some(&worn) && !rebuilt_saber && !forced {
        return;
    }
    if applied.is_none() && !rebuilt_saber && !forced {
        // The body was not dressed through the filter (a test model built
        // before it was set): take it as it is.
        if let Ok(mut a) = APPLIED.lock() {
            *a = Some(worn);
        }
        return;
    }
    let record = players.slots[index].record.clone();
    let started = std::time::Instant::now();
    let viewer_bodies::TestBodyBuilder {
        catalog,
        sets,
        clip_names,
        library,
    } = builder;
    let Some(entity) = viewer_bodies::dress_player(
        &mut commands,
        &mut game,
        &area.install,
        catalog,
        sets,
        clip_names,
        library,
        &mut meshes,
        &mut materials,
        &mut images,
        &record,
    ) else {
        // Not dressed: keep the body, and do not try again until it changes.
        if let Ok(mut a) = APPLIED.lock() {
            *a = Some(worn);
        }
        return;
    };
    let old = players.slots[index].body.replace(entity);
    for (other, body, stands_in) in &bodies {
        if body.0 == viewer::PLAYER && other != entity && Some(other) != old && !stands_in {
            commands.entity(other).remove::<viewer_bodies::Body>();
            commands.entity(other).try_insert(Visibility::Hidden);
        }
    }
    let feet = game
        .world
        .unit(viewer::PLAYER)
        .map(|unit| crate::to_bevy(unit.position))
        .unwrap_or(Vec3::ZERO);
    commands.entity(entity).insert((
        viewer_bodies::Body(viewer::PLAYER),
        Visibility::Inherited,
        Transform::from_translation(feet),
    ));
    // A new body starts with its weapon away: drawn again when the sheet's
    // preview holds it drawn.
    let draw = preview.is_some_and(|p| p.active && p.weapon_drawn);
    if let Some(old) = old {
        use viewer::look_swap::{LookSwap, Retire};
        // The old look stays until the new one can be drawn.
        LookSwap::new(entity, old, Retire::Despawn)
            .then(move |world| {
                if draw {
                    world.resource_mut::<crate::Game>().holster = true;
                }
            })
            .start::<viewer_bodies::Body>(&mut commands);
    } else if draw {
        game.holster = true;
    }
    let line = format!(
        "worn look: player dressed in {} ms",
        started.elapsed().as_millis()
    );
    info!("{line}");
    game.log.push(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(name: &str, model: u32, hues: Vec<u32>) -> Slot {
        Slot {
            slot: name.into(),
            model,
            material: None,
            attachments: vec![],
            hues,
        }
    }

    #[test]
    fn character_select_wears_the_saved_gear_else_the_origin_kit() {
        // No gear file: the look as made, the origin kit, stays.
        assert_eq!(worn_of_saved(4, None), None);
        let text = "equip 13 itm.chest_a\nequip 14 itm.head_a\nhide_helmet 1\n\
                    outfits 2 1\noutfit 1 0 Look\nstamp 1 7 1 itm.chest_b - Chest\n";
        let saved = SavedGear::parse(text).unwrap();
        let worn = worn_of_saved(4, Some(saved.clone())).unwrap();
        // The active outfit's chest over the worn one; the worn head, hidden.
        assert_eq!(worn.parts[6], Part::Item("itm.chest_b".into()));
        assert_eq!(worn.parts[0], Part::Item("itm.head_a".into()));
        assert_eq!(worn.parts[3], Part::Empty);
        assert!(worn.hide_helmet);
        // The Outfitter off: the gear itself.
        let off = SavedGear { active: 0, ..saved };
        let worn = worn_of_saved(4, Some(off)).unwrap();
        assert_eq!(worn.parts[6], Part::Item("itm.chest_a".into()));
    }

    #[test]
    fn a_saved_starting_weapon_becomes_the_styles_own() {
        use super::super::inventory_ui::fit_starters;
        let item = |n: &str| format!("itm.gen.quest.starting_items.{n}");
        let held = |list: &[(u8, String)], slot: u8| {
            list.iter().find(|e| e.0 == slot).map(|e| e.1.clone())
        };
        // An Assassin saved with the blade every Force user had.
        let mut gear = vec![(7, item("mainhand_vibroblade"))];
        fit_starters(&mut gear, &[], "assassin");
        assert_eq!(held(&gear, 7), Some(item("mainhand_electrostaff")));
        assert_eq!(held(&gear, 8), Some(item("offhand_force_focus")));
        // An off-hand item they took off stays in the bag.
        gear.truncate(1);
        fit_starters(&mut gear, &[(1, item("offhand_force_focus"))], "assassin");
        assert_eq!(gear.len(), 1);
        // Their own weapon is left alone.
        let mut own = vec![(7, "itm.saber.crossguard".to_string())];
        fit_starters(&mut own, &[], "assassin");
        assert_eq!(own, [(7, "itm.saber.crossguard".to_string())]);
    }

    #[test]
    fn the_body_holds_the_equipped_weapons() {
        let mut worn = Worn {
            key: "k".into(),
            parts: std::array::from_fn(|_| Part::Empty),
            styled: [false; OUTFIT_SLOTS],
            colours: Colours::default(),
            hide_helmet: false,
        };
        let id = |record: &str| match record {
            "itm.saber.crossguard" => Some(7),
            "itm.offhand" => Some(9),
            "itm.gen.quest.starting_items.mainhand_vibroblade" => Some(1),
            _ => None,
        };
        // Empty hands hold nothing.
        assert_eq!(weapons_of(&worn, None, id).as_deref(), Some("none"));
        // A starting weapon: the kit's, or the shown character's style's.
        worn.parts[7] = Part::Item("itm.gen.quest.starting_items.mainhand_vibroblade".into());
        assert_eq!(weapons_of(&worn, None, id), None);
        assert_eq!(
            weapons_of(&worn, Some("assassin"), id).as_deref(),
            Some(
                "item:itm.gen.quest.starting_items.mainhand_electrostaff\
                 +itm.gen.quest.starting_items.offhand_force_focus"
            )
        );
        // With an off hand of their own, both are drawn as they are.
        worn.parts[8] = Part::Item("itm.offhand".into());
        assert_eq!(weapons_of(&worn, None, id).as_deref(), Some("item:1+9"));
        worn.parts[8] = Part::Empty;
        // Another weapon: its own model, with the off hand's.
        worn.parts[7] = Part::Item("itm.saber.crossguard".into());
        assert_eq!(weapons_of(&worn, None, id).as_deref(), Some("item:7"));
        worn.parts[8] = Part::Item("itm.offhand".into());
        assert_eq!(weapons_of(&worn, None, id).as_deref(), Some("item:7+9"));
    }

    #[test]
    fn gear_goes_in_its_slots_and_empty_slots_show_the_undersuit() {
        let mut a = Appearance {
            body_type: "bfa".into(),
            slots: vec![
                slot("head", 1, vec![]),
                slot("chest", 10, vec![5, 6]),
                slot("leg", 20, vec![5, 6]),
                slot("boot", 30, vec![]),
            ],
        };
        let undersuit = vec![slot("leg", 99, vec![]), slot("chest", 98, vec![])];
        dress_in(
            &mut a,
            &[
                // Same model: the creator's dyes stay.
                ("chest", Look::Slot(slot("chest", 10, vec![1, 1]))),
                // A new piece replaces the old one.
                ("boot", Look::Slot(slot("boot", 31, vec![]))),
                // Nothing on the legs: the undersuit's.
                ("leg", Look::Bare),
                // A helmet is put on; then hidden.
                ("face", Look::Slot(slot("face", 40, vec![]))),
                ("hand", Look::Keep),
            ],
            &undersuit,
            &Colours::default(),
            false,
        );
        let get = |n: &str| a.slot(n).cloned();
        assert_eq!(get("chest").unwrap().hues, vec![5, 6]);
        assert_eq!(get("boot").unwrap().model, 31);
        assert_eq!(get("leg").unwrap().model, 99);
        assert_eq!(get("face").unwrap().model, 40);
        assert_eq!(get("head").unwrap().model, 1);
        // The same model picked as a style shows the style's own colours.
        let style = [("chest", Look::Style(slot("chest", 10, vec![1, 2])))];
        dress_in(&mut a, &style, &undersuit, &Colours::default(), false);
        assert_eq!(a.slot("chest").unwrap().hues, vec![1, 2]);
        dress_in(&mut a, &[], &undersuit, &Colours::default(), true);
        assert!(a.slot("face").is_none());
        assert!(a.slot("head").is_some());
    }

    #[test]
    fn an_outfits_colours_go_over_the_pieces_worn() {
        use super::super::outfitter::Tint;
        use swtor_world::appearance::{HUE_KEEP, custom_hue};
        let look = || Appearance {
            body_type: "bfa".into(),
            slots: vec![
                slot("chest", 10, vec![5, 6]),
                slot("hand", 11, vec![]),
                slot("boot", 12, vec![7]),
                slot("leg", 99, vec![]),
            ],
        };
        let bare_legs = [("leg", Look::Bare)];
        let undersuit = [slot("leg", 99, vec![])];
        let mut colours = Colours::default();
        // One half of the gloves, both of the boots: the rest stays.
        colours.tints[1][1] = Tint::Custom([1, 2, 3]);
        colours.tints[4][0] = Tint::Palette(40);
        colours.tints[3] = [Tint::Palette(40); 2];
        let mut a = look();
        dress_in(&mut a, &bare_legs, &undersuit, &colours, false);
        let hues = |a: &Appearance, n: &str| a.slot(n).unwrap().hues.clone();
        assert_eq!(hues(&a, "chest"), vec![5, 6]);
        assert_eq!(hues(&a, "hand"), vec![HUE_KEEP, custom_hue([1, 2, 3])]);
        assert_eq!(hues(&a, "boot"), vec![40, 7]);
        // The undersuit is not dyed.
        assert!(hues(&a, "leg").is_empty());
        // Matched to the chest, with a piece's own colour over it.
        colours.match_chest = true;
        colours.tints[6][0] = Tint::Palette(41);
        let mut a = look();
        dress_in(&mut a, &bare_legs, &undersuit, &colours, false);
        assert_eq!(hues(&a, "chest"), vec![41, 6]);
        assert_eq!(hues(&a, "hand"), vec![41, custom_hue([1, 2, 3])]);
        assert_eq!(hues(&a, "boot"), vec![40, 6]);
    }
}
