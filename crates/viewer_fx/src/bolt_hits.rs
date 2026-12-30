//! Where the blaster bolts meet the bodies, and which bodies they jolt.
//!
//! The sim settles a shot before its bolt is drawn at the target. A bolt that a
//! hit script launched carries its own result. A bolt that left with the use
//! does not, so the results of each use are kept here in order, and its bolts
//! take them as they arrive. A bolt that the target defended, blocked or
//! resisted touches nobody.

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::{Event, resolve::Attack};
use swtor_combat_data::appearance_script::EffResult;
use swtor_prep::combat::Ms;
use viewer::Game;
use viewer::options::Gameplay;
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::Driven;
use viewer_bodies::fx::{Blow, FxId};

use crate::body_marks::{Bodies, RANGE};
use crate::projectile_oracle::{FlightEnd, ProjectileTriggerEvent};
use crate::skin_hit::{SkinHit, skin_hit};

/// How long the results of a use count for its bolts.
const KEEPS: Ms = 3_000;
/// How long a bolt that arrives before its result waits for it.
const WAITS: Ms = 400;
/// How much later than its bolt a step of the sim can be and still be the one
/// that fired it, because a frame's step and its bolts share no clock.
const SAME_MOMENT: Ms = 60;
/// How far before its end the search follows a bolt's line, in metres. A bolt
/// flies to a bone, so its last step can begin inside the body.
const LINE: f32 = 2.0;
/// The same for a bolt that was drawn at a place on the skin. An arm before that
/// place does not take the jolt.
const SKIN_LINE: f32 = 0.25;

/// Who used what on whom.
type Shot = (EntityId, EntityId, AbilityId);

/// A bolt that reached a body.
#[derive(Debug, Clone, PartialEq)]
struct Landed {
    shot: Shot,
    at: Vec3,
    /// The way it flew. Zero for a bolt fired from very close.
    way: Vec3,
    since: Ms,
    /// The body it reached. It is the target of `shot`, except for a shot along
    /// the crosshair.
    on: EntityId,
    /// When it left the gun, on the sim's clock. `None` for an attack that the
    /// sim itself lands on arrival, whose latest results are its own.
    left: Option<Ms>,
    /// Its own result, when it was launched with one.
    result: Option<EffResult>,
    blow: Option<Blow>,
    hue: Option<String>,
    /// The fight gave the shot no target.
    free: bool,
    /// It was drawn at a place on the skin, and not at a bone.
    on_skin: bool,
}

/// A bolt that hit, on the skin of the body it hit.
#[derive(Debug, Clone)]
pub struct BoltContact {
    /// The entity of the body.
    pub body: Entity,
    pub by: EntityId,
    /// The body the bolt reached. A shot along the crosshair can reach another
    /// body than the fight's target.
    pub on: EntityId,
    pub ability: AbilityId,
    pub skin: SkinHit,
    /// The way the bolt flew, one metre long.
    pub way: Vec3,
    /// The name of the bolt's hue, when it has one.
    pub hue: Option<String>,
    pub result: EffResult,
    /// The blow the bolt brought, when it is known.
    pub blow: Option<Blow>,
}

/// The results of the latest attacks, and the bolts that landed.
#[derive(Resource, Default)]
pub struct BoltHits {
    /// The results of each step of the sim that had any, the oldest first.
    results: HashMap<Shot, VecDeque<(Ms, VecDeque<EffResult>)>>,
    landed: Vec<Landed>,
    /// The bolts that hit a body in this frame. [`jolt_bodies`] fills it in
    /// `Update`, and it holds nothing from the frame before.
    pub contacts: Vec<BoltContact>,
}

/// Whether anything shows where a bolt meets the skin. The search looks at every
/// corner of a body's meshes, so it runs only then.
pub(crate) fn needs_contact(game: &Game) -> bool {
    shows_contact(&game.menu.gameplay)
}

/// Whether these options show where a bolt meets the skin. The jolts and the
/// marks each do, and they share one search.
fn shows_contact(options: &Gameplay) -> bool {
    options.bolt_jolts || options.graphics.blaster_marks
}

/// Whether a bolt with this result hits the body. The fight shows a hit that a
/// shield generator weakened as a glancing hit, and its bolt still reaches the
/// body.
pub(crate) fn hits(result: EffResult) -> bool {
    matches!(
        result,
        EffResult::OK | EffResult::CRIT | EffResult::GLANCE | EffResult::GLANCED_CRIT
    )
}

