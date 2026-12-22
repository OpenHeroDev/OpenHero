//! Hits that wait for their projectile to land.
//!
//! The client keeps every combat event that carries a projectile's
//! transaction until that projectile collides, and only then plays it: the
//! target's hit scripts, its reaction and its damage number. An event that
//! arrives before its projectile is launched waits for the launch. The sim
//! is still the authority for damage. Health, threat and the combat log
//! change when the sim lands the hit; only what the player sees of the hit
//! waits for the bolt.
//!
//! OpenHero's fight has no transactions. A held hit is matched to a
//! projectile by its caster, its ability and its target, oldest first.

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::Event;

use crate::driven::{Ask, CombatSoundEvent, Wait};
use crate::fx::FxCue;

/// The longest a hit waits, in seconds: the client's longest flight
/// (5 seconds) and the 1 second it keeps a constant-time projectile past
/// its flight. A hit whose projectile never launches is shown after this.
pub const HELD_LIMIT: f32 = 6.0;

/// How long a projectile's arrival waits for the hit it carries, in seconds,
/// when the bolt lands before the sim does (inferred).
pub const ARRIVAL_KEEP: f32 = 2.0;

/// The events of one landing, and what the player sees of them.
#[derive(Clone)]
pub struct HeldHit {
    pub by: EntityId,
    pub ability: AbilityId,
    /// Every unit the landing touched.
    pub targets: Vec<EntityId>,
    /// The sim's events of the landing, for the damage numbers.
    pub events: Vec<Event>,
    /// The bodies' reactions to the landing.
    pub asks: Vec<(EntityId, Ask, Wait<EntityId>)>,
    /// The hit scripts of the landing.
    pub cues: Vec<FxCue>,
    /// The landing's combat sounds.
    pub sounds: Vec<CombatSoundEvent>,
    /// When the hit started waiting, in app seconds. Set on the first frame
    /// that sees it.
    born: Option<f32>,
}

impl HeldHit {
    fn new(by: EntityId, ability: AbilityId) -> Self {
        HeldHit {
            by,
            ability,
            targets: Vec::new(),
            events: Vec::new(),
            asks: Vec::new(),
            cues: Vec::new(),
            sounds: Vec::new(),
            born: None,
        }
    }

    fn hits(&self, target: Option<EntityId>) -> bool {
        target.is_none_or(|t| self.targets.contains(&t))
    }
}

/// A projectile that landed before any hit claimed it.
#[derive(Clone, Copy, Debug)]
struct Arrival {
    caster: EntityId,
    ability: AbilityId,
    target: Option<EntityId>,
    at: f32,
}

/// The hits waiting for a projectile.
#[derive(Resource, Default)]
pub struct HeldHits {
    held: Vec<HeldHit>,
    arrivals: Vec<Arrival>,
    /// The sim's events held at each sim time, so the damage numbers skip
    /// them when they read that step's events.
    held_log: Vec<(u64, Event)>,
    /// Events released since the damage numbers last looked.
    released_events: Vec<Event>,
    /// The latest sim time seen.
    sim_now: u64,
}

/// The unit an event lands on, for the events a landing can make.
fn landed_on(e: &Event) -> Option<(EntityId, EntityId, AbilityId)> {
    match *e {
        Event::Hit {
            by, on, ability, ..
        }
        | Event::Healed {
            by, on, ability, ..
        }
        | Event::Defended {
            by, on, ability, ..
        }
        | Event::Resisted {
            by, on, ability, ..
        }
        | Event::Blocked {
            by, on, ability, ..
        } => Some((by, on, ability)),
        Event::Stunned {
            who, by, ability, ..
        }
        | Event::KnockedDown {
            who, by, ability, ..
        }
        | Event::Slowed {
            who, by, ability, ..
        } => Some((by, who, ability)),
        _ => None,
    }
}

