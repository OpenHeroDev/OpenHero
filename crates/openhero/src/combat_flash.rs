//! Thin Flash-HUD-typed bridges for combat, armory, and loot so `viewer_combat`
//! stays decoupled from `crates/openhero/src/flash/**` and `flash_hud` without
//! editing any Flash HUD source files.

use bevy::prelude::*;
use openhero_state::{FlashInputState, Game, PLAYER, QuestIndex};
use viewer_combat::loot::{
    AREA_LOOT_RADIUS_M, CorpseLoot, Held, area_loot_targets, item_info, settle, take, take_credits,
};

/// Mirrors Flash HUD typing and character-select state into
/// `openhero_state::FlashInputState` right before `combat_input::read_input`.
pub(crate) fn sync_flash_input_state(
    mut state: ResMut<FlashInputState>,
    #[cfg(feature = "flash_hud")] overlay: Option<Res<crate::flash::Overlay>>,
) {
    #[cfg(feature = "flash_hud")]
    let (typing, charselect_active) = (
        // The saber workbench has its own use for the keys and the gamepad.
        overlay
            .as_ref()
            .is_some_and(|o| o.typing() || crate::flash::saber_bench::takes_keys(o)),
        crate::charselect::active(),
    );
    #[cfg(not(feature = "flash_hud"))]
    let (typing, charselect_active) = (false, false);
    if state.typing != typing || state.charselect_active != charselect_active {
        state.typing = typing;
        state.charselect_active = charselect_active;
    }
}

#[cfg(feature = "flash_hud")]
pub(crate) fn push_mail_hud_sync(
    thread: &flash_hud::HudThread,
    inbox: &swtor_world::mail::MailInbox,
    open_window: Option<bool>,
) {
    use flash_hud::Value;

    let unread = inbox.unread_count() as f64;
    let has_unread = inbox.has_unread();
    thread.invoke(
        "toggleMailIndicator",
        vec![
            Value::Bool(has_unread),
            Value::Number(unread),
            Value::Bool(open_window.unwrap_or(false)),
        ],
    );

    if let Some(open) = open_window {
        thread.invoke("setShowMailWindow", vec![Value::Bool(open)]);
        if open {
            let mut args = Vec::with_capacity(inbox.messages.len() * 9);
            for msg in &inbox.messages {
                let flags = if msg.read { 1.0 } else { 0.0 };
                args.push(Value::Number(msg.id as f64));
                args.push(Value::Number(flags));
                args.push(Value::Number(0.0)); // age
                args.push(Value::Number(30.0)); // expireTime (days)
                args.push(Value::Number(msg.unclaimed_attachment_count() as f64));
                args.push(Value::Number(msg.unclaimed_credits() as f64));
                args.push(Value::String(msg.sender.clone()));
                args.push(Value::String(msg.subject.clone()));
                args.push(Value::Bool(false)); // disabledFlag
            }
            thread.invoke("setMailHeaders", args);
        }
    }
}

/// Puts a looted item in the bag: onto a stack of the same record when one
/// has room (junk stacks, `itmStackSize`), else in the first free slot.
#[cfg(feature = "flash_hud")]
pub(crate) fn put_in_bag(
    inventory: &mut crate::flash::inventory_ui::PlayerInventory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    record: &str,
) -> bool {
    let most = crate::flash::inventory_ui::item_fields(install, catalog, record)
        .and_then(|f| fmt_swtor::gom::known::ItemRecord::from_fields(&f).stack_size)
        .unwrap_or(1)
        .max(1) as u32;
    if stack_onto(inventory, record, most) {
        return true;
    }
    inventory
        .add_item_to_bag(install, catalog, record)
        .is_some()
}

/// Adds one to a bag stack of `record` holding fewer than `most`.
#[cfg(feature = "flash_hud")]
pub(crate) fn stack_onto(
    inventory: &mut crate::flash::inventory_ui::PlayerInventory,
    record: &str,
    most: u32,
) -> bool {
    if most <= 1 {
        return false;
    }
    let records = &inventory.item_records;
    let Some(item) = inventory
        .bag
        .iter_mut()
        .flatten()
        .find(|it| it.stack_count < most && records.get(&it.id).is_some_and(|r| r == record))
    else {
        return false;
    };
    item.stack_count += 1;
    inventory.dirty = true;
    true
}

