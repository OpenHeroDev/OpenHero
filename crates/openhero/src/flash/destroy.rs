//! Destroying an item, as SWTOR asks first.
//!
//! An item dragged out of the inventory, the character sheet's gear or the
//! MISSION ITEMS tab and dropped outside any window ends its drag on
//! `CON_DRAGGER_DESTROY`. SWTOR then asks "Do you want to destroy <item>?"
//! (`str.gui.container` 38) with YES / NO (40, 41) in the HUD's icon dialog
//! (`as.UI.Window.Dialog.DialogManager.displayIconDialogHSL`: title,
//! message, each button's text, the game function it calls and that
//! function's arguments, modal, Enter-presses-button-1, the item's icon
//! values, extra text, an upsell callback). A button calls its function
//! through `as.Cmds.cmdDialogFunctionVariableArgs`, which we name below.
//! YES removes the item; NO (or Escape, which presses button 1) leaves it
//! where it was: it never left its slot.
//!
//! A destroyed mission item is one fewer of its mission's item variable:
//! while the step that drops it is current, its foes drop another (as
//! SWTOR's server checks what the player holds); a step it already finished
//! stays finished.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::panels::ItemEntry;

use super::Overlay;
use super::inventory_ui::{
    CON_DRAGGER_INVENTORY, CON_DRAGGER_PLAYER_EQUIPMENT, EQUIP_SLOT_COUNT, PlayerInventory,
};
use crate::loot::{gui_string, strings};

/// The function the dialog's YES calls.
pub(crate) const CONFIRM: &str = "cmdOpenHeroConfirmDestroyItem";
/// The function its NO (and Escape) calls.
pub(crate) const CANCEL: &str = "cmdOpenHeroCancelDestroyItem";

/// Where the item to destroy is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Source {
    /// A bag item, by its item id.
    Bag(u32),
    /// Equipped gear, by its item id.
    Equipped(u32),
    /// A mission item: its tab id, mission and item record.
    Mission { mission: usize, item: u64 },
}

/// What the player chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Confirm,
    Cancel,
}

/// The destroy prompt's progress: asked for, shown, answered.
#[derive(Debug, Default)]
pub(crate) struct Prompt {
    /// A drop on the destroy target waiting to be asked about.
    pub(crate) asked: Option<(Source, ItemEntry)>,
    /// The item the shown dialog is about.
    pub(crate) shown: Option<(Source, ItemEntry)>,
    /// The player's answer, waiting to be applied.
    pub(crate) answer: Option<Answer>,
}

/// A drop on the destroy target a test script made (`destroy:<target>,<id>`),
/// as the HUD's `cmdDragIconEnd` would report it.
static SCRIPT_DROP: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// A test script drops what `src` (`CON_DRAGGER_*` target `src_target`)
/// holds on the destroy target.
pub(crate) fn script_drop(src_target: u32, src: u32) {
    if let Ok(mut d) = SCRIPT_DROP.lock() {
        *d = Some((src_target, src));
    }
}

static PROMPT: Mutex<Prompt> = Mutex::new(Prompt {
    asked: None,
    shown: None,
    answer: None,
});

/// The MISSION ITEMS tab's items by their tab id (for its drags).
static MISSION_ITEMS: Mutex<Option<HashMap<u32, (ItemEntry, usize, u64)>>> = Mutex::new(None);

/// The tab shows `entry` (mission `mission`'s item `item`).
pub(crate) fn remember_mission_item(entry: ItemEntry, mission: usize, item: u64) {
    if let Ok(mut m) = MISSION_ITEMS.lock() {
        m.get_or_insert_with(HashMap::new)
            .insert(entry.id, (entry, mission, item));
    }
}

/// A MISSION ITEMS tab item by its id.
pub(crate) fn mission_item(id: u32) -> Option<(ItemEntry, usize, u64)> {
    MISSION_ITEMS.lock().ok()?.as_ref()?.get(&id).cloned()
}

