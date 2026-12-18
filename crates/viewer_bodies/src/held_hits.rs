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

use crate::driven::{Ask, Asks, CombatSoundEvent, CombatSoundQueue, Wait};
use crate::fx::{FxAppearances, FxCue, FxCues};
use crate::projectile_oracle::{ProjectileOracle, ProjectileTriggerEvent};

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
    /// will never come, at app time `now`. `landed` are the projectiles that
    /// collided or timed out since the last call. `waits` says whether a use
    /// of a caster's ability still has a projectile coming at a target: one
    /// in flight, or one its scripts have yet to launch.
    pub fn release(
        &mut self,
        now: f32,
        landed: &[ProjectileTriggerEvent],
        mut waits: impl FnMut(EntityId, AbilityId, &[EntityId]) -> bool,
    ) -> Vec<HeldHit> {
        for ev in landed {
            self.arrivals.push(Arrival {
                caster: ev.caster,
                ability: ev.ability,
                target: ev.target,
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

/// Lets go of the held hits whose projectile landed this frame: their hit
/// scripts start, their bodies react and their damage numbers show. Runs
/// before [`crate::fx::spawn_fx`] and the bodies, so all three start in the
/// frame the projectile lands.
pub fn release_held_hits(
    time: Res<Time>,
    mut hits: ResMut<HeldHits>,
    mut oracle: ResMut<ProjectileOracle>,
    appearances: Res<FxAppearances>,
    mut cues: ResMut<FxCues>,
    mut asks: ResMut<Asks>,
    mut sounds: ResMut<CombatSoundQueue>,
) {
    let landed = oracle.drain_impacts();
    if hits.is_empty() && hits.arrivals.is_empty() && landed.is_empty() {
        return;
    }
    let now = time.elapsed_secs();
    let out = hits.release(now, &landed, |by, ability, targets| {
        appearances.awaits_projectile(now, by, ability)
            || targets
                .iter()
                .any(|t| oracle.has_active_for(by, *t, ability))
    });
    for h in out {
        cues.0.extend(h.cues);
        sounds.0.extend(h.sounds);
        asks.0.extend(
            h.asks
                .into_iter()
                .map(|(who, ask, wait)| (who, ask, reaction_now(wait))),
        );
    }
}

/// A released landing's reactions play at once: the projectile has already
/// reached the body, so the attacker's blow no longer times them.
pub fn reaction_now(wait: Wait<EntityId>) -> Wait<EntityId> {
    match wait {
        Wait::Strike(_) | Wait::Meet(_) => Wait::Seconds(0.0),
        w => w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectile_oracle::ProjectileTriggerKind;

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

    fn landed(target: EntityId, kind: ProjectileTriggerKind) -> ProjectileTriggerEvent {
        ProjectileTriggerEvent {
            tx_id: crate::projectile_oracle::ProjectileTransactionId(1),
            kind,
            caster: A,
            target: Some(target),
            ability: BOLT,
            projectile_name: String::new(),
            position: Vec3::ZERO,
        }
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
        assert!(hits.release(1.0, &[], |_, _, _| true).is_empty());
        assert!(hits.release(1.4, &[], |_, _, _| true).is_empty());
        // It lands.
        let out = hits.release(
            1.5,
            &[landed(B, ProjectileTriggerKind::Collide)],
            |_, _, _| true,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(hits.drain_released_events(), vec![hit(A, B, BOLT, 100)]);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_bolt_that_lands_first_lets_its_hit_go_at_once() {
        let mut hits = HeldHits::default();
        assert!(
            hits.release(
                1.0,
                &[landed(B, ProjectileTriggerKind::Timeout)],
                |_, _, _| true
            )
            .is_empty()
        );
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release(1.2, &[], |_, _, _| true).len(), 1);
    }

    #[test]
    fn an_arrival_at_another_target_does_not_free_the_hit() {
        let mut hits = HeldHits::default();
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert!(
            hits.release(
                1.0,
                &[landed(C, ProjectileTriggerKind::Collide)],
                |_, _, _| true
            )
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
        let out = hits.release(
            1.0,
            &[landed(B, ProjectileTriggerKind::Collide)],
            |_, _, _| true,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].events, vec![hit(A, B, BOLT, 1)]);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn a_hit_with_no_projectile_coming_goes_at_once_and_none_waits_past_the_limit() {
        let mut hits = HeldHits::default();
        let (_, held) = split_events(&[hit(A, B, BOLT, 100)], |_| true);
        hits.hold(500, held[0].clone());
        assert_eq!(hits.release(1.0, &[], |_, _, _| false).len(), 1);

        hits.hold(700, held[0].clone());
        assert!(hits.release(1.0, &[], |_, _, _| true).is_empty());
        assert!(
            hits.release(1.0 + HELD_LIMIT - 0.1, &[], |_, _, _| true)
                .is_empty()
        );
        assert_eq!(hits.release(1.0 + HELD_LIMIT, &[], |_, _, _| true).len(), 1);
    }

    /// The sim lands a bolt 300 ms after its use, and the visual bolt
    /// takes 0.5 seconds. The hit shows on the frame the visual bolt
    /// collides, not when the sim lands it.
    #[test]
    fn flight_impact_matches_oracle_transaction() {
        use crate::projectile_oracle::ProjectileOracle;
        let mut w = sim::World::default();
        let mut bolt = sim::AbilityDef::instant(BOLT, 100, 3_000);
        bolt.travel = Some(sim::Travel {
            ms: 300,
            cm_per_s: 0,
        });
        w.abilities = vec![bolt];
        w.units.push(sim::Unit::new(A, 100_000, [0, 0, 0], false));
        w.units
            .push(sim::Unit::new(B, 100_000, [1_000, 0, 0], true));
        let mut oracle = ProjectileOracle::default();
        let mut hits = HeldHits::default();
        // The visual bolt flies 10 m at 20 m/s.
        oracle.register(
            A,
            Some(B),
            BOLT,
            "bolt",
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            20.0,
            0.0,
            5.0,
        );
        let dt = sim::TICK as f32 / 1000.0;
        let mut landed_sim = None;
        let mut shown = None;
        for tick in 0..40 {
            let intents = if tick == 0 {
                vec![(
                    A,
                    play::Intent::Use {
                        ability: BOLT,
                        aim: play::Aim::Target(B),
                    },
                )]
            } else {
                Vec::new()
            };
            w.step(&intents);
            let (_, held) = split_events(&w.events, |a| a == BOLT);
            for h in held {
                landed_sim.get_or_insert(tick);
                hits.hold(w.now, h);
            }
            oracle.step(dt, |_| None);
            let _ = oracle.drain_events();
            let landed = oracle.drain_impacts();
            let now = tick as f32 * dt;
            let out = hits.release(now, &landed, |by, ability, targets| {
                targets
                    .iter()
                    .any(|t| oracle.has_active_for(by, *t, ability))
            });
            if !out.is_empty() {
                assert!(
                    out[0]
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::Hit { on, .. } if *on == B))
                );
                assert!(
                    landed
                        .iter()
                        .any(|l| l.kind == ProjectileTriggerKind::Collide),
                    "the hit shows on the bolt's collision"
                );
                shown = Some(tick);
                break;
            }
        }
        let (landed_sim, shown) = (
            landed_sim.expect("the sim landed the bolt"),
            shown.expect("the hit showed"),
        );
        assert!(
            landed_sim < shown,
            "the sim lands first ({landed_sim}), the hit shows later ({shown})"
        );
        // 0.5 s of flight at 25 ms a step.
        assert!((19..=21).contains(&shown), "shown at step {shown}");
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
        assert!(matches!(reaction_now(Wait::Meet(A)), Wait::Seconds(s) if s == 0.0));
        assert!(matches!(reaction_now(Wait::Seconds(0.4)), Wait::Seconds(s) if s == 0.4));
    }
}
