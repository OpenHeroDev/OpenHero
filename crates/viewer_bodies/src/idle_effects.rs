//! Plays the effect that goes with an NPC's placed idle: a welder's sparks, a
//! datapad's screen, a vehicle's running lights.
//!
//! Some idle packages name an appearance script (`epp.…`). It starts with the
//! idle that [`crate::placed_idle`] plays, and hears the notes of the idle's
//! clip, so a step can wait for the moment the hammer falls. Its effects stop
//! when the NPC walks, fights, is hidden or taken by a scene, is gone, or is
//! far from the camera. They start over with the next idle.
//!
//! A script can do more than start effects and sounds. Its animations are left
//! out, because the idle is the animation. Its projectiles, camera shakes,
//! voice and weapon commands, and the steps it keeps for its end are left out
//! too. A value the script rolls keeps its most likely choice.
//!
//! [`play_standing_looks`] runs the scripts of the looks an NPC always wears
//! in the same way, such as the light of a hologram that stands in the world.
//! Those go on while the NPC walks and fights.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::ecs::entity::Entities;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use fmt_swtor::gom::epp::{Script, Who};
use play::EntityId;
use swtor_combat_data::appearance_script::{Context, Output, Run};
use swtor_combat_data::fx::{AttachTarget, ResolvedFx};
use swtor_world::catalog::PrototypeSource;
use viewer::*;

use crate::driven::NOTE_BEGIN;
use crate::fx::{FxId, actor_fx_id, push_body_notes, spawn_shared_actor_fx, stop_world_fx};
use crate::{Body, SkinnedBody};

/// The effects start within this many metres of the camera, and stop beyond
/// [`STOP_BEYOND`]. OpenHero's own distances.
const START_WITHIN: f32 = 60.0;
const STOP_BEYOND: f32 = 70.0;

/// How many scripts may be read at once.
const READS_AT_ONCE: usize = 4;

/// A clip's animation notes, as the note and its time in seconds, in order.
pub type ClipNotes = Arc<Vec<(u32, f32)>>;

/// An NPC that is in its idle this frame and has an effect for it.
#[derive(Debug, Clone)]
pub struct Resting {
    /// The clip's notes and the time it has reached, when a clip plays.
    pub clip: Option<(ClipNotes, f32)>,
    /// Whether its effect may start now. During a conversation only the
    /// effects that already play go on.
    pub may_start: bool,
}

/// The NPCs in their idle this frame. [`crate::placed_idle`] fills it.
#[derive(Resource, Default)]
pub struct RestingNpcs(pub HashMap<Entity, Resting>);

/// The script of an idle's effect, with what it starts resolved once.
#[derive(Debug, Default)]
struct IdleScript {
    script: Script,
    /// One for each of the script's effects. `None` for one that is not
    /// played.
    effects: Vec<Option<Arc<ResolvedFx>>>,
}

enum Read {
    Reading(Task<Option<Arc<IdleScript>>>),
    Done(Option<Arc<IdleScript>>),
}

/// The scripts read so far, by lower-case name, and the ones that play.
#[derive(Resource, Default)]
pub struct IdleEffects {
    scripts: HashMap<String, Read>,
    live: HashMap<Entity, LiveIdle>,
}

/// One NPC's running script.
struct LiveIdle {
    /// The id its effects find the NPC by.
    who: EntityId,
    script: Arc<IdleScript>,
    run: Run,
    /// The clip time up to which the notes are out.
    told: Option<f32>,
    /// The effects it started: the place in the script, and the instance.
    playing: Vec<(usize, Entity)>,
}

