//! Where the blaster bolts meet the bodies, and which bodies they jolt.
//!
//! The sim settles a shot before its bolt is drawn at the target. A bolt that a
//! hit script launched carries its own result. A bolt that left with the use
//! does not, so the results of each use are kept here in order, and its bolts
//! take them as they arrive. A bolt that the target defended, blocked or
//! resisted touches nobody.
//!
//! The results also say which blow killed its target. One bolt of the use brings
//! that blow. A bolt that carries the number of its blow is the one with the
//! killing blow's number. Of the bolts without a number, it is the last one that
//! lands.

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::{AbilityDef, Event, resolve::Attack};
use swtor_combat_data::appearance_script::EffResult;
use swtor_prep::combat::Ms;
use viewer::Game;
use viewer::options::Gameplay;
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::{Driven, body_weapon_slots};
use viewer_bodies::fx::{Blow, FxId};

use crate::blaster_marks::MarkSize;
use crate::body_marks::{Bodies, RANGE};
use crate::projectile_oracle::{FlightEnd, ProjectileOracle, ProjectileTriggerEvent};
use crate::skin_hit::{SkinHit, skin_hit};

/// How long the results of a use count for its bolts.
const KEEPS: Ms = 3_000;
/// How long a bolt that arrives before its result waits for it.
const WAITS: Ms = 400;
/// How much later than its bolt a step of the sim can be and still be the one
/// that fired it, because a frame's step and its bolts share no clock.
const SAME_MOMENT: Ms = 60;
/// How far before its end the search follows a bolt's line, in metres. A bolt
/// flies to a bone, so its last step can begin inside the body. The hull of a
/// large droid is several metres in front of its bones.
pub(crate) const LINE: f32 = 6.0;
/// The same for a bolt that was drawn at a place on the skin. An arm before that
/// place does not take the jolt.
const SKIN_LINE: f32 = 0.25;

/// How long the player holds a charge at least for a charged heavy attack, in
/// milliseconds. The charge starts 250 ms after the press and is full 1,400 ms
/// after the press, so a full one lasts 1,150 ms. The limit is a little lower
/// because the fight's clock moves in steps.
const CHARGED: Ms = 1_100;
/// How long the player's basic attacks are kept. No projectile flies longer.
const KEEPS_USES: Ms = 5_000;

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
    /// When it left the gun, on the sim's clock, for every attack.
    fired: Ms,
    /// The number of its shot, which a bolt and its trail share. 0 for none.
    number: u64,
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
    /// It brought the blow that killed the body.
    pub kills: bool,
    /// How large its mark is.
    pub size: MarkSize,
}

/// The results of one step of the sim for one attack on one target.
struct Step {
    at: Ms,
    results: VecDeque<EffResult>,
    /// How many blows the step had.
    blows: u16,
    /// Which of them killed the target, counted from 0 as [`Blow::index`] is. A
    /// bolt that brings it takes it away.
    kill: Option<u16>,
}

/// A landed bolt that hit.
struct Hit {
    bolt: Landed,
    result: EffResult,
    /// It brings the blow that killed the target.
    kills: bool,
}

