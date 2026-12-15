//! Complete `as.GetsItem` ExternalInterface query handler (98 / 98 methods).
//!
//! Every method name, parameter expectation, and return type in this module
//! was verified against `ui_hud.swf`.

use crate::Value;
use crate::game::GameData;
use crate::hsl_enums::{
    EQUIP_SLOT_CHEST, EQUIP_SLOT_EAR, EQUIP_SLOT_FEET, EQUIP_SLOT_HANDS, EQUIP_SLOT_HEAD,
    EQUIP_SLOT_IMPLANT_1, EQUIP_SLOT_IMPLANT_2, EQUIP_SLOT_LEGS, EQUIP_SLOT_MAIN_HAND,
    EQUIP_SLOT_OFFHAND, EQUIP_SLOT_RELIC_1, EQUIP_SLOT_RELIC_2, EQUIP_SLOT_TACTICAL,
    EQUIP_SLOT_WAIST, EQUIP_SLOT_WRISTS,
};

fn arg_u32(args: &[Value], idx: usize) -> Option<u32> {
    match args.get(idx) {
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => Some(*n as u32),
        Some(Value::String(s)) => s.parse::<u32>().ok(),
        _ => None,
    }
}

fn slot_display_name(slot: u8) -> &'static str {
    match slot {
        EQUIP_SLOT_EAR => "Ear",
        EQUIP_SLOT_IMPLANT_1 | EQUIP_SLOT_IMPLANT_2 => "Implant",
        EQUIP_SLOT_WRISTS => "Wrists",
        EQUIP_SLOT_RELIC_1 | EQUIP_SLOT_RELIC_2 => "Relic",
        EQUIP_SLOT_MAIN_HAND => "Main Hand",
        EQUIP_SLOT_OFFHAND => "Offhand",
        EQUIP_SLOT_FEET => "Feet",
        EQUIP_SLOT_LEGS => "Legs",
        EQUIP_SLOT_WAIST => "Waist",
        EQUIP_SLOT_HANDS => "Hands",
        EQUIP_SLOT_CHEST => "Chest",
        EQUIP_SLOT_HEAD => "Head",
        EQUIP_SLOT_TACTICAL => "Tactical",
        _ => "",
    }
}

fn is_armor_slot(slot: u8) -> bool {
    matches!(
        slot,
        EQUIP_SLOT_HEAD
            | EQUIP_SLOT_WRISTS
            | EQUIP_SLOT_CHEST
            | EQUIP_SLOT_HANDS
            | EQUIP_SLOT_FEET
            | EQUIP_SLOT_WAIST
            | EQUIP_SLOT_LEGS
    )
}

fn is_weapon_slot(slot: u8) -> bool {
    matches!(slot, EQUIP_SLOT_MAIN_HAND | EQUIP_SLOT_OFFHAND)
}

/// Map SWTOR's `itmArmorSpec` enum ID and target equipment slot to the HUD's
/// `getsItemArmorType` display label.
pub fn armor_type_from_spec(armor_spec: Option<i64>, equip_slot: Option<u8>) -> &'static str {
    if !equip_slot.is_some_and(is_armor_slot) {
        return "";
    }
    match armor_spec {
        Some(5_763_611_092_890_301_551) => "Light Armor",
        Some(589_686_270_506_543_030) => "Medium Armor",
        Some(1_138_086_775_958_122_321 | -8_622_546_409_652_942_944) => "Heavy Armor",
        Some(-335_583_520_315_957_829) => "Adaptive Armor",
        _ => "",
    }
}

fn default_armor_type(item: Option<&crate::panels::ItemEntry>) -> String {
    if item.and_then(|it| it.equip_slot).is_some_and(is_armor_slot) {
        "Adaptive Armor".to_string()
    } else {
        String::new()
    }
}

