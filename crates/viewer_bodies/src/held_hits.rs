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
//! Each blow of a ranged attack is held on its own and knows its number (see
//! [`Blow`]). The bolt that a hit script launched for a blow lets go of that
//! blow. A bolt that no blow is known for lets go of the oldest held landing of
//! its caster, its ability and its target.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::Event;

use crate::driven::{Ask, CombatSoundEvent, Wait};
use crate::fx::{Blow, FxCue};

/// The longest a hit waits, in seconds: the client's longest flight
/// (5 seconds) and the 1 second it keeps a constant-time projectile past
/// its flight. A hit whose projectile never launches is shown after this. The
/// wait of a later blow starts again when an earlier blow of its event goes.
pub const HELD_LIMIT: f32 = 6.0;

/// How long a projectile's arrival waits for the hit it carries, in seconds,
/// when the bolt lands before the sim does (inferred).
pub const ARRIVAL_KEEP: f32 = 2.0;

/// How much earlier than a use a bolt of that use can seem to have left, in
/// seconds. The bolt's age is a sum of frame times.
const SAME_USE: f32 = 0.05;

/// The events of one landing, and what the player sees of them. A landing of
/// a ranged attack is one blow. Any other landing is everything that one use
/// did in one step of the sim.
#[derive(Clone)]
pub struct HeldHit {
    pub by: EntityId,
    pub ability: AbilityId,
    /// The blow of a ranged attack that this landing is.
    pub blow: Option<Blow>,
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
    /// The places of `events` in the sim's list for the step.
    places: Vec<usize>,
    /// When the hit started waiting, in app seconds. Set on the first frame
    /// that sees it.
    born: Option<f32>,
}

impl HeldHit {
    fn new(by: EntityId, ability: AbilityId, blow: Option<Blow>) -> Self {
        HeldHit {
            by,
            ability,
            blow,
            targets: Vec::new(),
            events: Vec::new(),
            asks: Vec::new(),
            cues: Vec::new(),
            sounds: Vec::new(),
            places: Vec::new(),
            born: None,
        }
    }

    fn take(&mut self, place: usize, e: &Event) {
        self.places.push(place);
        self.events.push(e.clone());
    }

    fn hits(&self, target: Option<EntityId>) -> bool {
        target.is_none_or(|t| self.targets.contains(&t))
    }

    /// Whether the event at `place` in the step's list belongs to this
    /// landing. Two blows can be equal, so their places tell them apart.
    pub fn holds_event(&self, place: usize) -> bool {
        self.places.contains(&place)
    }
}

/// A projectile that landed, or that ended without reaching anything.
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub caster: EntityId,
    pub ability: AbilityId,
    pub target: Option<EntityId>,
    /// The blow that a hit script launched the projectile for. `None` for a
    /// projectile that left before its blow was known.
    pub blow: Option<Blow>,
    /// When the projectile left, in app seconds.
    pub left_at: f32,
}

/// The hits waiting for a projectile.
#[derive(Resource, Default)]
pub struct HeldHits {
    held: Vec<HeldHit>,
    /// Projectiles that landed before any hit claimed them, and when.
    arrivals: Vec<(Arrival, f32)>,
    /// When each caster last used each ability, in app seconds.
    uses: HashMap<(EntityId, AbilityId), f32>,
    /// The sim's events held at each sim time, so the damage numbers skip
    /// them when they read that step's events.
    held_log: Vec<(u64, Event)>,
    /// Events released since the damage numbers last looked.
    released_events: Vec<Event>,
    /// The latest sim time seen.
    sim_now: u64,
}

/// Who struck whom with what, for the events that are a blow of an attack.
fn blow_on(e: &Event) -> Option<(EntityId, EntityId, AbilityId)> {
    match *e {
        Event::Hit {
            by,
            on,
            ability,
            periodic: false,
            ..
        }
        | Event::Defended {
            by, on, ability, ..
        }
        | Event::Resisted {
            by, on, ability, ..
        }
        | Event::Blocked {
            by, on, ability, ..
        }
        | Event::Avoided {
            by, on, ability, ..
        } => (by != on).then_some((by, on, ability)),
        _ => None,
    }
}

