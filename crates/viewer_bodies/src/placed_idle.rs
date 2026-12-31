//! Plays the looping idle the game's data gives an NPC placed in an area: a
//! guard leaning on a wall, a technician at a console, a droid shut down.
//!
//! [`swtor_world::idles`] says which action the NPC loops. The body type's
//! action table turns that action into a clip, as it does for an ability's
//! action. The clip is laid on the body as a posture while the NPC is at
//! rest, and let go when it walks, fights, reacts or is made to act. A body
//! that has no such clip keeps the plain idle of its body type.
//!
//! The effect some packages name (a welding spark, a datapad) and their
//! weapon mode are not played.

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use viewer::*;

use crate::driven::{self, Driven};
use crate::{AnimationSet, Body, GestureClip, NpcLocomotion, SkinnedBody};

/// The action an area NPC loops at rest (`ambient.dg_shutdown_loop`).
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct PlacedIdle(pub String);

/// Marks a body that has played its idle, so that only the first one starts
/// without a fade.
#[derive(Component)]
pub struct PlacedIdleShown;

/// How many clips may be read at once.
const READS_AT_ONCE: usize = 4;

/// The body type's skeleton, its clip folder and the action.
type IdleKey = (String, String, String);

enum IdleClip {
    Reading(Task<GestureClip>),
    Read(GestureClip),
}

/// The idle clips read so far. A clip is read once for each body type.
#[derive(Resource, Default)]
pub struct IdleClips {
    clips: std::collections::HashMap<IdleKey, IdleClip>,
}

impl IdleClips {
    /// The clip, once it is read. The first ask starts reading it on a worker.
    fn get(
        &mut self,
        install: &std::sync::Arc<tor_vfs::Install>,
        set: &std::sync::Arc<AnimationSet>,
        action: &str,
    ) -> GestureClip {
        let key = (
            set.rig.clone(),
            set.folder.clone(),
            action.to_ascii_lowercase(),
        );
        match self.clips.get_mut(&key) {
            Some(IdleClip::Read(clip)) => clip.clone(),
            Some(IdleClip::Reading(task)) => {
                let clip = block_on(future::poll_once(task))?;
                self.clips.insert(key, IdleClip::Read(clip.clone()));
                clip
            }
            None => {
                let reading = self
                    .clips
                    .values()
                    .filter(|c| matches!(c, IdleClip::Reading(_)))
                    .count();
                if reading < READS_AT_ONCE {
                    let (install, set, action) = (install.clone(), set.clone(), action.to_string());
                    let task = AsyncComputeTaskPool::get()
                        .spawn(async move { read_idle(&install, &set, &action) });
                    self.clips.insert(key, IdleClip::Reading(task));
                }
                None
            }
        }
    }
}

/// The names an idle's action may have in the action table: as the package
/// writes it, then without its group (`ambient.`).
fn table_names(action: &str) -> Vec<&str> {
    let whole = action.trim();
    let mut names = vec![whole];
    if let Some((_, last)) = whole.rsplit_once('.')
        && !last.is_empty()
    {
        names.push(last);
    }
    names
}

/// Finds the action's clip through the body type's action table, or by its
/// name when the table has no such action, and reads it.
fn read_idle(install: &tor_vfs::Install, set: &AnimationSet, action: &str) -> GestureClip {
    if let (Some(table), Some(path)) = (set.actions.as_deref(), set.anim_path.as_deref()) {
        let mut inputs = driven::caster_inputs(swtor_world::clipset::Weapon::Unarmed, 0.0, 0);
        inputs.set("MoveSpeed", "0.0");
        for name in table_names(action) {
            let found = swtor_combat_data::actions::resolve_action(
                install,
                path,
                table,
                name,
                &inputs,
                &mut |_| 0,
            );
            if let Ok(found) = found
                && let Some(clip) = crate::decode_gesture_clip_off_thread(
                    install,
                    &set.folder,
                    &set.skeleton,
                    found.clip.trim_end_matches(".jba"),
                )
            {
                return Some(clip);
            }
        }
    }
    let clip = crate::decode_gesture_clip_off_thread(install, &set.folder, &set.skeleton, action);
    if clip.is_none() {
        info!("idle: {} has no clip for {action}", set.folder);
    }
    clip
}

/// Whether nothing in a fight asks for the unit's body.
fn unit_rests(unit: &sim::Unit, now: u64) -> bool {
    unit.alive()
        && unit.target.is_none()
        && unit.caster.activating.is_none()
        && unit.staggered_until <= now
        && unit
            .brain
            .as_ref()
            .is_none_or(|b| b.threat.is_empty() && b.suspect.is_none())
}

