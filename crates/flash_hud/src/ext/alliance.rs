//! Alliance / Contact window HUD state and `ExternalInterface` query handlers.
//!
//! Serializes contacts and alerts into the exact flat array shapes expected by
//! `as.UI.Window.AllianceWindow.AllianceContactData.parseAllianceData` and
//! `AllianceAlertData.parseAlertData`.

use crate::Value;
use crate::game::GameData;

/// One contact row for `getsAllianceContacts` / `AllianceContactData.parseAllianceData`.
#[derive(Debug, Clone, PartialEq)]
pub struct AllianceContactEntry {
    pub id: u64,
    pub fqn: String,
    pub is_reactivated: bool,
    pub is_companion: bool,
    pub is_able_to_be_summoned: bool,
    pub is_ability_to_summon_overridden: bool,
    pub is_able_to_sell: bool,
    pub name: String,
    pub description: String,
    pub description_blurb: String,
    pub contact_category: String,
    pub contact_category_order: i32,
    pub current_status: u32,
    pub influence: i64,
    pub max_influence: i64,
    pub influence_level_current: u32,
    pub influence_level_max: u32,
    pub image: String,
    pub can_dump_inventory: bool,
    pub quest_name: String,
    pub is_summoned: bool,
    pub is_disabled_for_story_area: bool,
    pub companion_role: u8,
    pub follower_category: String,
    pub follower_category_order: i32,
    pub can_travel: bool,
    pub map_note_label: String,
    pub area_name: String,
}

impl AllianceContactEntry {
    /// Appends the flat array elements read by `AllianceContactData.parseAllianceData`.
    pub fn push_alliance_data(&self, out: &mut Vec<Value>) {
        out.push(Value::Number(self.id as f64)); // m_id
        out.push(Value::Bool(self.is_reactivated)); // m_isReactivated
        out.push(Value::Bool(self.is_companion)); // m_isCompanion
        out.push(Value::Bool(self.is_able_to_be_summoned)); // m_isAbleToBeSummoned
        out.push(Value::Bool(self.is_ability_to_summon_overridden)); // m_isAbilityToSummonOverridden
        out.push(Value::Bool(self.is_able_to_sell)); // m_isAbleToSell
        out.push(Value::String(self.name.clone())); // m_name
        out.push(Value::String(self.description.clone())); // m_description
        out.push(Value::String(self.description_blurb.clone())); // m_descriptionBlurb
        out.push(Value::String(self.contact_category.clone())); // m_contactCategory
        out.push(Value::Number(f64::from(self.contact_category_order))); // m_contactCategoryDisplayOrder
        out.push(Value::Number(f64::from(self.current_status))); // m_currentStatus
        out.push(Value::Number(self.influence as f64)); // m_influence
        out.push(Value::Number(self.max_influence as f64)); // m_maxInfluence
        out.push(Value::Number(f64::from(self.influence_level_current))); // m_influenceLevelCurrent
        out.push(Value::Number(f64::from(self.influence_level_max))); // m_influenceLevelMax
        out.push(Value::String(self.image.clone())); // m_image
        out.push(Value::Bool(self.can_dump_inventory)); // m_canDumpInventory

        // `parseContactStatusOverride`: timeRemaining, isTimerPaused, questName, deeplinkArgs (null = 1 slot).
        out.push(Value::Number(0.0));
        out.push(Value::Bool(false));
        out.push(Value::String(self.quest_name.clone()));
        out.push(Value::Null);

        if self.is_able_to_be_summoned || self.is_reactivated {
            out.push(Value::Bool(self.is_summoned)); // m_isSummoned
            out.push(Value::Bool(self.is_disabled_for_story_area)); // m_isDisabledForStoryArea
            out.push(Value::Number(f64::from(self.companion_role))); // m_companionRole
            out.push(Value::String(self.follower_category.clone())); // m_followerCategory
            out.push(Value::Number(f64::from(self.follower_category_order))); // m_followerCategoryDisplayOrder
        }
    }
}

/// One alert row for `getsAllianceAlerts` / `AllianceAlertData.parseAlertData`.
#[derive(Debug, Clone, PartialEq)]
pub struct AllianceAlertEntry {
    pub id: u64,
    pub contact_id: u64,
    pub quest_id: Option<u64>,
    pub name: String,
    pub contact_name: String,
    pub contact_status: u32,
    pub image: String,
    pub category_name: String,
    pub description: String,
}

