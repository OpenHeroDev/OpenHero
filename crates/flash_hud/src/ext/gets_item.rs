//! Complete `as.GetsItem` ExternalInterface query handler (98 / 98 methods).
//!
//! Every method name, parameter expectation, and return type in this module
//! was verified against `ui_hud.swf`.

use crate::Value;
use crate::game::GameData;
use crate::hsl_enums::{
    CBT_DAMAGE_MAX, CBT_DAMAGE_MIN, CBT_MELEE_GLANCE_ABSORB, CBT_MELEE_GLANCE_CHANCE,
    EQUIP_SLOT_CHEST, EQUIP_SLOT_EAR, EQUIP_SLOT_FEET, EQUIP_SLOT_HANDS, EQUIP_SLOT_HEAD,
    EQUIP_SLOT_IMPLANT_1, EQUIP_SLOT_IMPLANT_2, EQUIP_SLOT_LEGS, EQUIP_SLOT_MAIN_HAND,
    EQUIP_SLOT_OFFHAND, EQUIP_SLOT_RELIC_1, EQUIP_SLOT_RELIC_2, EQUIP_SLOT_TACTICAL,
    EQUIP_SLOT_WAIST, EQUIP_SLOT_WRISTS, RTG_ARMOR,
};
use crate::panels::ItemEntry;

use super::arg_u32;

/// An equipment slot's name, as an item's tooltip shows it.
pub fn slot_display_name(slot: u8) -> &'static str {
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