/// Without SWTOR's HUD there is no loot window: a right-click on a corpse
/// takes everything it holds (including nearby corpses via Area Loot).
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_without_hud(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut loot: ResMut<CorpseLoot>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    #[cfg(feature = "flash_hud")] mut inventory: Option<
        ResMut<crate::flash::inventory_ui::PlayerInventory>,
    >,
    #[cfg(feature = "flash_hud")] mut taxis: Option<ResMut<crate::taxi::Taxis>>,
) {
    if game.flash_hud {
        return;
    }
    let Some(corpse) = game.loot_request.take() else {
        return;
    };
    let Some(missions) = index.loaded() else {
        return;
    };
    let targets = area_loot_targets(&game, &loot, corpse, AREA_LOOT_RADIUS_M);
    let mut credits = 0u32;
    for &target in &targets {
        credits = credits.saturating_add(take_credits(&mut game, &mut loot, target));
    }
    #[cfg(feature = "flash_hud")]
    if let Some(t) = taxis.as_deref_mut() {
        t.set_credits(t.credits() + i64::from(credits));
    }
    #[cfg(not(feature = "flash_hud"))]
    let _ = credits;
    for target in targets {
        let held = loot.corpses.get(&target).cloned().unwrap_or_default();
        for h in held {
            let name = match (&h, install.as_deref(), catalog.as_deref()) {
                (Held::Mission(d), Some(i), Some(c)) => item_info(&i.0, &c.0, d.item).name,
                #[cfg(feature = "flash_hud")]
                (Held::Item(r), Some(i), Some(c)) => {
                    let Some(bag) = inventory.as_deref_mut() else {
                        continue;
                    };
                    if !put_in_bag(bag, &i.0, &c.0, r) {
                        continue;
                    }
                    r.clone()
                }
                #[cfg(not(feature = "flash_hud"))]
                (Held::Item(r), _, _) => r.clone(),
                (h, _, _) => format!("{h:?}"),
            };
            take(&mut game, missions, &mut loot, target, &h, &name);
        }
        settle(&mut game, &mut loot, target);
    }
}

#[cfg(feature = "flash_hud")]
static EQUIPPED_GEAR_AURAS: std::sync::Mutex<Vec<play::AbilityId>> =
    std::sync::Mutex::new(Vec::new());