/// A drag from `src_target` (`CON_DRAGGER_*`) ended on the destroy target:
/// the item it carried is asked about. False when there is nothing to ask
/// about.
pub(crate) fn request(src_target: u32, src: u32, inventory: &PlayerInventory) -> bool {
    let found = match src_target {
        CON_DRAGGER_INVENTORY => inventory
            .find_bag(src)
            .map(|it| (Source::Bag(it.id), it.clone())),
        CON_DRAGGER_PLAYER_EQUIPMENT => inventory
            .find_equipped(src)
            .map(|it| (Source::Equipped(it.id), it.clone())),
        flash_hud::hsl_enums::CON_DRAGGER_INVENTORY_QUEST => {
            mission_item(src).map(|(e, mission, item)| (Source::Mission { mission, item }, e))
        }
        _ => None,
    };
    let Some(found) = found else {
        return false;
    };
    if let Ok(mut p) = PROMPT.lock() {
        p.asked = Some(found);
    }
    true
}

/// Takes the dialog's button calls; true when `name` was one.
pub(crate) fn take_command(name: &str) -> bool {
    let answer = match name {
        CONFIRM => Answer::Confirm,
        CANCEL => Answer::Cancel,
        _ => return false,
    };
    if let Ok(mut p) = PROMPT.lock() {
        p.answer = Some(answer);
    }
    true
}

/// The icon dialog's arguments for a destroy prompt.
pub(crate) fn dialog_args(message: &str, yes: &str, no: &str, item: &ItemEntry) -> Vec<Value> {
    let mut args = vec![
        Value::String(String::new()),
        Value::String(message.to_string()),
        Value::String(yes.to_string()),
        Value::String(CONFIRM.into()),
        Value::Number(0.0),
        Value::String(no.to_string()),
        Value::String(CANCEL.into()),
        Value::Number(0.0),
        // Modal; Enter presses YES (button 0).
        Value::Bool(true),
        Value::Bool(false),
    ];
    // The icon's type and its update values, as a dragged item's.
    args.extend(PlayerInventory::dragger_args_for_item(item));
    args.push(Value::String(String::new()));
    args.push(Value::Null);
    args
}

/// Removes equipped gear by its item id. False when it is not worn.
pub(crate) fn destroy_equipped(inventory: &mut PlayerInventory, id: u32) -> bool {
    let Some(at) = inventory
        .equipped
        .iter()
        .take(EQUIP_SLOT_COUNT)
        .position(|s| s.as_ref().is_some_and(|it| it.id == id))
    else {
        return false;
    };
    inventory.equipped[at] = None;
    inventory.item_records.remove(&id);
    inventory.dirty = true;
    true
}

/// Removes a bag item by its item id. False when it is not in the bag.
pub(crate) fn destroy_in_bag(inventory: &mut PlayerInventory, id: u32) -> bool {
    let Some(at) = inventory
        .bag
        .iter()
        .position(|s| s.as_ref().is_some_and(|it| it.id == id))
    else {
        return false;
    };
    inventory.item_records.remove(&id);
    inventory.destroy_bag_slot(at as u32 + 1)
}

