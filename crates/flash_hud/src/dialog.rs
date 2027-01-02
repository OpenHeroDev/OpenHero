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

impl ForceRewardType {
    /// The colour of a reply that gives points for this side, as red, green and
    /// blue from 0 to 1. A reply without points has the interface's gold.
    pub const fn color(self) -> [f32; 3] {
        match self {
            Self::None => [0.95, 0.81, 0.38],
            Self::LightSide => [0.15, 0.50, 0.95],
            Self::DarkSide => [0.88, 0.16, 0.18],
        }
    }

    /// The colour of the wheel's lit piece. On a reply without points it keeps
    /// SWTOR's own light.
    pub const fn piece_color(self) -> Option<[f32; 3]> {
        match self {
            Self::None => None,
            Self::LightSide | Self::DarkSide => Some(self.color()),
        }
    }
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
    /// Whether replies that give points for a side have that side's sign.
    pub reply_signs: bool,
    /// Whether the words of the reply that the mouse is on are gold. The gamepad
    /// puts the HUD's mouse on the reply that it lights.
    pub reply_highlight: bool,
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
            reply_signs: true,
            reply_highlight: false,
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

/// The HUD's settings for the signs of the light and the dark side in a
/// conversation. The first is for the signs in front of the replies. The second is
/// for the one in the middle of the wheel, which shows while the mouse is on a
/// reply.
const SIGN_OPTIONS: [&str; 2] = ["GUI_ShowAlignment", "GUI_ShowAlignmentMouse"];

/// What `onChangedGUIOptions` takes to show or hide the signs, when the HUD has to
/// hear about it. That is at the start of a conversation and after a change of the
/// setting in one.
pub fn sign_options(prev: &DialogState, next: &DialogState) -> Option<Value> {
    let tell = next.active && (!prev.active || prev.reply_signs != next.reply_signs);
    tell.then(|| {
        Value::List(
            SIGN_OPTIONS
                .iter()
                .flat_map(|key| [Value::String((*key).into()), Value::Bool(next.reply_signs)])
                .collect(),
        )
    })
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
    fn the_hud_hears_about_the_signs_at_the_start_and_after_a_change() {
        let talk = |active, reply_signs| DialogState {
            active,
            reply_signs,
            ..Default::default()
        };
        let told = |on| {
            let keys = ["GUI_ShowAlignment", "GUI_ShowAlignmentMouse"];
            let options = keys
                .into_iter()
                .flat_map(|key| [Value::String(key.into()), Value::Bool(on)]);
            Some(Value::List(options.collect()))
        };
        let (off, on) = (false, true);
        assert_eq!(sign_options(&talk(false, on), &talk(true, on)), told(on));
        assert_eq!(sign_options(&talk(false, off), &talk(true, off)), told(off));
        assert_eq!(sign_options(&talk(true, on), &talk(true, off)), told(off));
        assert_eq!(sign_options(&talk(true, on), &talk(true, on)), None);
        // Without a conversation there is nothing to show.
        assert_eq!(sign_options(&talk(false, on), &talk(false, off)), None);
        assert_eq!(sign_options(&talk(true, on), &talk(false, off)), None);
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