/// The line under an item's stats in its tooltip.
pub fn item_description(item: &ItemEntry) -> String {
    match item {
        it if it.is_consumable => {
            let lower = it.name.to_ascii_lowercase();
            if lower.contains("stim") {
                "Increases stats for 8 hours. Persists through defeat.".to_string()
            } else if lower.contains("adrenal") {
                "Increases combat stats for 15 seconds. Shares a 3-minute cooldown with other Adrenals (once per fight).".to_string()
            } else if lower.contains("reusable") {
                "Reusable. Restores health scaled to level (90s cooldown, once per fight)."
                    .to_string()
            } else if lower.contains("medpac") {
                "Restores health scaled to level (90s cooldown, once per fight).".to_string()
            } else {
                String::new()
            }
        }
        it if it.equip_slot == Some(EQUIP_SLOT_TACTICAL) => {
            format!("Tactical (Item Rating {})", it.item_rating)
        }
        it if matches!(it.equip_slot, Some(EQUIP_SLOT_RELIC_1 | EQUIP_SLOT_RELIC_2)) => {
            format!("Relic (Item Rating {})", it.item_rating)
        }
        it if matches!(
            it.equip_slot,
            Some(EQUIP_SLOT_IMPLANT_1 | EQUIP_SLOT_IMPLANT_2)
        ) =>
        {
            format!("Implant (Item Rating {})", it.item_rating)
        }
        it if it.equip_slot.is_some() => {
            format!("Item Rating {}", it.item_rating)
        }
        _ => String::new(),
    }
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

/// What [`handle`] answers `getsItemStats` with: seven values a stat (its
/// name, whether the item itself gives it, its value, how far that is above
/// the compared item's, whether it is a key stat, its `HSLEnums` number and
/// its place). The tooltip takes the first five, the key stats, by their
/// place: least and most damage, armour, shield chance and shield
/// absorption, each there even at 0.
fn item_stats(game: &GameData, item: &ItemEntry, compared: Option<&ItemEntry>) -> Vec<Value> {
    let values = |it: &ItemEntry| {
        let (min, max) = it.weapon.as_ref().map_or((0, 0), |w| (w.min, w.max));
        let (shield_chance, shield_absorb) = game.item_shield_stats(it.id).unwrap_or((0.0, 0.0));
        [
            f64::from(min),
            f64::from(max),
            f64::from(it.armor_rating),
            shield_chance,
            shield_absorb,
        ]
    };
    let own = values(item);
    let other = compared.map(values);
    [
        ("Damage", CBT_DAMAGE_MIN),
        ("Damage", CBT_DAMAGE_MAX),
        ("Armor Rating", RTG_ARMOR),
        ("Shield Chance", CBT_MELEE_GLANCE_CHANCE),
        ("Shield Absorption", CBT_MELEE_GLANCE_ABSORB),
    ]
    .into_iter()
    .enumerate()
    .flat_map(|(at, (label, stat))| {
        [
            Value::String(label.into()),
            Value::Bool(true),
            Value::Number(own[at]),
            Value::Number(other.map_or(0.0, |o| own[at] - o[at])),
            Value::Bool(true),
            Value::Number(f64::from(stat)),
            Value::Number(at as f64),
        ]
    })
    .collect()
}

/// Handle any of the 98 `as.GetsItem` ExternalInterface queries.
/// Returns `None` if `name` does not belong to `as.GetsItem`.
pub fn handle(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    let id = || arg_u32(args, 0);
    let item = || id().and_then(|i| game.item_arc(i));
    let currency = || id().and_then(|i| game.currency(i));

    let val = match name {
        // Core item identity, stats, and equipment queries.
        "getsItemName" => Value::String(item().map_or_else(String::new, |it| it.name.clone())),
        // `IconButtonIdItem.updateOwner` reads `[owner name, owned by the
        // player]`; an item not the player's shows "Companions do not gain
        // any statistical bonuses from equipment". Every item is the
        // player's: there are no companions.
        "getsItemOwner" => Value::List(vec![Value::String(String::new()), Value::Bool(true)]),
        "getsItemRating" => Value::Number(item().map_or(0.0, |it| f64::from(it.item_rating))),
        "getsItemArmorRating" => Value::Number(item().map_or(0.0, |it| f64::from(it.armor_rating))),
        "getsItemQuality" => Value::Number(item().map_or(1.0, |it| f64::from(it.quality))),
        "getsItemMaxQuantity" => Value::Number(match item() {
            _ if currency().is_some() => currency().map_or(1.0, |c| f64::from(c.max_allowed)),
            Some(it) if it.is_consumable || it.stack_count > 1 => 99.0,
            _ => 1.0,
        }),
        "getsItemDurabilityCurrent" | "getsItemDurabilityMax" => Value::Number(100.0),
        "getsItemIsTypeEquipable" => {
            Value::Bool(item().as_ref().is_some_and(|it| it.equip_slot.is_some()))
        }
        "getsItemIsEquipped" => Value::Bool(
            id().is_some_and(|want| game.equipped_slots().iter().any(|(_, it)| it.id == want)),
        ),
        "getsItemIsArmor" => Value::Bool(
            item()
                .as_ref()
                .and_then(|it| it.equip_slot)
                .is_some_and(is_armor_slot),
        ),
        "getsItemIsWeapon" => Value::Bool(
            item()
                .as_ref()
                .and_then(|it| it.equip_slot)
                .is_some_and(is_weapon_slot),
        ),
        // `IconButtonIdItem` joins `[text, usable, text, usable, ...]` pairs
        // with spaces into the tooltip's slot line.
        "getsItemSlotDisplayName" => match item().as_ref().and_then(|it| it.equip_slot) {
            Some(slot) if !slot_display_name(slot).is_empty() => Value::List(vec![
                Value::String(slot_display_name(slot).to_string()),
                Value::Bool(true),
            ]),
            _ => Value::List(Vec::new()),
        },
        "getsEquipSlots" => match item().as_ref().and_then(|it| it.equip_slot) {
            Some(EQUIP_SLOT_IMPLANT_1 | EQUIP_SLOT_IMPLANT_2) => Value::List(vec![
                Value::Number(f64::from(EQUIP_SLOT_IMPLANT_1)),
                Value::Number(f64::from(EQUIP_SLOT_IMPLANT_2)),
            ]),
            Some(EQUIP_SLOT_RELIC_1 | EQUIP_SLOT_RELIC_2) => Value::List(vec![
                Value::Number(f64::from(EQUIP_SLOT_RELIC_1)),
                Value::Number(f64::from(EQUIP_SLOT_RELIC_2)),
            ]),
            Some(slot) => Value::List(vec![Value::Number(f64::from(slot))]),
            None => Value::List(Vec::new()),
        },
        "getsItemSlotPossiblePositions" => match item().as_ref().and_then(|it| it.equip_slot) {
            Some(EQUIP_SLOT_IMPLANT_1 | EQUIP_SLOT_IMPLANT_2) => Value::List(vec![
                Value::Number(f64::from(EQUIP_SLOT_IMPLANT_1)),
                Value::Number(f64::from(EQUIP_SLOT_IMPLANT_2)),
            ]),
            Some(EQUIP_SLOT_RELIC_1 | EQUIP_SLOT_RELIC_2) => Value::List(vec![
                Value::Number(f64::from(EQUIP_SLOT_RELIC_1)),
                Value::Number(f64::from(EQUIP_SLOT_RELIC_2)),
            ]),
            Some(slot) => Value::List(vec![Value::Number(f64::from(slot))]),
            None => Value::List(Vec::new()),
        },
        "getsItemArmorType" => Value::String(
            id().and_then(|i| game.item_armor_type(i))
                .unwrap_or_else(|| default_armor_type(item().as_deref())),
        ),
        "getsItemDescription" => {
            Value::String(item().map_or_else(String::new, |it| item_description(&it)))
        }
        // `GetsItem.getsItemStats(item, tier, mods, owner, compared item, ..)`:
        // what the tooltip lists, the difference to the compared item beside it.
        "getsItemStats" => item().map_or(Value::List(Vec::new()), |it| {
            let compared = arg_u32(args, 4).and_then(|cid| game.item_arc(cid));
            Value::List(item_stats(game, &it, compared.as_deref()))
        }),
        "getsItemWeaponDmgType" => Value::String(
            item()
                .and_then(|it| it.weapon.as_ref().map(|w| w.damage_type.clone()))
                .unwrap_or_default(),
        ),
        "getsItemStatDescription" => Value::List(Vec::new()),
        // No item is bound to one kind of character (`ITM_REQUIRED_CHARACTER_TYPE_NONE`).
        "getsRequiredCharacterType" => Value::Number(1.0),
        // `[this rank, the last rank]` of an item the upgrade window takes.
        "getItemUpgradeCurrentState" => Value::List(vec![Value::Number(0.0), Value::Number(0.0)]),
        "getsItemLevel" | "getsItemRequiredLevel" => Value::Number(1.0),
        "getsItemCost" => match (id(), item()) {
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

        "getsItemIsBuyBack" => Value::Bool(id().is_some_and(|i| game.is_buyback_item(i))),

        // A currency's own tooltip lines.
        "getsItemIsCurrency" => Value::Bool(currency().is_some()),
        "getsItemCurrencyCount" => Value::Number(currency().map_or(0.0, |c| f64::from(c.amount))),
        "getsItemCurrencyType" => {
            Value::String(currency().map(|c| c.type_line).unwrap_or_default())
        }
        "getsItemWeeklyAccquisition" => {
            let (now, most) = currency().map_or((0, 0), |c| (c.current_weekly, c.max_weekly));
            Value::List(vec![
                Value::Number(f64::from(now)),
                Value::Number(f64::from(most)),
            ])
        }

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
        | "getsItemIsDecoration"
        | "getsItemIsModifiable"
        | "getsItemIsReputation"
        | "getsItemIsUpgrade"
        | "getsItemIsUpgradeable"
        | "getsItemRequiresArtifactAuthorization"
        | "getsItemResearchAvailable"
        | "getsItemSlotIsEnhancement"
        | "getsDelayedForSellback" => Value::Bool(false),

        // Numeric item queries.
        "getsBOETime"
        | "getsDelayedBindTime"
        | "getsItemAbilityCooldown"
        | "getsItemCartelRarity"
        | "getsItemShieldAbsorb"
        | "getsItemShieldChance"
        | "getsItemWeaponFlurryBlows"
        | "getsItemWeaponFlurryDelay" => Value::Number(0.0),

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
        | "getsItemGift"
        | "getsItemGiftReaction"
        | "getsItemMakersMark"
        | "getsItemUpgradeSchematicArt"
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
        | "getsItemEnhancementEligibleItemsList"
        | "getsItemAugmentSlotData"
        | "getsItemColorCrystalSlotData"
        | "getsItemEnhancementModificationSlots"
        | "getsItemEnhancementModificationSlotsForItem"
        | "getsItemEnhancementStatDescription"
        | "getsItemEnhancementStationItem"
        | "getsItemEnhancementUpgradesForSlotType"
        | "getsItemProperties"
        | "getsItemReputationInfo"
        | "getsItemRestrictions"
        | "getsItemReverseEngineerRequirements"
        | "getsItemSetBonusInfo"
        | "getsItemSlotEnhancementFitsItems"
        | "getsItemSlotEnhancementSlots"
        | "getsItemSources"
        | "getsItemStatDelta"
        | "getsItemUpgradeItem"
        | "getsItemUpgradeStats"
        | "getsItemUpgradeTrack" => Value::List(Vec::new()),

        _ => return None,
    };

    Some(val)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::panels::WeaponStats;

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
    fn a_tooltips_stats_hold_the_five_key_stats_and_the_difference() {
        let game = test_game_data("stats");
        let weapon = |id, min, max| ItemEntry {
            id,
            equip_slot: Some(EQUIP_SLOT_MAIN_HAND),
            weapon: Some(WeaponStats {
                min,
                max,
                damage_type: "Energy".into(),
            }),
            ..Default::default()
        };
        game.set_item(weapon(1, 10, 20));
        game.set_item(weapon(2, 4, 25));
        let n = Value::Number;
        let mut asked = vec![n(1.0), Value::Null, n(0.0), n(0.0), Value::Undefined];
        let Some(Value::List(alone)) = handle(&game, "getsItemStats", &asked) else {
            panic!("a list");
        };
        assert_eq!(alone.len(), 5 * 7);
        assert_eq!(
            (&alone[2], &alone[3], &alone[4]),
            (&n(10.0), &n(0.0), &Value::Bool(true))
        );
        assert_eq!(
            (&alone[9], &alone[16]),
            (&n(20.0), &n(0.0)),
            "most damage, no armour"
        );
        asked[4] = n(2.0);
        let Some(Value::List(beside)) = handle(&game, "getsItemStats", &asked) else {
            panic!("a list");
        };
        assert_eq!((&beside[3], &beside[10]), (&n(6.0), &n(-5.0)));
        assert_eq!(
            handle(&game, "getsItemWeaponDmgType", &asked),
            Some(Value::String("Energy".into()))
        );
        // Nothing that is not a weapon names a damage type.
        assert_eq!(
            handle(&game, "getsItemWeaponDmgType", &[n(9.0)]),
            Some(Value::String(String::new()))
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

    #[test]
    fn shield_stats_appear_in_item_tooltip() {
        let game = test_game_data("shield");
        game.set_item(ItemEntry {
            id: 301,
            name: "Shield Generator".into(),
            equip_slot: Some(EQUIP_SLOT_OFFHAND),
            ..Default::default()
        });
        game.set_item_shield_stats(301, 5.0, 20.0);
        let Some(Value::List(vals)) = handle(&game, "getsItemStats", &[Value::Number(301.0)])
        else {
            panic!("expected list from getsItemStats");
        };
        // 5 stats * 7 fields = 35 values; shield chance is index 3 (offset 21+2), absorb is index 4 (offset 28+2).
        assert_eq!(vals[23], Value::Number(5.0));
        assert_eq!(vals[30], Value::Number(20.0));
    }
}
