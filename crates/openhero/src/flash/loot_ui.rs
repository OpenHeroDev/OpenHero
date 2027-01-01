//! SWTOR's loot window and the inventory's MISSION ITEMS tab.
//!
//! The loot window is `ui_hud`'s `as.UI.Window.LootWindow.LootWindow`
//! (window id `LootWindow`, loads `bwaui_loot_window`, opens at the mouse).
//! The game fills it with `setLootName(name)` and one
//! `onChangedLootSlot(slot, type, ...)` per item (the slot counted from 0,
//! then an icon id's type and its values, as an inventory slot's), then
//! `showLootWindow(show, masterLooter)`: `true` wakes it, `false` puts it to
//! sleep; a master looter's window hides TAKE ALL. Clicking an item sends
//! `cmdUseItem(id, shift, alt)`, TAKE ALL `cmdLootTakeAll()`, and the window
//! closing (its X, Escape, or our `showLootWindow(false)`) `cmdCloseLootWindow()`.
//!
//! The MISSION ITEMS tab is `MissionInventoryPanel`, whose data
//! (`MissionInventoryData`, an `InventoryData`) takes `onChangedInventoryQuestSlot`
//! as the bag takes `onChangedInventorySlot`: the slot counted from 1 and an
//! item's values, or the slot and no type to empty it. It shows the items the
//! player's held missions hold ([`swtor_world::quests::Missions::held_items`])
//! whose slot list names the quest container; an item leaves when its
//! mission takes it back or ends.

use std::collections::HashMap;

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::panels::{ItemEntry, item_slot_tuple};
use play::EntityId;

use super::Overlay;
use super::inventory_ui::{PlayerInventory, item_from_record};
use crate::loot::{CorpseLoot, Held, ItemInfo, gui_string, item_info, strings};
use crate::loot_tables::QUALITY_CHEAP;

/// How far from a corpse the window stays open: the interact reach and a
/// little more (estimate of the client's rule).
const KEEP_OPEN_M: f32 = play::interact::DEFAULT_INTERACT_REACH_M + 1.0;
/// The HUD's panels finish loading a little after its first frame.
const SETTLE_SECS: f32 = 3.0;
/// After the inventory opens, its tabs are sent their slots again this long
/// later, once its panels exist to take them.
const TAB_RESEND_SECS: f32 = 0.4;
/// The chat colour of loot lines.
const LOOT_CHAT_COLOUR: u32 = 0x66CCFF;

/// A loot window slot's item id: kept apart from the bag's ids.
fn loot_item_id(corpse: EntityId, slot: usize) -> u32 {
    0x7000_0000 | (corpse.0 & 0xf_ffff) << 4 | (slot as u32 & 0xf)
}

/// A mission item's id in the MISSION ITEMS tab.
fn mission_item_id(item: u64) -> u32 {
    0x6000_0000 | (item as u32 & 0x0fff_ffff)
}

/// A mission item's entry.
fn mission_entry(id: u32, info: &ItemInfo, count: u32) -> ItemEntry {
    ItemEntry {
        id,
        name: info.name.clone(),
        icon: info.icon.clone(),
        quality: info.quality,
        stack_count: count,
        owner_id: super::PLAYER_ID as u32,
        ..Default::default()
    }
}

/// One item's slot values (`item_slot_tuple`'s layout).
#[cfg(test)]
fn slot_args(slot: u8, id: u32, info: &ItemInfo, count: u32) -> Vec<Value> {
    item_slot_tuple(slot, &mission_entry(id, info, count)).to_vec()
}

/// What the loot window shows.
#[derive(Default)]
pub(super) struct Window {
    corpse: Option<EntityId>,
    /// Each slot's source corpse and item (by slot), emptied as it is taken.
    slots: Vec<Option<(EntityId, Held)>>,
}

/// The loot window's and the MISSION ITEMS tab's state between frames.
#[derive(Default)]
pub(super) struct State {
    /// Mission items' looks, by record id.
    items: HashMap<u64, ItemInfo>,
    /// Estimated items' entries, by record.
    gear: HashMap<String, Option<ItemEntry>>,
    window: Window,
    tab: Option<Vec<(u64, i64)>>,
    shown_for: f32,
    resend_at: Option<f32>,
    inventory_was_open: bool,
}

