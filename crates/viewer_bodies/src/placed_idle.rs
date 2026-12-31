//! Plays the looping idle the game's data gives an NPC placed in an area: a
//! guard leaning on a wall, a technician at a console, a droid shut down.
//!
//! [`swtor_world::idles`] says which action the NPC loops. The body type's
//! action table turns that action into a clip, as it does for an ability's
//! action. The clip is laid on the body as a posture while the NPC is at
//! rest, and let go when it walks, fights, reacts or is made to act. A body
//! that has no such clip keeps the plain idle of its body type.
//!
//! [`crate::idle_effects`] plays the effect some packages name (a welding
//! spark, a datapad). Some packages also name the weapon the NPC holds, and
//! [`hold_idle_weapons`] keeps it in hand for as long as the clip plays.

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use swtor_world::clipset::{Stance, Weapon};
use swtor_world::idles::IdleWeaponKind;
use viewer::*;

use crate::driven::{self, Driven};
use crate::idle_effects::{ClipNotes, IdleEffect, Resting, RestingNpcs};
use crate::{AnimationSet, Body, GestureClip, NpcLocomotion, SkinnedBody};

/// The action an area NPC loops at rest (`ambient.dg_shutdown_loop`). It is
/// empty for an idle that is only an effect ([`IdleEffect`]).
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct PlacedIdle(pub String);

/// Marks a body that has played its idle, so that only the first one starts
/// without a fade.
#[derive(Component)]
pub struct PlacedIdleShown;

/// The weapon an NPC holds in its idle, beside its [`PlacedIdle`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleWeapon {
    kind: IdleWeaponKind,
    held: bool,
}

impl IdleWeapon {
    pub fn new(kind: IdleWeaponKind) -> Self {
        Self { kind, held: false }
    }

    /// Whether the idle keeps the weapon in hand now.
    pub fn held(&self) -> bool {
        self.held
    }

    /// The weapon the action table is asked for: the body's own of this kind.
    /// `weapon` is the one it fights with, and `gun` the gun it carries.
    fn table_weapon(&self, weapon: Option<Weapon>, gun: Option<Weapon>) -> Weapon {
        match self.kind {
            IdleWeaponKind::Melee => weapon.filter(|w| !driven::shoots(*w)),
            IdleWeaponKind::Ranged => gun,
        }
        .unwrap_or(Weapon::Unarmed)
    }
}

/// How many clips may be read at once.
const READS_AT_ONCE: usize = 4;

