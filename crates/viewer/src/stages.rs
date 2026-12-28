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
        // Animation operate on disjoint resources/components and can run in
        // parallel across Bevy's worker threads. Audio runs after both
        // Animation (so lip_sync never races animate_skinned_bodies) and Hud
        // (so talk::speak never races talk_pointer on Game::talk).
        //
        // Note: setting `OPENHERO_FPS_LOG` at startup registers `stage_mark_*`
        // timing barriers in `openhero/src/main.rs` with `.before()` / `.after()`
        // edges that serialize those stages to measure each stage's wall time.
        // Leave `OPENHERO_FPS_LOG` unset for normal parallel execution.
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
                Stage::Audio.after(Stage::Hud),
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

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::schedule::{NodeId, graph::Direction};
    use std::collections::{HashSet, VecDeque};

    fn world_sys() {}
    fn light_sys() {}
    fn hud_sys() {}
    fn anim_sys() {}
    fn audio_sys() {}

    fn collect_hierarchy(
        graph: &bevy::ecs::schedule::graph::DiGraph<NodeId>,
        start: NodeId,
        dir: Direction,
    ) -> Vec<NodeId> {
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        let mut out = Vec::new();
        seen.insert(start);
        queue.push_back(start);
        while let Some(node) = queue.pop_front() {
            out.push(node);
            for next in graph.neighbors_directed(node, dir) {
                if seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        out
    }

    fn has_dependency_path(
        schedule: &Schedule,
        from: NodeId,
        to: NodeId,
    ) -> bool {
        let dep = schedule.graph().dependency().graph();
        let hier = schedule.graph().hierarchy().graph();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        for anc in collect_hierarchy(hier, from, Direction::Incoming) {
            if visited.insert(anc) {
                queue.push_back(anc);
            }
        }
        while let Some(node) = queue.pop_front() {
            if node == to {
                return true;
            }
            for next in dep.neighbors_directed(node, Direction::Outgoing) {
                for desc in collect_hierarchy(hier, next, Direction::Outgoing) {
                    if desc == to {
                        return true;
                    }
                    for anc in collect_hierarchy(hier, desc, Direction::Incoming) {
                        if visited.insert(anc) {
                            queue.push_back(anc);
                        }
                    }
                }
            }
        }
        false
    }

    #[test]
    fn post_world_stages_have_no_forced_sequential_chain() {
        let mut app = App::new();
        app.add_plugins(StagesPlugin);
        app.add_systems(
            Update,
            (
                world_sys.in_set(Stage::World),
                light_sys.in_set(Stage::Lighting),
                hud_sys.in_set(Stage::Hud),
                anim_sys.in_set(Stage::Animation),
                audio_sys.in_set(Stage::Audio),
            ),
        );

        app.world_mut()
            .resource_scope(|world, mut schedules: Mut<Schedules>| {
                let schedule = schedules.get_mut(Update).expect("Update schedule exists");
                schedule
                    .initialize(world)
                    .expect("Update schedule initializes");

                let first_in = |stage: Stage| -> NodeId {
                    let key = *schedule
                        .graph()
                        .systems_in_set(stage.intern())
                        .expect("stage set exists")
                        .iter()
                        .next()
                        .expect("stage has one system");
                    NodeId::System(key)
                };

                let world_node = first_in(Stage::World);
                let light_node = first_in(Stage::Lighting);
                let hud_node = first_in(Stage::Hud);
                let anim_node = first_in(Stage::Animation);
                let audio_node = first_in(Stage::Audio);

                assert!(has_dependency_path(schedule, world_node, light_node));
                assert!(has_dependency_path(schedule, world_node, hud_node));
                assert!(has_dependency_path(schedule, world_node, anim_node));
                assert!(has_dependency_path(schedule, anim_node, audio_node));
                assert!(has_dependency_path(schedule, hud_node, audio_node));

                assert!(!has_dependency_path(schedule, light_node, hud_node));
                assert!(!has_dependency_path(schedule, hud_node, light_node));
                assert!(!has_dependency_path(schedule, light_node, anim_node));
                assert!(!has_dependency_path(schedule, anim_node, light_node));
                assert!(!has_dependency_path(schedule, hud_node, anim_node));
                assert!(!has_dependency_path(schedule, anim_node, hud_node));
            });
    }
}