/// The unit an event lands on, for the events a landing can make.
fn landed_on(e: &Event) -> Option<(EntityId, EntityId, AbilityId)> {
    match *e {
        Event::Healed {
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
        _ => blow_on(e),
    }
}

/// Numbers the blows of ranged attacks among one sim step's events. The answer
/// has one entry for each event. `ranged` says whether an ability is a ranged
/// attack. The number of an event is never used again, so call this once for
/// each step.
pub fn number_blows(
    events: &[Event],
    mut ranged: impl FnMut(AbilityId) -> bool,
) -> Vec<Option<Blow>> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // The number of each event, and how many blows it has so far.
    let mut counts: Vec<((EntityId, EntityId, AbilityId), u64, u16)> = Vec::new();
    let mut blows: Vec<Option<Blow>> = events
        .iter()
        .map(|e| {
            let key = blow_on(e).filter(|(_, _, ability)| ranged(*ability))?;
            let i = match counts.iter().position(|(k, ..)| *k == key) {
                Some(i) => i,
                None => {
                    counts.push((key, NEXT.fetch_add(1, Ordering::Relaxed), 0));
                    counts.len() - 1
                }
            };
            let (_, event, count) = &mut counts[i];
            let blow = Blow {
                event: *event,
                index: *count,
                of: 0,
            };
            *count = count.saturating_add(1);
            Some(blow)
        })
        .collect();
    for blow in blows.iter_mut().flatten() {
        if let Some((_, _, count)) = counts.iter().find(|(_, event, _)| *event == blow.event) {
            blow.of = *count;
        }
    }
    blows
}

