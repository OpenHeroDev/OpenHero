//! `Wait For Owner`: a walking character stops at a point of its path until
//! the player catches up.
//!
//! OpenHero is played alone, so the player owns every escort. The point's
//! script hears `On Owner Arrive` when the player comes near. It hears
//! `On Owner Overdue` when the time the command gives runs out first, and the
//! character then walks on.

use bevy::prelude::*;
use fmt_swtor::gom::known::PatrolPathRecord;

use super::queues::ActorContext;
use crate::Game;
use crate::area_stream::NpcPatrol;

/// How near the player has to come when the path gives no distance, in metres.
const NEAR_M: f32 = 12.0;
/// The path records give distances in units of ten metres.
const PATH_UNIT_M: f32 = 10.0;

/// A walking character that waits for the player.
#[derive(Component, Debug, Clone)]
pub struct OwnerWait {
    script: String,
    area: String,
    ctx: ActorContext,
    near_m: f32,
    /// Seconds left. `None` waits as long as it takes.
    left: Option<f32>,
    /// The script already heard at this point that the player came. The walk
    /// itself tells it when it stops there, which can be a frame before this
    /// wait begins.
    told_arrival: bool,
}

/// The player did not come in time to this character's last waiting point.
#[derive(Component)]
struct OwnerMissed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Waiting,
    Arrived,
    Overdue,
}

/// One tick of a wait. `away` is the player's distance, when it is known.
fn tick(left: &mut Option<f32>, near_m: f32, away: Option<f32>, dt: f32) -> Outcome {
    if away.is_some_and(|d| d <= near_m) {
        return Outcome::Arrived;
    }
    if let Some(left) = left {
        *left -= dt;
        if *left <= 0.0 {
            return Outcome::Overdue;
        }
    }
    Outcome::Waiting
}

/// How near the player has to come at the point of `path` that runs `script`.
fn near_at(world: &World, path: &str, script: &str) -> f32 {
    let read = || {
        let install = &world.get_resource::<viewer::SharedInstall>()?.0;
        let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
        let fields = catalog.fields_by_name(install, path).ok()?;
        let script = catalog.id_by_name(install, script)?;
        PatrolPathRecord::from_fields(&fields)
            .points
            .iter()
            .find(|p| p.hydra_id == Some(script))?
            .wait_radius
    };
    read()
        .filter(|r| r.is_finite() && *r > 0.0)
        .map_or(NEAR_M, |r| r * PATH_UNIT_M)
}

/// Carries out `Wait For Owner`. `false` when no walking character runs the
/// script.
pub fn start(
    world: &mut World,
    ctx: &ActorContext,
    script: Option<&str>,
    area: &str,
    seconds: &str,
) -> bool {
    let (Some(entity), Some(script)) = (ctx.source_entity, script) else {
        return false;
    };
    let Some(path) = world.get::<NpcPatrol>(entity).map(|p| p.path_fqn.clone()) else {
        return false;
    };
    let near_m = near_at(world, &path, script);
    let left = seconds.trim().parse::<f32>().ok();
    let mut told_arrival = false;
    if let Some(mut patrol) = world.get_mut::<NpcPatrol>(entity) {
        patrol.paused = true;
        told_arrival = patrol.owner_arrived;
    }
    world
        .entity_mut(entity)
        .remove::<OwnerMissed>()
        .insert(OwnerWait {
            script: script.to_string(),
            area: area.to_string(),
            ctx: ctx.clone(),
            near_m,
            left: left.filter(|s| s.is_finite() && *s > 0.0),
            told_arrival,
        });
    true
}

/// Whether the player failed to reach the character that runs the script.
pub fn owner_missed(world: &World, ctx: &ActorContext) -> bool {
    ctx.source_entity
        .is_some_and(|e| world.get::<OwnerMissed>(e).is_some())
}

