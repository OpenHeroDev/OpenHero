//! Modular `SF_GFx_ExternalInterface` query and command dispatcher.
//!
//! Mirrors `swtor.exe`'s dynamic `SF_GFx_ExternalInterface::Callback` by
//! forwarding all `cmd*` UI commands dynamically and dispatching all 596
//! `gets*` / `Get*` queries across binary-verified domain modules.

pub mod alliance;
pub mod companion;
pub mod gets_ability;
pub mod gets_character;
pub mod gets_collections;
pub mod gets_general;
pub mod gets_item;
pub mod gets_world;

use crate::Value;
use crate::game::GameData;

/// Returns `true` if an `ExternalInterface.call` should be queued for the host.
///
/// Matches `swtor.exe`'s dynamic command dispatch: every `cmd*` call (except
/// the loader progress counters handled internally by `flash_hud`) and
/// `OnCancelChangeOptionValues` forwards to the host.
pub fn should_forward_command(name: &str) -> bool {
    if matches!(
        name,
        "cmdGuiNumberOfComponentsToLoad" | "cmdGuiNumberOfComponentsLoaded"
    ) {
        return false;
    }
    name.starts_with("cmd") || name == "OnCancelChangeOptionValues"
}

/// Coerce argument `idx` into a finite `f64`, accepting both numbers and
/// numeric strings.
pub(crate) fn arg_f64(args: &[Value], idx: usize) -> Option<f64> {
    match args.get(idx) {
        Some(Value::Number(n)) if n.is_finite() => Some(*n),
        Some(Value::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite()),
        _ => None,
    }
}