/// The body type's skeleton, its clip folder, the action and the weapon.
type IdleKey = (String, String, String, &'static str);

/// The clip an action gives a body type, when it has one, and the clip's
/// animation notes.
#[derive(Clone, Default)]
struct ReadIdle {
    clip: GestureClip,
    notes: ClipNotes,
}

enum IdleClip {
    Reading(Task<ReadIdle>),
    Read(ReadIdle),
}

/// The idle clips read so far. A clip is read once for each body type.
#[derive(Resource, Default)]
pub struct IdleClips {
    clips: std::collections::HashMap<IdleKey, IdleClip>,
}

fn idle_key(set: &AnimationSet, action: &str, weapon: Weapon) -> IdleKey {
    (
        set.rig.clone(),
        set.folder.clone(),
        action.to_ascii_lowercase(),
        weapon.table_value(),
    )
}

impl IdleClips {
    /// What reading the clip gave, once it is read. The first ask starts
    /// reading it on a worker.
    fn get(
        &mut self,
        install: &std::sync::Arc<tor_vfs::Install>,
        set: &std::sync::Arc<AnimationSet>,
        action: &str,
        weapon: Weapon,
    ) -> Option<ReadIdle> {
        if action.trim().is_empty() {
            return Some(ReadIdle::default());
        }
        let key = idle_key(set, action, weapon);
        match self.clips.get_mut(&key) {
            Some(IdleClip::Read(clip)) => Some(clip.clone()),
            Some(IdleClip::Reading(task)) => {
                let clip = block_on(future::poll_once(task))?;
                self.clips.insert(key, IdleClip::Read(clip.clone()));
                Some(clip)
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
                        .spawn(async move { read_idle(&install, &set, &action, weapon) });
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
/// name when the table has no such action, and reads it. An action the table
/// lacks for `weapon` is looked up as for bare hands.
fn read_idle(
    install: &tor_vfs::Install,
    set: &AnimationSet,
    action: &str,
    weapon: Weapon,
) -> ReadIdle {
    let read = |name: &str| {
        let (path, clip) =
            crate::decode_gesture_clip_at(install, &set.folder, &set.skeleton, name)?;
        let notes = driven::ClipFacts::with_library(install, &path, clip.0.length).events;
        Some(ReadIdle {
            clip: Some(clip),
            notes: std::sync::Arc::new(notes),
        })
    };
    if let (Some(table), Some(path)) = (set.actions.as_deref(), set.anim_path.as_deref()) {
        let hands = [weapon, Weapon::Unarmed];
        let hands = if weapon == Weapon::Unarmed {
            &hands[..1]
        } else {
            &hands[..]
        };
        for &held in hands {
            let mut inputs = driven::caster_inputs(held, 0.0, 0);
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
                    && let Some(idle) = read(found.clip.trim_end_matches(".jba"))
                {
                    return idle;
                }
            }
        }
    }
    read(action).unwrap_or_else(|| {
        info!("idle: {} has no clip for {action}", set.folder);
        ReadIdle::default()
    })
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
/// a scene, a seat or a ride set is left alone. The NPCs in their idle that
/// have an effect for it are listed in [`RestingNpcs`].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn play_placed_idles(
    mut commands: Commands,
    game: Res<Game>,
    walk: Option<Res<Walk>>,
    install: Option<Res<SharedInstall>>,
    mut clips: ResMut<IdleClips>,
    mut resting: ResMut<RestingNpcs>,
    mut bodies: Query<(
        Entity,
        &PlacedIdle,
        &mut SkinnedBody,
        &Visibility,
        Option<&Body>,
        Option<&NpcLocomotion>,
        Option<&Driven>,
        Has<PlacedIdleShown>,
        Has<IdleEffect>,
        Option<&IdleWeapon>,
    )>,
) {
    resting.0.clear();
    let Some(install) = install else { return };
    for (entity, idle, mut body, visibility, sim, loco, driven, shown, has_effect, weapon) in
        &mut bodies
    {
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
        if matches!(visibility, Visibility::Hidden) {
            continue;
        }
        // A scene keeps the idles that are playing and starts none.
        let may_start = game.talk.is_none();
        if !has_effect && (playing || !may_start) {
            continue;
        }
        let set = body.set.clone();
        let weapon = weapon.map_or(Weapon::Unarmed, |w| {
            w.table_weapon(body.weapon, body.ranged_weapon)
        });
        let Some(read) = clips.get(&install.0, &set, &idle.0, weapon) else {
            continue;
        };
        if !playing
            && may_start
            && let Some((clip, bones)) = read.clip.clone()
        {
            // Neighbours with one idle do not move in step.
            let start = (entity.index_u32() % 8) as f32 * 0.125 * clip.length.max(0.0);
            body.cutscene_anim
                .set_placed_idle(clip, bones, !shown, start);
            if !shown {
                commands.entity(entity).try_insert(PlacedIdleShown);
            }
        }
        if has_effect {
            let posture = body.cutscene_anim.posture.as_ref();
            resting.0.insert(
                entity,
                Resting {
                    clip: posture.map(|p| (read.notes, p.time)),
                    may_start,
                },
            );
        }
    }
}

/// Puts the weapon an idle names in the NPC's hand while the idle's clip
/// plays, and gives it back when the clip ends. It decides only whether the
/// weapon is held and which one is seen. [`crate::stow_weapons`] and
/// [`crate::holster_weapons`] move it, and light a saber.
///
/// An NPC without the clip, or without a weapon of that kind, keeps its weapon
/// put away: its plain standing pose has no hands for it.
///
/// An NPC that notices a foe keeps the weapon in hand until it takes its combat
/// stance. If that is the weapon it fights with, it does not draw it again.
pub fn hold_idle_weapons(
    game: Res<Game>,
    mut npcs: Query<(
        &mut IdleWeapon,
        &SkinnedBody,
        &Visibility,
        Option<&Body>,
        Option<&mut Driven>,
    )>,
    mut pieces: Query<&mut Visibility, Without<IdleWeapon>>,
) {
    for (mut idle, body, visibility, sim, driven) in &mut npcs {
        let (own, other) = match idle.kind {
            IdleWeaponKind::Melee => (&body.melee_pieces, &body.ranged_pieces),
            IdleWeaponKind::Ranged => (&body.ranged_pieces, &body.melee_pieces),
        };
        let was = idle.held;
        let engages = was
            && game.talk.is_none()
            && driven
                .as_ref()
                .is_some_and(|d| !matches!(d.driver.stance(), Stance::Combat(_)))
            && sim
                .and_then(|b| game.world.unit(b.0))
                .is_some_and(|u| u.alive() && !unit_rests(u, game.world.now));
        let holds = !own.is_empty() && (body.cutscene_anim.placed_idle || engages);
        if let Some(mut d) = driven {
            let fights_with_it =
                driven::shoots(d.driver.weapon) == (idle.kind == IdleWeaponKind::Ranged);
            d.driver.set_weapon_out(holds && fights_with_it);
        }
        if holds != was {
            idle.held = holds;
        }
        // A scene that drew the weapon has chosen which one shows, and one
        // that hid the NPC has hidden both.
        if !(holds || was)
            || other.is_empty()
            || body.weapon_drawn
            || matches!(visibility, Visibility::Hidden)
        {
            continue;
        }
        // A body with both shows its melee weapon, unless the idle is one with
        // the gun. The end of a conversation shows the melee weapon again, so
        // this is set for as long as the idle holds the gun.
        let gun = holds && idle.kind == IdleWeaponKind::Ranged;
        for (weapon, shows) in [(&body.ranged_pieces, gun), (&body.melee_pieces, !gun)] {
            for piece in weapon {
                if let Ok(mut seen) = pieces.get_mut(*piece) {
                    seen.set_if_neq(if shows {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                }
            }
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
    fn an_idles_clip_is_looked_up_for_the_weapon_it_holds() {
        let ranged = IdleWeapon::new(IdleWeaponKind::Ranged);
        let melee = IdleWeapon::new(IdleWeaponKind::Melee);
        let (saber, pistol) = (Some(Weapon::Saber), Some(Weapon::Pistol));
        assert_eq!(ranged.table_weapon(pistol, pistol), Weapon::Pistol);
        assert_eq!(ranged.table_weapon(saber, pistol), Weapon::Pistol);
        assert_eq!(melee.table_weapon(saber, pistol), Weapon::Saber);
        assert_eq!(melee.table_weapon(pistol, pistol), Weapon::Unarmed);
        assert_eq!(ranged.table_weapon(saber, None), Weapon::Unarmed);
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