/// Splits one sim step's events into those shown now and the landings that
/// wait for a projectile. `carried` says whether an ability's hits ride a
/// projectile. A death caused by a held landing waits with it.
pub fn split_events(
    events: &[Event],
    mut carried: impl FnMut(AbilityId) -> bool,
) -> (Vec<Event>, Vec<HeldHit>) {
    let mut now = Vec::with_capacity(events.len());
    let mut held: Vec<HeldHit> = Vec::new();
    for e in events {
        if let Some((by, on, ability)) = landed_on(e)
            && by != on
            && carried(ability)
        {
            let i = match held.iter().position(|h| h.by == by && h.ability == ability) {
                Some(i) => i,
                None => {
                    held.push(HeldHit::new(by, ability));
                    held.len() - 1
                }
            };
            let h = &mut held[i];
            if !h.targets.contains(&on) {
                h.targets.push(on);
            }
            h.events.push(e.clone());
            continue;
        }
        now.push(e.clone());
    }
    // A death waits with the last held landing that touched the unit, when
    // that landing did damage.
    now.retain(|e| {
        let Event::Died { who } = *e else {
            return true;
        };
        let killer = held.iter_mut().rev().find(|h| {
            h.events
                .iter()
                .any(|x| matches!(*x, Event::Hit { on, amount, .. } if on == who && amount > 0))
        });
        match killer {
            Some(h) => {
                h.events.push(e.clone());
                false
            }
            None => true,
        }
    });
    (now, held)
}

impl HeldHits {
    /// Notes the sim time of a step. When the sim clock goes back, as it
    /// does when an area loads, every held hit is dropped: its units are
    /// gone, and their ids may name new units.
    pub fn sim_step(&mut self, sim_now: u64) {
        if sim_now < self.sim_now {
            self.clear();
        }
        self.sim_now = sim_now;
    }

    /// Whether `e`, an event at the sim's current step, belongs to a held
    /// landing.
    pub fn holds(&self, e: &Event) -> bool {
        self.is_held(self.sim_now, e)
    }

    /// Takes a landing to hold. `sim_now` is the sim time of its step.
    pub fn hold(&mut self, sim_now: u64, hit: HeldHit) {
        self.held_log.retain(|(t, _)| *t >= sim_now);
        for e in &hit.events {
            self.held_log.push((sim_now, e.clone()));
        }
        self.held.push(hit);
    }

    /// Whether `e`, one of the sim's events at `sim_now`, is held.
    pub fn is_held(&self, sim_now: u64, e: &Event) -> bool {
        self.held_log.iter().any(|(t, x)| *t == sim_now && x == e)
    }

    /// The number of landings waiting.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    pub fn has_arrivals(&self) -> bool {
        !self.arrivals.is_empty()
    }

    /// Takes the events released since the last call.
    pub fn drain_released_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.released_events)
    }

    /// Drops every held hit, as after an area load.
    pub fn clear(&mut self) {
        self.held.clear();
        self.arrivals.clear();
        self.held_log.clear();
        self.released_events.clear();
    }

    /// Lets go of the landings whose projectile has landed, timed out, or
    /// will never come, at app time `now`. `landed` are the `(caster, ability, target)`
    /// tuples for projectiles that collided or timed out since the last call.
    /// `waits` says whether a use of a caster's ability still has a projectile
    /// coming at a target: one in flight, or one its scripts have yet to launch.
    pub fn release_arrivals(
        &mut self,
        now: f32,
        landed: &[(EntityId, AbilityId, Option<EntityId>)],
        mut waits: impl FnMut(EntityId, AbilityId, &[EntityId]) -> bool,
    ) -> Vec<HeldHit> {
        for &(caster, ability, target) in landed {
            self.arrivals.push(Arrival {
                caster,
                ability,
                target,
                at: now,
            });
        }
        self.arrivals.retain(|a| now - a.at <= ARRIVAL_KEEP);
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.held.len() {
            let h = &mut self.held[i];
            let born = *h.born.get_or_insert(now);
            let arrival = self
                .arrivals
                .iter()
                .position(|a| a.caster == h.by && a.ability == h.ability && h.hits(a.target));
            let go = if let Some(a) = arrival {
                self.arrivals.remove(a);
                true
            } else {
                now - born >= HELD_LIMIT || !waits(h.by, h.ability, &h.targets)
            };
            if go {
                let h = self.held.remove(i);
                self.released_events.extend(h.events.iter().cloned());
                out.push(h);
            } else {
                i += 1;
            }
        }
        out
    }
}