/// Shows a waiting prompt and applies an answer. Called each frame by the
/// loot window's system, which holds what a confirmed destroy changes.
pub(super) fn process(
    o: &Overlay,
    install: &tor_vfs::Install,
    inventory: &mut PlayerInventory,
    g: &mut crate::Game,
    missions: &swtor_world::quests::Missions,
) {
    if let Some((target, src)) = SCRIPT_DROP.lock().ok().and_then(|mut d| d.take()) {
        request(target, src, inventory);
    }
    let Ok(mut p) = PROMPT.lock() else {
        return;
    };
    if let Some((source, item)) = p.asked.take() {
        let text = |id: u32, or: &str| {
            gui_string(install, strings::CONTAINER, id).unwrap_or_else(|| or.to_string())
        };
        let message = crate::loot::fill_tokens(
            &text(strings::DESTROY_PROMPT, "Do you want to destroy <<1>>?"),
            &item.name,
        );
        o.thread.invoke_function(
            "displayIconDialog",
            dialog_args(
                &message,
                &text(strings::YES, "Yes"),
                &text(strings::NO, "No"),
                &item,
            ),
        );
        info!("destroy: asked \"{message}\"");
        p.shown = Some((source, item));
        p.answer = None;
    }
    let Some(answer) = p.answer.take() else {
        return;
    };
    let Some((source, item)) = p.shown.take() else {
        return;
    };
    if answer == Answer::Cancel {
        info!("destroy: kept {}", item.name);
        return;
    }
    let done = match source {
        Source::Bag(id) => destroy_in_bag(inventory, id),
        Source::Equipped(id) => destroy_equipped(inventory, id),
        Source::Mission { mission, item } => {
            let changed = missions.destroy_item(&mut g.world.quests, mission, item);
            if changed {
                crate::story::save_quests(g);
            }
            changed
        }
    };
    let line = format!("destroyed {}", item.name);
    info!("destroy: {line} ({done})");
    if done {
        g.log.push(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, name: &str, slot: Option<u8>) -> ItemEntry {
        ItemEntry {
            id,
            name: name.into(),
            icon: "icon".into(),
            quality: 3,
            equip_slot: slot,
            stack_count: 1,
            ..Default::default()
        }
    }

    #[test]
    fn a_drop_on_destroy_asks_and_only_yes_removes() {
        let mut inv = PlayerInventory::default();
        let id = inv
            .put_in_bag(
                item(0, "Tattered Pelt", None),
                Some("itm.loot.global.junk.beast.level_002"),
            )
            .and_then(|slot| inv.find_bag(slot).map(|it| it.id))
            .unwrap();
        assert!(request(CON_DRAGGER_INVENTORY, id, &inv));
        let asked = PROMPT.lock().unwrap().asked.take();
        assert_eq!(
            asked.map(|(s, e)| (s, e.name)),
            Some((Source::Bag(id), "Tattered Pelt".into()))
        );
        // NO: the item stays.
        assert!(take_command(CANCEL));
        assert_eq!(PROMPT.lock().unwrap().answer.take(), Some(Answer::Cancel));
        assert!(inv.find_bag(id).is_some());
        // YES: gone, with its record.
        assert!(destroy_in_bag(&mut inv, id));
        assert!(inv.find_bag(id).is_none());
        assert!(!inv.item_records.contains_key(&id));
        assert!(!destroy_in_bag(&mut inv, id), "only once");
        assert!(!take_command("cmdSomethingElse"));
    }

    #[test]
    fn equipped_gear_is_destroyed_by_its_id() {
        let mut inv = PlayerInventory::default();
        inv.equipped[6] = Some(item(77, "Chestguard", Some(7)));
        assert!(
            !request(CON_DRAGGER_PLAYER_EQUIPMENT, 99, &inv),
            "nothing worn there"
        );
        assert!(destroy_equipped(&mut inv, 77));
        assert!(inv.equipped[6].is_none());
        assert!(!destroy_equipped(&mut inv, 77));
    }

    #[test]
    fn the_dialog_s_arguments_follow_display_icon_dialog() {
        let args = dialog_args(
            "Do you want to destroy Pelt?",
            "Yes",
            "No",
            &item(5, "Pelt", None),
        );
        assert_eq!(
            args[1],
            Value::String("Do you want to destroy Pelt?".into())
        );
        assert_eq!(args[3], Value::String(CONFIRM.into()));
        assert_eq!(args[4], Value::Number(0.0));
        assert_eq!(args[6], Value::String(CANCEL.into()));
        // The icon: its type, then its eight update values.
        assert_eq!(args[10], Value::Number(flash_hud::panels::ICON_TYPE_ITEM));
        assert_eq!(args.len(), 10 + 9 + 2);
    }
}