/// Splits one sim step's events into those shown now and the landings that
/// wait for a projectile. `blows` is what [`number_blows`] gave for the same
/// events. `carried` says whether an ability's hits ride a projectile. Every
/// numbered blow is a landing of its own. A stun, a knockdown or a slow waits
/// with the blow before it, or else with the one after it. A death caused by a
/// held landing waits with the last landing that did damage.
pub fn split_events(
    events: &[Event],
    blows: &[Option<Blow>],
    mut carried: impl FnMut(AbilityId) -> bool,
) -> (Vec<Event>, Vec<HeldHit>) {
    let blow_at = |i: usize| blows.get(i).copied().flatten();
    let mut now = Vec::with_capacity(events.len());
    let mut held: Vec<HeldHit> = Vec::new();
    // What came before the first blow of its target.
    let mut early: Vec<(usize, (EntityId, EntityId, AbilityId))> = Vec::new();
    for (place, e) in events.iter().enumerate() {
        let Some(key) = landed_on(e).filter(|(by, on, a)| by != on && carried(*a)) else {
            now.push((place, e.clone()));
            continue;
        };
        let (by, on, ability) = key;
        let blow = blow_at(place);
        let numbered = |h: &HeldHit| {
            h.blow.is_some() && h.by == by && h.ability == ability && h.targets.contains(&on)
        };
        let i = if blow.is_some() {
            held.push(HeldHit::new(by, ability, blow));
            held.len() - 1
        } else if let Some(i) = held.iter().rposition(numbered) {
            i
        } else if (place + 1..events.len())
            .any(|i| blow_at(i).is_some() && blow_on(&events[i]) == Some(key))
        {
            early.push((place, key));
            continue;
        } else if let Some(i) = held
            .iter()
            .position(|h| h.blow.is_none() && h.by == by && h.ability == ability)
        {
            i
        } else {
            held.push(HeldHit::new(by, ability, None));
            held.len() - 1
        };
        let h = &mut held[i];
        if !h.targets.contains(&on) {
            h.targets.push(on);
        }
        if blow.is_some() {
            early.retain(|(place, k)| {
                if *k == key {
                    h.take(*place, &events[*place]);
                }
                *k != key
            });
        }
        h.take(place, e);
    }
    // A death waits with the last held landing that touched the unit, when
    // that landing did damage.
    now.retain(|(place, e)| {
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
                h.take(*place, e);
                false
            }
            None => true,
        }
    });
    (now.into_iter().map(|(_, e)| e).collect(), held)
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
        self.uses.clear();
        self.held_log.clear();
        self.released_events.clear();
    }

    /// `caster` used `ability` at app time `now`. The projectiles of an earlier
    /// use then let go of nothing that belongs to this one.
    pub fn new_use(&mut self, now: f32, caster: EntityId, ability: AbilityId) {
        self.uses.insert((caster, ability), now);
        self.arrivals
            .retain(|(a, _)| (a.caster, a.ability) != (caster, ability));
    }

    /// The held landing that `a` brings.
    fn brought_by(&self, a: &Arrival, use_at: Option<f32>) -> Option<usize> {
        if let Some(blow) = a.blow {
            let same =
                |f: &dyn Fn(Blow) -> bool| self.held.iter().position(|h| h.blow.is_some_and(f));
            // A script that shoots more often than it takes results launches
            // several bolts for one blow. The later ones bring the later blows.
            return same(&|b| b == blow).or_else(|| same(&|b| b.event == blow.event));
        }
        self.held.iter().position(|h| {
            a.caster == h.by
                && a.ability == h.ability
                && h.hits(a.target)
                && use_at.is_none_or(|at| h.born.is_some_and(|born| born < at))
        })
    }

    /// Lets go of the landings whose projectile has landed, timed out, or
    /// will never come, at app time `now`. `landed` are the projectiles that
    /// ended since the last call, one for each shot. `waits` says whether a
    /// landing still has a projectile coming: one in flight, or one that a
    /// script has yet to launch.
    pub fn release_arrivals(
        &mut self,
        now: f32,
        landed: &[Arrival],
        mut waits: impl FnMut(&HeldHit) -> bool,
    ) -> Vec<HeldHit> {
        let mut out = Vec::new();
        self.arrivals.retain(|(_, at)| now - at <= ARRIVAL_KEEP);
        let kept = std::mem::take(&mut self.arrivals);
        let fresh = landed.iter().map(|a| (*a, now));
        for (a, at) in kept.into_iter().chain(fresh) {
            // The projectile of an earlier use lets go of that use's landings
            // only.
            let use_at = self
                .uses
                .get(&(a.caster, a.ability))
                .copied()
                .filter(|used| a.left_at < used - SAME_USE);
            if let Some(i) = self.brought_by(&a, use_at) {
                let h = self.release(i, now);
                out.push(h);
            } else if a.blow.is_none() && use_at.is_none() {
                self.arrivals.push((a, at));
            }
        }
        let mut i = 0;
        while i < self.held.len() {
            let h = &mut self.held[i];
            // The scripts of a numbered blow start after this has run, so the
            // first frame cannot tell whether they launch anything.
            let new = h.born.is_none() && h.blow.is_some();
            let born = *h.born.get_or_insert(now);
            if !new && (now - born >= HELD_LIMIT || !waits(h)) {
                let h = self.release(i, now);
                out.push(h);
            } else {
                i += 1;
            }
        }
        out
    }

    fn release(&mut self, i: usize, now: f32) -> HeldHit {
        let h = self.held.remove(i);
        self.released_events.extend(h.events.iter().cloned());
        if let Some(blow) = h.blow {
            for later in &mut self.held {
                if later.blow.is_some_and(|b| b.event == blow.event) {
                    later.born = later.born.map(|_| now);
                }
            }
        }
        h
    }
}

