//! What a scene plays, read before its moment comes.
//!
//! A scene names a clip, an effect or an effect script in the moment in which
//! it plays it. When the main thread reads the file then, the picture stands
//! still for 30 to 60 ms each time. So a copy of the scene's director plays the
//! rest of the node and every node that can follow, and threads in the
//! background read what these will play.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::tasks::futures_lite::future::poll_once;
use bevy::tasks::{Task, block_on};
use swtor_combat_data::fx::ResolvedFx;
use swtor_story::cutscene::{ActorTarget, CutsceneEvent, PLACEABLE_STATE, Posture, WEAPON_ROLE};
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::clipset::Weapon;
use viewer::state::Talk;
use viewer_bodies::{GestureCache, SkinnedBody};

use crate::DIALOGUE_IDLE;

/// How often an actor who has no body yet is looked for again.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// How many seconds of the scene an effect or a script waits for its file at
/// most. The main thread reads it after that.
const LONGEST_WAIT: f32 = 3.0;

/// A clip, and the joint that each of its bones moves.
type Clip = (Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>);

/// Where the files of a scene come from.
#[derive(Clone)]
pub(crate) struct GameData {
    pub install: Arc<tor_vfs::Install>,
    pub catalog: Option<Arc<PrototypeCatalog>>,
}

/// What decides which clip a body plays for an action.
#[derive(Clone)]
pub(crate) struct Rig {
    folder: String,
    skeleton: Arc<fmt_swtor::gr2::Model>,
    weapon: Weapon,
}

impl Rig {
    pub(crate) fn of(body: &SkinnedBody) -> Self {
        Self {
            folder: body.set.folder.clone(),
            skeleton: body.set.skeleton.clone(),
            weapon: body.weapon.unwrap_or(Weapon::Unarmed),
        }
    }

    /// The name of a clip in the [`GestureCache`].
    fn key(&self, action: &str) -> (String, String) {
        (self.folder.clone(), action.trim().to_ascii_lowercase())
    }
}

/// What a body plays for an action.
pub(crate) struct Played {
    /// The name of the clip, or the action itself when it has none.
    pub action: String,
    pub clip: Option<Clip>,
    /// What an action without a clip sets instead.
    pub controls: Vec<Control>,
}

/// A control parameter that an action sets. It eases the body into a pose.
pub(crate) struct Control {
    pub name: String,
    pub pose: String,
    pub clip: Clip,
    pub value: f32,
    pub speed: f32,
}

/// Finds what a body plays for `action`. `load` gives the clip that the body's
/// folder has under a name.
pub(crate) fn played_for(
    install: &tor_vfs::Install,
    folder: &str,
    weapon: Weapon,
    action: String,
    mut load: impl FnMut(&str) -> Option<Clip>,
) -> Played {
    // A weapon-type role plays the clip of the weapon the actor carries.
    let action = match action.strip_prefix(WEAPON_ROLE) {
        Some(role) => swtor_story::cutscene::weapon_role_clip(role, weapon).unwrap_or_default(),
        None => action,
    };
    // A placeable's state change plays the resting clip its folder holds for
    // the state.
    let (action, clip) = match action.strip_prefix(PLACEABLE_STATE) {
        Some(state) => swtor_story::cutscene::placeable_state_clips(state)
            .into_iter()
            .find_map(|name| load(&name).map(|clip| (name, Some(clip))))
            .unwrap_or((action, None)),
        None => {
            let clip = load(&action);
            (action, clip)
        }
    };
    // An action that names no clip may set the body's control parameters
    // instead: the dropship's `RampDown` eases its `ad_ramp` pose in.
    let mut controls = vec![];
    if clip.is_none()
        && let Some(path) = swtor_world::clips::body_folder(install, folder)
    {
        let stem = action.rsplit('.').next().unwrap_or(&action);
        for (name, value, speed) in swtor_world::clips::action_controls(install, &path, stem) {
            let pose = format!("ad_{}", name.to_ascii_lowercase());
            if let Some(clip) = load(&pose) {
                controls.push(Control {
                    name,
                    pose,
                    clip,
                    value,
                    speed,
                });
            }
        }
    }
    Played {
        action,
        clip,
        controls,
    }
}

