//! Makes the next pictures of a scene ready before the camera takes them.
//!
//! A scene cuts from one place to another, and the props there would first show
//! without their textures. What a scene will do is known ahead of time. So the
//! places of its next shots are named to [`ViewsAhead`]. The place of the
//! player's own camera is named as well, because the camera goes back there when
//! the scene ends or is left.

use bevy::prelude::*;
use swtor_world::cutscene::{CameraShot, ShotAhead};
use viewer::tune::Tunable;
use viewer_area::area_stream::view_ahead::{ViewAhead, ViewsAhead};

use crate::{Game, Walk};

/// How many shots of a scene are kept ready.
const SHOTS: usize = 4;

/// How many while the scene waits for the loading screen to go. The screen stays
/// as long as textures are on their way, so these are only the next ones.
const SHOTS_BEHIND_SCREEN: usize = 2;

/// How many of the player's replies are looked into.
const REPLIES: usize = 3;

/// No shot is loaded ahead while less memory than this is free, in KiB.
const FREE_MEMORY_KB: u64 = 1_000_000;

/// The scene that plays, if there is one.
#[derive(Resource, Default)]
pub(crate) struct SceneAhead(Option<Scene>);

#[derive(Default)]
struct Scene {
    /// The conversation, and its node that the shots below belong to.
    conversation: String,
    node: Option<i64>,
    /// What the node has yet to show, and what each of the next ones will.
    here: Vec<ShotAhead>,
    next: Vec<Vec<ShotAhead>>,
    /// What the player's own camera will see after the scene.
    home: Option<ViewAhead>,
    /// What the camera saw in the frame before.
    seen: Option<ViewAhead>,
    /// How often the camera jumped to another picture, and how many of these
    /// pictures were ready.
    jumps: usize,
    ready: usize,
}

/// What the camera will see in `shot`.
fn picture(shot: &CameraShot) -> ViewAhead {
    ViewAhead {
        camera: Transform::from_translation(Vec3::from(shot.eye))
            .with_rotation(viewer::model::bevy_turn(shot.rotation)),
        fov: Some(vertical_fov(shot.fov_degrees)),
        room: None,
    }
}

/// The field of view that the camera gets for `degrees`. A shot that names none
/// has 0 and keeps the game's own.
fn vertical_fov(degrees: f32) -> f32 {
    let named = degrees > 1.0;
    let degrees = if named { degrees } else { play::camera::FOV_Y };
    degrees.to_radians()
}

/// What the player's own camera sees while no scene has it.
fn home(game: &Game, walk: &Walk) -> Option<ViewAhead> {
    let feet = walk.feet(&game.world)?;
    let (eye, look, _) = viewer::camera_view(&game.rig, feet, &walk.collision);
    let degrees = if crate::combat_input::action_camera(game) {
        viewer::tune::ActionMode::current().base_fov_degrees
    } else {
        0.0
    };
    Some(ViewAhead {
        camera: Transform::from_translation(eye).looking_at(look, Vec3::Y),
        fov: Some(vertical_fov(degrees)),
        room: None,
    })
}

/// Whether both show about the same, so that what is ready for one is ready for
/// the other.
fn alike(a: &ViewAhead, b: &ViewAhead) -> bool {
    let fov = |view: &ViewAhead| view.fov.unwrap_or_default();
    a.camera.translation.distance(b.camera.translation) < 1.0
        && a.camera.rotation.angle_between(b.camera.rotation) < 0.1
        && (fov(a) - fov(b)).abs() < 0.1
}

impl Scene {
    /// The pictures to make ready at `time` of the node, the one that is needed
    /// first coming first: the next cut, what a skipped line or a reply leads
    /// to, the player's own view, and then whatever comes later. One that is
    /// `named` already stays as it is, since it may be ready.
    fn by_need(&self, time: f32, shots: usize, named: &[ViewAhead]) -> Vec<ViewAhead> {
        let mut here = self.here.iter().filter(|shot| shot.at > time);
        let first = here
            .next()
            .into_iter()
            .chain(self.next.iter().filter_map(|shots| shots.first()));
        let first: Vec<ViewAhead> = first.map(|ahead| picture(&ahead.shot)).collect();
        let later = here.chain(self.next.iter().flat_map(|shots| shots.iter().skip(1)));

        let mut wanted: Vec<ViewAhead> = vec![];
        let mut add = |view: ViewAhead, limit: usize| {
            let known = self.seen.iter().chain(&wanted).any(|v| alike(v, &view));
            if !known && wanted.len() < limit {
                let before = named.iter().find(|before| alike(before, &view));
                wanted.push(before.cloned().unwrap_or(view));
            }
        };
        for view in first {
            add(view, shots);
        }
        let limit = shots + usize::from(self.home.is_some());
        if let Some(home) = &self.home {
            add(home.clone(), limit);
        }
        for ahead in later {
            add(picture(&ahead.shot), limit);
        }
        wanted
    }
}