/// Handle any of the 98 `as.GetsItem` ExternalInterface queries.
/// Returns `None` if `name` does not belong to `as.GetsItem`.
pub fn handle(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    let id = arg_u32(args, 0);
    let item = id.and_then(|i| game.item(i));

    let val = match name {
        // Core item identity, stats, and equipment queries.
        "getsItemName" => Value::String(item.map_or_else(String::new, |it| it.name)),
        // `IconButtonIdItem.updateOwner` reads `[owner name, owned by the
        // player]`; an item not the player's shows "Companions do not gain
        // any statistical bonuses from equipment". Every item is the
        // player's: there are no companions.
        "getsItemOwner" => Value::List(vec![Value::String(String::new()), Value::Bool(true)]),
        "getsItemRating" => Value::Number(item.map_or(0.0, |it| f64::from(it.item_rating))),
        "getsItemArmorRating" => Value::Number(item.map_or(0.0, |it| f64::from(it.armor_rating))),
        "getsItemQuality" => Value::Number(item.map_or(1.0, |it| f64::from(it.quality))),
        "getsItemMaxQuantity" => Value::Number(match item {
            Some(it) if it.is_consumable => 99.0,
            _ => 1.0,
        }),
        "getsItemDurabilityCurrent" | "getsItemDurabilityMax" => Value::Number(100.0),
        "getsItemIsTypeEquipable" => {
            Value::Bool(item.as_ref().is_some_and(|it| it.equip_slot.is_some()))
        }
        "getsItemIsEquipped" => Value::Bool(
            id.is_some_and(|want| game.equipped_slots().iter().any(|(_, it)| it.id == want)),
        ),
        "getsItemIsArmor" => Value::Bool(
            item.as_ref()
                .and_then(|it| it.equip_slot)
                .is_some_and(is_armor_slot),
        ),
        "getsItemIsWeapon" => Value::Bool(
            item.as_ref()
                .and_then(|it| it.equip_slot)
                .is_some_and(is_weapon_slot),
        ),
        // `IconButtonIdItem` joins `[text, usable, text, usable, ...]` pairs
        // with spaces into the tooltip's slot line.
        "getsItemSlotDisplayName" => match item.as_ref().and_then(|it| it.equip_slot) {
            Some(slot) if !slot_display_name(slot).is_empty() => Value::List(vec![
                Value::String(slot_display_name(slot).to_string()),
                Value::Bool(true),
            ]),
            _ => Value::List(Vec::new()),
        },
        "getsEquipSlots" => match item.as_ref().and_then(|it| it.equip_slot) {
            Some(slot) => Value::List(vec![Value::Number(f64::from(slot))]),
            None => Value::List(Vec::new()),
        },
        "getsItemSlotPossiblePositions" => match item.as_ref().and_then(|it| it.equip_slot) {
            Some(slot) => Value::List(vec![Value::Number(f64::from(slot))]),
            None => Value::List(Vec::new()),
        },
        "getsItemArmorType" => Value::String(
            id.and_then(|i| game.item_armor_type(i))
                .unwrap_or_else(|| default_armor_type(item.as_ref())),
        ),
        "getsItemDescription" => Value::String(match item {
            Some(it) if it.is_consumable => "Restores 35% of maximum health on use.".to_string(),
            Some(it) if it.equip_slot.is_some() => {
                format!("Item Rating {}", it.item_rating)
            }
            _ => String::new(),
        }),
        "getsItemStatDescription" => Value::String(match item {
            Some(it) if it.armor_rating > 0 => format!("+{} Armor Rating", it.armor_rating),
            Some(it) if it.equip_slot.is_some_and(is_weapon_slot) => {
                format!("Item Rating {}", it.item_rating)
            }
            _ => String::new(),
        }),
        "getsItemLevel" | "getsItemRequiredLevel" => Value::Number(1.0),
        "getsItemCost" => match (id, item.as_ref()) {
            (Some(item_id), Some(it)) => {
                let sell_price = game
                    .item_sell_value(item_id)
                    .unwrap_or_else(|| it.item_rating * 10);
                Value::List(vec![
                    Value::Number(f64::from(sell_price)),
                    Value::String("Credits".into()),
                    Value::String("credits".into()),
                ])
            }
            _ => Value::List(Vec::new()),
        },
        "getsItemBindInformation" => Value::String("Bound".to_string()),
        "getsItemWeaponInfo" => match item {
            Some(it) if it.equip_slot.is_some_and(is_weapon_slot) => {
                let min_dmg = f64::from(it.item_rating * 6);
                let max_dmg = f64::from(it.item_rating * 9);
                Value::List(vec![Value::Number(min_dmg), Value::Number(max_dmg)])
            }
            _ => Value::List(Vec::new()),
        },

        "getsItemIsBuyBack" => Value::Bool(id.is_some_and(|i| game.is_buyback_item(i))),

        // Boolean item capability/flag queries.
        "getsEnhancementIsArmorEnhancement"
        | "getsEnhancementIsBaseEnhancement"
        | "getsIsItemGiftBox"
        | "getsItemCanPreview"
        | "getsItemCanShowLegacyTransferErrors"
        | "getsItemHasLegacyTransferErrors"
        | "getsItemHasUnlockedInCollections"
        | "getsItemInCollections"
        | "getsItemIsBindToLegacy"
        | "getsItemIsCartel"
        | "getsItemIsCurrency"
        | "getsItemIsDecoration"
        | "getsItemIsModifiable"
        | "getsItemIsReputation"
        | "getsItemIsUpgrade"
        | "getsItemResearchAvailable"
        | "getsItemSlotIsEnhancement"
        | "getsDelayedForSellback" => Value::Bool(false),

        // Numeric item queries.
        "getsBOETime"
        | "getsDelayedBindTime"
        | "getsItemAbilityCooldown"
        | "getsItemCartelRarity"
        | "getsItemCurrencyCount"
        | "getsItemCurrencyType"
        | "getsItemSchematicArmorRating"
        | "getsItemSchematicRating"
        | "getsItemShieldAbsorb"
        | "getsItemShieldChance"
        | "getsItemWeaponFlurryBlows"
        | "getsItemWeaponFlurryDelay"
        | "getsItemWeeklyAccquisition" => Value::Number(0.0),

        // String item queries.
        "getsAugmentTierName"
        | "getsCollectionAssociatedItemBindingsTooltipByItem"
        | "getsCraftedItemSpec"
        | "getsEnhancementItemSlotName"
        | "getsItemAbilityOnEquip"
        | "getsItemAbilityOnUse"
        | "getsItemAbilityOnUse_Spec"
        | "getsItemAuctionSubcategory"
        | "getsItemDestinedOwner"
        | "getsItemEnhancementStatDescription"
        | "getsItemGift"
        | "getsItemGiftReaction"
        | "getsItemMakersMark"
        | "getsItemStatDelta"
        | "getsItemTuningEnhancementDescription"
        | "getsItemPlotType" => Value::String(String::new()),
        // Read as a number: anything but 0 shows "Unique".
        "getsItemUniqueness" => Value::Number(0.0),

        // Array item queries.
        "getsCollectionAssociatedItemBindingsDataByItem"
        | "getsCompanionEquipSlots"
        | "getsCompareEquipment"
        | "getsDecorationInfo"
        | "getsDecorationUnlockInfo"
        | "getsEligibleModifications"
        | "getsEnhancementItemColors"
        | "getsEnhancementPipData"
        | "getsItemAmplifiers"
        | "getsItemDecorationInfo"
        | "getsItemDecorationUnlockInfo"
        | "getsItemEnhancementAmplifiers"
        | "getsItemEnhancementEligibleItemsList"
        | "getsItemEnhancementModificationSlots"
        | "getsItemEnhancementStationItem"
        | "getsItemEnhancementUpgradesForSlotType"
        | "getsItemKeyStatDelta"
        | "getsItemProperties"
        | "getsItemReputationInfo"
        | "getsItemRestrictions"
        | "getsItemReverseEngineerRequirements"
        | "getsItemSchematicWeaponInfo"
        | "getsItemSetBonusInfo"
        | "getsItemSlotEnhancementFitsItems"
        | "getsItemSlotEnhancementSlots"
        | "getsItemSources" => Value::List(Vec::new()),

        _ => return None,
    };

    Some(val)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::panels::ItemEntry;

    fn test_game_data(tag: &str) -> std::sync::Arc<GameData> {
        let dir = std::env::temp_dir().join(format!("openhero_gets_item_test_{tag}"));
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        GameData::new(install)
    }

    #[test]
    fn gets_item_cost_returns_sell_tuple_with_stored_or_fallback_price() {
        let game = test_game_data("cost");
        game.set_item(ItemEntry {
            id: 100,
            name: "Starter Chest".into(),
            item_rating: 12,
            equip_slot: Some(EQUIP_SLOT_CHEST),
            ..Default::default()
        });
        game.set_item(ItemEntry {
            id: 101,
            name: "Valued Chest".into(),
            item_rating: 12,
            equip_slot: Some(EQUIP_SLOT_CHEST),
            ..Default::default()
        });
        game.set_item_sell_value(101, 475);

        // Fallback uses item_rating * 10 when no explicit sell value was set.
        assert_eq!(
            handle(&game, "getsItemCost", &[Value::Number(100.0)]),
            Some(Value::List(vec![
                Value::Number(120.0),
                Value::String("Credits".into()),
                Value::String("credits".into()),
            ]))
        );
        // Stored sell value overrides the rating fallback.
        assert_eq!(
            handle(&game, "getsItemCost", &[Value::Number(101.0)]),
            Some(Value::List(vec![
                Value::Number(475.0),
                Value::String("Credits".into()),
                Value::String("credits".into()),
            ]))
        );
        // Unknown item IDs return an empty list.
        assert_eq!(
            handle(&game, "getsItemCost", &[Value::Number(999.0)]),
            Some(Value::List(Vec::new()))
        );
        assert_eq!(
            handle(&game, "getsItemCost", &[]),
            Some(Value::List(Vec::new()))
        );
    }

    #[test]
    fn gets_item_is_buy_back_reflects_buyback_set() {
        let game = test_game_data("buyback");
        game.set_buyback_items(HashSet::from([501, 502]));

        assert_eq!(
            handle(&game, "getsItemIsBuyBack", &[Value::Number(501.0)]),
            Some(Value::Bool(true))
        );
        assert_eq!(
            handle(&game, "getsItemIsBuyBack", &[Value::Number(503.0)]),
            Some(Value::Bool(false))
        );
        assert_eq!(
            handle(&game, "getsItemIsBuyBack", &[]),
            Some(Value::Bool(false))
        );

        game.set_buyback_items(HashSet::new());
        assert_eq!(
            handle(&game, "getsItemIsBuyBack", &[Value::Number(501.0)]),
            Some(Value::Bool(false))
        );
    }

    #[test]
    fn gets_item_armor_type_uses_stored_label_and_slot_fallback() {
        let game = test_game_data("armor_type");
        game.set_item(ItemEntry {
            id: 200,
            name: "Light Robe".into(),
            equip_slot: Some(EQUIP_SLOT_CHEST),
            ..Default::default()
        });
        game.set_item_armor_type(200, "Light Armor".into());

        game.set_item(ItemEntry {
            id: 201,
            name: "Fallback Chest".into(),
            equip_slot: Some(EQUIP_SLOT_CHEST),
            ..Default::default()
        });
        game.set_item(ItemEntry {
            id: 202,
            name: "Saber".into(),
            equip_slot: Some(EQUIP_SLOT_MAIN_HAND),
            ..Default::default()
        });

        assert_eq!(
            handle(&game, "getsItemArmorType", &[Value::Number(200.0)]),
            Some(Value::String("Light Armor".into()))
        );
        assert_eq!(
            handle(&game, "getsItemArmorType", &[Value::Number(201.0)]),
            Some(Value::String("Adaptive Armor".into()))
        );
        assert_eq!(
            handle(&game, "getsItemArmorType", &[Value::Number(202.0)]),
            Some(Value::String(String::new()))
        );
        assert_eq!(
            handle(&game, "getsItemArmorType", &[Value::Number(999.0)]),
            Some(Value::String(String::new()))
        );

        assert_eq!(
            armor_type_from_spec(Some(5_763_611_092_890_301_551), Some(EQUIP_SLOT_HEAD)),
            "Light Armor"
        );
        assert_eq!(
            armor_type_from_spec(Some(589_686_270_506_543_030), Some(EQUIP_SLOT_CHEST)),
            "Medium Armor"
        );
        assert_eq!(
            armor_type_from_spec(Some(1_138_086_775_958_122_321), Some(EQUIP_SLOT_LEGS)),
            "Heavy Armor"
        );
        assert_eq!(
            armor_type_from_spec(Some(-8_622_546_409_652_942_944), Some(EQUIP_SLOT_FEET)),
            "Heavy Armor"
        );
        assert_eq!(
            armor_type_from_spec(Some(-335_583_520_315_957_829), Some(EQUIP_SLOT_WRISTS)),
            "Adaptive Armor"
        );
        assert_eq!(
            armor_type_from_spec(Some(5_763_611_092_890_301_551), Some(EQUIP_SLOT_MAIN_HAND)),
            ""
        );
        assert_eq!(
            armor_type_from_spec(Some(12345), Some(EQUIP_SLOT_CHEST)),
            ""
        );
    }
}