/// Whether a shot of `caster` with `ability` goes where the crosshair points.
/// Only the player's gun attacks do, while the Action combat style has its
/// camera. An attack at a place on the ground keeps that place. An attack that
/// strikes several bodies sends a shot at each. Only the one at the player's own
/// target follows the crosshair, so that the others still reach their bodies.
pub(crate) fn follows_crosshair(
    game: &Game,
    caster: EntityId,
    target: Option<EntityId>,
    ability: AbilityId,
) -> bool {
    caster == viewer::PLAYER
        && game.crosshair.is_some()
        && crate::fx::holds_gun(caster)
        && game.world.ability(ability).is_some_and(|def| {
            matches!(def.attack, Attack::Ranged | Attack::Tech)
                && viewer_bodies::driven::ability_is_attack(def)
                && (def.aoe == sim::AoE::None || target.is_none() || target == game.soft.current)
                && !matches!(
                    def.target_rule,
                    sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
                )
                && !matches!(def.aoe, sim::AoE::GroundCircle { .. })
        })
}

impl BoltHits {
    fn note(&mut self, events: &[Event], now: Ms) {
        self.results.retain(|_, steps| {
            steps.retain(|(at, _)| now < *at + KEEPS);
            !steps.is_empty()
        });
        for e in events {
            let (by, on, ability, result) = match *e {
                Event::Hit {
                    by,
                    on,
                    ability,
                    critical,
                    periodic: false,
                    ..
                } => {
                    let result = if critical {
                        EffResult::CRIT
                    } else {
                        EffResult::OK
                    };
                    (by, on, ability, result)
                }
                Event::Defended {
                    by,
                    on,
                    ability,
                    how,
                } => (by, on, ability, EffResult(how.eff_result())),
                Event::Avoided {
                    by,
                    on,
                    ability,
                    why,
                } => (by, on, ability, EffResult(why.eff_result())),
                Event::Resisted { by, on, ability } => (by, on, ability, EffResult::RESISTED),
                Event::Blocked {
                    by, on, ability, ..
                } => (by, on, ability, EffResult::PARRY),
                _ => continue,
            };
            // The blows of one step belong together. Those of a later step are
            // another use or another tick.
            let steps = self.results.entry((by, on, ability)).or_default();
            match steps.back_mut() {
                Some((at, results)) if *at == now => results.push_back(result),
                _ => steps.push_back((now, VecDeque::from([result]))),
            }
        }
    }

    /// Keeps the blaster bolts among the projectiles that reached a body.
    pub(crate) fn land(&mut self, landed: &[ProjectileTriggerEvent], game: &Game) {
        for ev in landed.iter().filter(|ev| ev.end == FlightEnd::Body) {
            let elsewhere = ev.shot.elsewhere().and_then(|seen| seen.on);
            let Some(target) = ev.target.or(elsewhere) else {
                continue;
            };
            let gun = || {
                crate::fx::holds_gun(ev.caster)
                    && game
                        .world
                        .ability(ev.ability)
                        .is_some_and(|d| d.attack == Attack::Ranged)
            };
            if ev.projectile_name == crate::blaster::BATCHED_BOLT || gun() {
                self.landed.push(Landed {
                    shot: (ev.caster, target, ev.ability),
                    at: ev.position,
                    way: ev.direction,
                    since: game.world.now,
                    on: elsewhere.unwrap_or(target),
                    left: game
                        .world
                        .ability(ev.ability)
                        .is_none_or(|d| d.travel.is_none())
                        .then(|| {
                            let flew = (ev.age.max(0.0) * 1_000.0) as Ms;
                            game.world.now.saturating_sub(flew)
                        }),
                    // A script of the use knows only the results it has heard.
                    result: ev.shot.result.filter(|_| !ev.shot.on_use),
                    blow: ev.shot.brings(),
                    hue: ev.shot.hue.clone(),
                    free: ev.free.is_some(),
                    on_skin: ev.shot.seen.is_some_and(|s| s.spot.is_some()),
                });
            }
        }
    }

    /// The landed bolts that hit, each with its result.
    fn take(&mut self, now: Ms) -> Vec<(Landed, EffResult)> {
        let mut out = Vec::new();
        let results = &mut self.results;
        self.landed.retain(|bolt| {
            let result = bolt.result.or_else(|| {
                let steps = results.get_mut(&bolt.shot)?;
                // A bolt belongs to the latest step before it left. The next
                // tick of a channel can come while it is still in the air.
                let i = match bolt.left {
                    Some(at) => steps
                        .iter()
                        .rposition(|(step, _)| *step <= at + SAME_MOMENT)
                        .unwrap_or(0),
                    None => steps.len().checked_sub(1)?,
                };
                let (_, left) = steps.get_mut(i)?;
                // A use can fire more bolts than it has results. The last
                // result counts for the rest.
                if left.len() > 1 {
                    left.pop_front()
                } else {
                    left.front().copied()
                }
            });
            match result {
                Some(result) => {
                    if hits(result) {
                        out.push((bolt.clone(), result));
                    }
                    false
                }
                // The fight decides nothing about a body that is not its target,
                // so a shot drawn there without a result shows a hit.
                None if bolt.on != bolt.shot.1 || bolt.free => {
                    out.push((bolt.clone(), EffResult::OK));
                    false
                }
                None => now < bolt.since + WAITS,
            }
        });
        out
    }
}