/// Reads a script and resolves its effects on the NPC itself.
fn read_script(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    name: &str,
) -> Option<IdleScript> {
    let record = catalog.fields_by_name(install, name).ok()?;
    let script = fmt_swtor::gom::epp::read(&record.fields);
    let side = |who: Who| match who {
        Who::Caster => AttachTarget::Caster,
        Who::Target => AttachTarget::Target,
    };
    let effects: Vec<_> = script
        .effects
        .iter()
        .map(|cmd| {
            if cmd.is_projectile() {
                return None;
            }
            let mut fx = if swtor_world::sfx::is_sound_dummy(&cmd.fx) {
                swtor_combat_data::fx::resolve_sound_dummy(install, &cmd.fx, false, &cmd.params)
            } else {
                swtor_combat_data::fx::resolve_with_params(install, &cmd.fx, false, &cmd.params)
            }?;
            fx.is_looping = cmd.is_looping;
            fx.appearance_script = name.to_string();
            fx.apply_bone_overrides(cmd.caster_bone.as_deref(), cmd.target_bone.as_deref());
            fx.caster_override = cmd.fx_caster.map(side);
            fx.target_override = cmd.fx_target.map(side);
            Some(Arc::new(fx))
        })
        .collect();
    effects
        .iter()
        .any(Option::is_some)
        .then_some(IdleScript { script, effects })
}

impl IdleEffects {
    /// The script, once it is read. The first ask starts reading it on a
    /// worker.
    fn script(
        &mut self,
        install: &Arc<tor_vfs::Install>,
        catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
        name: &str,
    ) -> Option<Arc<IdleScript>> {
        let key = name.trim().to_ascii_lowercase();
        match self.scripts.get_mut(&key) {
            Some(Read::Done(script)) => script.clone(),
            Some(Read::Reading(task)) => {
                let script = block_on(future::poll_once(task))?;
                self.scripts.insert(key, Read::Done(script.clone()));
                script
            }
            None => {
                let reading = self
                    .scripts
                    .values()
                    .filter(|r| matches!(r, Read::Reading(_)))
                    .count();
                if reading < READS_AT_ONCE {
                    let (install, catalog) = (install.clone(), catalog.clone());
                    let name = name.trim().to_string();
                    let task = AsyncComputeTaskPool::get().spawn(async move {
                        let script = read_script(&install, &catalog, &name);
                        if script.is_none() {
                            info!("idle: {name} has no effect that can be played");
                        }
                        script.map(Arc::new)
                    });
                    self.scripts.insert(key, Read::Reading(task));
                }
                None
            }
        }
    }
}

impl LiveIdle {
    fn new(who: EntityId, script: Arc<IdleScript>) -> Self {
        let run = Run::new(&script.script);
        LiveIdle {
            who,
            script,
            run,
            told: None,
            playing: Vec::new(),
        }
    }

    /// Runs the steps that are due. The first call runs the script's start.
    /// `random` is a number from 0 to 1 for the script's chance checks.
    fn step(&mut self, commands: &mut Commands, clip: Option<&(ClipNotes, f32)>, random: f32) {
        let ctx = Context {
            random,
            ..Default::default()
        };
        let script = self.script.clone();
        if self.told.is_none() {
            let out = self.run.start(&script.script, &ctx);
            self.apply(commands, &script, out);
            let out = self.run.caster_note(&script.script, &ctx, NOTE_BEGIN);
            self.apply(commands, &script, out);
        }
        let now = clip.map_or(0.0, |(_, at)| *at);
        if let (Some((notes, _)), Some(told)) = (clip, self.told) {
            let notes = crate::driven::events_between(notes, told, now, true);
            // The effects themselves hear the notes too.
            push_body_notes(self.who, &notes);
            for note in notes {
                let out = self.run.caster_note(&script.script, &ctx, note);
                self.apply(commands, &script, out);
            }
        }
        self.told = Some(now);
    }

    fn apply(&mut self, commands: &mut Commands, script: &IdleScript, out: Vec<Output>) {
        for o in out {
            match o {
                Output::Effect(i) => {
                    let Some(Some(fx)) = script.effects.get(i) else {
                        continue;
                    };
                    // A step that runs again at each turn of the clip takes
                    // over from its last effect, which may have no end.
                    self.stop_where(commands, |at| at == i);
                    // The NPC has no target but itself, where the script says.
                    let own = script.script.effects[i].fx_target == Some(Who::Caster);
                    let target = own.then_some(self.who);
                    let effect = spawn_shared_actor_fx(commands, fx.clone(), self.who, target);
                    self.playing.push((i, effect));
                }
                Output::Stop(handle) => self.stop_where(commands, |at| {
                    script.script.effects[at]
                        .handle
                        .as_ref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(&handle))
                }),
                Output::Action(_) | Output::Shake(_) | Output::Weapon(_) | Output::Voice(_) => {}
            }
        }
    }

    fn stop_where(&mut self, commands: &mut Commands, which: impl Fn(usize) -> bool) {
        self.playing.retain(|&(at, effect)| {
            let stop = which(at);
            if stop {
                stop_world_fx(commands, effect);
            }
            !stop
        });
    }
}

