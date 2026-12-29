//! SWTOR's holocom: `ui_hud`'s `ConversationAlertManager`, the button at
//! the bottom left that rings when someone calls, and loads
//! `bwaui_holocall` when the game turns it on.
//!
//! The game tells it the calls waiting with `onChangedHolocomCall`: four
//! values per call (the mission, the caller's name, the caller's kind and
//! the conversation's type, where 4 is a comlink and lights the comlink
//! button instead), then `onChangedRemoteCommunicationEnabled()`, which
//! wakes the window, shows the right button and plays the ring. While the
//! player is in combat (`onChangedPlayerCombatState(2)`) the button is
//! dimmed and can't be pressed. Pressing it sends `cmdAnswerCall(mission,
//! conversation type)` back, and the call's conversation plays: the
//! caller's own, named on their NPC record, from the mission task that
//! waits for it ([`swtor_world::quests::Missions::waiting_calls`]).
//!
//! The Interact key answers too. With nothing in reach to use, a press sets
//! `Game::answer_call`, and [`sync`] then answers the first call the window
//! offers, as its button does.

use std::collections::HashMap;

use bevy::prelude::*;
use flash_hud::Value;

use super::Overlay;

/// `HSLEnums.Enums.COMBAT_STATE_NONE` and `COMBAT_STATE_COMBAT`.
const COMBAT_STATE_NONE: f64 = 0.0;
const COMBAT_STATE_COMBAT: f64 = 2.0;
/// The HUD's conversation types (`HSLEnums.Enums.CNVTYPE_*`): the same
/// numbers the conversation records carry.
const CNVTYPE_CONVERSATION: f64 = 2.0;
const CNVTYPE_SWTORSTYLE: f64 = 3.0;
const CNVTYPE_COMLINK: f64 = 4.0;
/// The HUD's panels finish loading a little after its first frame; the
/// calls are told to it once it has had this long.
const SETTLE_SECS: f32 = 3.0;
/// The caller's kind for a call from an NPC (the speaker enum's NPC value,
/// as the lgdolman/swtor-dx12-emu notes record for the Guardian's calls).
const CALLER_NPC: f64 = 2.0;

/// What a caller's call needs: the conversation their NPC record names, and
/// its type as the HUD numbers it.
#[derive(Clone)]
pub(super) struct Caller {
    conversation: Option<String>,
    kind: f64,
    name: String,
}

/// The HUD's conversation type for a conversation record's.
fn conversation_kind(kind: fmt_swtor::cnv::ConversationType) -> f64 {
    match kind {
        fmt_swtor::cnv::ConversationType::Standard => CNVTYPE_CONVERSATION,
        fmt_swtor::cnv::ConversationType::Kotor => CNVTYPE_SWTORSTYLE,
        fmt_swtor::cnv::ConversationType::Comlink => CNVTYPE_COMLINK,
    }
}

