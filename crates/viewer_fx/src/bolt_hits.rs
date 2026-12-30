//! Which bodies a landing blaster bolt jolts.
//!
//! The sim settles a shot before its bolt is drawn at the target, and one use
//! can fire several bolts. The result of each use is kept here until its bolts
//! arrive. A bolt that the target defended, blocked or resisted jolts nobody.

use std::collections::HashMap;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::{Event, resolve::Attack};
use swtor_prep::combat::Ms;
use viewer::Game;
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::Driven;
use viewer_bodies::fx::FxId;

use crate::projectile_oracle::{ProjectileTriggerEvent, ProjectileTriggerKind};

/// How long the result of a use counts for its bolts.
const KEEPS: Ms = 3_000;
/// How long a bolt that arrives before its result waits for it.
const WAITS: Ms = 400;

/// Who used what on whom.
type Shot = (EntityId, EntityId, AbilityId);

/// A bolt that reached a body.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Landed {
    shot: Shot,
    at: Vec3,
    came_from: Vec3,
    since: Ms,
}

/// The results of the latest attacks, and the bolts that landed.
#[derive(Resource, Default)]
pub struct BoltHits {
    results: HashMap<Shot, (bool, Ms)>,
    landed: Vec<Landed>,
}

impl BoltHits {
    fn note(&mut self, events: &[Event], now: Ms) {
        self.results.retain(|_, (_, at)| now < *at + KEEPS);
        for e in events {
            let (by, on, ability, hit) = match *e {
                Event::Hit {
                    by, on, ability, ..
                } => (by, on, ability, true),
                Event::Defended {
                    by, on, ability, ..
                }
                | Event::Resisted { by, on, ability }
                | Event::Blocked {
                    by, on, ability, ..
                }
                | Event::Avoided {
                    by, on, ability, ..
                } => (by, on, ability, false),
                _ => continue,
            };
            self.results.insert((by, on, ability), (hit, now));
        }
    }

    /// Keeps the blaster bolts among the projectiles that landed.
    pub(crate) fn land(&mut self, landed: &[ProjectileTriggerEvent], game: &Game) {
        for ev in landed {
            let Some(target) = ev.target else { continue };
            let gun = || {
                crate::fx::holds_gun(ev.caster)
                    && game
                        .world
                        .ability(ev.ability)
                        .is_some_and(|d| d.attack == Attack::Ranged)
            };
            if ev.kind == ProjectileTriggerKind::Collide
                && (ev.projectile_name == crate::blaster::BATCHED_BOLT || gun())
            {
                self.landed.push(Landed {
                    shot: (ev.caster, target, ev.ability),
                    at: ev.position,
                    came_from: ev.came_from,
                    since: game.world.now,
                });
            }
        }
    }

    /// The landed bolts that hit.
    fn take(&mut self, now: Ms) -> Vec<Landed> {
        let mut hits = Vec::new();
        let results = &self.results;
        self.landed.retain(|bolt| match results.get(&bolt.shot) {
            Some(&(hit, _)) => {
                if hit {
                    hits.push(*bolt);
                }
                false
            }
            None => now < bolt.since + WAITS,
        });
        hits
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
    if !game.menu.gameplay.bolt_jolts {
        *bolts = BoltHits::default();
    } else if seen.replace(now) != Some(now) {
        bolts.note(&game.world.events, now);
    }
}

/// Jolts the bodies that this frame's bolts hit.
pub fn jolt_bodies(
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut bolts: ResMut<BoltHits>,
    mut bodies: Query<(&FxId, &Transform, &mut Driven), With<SkinnedBody>>,
) {
    let Some(game) = game.filter(|_| !bolts.landed.is_empty()) else {
        return;
    };
    for bolt in bolts.take(game.world.now) {
        let (by, on, _) = bolt.shot;
        let from = bodies
            .iter()
            .find(|(id, ..)| id.0 == by)
            .map(|(_, at, _)| at.translation);
        let Some((_, stands, mut driven)) = bodies.iter_mut().find(|(id, ..)| id.0 == on) else {
            continue;
        };
        if driven.driver.dead() {
            continue;
        }
        // A bolt fired from very close has no path of its own to go by.
        let way = (bolt.at - bolt.came_from)
            .try_normalize()
            .or_else(|| (stands.translation - from?).try_normalize());
        if let Some(way) = way {
            driven.jolts.hit(stands, bolt.at, way, time.elapsed_secs());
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
            came_from: Vec3::ZERO,
            since,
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
}