/// A released landing's reactions play at once: the projectile has already
/// reached the body, so the attacker's blow no longer times them.
pub fn reaction_now(wait: Wait<EntityId>) -> Wait<EntityId> {
    match wait {
        Wait::Strike(_) => Wait::Seconds(0.0),
        w => w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);
    const C: EntityId = EntityId(3);
    const BOLT: AbilityId = AbilityId(10);
    const SLASH: AbilityId = AbilityId(11);

    fn hit(by: EntityId, on: EntityId, ability: AbilityId, amount: i64) -> Event {
        Event::Hit {
            by,
            on,
            ability,
            amount: amount as _,
            critical: false,
            shielded: false,
            absorbed: 0,
        }
    }

    fn landed(target: EntityId) -> (EntityId, AbilityId, Option<EntityId>) {
        (A, BOLT, Some(target))
    }

    #[test]
    fn only_carried_landings_are_held() {
        let events = vec![
            hit(A, B, BOLT, 100),
            hit(A, B, SLASH, 50),
            hit(A, C, BOLT, 30),
            Event::Died { who: B },
        ];
        let (now, held) = split_events(&events, |a| a == BOLT);
        assert_eq!(now, vec![hit(A, B, SLASH, 50)]);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].targets, vec![B, C]);
        // The death waits with the bolt that did damage to B.
        assert_eq!(held[0].events.last(), Some(&Event::Died { who: B }));
    }

    #[test]
    fn a_hit_waits_for_its_projectile_and_goes_when_it_lands() {
        let mut hits = HeldHits::default();
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert!(hits.is_held(500, &hit(A, B, BOLT, 100)));
        // The bolt is still flying.
        assert!(hits.release_arrivals(1.0, &[], |_, _, _| true).is_empty());
        assert!(hits.release_arrivals(1.4, &[], |_, _, _| true).is_empty());
        // It lands.
        let out = hits.release_arrivals(1.5, &[landed(B)], |_, _, _| true);
        assert_eq!(out.len(), 1);
        assert_eq!(hits.drain_released_events(), vec![hit(A, B, BOLT, 100)]);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_bolt_that_lands_first_lets_its_hit_go_at_once() {
        let mut hits = HeldHits::default();
        assert!(
            hits.release_arrivals(1.0, &[landed(B)], |_, _, _| true)
                .is_empty()
        );
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release_arrivals(1.2, &[], |_, _, _| true).len(), 1);
    }

    #[test]
    fn an_arrival_at_another_target_does_not_free_the_hit() {
        let mut hits = HeldHits::default();
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert!(
            hits.release_arrivals(1.0, &[landed(C)], |_, _, _| true)
                .is_empty()
        );
    }

    #[test]
    fn landings_go_oldest_first() {
        let mut hits = HeldHits::default();
        let (_, first) = split_events(&[hit(A, B, BOLT, 1)], |_| true);
        let (_, second) = split_events(&[hit(A, B, BOLT, 2)], |_| true);
        hits.hold(500, first[0].clone());
        hits.hold(600, second[0].clone());
        let out = hits.release_arrivals(1.0, &[landed(B)], |_, _, _| true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].events, vec![hit(A, B, BOLT, 1)]);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn a_hit_with_no_projectile_coming_goes_at_once_and_none_waits_past_the_limit() {
        let mut hits = HeldHits::default();
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release_arrivals(1.0, &[], |_, _, _| false).len(), 1);

        hits.hold(700, held[0].clone());
        assert!(hits.release_arrivals(1.0, &[], |_, _, _| true).is_empty());
        assert!(
            hits.release_arrivals(1.0 + HELD_LIMIT - 0.1, &[], |_, _, _| true)
                .is_empty()
        );
        assert_eq!(
            hits.release_arrivals(1.0 + HELD_LIMIT, &[], |_, _, _| true)
                .len(),
            1
        );
    }

    #[test]
    fn a_rewound_sim_clock_drops_held_hits() {
        let mut hits = HeldHits::default();
        hits.sim_step(5_000);
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(5_000, held[0].clone());
        hits.sim_step(5_025);
        assert_eq!(hits.len(), 1);
        hits.sim_step(25);
        assert!(hits.is_empty());
        assert!(!hits.holds(&hit(A, B, BOLT, 100)));
    }

    #[test]
    fn released_reactions_play_at_once() {
        assert!(matches!(reaction_now(Wait::Strike(A)), Wait::Seconds(s) if s == 0.0));
        assert!(matches!(reaction_now(Wait::Seconds(0.4)), Wait::Seconds(s) if s == 0.4));
    }
}
