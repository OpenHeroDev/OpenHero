//! The stages of a frame in the OpenHero program.
//!
//! Every crate puts its update systems into one of these stages, and
//! [`StagesPlugin`] runs the stages in this order each frame. A crate orders
//! its own systems inside its stage, so a new feature can add systems
//! without editing the program's schedule.
//!
//! `OPENHERO_AMBIGUITY=1` makes Bevy log every pair of systems that touch
//! the same data in the same frame with no order between them. That is how
//! to check that a new system was put in the right stage.

use bevy::ecs::schedule::{LogLevel, ScheduleBuildSettings};
use bevy::prelude::*;

/// The stages of one frame, in the order they run.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// The window: its size, the display mode, and Alt+Enter.
    Window,
    /// Building an area behind the loading screen.
    Loading,
    /// Reading the keyboard, the mouse and the gamepads, the area picker,
    /// the character creator, interacting and aiming.
    Input,
    /// Moving the conversation's actors and its camera.
    Cutscene,
    /// Copying the sim's world into the scene, and hiding what the camera
    /// cannot see.
    World,
    /// Easing the room lighting toward the room the camera is in.
    Lighting,
    /// The HUD and the mouse pointer.
    Hud,
    /// Posing the character bodies, their weapons and blaster bolts.
    Animation,
    /// Voice lines, lip sync and music.
    Audio,
}

/// Runs the stages in order in `Update`.
pub struct StagesPlugin;

impl Plugin for StagesPlugin {
    fn build(&self, app: &mut App) {
        // Window -> Loading -> Input -> Cutscene -> World must remain sequential
        // because each stage feeds the next. After World, Lighting, Hud, and
        // Animation -> Audio operate on disjoint resources/components and can
        // run in parallel across Bevy's worker threads (Audio stays after
        // Animation so lip_sync never races animate_skinned_bodies).
        app.configure_sets(
            Update,
            (
                Stage::Window,
                Stage::Loading,
                Stage::Input,
                Stage::Cutscene,
                Stage::World,
            )
                .chain(),
        )
        .configure_sets(
            Update,
            (
                Stage::Lighting.after(Stage::World),
                Stage::Hud.after(Stage::World),
                (Stage::Animation, Stage::Audio).chain().after(Stage::World),
            ),
        )
        // The input stage can ask the program to quit, and so can Bevy's
        // Ctrl+C handler. Both only send the exit message, so their order
        // does not matter.
        .configure_sets(
            Update,
            Stage::Input.ambiguous_with(bevy::app::TerminalCtrlCHandlerPlugin::exit_on_flag),
        );
        if std::env::var("OPENHERO_AMBIGUITY").is_ok_and(|v| v == "1") {
            app.edit_schedule(Update, |schedule| {
                schedule.set_build_settings(ScheduleBuildSettings {
                    ambiguity_detection: LogLevel::Warn,
                    ..default()
                });
            });
        }
    }
}
