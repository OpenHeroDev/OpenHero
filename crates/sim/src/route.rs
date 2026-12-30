//! Walking routes around obstacles. A unit walks straight at where it is
//! going until something is in the way: the line of sight is blocked, or it
//! stops getting anywhere. It then asks the world's route finder for a way
//! around, keeps walking as before until the answer comes, and follows it.

use crate::{EntityId, Ms, TICK, World, dist2};
use std::fmt;
use std::sync::Arc;

/// Finds walkable routes between two sim positions, in centimetres. The
/// viewer supplies one backed by the area's collision. A search can take
/// longer than a step, so asking and answering are separate.
pub trait Routes: Send + Sync {
    /// Starts a search for `who`. `false` when it can't take one now.
    fn request(&self, who: EntityId, from: [i32; 3], to: [i32; 3]) -> bool;
    /// The finished search for `who`, once: its points in order, or `None`
    /// inside when there is no way.
    fn take(&self, who: EntityId) -> Option<Option<Vec<[i32; 3]>>>;
}

/// The route finder on a `World`; clones share the same one.
#[derive(Clone)]
pub struct RouteHook(Arc<dyn Routes>);

impl RouteHook {
    pub fn new(routes: impl Routes + 'static) -> Self {
        RouteHook(Arc::new(routes))
    }
}

impl fmt::Debug for RouteHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RouteHook")
    }
}

/// A point counts as reached from this near, in centimetres.
const REACHED_CM: i64 = 60;
/// A unit this far from its next point was moved, and drops the route.
const LOST_CM: i64 = 2_000;
/// The goal moved this far from where the route leads: ask again.
const DRIFT_CM: i64 = 300;
/// The goal is somewhere else altogether: drop the route.
const ELSEWHERE_CM: i64 = 1_000;
/// This many steps in a row at under half its speed, and a unit is stuck.
const STUCK_STEPS: u8 = 8;
/// The same while following a route, which is then dropped.
const ROUTE_STUCK_STEPS: u8 = 20;
const ASK_AGAIN_MS: Ms = 1_000;
const NO_WAY_MS: Ms = 4_000;
const ANSWER_TIMEOUT_MS: Ms = 5_000;

/// A unit's route and what it is waiting for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Route {
    points: Vec<[i32; 3]>,
    next: usize,
    goal: [i32; 3],
    /// It was stuck with a clear line to its goal, so a clear line does not
    /// end this route.
    past_obstacle: bool,
    /// When it asked, while no answer has come.
    asked_at: Option<Ms>,
    asked_goal: [i32; 3],
    retry_at: Ms,
    last_at: Ms,
    last_position: [i32; 3],
    slow_steps: u8,
}

fn flat2(a: [i32; 3], b: [i32; 3]) -> i64 {
    dist2([a[0], a[1], 0], [b[0], b[1], 0])
}