/// The clip that holds a posture. "Normal" is the dialogue idle, the pose that
/// the gestures start and end in. A body without one stands normally.
pub(crate) fn posture_clip(posture: Posture) -> String {
    match posture {
        Posture::Normal => DIALOGUE_IDLE.to_string(),
        Posture::Clip(name) => name,
    }
}

/// What an effect script (`epp.…`) starts.
pub(crate) struct Script {
    /// Its effects, and whether each of them is a sound dummy.
    pub effects: Vec<(Arc<ResolvedFx>, bool)>,
    pub shakes: Vec<fmt_swtor::gom::epp::CameraShake>,
}

/// Reads an effect of a scene. A sound dummy (`Cinematics/audio_dummies/…`) has
/// no effect graph, so it is an effect that holds only its sound node, with the
/// dummy's distances, delays and stop event.
fn read_effect(
    install: &tor_vfs::Install,
    fx: &str,
    params: &[(String, String)],
) -> Option<Arc<ResolvedFx>> {
    let effect = if swtor_world::sfx::is_sound_dummy(fx) {
        swtor_combat_data::fx::resolve_sound_dummy(install, fx, false, params)
    } else {
        swtor_combat_data::fx::resolve_with_params(install, fx, false, params)
    };
    effect.map(Arc::new)
}

fn read_script(data: &GameData, script: &str) -> Option<Arc<Script>> {
    let catalog = data.catalog.as_ref()?;
    let fields = catalog.fields_by_name(&data.install, script).ok()?;
    let script = fmt_swtor::gom::epp::read(&fields.fields);
    let effects = script.effects.iter().filter_map(|play| {
        let effect = read_effect(&data.install, &play.fx, &play.params)?;
        Some((effect, swtor_world::sfx::is_sound_dummy(&play.fx)))
    });
    Some(Arc::new(Script {
        effects: effects.collect(),
        shakes: script.camera_shakes,
    }))
}

/// A file that a thread reads, or what was in it.
enum File<T> {
    Reading,
    Read(Option<Arc<T>>),
}

/// What a thread has read.
enum Done {
    Clips(Vec<((String, String), Option<Clip>)>),
    Effect(String, Option<Arc<ResolvedFx>>),
    Script(String, Option<Arc<Script>>),
}

/// The files of the open scene.
#[derive(Default)]
pub(crate) struct SceneFiles {
    /// The node that was looked at last.
    node: Option<i64>,
    /// The actions of actors who have no body yet.
    bodiless: Vec<(ActorTarget, String)>,
    looked: Option<Instant>,
    /// The clips that were asked for.
    clips: HashSet<(String, String)>,
    effects: HashMap<String, File<ResolvedFx>>,
    scripts: HashMap<String, File<Script>>,
    tasks: Vec<Task<Done>>,
}