/// Puts each resting NPC in its idle and takes it out again. A posture that
/// a scene, a seat or a ride set is left alone.
pub fn play_placed_idles(
    mut commands: Commands,
    game: Res<Game>,
    walk: Option<Res<Walk>>,
    install: Option<Res<SharedInstall>>,
    mut clips: ResMut<IdleClips>,
    mut bodies: Query<(
        Entity,
        &PlacedIdle,
        &mut SkinnedBody,
        &Visibility,
        Option<&Body>,
        Option<&NpcLocomotion>,
        Option<&Driven>,
        Has<PlacedIdleShown>,
    )>,
) {
    let Some(install) = install else { return };
    for (entity, idle, mut body, visibility, sim, loco, driven, shown) in &mut bodies {
        let playing = body.cutscene_anim.posture.is_some();
        if playing && !body.cutscene_anim.placed_idle {
            continue;
        }
        let walks = loco.is_some_and(|l| l.moving)
            || sim.is_some_and(|b| {
                walk.as_deref()
                    .and_then(|w| w.foes.get(&b.0))
                    .is_some_and(|f| f.moving)
            });
        let rests = !walks
            && sim
                .and_then(|b| game.world.unit(b.0))
                .is_none_or(|u| unit_rests(u, game.world.now))
            && driven.is_none_or(|d| !d.is_acting());
        if !rests {
            if playing {
                body.cutscene_anim.clear_posture();
            }
            continue;
        }
        // A scene keeps the idles that are playing and starts none.
        if playing || game.talk.is_some() || matches!(visibility, Visibility::Hidden) {
            continue;
        }
        let set = body.set.clone();
        let Some((clip, bones)) = clips.get(&install.0, &set, &idle.0) else {
            continue;
        };
        // Neighbours with one idle do not move in step.
        let start = (entity.index_u32() % 8) as f32 * 0.125 * clip.length.max(0.0);
        body.cutscene_anim
            .set_placed_idle(clip, bones, !shown, start);
        if !shown {
            commands.entity(entity).try_insert(PlacedIdleShown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CutsceneAnim;
    use play::EntityId;

    fn clip() -> std::sync::Arc<fmt_swtor::jba::Jba> {
        std::sync::Arc::new(fmt_swtor::jba::Jba {
            length: 4.0,
            fps: 30.0,
            frames: 121,
            bones: vec![],
            root_motion: Default::default(),
        })
    }

    #[test]
    fn an_action_is_looked_up_with_and_without_its_group() {
        assert_eq!(
            table_names("ambient.dg_shutdown_loop"),
            ["ambient.dg_shutdown_loop", "dg_shutdown_loop"]
        );
        assert_eq!(table_names(" A_Test "), ["A_Test"]);
        assert_eq!(table_names("ambient."), ["ambient."]);
    }

    #[test]
    fn a_scene_takes_the_posture_over_from_an_idle() {
        let mut anim = CutsceneAnim::default();
        assert!(!anim.has_own_posture());
        anim.set_placed_idle(clip(), vec![], true, 1.5);
        let posture = anim.posture.as_ref().unwrap();
        assert_eq!((posture.time, posture.weight), (1.5, 1.0));
        assert!(anim.placed_idle && !anim.has_own_posture());
        anim.set_posture(clip(), vec![], false, &Default::default());
        assert!(!anim.placed_idle && anim.has_own_posture());
        anim.set_placed_idle(clip(), vec![], false, 0.0);
        assert_eq!(anim.posture.as_ref().unwrap().weight, 0.0);
        anim.clear_posture();
        assert!(!anim.placed_idle && anim.posture.is_none());
        anim.set_placed_idle(clip(), vec![], false, 0.0);
        anim.clear();
        assert!(!anim.placed_idle);
    }

    #[test]
    fn a_unit_with_a_target_or_threat_does_not_rest() {
        let mut unit = sim::Unit::new(EntityId(7), 100, [0; 3], true);
        unit.brain = Some(sim::ai::Brain::new([0; 3], vec![], 200));
        assert!(unit_rests(&unit, 0));
        unit.target = Some(EntityId(1));
        assert!(!unit_rests(&unit, 0));
        unit.target = None;
        unit.brain.as_mut().unwrap().threat = vec![(EntityId(1), 5)];
        assert!(!unit_rests(&unit, 0));
        unit.brain.as_mut().unwrap().threat.clear();
        unit.hp = 0;
        assert!(!unit_rests(&unit, 0));
    }
}