impl AllianceAlertEntry {
    /// Appends the 6 flat array elements read by `AllianceAlertData.parseAlertData`.
    pub fn push_alert_data(&self, out: &mut Vec<Value>) {
        out.push(Value::Number(self.id as f64)); // m_id
        out.push(Value::Number(self.contact_id as f64)); // m_contactID
        out.push(Value::String(self.name.clone())); // m_name
        out.push(Value::String(self.contact_name.clone())); // m_contactName
        out.push(Value::Number(f64::from(self.contact_status))); // m_contactStatus
        out.push(Value::String(self.image.clone())); // m_image
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AllianceHudState {
    pub contacts: Vec<AllianceContactEntry>,
    pub alerts: Vec<AllianceAlertEntry>,
    pub active_contact_fqn: String,
}

impl AllianceHudState {
    /// All contacts one after another, as `getsAllianceContacts` answers them
    /// and `onAllianceContactsUpdated` takes them.
    pub fn flat_contacts(&self) -> Vec<Value> {
        let mut out = Vec::with_capacity(self.contacts.len() * 27);
        for c in &self.contacts {
            c.push_alliance_data(&mut out);
        }
        out
    }
}

/// Whether the HUD means this contact. The game's contact numbers have 64
/// bits, and the HUD keeps only the first 15 or 16 digits of them.
pub fn is_contact(id: u64, arg: &Value) -> bool {
    let sent = match arg {
        Value::Number(n) => *n,
        Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        _ => return false,
    };
    (id as f64 - sent).abs() <= id as f64 * 1e-14
}

fn arg_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

/// Answer Alliance / Contact window `ExternalInterface` queries from [`GameData`].
pub fn handle_query(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    let s = game.alliance_state();
    let val = match name {
        "getsAllianceContacts" => Value::List(s.flat_contacts()),
        "getsAllianceAlerts" => {
            let mut out = Vec::with_capacity(s.alerts.len() * 6);
            for a in &s.alerts {
                a.push_alert_data(&mut out);
            }
            Value::List(out)
        }
        "getsExtendedAlertData" => {
            let alert_id = args.first().and_then(arg_u64);
            let of_contact =
                |a: &&AllianceAlertEntry| args.get(1).is_some_and(|c| is_contact(a.contact_id, c));
            let named = s.alerts.iter().find(|a| Some(a.id) == alert_id);
            if let Some(a) = named.or_else(|| s.alerts.iter().find(of_contact)) {
                Value::List(vec![
                    Value::String(a.category_name.clone()),
                    Value::String(a.description.clone()),
                ])
            } else {
                Value::List(vec![
                    Value::String(String::new()),
                    Value::String(String::new()),
                ])
            }
        }
        "getsCanTravelToContact" => {
            let can = args
                .first()
                .and_then(|id| s.contacts.iter().find(|c| is_contact(c.id, id)))
                .is_some_and(|c| c.can_travel);
            Value::Bool(can)
        }
        "getsIsContactFQNActiveCompanion" => {
            let fqn = match args.first() {
                Some(Value::String(f)) => f.as_str(),
                _ => "",
            };
            Value::Bool(!fqn.is_empty() && fqn.eq_ignore_ascii_case(&s.active_contact_fqn))
        }
        "getsInfluenceLevelTooltip" => {
            let tip = args
                .first()
                .and_then(|id| s.contacts.iter().find(|c| is_contact(c.id, id)))
                .map_or_else(String::new, |c| {
                    let mut text = format!(
                        "Influence Rank {}/{} ({}/{})",
                        c.influence_level_current,
                        c.influence_level_max,
                        c.influence,
                        c.max_influence
                    );
                    if !c.area_name.is_empty() || !c.map_note_label.is_empty() {
                        text.push_str(&format!(" — {} ({})", c.map_note_label, c.area_name));
                    }
                    text
                });
            Value::String(tip)
        }
        "getsAllianceContactInteractions" => Value::List(Vec::new()),
        _ => return None,
    };
    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_is_found_by_the_rounded_number_the_hud_sends() {
        let (kira, other) = (0xe000_0021_4052_bddf_u64, 0xe000_0195_d006_fb9e_u64);
        let sent = Value::Number(kira as f64);
        assert!(is_contact(kira, &sent));
        assert!(!is_contact(other, &sent));
        // ActionScript writes a number with 15 digits.
        let text = Value::String(format!("{:.14e}", kira as f64));
        assert!(is_contact(kira, &text));
        assert!(!is_contact(other, &text));
        assert!(is_contact(1001, &Value::Number(1001.0)));
        assert!(!is_contact(1001, &Value::Number(1002.0)));
        assert!(!is_contact(1001, &Value::Number(f64::NAN)));
        assert!(!is_contact(1001, &Value::Null));
    }

    #[test]
    fn alliance_contact_and_alert_serialization_matches_as2_layout() {
        let contact = AllianceContactEntry {
            id: 1001,
            fqn: "nco.companions_original.jedi_knight.kira_carsen".into(),
            is_reactivated: false,
            is_companion: true,
            is_able_to_be_summoned: true,
            is_ability_to_summon_overridden: false,
            is_able_to_sell: true,
            name: "Kira Carsen".into(),
            description: "Jedi Knight Padawan".into(),
            description_blurb: "Padawan".into(),
            contact_category: "Class Companions".into(),
            contact_category_order: 1,
            current_status: 1,
            influence: 12_000,
            max_influence: 250_000,
            influence_level_current: 3,
            influence_level_max: 50,
            image: "companions/kira_carsen".into(),
            can_dump_inventory: true,
            quest_name: String::new(),
            is_summoned: true,
            is_disabled_for_story_area: false,
            companion_role: 4,
            follower_category: "Force Users".into(),
            follower_category_order: 1,
            can_travel: true,
            map_note_label: "Kira Carsen".into(),
            area_name: "Tython".into(),
        };
        let alert = AllianceAlertEntry {
            id: 2001,
            contact_id: 1001,
            quest_id: Some(3001),
            name: "To Find a Findsman".into(),
            contact_name: "Yuun".into(),
            contact_status: 1,
            image: "companions/yuun".into(),
            category_name: "Alliance Alert".into(),
            description: "Investigate Yuun on Zakuul.".into(),
        };

        let dir = std::env::temp_dir().join("openhero_ext_alliance_test");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        let game = GameData::new(install);
        game.set_alliance_state(AllianceHudState {
            contacts: vec![contact],
            alerts: vec![alert],
            active_contact_fqn: "nco.companions_original.jedi_knight.kira_carsen".into(),
        });

        let Some(Value::List(contacts_flat)) = handle_query(&game, "getsAllianceContacts", &[])
        else {
            panic!("expected contacts list");
        };
        // 18 base + 4 statusOverride (with null deeplink) + 5 follower = 27 elements.
        assert_eq!(contacts_flat.len(), 27);
        assert_eq!(contacts_flat[0], Value::Number(1001.0));
        assert_eq!(contacts_flat[6], Value::String("Kira Carsen".into()));
        assert_eq!(contacts_flat[21], Value::Null);
        assert_eq!(contacts_flat[22], Value::Bool(true)); // is_summoned
        assert_eq!(contacts_flat[24], Value::Number(4.0)); // companion_role

        let Some(Value::List(alerts_flat)) = handle_query(&game, "getsAllianceAlerts", &[]) else {
            panic!("expected alerts list");
        };
        assert_eq!(alerts_flat.len(), 6);
        assert_eq!(alerts_flat[0], Value::Number(2001.0));
        assert_eq!(alerts_flat[1], Value::Number(1001.0));
        assert_eq!(alerts_flat[2], Value::String("To Find a Findsman".into()));

        let Some(Value::List(ext_alert)) = handle_query(
            &game,
            "getsExtendedAlertData",
            &[Value::Number(2001.0), Value::Number(1001.0)],
        ) else {
            panic!("expected extended alert data");
        };
        assert_eq!(
            ext_alert,
            vec![
                Value::String("Alliance Alert".into()),
                Value::String("Investigate Yuun on Zakuul.".into()),
            ]
        );
        assert_eq!(
            handle_query(
                &game,
                "getsIsContactFQNActiveCompanion",
                &[Value::String(
                    "nco.companions_original.jedi_knight.kira_carsen".into()
                )]
            ),
            Some(Value::Bool(true))
        );
    }
}