impl SceneFiles {
    /// Whether something is still being read.
    pub(crate) fn reading(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// Takes in what the threads have read.
    pub(crate) fn take_in(&mut self, gestures: &mut GestureCache) {
        let mut done = vec![];
        self.tasks
            .retain_mut(|task| match block_on(poll_once(task)) {
                Some(read) => {
                    done.push(read);
                    false
                }
                None => true,
            });
        for read in done {
            match read {
                Done::Clips(clips) => {
                    for (key, clip) in clips {
                        gestures.clips.entry(key).or_insert(clip);
                    }
                }
                Done::Effect(name, effect) => {
                    self.effects.insert(name, File::Read(effect));
                }
                Done::Script(name, script) => {
                    self.scripts.insert(name, File::Read(script));
                }
            }
        }
    }

    /// Has the files read that the rest of the scene's node and the nodes after
    /// it will need, in this order. `rig` gives the body that plays an actor of
    /// the scene.
    pub(crate) fn look_ahead(
        &mut self,
        talk: &Talk,
        data: &GameData,
        gestures: &GestureCache,
        mut rig: impl FnMut(&ActorTarget) -> Option<Rig>,
    ) {
        let Some((director, node)) = talk
            .director
            .as_ref()
            .zip(talk.walk.at)
            .filter(|(director, node)| director.has_entered(*node))
        else {
            return;
        };
        let new = self.node != Some(node);
        let again =
            !self.bodiless.is_empty() && self.looked.is_none_or(|at| at.elapsed() >= LOOK_AGAIN);
        if !new && !again {
            return;
        }
        self.looked = Some(Instant::now());
        let mut known: Vec<(ActorTarget, Option<Rig>)> = vec![];
        let mut rig = |actor: &ActorTarget| {
            if let Some((_, rig)) = known.iter().find(|(target, _)| target == actor) {
                return rig.clone();
            }
            let rig = rig(actor);
            known.push((actor.clone(), rig.clone()));
            rig
        };
        let bodiless = std::mem::take(&mut self.bodiless);
        if !new {
            for (target, action) in bodiless {
                self.read_clip(data, gestures, rig(&target), target, action);
            }
            return;
        }
        self.node = Some(node);
        let next = talk.walk.next_stops(&talk.class, talk.female);
        let conversation = &talk.walk.conversation;
        for event in director.events_ahead(conversation, &next, &talk.class, talk.female) {
            match event {
                CutsceneEvent::PlayGesture { target, action, .. } => {
                    self.read_clip(data, gestures, rig(&target), target, action);
                }
                CutsceneEvent::SetPosture {
                    target, posture, ..
                } => {
                    let action = posture_clip(posture);
                    self.read_clip(data, gestures, rig(&target), target, action);
                }
                event => {
                    self.has_read(&event, data);
                }
            }
        }
    }

    /// Has the clip read that the actor plays for `action`, unless somebody
    /// asked for it before.
    fn read_clip(
        &mut self,
        data: &GameData,
        gestures: &GestureCache,
        rig: Option<Rig>,
        target: ActorTarget,
        action: String,
    ) {
        let Some(rig) = rig else {
            self.bodiless.push((target, action));
            return;
        };
        for action in [DIALOGUE_IDLE.to_string(), action] {
            let key = rig.key(&action);
            if gestures.clips.contains_key(&key) || !self.clips.insert(key) {
                continue;
            }
            let (install, rig) = (data.install.clone(), rig.clone());
            self.read(move || {
                let mut clips = vec![];
                played_for(&install, &rig.folder, rig.weapon, action, |name| {
                    let clip = viewer_bodies::decode_gesture_clip_off_thread(
                        &install,
                        &rig.folder,
                        &rig.skeleton,
                        name,
                    );
                    clips.push((rig.key(name), clip.clone()));
                    clip
                });
                Done::Clips(clips)
            });
        }
    }

    /// Whether the effect or the script that `event` starts is read. If nobody
    /// asked for it before, a thread begins to read it. Every other event needs
    /// no file.
    fn has_read(&mut self, event: &CutsceneEvent, data: &GameData) -> bool {
        match event {
            CutsceneEvent::Effect {
                fx, stop: false, ..
            } => {
                let name = fx.to_ascii_lowercase();
                if let Some(file) = self.effects.get(&name) {
                    return matches!(file, File::Read(_));
                }
                self.effects.insert(name.clone(), File::Reading);
                let (install, fx) = (data.install.clone(), fx.clone());
                self.read(move || {
                    let effect = read_effect(&install, &fx, &[]);
                    viewer_bodies::fx::load_ahead(effect.clone());
                    Done::Effect(name, effect)
                });
                false
            }
            CutsceneEvent::Appearance { script, .. } => {
                if let Some(file) = self.scripts.get(script) {
                    return matches!(file, File::Read(_));
                }
                self.scripts.insert(script.clone(), File::Reading);
                let (data, name) = (data.clone(), script.clone());
                self.read(move || {
                    let script = read_script(&data, &name);
                    let effects = script.iter().flat_map(|script| &script.effects);
                    viewer_bodies::fx::load_ahead(effects.map(|(effect, _)| effect.clone()));
                    Done::Script(name, script)
                });
                false
            }
            _ => true,
        }
    }

    /// Whether `event`, which came `late` seconds ago, has to wait for the file
    /// of the effect or the script that it starts.
    pub(crate) fn must_wait(&mut self, event: &CutsceneEvent, late: f32, data: &GameData) -> bool {
        !self.has_read(event, data) && late < LONGEST_WAIT
    }

    /// An effect that the scene starts.
    pub(crate) fn effect(&self, install: &tor_vfs::Install, fx: &str) -> Option<Arc<ResolvedFx>> {
        match self.effects.get(&fx.to_ascii_lowercase()) {
            Some(File::Read(effect)) => effect.clone(),
            _ => read_effect(install, fx, &[]),
        }
    }

    /// An effect script that the scene runs.
    pub(crate) fn script(&self, data: &GameData, script: &str) -> Option<Arc<Script>> {
        match self.scripts.get(script) {
            Some(File::Read(script)) => script.clone(),
            _ => read_script(data, script),
        }
    }

    fn read(&mut self, work: impl FnOnce() -> Done + Send + 'static) {
        self.tasks
            .push(viewer::loaders::pool().spawn(async move { work() }));
    }
}

/// Whether `event` stops an effect whose start is among those that wait.
pub(crate) fn stops_one_of(event: &CutsceneEvent, waiting: &[(CutsceneEvent, f32)]) -> bool {
    let CutsceneEvent::Effect {
        target,
        fx,
        stop: true,
    } = event
    else {
        return false;
    };
    waiting.iter().any(|(start, _)| match start {
        CutsceneEvent::Effect {
            target: on,
            fx: started,
            stop: false,
        } => on == target && started.eq_ignore_ascii_case(fx),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use fmt_swtor::cnv::{ACTOR_PLAYER, Conversation, Keyframe, Node, Timeline, TimelineAction};
    use viewer::Game;
    use viewer::state::{AreaMaterials, CutsceneState};

    use super::*;
    use crate::tests::{open_scene, play, scene_world};

    /// Somebody who has no part, so the NPC that the player talks to plays them.
    const ACTOR_NPC: i64 = 7;

    /// A node whose timeline does `actions`, each a time, an actor, what it
    /// does and with what.
    fn node(id: i64, next: &[i64], actions: &[(f32, i64, &str, &str)]) -> Node {
        let keyframe = |&(time, actor, kind, arg): &(f32, i64, &str, &str)| Keyframe {
            time,
            actions: vec![TimelineAction {
                kind: kind.into(),
                arg: arg.into(),
                actor,
                params: String::new(),
                flag: None,
            }],
        };
        Node {
            id,
            next: next.to_vec(),
            line: Some(("str.cnv.test".into(), id as u64)),
            timelines: vec![Timeline {
                keyframes: actions.iter().map(keyframe).collect(),
                ..default()
            }],
            ..default()
        }
    }

    /// A conversation that stands at the first of `nodes`.
    fn talk_of(nodes: Vec<Node>) -> Talk {
        let first = nodes[0].id;
        let conversation = Conversation {
            root: vec![first],
            nodes,
            ..default()
        };
        Talk {
            walk: viewer::talk::Walk::new(conversation, first),
            ..open_scene()
        }
    }

    /// An install that holds `files` and nothing else.
    fn install_with(name: &str, files: &[(&str, &str)]) -> Arc<tor_vfs::Install> {
        let dir = std::env::temp_dir().join(format!("openhero-{name}-{}", std::process::id()));
        let over = dir.join("addon");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        for (path, text) in files {
            let path = over.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let install = tor_vfs::Install::open(&dir).unwrap();
        install.set_override_dir(Some(over));
        Arc::new(install)
    }

    fn no_files(name: &str) -> GameData {
        GameData {
            install: install_with(name, &[]),
            catalog: None,
        }
    }

    fn a_clip() -> Clip {
        let clip = fmt_swtor::jba::Jba {
            length: 1.0,
            fps: 1.0,
            frames: 1,
            bones: vec![],
            root_motion: default(),
        };
        (Arc::new(clip), vec![])
    }

    fn rig(folder: &str) -> Rig {
        Rig {
            folder: folder.into(),
            skeleton: Arc::new(fmt_swtor::gr2::Model {
                kind: fmt_swtor::gr2::Kind::Skeleton,
                bounds: default(),
                meshes: vec![],
                materials: vec![],
                skeleton: vec![],
                attachments: vec![],
            }),
            weapon: Weapon::Unarmed,
        }
    }

    /// Waits for the threads, and answers the clips that they looked for.
    fn looked_for(files: &mut SceneFiles, gestures: &mut GestureCache) -> Vec<(String, String)> {
        for _ in 0..1000 {
            files.take_in(gestures);
            if !files.reading() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!files.reading());
        let mut clips: Vec<_> = gestures.clips.keys().cloned().collect();
        clips.sort();
        clips
    }

    fn named(folder: &str, clips: &[&str]) -> Vec<(String, String)> {
        let named = clips.iter().map(|clip| (folder.into(), clip.to_string()));
        named.collect()
    }

    #[test]
    fn the_clips_of_this_node_and_of_every_next_one_are_read_ahead() {
        let mut talk = talk_of(vec![
            node(
                1,
                &[2, 3],
                &[
                    (0.0, ACTOR_PLAYER, "Play Animation", "already.over"),
                    (2.0, ACTOR_PLAYER, "Set Posture", "Sits"),
                    (3.0, ACTOR_NPC, "Play Animation", "waves"),
                ],
            ),
            node(2, &[], &[(0.0, ACTOR_PLAYER, "Queue Animation", "gets_up")]),
            node(3, &[], &[(4.0, ACTOR_PLAYER, "Play Animation", "falls")]),
        ]);
        let data = no_files("scene-clips");
        let (mut files, mut gestures) = (SceneFiles::default(), GestureCache::default());
        let nobody = |_: &ActorTarget| None;
        files.look_ahead(&talk, &data, &gestures, nobody);
        assert!(files.node.is_none(), "the scene has not begun");

        let first = talk.walk.node().cloned().unwrap();
        let director = talk.director.as_mut().unwrap();
        director.enter_node(&talk.walk.conversation, &first, &talk.class, talk.female);
        // The player has a body already.
        let player = |actor: &ActorTarget| (*actor == ActorTarget::Player).then(|| rig("player"));
        files.look_ahead(&talk, &data, &gestures, player);
        let of_player = named("player", &["dl_idle", "falls", "gets_up", "sits"]);
        assert_eq!(looked_for(&mut files, &mut gestures), of_player);

        // The other actor gets theirs later.
        let both = |actor: &ActorTarget| {
            let player = *actor == ActorTarget::Player;
            Some(rig(if player { "player" } else { "other" }))
        };
        files.look_ahead(&talk, &data, &gestures, both);
        assert!(!files.reading(), "they were looked for a moment ago");
        std::thread::sleep(LOOK_AGAIN);
        files.look_ahead(&talk, &data, &gestures, both);
        let all = [named("other", &["dl_idle", "waves"]), of_player].concat();
        assert_eq!(looked_for(&mut files, &mut gestures), all);

        // Nothing is read twice.
        std::thread::sleep(LOOK_AGAIN);
        files.look_ahead(&talk, &data, &gestures, both);
        files.node = None;
        files.look_ahead(&talk, &data, &gestures, both);
        assert!(!files.reading());
    }

    #[test]
    fn an_action_finds_its_clip_or_the_pose_that_it_sets() {
        let install = install_with(
            "scene-poses",
            &[(
                "resources/anim/vehicle/am_openherotest.xml",
                "<action name=\"RampDown\"><cp name=\"Ramp\" value=\"1\" speed=\"0.4\"/></action>",
            )],
        );
        let folder = "/resources/anim/vehicle/openherotest";
        swtor_world::clips::set_body_folder("openherotest", folder);
        let find = |action: String, has: &[&str]| {
            let mut asked = vec![];
            let played = played_for(&install, "openherotest", Weapon::Rifle, action, |name| {
                asked.push(name.to_string());
                has.contains(&name).then(a_clip)
            });
            (played, asked)
        };

        let (played, asked) = find("wave".into(), &["wave"]);
        assert_eq!(
            (played.action.as_str(), asked),
            ("wave", vec!["wave".into()])
        );
        assert!(played.clip.is_some() && played.controls.is_empty());

        // The weapon in hand chooses the clip.
        let role = format!("{WEAPON_ROLE}Kill (Ready)");
        let clip = swtor_story::cutscene::weapon_role_clip("Kill (Ready)", Weapon::Rifle).unwrap();
        let (played, asked) = find(role, &[&clip]);
        assert_eq!((played.action, asked), (clip.clone(), vec![clip]));

        // A placeable plays the first clip that it has for the state.
        let state = format!("{PLACEABLE_STATE}Idle_Landed");
        let clips = swtor_story::cutscene::placeable_state_clips("Idle_Landed");
        let (played, asked) = find(state.clone(), &[&clips[1]]);
        assert_eq!((&played.action, &asked[..]), (&clips[1], &clips[..2]));
        let (played, _) = find(state.clone(), &[]);
        assert!(played.action == state && played.clip.is_none());

        let (played, asked) = find("vehicle.RampDown".into(), &["ad_ramp"]);
        assert_eq!(asked, ["vehicle.RampDown", "ad_ramp"]);
        assert!(played.clip.is_none());
        let [ramp] = &played.controls[..] else {
            panic!("{} controls", played.controls.len());
        };
        assert_eq!((&*ramp.name, ramp.value, ramp.speed), ("Ramp", 1.0, 0.4));
    }

    const SMOKE: (&str, &str) = (
        "resources/art/fx/fxspec/smoke.fxspec",
        "<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxLightList'><e><f name='_fxName'>glow</f></e></f>
        </node></marshalData></nodeWClasses>",
    );

    fn starts(fx: &str) -> CutsceneEvent {
        CutsceneEvent::Effect {
            target: ActorTarget::Player,
            fx: fx.into(),
            stop: false,
        }
    }

    #[test]
    fn an_effect_waits_for_its_file_but_not_forever() {
        let data = GameData {
            install: install_with("scene-effect", &[SMOKE]),
            catalog: None,
        };
        let mut files = SceneFiles::default();
        assert!(files.must_wait(&starts("Smoke"), 0.0, &data));
        assert!(!files.must_wait(&starts("Smoke"), LONGEST_WAIT, &data));
        let stops = |target: ActorTarget, fx: &str| CutsceneEvent::Effect {
            target,
            fx: fx.into(),
            stop: true,
        };
        let stop = stops(ActorTarget::Player, "smoke");
        assert!(!files.must_wait(&stop, 0.0, &data), "a stop needs no file");
        looked_for(&mut files, &mut GestureCache::default());
        assert!(!files.must_wait(&starts("SMOKE"), 0.0, &data));
        // It comes from memory, so the file is not read again.
        let empty = no_files("scene-effect-again").install;
        let smoke = files.effect(&empty, "smoke").expect("it was read");
        assert_eq!(smoke.lights.len(), 1);
        assert!(files.effect(&empty, "fire").is_none());

        // A stop stays behind the start that it belongs to.
        let waiting = [(starts("Smoke"), 0.0)];
        assert!(stops_one_of(&stop, &waiting));
        assert!(!stops_one_of(&stop, &[(stop.clone(), 0.0)]));
        assert!(!stops_one_of(
            &stops(ActorTarget::PrimaryNpc, "smoke"),
            &waiting
        ));
        assert!(!stops_one_of(&stops(ActorTarget::Player, "fire"), &waiting));
        assert!(!stops_one_of(&starts("smoke"), &waiting));
    }

    /// Nothing of the scene plays before the loading screen goes, but its files
    /// are read by then.
    #[test]
    fn the_effects_of_a_scene_are_read_while_it_stands_still() {
        let mut talk = talk_of(vec![node(
            1,
            &[],
            &[
                (0.0, ACTOR_PLAYER, "Play VFX", "smoke"),
                (9.0, ACTOR_PLAYER, "Play SFX", "Play_end"),
            ],
        )]);
        talk.held = true;
        let mut world = scene_world(talk);
        world.insert_resource(AreaMaterials {
            install: install_with("scene-held", &[SMOKE]),
            library: default(),
            reported: 0,
            enabled: false,
            draw_distance: 0.0,
            prop_budget: 0,
            decode_budget: 0,
            counts: default(),
            cost: default(),
            last_report: Instant::now(),
            decoding: default(),
            decoded: default(),
        });
        let mut schedule = Schedule::default();
        schedule.add_systems(crate::film);
        play(&mut world, &mut schedule, 1);
        assert!(world.resource::<CutsceneState>().reading);
        for _ in 0..1000 {
            play(&mut world, &mut schedule, 1);
            if !world.resource::<CutsceneState>().reading {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let scene = world.resource::<CutsceneState>();
        assert!(!scene.reading && scene.effects.is_empty());
        assert_eq!(scene.waiting.len(), 1);

        let mut game = world.resource_mut::<Game>();
        game.talk.as_mut().unwrap().held = false;
        play(&mut world, &mut schedule, 1);
        let scene = world.resource::<CutsceneState>();
        assert_eq!((scene.effects.len(), scene.waiting.len()), (1, 0));
    }
}
