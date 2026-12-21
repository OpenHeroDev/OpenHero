//! Binary-verified Character Sheet, GearPanel, Outfitter, and Vanity queries
//! (`ui_hud.swf` sprites 20518, 20607, 20933, 20972, 21588).

use crate::Value;
use crate::game::GameData;
use crate::panels::item_slot_tuple;

/// Handle Character Sheet, GearPanel, Outfitter, and Vanity ExternalInterface queries.
pub fn handle(game: &GameData, name: &str) -> Option<Value> {
    let val = match name {
        "getsCharacterSheetDamageTooltip" => Value::String(game.char_sheet().damage_tooltip),
        "getsCharacterSheetSurvivabilityTooltip" => {
            Value::String(game.char_sheet().survivability_tooltip)
        }
        "getsCharacterSheetSupportTooltip" => Value::String(game.char_sheet().support_tooltip),
        "getsCharacterSheetItemRatingTooltip" => {
            Value::String(game.char_sheet().item_rating_tooltip)
        }
        "getsPlayerDamageStat" => Value::List(vec![
            Value::String("DAMAGE".into()),
            Value::String(game.char_sheet().damage_stat),
        ]),
        "getsPlayerSurvivabilityStat" => Value::List(vec![
            Value::String("SURVIVABILITY".into()),
            Value::String(game.char_sheet().survivability_stat),
        ]),
        "getsPlayerSupportStat" => Value::List(vec![
            Value::String("SUPPORT".into()),
            Value::String(game.char_sheet().support_stat),
        ]),
        "getsPlayerItemRankStat" => Value::List(vec![
            Value::String("ITEM RATING".into()),
            Value::String(game.char_sheet().item_rating_stat),
        ]),
        "getsPlayerEquipmentSlotInfo" => {
            // Flat 5-tuples `(slotNum, slotType, tooltip, icon, appearanceType)`
            // matching `GearPanel.setChildVars` (`nSlotOffset = 1`, `nNumEquipment = 15`).
            const SLOTS: [(f64, &str, &str); 15] = [
                (1.0, "Ear", "slot_ear"),
                (2.0, "Implant", "slot_implant"),
                (3.0, "Implant", "slot_implant"),
                (4.0, "Wrists", "slot_wrists"),
                (5.0, "Relic", "slot_relic"),
                (6.0, "Relic", "slot_relic"),
                (7.0, "Main Hand", "slot_weapon_main"),
                (8.0, "Offhand", "slot_focus"),
                (9.0, "Feet", "slot_feet"),
                (10.0, "Legs", "slot_legs"),
                (11.0, "Waist", "slot_waist"),
                (12.0, "Hands", "slot_hands"),
                (13.0, "Chest", "slot_chest"),
                (14.0, "Head", "slot_head"),
                (15.0, "Tactical", "slot_tactical"),
            ];
            let mut out = Vec::with_capacity(SLOTS.len() * 5);
            for (num, tip, icon) in SLOTS {
                out.push(Value::Number(num));
                out.push(Value::Number(num));
                out.push(Value::String(tip.to_string()));
                out.push(Value::String(icon.to_string()));
                out.push(Value::Number(0.0));
            }
            Value::List(out)
        }
        "getsPlayerEquipmentSlots" => {
            // `SlotPanel.setupSlotValues` reads flat 10-element tuples:
            // `[slotNum, 6, itemID, name, icon, qty, quality, containerID, timerID, rangeEnum]`.
            let slots = game.equipped_slots();
            let mut out = Vec::with_capacity(slots.len() * 10);
            for (slot_num, item) in &slots {
                out.extend(item_slot_tuple(*slot_num, item));
            }
            Value::List(out)
        }
        "getsVanityHiddenHelmet" => Value::Bool(game.char_sheet().hide_helmet),
        "getsActiveEraDetails" => Value::List(vec![
            Value::Number(1.0),                  // era.id
            Value::String("CLASS STORY".into()), // era.label
            Value::String(String::new()),        // era.image
            Value::Number(1.0),                  // era.state (ERA_STATE_ACTIVE)
            Value::Bool(true),                   // hasDeeplink
            Value::Number(2.0),                  // deeplink.m_type (DP_WINDOW)
            Value::Number(1.0),                  // deeplink.m_id
            Value::Number(1.0),                  // deeplink.m_ownerId
            Value::Number(1.0),                  // deeplink.m_state (DP_STATE_OK)
            Value::String(String::new()),        // deeplink.disabledTooltipText
            Value::String("CLASS STORY".into()), // deeplink.label
            Value::Number(0.0),                  // deeplink.colorFrame index
        ]),
        "getsCompanionVanityHiddenHelmet" => Value::Bool(false),
        "GetPlayerCanUseHideHelmet"
        | "GetCompanionCanUseHideHelmet"
        | "GetCurrentPlayerOutfitCanUseColorMatch"
        | "GetCurrentCompanionOutfitCanUseColorMatch"
        | "getsVanityHideHelmetPaidPermission"
        | "getsColorMatchPaidPermission"
        | "getsCanMakeOutfitModifications"
        | "getsVanityLegacyNamePaidPermission"
        | "getsVanitySelectTitlePaidPermission" => Value::Bool(true),
        "getsHasArmorProficiency" => Value::Bool(game.char_sheet().has_armor_proficiency),
        "getsPlayerIsDarksideCorruptionShown" => {
            Value::Bool(game.char_sheet().dark_side_corruption)
        }
        "getsPlayerUnifyColorInfo" => {
            let unified = game.char_sheet().unify_colors;
            Value::List(vec![Value::Bool(unified); 15])
        }
        _ => return None,
    };

    Some(val)
}