/// Names the next pictures of the scene that plays. It runs when the camera has
/// its place for this frame, and before the props around it are placed.
pub(crate) fn name_next_shots(
    game: Res<Game>,
    walk: Option<Res<Walk>>,
    mut views: ResMut<ViewsAhead>,
    mut scene: ResMut<SceneAhead>,
) {
    let Some(talk) = &game.talk else {
        if scene.0.is_none() {
            return;
        }
        if let Some(scene) = scene.0.take()
            && scene.jumps > 0
        {
            info!(
                "scene: {} of the {} pictures that the camera jumped to in {} were loaded before",
                scene.ready, scene.jumps, scene.conversation
            );
        }
        views.set([]);
        return;
    };
    let scene = scene.0.get_or_insert_default();
    let director = talk
        .director
        .as_ref()
        .filter(|director| talk.walk.at.is_some_and(|at| director.has_entered(at)));

    let now = director.and_then(|director| Some(picture(&director.shot?)));
    if let Some(now) = now {
        let jumped = scene.seen.as_ref().is_some_and(|seen| !alike(seen, &now));
        if jumped {
            scene.jumps += 1;
            let ready = |view: &ViewAhead| alike(view, &now) && views.ready(view);
            scene.ready += usize::from(views.named().any(ready));
        }
        scene.seen = Some(now);
    }

    let node = director.and(talk.walk.at);
    if scene.conversation != talk.name || scene.node != node {
        scene.conversation.clone_from(&talk.name);
        scene.node = node;
        scene.home = walk.as_deref().and_then(|walk| home(&game, walk));
        let roomy = || viewer_bodies::free_memory_kb().is_none_or(|free| free >= FREE_MEMORY_KB);
        (scene.here, scene.next) = match director {
            Some(director) if roomy() => {
                let mut next = talk.walk.next_stops(&talk.class, talk.female);
                next.truncate(REPLIES);
                let conversation = &talk.walk.conversation;
                director.shots_ahead(conversation, &next, &talk.class, talk.female)
            }
            _ => default(),
        };
    }

    let time = director.map_or(0.0, |director| director.node_time);
    let shots = if talk.held {
        SHOTS_BEHIND_SCREEN
    } else {
        SHOTS
    };
    let named: Vec<ViewAhead> = views.named().cloned().collect();
    let wanted = scene.by_need(time, shots, &named);
    if wanted != named {
        views.set(wanted);
    }
}

#[cfg(test)]
mod tests {
    use fmt_swtor::cnv::{Conversation, Keyframe, Node, Timeline, TimelineAction};
    use fmt_swtor::math::Quat as Turn;
    use fmt_swtor::stg::{Kind, Mark, Shape, Stage};
    use swtor_world::cutscene::{ActorPose, Director, WorldStage};

    use super::*;

    /// A stage with a camera at each of 100, 200, ... metres along X. Their
    /// names are these numbers.
    fn stage() -> WorldStage {
        let camera = |x: u16| Mark {
            name: x.to_string(),
            kind: Kind::Camera,
            place: Shape::Vector,
            // A stage counts in units of ten metres.
            position: [f32::from(x) / 10.0, 0.0, 0.0],
            angles: Some([0.0; 3]),
            angle_shape: Some(Shape::Vector),
            field_of_view: Some(30.0),
            depth_of_field: None,
            shot_type: None,
            frames: vec![],
            frames_refs: vec![],
            actor_scale: None,
            actor_action: None,
            numbers: vec![],
        };
        WorldStage {
            fqn: "stg.test".into(),
            origin: [0.0; 3],
            rotation: Turn::IDENTITY,
            stage: Stage {
                marks: (1..=9).map(|n| camera(100 * n)).collect(),
                auto_cameras: vec![],
                numbers: vec![],
            },
        }
    }

    /// A node that cuts to the camera at so many metres at these times.
    fn node(id: i64, next: &[i64], cuts: &[(f32, u16)]) -> Node {
        let cut = |&(time, x): &(f32, u16)| Keyframe {
            time,
            actions: vec![TimelineAction {
                kind: "Set Camera".into(),
                arg: format!("stg.test:{x}"),
                actor: 0,
                params: String::new(),
                flag: None,
            }],
        };
        Node {
            id,
            next: next.to_vec(),
            timelines: vec![Timeline {
                keyframes: cuts.iter().map(cut).collect(),
                ..default()
            }],
            ..default()
        }
    }

    fn talk(nodes: Vec<Node>) -> viewer::Talk {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let stages = [("stg.test".to_string(), stage())].into();
        let conversation = Conversation {
            nodes,
            root: vec![1],
            ..default()
        };
        viewer::Talk {
            walk: viewer::talk::Walk::new(conversation, 1),
            selected: 0,
            lit_at: None,
            name: "cnv.test.scene".into(),
            bank: None,
            voiced: None,
            voice: default(),
            unvoiced: 0.0,
            stop_voice: false,
            speakers: default(),
            speaker_fqns: default(),
            lines: default(),
            wheel_lines: default(),
            generic: default(),
            generic_bank: None,
            class: "jedi_knight".into(),
            female: false,
            director: Some(Director::new(stages, vec![], pose, pose, None)),
            film: None,
            shot: None,
            framed: None,
            npc: None,
            npc_position: None,
            faced: None,
            held: false,
        }
    }