/// The NPC's script (`epp.…`), beside its [`crate::placed_idle::PlacedIdle`].
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct IdleEffect(pub String);

/// Starts the effect of each NPC in its idle, keeps it in step with the clip,
/// and stops it when the idle is over.
#[allow(clippy::too_many_arguments)]
pub fn play_idle_effects(
    mut commands: Commands,
    entities: &Entities,
    resting: Res<RestingNpcs>,
    mut effects: ResMut<IdleEffects>,
    install: Option<Res<SharedInstall>>,
    catalog: Option<Res<SharedCatalog>>,
    cameras: Query<(&Camera, &GlobalTransform, Has<MainCamera>)>,
    npcs: Query<(&IdleEffect, &GlobalTransform, Option<&Body>, Option<&FxId>)>,
) {
    if resting.0.is_empty() && effects.live.is_empty() {
        return;
    }
    let camera = cameras
        .iter()
        .filter(|(camera, _, _)| camera.is_active)
        .max_by_key(|(_, _, main)| *main)
        .map(|(_, at, _)| at.translation());
    let within = |at: &GlobalTransform, metres: f32| {
        camera.is_none_or(|c| c.distance_squared(at.translation()) <= metres * metres)
    };
    effects.live.retain(|npc, live| {
        let stays = resting.0.contains_key(npc)
            && npcs.get(*npc).is_ok_and(|(_, at, body, id)| {
                // An NPC that joins or leaves the fight gets another id.
                let who = body.map(|b| b.0).or(id.map(|id| id.0));
                who == Some(live.who) && within(at, STOP_BEYOND)
            });
        if !stays {
            live.stop_where(&mut commands, |_| true);
        }
        stays
    });
    for (&npc, rest) in &resting.0 {
        // A chance check of one NPC does not follow its neighbour's.
        let random = (npc.index_u32() as f32 * 0.618_034).fract();
        if !effects.live.contains_key(&npc) {
            let Ok((effect, at, body, id)) = npcs.get(npc) else {
                continue;
            };
            let (Some(install), Some(catalog)) = (&install, &catalog) else {
                continue;
            };
            if !rest.may_start || !within(at, START_WITHIN) {
                continue;
            }
            let Some(script) = effects.script(&install.0, &catalog.0, &effect.0) else {
                continue;
            };
            let who = match (body, id) {
                (None, Some(id)) => id.0,
                _ => actor_fx_id(&mut commands, npc, body),
            };
            effects.live.insert(npc, LiveIdle::new(who, script));
        }
        if let Some(live) = effects.live.get_mut(&npc) {
            live.playing
                .retain(|(_, effect)| entities.contains(*effect));
            live.step(&mut commands, rest.clip.as_ref(), random);
        }
    }
}

/// An NPC whose record may give it a look that it always wears
/// ([`swtor_combat_data::loadout::standing_looks`]). It is taken off again
/// when the record gives none.
#[derive(Component, Debug, Clone)]
pub struct StandingLook(pub swtor_world::spawners::Spawner);

/// The NPCs near the camera whose looks are being read, are known or play.
#[derive(Default)]
pub struct StandingLooks {
    reading: HashMap<Entity, Task<Vec<String>>>,
    scripts: HashMap<Entity, Vec<String>>,
    live: HashMap<Entity, Vec<(String, LiveIdle)>>,
}

/// The scripts of the looks the NPC at `spawner` always wears. It is the same
/// NPC its idle is chosen for.
fn read_standing_looks(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    spawner: &swtor_world::spawners::Spawner,
) -> Vec<String> {
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let mut looks = swtor_world::catalog::spawned_records_from(&source, spawner)
        .ok()
        .and_then(|records| records.into_iter().next())
        .map(|(_, npc)| swtor_combat_data::loadout::standing_looks(&source, &npc))
        .unwrap_or_default();
    let script = swtor_world::catalog::spawner_script_from(&source, spawner)
        .and_then(|id| source.fields_and_name_by_id(id).ok())
        .map(|(name, fields)| swtor_story::hydra::read(&name, &fields.fields));
    for ability in script.iter().flat_map(spawn_abilities) {
        for look in swtor_combat_data::loadout::lasting_looks(&source, ability) {
            if !looks.contains(&look) {
                looks.push(look);
            }
        }
    }
    looks
}