/// The results of the latest attacks, and the bolts that landed.
#[derive(Resource, Default)]
pub struct BoltHits {
    /// The results of each step of the sim that had any, the oldest first.
    results: HashMap<Shot, VecDeque<Step>>,
    landed: Vec<Landed>,
    /// When the player began to charge the attack that is held now.
    charging: Option<Ms>,
    /// When the player used the basic attack of late, and whether it was a
    /// charged heavy attack.
    basics: VecDeque<(Ms, bool)>,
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

/// Whether an ability fires the gun, so that its bolts burn. Grenades and Force
/// powers fly too, and burn no hole.
///
/// The game counts a few shots as tech attacks, such as Snipe and Charged Burst.
/// Their damage changes the weapon's damage by a share, and that of a grenade, a
/// dart or a missile does not.
pub(crate) fn fires_gun(def: &AbilityDef) -> bool {
    match def.attack {
        Attack::Ranged => true,
        Attack::Tech => def
            .formula
            .is_some_and(|f| f.amount_modifier > -1.0 && f.amount_modifier != 0.0),
        _ => false,
    }
}

/// When a projectile left that has flown for `age` seconds.
pub(crate) fn left_at(now: Ms, age: f32) -> Ms {
    now.saturating_sub((age.max(0.0) * 1_000.0) as Ms)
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
            steps.retain(|step| now < step.at + KEEPS);
            !steps.is_empty()
        });
        // The attack that did the last damage to each unit in this step, and which
        // of its blows that was.
        let mut last: HashMap<EntityId, Option<(Shot, u16)>> = HashMap::new();
        for e in events {
            let (by, on, ability, result) = match *e {
                Event::Hit {
                    on, periodic: true, ..
                } => {
                    last.insert(on, None);
                    continue;
                }
                Event::Died { who } => {
                    if let Some((shot, blow)) = last.remove(&who).flatten()
                        && let Some(step) = self.results.get_mut(&shot).and_then(VecDeque::back_mut)
                    {
                        step.kill = Some(blow);
                    }
                    continue;
                }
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
            if steps.back().is_none_or(|step| step.at != now) {
                steps.push_back(Step {
                    at: now,
                    results: VecDeque::new(),
                    blows: 0,
                    kill: None,
                });
            }
            let Some(step) = steps.back_mut() else {
                continue;
            };
            step.results.push_back(result);
            let blow = step.blows;
            step.blows = blow.saturating_add(1);
            // A blocked blow does some damage, so it can kill. It leaves no mark.
            match e {
                Event::Hit { .. } => last.insert(on, Some(((by, on, ability), blow))),
                Event::Blocked { .. } => last.insert(on, None),
                _ => None,
            };
        }
    }

    /// Notes the player's basic attacks of a step, and which of them were charged.
    /// `charging` is when the charge began that is held after the step.
    fn note_charge(&mut self, events: &[Event], now: Ms, basic: AbilityId, charging: Option<Ms>) {
        let held = std::mem::replace(&mut self.charging, charging);
        self.basics.retain(|(at, _)| now < *at + KEEPS_USES);
        for e in events {
            if matches!(*e, Event::Used { by, ability, .. } if by == viewer::PLAYER && ability == basic)
            {
                let charged = held.is_some_and(|since| now >= since + CHARGED);
                self.basics.push_back((now, charged));
            }
            // A charged attack fires all its shots at once, so one that is asked
            // for by itself was not charged.
            if matches!(*e, Event::Shot { by, ability, .. } if by == viewer::PLAYER && ability == basic)
            {
                self.basics.push_back((now, false));
            }
        }
    }

    /// Whether the player's basic attack that left at `fired` was a charged one.
    fn charged(&self, fired: Ms) -> bool {
        self.basics
            .iter()
            .rev()
            .find(|(at, _)| *at <= fired + SAME_MOMENT)
            .is_some_and(|(_, charged)| *charged)
    }

    /// How large the marks of a shot are that `by` fired with `ability` at the
    /// time `fired`.
    pub(crate) fn mark_size(
        &self,
        game: &Game,
        by: EntityId,
        ability: AbilityId,
        fired: Ms,
    ) -> MarkSize {
        let charged = by == viewer::PLAYER && ability == game.basic && self.charged(fired);
        MarkSize::of(&body_weapon_slots(by), game.world.ability(ability), charged)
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
                    && game.world.ability(ev.ability).is_some_and(fires_gun)
            };
            if ev.projectile_name == crate::blaster::BATCHED_BOLT || gun() {
                let fired = left_at(game.world.now, ev.age);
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
                        .then_some(fired),
                    fired,
                    number: ev.shot.number,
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

    /// The landed bolts that hit, each with its result. `flying` says whether
    /// another bolt of the same attack on the same target is still in the air.
    fn take(&mut self, now: Ms, flying: impl Fn(&Landed) -> bool) -> Vec<Hit> {
        let mut out = Vec::new();
        let landed = std::mem::take(&mut self.landed);
        for (i, bolt) in landed.iter().enumerate() {
            // A bolt belongs to the latest step before it left. The next tick of
            // a channel can come while it is still in the air.
            let mut step = self.results.get_mut(&bolt.shot).and_then(|steps| {
                let i = match bolt.left {
                    Some(at) => steps
                        .iter()
                        .rposition(|step| step.at <= at + SAME_MOMENT)
                        .unwrap_or(0),
                    None => steps.len().checked_sub(1)?,
                };
                steps.get_mut(i)
            });
            let result = bolt.result.or_else(|| {
                let left = &mut step.as_mut()?.results;
                // A use can fire more bolts than it has results. The last
                // result counts for the rest.
                if left.len() > 1 {
                    left.pop_front()
                } else {
                    left.front().copied()
                }
            });
            // The fight decides nothing about a body that is not its target, so a
            // shot drawn there without a result shows a hit.
            let astray = bolt.on != bolt.shot.1 || bolt.free;
            let Some(result) = result.or(astray.then_some(EffResult::OK)) else {
                if now < bolt.since + WAITS {
                    self.landed.push(bolt.clone());
                }
                continue;
            };
            if !hits(result) {
                continue;
            }
            let more = || {
                let another =
                    |b: &Landed| b.shot == bolt.shot && (b.number == 0 || b.number != bolt.number);
                landed[i + 1..].iter().any(another) || flying(bolt)
            };
            let kills = !astray
                && step.is_some_and(|step| {
                    let brings = step.kill.is_some_and(|kill| match bolt.blow {
                        Some(blow) => blow.index == kill,
                        None => !more(),
                    });
                    if brings {
                        step.kill = None;
                    }
                    brings
                });
            out.push(Hit {
                bolt: bolt.clone(),
                result,
                kills,
            });
        }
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
    let world = &game.world;
    bolts.note(&world.events, now);
    let charging = world
        .unit(viewer::PLAYER)
        .and_then(|u| u.heavy_charge_started_at);
    bolts.note_charge(&world.events, now, game.basic, charging);
}

/// Finds where this frame's bolts hit, and jolts the bodies there when the
/// player wants that. A dead body is not jolted, but it has a contact too.
///
/// The bolts landed at the end of the last frame, and the joints have not moved
/// since. The search therefore reads the pose in which the bolt was drawn at the
/// body.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn jolt_bodies(
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut bolts: ResMut<BoltHits>,
    meshes: Res<Assets<Mesh>>,
    skinned: Query<(Entity, &FxId, &SkinnedBody)>,
    camera: Query<&GlobalTransform, With<viewer::MainCamera>>,
    oracle: Option<Res<ProjectileOracle>>,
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
    let flying = |bolt: &Landed| {
        oracle.as_ref().is_some_and(|oracle| {
            oracle.in_flight().any(|p| {
                (p.caster, p.target, p.ability) == (bolt.shot.0, Some(bolt.shot.1), bolt.shot.2)
                    && (p.shot.number == 0 || p.shot.number != bolt.number)
                    && !p.shot.returning
                    && p.free.is_none()
            })
        })
    };
    for hit in bolts.take(game.world.now, flying) {
        let Hit {
            bolt,
            result,
            kills,
        } = hit;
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
            let size = bolts.mark_size(&game, by, ability, bolt.fired);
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
                kills,
                size,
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
            fired: since,
            number: 0,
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
            assert_eq!(bolts.take(at, |_| false).len(), 1);
        }
        bolts.note(&[blocked()], 2_000);
        bolts.landed.push(bolt(2_200));
        assert!(bolts.take(2_200, |_| false).is_empty());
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
            taken.push(bolts.take(at, |_| false).len());
        }
        assert_eq!(taken, [1, 0, 1]);
        // A bolt with a result of its own does not ask what the others did.
        for (result, hits) in [(EffResult::MISS, 0), (EffResult::CRIT, 1)] {
            bolts.landed.push(Landed {
                result: Some(result),
                ..bolt(1_400)
            });
            assert_eq!(bolts.take(1_400, |_| false).len(), hits);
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
            assert_eq!(bolts.take(2_400, |_| false).len(), hits);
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
            assert_eq!(
                bolts.take(1_000, |_| false).len(),
                usize::from(reaches),
                "{result:?}"
            );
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
        assert!(bolts.take(1_100, |_| false).is_empty());
        bolts.note(&[hit()], 1_200);
        assert_eq!(bolts.take(1_200, |_| false).len(), 1);
        // Without a result it is forgotten, and an old result does not count.
        bolts.note(&[], 1_200 + KEEPS);
        bolts.landed.push(bolt(5_000));
        assert!(bolts.take(5_000 + WAITS, |_| false).is_empty());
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
            let taken = bolts.take(1_000, |_| false);
            assert_eq!(taken.len(), usize::from(reaches), "{result:?}");
            assert!(
                taken
                    .iter()
                    .all(|hit| hit.bolt.on == BYSTANDER && !hit.kills)
            );
        }
        // Without a target the fight never gives a result.
        let mut bolts = BoltHits::default();
        bolts.landed.push(Landed {
            free: true,
            ..bolt(1_000)
        });
        assert_eq!(bolts.take(1_000, |_| false).len(), 1);
    }

    fn died() -> Event {
        Event::Died { who: FOE }
    }

    /// Which of these bolts, which land in turn, brings the killing blow.
    fn killers(bolts: &mut BoltHits, landed: Vec<Landed>) -> Vec<bool> {
        let count = landed.len();
        (0..count)
            .zip(landed)
            .map(|(i, bolt)| {
                bolts.landed.push(bolt);
                let taken = bolts.take(1_300, |_| i + 1 < count);
                taken.first().is_some_and(|hit| hit.kills)
            })
            .collect()
    }

    #[test]
    fn the_last_bolt_of_a_burst_that_kills_brings_the_killing_blow() {
        // Three results and four bolts, and more results than bolts.
        for bolt_count in [4, 2] {
            let mut bolts = BoltHits::default();
            bolts.note(&[hit(), hit(), hit(), died()], 1_000);
            let mut expected = vec![false; bolt_count];
            expected[bolt_count - 1] = true;
            let landed = vec![bolt(1_010); bolt_count];
            assert_eq!(killers(&mut bolts, landed), expected);
            // A later bolt at the dead body brings no killing blow.
            assert_eq!(killers(&mut bolts, vec![bolt(1_020)]), [false]);
        }
        // Bolts that land in one frame.
        let mut bolts = BoltHits::default();
        bolts.note(&[hit(), hit(), died()], 1_000);
        bolts.landed = vec![bolt(1_010); 3];
        let kills: Vec<bool> = bolts
            .take(1_300, |_| false)
            .iter()
            .map(|hit| hit.kills)
            .collect();
        assert_eq!(kills, [false, false, true]);
    }

    #[test]
    fn a_bolt_with_a_number_kills_only_with_the_killing_blow() {
        let numbered = |index, left| Landed {
            result: Some(EffResult::OK),
            blow: Some(Blow {
                event: 1,
                index,
                of: 2,
            }),
            left: Some(left),
            ..bolt(1_300)
        };
        let mut bolts = BoltHits::default();
        // The first tick of a channel kills nobody, and the second one does.
        bolts.note(&[hit(), hit()], 500);
        bolts.note(&[hit(), hit(), died()], 1_000);
        let landed = vec![
            numbered(1, 510),
            numbered(0, 1_010),
            numbered(1, 1_010),
            numbered(1, 1_020),
        ];
        assert_eq!(killers(&mut bolts, landed), [false, false, true, false]);
    }

    #[test]
    fn no_bolt_kills_when_something_else_did_the_last_damage() {
        let bleed = || Event::Hit {
            by: GUNNER,
            on: FOE,
            ability: SHOT,
            amount: 100,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: true,
        };
        for events in [
            vec![hit()],
            vec![hit(), bleed(), died()],
            vec![hit(), blocked(), died()],
            vec![died()],
        ] {
            let mut bolts = BoltHits::default();
            bolts.note(&events, 1_000);
            assert_eq!(
                killers(&mut bolts, vec![bolt(1_010)]),
                [false],
                "{events:?}"
            );
        }
    }

    #[test]
    fn only_a_full_charge_makes_the_basic_attack_a_heavy_one() {
        let used = |by| Event::Used {
            by,
            ability: SHOT,
            at: 0,
        };
        let me = viewer::PLAYER;
        let mut bolts = BoltHits::default();
        bolts.note_charge(&[], 1_000, SHOT, Some(1_000));
        bolts.note_charge(&[], 2_100, SHOT, Some(1_000));
        bolts.note_charge(&[used(me)], 2_150, SHOT, None);
        assert!(!bolts.charged(1_500), "it left before the attack");
        assert!(bolts.charged(2_150) && bolts.charged(2_600));
        // A light attack follows, and then a charge that was let go early.
        bolts.note_charge(&[used(me)], 3_100, SHOT, None);
        assert!(bolts.charged(2_600) && !bolts.charged(3_200));
        // A shot that was asked for by itself is never a charged one.
        let mut split = BoltHits::default();
        split.note_charge(&[], 1_000, SHOT, Some(1_000));
        let shot = Event::Shot {
            by: me,
            ability: SHOT,
            number: 1,
        };
        split.note_charge(&[shot], 2_150, SHOT, None);
        assert!(!split.charged(2_150));
        bolts.note_charge(&[], 3_500, SHOT, Some(3_500));
        bolts.note_charge(&[used(me)], 3_900, SHOT, None);
        assert!(!bolts.charged(3_900));
    }

    #[test]
    fn a_tech_attack_fires_the_gun_only_when_it_scales_the_weapon() {
        let mut def = AbilityDef::instant(SHOT, 100, 3_000);
        def.attack = Attack::Ranged;
        assert!(fires_gun(&def));
        def.attack = Attack::Tech;
        assert!(!fires_gun(&def));
        // Snipe has 0.16 in the game's data, and a grenade has 0.
        for (amount_modifier, fires) in [(0.16, true), (0.0, false), (-1.0, false)] {
            def.formula = Some(sim::DamageFormula {
                coefficient: 1.74,
                share: (0.0, 0.0),
                amount_modifier,
                standard_health: 0.0,
                weapon: (0.0, 0.0),
                percent: 100,
            });
            assert_eq!(fires_gun(&def), fires, "{amount_modifier}");
        }
        def.attack = Attack::Force;
        assert!(!fires_gun(&def));
    }
}
