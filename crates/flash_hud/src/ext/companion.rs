//! Live companion HUD state and `ExternalInterface` query handlers.
//!
//! Answers the companion party frame, companion sheet, and companion vanity
//! queries from the active companion's state, level, influence, and role.

use std::sync::{OnceLock, RwLock};

use crate::Value;
use crate::panels::{ItemEntry, item_slot_tuple};

/// Live companion snapshot pushed from the simulation/viewer into `flash_hud`.
#[derive(Debug, Clone, PartialEq)]
pub struct CompanionHudState {
    /// True when a companion is currently summoned and present in the world.
    pub active: bool,
    /// True when at least one companion is unlocked and can be summoned.
    pub summonable: bool,
    /// Whether the companion quickbar is expanded.
    pub quickbar_expanded: bool,
    /// Companion spec id (`chrCompanionInfo_Prototype` key).
    pub spec_id: u64,
    pub name: String,
    pub gender_male: bool,
    pub level: u32,
    /// SWTOR `CHARACTERROLE_*`: `2=HEAL`, `3=TANK`, `4=DAMAGE`.
    pub role: u8,
    pub influence: i64,
    pub influence_max: i64,
    pub influence_level: u32,
    pub influence_level_max: u32,
    /// Portrait address from `chrCompanionInfo_Portrait` (`img://gfx/portraits/...`).
    pub portrait: String,
    pub damage_stat: String,
    pub damage_tooltip: String,
    pub survivability_stat: String,
    pub survivability_tooltip: String,
    pub support_stat: String,
    pub support_tooltip: String,
    pub hide_helmet: bool,
    pub can_hide_helmet: bool,
    pub can_color_match: bool,
    pub equip_slots: Vec<(u8, ItemEntry)>,
}

impl Default for CompanionHudState {
    fn default() -> Self {
        Self {
            active: false,
            summonable: false,
            quickbar_expanded: false,
            spec_id: 0,
            name: String::new(),
            gender_male: false,
            level: 1,
            role: 4, // CHARACTERROLE_DAMAGE
            influence: 0,
            influence_max: 250_000,
            influence_level: 1,
            influence_level_max: 50,
            portrait: String::new(),
            damage_stat: "0".into(),
            damage_tooltip: String::new(),
            survivability_stat: "0".into(),
            survivability_tooltip: String::new(),
            support_stat: "0".into(),
            support_tooltip: String::new(),
            hide_helmet: false,
            can_hide_helmet: true,
            can_color_match: true,
            equip_slots: Vec::new(),
        }
    }
}

static STATE: OnceLock<RwLock<CompanionHudState>> = OnceLock::new();

fn store() -> &'static RwLock<CompanionHudState> {
    STATE.get_or_init(|| RwLock::new(CompanionHudState::default()))
}

pub fn get_state() -> CompanionHudState {
    store()
        .read()
        .map(|s| s.clone())
        .unwrap_or_default()
}

pub fn set_state(next: CompanionHudState) {
    if let Ok(mut guard) = store().write() {
        *guard = next;
    }
}

/// Toggles or explicitly sets the companion quickbar expanded state and returns
/// the new boolean value for `cmdToggleCompanionQuickbar`.
pub fn toggle_quickbar(set_opt: Option<bool>) -> bool {
    let Ok(mut guard) = store().write() else {
        return false;
    };
    guard.quickbar_expanded = set_opt.unwrap_or(!guard.quickbar_expanded);
    guard.quickbar_expanded
}

/// Normalizes a `chrCompanionInfo_Portrait` (`_Portrait`) string into a
/// `img://gfx/portraits/...` address suitable for `BitmapData.loadBitmap`.
pub fn normalize_portrait_address(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("img://") {
        trimmed.to_string()
    } else if trimmed.starts_with("gfx/") {
        format!("img://{trimmed}")
    } else {
        format!("img://gfx/portraits/{trimmed}")
    }
}