/// The abilities a spawner's script has its NPC use on itself as soon as it
/// appears, without a condition. Some NPCs become a hologram or a ghost this
/// way.
fn spawn_abilities(script: &swtor_story::hydra::Script) -> Vec<&str> {
    let on_self = |action: &swtor_story::hydra::Action| {
        action.subject.is_none()
            && action.subject_key.is_none_or(|key| {
                matches!(
                    swtor_story::hydra::builtin_actor_name(key),
                    Some("OBJECT SELF" | "SELF")
                )
            })
    };
    let mut out = vec![];
    let Some(event) = script.event_named("On Spawn") else {
        return out;
    };
    let groups = event
        .groups
        .iter()
        .take(if event.fire_all_passing_blocks {
            usize::MAX
        } else {
            1
        })
        .filter(|group| group.conditions.is_empty());
    for block in groups.flat_map(|group| &group.action_blocks) {
        if block.action_time > 0.0 {
            continue;
        }
        let mut at_self = true;
        for action in block.actions.iter().filter(|action| !action.ignored) {
            match action.name.as_str() {
                "Set Target" => at_self = matches!(action.arg.as_str(), "OBJECT SELF" | "SELF"),
                "Use Ability" if at_self && on_self(action) => out.push(action.arg.as_str()),
                _ => {}
            }
        }
    }
    out
}