/// Synchronizes passive gear auras (proc Relics, Tacticals, and Legendary
/// Implants) and on-use click Relic abilities from the player's equipped
/// inventory slots onto `PLAYER` in `sim::World`.
#[cfg(feature = "flash_hud")]
pub(crate) fn sync_equipped_gear_auras(
    game: &mut Game,
    inventory: &crate::flash::inventory_ui::PlayerInventory,
    level: u8,
) {
    use flash_hud::hsl_enums as e;
    use sim::consumables::{
        ClickRelicKind, LegendaryImplantKind, ProcRelicKind, TacticalKind, click_relic_ability,
        legendary_implant_aura, proc_relic_aura, tactical_aura,
    };

    if let Ok(mut prev) = EQUIPPED_GEAR_AURAS.lock() {
        for id in prev.drain(..) {
            game.world.remove_aura(PLAYER, id);
        }
    }

    let mut applied = Vec::new();
    let effective_level = level.max(1);

    for slot in [e::EQUIP_SLOT_RELIC_1, e::EQUIP_SLOT_RELIC_2] {
        let Some(item) = inventory
            .equipped
            .get((slot - 1) as usize)
            .and_then(|s| s.as_ref())
        else {
            continue;
        };
        let lower = item.name.to_ascii_lowercase();
        let rec_lower = inventory
            .item_records
            .get(&item.id)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let key = format!("gear.relic.{slot}.{}", item.id);

        if lower.contains("boundless")
            || lower.contains("fatesealer")
            || lower.contains("imperiling")
            || lower.contains("ephemeral")
            || rec_lower.contains("onuse")
            || rec_lower.contains("click")
        {
            let kind = if lower.contains("fatesealer") || lower.contains("alacrity") {
                ClickRelicKind::PrimevalFatesealer
            } else if lower.contains("imperiling") || lower.contains("defense") {
                ClickRelicKind::ImperilingSerenity
            } else if lower.contains("ephemeral") || lower.contains("mending") {
                ClickRelicKind::EphemeralMending
            } else {
                ClickRelicKind::BoundlessAges
            };
            let ability_id = play::rotation::ability(&key);
            let buff_id = play::rotation::ability(&format!("{key}.buff"));
            let def = click_relic_ability(ability_id, buff_id, kind, effective_level);
            if !game.world.abilities.iter().any(|a| a.id == ability_id) {
                game.world.abilities.push(def);
            }
        } else {
            let kind = if lower.contains("focused") || lower.contains("retribution") {
                ProcRelicKind::FocusedRetribution
            } else if lower.contains("devastating") || lower.contains("vengeance") {
                ProcRelicKind::DevastatingVengeance
            } else if lower.contains("shield") || lower.contains("amplification") {
                ProcRelicKind::ShieldAmplification
            } else if lower.contains("fortunate") || lower.contains("redoubt") {
                ProcRelicKind::FortunateRedoubt
            } else {
                ProcRelicKind::SerendipitousAssault
            };
            let passive_id = play::rotation::ability(&key);
            let buff_id = play::rotation::ability(&format!("{key}.buff"));
            let aura = proc_relic_aura(passive_id, buff_id, kind, effective_level);
            game.world.apply_aura(PLAYER, PLAYER, &aura);
            applied.push(passive_id);
        }
    }

    if let Some(item) = inventory
        .equipped
        .get((e::EQUIP_SLOT_TACTICAL - 1) as usize)
        .and_then(|s| s.as_ref())
    {
        let lower = item.name.to_ascii_lowercase();
        let kind = if lower.contains("grit") {
            TacticalKind::GritTeeth
        } else if lower.contains("life") || lower.contains("warden") {
            TacticalKind::LifeWarden
        } else if lower.contains("cauterized") || lower.contains("coronary") {
            TacticalKind::CauterizedCoronary
        } else if lower.contains("spitfire") {
            TacticalKind::Spitfire
        } else {
            TacticalKind::OverwhelmingOffense
        };
        let id = play::rotation::ability(&format!("gear.tactical.{}", item.id));
        let aura = tactical_aura(id, kind);
        game.world.apply_aura(PLAYER, PLAYER, &aura);
        applied.push(id);
    }

    for slot in [e::EQUIP_SLOT_IMPLANT_1, e::EQUIP_SLOT_IMPLANT_2] {
        let Some(item) = inventory
            .equipped
            .get((slot - 1) as usize)
            .and_then(|s| s.as_ref())
        else {
            continue;
        };
        let lower = item.name.to_ascii_lowercase();
        let kind = if lower.contains("force training") {
            Some(LegendaryImplantKind::ForceTraining)
        } else if lower.contains("ballistic") {
            Some(LegendaryImplantKind::BallisticConcentrator)
        } else if lower.contains("retaliator") {
            Some(LegendaryImplantKind::Retaliators)
        } else if lower.contains("dynamic force") {
            Some(LegendaryImplantKind::DynamicForce)
        } else if lower.contains("locked") {
            Some(LegendaryImplantKind::LockedAndLoaded)
        } else if lower.contains("overclocked") {
            Some(LegendaryImplantKind::Overclocked)
        } else if lower.contains("legendary") || item.quality >= 4 {
            Some(LegendaryImplantKind::ForceTraining)
        } else {
            None
        };
        if let Some(kind) = kind {
            let id = play::rotation::ability(&format!("gear.implant.{slot}.{}", item.id));
            let aura = legendary_implant_aura(id, kind);
            game.world.apply_aura(PLAYER, PLAYER, &aura);
            applied.push(id);
        }
    }

    if let Ok(mut prev) = EQUIPPED_GEAR_AURAS.lock() {
        *prev = applied;
    }
}

#[cfg(all(test, feature = "flash_hud"))]
mod tests {
    use super::*;

    #[test]
    fn junk_stacks_onto_its_own_record_up_to_its_most() {
        let pelt = "itm.loot.global.junk.beast.level_002";
        let mut inv = crate::flash::inventory_ui::PlayerInventory::default();
        let item = flash_hud::panels::ItemEntry {
            name: "Pelt".into(),
            stack_count: 1,
            ..Default::default()
        };
        let slot = inv.put_in_bag(item, Some(pelt)).unwrap();
        assert!(stack_onto(&mut inv, pelt, 2));
        assert_eq!(inv.find_bag(slot).unwrap().stack_count, 2);
        assert!(!stack_onto(&mut inv, pelt, 2), "a full stack");
        assert!(!stack_onto(&mut inv, "itm.other", 40), "another record");
        assert!(!stack_onto(&mut inv, pelt, 1), "gear does not stack");
    }
}