/// A caller's name from their record's internal name, when the install has
/// none to give: `…derrin_weller` is "Derrin Weller".
fn plain_name(npc: &str) -> String {
    npc.rsplit('.')
        .next()
        .unwrap_or(npc)
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The flattened arguments of `onChangedHolocomCall`: per call, the
/// mission, the caller's name, the caller's kind and the conversation type.
fn call_args(calls: &[(usize, String, f64)]) -> Vec<Value> {
    calls
        .iter()
        .flat_map(|(mission, name, kind)| {
            [
                Value::Number(*mission as f64),
                Value::String(name.clone()),
                Value::Number(CALLER_NPC),
                Value::Number(*kind),
            ]
        })
        .collect()
}

/// The mission whose call the Interact key answers: the first one waiting that
/// the HUD has been told of (`told`, by mission and step). The call the player
/// is in (`answering`) is not offered. `free` is whether the player may take
/// a call now.
fn call_to_answer(
    waiting: &[swtor_world::quests::WaitingCall],
    told: Option<&[(usize, i64)]>,
    answering: Option<usize>,
    free: bool,
) -> Option<usize> {
    let told = told.filter(|_| free)?;
    waiting
        .iter()
        .find(|c| Some(c.mission) != answering && told.contains(&(c.mission, c.step)))
        .map(|c| c.mission)
}

/// Reads a caller's NPC record once: the conversation it names and that
/// conversation's type.
fn caller(
    npc: &str,
    install: Option<&viewer::SharedInstall>,
    catalog: Option<&viewer::SharedCatalog>,
) -> Caller {
    let mut out = Caller {
        conversation: None,
        kind: CNVTYPE_CONVERSATION,
        name: plain_name(npc),
    };
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return out;
    };
    let Ok(fields) = catalog.0.fields_by_name(&install.0, npc) else {
        return out;
    };
    out.conversation = swtor_world::catalog::conversation_specs(&fields)
        .into_iter()
        .next();
    if let Some(spec) = &out.conversation
        && let Ok((_, c)) = catalog.0.find_conversation(&install.0, spec)
    {
        out.kind = conversation_kind(c.cnv_type);
    }
    out
}