/// A released landing's reactions play at once: the projectile has already
/// reached the body, so the attacker's blow no longer times them.
pub fn reaction_now(wait: Wait<EntityId>) -> Wait<EntityId> {
    match wait {
        Wait::Strike(_) | Wait::Before(..) => Wait::Seconds(0.0),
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
            periodic: false,
        }
    }

    /// A bolt that left at `left_at` and whose blow is not known.
    fn landed(target: EntityId, left_at: f32) -> Arrival {
        Arrival {
            caster: A,
            ability: BOLT,
            target: Some(target),
            blow: None,
            left_at,
        }
    }

    /// The landings of one step, with every blow numbered.
    fn ranged(events: &[Event]) -> Vec<HeldHit> {
        let blows = number_blows(events, |_| true);
        split_events(events, &blows, |_| true).1
    }

    /// The landings of one step, without numbers.
    fn plain(events: &[Event]) -> Vec<HeldHit> {
        split_events(events, &[], |_| true).1
    }

    fn amounts(out: &[HeldHit]) -> Vec<i64> {
        out.iter()
            .flat_map(|h| &h.events)
            .filter_map(|e| match *e {
                Event::Hit { amount, .. } => Some(amount as i64),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn only_carried_landings_are_held() {
        let events = vec![
            hit(A, B, BOLT, 100),
            hit(A, B, SLASH, 50),
            hit(A, C, BOLT, 30),
            Event::Died { who: B },
        ];
        let (now, held) = split_events(&events, &[], |a| a == BOLT);
        assert_eq!(now, vec![hit(A, B, SLASH, 50)]);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].targets, vec![B, C]);
        // The death waits with the bolt that did damage to B.
        assert_eq!(held[0].events.last(), Some(&Event::Died { who: B }));
    }

    #[test]
    fn a_hit_waits_for_its_projectile_and_goes_when_it_lands() {
        let mut hits = HeldHits::default();
        let held = plain(&[hit(A, B, BOLT, 100)]);
        hits.hold(500, held[0].clone());
        assert!(hits.is_held(500, &hit(A, B, BOLT, 100)));
        // The bolt is still flying.
        assert!(hits.release_arrivals(1.0, &[], |_| true).is_empty());
        assert!(hits.release_arrivals(1.4, &[], |_| true).is_empty());
        // It lands.
        let out = hits.release_arrivals(1.5, &[landed(B, 1.0)], |_| true);
        assert_eq!(out.len(), 1);
        assert_eq!(hits.drain_released_events(), vec![hit(A, B, BOLT, 100)]);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_bolt_that_lands_first_lets_its_hit_go_at_once() {
        let mut hits = HeldHits::default();
        assert!(
            hits.release_arrivals(1.0, &[landed(B, 0.5)], |_| true)
                .is_empty()
        );
        let held = plain(&[hit(A, B, BOLT, 100)]);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release_arrivals(1.2, &[], |_| true).len(), 1);
    }

    #[test]
    fn an_arrival_at_another_target_does_not_free_the_hit() {
        let mut hits = HeldHits::default();
        let held = plain(&[hit(A, B, BOLT, 100)]);
        hits.hold(500, held[0].clone());
        assert!(
            hits.release_arrivals(1.0, &[landed(C, 0.5)], |_| true)
                .is_empty()
        );
    }

    #[test]
    fn landings_go_oldest_first() {
        let mut hits = HeldHits::default();
        let first = plain(&[hit(A, B, BOLT, 1)]);
        let second = plain(&[hit(A, B, BOLT, 2)]);
        hits.hold(500, first[0].clone());
        hits.hold(600, second[0].clone());
        let out = hits.release_arrivals(1.0, &[landed(B, 0.5)], |_| true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].events, vec![hit(A, B, BOLT, 1)]);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn a_hit_with_no_projectile_coming_goes_at_once_and_none_waits_past_the_limit() {
        let mut hits = HeldHits::default();
        let held = plain(&[hit(A, B, BOLT, 100)]);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release_arrivals(1.0, &[], |_| false).len(), 1);

        hits.hold(700, held[0].clone());
        assert!(hits.release_arrivals(1.0, &[], |_| true).is_empty());
        assert!(
            hits.release_arrivals(1.0 + HELD_LIMIT - 0.1, &[], |_| true)
                .is_empty()
        );
        assert_eq!(
            hits.release_arrivals(1.0 + HELD_LIMIT, &[], |_| true).len(),
            1
        );
    }

    #[test]
    fn a_rewound_sim_clock_drops_held_hits() {
        let mut hits = HeldHits::default();
        hits.sim_step(5_000);
        let held = plain(&[hit(A, B, BOLT, 100)]);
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
        assert!(matches!(reaction_now(Wait::Before(A, 0.3)), Wait::Seconds(s) if s == 0.0));
        assert!(matches!(reaction_now(Wait::Seconds(0.4)), Wait::Seconds(s) if s == 0.4));
    }

    #[test]
    fn seven_bolts_let_go_of_seven_equal_blows_in_order() {
        let events = vec![hit(A, B, BOLT, 5); 7];
        let held = ranged(&events);
        assert_eq!(held.len(), 7);
        let event = held[0].blow.unwrap().event;
        for (i, h) in held.iter().enumerate() {
            let blow = Blow {
                event,
                index: i as u16,
                of: 7,
            };
            assert_eq!(h.blow, Some(blow));
            assert!((0..7).all(|at| h.holds_event(at) == (at == i)));
        }
        let blows: Vec<Blow> = held.iter().filter_map(|h| h.blow).collect();
        let mut hits = HeldHits::default();
        for h in held {
            hits.hold(500, h);
        }
        assert!(hits.release_arrivals(1.0, &[], |_| false).is_empty());
        for (i, blow) in blows.iter().enumerate() {
            let bolt = Arrival {
                blow: Some(*blow),
                ..landed(B, 1.0)
            };
            let out = hits.release_arrivals(1.1 + i as f32 * 0.1, &[bolt], |_| true);
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].blow, Some(*blow));
        }
        assert!(hits.is_empty() && !hits.has_arrivals());
    }

    #[test]
    fn the_last_bolt_lets_go_of_the_blows_that_have_none() {
        let events: Vec<Event> = (1..=4).map(|n| hit(A, B, BOLT, n)).collect();
        let mut hits = HeldHits::default();
        let held = ranged(&events);
        let first = held[0].blow;
        for h in held {
            hits.hold(500, h);
        }
        // Both bolts of a script that takes no results carry the first blow.
        let bolt = Arrival {
            blow: first,
            ..landed(B, 1.0)
        };
        assert!(hits.release_arrivals(1.0, &[], |_| true).is_empty());
        assert_eq!(amounts(&hits.release_arrivals(1.2, &[bolt], |_| true)), [1]);
        let out = hits.release_arrivals(1.4, &[bolt], |_| false);
        assert_eq!(amounts(&out), [2, 3, 4]);
    }

    #[test]
    fn a_left_over_bolt_never_frees_a_later_use() {
        let mut hits = HeldHits::default();
        hits.new_use(1.0, A, BOLT);
        // One bolt landed with nothing to bring, and one is still in the air.
        assert!(
            hits.release_arrivals(1.5, &[landed(B, 1.1)], |_| true)
                .is_empty()
        );
        assert!(hits.has_arrivals());
        hits.new_use(2.0, A, BOLT);
        assert!(!hits.has_arrivals());
        for h in ranged(&[hit(A, B, BOLT, 1)]) {
            hits.hold(500, h);
        }
        assert!(hits.release_arrivals(2.0, &[], |_| true).is_empty());
        assert!(
            hits.release_arrivals(2.1, &[landed(B, 1.9)], |_| true)
                .is_empty()
        );
        assert!(!hits.has_arrivals());
        // The later use's own bolt brings it.
        assert_eq!(
            hits.release_arrivals(2.4, &[landed(B, 2.1)], |_| true)
                .len(),
            1
        );
    }

    #[test]
    fn a_bolt_of_one_event_leaves_other_events_alone() {
        let mut hits = HeldHits::default();
        let old = ranged(&[hit(A, B, BOLT, 1)]).remove(0);
        let bolt = Arrival {
            blow: old.blow,
            ..landed(B, 0.5)
        };
        hits.hold(500, ranged(&[hit(A, B, BOLT, 2)]).remove(0));
        assert!(hits.release_arrivals(1.0, &[bolt], |_| true).is_empty());
        assert!(!hits.has_arrivals());
    }

    #[test]
    fn a_death_and_a_stun_wait_with_their_blow() {
        let stun = Event::Slowed {
            who: B,
            by: A,
            ability: BOLT,
            percent: 50,
            until: 9_000,
        };
        let events = [
            stun.clone(),
            hit(A, B, BOLT, 1),
            hit(A, B, BOLT, 2),
            Event::Died { who: B },
        ];
        let blows = number_blows(&events, |_| true);
        let (now, held) = split_events(&events, &blows, |_| true);
        assert!(now.is_empty());
        assert_eq!(held.len(), 2);
        assert_eq!(held[0].events, [stun, hit(A, B, BOLT, 1)]);
        assert_eq!(held[1].events[1], Event::Died { who: B });
        assert!(held[1].holds_event(3));
    }
}