/// Answer companion-related `ExternalInterface` queries from [`CompanionHudState`].
pub fn handle_query(name: &str, _args: &[Value]) -> Option<Value> {
    let s = get_state();
    let val = match name {
        "getsCompanionDamageStat" => Value::List(vec![
            Value::String("DAMAGE".into()),
            Value::String(if s.active { s.damage_stat } else { "0".into() }),
        ]),
        "getsCompanionSurvivabilityStat" => Value::List(vec![
            Value::String("SURVIVABILITY".into()),
            Value::String(if s.active {
                s.survivability_stat
            } else {
                "0".into()
            }),
        ]),
        "getsCompanionSupportStat" => Value::List(vec![
            Value::String("SUPPORT".into()),
            Value::String(if s.active { s.support_stat } else { "0".into() }),
        ]),
        "getsCompanionDamageTooltip" => Value::String(s.damage_tooltip),
        "getsCompanionSurvivabilityTooltip" => Value::String(s.survivability_tooltip),
        "getsCompanionSupportTooltip" => Value::String(s.support_tooltip),
        "getsCompanionInfluence" => Value::Number(s.influence as f64),
        "getsCompanionInfluenceMax" => Value::Number(s.influence_max as f64),
        "getsCompanionInfluenceLevel" => Value::Number(f64::from(s.influence_level)),
        "getsCompanionInfluenceLevelMax" => Value::Number(f64::from(s.influence_level_max)),
        "getsIsCompanionActive" => Value::Bool(s.active),
        "getsHasShipCompanions" => Value::Bool(s.summonable),
        "getsCompanionEquipSlots" => {
            let mut out = Vec::with_capacity(s.equip_slots.len() * 10);
            for (slot_num, item) in &s.equip_slots {
                out.extend(item_slot_tuple(*slot_num, item));
            }
            Value::List(out)
        }
        "getsCompanionEquipped" => Value::Number(s.equip_slots.len() as f64),
        "getsCompanionVanityHiddenHelmet" => Value::Bool(s.hide_helmet),
        "GetCompanionCanUseHideHelmet" => Value::Bool(s.can_hide_helmet),
        "GetCurrentCompanionOutfitCanUseColorMatch" => Value::Bool(s.can_color_match),
        "getsTimedCompanionStatusOverrides" => Value::Bool(false),
        _ => return None,
    };
    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsummoned_companion_reports_inactive_and_zero_stats() {
        set_state(CompanionHudState {
            active: false,
            summonable: true,
            damage_stat: "115".into(),
            survivability_stat: "1200".into(),
            support_stat: "50".into(),
            ..Default::default()
        });
        assert_eq!(
            handle_query("getsIsCompanionActive", &[]),
            Some(Value::Bool(false))
        );
        assert_eq!(
            handle_query("getsHasShipCompanions", &[]),
            Some(Value::Bool(true))
        );
        assert_eq!(
            handle_query("getsCompanionDamageStat", &[]),
            Some(Value::List(vec![
                Value::String("DAMAGE".into()),
                Value::String("0".into()),
            ]))
        );
        assert_eq!(
            handle_query("getsCompanionSurvivabilityStat", &[]),
            Some(Value::List(vec![
                Value::String("SURVIVABILITY".into()),
                Value::String("0".into()),
            ]))
        );
    }

    #[test]
    fn active_companion_answers_live_stats_influence_and_portrait() {
        set_state(CompanionHudState {
            active: true,
            summonable: true,
            spec_id: 0xe000_1111_2222_3333,
            name: "Kira Carsen".into(),
            level: 25,
            role: 4,
            influence: 40_000,
            influence_max: 250_000,
            influence_level: 5,
            influence_level_max: 50,
            portrait: normalize_portrait_address("companions/kira_carsen.dds"),
            damage_stat: "122".into(),
            survivability_stat: "12441".into(),
            support_stat: "53".into(),
            ..Default::default()
        });
        assert_eq!(
            handle_query("getsIsCompanionActive", &[]),
            Some(Value::Bool(true))
        );
        assert_eq!(
            handle_query("getsCompanionDamageStat", &[]),
            Some(Value::List(vec![
                Value::String("DAMAGE".into()),
                Value::String("122".into()),
            ]))
        );
        assert_eq!(
            handle_query("getsCompanionInfluence", &[]),
            Some(Value::Number(40_000.0))
        );
        assert_eq!(
            handle_query("getsCompanionInfluenceLevel", &[]),
            Some(Value::Number(5.0))
        );
        assert_eq!(
            handle_query("getsCompanionInfluenceLevelMax", &[]),
            Some(Value::Number(50.0))
        );
        assert_eq!(
            get_state().portrait,
            "img://gfx/portraits/companions/kira_carsen.dds"
        );
    }
}
