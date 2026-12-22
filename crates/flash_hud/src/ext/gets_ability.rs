//! Complete `as.GetsAbility` (25 / 25) and `as.GetsEffect` (4 / 4) query handlers.
//!
//! Every method name and return type was verified against `ui_hud.swf`.

use crate::Value;
use crate::game::GameData;

use super::arg_u32;

/// Handle all 25 `as.GetsAbility` and 4 `as.GetsEffect` queries.
pub fn handle(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    if !name.starts_with("getsAbility")
        && !name.starts_with("getsEffect")
        && name != "getsMountCanFavorite"
    {
        return None;
    }

    // A window that names an ability by its game name (`abl.…`) instead of
    // a slot's number finds it under that name.
    let resolve_id = || {
        arg_u32(args, 0).or_else(|| match args.first() {
            Some(Value::String(s)) if s.starts_with("abl.") => Some(crate::game::fqn_ability_id(s)),
            _ => None,
        })
    };

    // `as.GetsEffect` (4 / 4)
    match name {
        "getsEffectName" => {
            return Some(Value::String(
                resolve_id()
                    .and_then(|i| game.effect(i))
                    .map_or_else(String::new, |e| e.name),
            ));
        }
        "getsEffectDescription" => {
            return Some(Value::String(
                resolve_id()
                    .and_then(|i| game.effect(i))
                    .map_or_else(String::new, |e| e.description),
            ));
        }
        "getsEffectIcon" => {
            return Some(Value::String(
                resolve_id()
                    .and_then(|i| game.effect(i))
                    .map_or_else(String::new, |e| e.icon),
            ));
        }
        "getsEffectTimeRemaining" => {
            return Some(Value::Number(
                resolve_id().and_then(|i| game.effect(i)).map_or(0.0, |e| {
                    let now = std::time::Instant::now();
                    e.timer.ends.saturating_duration_since(now).as_secs_f64()
                }),
            ));
        }
        _ => {}
    }

    // `as.GetsAbility` (25 / 25)
    let ab = || resolve_id().and_then(|i| game.ability_arc(i));
    let val = match name {
        "getsAbilityName" => Value::String(ab().map_or_else(String::new, |a| a.name.clone())),
        "getsAbilityIcon" => Value::String(ab().map_or_else(String::new, |a| a.icon.clone())),
        "getsAbilityDescription" | "getsAbilityDescriptionByRank" => {
            Value::String(ab().map_or_else(String::new, |a| a.description.clone()))
        }
        "getsAbilityCastTime" => Value::Number(ab().map_or(0.0, |a| a.cast_time)),
        "getsAbilityChannelingTime" => Value::Number(ab().map_or(0.0, |a| a.channel_time)),
        "getsAbilityCooldownDuration" => Value::Number(ab().map_or(0.0, |a| a.cooldown)),
        "getsAbilityCooldownChargeDuration" => Value::Number(ab().map_or(0.0, |a| a.cooldown_charge)),
        "getsAbilityGlobalCooldownDuration" => Value::Number(ab().map_or(0.0, |a| a.gcd)),
        "getsAbilityRangeMin" => Value::Number(ab().map_or(0.0, |a| a.range_min)),
        "getsAbilityRangeMax" => Value::Number(ab().map_or(0.0, |a| a.range_max)),
        "getsAbilityActionPointCost" => Value::Number(ab().map_or(0.0, |a| a.action_point_cost)),
        "getsAbilityEnergyCost" => Value::Number(ab().map_or(0.0, |a| a.energy_cost)),
        "getsAbilityForceCost" => Value::Number(ab().map_or(0.0, |a| a.force_cost)),
        "getsAbilityIsPassive" => Value::Bool(ab().is_some_and(|a| a.is_passive)),
        "getsAbilityIsAutoCast" => Value::Bool(ab().is_some_and(|a| a.is_auto_cast)),
        "getsAbilityIsModal" => Value::Bool(ab().is_some_and(|a| a.is_modal)),
        "getsAbilityHasEffectProcVisuals" => {
            Value::Bool(ab().is_some_and(|a| a.has_effect_proc_visuals))
        }
        "getsMountCanFavorite" => Value::Bool(false),
        "getsAbilityContainerCount" => Value::Number(1.0),
        "getsAbilityLevel" => Value::Number(ab().map_or(0.0, |a| f64::from(a.level))),
        "getsAbilityDamageType" => {
            Value::String(ab().map_or_else(String::new, |a| a.damage_type.clone()))
        }
        "getsAbilityPackageTab" => Value::Number(0.0),
        "getsAbilityPackageName" => Value::String(String::new()),
        "getsAbilityOnEquip" => {
            Value::String(ab().map_or_else(String::new, |a| a.on_equip.clone()))
        }
        // `AbilitiesList` (`ui_hud.swf` sprite 20769) tab and ability list queries.
        "getsAbilityTabNames" => {
            let tabs = game.ability_tabs();
            let mut out = Vec::with_capacity(tabs.len() * 6);
            for tab in tabs {
                out.push(Value::Number(f64::from(tab.id)));
                out.push(Value::String(tab.label));
                out.push(Value::Number(0.0)); // abilityType
                out.push(Value::Null); // favoriteCallback
                out.push(Value::Null); // unfavoriteCallback
                out.push(Value::Null); // isAllFavoritedCallback
            }
            Value::List(out)
        }
        "getsAbilityListByTab" => {
            let want_tab = arg_u32(args, 0).unwrap_or(1);
            let tabs = game.ability_tabs();
            let tab = tabs
                .iter()
                .find(|t| t.id == want_tab)
                .or_else(|| tabs.first());
            let Some(tab) = tab else {
                return Some(Value::List(Vec::new()));
            };
            let mut out = Vec::with_capacity(tab.ability_ids.len() * 14);
            for (idx, &ab_id) in tab.ability_ids.iter().enumerate() {
                let ab_info = game.ability_arc(ab_id);
                let timer_id = if game.timer(ab_id).is_some()
                    || ab_info
                        .as_ref()
                        .is_some_and(|a| a.cooldown > 0.0 || a.gcd > 0.0)
                {
                    f64::from(ab_id)
                } else {
                    0.0
                };
                let charge_timer_id = if ab_info
                    .as_ref()
                    .is_some_and(|a| a.cooldown_charge > 0.0)
                {
                    f64::from(ab_id)
                } else {
                    0.0
                };
                let is_auto_cast = ab_info.as_ref().is_some_and(|a| a.is_auto_cast);
                out.push(Value::Number(idx as f64));
                out.push(Value::Number(crate::hsl_enums::ICONBUTTONID_TYPE_ABILITY));
                out.push(Value::Number(f64::from(ab_id)));
                out.push(Value::Number(0.0)); // range state
                out.push(Value::Bool(false)); // isInUse
                out.push(Value::Number(timer_id)); // timer id
                out.push(Value::Number(charge_timer_id)); // timerChargeID
                out.push(Value::Number(0.0)); // quantity
                out.push(Value::Number(0.0)); // maxQuantity
                out.push(Value::Number(0.0)); // containerID
                out.push(Value::Number(1.0)); // rank
                out.push(Value::Bool(false)); // isQueued
                out.push(Value::Bool(is_auto_cast)); // isAutoCastOn
                out.push(Value::Number(1.0)); // owner id
            }
            Value::List(out)
        }
        // `IconButtonIdBase.updateIBData` hands this to
        // `IconButtonIdAbility.parseData(data, 1)`, which reads from the
        // second value on: the ability's id, then a quick slot's range
        // state, in use, timer, charge timer, quantity, max quantity,
        // container, rank, queued, auto-cast and owner. The button then asks
        // `GetsAbility` for the icon and name by that id. An unknown ability
        // answers an empty list, which leaves the button empty.
        "getsAbilityIconData" => match (resolve_id(), ab()) {
            (Some(id), Some(a)) => {
                let timer_id = if game.timer(id).is_some() || a.cooldown > 0.0 || a.gcd > 0.0 {
                    f64::from(id)
                } else {
                    0.0
                };
                let charge_timer_id = if a.cooldown_charge > 0.0 {
                    f64::from(id)
                } else {
                    0.0
                };
                let id_val = Value::Number(f64::from(id));
                Value::List(vec![
                    id_val.clone(),
                    id_val,
                    Value::Number(0.0),              // range state
                    Value::Bool(false),              // isInUse
                    Value::Number(timer_id),         // timerID
                    Value::Number(charge_timer_id),  // timerChargeID
                    Value::Number(0.0),              // quantity
                    Value::Number(0.0),              // maxQuantity
                    Value::Number(0.0),              // containerID
                    Value::Number(1.0),              // rank
                    Value::Bool(false),              // isQueued
                    Value::Bool(a.is_auto_cast),     // isAutoCastOn
                    Value::Number(1.0),              // owner
                ])
            }
            _ => Value::List(Vec::new()),
        },
        _ => return None,
    };

    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Ability, GameData, Timer};
    use crate::panels::AbilityTabEntry;
    use std::time::{Duration, Instant};

    #[test]
    fn gets_ability_icon_data_and_list_by_tab_return_live_timer_and_charge_state() {
        let dir = std::env::temp_dir().join("openhero_gets_ability_live_test");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        let game = GameData::new(install);
        game.set_ability(
            42,
            Ability {
                icon: "forceleap".into(),
                name: "Force Leap".into(),
                description: "Leap to target.".into(),
                level: 1,
                damage_type: "Kinetic".into(),
                gcd: 1.36,
                cooldown: 15.0,
                cooldown_charge: 12.0,
                range_min: 1.0,
                range_max: 3.0,
                energy_cost: 0.0,
                force_cost: 0.0,
                action_point_cost: 0.0,
                is_passive: false,
                cast_time: 0.0,
                channel_time: 0.0,
                is_modal: false,
                is_auto_cast: true,
                on_equip: String::new(),
                has_effect_proc_visuals: true,
            },
        );
        game.set_timer(
            42,
            Some(Timer {
                ends: Instant::now() + Duration::from_secs(5),
                duration: 15.0,
            }),
        );
        game.set_ability_tabs(vec![AbilityTabEntry {
            id: 1,
            label: "Jedi Knight".into(),
            ability_ids: vec![42],
        }]);

        assert_eq!(
            handle(&game, "getsAbilityGlobalCooldownDuration", &[Value::Number(42.0)]),
            Some(Value::Number(1.36))
        );
        assert_eq!(
            handle(&game, "getsAbilityCooldownChargeDuration", &[Value::Number(42.0)]),
            Some(Value::Number(12.0))
        );
        assert_eq!(
            handle(&game, "getsAbilityRangeMin", &[Value::Number(42.0)]),
            Some(Value::Number(1.0))
        );
        assert_eq!(
            handle(&game, "getsAbilityHasEffectProcVisuals", &[Value::Number(42.0)]),
            Some(Value::Bool(true))
        );

        let Some(Value::List(icon_data)) =
            handle(&game, "getsAbilityIconData", &[Value::Number(42.0)])
        else {
            panic!("expected list from getsAbilityIconData");
        };
        assert_eq!(icon_data.len(), 13);
        assert_eq!(icon_data[4], Value::Number(42.0)); // live timerID
        assert_eq!(icon_data[5], Value::Number(42.0)); // live timerChargeID
        assert_eq!(icon_data[11], Value::Bool(true)); // live isAutoCastOn

        let Some(Value::List(tab_list)) =
            handle(&game, "getsAbilityListByTab", &[Value::Number(1.0)])
        else {
            panic!("expected list from getsAbilityListByTab");
        };
        assert_eq!(tab_list.len(), 14);
        assert_eq!(tab_list[5], Value::Number(42.0)); // timerID
        assert_eq!(tab_list[6], Value::Number(42.0)); // timerChargeID
        assert_eq!(tab_list[12], Value::Bool(true)); // isAutoCastOn
    }
}