/// Tells the holocom the calls waiting and the player's combat state, and
/// plays a call's conversation when its button or the Interact key is pressed.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    mut index: ResMut<crate::QuestIndex>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut callers: Local<HashMap<String, Caller>>,
    mut told: Local<Option<Vec<(usize, i64)>>>,
    mut combat_told: Local<Option<bool>>,
    mut shown_for: Local<f32>,
) {
    // A press counts only in the frame it was made. It is taken before every
    // early return, so an old one never answers a later call.
    let key_pressed = game.answer_call;
    if key_pressed {
        game.answer_call = false;
    }
    let Some(mut o) = overlay else { return };
    if !o.shown {
        return;
    }
    *shown_for += time.delta_secs();
    if *shown_for < SETTLE_SECS {
        return;
    }
    let in_combat = game.world.in_combat(crate::PLAYER);
    if *combat_told != Some(in_combat) {
        *combat_told = Some(in_combat);
        let state = if in_combat {
            COMBAT_STATE_COMBAT
        } else {
            COMBAT_STATE_NONE
        };
        o.thread
            .invoke("onChangedPlayerCombatState", vec![Value::Number(state)]);
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    // The Interact key does what the button would. The HUD dims the button in
    // combat, and the key does nothing then either.
    if key_pressed && o.answer_call.is_none() {
        o.answer_call = call_to_answer(
            &missions.waiting_calls(&game.world.quests),
            told.as_deref(),
            game.holocall,
            !in_combat && game.talk.is_none(),
        );
        // The button also ends the ring, which would go on without this.
        if o.answer_call.is_some() {
            crate::ui_sound::request("Stop_gui_interface_holoring");
        }
    }
    // The button pressed: the call's conversation plays, and while it does
    // the call isn't offered.
    if let Some(mission) = o.answer_call.take()
        && game.talk.is_none()
        && let Some(call) = missions
            .waiting_calls(&game.world.quests)
            .into_iter()
            .find(|c| c.mission == mission)
    {
        let who = callers
            .entry(call.npc.clone())
            .or_insert_with(|| caller(&call.npc, install.as_deref(), catalog.as_deref()))
            .clone();
        match &who.conversation {
            Some(spec) => {
                viewer_talk::open_npc_conversation_with(
                    &mut game,
                    &call.npc,
                    Some(spec),
                    install.as_deref().map(|i| &*i.0),
                    catalog.as_deref().map(|c| &*c.0),
                );
                if game.talk.is_some() {
                    game.holocall = Some(call.mission);
                    game.holocall_caller = Some(call.npc.clone());
                    info!("holocom: answered {} ({spec})", who.name);
                } else {
                    warn!("holocom: {spec} did not open");
                }
            }
            None => warn!("holocom: {} names no conversation", call.npc),
        }
    }
    let answering = game.holocall;
    let calls: Vec<_> = missions
        .waiting_calls(&game.world.quests)
        .into_iter()
        .filter(|c| Some(c.mission) != answering)
        .collect();
    let key: Vec<(usize, i64)> = calls.iter().map(|c| (c.mission, c.step)).collect();
    if told.as_ref() == Some(&key) {
        return;
    }
    // With no call ever waiting the window stays asleep: waking it
    // (`onChangedRemoteCommunicationEnabled` calls `awake`) loads
    // `bwaui_holocall`, whose button shows until the manager hides it.
    if key.is_empty() && told.is_none() {
        *told = Some(key);
        return;
    }
    let listed: Vec<(usize, String, f64)> = calls
        .iter()
        .map(|c| {
            let who = callers
                .entry(c.npc.clone())
                .or_insert_with(|| caller(&c.npc, install.as_deref(), catalog.as_deref()));
            (c.mission, who.name.clone(), who.kind)
        })
        .collect();
    if !listed.is_empty() {
        info!(
            "holocom: {} call(s) waiting, from {}",
            listed.len(),
            listed
                .iter()
                .map(|c| c.1.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    o.thread.invoke("onChangedHolocomCall", call_args(&listed));
    o.thread
        .invoke("onChangedRemoteCommunicationEnabled", vec![]);
    *told = Some(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_s_name_from_their_record() {
        assert_eq!(
            plain_name(
                "npc.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.derrin_weller"
            ),
            "Derrin Weller"
        );
    }

    #[test]
    fn each_call_is_four_values() {
        let args = call_args(&[(7, "Derrin Weller".into(), CNVTYPE_CONVERSATION)]);
        assert_eq!(
            args,
            vec![
                Value::Number(7.0),
                Value::String("Derrin Weller".into()),
                Value::Number(2.0),
                Value::Number(2.0),
            ]
        );
        assert!(call_args(&[]).is_empty(), "no calls hides the button");
    }

    #[test]
    fn comlinks_light_the_comlink_button() {
        assert_eq!(
            conversation_kind(fmt_swtor::cnv::ConversationType::Comlink),
            CNVTYPE_COMLINK
        );
    }

    fn waiting(mission: usize, step: i64) -> swtor_world::quests::WaitingCall {
        swtor_world::quests::WaitingCall {
            mission,
            quest: mission as u64,
            step,
            key: 1,
            npc: "npc.test.caller".into(),
        }
    }

    #[test]
    fn the_key_answers_the_first_call_the_hud_offers() {
        let calls = [waiting(3, 1), waiting(7, 2)];
        let told = [(3, 1), (7, 2)];
        assert_eq!(call_to_answer(&calls, Some(&told), None, true), Some(3));
        assert_eq!(call_to_answer(&calls, Some(&told), Some(3), true), Some(7));
        // The HUD has not been told of the first one yet, or of any.
        assert_eq!(
            call_to_answer(&calls, Some(&told[1..]), None, true),
            Some(7)
        );
        assert_eq!(call_to_answer(&calls, None, None, true), None);
        // The mission has moved on since the HUD was told.
        assert_eq!(call_to_answer(&[], Some(&told), None, true), None);
    }

    #[test]
    fn the_key_answers_no_call_in_combat_or_a_conversation() {
        let calls = [waiting(3, 1)];
        assert_eq!(call_to_answer(&calls, Some(&[(3, 1)]), None, false), None);
    }

    #[test]
    fn an_old_press_is_dropped_before_the_hud_is_up() {
        use bevy::ecs::system::RunSystemOnce;
        let mut game = crate::new_game(false);
        game.answer_call = true;
        let mut app = App::new();
        app.insert_resource(game)
            .init_resource::<crate::QuestIndex>()
            .init_resource::<Time>();
        app.world_mut().run_system_once(sync).unwrap();
        assert!(!app.world().resource::<crate::Game>().answer_call);
    }
}
