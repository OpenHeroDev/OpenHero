//! SWTOR Flash HUD conversation (dialog) state and AVM1 invoke helpers.

use crate::Value;

/// `as.HSLEnums.Enums.CNVTYPE_*` values from `ui_hud`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConversationType {
    Standard = 2,
    Expanded = 3,
    Comlink = 4,
}

/// `as.HSLEnums.Enums.CNV_FORCE_REWARD_TYPE_*` values from `ui_hud`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ForceRewardType {
    None = 1,
    LightSide = 2,
    DarkSide = 3,
}

/// `as.HSLEnums.Enums.CNVSTATUS_*` values from `ui_hud`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ConversationStatus {
    PlayingNode = 1,
    ShowingChoices = 2,
    Finished = 3,
}

/// One reply wedge on SWTOR's `ConversationResponse` wheel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogChoice {
    pub node_id: i64,
    pub text: String,
    pub index: i32,
    pub force_reward: ForceRewardType,
    pub disabled: bool,
    pub transaction: bool,
}

/// Complete snapshot of the active conversation pushed from OpenHero to `HudThread`.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogState {
    pub active: bool,
    pub cnv_type: ConversationType,
    pub player_id: f64,
    pub node_id: i64,
    pub speaker: String,
    pub subtitle: String,
    pub choices: Vec<DialogChoice>,
    pub send_immediately: bool,
    pub timer_seconds: f64,
    pub status: ConversationStatus,
    pub subtitle_color: String,
    pub subtitle_bg_color: String,
    pub subtitle_bg_alpha: f64,
}

impl Default for DialogState {
    fn default() -> Self {
        Self {
            active: false,
            cnv_type: ConversationType::Standard,
            player_id: 1.0,
            node_id: 0,
            speaker: String::new(),
            subtitle: String::new(),
            choices: Vec::new(),
            send_immediately: true,
            timer_seconds: 0.0,
            status: ConversationStatus::PlayingNode,
            subtitle_color: "96E3FF".to_string(),
            subtitle_bg_color: "000000".to_string(),
            subtitle_bg_alpha: 0.0,
        }
    }
}

/// Build the `onConversationChoicesShow` invoke argument list for 2 or 3 choices.
///
/// `ConversationResponse.conversationChoicesShow` reads `arguments[0]` as `nodeNumber`
/// and `arguments[1]` as `m_numberOfChoices`, followed by `count * 5` choice args and
/// `sendResponseFlag`.
pub fn build_choices_args(
    node_id: i64,
    choices: &[DialogChoice],
    send_immediately: bool,
) -> Option<Vec<Value>> {
    if choices.is_empty() {
        return None;
    }
    let count = choices.len().max(2);
    let mut args = Vec::with_capacity(3 + count * 5);
    args.push(Value::Number(node_id as f64));
    args.push(Value::Number(count as f64));
    for i in 0..count {
        if let Some(c) = choices.get(i) {
            args.push(Value::String(c.text.clone()));
            args.push(Value::Number(f64::from(c.index)));
            args.push(Value::Number(f64::from(c.force_reward as u8)));
            args.push(Value::Bool(c.disabled));
            args.push(Value::Bool(c.transaction));
        } else {
            args.push(Value::String(String::new()));
            args.push(Value::Number(-1.0));
            args.push(Value::Number(f64::from(ForceRewardType::None as u8)));
            args.push(Value::Bool(true));
            args.push(Value::Bool(false));
        }
    }
    args.push(Value::Bool(send_immediately));
    Some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(index: i32, text: &str) -> DialogChoice {
        DialogChoice {
            node_id: 100 + i64::from(index),
            text: text.to_string(),
            index,
            force_reward: ForceRewardType::None,
            disabled: false,
            transaction: false,
        }
    }

    #[test]
    fn build_choices_args_pads_single_choice_to_two_wheel_slots() {
        let args = build_choices_args(7, &[choice(1, "Only option")], false).unwrap();
        assert_eq!(args[0], Value::Number(7.0));
        assert_eq!(args[1], Value::Number(2.0));
        assert_eq!(args.len(), 3 + 2 * 5);
        assert_eq!(args[2], Value::String("Only option".into()));
        assert_eq!(args[7], Value::String(String::new()));
        assert_eq!(args[8], Value::Number(-1.0));
        assert_eq!(args[10], Value::Bool(true));
        assert_eq!(args[12], Value::Bool(false));
    }

    #[test]
    fn build_choices_args_preserves_all_expanded_choices_above_three() {
        for total in [4usize, 5, 6] {
            let mut choices: Vec<DialogChoice> = (1..=total as i32)
                .map(|i| choice(i, &format!("Reply {i}")))
                .collect();
            choices[2].force_reward = ForceRewardType::LightSide;
            choices[3].disabled = true;
            choices[3].transaction = true;

            let args = build_choices_args(42, &choices, true).unwrap();
            assert_eq!(args[0], Value::Number(42.0));
            assert_eq!(args[1], Value::Number(total as f64));
            assert_eq!(args.len(), 3 + total * 5);
            for i in 0..total {
                let base = 2 + i * 5;
                assert_eq!(args[base], Value::String(format!("Reply {}", i + 1)));
                assert_eq!(args[base + 1], Value::Number((i + 1) as f64));
            }
            assert_eq!(
                args[2 + 2 * 5 + 2],
                Value::Number(f64::from(ForceRewardType::LightSide as u8))
            );
            assert_eq!(args[2 + 3 * 5 + 3], Value::Bool(true));
            assert_eq!(args[2 + 3 * 5 + 4], Value::Bool(true));
            assert_eq!(args.last(), Some(&Value::Bool(true)));
        }
    }
}