fn loot_target_name(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> String {
    g.foe_names
        .get(&id)
        .cloned()
        .or_else(|| {
            loot.chests
                .get(&id)
                .and_then(|interactable_id| {
                    g.interactables.iter().find(|i| i.id == *interactable_id)
                })
                .map(|i| i.name.clone())
        })
        .unwrap_or_else(|| format!("#{}", id.0))
}

fn loot_target_position(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> Option<Vec3> {
    g.world
        .unit(id)
        .map(|c| crate::to_bevy(c.position))
        .or_else(|| {
            loot.chests
                .get(&id)
                .and_then(|interactable_id| {
                    g.interactables.iter().find(|i| i.id == *interactable_id)
                })
                .map(|i| Vec3::from(i.position))
        })
}

fn is_loot_target_far(g: &crate::Game, loot: &CorpseLoot, id: EntityId) -> bool {
    match (
        loot_target_position(g, loot, id),
        g.world.unit(crate::PLAYER),
    ) {
        (Some(target_pos), Some(p)) => {
            target_pos.distance(crate::to_bevy(p.position)) > KEEP_OPEN_M
        }
        _ => true,
    }
}

fn chat(o: &Overlay, text: String) {
    o.thread.invoke(
        "addChatMessage",
        vec![
            Value::Number(0.0),
            Value::Number(f64::from(LOOT_CHAT_COLOUR)),
            Value::String(text),
        ],
    );
}

/// The chat line for a body or a chest that held only credits. The loot window
/// says the same for one that holds items too.
fn received_credits(credits: u32) -> String {
    let amount = crate::taxi::credits_text(i64::from(credits));
    let unit = if credits == 1 { "credit" } else { "credits" };
    format!("Received: {amount} {unit}")
}

/// Opens, fills and answers the loot window, and keeps the MISSION ITEMS tab
/// up to date.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut index: ResMut<crate::QuestIndex>,
    mut loot: ResMut<CorpseLoot>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut inventory: ResMut<PlayerInventory>,
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
    mut state: Local<State>,
) {
    let Some(mut o) = overlay else { return };
    o.loot_open = state.window.corpse.is_some();
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    let state = &mut *state;
    let items = &mut state.items;
    let mut info = |item: u64| {
        items
            .entry(item)
            .or_insert_with(|| item_info(&install.0, &catalog.0, item))
            .clone()
    };
    let gear = &mut state.gear;
    let mut entry = |held: &Held, id: u32, info: &mut dyn FnMut(u64) -> ItemInfo| -> ItemEntry {
        match held {
            Held::Mission(d) => mission_entry(id, &info(d.item), 1),
            Held::Item(record) => {
                let mut e = gear
                    .entry(record.clone())
                    .or_insert_with(|| item_from_record(&install.0, &catalog.0, record))
                    .clone()
                    .unwrap_or_else(|| ItemEntry {
                        name: record.rsplit('.').next().unwrap_or(record).to_string(),
                        quality: QUALITY_CHEAP,
                        ..Default::default()
                    });
                // Junk names no quality: grey.
                if e.quality == 0 {
                    e.quality = QUALITY_CHEAP;
                }
                e.id = id;
                e.stack_count = 1;
                e.owner_id = super::PLAYER_ID as u32;
                e
            }
        }
    };
    let commands = std::mem::take(&mut o.loot_commands);
    let request = game.loot_request.take();
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    let window = &mut state.window;
    super::destroy::process(&o, &install.0, &mut inventory, g, missions);

    // The window's buttons and clicks.
    for (name, id) in commands {
        if let Some(choice_str) = name.strip_prefix("cmdGroupLootSelection:") {
            if let Some(roll_id) = id {
                let choice = match choice_str.parse::<u32>().unwrap_or(0) {
                    2 => crate::loot::RollChoice::Need,
                    1 => crate::loot::RollChoice::Greed,
                    _ => crate::loot::RollChoice::Pass,
                };
                crate::loot::submit_loot_roll(&mut loot, roll_id, crate::PLAYER, choice);
            }
            continue;
        }
        let Some(corpse) = window.corpse else {
            continue;
        };
        let master_looter = loot.loot_mode == crate::loot::LootMode::MasterLooter;
        let wanted: Vec<usize> = match (name.as_str(), id) {
            ("take", Some(id)) => (0..window.slots.len())
                .filter(|&s| loot_item_id(corpse, s) == id)
                .collect(),
            ("cmdLootTakeAll", _) if !master_looter => (0..window.slots.len()).collect(),
            ("cmdCloseLootWindow", _) => {
                // The movie sends this when its own X closed the window. It
                // also comes from Escape and from a gamepad's B, and then the
                // movie still shows the window. The answer to this finds no
                // corpse and ends above.
                o.thread.invoke(
                    "showLootWindow",
                    vec![Value::Bool(false), Value::Bool(false)],
                );
                *window = Window::default();
                o.loot_window_items.clear();
                continue;
            }
            _ => continue,
        };
        for slot in wanted {
            let Some((source_corpse, held)) = window.slots[slot].clone() else {
                continue;
            };
            let item = entry(&held, loot_item_id(corpse, slot), &mut info);
            if let Held::Item(record) = &held {
                if !crate::loot::put_in_bag(&mut inventory, &install.0, &catalog.0, record) {
                    if inventory.first_free().is_some() {
                        warn!("loot: {record} could not be read into the bag");
                    } else {
                        // SWTOR's message for a full bag; the item stays on
                        // the body.
                        let full =
                            gui_string(&install.0, strings::CONTAINER, strings::INVENTORY_FULL)
                                .unwrap_or_else(|| "Your inventory is full!".into());
                        info!("loot: {full} ({} stays)", item.name);
                        chat(&o, full);
                    }
                    continue;
                }
                if let Some(line) = gui_string(&install.0, strings::LOOT, strings::RECEIVED_ITEM) {
                    chat(&o, crate::loot::fill_tokens(&line, &item.name));
                }
            }
            if master_looter {
                let recipient = loot.master_looter.unwrap_or(crate::PLAYER);
                if crate::loot::award_master_loot(
                    g,
                    missions,
                    &mut loot,
                    source_corpse,
                    &held,
                    &item.name,
                    recipient,
                    "Master Looter",
                ) {
                    window.slots[slot] = None;
                    o.thread.invoke(
                        "onChangedLootSlot",
                        vec![Value::Number(slot as f64), Value::Null],
                    );
                }
            } else if crate::loot::take(g, missions, &mut loot, source_corpse, &held, &item.name) {
                window.slots[slot] = None;
                o.thread.invoke(
                    "onChangedLootSlot",
                    vec![Value::Number(slot as f64), Value::Null],
                );
            }
        }
        if name == "cmdLootTakeAll" || window.slots.iter().all(Option::is_none) {
            // TAKE ALL closes the window (what a full bag left stays on
            // the body for another look).
            o.thread.invoke(
                "showLootWindow",
                vec![Value::Bool(false), Value::Bool(false)],
            );
            *window = Window::default();
            o.loot_window_items.clear();
        }
    }

    // A right-click on a corpse in reach opens it (aggregating nearby
    // corpses via Area Loot); its credits are received at once.
    if let Some(corpse) = request {
        let (targets, held, _) =
            crate::loot::collect_area_loot(g, &loot, corpse, crate::loot::AREA_LOOT_RADIUS_M);
        let mut credits = 0u32;
        for &target in &targets {
            credits = credits.saturating_add(crate::loot::take_credits(g, &mut loot, target));
        }
        if credits > 0
            && let Some(t) = taxis.as_deref_mut()
        {
            t.set_credits(t.credits() + i64::from(credits));
        }
        for target in targets {
            crate::loot::settle(g, &mut loot, target);
        }
        if held.is_empty() {
            // Credits alone open no window. There is nothing to take from it,
            // and the menus would hold the gamepad until the player closes it
            // or walks away.
            if credits > 0 {
                chat(&o, received_credits(credits));
            }
        } else {
            let name = loot_target_name(g, &loot, corpse);
            let before = window.slots.len();
            o.thread
                .invoke("setLootName", vec![Value::String(name.clone())]);
            o.loot_window_items.clear();
            for (slot, (source_corpse, h)) in held.iter().enumerate() {
                let id = loot_item_id(corpse, slot);
                let item = entry(h, id, &mut info);
                if g.world
                    .units
                    .iter()
                    .filter(|u| u.party != 0 && u.alive())
                    .count()
                    > 1
                    && crate::loot::requires_group_roll(&loot, 2, h)
                {
                    let participants = vec![(crate::PLAYER, "Player".into())];
                    let _roll_id = crate::loot::start_loot_roll(
                        &mut loot,
                        *source_corpse,
                        h.clone(),
                        item.name.clone(),
                        participants,
                        g.world.now,
                    );
                }
                o.thread.set_item(item.clone());
                let mut args = item_slot_tuple(slot as u8, &item).to_vec();
                args[0] = Value::Number(slot as f64);
                o.thread.invoke("onChangedLootSlot", args);
                o.loot_window_items.push(id);
            }
            for slot in held.len()..before {
                o.thread.invoke(
                    "onChangedLootSlot",
                    vec![Value::Number(slot as f64), Value::Null],
                );
            }
            if credits > 0 {
                o.thread
                    .invoke("setGiftBoxMoney", vec![Value::Number(f64::from(credits))]);
            }
            o.thread.invoke(
                "showLootWindow",
                vec![
                    Value::Bool(true),
                    Value::Bool(loot.loot_mode == crate::loot::LootMode::MasterLooter),
                ],
            );
            info!(
                "loot window: {name}, {} item(s), {credits} credits",
                held.len()
            );
            *window = Window {
                corpse: Some(corpse),
                slots: held.into_iter().map(Some).collect(),
            };
        }
    }

    // Walking away closes it.
    if let Some(corpse) = window.corpse
        && is_loot_target_far(g, &loot, corpse)
    {
        o.thread.invoke(
            "showLootWindow",
            vec![Value::Bool(false), Value::Bool(false)],
        );
        *window = Window::default();
        o.loot_window_items.clear();
    }

    // The MISSION ITEMS tab.
    if !o.shown {
        return;
    }
    state.shown_for += time.delta_secs();
    if state.shown_for < SETTLE_SECS {
        return;
    }
    if o.inventory_open && !state.inventory_was_open {
        state.resend_at = Some(state.shown_for + TAB_RESEND_SECS);
    }
    state.inventory_was_open = o.inventory_open;
    let held_items: Vec<_> = missions
        .held_items(&g.world.quests)
        .into_iter()
        .filter(|h| info(h.item).mission)
        .collect();
    let held: Vec<(u64, i64)> = held_items.iter().map(|h| (h.item, h.count)).collect();
    let resend = state.resend_at.is_some_and(|at| state.shown_for >= at);
    if state.tab.as_ref() == Some(&held) && !resend {
        return;
    }
    if resend {
        state.resend_at = None;
    }
    let before = state.tab.as_ref().map_or(0, Vec::len);
    let mut shown = Vec::with_capacity(held_items.len());
    for (i, h) in held_items.iter().enumerate() {
        let slot = (i + 1) as u8;
        let entry = mission_entry(mission_item_id(h.item), &info(h.item), h.count as u32);
        // Its tooltip, and what a drag of it carries (`destroy`).
        o.thread.set_item(entry.clone());
        super::destroy::remember_mission_item(entry.clone(), h.mission, h.item);
        o.thread.invoke(
            "onChangedInventoryQuestSlot",
            item_slot_tuple(slot, &entry).to_vec(),
        );
        shown.push(entry);
    }
    o.mission_items = shown;
    for slot in held.len()..before {
        o.thread.invoke(
            "onChangedInventoryQuestSlot",
            vec![Value::Number((slot + 1) as f64), Value::Null],
        );
    }
    if state.tab.as_ref() != Some(&held) {
        info!("mission items: {} held", held.len());
    }
    state.tab = Some(held);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: EntityId = EntityId(900);

    /// A game in which the player has just opened a dead enemy at their feet.
    /// The body holds 25 credits and `items`.
    fn opened_body(tag: &str, items: Vec<Held>) -> App {
        let dir = std::env::temp_dir().join(format!("openhero_loot_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let mut g = crate::new_game(false);
        let feet = g.world.unit(crate::PLAYER).unwrap().position;
        let mut foe = sim::Unit::new(BODY, 100, feet, true);
        foe.hp = 0;
        g.world.units.push(foe);
        g.corpse_loot.insert(BODY, None);
        g.loot_request = Some(BODY);
        let mut loot = CorpseLoot::default();
        loot.credits.insert(BODY, 25);
        if !items.is_empty() {
            loot.corpses.insert(BODY, items);
        }

        let mut app = App::new();
        app.insert_resource(Overlay::fresh(
            flash_hud::HudThread::start(|| Err("headless".into()), 64, 64),
            Handle::default(),
            None,
            (64, 64),
            1.0,
        ))
        .insert_resource(g)
        .insert_resource(loot)
        .insert_resource(crate::QuestIndex {
            missions: Some(swtor_world::quests::Missions::from_list(vec![])),
            ..Default::default()
        })
        .insert_resource(viewer::SharedInstall(install.into()))
        .insert_resource(viewer::SharedCatalog(Default::default()))
        .init_resource::<PlayerInventory>()
        .init_resource::<Time>()
        .add_systems(Update, sync);
        // The second update is the first that sees what the last one opened.
        app.update();
        app.update();
        app
    }

    fn window_open(app: &App) -> bool {
        app.world().resource::<Overlay>().loot_open
    }

    #[test]
    fn a_body_with_only_credits_opens_no_window() {
        let app = opened_body("credits", vec![]);
        assert!(!window_open(&app));
        // The player has the credits, and there is nothing left to loot.
        let game = app.world().resource::<crate::Game>();
        assert!(game.log.iter().any(|line| line == "looted 25 credits"));
        assert!(game.corpse_loot[&BODY].is_some());
        assert!(!crate::loot::holds_anything(
            app.world().resource::<CorpseLoot>(),
            BODY
        ));
    }

    #[test]
    fn a_body_with_an_item_opens_the_window_until_it_is_closed() {
        let junk = Held::Item("itm.loot.global.junk.npctribal.level_002".into());
        let mut app = opened_body("item", vec![junk]);
        assert!(window_open(&app));
        app.world_mut()
            .resource_mut::<Overlay>()
            .loot_commands
            .push(("cmdCloseLootWindow".into(), None));
        app.update();
        app.update();
        assert!(!window_open(&app));
        // The item stays on the body for another look.
        assert!(app.world().resource::<crate::Game>().corpse_loot[&BODY].is_none());
    }

    #[test]
    fn the_chat_says_how_many_credits_a_body_had() {
        assert_eq!(received_credits(1), "Received: 1 credit");
        assert_eq!(received_credits(1_250), "Received: 1,250 credits");
    }

    #[test]
    fn loot_and_mission_item_ids_stay_out_of_the_bag_s() {
        // The bag's items are 9001.. and 9101..; the window's and the tab's
        // have their own high bits.
        let id = loot_item_id(EntityId(42), 3);
        assert_eq!(id >> 28, 0x7);
        assert_ne!(loot_item_id(EntityId(42), 2), id);
        assert_ne!(loot_item_id(EntityId(43), 3), id);
        assert_eq!(mission_item_id(0xe000_6576_ff76_6533) >> 28, 0x6);
    }

    #[test]
    fn a_slot_is_an_inventory_slot_s_ten_values() {
        let info = ItemInfo {
            name: "Flesh Raider Lieutenant's Key".into(),
            icon: "bonekey".into(),
            quality: 3,
            mission: true,
        };
        let args = slot_args(1, 0x6000_0001, &info, 1);
        assert_eq!(args.len(), 10);
        assert_eq!(args[0], Value::Number(1.0));
        assert_eq!(args[1], Value::Number(flash_hud::panels::ICON_TYPE_ITEM));
        assert_eq!(
            args[3],
            Value::String("Flesh Raider Lieutenant's Key".into())
        );
        assert_eq!(args[4], Value::String("bonekey".into()));
    }

    #[test]
    fn placeable_chest_resolves_name_and_position_from_interactables_and_stays_open_in_range() {
        let mut g = crate::new_game(false);
        if let Some(p) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            p.position = [0, 0, 0];
        }
        g.interactables.push(play::interact::Interactable {
            id: 1_000_042,
            name: "Security Chest".into(),
            record: "plc.esseles.security_chest".into(),
            kind: play::interact::InteractableKind::LootChest,
            position: [2.0, 0.0, 0.0],
            bounds: None,
            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });

        let mut loot = CorpseLoot::default();
        let chest_id = crate::loot::chest_entity_id(1_000_042);
        loot.chests.insert(chest_id, 1_000_042);

        assert_eq!(loot_target_name(&g, &loot, chest_id), "Security Chest");
        assert_eq!(
            loot_target_position(&g, &loot, chest_id),
            Some(Vec3::new(2.0, 0.0, 0.0))
        );
        assert!(
            !is_loot_target_far(&g, &loot, chest_id),
            "chest within KEEP_OPEN_M must not immediately close"
        );

        if let Some(p) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            p.position = [1_000, 0, 0]; // 10 m away > KEEP_OPEN_M
        }
        assert!(is_loot_target_far(&g, &loot, chest_id));
    }
}