/// Coerce argument `idx` into a `u32`, validating finite numbers in
/// `[0.0, u32::MAX]` and parsing numeric strings cleanly.
pub(crate) fn arg_u32(args: &[Value], idx: usize) -> Option<u32> {
    match args.get(idx) {
        Some(Value::Number(n))
            if n.is_finite() && *n >= 0.0 && *n <= f64::from(u32::MAX) =>
        {
            Some(n.trunc() as u32)
        }
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if let Ok(u) = trimmed.parse::<u32>() {
                return Some(u);
            }
            let n = trimmed.parse::<f64>().ok()?;
            if n.is_finite() && n >= 0.0 && n <= f64::from(u32::MAX) {
                Some(n.trunc() as u32)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Dispatch any `as.GetsItem`, `as.GetsAbility`, `as.GetsEffect`, Character Sheet,
/// World/Codex/Currency, or fallback `ui_hud.swf` query.
pub fn dispatch_query(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    if let Some(v) = companion::handle_query(game, name, args) {
        return Some(v);
    }
    if let Some(v) = alliance::handle_query(game, name, args) {
        return Some(v);
    }
    if let Some(v) = gets_collections::handle(game, name, args) {
        return Some(v);
    }
    if let Some(v) = gets_item::handle(game, name, args) {
        return Some(v);
    }
    if let Some(v) = gets_ability::handle(game, name, args) {
        return Some(v);
    }
    if let Some(v) = gets_character::handle(game, name) {
        return Some(v);
    }
    if let Some(v) = gets_world::handle(game, name, args) {
        return Some(v);
    }
    gets_general::handle_default(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hsl_enums::EQUIP_SLOT_MAIN_HAND;
    use crate::panels::ItemEntry;

    #[test]
    fn forwards_all_cmd_calls_dynamically_except_loader_counters() {
        assert!(should_forward_command("cmdDragIconBegin"));
        assert!(should_forward_command("cmdUseItem"));
        assert!(should_forward_command("cmdSocialHideHelmet"));
        assert!(should_forward_command("cmdAnyFutureSwtorCommand"));
        assert!(should_forward_command("OnCancelChangeOptionValues"));
        assert!(!should_forward_command("cmdGuiNumberOfComponentsToLoad"));
        assert!(!should_forward_command("cmdGuiNumberOfComponentsLoaded"));
        assert!(!should_forward_command("getsItemName"));
    }

    #[test]
    fn answers_gets_item_queries_from_live_game_data() {
        let dir = std::env::temp_dir().join("openhero_ext_test_empty");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        let game = GameData::new(install);
        let item = ItemEntry {
            id: 9101,
            name: "Guardian's Lightsaber".to_string(),
            icon: "saber_icon".to_string(),
            quality: 3,
            item_rating: 32,
            armor_rating: 0,
            owner_id: 1,
            equip_slot: Some(EQUIP_SLOT_MAIN_HAND),
            stack_count: 1,
            is_consumable: false,
            weapon: None,
        };
        game.set_item(item.clone());
        game.set_equipped_slots(vec![(EQUIP_SLOT_MAIN_HAND, item)]);

        let id_arg = [Value::Number(9101.0)];
        assert_eq!(
            dispatch_query(&game, "getsItemName", &id_arg),
            Some(Value::String("Guardian's Lightsaber".into()))
        );
        assert_eq!(
            dispatch_query(&game, "getsItemIsTypeEquipable", &id_arg),
            Some(Value::Bool(true))
        );
        assert_eq!(
            dispatch_query(&game, "getsItemIsEquipped", &id_arg),
            Some(Value::Bool(true))
        );
        assert_eq!(
            dispatch_query(&game, "getsItemIsWeapon", &id_arg),
            Some(Value::Bool(true))
        );
        assert_eq!(
            dispatch_query(&game, "getsItemSlotDisplayName", &id_arg),
            Some(Value::List(vec![
                Value::String("Main Hand".into()),
                Value::Bool(true)
            ]))
        );
        assert_eq!(
            dispatch_query(&game, "getsEquipSlots", &id_arg),
            Some(Value::List(vec![Value::Number(7.0)]))
        );
        assert_eq!(
            dispatch_query(&game, "getsItemDurabilityCurrent", &id_arg),
            Some(Value::Number(100.0))
        );
    }

    #[test]
    fn variable_mutating_invoke_functions_are_flagged() {
        assert!(crate::invoke_table::mutates_variables("setPlayerId"));
        assert!(crate::invoke_table::mutates_variables("setPlayerName"));
        assert!(crate::invoke_table::mutates_variables("setPlayerLevel"));
        assert!(crate::invoke_table::mutates_variables("setPlayerClass"));
        assert!(crate::invoke_table::mutates_variables("setZoneName"));
        assert!(crate::invoke_table::mutates_variables(
            "onChangedPlayerEnergyStyle"
        ));
    }

    #[test]
    fn answers_character_world_currency_and_ability_tab_queries() {
        let dir = std::env::temp_dir().join("openhero_ext_test_full");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        let game = GameData::new(install);

        game.set_map_info(crate::panels::MapInfo {
            area_name: "Tython".into(),
            area_id: "4611686018427387904".into(),
            map_name: "Tython".into(),
            bounds: Some([-120.0, 0.0, -80.0, 140.0, 0.0, 100.0]),
        });
        assert_eq!(
            dispatch_query(&game, "getsRequestMapBounds", &[]),
            Some(Value::List(vec![
                Value::Number(-120.0),
                Value::Number(0.0),
                Value::Number(-80.0),
                Value::Number(140.0),
                Value::Number(0.0),
                Value::Number(100.0),
            ]))
        );

        game.set_currencies(vec![crate::panels::CurrencyEntry {
            id: 9501,
            name: "Tech Fragments".into(),
            icon: String::new(),
            amount: 1500,
            quality: 3,
            max_allowed: 11000,
            max_weekly: 0,
            current_weekly: 0,
            order: 1,
        }]);
        let Some(Value::List(curr)) = dispatch_query(&game, "getsGuiCurrency", &[]) else {
            panic!("expected currency list");
        };
        assert_eq!(curr.len(), 13);

        game.set_ability_tabs(vec![crate::panels::AbilityTabEntry {
            id: 1,
            label: "Jedi Consular".into(),
            ability_ids: vec![101, 102],
        }]);
        let Some(Value::List(tabs)) = dispatch_query(&game, "getsAbilityTabNames", &[]) else {
            panic!("expected ability tab list");
        };
        assert_eq!(tabs.len(), 6);
        let Some(Value::List(ab_list)) =
            dispatch_query(&game, "getsAbilityListByTab", &[Value::Number(1.0)])
        else {
            panic!("expected ability list");
        };
        assert_eq!(ab_list.len(), 28);
        // `ICONBUTTONID_TYPE_ABILITY`: the list reads no other kind, and never
        // gets past a row of one it can't read.
        assert_eq!(ab_list[1], Value::Number(1.0));
        assert_eq!(ab_list[15], Value::Number(1.0));

        let Some(Value::List(slot_info)) =
            dispatch_query(&game, "getsPlayerEquipmentSlotInfo", &[])
        else {
            panic!("expected equipment slot info");
        };
        assert_eq!(slot_info.len(), 75);
    }
}