/// Takes the attack results out of a step of the sim. It runs after every
/// step, because a slow frame has several and each one drops the events of the
/// one before.
pub fn note_results(
    game: Option<Res<Game>>,
    mut bolts: ResMut<BoltHits>,
    mut seen: Local<Option<Ms>>,
) {
    let Some(game) = game else {
        return;
    };
    let now = game.world.now;
    if !needs_contact(&game) {
        *bolts = BoltHits::default();
        *seen = None;
        return;
    }
    let before = seen.replace(now);
    if before == Some(now) {
        return;
    }
    // The clock goes back when an area loads, and the old units are gone then.
    if before.is_some_and(|t| now < t) {
        *bolts = BoltHits::default();
    }
    bolts.note(&game.world.events, now);
}

/// Finds where this frame's bolts hit, and jolts the bodies there when the
/// player wants that. A dead body is not jolted, but it has a contact too.
///
/// The bolts landed at the end of the last frame, and the joints have not moved
/// since. The search therefore reads the pose in which the bolt was drawn at the
/// body.
#[allow(clippy::type_complexity)]
pub fn jolt_bodies(
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut bolts: ResMut<BoltHits>,
    meshes: Res<Assets<Mesh>>,
    skinned: Query<(Entity, &FxId, &SkinnedBody)>,
    camera: Query<&GlobalTransform, With<viewer::MainCamera>>,
    mut bodies: ParamSet<(
        Bodies,
        Query<(&FxId, &Transform, &mut Driven), With<SkinnedBody>>,
    )>,
) {
    if !bolts.contacts.is_empty() {
        bolts.contacts.clear();
    }
    let Some(game) = game.filter(|_| !bolts.landed.is_empty()) else {
        return;
    };
    let jolts = game.menu.gameplay.bolt_jolts;
    let eye = camera.iter().next().map(GlobalTransform::translation);
    for (bolt, result) in bolts.take(game.world.now) {
        // Marks are not drawn that far away, so nothing needs the search.
        if !jolts && eye.is_some_and(|eye| eye.distance_squared(bolt.at) > RANGE * RANGE) {
            continue;
        }
        let (by, _, ability) = bolt.shot;
        let on = bolt.on;
        let Some((entity, _, body)) = skinned.iter().find(|(_, id, _)| id.0 == on) else {
            continue;
        };
        // A bolt fired from very close has no path of its own to go by.
        let way = bolt.way.try_normalize().or_else(|| {
            let driven = bodies.p1();
            let place = |who: EntityId| {
                let (_, at, _) = driven.iter().find(|(id, ..)| id.0 == who)?;
                Some(at.translation)
            };
            (place(on)? - place(by)?).try_normalize()
        });
        let Some(way) = way else { continue };
        let line = if bolt.on_skin { SKIN_LINE } else { LINE };
        let skin = skin_hit(&bodies.p0(), &meshes, body, bolt.at - way * line, bolt.at);
        if jolts
            && let Ok((_, stands, mut driven)) = bodies.p1().get_mut(entity)
            && !driven.driver.dead()
        {
            let now = time.elapsed_secs();
            match skin {
                Some(skin) => driven.jolts.hit_bone(stands, skin.at, skin.bone, way, now),
                None => driven.jolts.hit(stands, bolt.at, way, now),
            }
        }
        if let Some(skin) = skin {
            bolts.contacts.push(BoltContact {
                body: entity,
                by,
                on,
                ability,
                skin,
                way,
                hue: bolt.hue,
                result,
                blow: bolt.blow,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUNNER: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    const SHOT: AbilityId = AbilityId(7);

    fn bolt(since: Ms) -> Landed {
        Landed {
            shot: (GUNNER, FOE, SHOT),
            at: Vec3::Y,
            way: Vec3::Y,
            since,
            on: FOE,
            left: Some(since),
            result: None,
            blow: None,
            hue: None,
            free: false,
            on_skin: false,
        }
    }

    fn hit() -> Event {
        Event::Hit {
            by: GUNNER,
            on: FOE,
            ability: SHOT,
            amount: 100,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        }
    }

    fn blocked() -> Event {
        Event::Blocked {
            by: GUNNER,
            on: FOE,
            ability: SHOT,
            amount: 50,
            perfect: false,
        }
    }

    #[test]
    fn every_bolt_of_a_use_that_hit_jolts_and_a_blocked_one_does_not() {
        let mut bolts = BoltHits::default();
        bolts.note(&[hit()], 1_000);
        for at in [1_200, 1_400] {
            bolts.landed.push(bolt(at));
            assert_eq!(bolts.take(at).len(), 1);
        }
        bolts.note(&[blocked()], 2_000);
        bolts.landed.push(bolt(2_200));
        assert!(bolts.take(2_200).is_empty());
        assert!(bolts.landed.is_empty());
    }

    #[test]
    fn each_bolt_of_a_volley_has_its_own_result() {
        let mut bolts = BoltHits::default();
        bolts.note(&[hit(), blocked(), hit()], 1_000);
        // They left with the use, so they take the results in order.
        let mut taken = Vec::new();
        for at in [1_100, 1_200, 1_300] {
            bolts.landed.push(bolt(at));
            taken.push(bolts.take(at).len());
        }
        assert_eq!(taken, [1, 0, 1]);
        // A bolt with a result of its own does not ask what the others did.
        for (result, hits) in [(EffResult::MISS, 0), (EffResult::CRIT, 1)] {
            bolts.landed.push(Landed {
                result: Some(result),
                ..bolt(1_400)
            });
            assert_eq!(bolts.take(1_400).len(), hits);
        }
    }

    #[test]
    fn a_late_bolt_of_a_channel_keeps_the_result_of_its_own_tick() {
        let mut bolts = BoltHits::default();
        bolts.note(&[hit()], 1_000);
        bolts.note(&[blocked()], 2_000);
        for (left, hits) in [(1_800, 1), (2_100, 0)] {
            bolts.landed.push(Landed {
                left: Some(left),
                ..bolt(2_400)
            });
            assert_eq!(bolts.take(2_400).len(), hits);
        }
    }

    #[test]
    fn only_a_bolt_that_reaches_the_body_makes_a_contact() {
        for (result, reaches) in [
            (EffResult::OK, true),
            (EffResult::CRIT, true),
            (EffResult::GLANCE, true),
            (EffResult::GLANCED_CRIT, true),
            (EffResult::MISS, false),
            (EffResult::PARRY, false),
            (EffResult::DEFLECT, false),
            (EffResult::DODGE, false),
            (EffResult::RESISTED, false),
            (EffResult::IMMUNE, false),
        ] {
            let mut bolts = BoltHits::default();
            bolts.landed.push(Landed {
                result: Some(result),
                ..bolt(1_000)
            });
            assert_eq!(bolts.take(1_000).len(), usize::from(reaches), "{result:?}");
        }
    }

    #[test]
    fn the_skin_is_searched_for_jolts_or_for_marks() {
        for (jolts, marks) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut options = Gameplay {
                bolt_jolts: jolts,
                ..Gameplay::default()
            };
            options.graphics.blaster_marks = marks;
            assert_eq!(shows_contact(&options), jolts || marks);
        }
    }

    #[test]
    fn a_bolt_ahead_of_its_result_waits_a_moment() {
        let mut bolts = BoltHits::default();
        bolts.landed.push(bolt(1_000));
        assert!(bolts.take(1_100).is_empty());
        bolts.note(&[hit()], 1_200);
        assert_eq!(bolts.take(1_200).len(), 1);
        // Without a result it is forgotten, and an old result does not count.
        bolts.note(&[], 1_200 + KEEPS);
        bolts.landed.push(bolt(5_000));
        assert!(bolts.take(5_000 + WAITS).is_empty());
        assert!(bolts.landed.is_empty());
    }

    #[test]
    fn a_bolt_at_another_body_than_its_target_marks_that_body() {
        const BYSTANDER: EntityId = EntityId(3);
        let elsewhere = |result| Landed {
            on: BYSTANDER,
            result,
            ..bolt(1_000)
        };
        for (result, reaches) in [
            (None, true),
            (Some(EffResult::OK), true),
            (Some(EffResult::MISS), false),
        ] {
            let mut bolts = BoltHits::default();
            bolts.landed.push(elsewhere(result));
            let taken = bolts.take(1_000);
            assert_eq!(taken.len(), usize::from(reaches), "{result:?}");
            assert!(taken.iter().all(|(bolt, _)| bolt.on == BYSTANDER));
        }
        // Without a target the fight never gives a result.
        let mut bolts = BoltHits::default();
        bolts.landed.push(Landed {
            free: true,
            ..bolt(1_000)
        });
        assert_eq!(bolts.take(1_000).len(), 1);
    }
}
