//! Area streaming, exits, triggers, switching, elevators, population, grass,
//! staged uploads, loading screens, and Hydra area runtime for OpenHero.

#![allow(clippy::type_complexity)]

use bevy::camera::Projection;
use bevy::prelude::*;
use play::EntityId;
use swtor_world::occlusion::{Box3, Occluder, Occlusion, PropBudget, Sight, View};
use viewer::*;
use viewer_bodies::*;
use viewer_lighting::*;
use viewer_music::*;

pub use openhero_state::*;

pub mod config {
    pub use openhero_state::new_game;
}

pub mod area_exits;
pub mod area_prefetch;
pub mod area_stream;
pub mod area_switch;
pub mod area_triggers;
pub mod elevators;
pub mod grass;
pub mod hydra_runner;
pub mod loading_screen;
pub mod occluder_walls;
pub mod pop;
pub mod prop_pace;
pub mod uploads;

pub use area_prefetch::*;
pub use area_stream::*;