/// Checks every wait. Time stands still during a conversation, as it does for
/// the walking characters.
pub fn step(world: &mut World, dt: f32) {
    if world
        .get_resource::<Game>()
        .is_some_and(|g| g.talk.is_some())
    {
        return;
    }
    let player = world
        .get_resource::<viewer::Walk>()
        .map(|w| viewer::area_to_bevy(w.motion.feet));
    let mut done = Vec::new();
    let mut waits = world.query::<(Entity, &mut OwnerWait, &mut NpcPatrol)>();
    for (entity, mut wait, mut patrol) in waits.iter_mut(world) {
        // Another command sent the character on or gave it a new path.
        if !patrol.paused {
            done.push((entity, Outcome::Waiting));
            continue;
        }
        let here = viewer::area_to_bevy(patrol.motion.feet);
        let near_m = wait.near_m;
        let outcome = tick(&mut wait.left, near_m, player.map(|p| p.distance(here)), dt);
        // The walk goes on with its own pause at this point. The flags keep it
        // from telling the script the same thing again.
        let event = match outcome {
            Outcome::Waiting => continue,
            Outcome::Arrived => {
                patrol.owner_arrived = true;
                (!wait.told_arrival).then_some("On Owner Arrive")
            }
            Outcome::Overdue => {
                patrol.owner_overdue_fired = true;
                Some("On Owner Overdue")
            }
        };
        patrol.paused = false;
        if let Some(event) = event {
            crate::hydra_runner::enqueue_event(
                &wait.script,
                event,
                &wait.area,
                false,
                wait.ctx.clone(),
            );
        }
        done.push((entity, outcome));
    }
    for (entity, outcome) in done {
        let mut waiter = world.entity_mut(entity);
        waiter.remove::<OwnerWait>();
        if outcome == Outcome::Overdue {
            waiter.insert(OwnerMissed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_ends_when_the_player_comes_or_the_time_is_up() {
        let mut left = Some(1.0);
        assert_eq!(tick(&mut left, 2.0, Some(9.0), 0.6), Outcome::Waiting);
        assert_eq!(tick(&mut left, 2.0, Some(1.5), 0.6), Outcome::Arrived);
        assert_eq!(tick(&mut left, 2.0, Some(9.0), 0.6), Outcome::Overdue);
        // Without a time it never runs out.
        assert_eq!(tick(&mut None, 2.0, None, 1e6), Outcome::Waiting);
    }

    #[test]
    fn a_walking_character_stops_and_walks_on_when_the_player_is_overdue() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        let patrol = NpcPatrol::single_destination("spn.a".into(), [0.0; 3], [9.0, 0.0, 0.0], true);
        let entity = world.spawn(patrol).id();
        let ctx = ActorContext {
            source_entity: Some(entity),
            ..Default::default()
        };
        assert!(!start(
            &mut world,
            &ActorContext::default(),
            Some("hyd.a"),
            "",
            "1"
        ));
        assert!(start(&mut world, &ctx, Some("hyd.a"), "", "1"));
        assert!(world.get::<NpcPatrol>(entity).unwrap().paused);
        step(&mut world, 0.5);
        assert!(!owner_missed(&world, &ctx));
        step(&mut world, 0.6);
        assert!(owner_missed(&world, &ctx));
        let patrol = world.get::<NpcPatrol>(entity).unwrap();
        assert!(!patrol.paused);
        // The walk's own pause must not call the player overdue again.
        assert!(patrol.owner_overdue_fired);
        assert!(world.get::<OwnerWait>(entity).is_none());
        crate::hydra_runner::clear_area_state();
    }

    #[test]
    fn the_script_hears_once_that_the_player_came() {
        let _guard = crate::hydra_runner::test_guard();
        crate::hydra_runner::clear_area_state();
        for told in [false, true] {
            let mut world = World::new();
            world.insert_resource(viewer::Walk::default());
            let mut patrol =
                NpcPatrol::single_destination("spn.a".into(), [0.0; 3], [9.0, 0.0, 0.0], true);
            // The walk told the script itself, before the wait began.
            patrol.owner_arrived = told;
            let entity = world.spawn(patrol).id();
            let ctx = ActorContext {
                source_entity: Some(entity),
                ..Default::default()
            };
            assert!(start(&mut world, &ctx, Some("hyd.a"), "", "1"));
            step(&mut world, 0.1);
            assert!(world.get::<NpcPatrol>(entity).unwrap().owner_arrived);
            let heard = crate::hydra_runner::take_queued();
            assert_eq!(heard.len(), usize::from(!told), "{heard:?}");
        }
    }
}
