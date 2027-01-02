//! Combat input, armory, loot, loot tables, target ring, and conversation cast
//! staging for OpenHero.

#![allow(clippy::type_complexity)]

use bevy::camera::Projection;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::input::{ButtonState, keyboard::KeyboardInput};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::{Action, Device, Frame, Modifiers, PadAxis, Source};
use play::camera::Mode;
use play::queue::Press;
use play::rotation::ability;
use play::targeting::{self, Candidate};
use play::{AbilityId, Aim, EntityId, Intent};
use sim::{Defence, Event, Refusal, World};
use viewer::options::{Nav, Outcome};
use viewer::tune::Tunable;
use viewer::*;
use viewer_area::area_stream;
use viewer_area::area_stream::*;
use viewer_bodies::driven;
use viewer_bodies::swing_ways;
use viewer_bodies::*;
use viewer_hud as hud;
use viewer_talk::*;

pub use openhero_state::*;

pub mod config {
    pub use openhero_state::new_game;
}

pub(crate) enum State {
    Normal,
    Staggered,
    WindingUp,
    ForceCast,
    Blocking,
}

pub(crate) fn state(w: &World, u: &sim::Unit) -> State {
    if u.staggered(w.now) {
        return State::Staggered;
    }
    if u.blocking {
        return State::Blocking;
    }
    let casting = u
        .caster
        .activating
        .and_then(|a| w.abilities.get(a.ability as usize));
    match casting {
        Some(d) if d.defence == Defence::Staggers => State::WindingUp,
        Some(d) if d.interruptible => State::ForceCast,
        _ => State::Normal,
    }
}

pub mod armory;
pub mod cast;
pub mod combat_input;
pub mod exhaustion;
pub mod loot;
pub mod loot_tables;
pub mod own_eyes;
pub mod script_requests;
pub mod spawn_ledger;
pub mod staged_show;
pub mod tactical;
pub mod target_ring;
pub mod unseen;

#[cfg(test)]
mod character_scripts_tests;

use armory::*;
use combat_input::*;

/// Dispatches an [`ActionSoundCue`] to the UI sound queue and optional 3D
/// combat sound queue at `pos`.
pub fn play_action_cue(
    cue: openhero_state::ActionSoundCue,
    pos: Vec3,
    combat_sounds: &mut viewer_bodies::driven::CombatSoundQueue,
) {
    let (ui_ev, spatial_ev) = openhero_state::action_cue_events(cue);
    if let Some(ev) = ui_ev {
        viewer::ui_sound::request(ev);
    }
    if let Some((ev, gain)) = spatial_ev {
        combat_sounds
            .0
            .push(viewer_bodies::driven::CombatSoundEvent::one_shot(
                ev, pos, gain,
            ));
    }
}
