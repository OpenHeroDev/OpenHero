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
            if item
                .as_ref()
                .and_then(|it| it.equip_slot)
                .is_some_and(is_armor_slot)
            {
                "Adaptive Armor".to_string()
            } else {
                String::new()
            },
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
        "getsItemCost" => Value::Number(item.map_or(0.0, |it| f64::from(it.item_rating * 10))),
        "getsItemBindInformation" => Value::String("Bound".to_string()),
        "getsItemWeaponInfo" => match item {
            Some(it) if it.equip_slot.is_some_and(is_weapon_slot) => {
                let min_dmg = f64::from(it.item_rating * 6);
                let max_dmg = f64::from(it.item_rating * 9);
                Value::List(vec![Value::Number(min_dmg), Value::Number(max_dmg)])
            }
            _ => Value::List(Vec::new()),
        },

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
        | "getsItemIsBuyBack"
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
