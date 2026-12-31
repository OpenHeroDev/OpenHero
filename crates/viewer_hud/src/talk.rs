//! Conversation wheel geometry, `TalkScene` trait, and pointer reply selection.

use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;

use crate::model::{Talk, TalkChoice, WheelArea};
use crate::{WHEEL_BOX, WHEEL_CHOICES, WHEEL_HUB};

/// The reply under a point from the wheel's hub: one of the six bearings,
/// if the point is far enough out and close enough to one.
pub fn wheel_reply(offset: [f32; 2], count: usize) -> Option<usize> {
    // Right top-to-bottom, then left top-to-bottom (the label order).
    const BEARINGS: [f32; WHEEL_CHOICES] = [45.0, 90.0, 135.0, 315.0, 270.0, 225.0];
    if (offset[0] * offset[0] + offset[1] * offset[1]).sqrt() < 24.0 {
        return None;
    }
    let bearing = offset[0].atan2(-offset[1]).to_degrees().rem_euclid(360.0);
    (0..count.min(WHEEL_CHOICES))
        .map(|i| (i, (bearing - BEARINGS[i] + 180.0).rem_euclid(360.0) - 180.0))
        .filter(|(_, apart)| apart.abs() <= 40.0)
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map(|(i, _)| i)
}

/// The HUD's view of a conversation. `Talk` lives in the viewer library and
/// the HUD's types live here, so this is a trait the HUD crate adds to it.
pub trait TalkScene {
    fn scene(&self) -> Talk;
}

impl TalkScene for viewer::Talk {
    /// What the HUD's conversation panel needs, in the same shape.
    fn scene(&self) -> Talk {
        let line = |n: &fmt_swtor::cnv::Node| {
            self.lines
                .get(&n.id)
                .cloned()
                .unwrap_or_else(|| "(no line)".into())
        };
        let Some(n) = self.walk.node() else {
            return Talk {
                speaker: String::new(),
                line: "(the conversation has ended: Esc to close)".into(),
                choices: Vec::new(),
                selected: 0,
                hint: "Esc close".into(),
            };
        };
        let options = self.walk.options_for(&self.class, self.female);
        let show_wheel = self.wheel_visible();
        let choices: Vec<String> = if show_wheel {
            options
                .iter()
                .map(|o| {
                    self.wheel_lines
                        .get(&o.id)
                        .cloned()
                        .unwrap_or_else(|| viewer::talk::wheel_text(&line(o)))
                })
                .collect()
        } else {
            Vec::new()
        };
        // A silent cinematic beat (such as an intro camera move or fade-in)
        // or a line that says nothing (the player's unspoken replies, such
        // as "Goodbye." or "[Attack]", whose only text is the wheel's) hides
        // the subtitle strip: no "You" over an empty line.
        let silent = !self.walk.says_something(n);
        let speaker = if silent {
            String::new()
        } else {
            match n.speaker {
                None => "You".to_string(),
                // The game files do not name every speaker. The line then
                // stands without a name.
                Some(id) => self.speakers.get(&id).cloned().unwrap_or_default(),
            }
        };
        let shown_line = if silent { String::new() } else { line(n) };
        let hint = if !choices.is_empty() {
            if choices.len() <= 9 {
                format!(
                    "1-{} / arrows / click choose   Enter pick   Esc close",
                    choices.len()
                )
            } else {
                "1-9 / arrows / click choose   Enter pick   Esc close".into()
            }
        } else if options.is_empty() {
            "Space end   Esc close".into()
        } else {
            "Space skip   Esc close".into()
        };
        Talk {
            speaker,
            line: shown_line,
            selected: self.selected.min(choices.len().saturating_sub(1)),
            choices,
            hint,
        }
    }
}

/// The wheel labels are real buttons: hovering moves the focus and a click
/// picks the reply.
pub fn talk_pointer(
    mut game: ResMut<viewer::Game>,
    choices: Query<(&Interaction, &TalkChoice), Changed<Interaction>>,
    labels: Query<(&Interaction, &TalkChoice)>,
    wheel: Query<&RelativeCursorPosition, With<WheelArea>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    let Some(t) = &mut game.talk else { return };
    if !t.wheel_visible() {
        return;
    }
    let count = t.walk.options_for(&t.class, t.female).len();
    let over_label = labels.iter().any(|(i, choice)| {
        choice.0 < count && matches!(i, Interaction::Hovered | Interaction::Pressed)
    });
    for (interaction, choice) in &choices {
        if !matches!(interaction, Interaction::Hovered | Interaction::Pressed) {
            continue;
        }
        if choice.0 >= count {
            continue;
        }
        if *interaction == Interaction::Hovered && t.selected != choice.0 {
            viewer::ui_sound::request("play_gui_interface_rollover");
        }
        t.selected = choice.0;
        if *interaction == Interaction::Pressed && t.walk.pick_for(&t.class, t.female, choice.0) {
            viewer::ui_sound::request("play_gui_interface_buttonrelease");
            t.walk.skip_silent_routing(&t.class, t.female);
            t.selected = 0;
            break;
        }
    }
    if over_label {
        return;
    }
    // Clicking a wedge away from its label works too.
    let Some(pointer) = wheel.single().ok().filter(|r| r.cursor_over()) else {
        return;
    };
    let Some(normalized) = pointer.normalized else {
        return;
    };
    let offset = [
        normalized.x * WHEEL_BOX[0] - WHEEL_HUB[0],
        normalized.y * WHEEL_BOX[1] - WHEEL_HUB[1],
    ];
    if let Some(i) = wheel_reply(offset, count) {
        t.selected = i;
        if mouse.just_pressed(MouseButton::Left) && t.walk.pick_for(&t.class, t.female, i) {
            t.walk.skip_silent_routing(&t.class, t.female);
            t.selected = 0;
        }
    }
}