/// Where the unit should walk now to get from `from` to `to`, when it has a
/// route there. `None` is straight ahead. `blocked` is whether something
/// hides `to` from it, when the caller knows.
pub(crate) fn heading(
    w: &mut World,
    id: EntityId,
    from: [i32; 3],
    to: [i32; 3],
    blocked: Option<bool>,
    speed: i32,
) -> Option<[i32; 3]> {
    let hook = w.routes.clone()?;
    let now = w.now;
    let r = &mut w.unit_mut(id)?.route;

    let slow = r.last_at + TICK == now
        && flat2(from, r.last_position) * 4 < i64::from(speed).pow(2)
        && flat2(from, to) > REACHED_CM.pow(2);
    r.slow_steps = if slow {
        r.slow_steps.saturating_add(1)
    } else {
        0
    };
    r.last_at = now;
    r.last_position = from;

    if let Some(at) = r.asked_at {
        if let Some(answer) = hook.0.take(id) {
            r.asked_at = None;
            if let Some(points) = answer {
                // It walked on while the search ran, so it skips the points
                // it has already passed. The nearest point will not do: it
                // can lie on the far side of the wall.
                r.next = points
                    .windows(2)
                    .take_while(|p| dist2(from, p[1]) < dist2(p[0], p[1]))
                    .count();
                r.points = points;
                r.goal = r.asked_goal;
                r.slow_steps = 0;
            } else {
                r.retry_at = now + NO_WAY_MS;
            }
        } else if now > at + ANSWER_TIMEOUT_MS {
            r.asked_at = None;
        }
    }

    while r
        .points
        .get(r.next)
        .is_some_and(|p| flat2(from, *p) <= REACHED_CM.pow(2))
    {
        r.next += 1;
    }
    let drift = dist2(r.goal, to);
    let done = r
        .points
        .get(r.next)
        .is_none_or(|p| dist2(from, *p) > LOST_CM.pow(2));
    if done
        || drift > ELSEWHERE_CM.pow(2)
        || r.slow_steps >= ROUTE_STUCK_STEPS
        || (blocked == Some(false) && !r.past_obstacle)
    {
        r.points.clear();
        r.next = 0;
    }

    let stuck = r.slow_steps >= STUCK_STEPS;
    let wants = if r.points.is_empty() {
        blocked == Some(true) || stuck
    } else {
        drift > DRIFT_CM.pow(2)
    };
    if wants && r.asked_at.is_none() && now >= r.retry_at && hook.0.request(id, from, to) {
        r.asked_at = Some(now);
        r.asked_goal = to;
        r.past_obstacle = stuck || (r.past_obstacle && !r.points.is_empty());
        r.retry_at = now + ASK_AGAIN_MS;
    }
    r.points.get(r.next).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Brain;
    use crate::{AbilityDef, SightHook, Unit};
    use play::AbilityId;
    use std::sync::Mutex;

    /// Answers every search with the same points, one step later.
    struct Fixed {
        points: Option<Vec<[i32; 3]>>,
        asked: Mutex<Vec<EntityId>>,
        searches: Arc<Mutex<usize>>,
    }

    impl Routes for Fixed {
        fn request(&self, who: EntityId, _: [i32; 3], _: [i32; 3]) -> bool {
            self.asked.lock().unwrap().push(who);
            *self.searches.lock().unwrap() += 1;
            true
        }
        fn take(&self, who: EntityId) -> Option<Option<Vec<[i32; 3]>>> {
            let mut asked = self.asked.lock().unwrap();
            let at = asked.iter().position(|a| *a == who)?;
            asked.remove(at);
            Some(self.points.clone())
        }
    }

    const FOE: EntityId = EntityId(2);

    /// A wall along x = 500 for y under 600, the player behind it.
    fn walled(points: Option<Vec<[i32; 3]>>) -> (World, Arc<Mutex<usize>>) {
        let mut w = World::default();
        let hit = AbilityId(77);
        w.abilities.push(AbilityDef::instant(hit, 1, 400));
        w.sight = Some(SightHook::new(|a: [i32; 3], b: [i32; 3]| {
            if (a[0] < 500) == (b[0] < 500) {
                return false;
            }
            let t = f64::from(500 - a[0]) / f64::from(b[0] - a[0]);
            f64::from(a[1]) + t * f64::from(b[1] - a[1]) < 600.0
        }));
        let searches = Arc::new(Mutex::new(0));
        w.routes = Some(RouteHook::new(Fixed {
            points,
            asked: Mutex::default(),
            searches: searches.clone(),
        }));
        let player = Unit::new(crate::demo::PLAYER, 1_000_000, [1_000, 0, 0], false);
        let mut foe = Unit::new(FOE, 10_000, [0, 0, 0], true);
        foe.speed = 12;
        let mut brain = Brain::new([0, 0, 0], vec![hit], 400);
        brain.add_threat(crate::demo::PLAYER, 1);
        foe.brain = Some(brain);
        w.units = vec![player, foe];
        (w, searches)
    }

    /// Steps the world with the wall as solid as the viewer's collision.
    fn walk(w: &mut World, steps: usize) {
        for _ in 0..steps {
            let was = w.unit(FOE).unwrap().position;
            w.step(&[]);
            let u = w.unit_mut(FOE).unwrap();
            if (was[0] < 500) != (u.position[0] < 500) && u.position[1] < 600 {
                u.position = was;
            }
        }
    }

    #[test]
    fn a_foe_walks_around_a_wall_to_its_target() {
        let way = vec![[400, 700, 0], [600, 700, 0], [1_000, 0, 0]];
        let (mut w, searches) = walled(Some(way));
        walk(&mut w, 400);
        let foe = w.unit(FOE).unwrap();
        assert!(foe.position[0] > 500, "past the wall: {:?}", foe.position);
        // Its strikes reach 4 m from the edge of a body 1 m in radius.
        assert!(dist2(foe.position, [1_000, 0, 0]) <= 500 * 500);
        assert!(*searches.lock().unwrap() <= 4, "it does not ask every step");
    }

    #[test]
    fn no_way_through_is_asked_for_rarely() {
        let (mut w, searches) = walled(None);
        walk(&mut w, 400);
        // 400 steps are 10 seconds, and it waits 4 between searches.
        assert!((1..=4).contains(&*searches.lock().unwrap()));
        assert!(w.unit(FOE).unwrap().position[0] < 500);
    }

    #[test]
    fn an_obstacle_too_low_to_hide_the_target_is_walked_around() {
        let way = vec![[400, 700, 0], [600, 700, 0], [1_000, 0, 0]];
        let (mut w, _) = walled(Some(way));
        w.sight = None;
        walk(&mut w, 400);
        assert!(w.unit(FOE).unwrap().position[0] > 500);
    }
}