/// Starts the looks each NPC always wears when it is seen near the camera,
/// and stops them when it is dead, hidden, gone or far away.
#[allow(clippy::too_many_arguments)]
pub fn play_standing_looks(
    mut commands: Commands,
    entities: &Entities,
    mut effects: ResMut<IdleEffects>,
    mut looks: Local<StandingLooks>,
    game: Option<Res<Game>>,
    install: Option<Res<SharedInstall>>,
    catalog: Option<Res<SharedCatalog>>,
    cameras: Query<(&Camera, &GlobalTransform, Has<MainCamera>)>,
    npcs: Query<(
        Entity,
        &StandingLook,
        &GlobalTransform,
        Option<&InheritedVisibility>,
        Option<&Body>,
        Option<&FxId>,
        // Its light is painted on the pieces of its body.
        Has<SkinnedBody>,
        // A scene draws its holograms and ghosts in its own way.
        Has<viewer::hologram::HologramActor>,
        Has<viewer::force_ghost::ForceGhostActor>,
    )>,
) {
    let looks = &mut *looks;
    let camera = cameras
        .iter()
        .filter(|(camera, _, _)| camera.is_active)
        .max_by_key(|(_, _, main)| *main)
        .map(|(_, at, _)| at.translation());
    let within = |at: &GlobalTransform, metres: f32| {
        camera.is_none_or(|c| c.distance_squared(at.translation()) <= metres * metres)
    };
    let shown = |seen: Option<&InheritedVisibility>| seen.is_none_or(|seen| seen.get());
    // A passive ability ends with its owner.
    let lives = |body: Option<&Body>| {
        let unit = body.and_then(|b| game.as_ref()?.world.unit(b.0));
        unit.is_none_or(|unit| unit.alive())
    };
    looks.reading.retain(|npc, _| npcs.contains(*npc));
    looks.scripts.retain(|npc, _| npcs.contains(*npc));
    looks.live.retain(|npc, live| {
        let who = npcs
            .get(*npc)
            .ok()
            .filter(|(_, _, at, seen, body, _, dressed, hologram, ghost)| {
                shown(*seen)
                    && lives(*body)
                    && within(at, STOP_BEYOND)
                    && *dressed
                    && !hologram
                    && !ghost
            })
            .and_then(|(_, _, _, _, body, id, ..)| body.map(|b| b.0).or(id.map(|id| id.0)));
        live.retain_mut(|(_, look)| {
            look.playing
                .retain(|(_, effect)| entities.contains(*effect));
            // An NPC that joins or leaves the fight gets another id.
            let stays = who == Some(look.who);
            if !stays {
                look.stop_where(&mut commands, |_| true);
            }
            stays
        });
        !live.is_empty()
    });
    let (Some(install), Some(catalog)) = (&install, &catalog) else {
        return;
    };
    for (npc, look, at, seen, body, id, dressed, hologram, ghost) in &npcs {
        if !dressed || hologram || ghost {
            continue;
        }
        if !shown(seen) || !lives(body) || !within(at, START_WITHIN) {
            continue;
        }
        if !looks.scripts.contains_key(&npc) {
            if let Some(task) = looks.reading.get_mut(&npc) {
                let Some(names) = block_on(future::poll_once(task)) else {
                    continue;
                };
                looks.reading.remove(&npc);
                if names.is_empty() {
                    commands.entity(npc).try_remove::<StandingLook>();
                }
                looks.scripts.insert(npc, names);
            } else if looks.reading.len() < READS_AT_ONCE {
                let (install, catalog) = (install.0.clone(), catalog.0.clone());
                let spawner = look.0.clone();
                let task = AsyncComputeTaskPool::get()
                    .spawn(async move { read_standing_looks(&install, &catalog, &spawner) });
                looks.reading.insert(npc, task);
                continue;
            } else {
                continue;
            }
        }
        for name in looks.scripts.get(&npc).into_iter().flatten() {
            let live = looks.live.get(&npc);
            if live.is_some_and(|live| live.iter().any(|(playing, _)| playing == name)) {
                continue;
            }
            let Some(script) = effects.script(&install.0, &catalog.0, name) else {
                continue;
            };
            // A second look finds the id the first one was given.
            let who = match (live.and_then(|live| live.first()), body, id) {
                (Some((_, first)), _, _) => first.who,
                (None, None, Some(id)) => id.0,
                _ => actor_fx_id(&mut commands, npc, body),
            };
            let mut started = LiveIdle::new(who, script);
            let random = (npc.index_u32() as f32 * 0.618_034).fract();
            started.step(&mut commands, None, random);
            looks
                .live
                .entry(npc)
                .or_default()
                .push((name.clone(), started));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{FxStopNow, PendingFxSpawn};
    use fmt_swtor::gom::epp::PlayFx;

    const HAMMER: u32 = 77;

    fn effect(step: usize, handle: Option<&str>) -> PlayFx {
        PlayFx {
            fx: format!("fx{step}"),
            params: Vec::new(),
            implicit_bindings: Vec::new(),
            handle: handle.map(str::to_string),
            is_looping: false,
            fx_priority: 2,
            fx_channel: 1,
            step,
            trigger: None,
            fx_caster: None,
            fx_target: None,
            fx_caster_role: None,
            fx_target_role: None,
            caster_bone: None,
            target_bone: None,
            caster_bone_var: None,
            target_bone_var: None,
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: None,
            projectile_arc: None,
            projectile_near_distance: None,
            projectile_trajectory: Default::default(),
            projectile_name: None,
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
            projectile_server_time: false,
        }
    }

    /// A glow from the start, and sparks each time the hammer falls.
    fn welder() -> Arc<IdleScript> {
        let named = |name: &str| {
            Some(Arc::new(ResolvedFx {
                name: name.to_string(),
                ..Default::default()
            }))
        };
        Arc::new(IdleScript {
            script: Script {
                effects: vec![effect(1, None), effect(2, None)],
                steps: 2,
                triggers_oneshot: vec![(HAMMER, vec![2])],
                repeatable_steps: vec![2],
                ..Default::default()
            },
            effects: vec![named("glow"), named("sparks")],
        })
    }

    fn app() -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<RestingNpcs>()
            .init_resource::<IdleEffects>()
            .add_systems(Update, play_idle_effects);
        let npc = app
            .world_mut()
            .spawn((IdleEffect("epp.test".into()), GlobalTransform::default()))
            .id();
        (app, npc)
    }

    /// Starts the script as if it had been read from the game.
    fn start(app: &mut App, npc: Entity) {
        let who = EntityId(900);
        app.world_mut().entity_mut(npc).insert(FxId(who));
        app.world_mut()
            .resource_mut::<IdleEffects>()
            .live
            .insert(npc, LiveIdle::new(who, welder()));
    }

    fn rest(app: &mut App, npc: Entity, at: f32) {
        let clip = Some((Arc::new(vec![(HAMMER, 1.0)]), at));
        app.world_mut().resource_mut::<RestingNpcs>().0.insert(
            npc,
            Resting {
                clip,
                may_start: true,
            },
        );
        app.update();
    }

    /// The effects that play, by name, without the ones told to stop.
    fn playing(app: &mut App) -> Vec<String> {
        let mut names: Vec<String> = app
            .world_mut()
            .query_filtered::<&PendingFxSpawn, Without<FxStopNow>>()
            .iter(app.world())
            .map(|p| {
                assert_eq!(p.caster, EntityId(900));
                p.spec.name.clone()
            })
            .collect();
        names.sort();
        names
    }

    fn started(app: &mut App) -> usize {
        app.world_mut()
            .query::<&PendingFxSpawn>()
            .iter(app.world())
            .count()
    }

    #[test]
    fn an_idles_effects_follow_its_clip_and_stop_with_it() {
        let (mut app, npc) = app();
        start(&mut app, npc);
        rest(&mut app, npc, 0.5);
        assert_eq!(playing(&mut app), ["glow"]);
        rest(&mut app, npc, 1.2);
        assert_eq!(playing(&mut app), ["glow", "sparks"]);
        rest(&mut app, npc, 1.9);
        assert_eq!(started(&mut app), 2, "one fall, one burst of sparks");
        // The clip turns over, and the hammer falls again.
        rest(&mut app, npc, 0.1);
        rest(&mut app, npc, 1.1);
        assert_eq!(started(&mut app), 3);
        assert_eq!(playing(&mut app), ["glow", "sparks"]);
        // The NPC walks off.
        app.world_mut().resource_mut::<RestingNpcs>().0.clear();
        app.update();
        assert!(playing(&mut app).is_empty());
        assert!(app.world().resource::<IdleEffects>().live.is_empty());
    }

    #[test]
    fn the_effects_stop_with_an_npc_that_is_gone() {
        let (mut app, npc) = app();
        start(&mut app, npc);
        rest(&mut app, npc, 0.5);
        assert_eq!(playing(&mut app), ["glow"]);
        app.world_mut().despawn(npc);
        app.update();
        assert!(playing(&mut app).is_empty());
    }

    #[test]
    fn the_effects_stop_far_from_the_camera_and_with_a_new_id() {
        let (mut app, npc) = app();
        start(&mut app, npc);
        let camera = app
            .world_mut()
            .spawn((
                Camera::default(),
                GlobalTransform::from_translation(Vec3::X * 65.0),
            ))
            .id();
        rest(&mut app, npc, 0.5);
        assert_eq!(playing(&mut app), ["glow"]);
        app.world_mut()
            .entity_mut(camera)
            .insert(GlobalTransform::from_translation(Vec3::X * 71.0));
        rest(&mut app, npc, 0.6);
        assert!(playing(&mut app).is_empty());

        app.world_mut().despawn(camera);
        start(&mut app, npc);
        rest(&mut app, npc, 0.7);
        assert_eq!(playing(&mut app), ["glow"]);
        app.world_mut().entity_mut(npc).insert(Body(EntityId(5)));
        rest(&mut app, npc, 0.8);
        assert!(playing(&mut app).is_empty());
    }

    #[test]
    fn a_stop_command_ends_the_effects_of_its_handle() {
        use fmt_swtor::gom::epp::StopFx;
        let mut script = Arc::try_unwrap(welder()).unwrap();
        script.script.effects[0].handle = Some("Glow".into());
        script.script.stop_effects = vec![StopFx {
            handle: "glow".into(),
            step: 2,
            trigger: None,
        }];
        let (mut app, npc) = app();
        start(&mut app, npc);
        app.world_mut()
            .resource_mut::<IdleEffects>()
            .live
            .insert(npc, LiveIdle::new(EntityId(900), Arc::new(script)));
        rest(&mut app, npc, 0.5);
        rest(&mut app, npc, 1.2);
        assert_eq!(playing(&mut app), ["sparks"]);
    }

    #[test]
    fn a_script_gives_a_look_only_to_its_own_npc_and_without_a_condition() {
        use swtor_story::hydra::{Action, ActionBlock, Condition, Event, Group, Script};
        let act = |name: &str, arg: &str| Action {
            name: name.into(),
            arg: arg.into(),
            ..default()
        };
        let group = |who: &str, ability: &str, at: f32| Group {
            action_blocks: vec![ActionBlock {
                action_time: at,
                actions: vec![act("Set Target", who), act("Use Ability", ability)],
            }],
            ..default()
        };
        let script = |event: &str, groups: Vec<Group>, all: bool| Script {
            events: vec![Event {
                name: event.into(),
                groups,
                fire_all_passing_blocks: all,
                ..default()
            }],
            ..default()
        };
        let own = || group("OBJECT SELF", "abl.holo", 0.0);
        let one = script("On Spawn", vec![own()], false);
        assert_eq!(spawn_abilities(&one), ["abl.holo"]);
        let asks = Group {
            conditions: vec![Condition::default()],
            ..own()
        };
        for groups in [
            vec![group("INSTIGATOR", "abl.holo", 0.0)],
            vec![group("OBJECT SELF", "abl.holo", 5.0)],
            vec![asks],
        ] {
            assert!(spawn_abilities(&script("On Spawn", groups, false)).is_empty());
        }
        assert!(spawn_abilities(&script("On Death", vec![own()], false)).is_empty());
        let two = vec![own(), group("SELF", "abl.ghost", 0.0)];
        assert_eq!(
            spawn_abilities(&script("On Spawn", two.clone(), false)),
            ["abl.holo"]
        );
        let all = script("On Spawn", two, true);
        assert_eq!(spawn_abilities(&all), ["abl.holo", "abl.ghost"]);
    }

    /// Some holograms and ghosts of the world, each with its light. It reads
    /// the game's own records, so it does nothing on a machine without the
    /// game.
    #[test]
    fn a_hologram_that_stands_in_the_world_wears_its_light() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping the holograms' looks: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let holo = "epp.world_design.generic.npc_fx.holo_npc";
        for (npc, own) in [
            (
                "npc.location.coruscant.class.jedi_knight.race_to_the_ruins.lord_praven_holo",
                vec![holo],
            ),
            // It has a look of its own besides.
            (
                "npc.exp.seasons.02.ep_06.extras.vaylin_holostatue",
                vec!["epp.exp.seasons.02.ep_06.utility.vaylin_holostatue", holo],
            ),
        ] {
            let record = catalog.fields_by_name(&install, npc).expect("the record");
            let looks = swtor_combat_data::loadout::standing_looks(&source, &record);
            assert_eq!(looks, own, "{npc}");
            let script = read_script(&install, &catalog, holo).expect("its effect");
            let light = script.effects[0].as_ref().expect("the light");
            assert!(light.is_looping);
            assert!(!light.projectors.is_empty());
        }
        assert_eq!(
            swtor_combat_data::loadout::lasting_looks(
                &source,
                "abl.world_design.cinematic.appear_as_holo"
            ),
            ["epp.world_design.cinematic.appear_as_holo"]
        );
        // Another effect of this ability calls for its looks one at a time.
        let called = "abl.operation.logic.rotating_event.holo_passive";
        let none = swtor_combat_data::loadout::lasting_looks(&source, called);
        assert!(none.is_empty(), "{none:?}");
        for look in [
            "epp.world_design.generic.npc_fx.force_ghost",
            "epp.world_design.generic.npc_fx.voss_ghost",
            "epp.world_design.generic.npc_fx.shock_collar",
            "epp.world_design.utility.idle.epp_instrument_guitar_holo",
        ] {
            assert!(read_script(&install, &catalog, look).is_some(), "{look}");
        }
    }

    /// Reads the game's own scripts, so it does nothing on a machine without
    /// the game.
    #[test]
    fn the_games_idle_effects_can_be_read() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping the live idle effects: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let table = swtor_world::idles::IdleTable::read(&source);
        let mut names: Vec<&str> = table.effects().collect();
        names.sort();
        names.dedup();
        let read = names
            .iter()
            .filter(|name| read_script(&install, &catalog, name).is_some())
            .count();
        println!("{read} of {} idle effects can be played", names.len());
        assert!(read > 0);
    }
}