    /// Plays the scene for `seconds`, as `film` does, and answers the places
    /// that are named then. The player's own camera is at about 0.
    fn play(world: &mut World, seconds: f32) -> Vec<i32> {
        let mut game = world.resource_mut::<Game>();
        if let Some(talk) = &mut game.talk {
            let node = talk.walk.node().cloned().unwrap();
            let director = talk.director.as_mut().unwrap();
            director.enter_node(&talk.walk.conversation, &node, "jedi_knight", false);
            director.advance(seconds);
        }
        let mut schedule = Schedule::default();
        schedule.add_systems(name_next_shots);
        schedule.run(world);
        let views = world.resource::<ViewsAhead>();
        let place = |view: &ViewAhead| (view.camera.translation.x / 100.0).round() as i32 * 100;
        views.named().map(place).collect()
    }

    fn world(nodes: Vec<Node>) -> World {
        let mut world = World::new();
        let mut game = crate::config::new_game(false);
        game.talk = Some(talk(nodes));
        world.insert_resource(game);
        world.init_resource::<Walk>();
        world.init_resource::<ViewsAhead>();
        world.init_resource::<SceneAhead>();
        world
    }

    #[test]
    fn a_scene_names_the_places_that_the_camera_needs_next() {
        let mut world = world(vec![
            node(1, &[2], &[(0.0, 100), (2.0, 200), (4.0, 300), (6.0, 100)]),
            node(2, &[], &[(0.0, 400), (1.0, 500)]),
        ]);
        // The next cut, what a skip leads to, the player, and what is later.
        assert_eq!(play(&mut world, 0.5), [200, 400, 0, 300, 500]);
        let lens = |view: &ViewAhead| view.fov.unwrap().to_degrees().round();
        let views = world.resource::<ViewsAhead>();
        let lenses: Vec<f32> = views.named().map(lens).collect();
        assert_eq!(lenses, [30.0, 30.0, play::camera::FOV_Y, 30.0, 30.0]);

        // The camera is at 200 now, so that place is done.
        assert_eq!(play(&mut world, 2.0), [300, 400, 0, 100, 500]);
        assert_eq!(play(&mut world, 2.0), [100, 400, 0, 500]);

        // The player skips the rest of the line.
        let mut game = world.resource_mut::<Game>();
        let talk = game.talk.as_mut().unwrap();
        talk.walk.pick_for("jedi_knight", false, 0);
        assert_eq!(play(&mut world, 0.0), [500, 0]);
        let scene = world.resource::<SceneAhead>().0.as_ref().unwrap();
        assert_eq!((scene.jumps, scene.ready), (3, 0));

        world.resource_mut::<Game>().talk = None;
        assert!(play(&mut world, 0.0).is_empty());
    }

    #[test]
    fn a_place_that_is_named_already_keeps_what_was_done_for_it() {
        let at = |x: f32| ViewAhead {
            camera: Transform::from_xyz(x, 0.0, 0.0),
            fov: Some(0.5),
            room: None,
        };
        let scene = Scene {
            home: Some(at(10.0)),
            ..default()
        };
        assert_eq!(scene.by_need(0.0, SHOTS, &[]), [at(10.0)]);
        // The player's camera is a little further on, which shows the same.
        assert_eq!(scene.by_need(0.0, SHOTS, &[at(10.4)]), [at(10.4)]);
        assert_eq!(scene.by_need(0.0, SHOTS, &[at(12.0)]), [at(10.0)]);
        // The camera sees it now.
        let there = Scene {
            seen: Some(at(10.4)),
            ..scene
        };
        assert!(there.by_need(0.0, SHOTS, &[]).is_empty());
    }

    #[test]
    fn the_loading_screen_only_waits_for_the_nearest_shots() {
        let mut world = world(vec![
            node(1, &[2], &[(0.0, 100), (2.0, 200), (4.0, 300)]),
            node(2, &[], &[(0.0, 400), (1.0, 500)]),
        ]);
        let mut game = world.resource_mut::<Game>();
        game.talk.as_mut().unwrap().held = true;
        assert_eq!(play(&mut world, 0.0), [200, 400, 0]);
        let mut game = world.resource_mut::<Game>();
        game.talk.as_mut().unwrap().held = false;
        assert_eq!(play(&mut world, 0.0), [200, 400, 0, 300, 500]);
    }

    #[test]
    fn what_others_name_stays_while_no_scene_plays() {
        let mut world = world(vec![node(1, &[], &[(0.0, 100)])]);
        world.resource_mut::<Game>().talk = None;
        let room = ViewAhead {
            camera: Transform::from_xyz(700.0, 0.0, 0.0),
            fov: None,
            room: Some("cs_room".into()),
        };
        world.resource_mut::<ViewsAhead>().set([room]);
        assert_eq!(play(&mut world, 0.0), [700]);
    }
}
