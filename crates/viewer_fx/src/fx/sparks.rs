//! Which way the sparks of a blaster shot fly.
//!
//! SWTOR sends the sparks of every impact straight up in the world. OpenHero
//! differs on purpose: its sparks bounce off the surface, away from the
//! shooter, and each shot sends them another way.

use std::sync::atomic::{AtomicU32, Ordering};

use bevy::prelude::*;
use fmt_swtor::math::V3;
use swtor_combat_data::fx::ResolvedFx;
use viewer::state::{area_to_bevy, bevy_to_area};

/// How much the sparks lean the way the shot would bounce. 0 sends them
/// straight off the surface.
const BOUNCE: f32 = 0.6;
/// How far one shot's sparks can turn away from the usual way, in radians.
const SPREAD: f32 = 35.0 * std::f32::consts::PI / 180.0;
/// The least share of the way that points off the surface, so that no sparks
/// fly into it.
const OFF_SURFACE: f32 = 0.25;
/// How far before and behind the end of a flight its surface is looked for, in
/// metres.
const REACH: f32 = 0.15;

/// The surface that a shot met: the way it faces, and whether it is metal.
#[derive(Clone, Copy, Debug)]
pub(super) struct Met {
    pub normal: Vec3,
    pub sparks: bool,
}

/// The surface where a shot that flew along `way` ended at `at`.
pub(super) fn surface(area: &viewer::collision::Collision, at: Vec3, way: Vec3) -> Option<Met> {
    let way = way.try_normalize()?;
    let point = |v: Vec3| -> V3 { bevy_to_area(v) };
    let hit = area.shot_hit(point(at - way * REACH), point(at + way * REACH))?;
    Some(Met {
        normal: area_to_bevy(hit.normal).try_normalize()?,
        sparks: hit.sparks,
    })
}

/// Turns the sparks of `fx` for a shot along `way` that met something facing
/// `normal`. Each call turns them another way.
pub(super) fn scatter(fx: &mut ResolvedFx, normal: Vec3, way: Vec3) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    fx.turn_sparks(turn(normal, way, rolls(number)).to_array());
}

/// Three numbers from 0 to 1 for the shot `number`. Shots that follow each
/// other get numbers that lie far apart.
fn rolls(number: u32) -> [f32; 3] {
    [0.754_877_7_f64, 0.569_840_3, 0.618_034].map(|step| (f64::from(number) * step).fract() as f32)
}

/// The turn from straight up to the way that the sparks fly.
fn turn(normal: Vec3, way: Vec3, [tilt, side, roll]: [f32; 3]) -> Quat {
    use std::f32::consts::TAU;
    let normal = normal.try_normalize().unwrap_or(Vec3::Y);
    let way = way.normalize_or_zero();
    let bounced = way - normal * (2.0 * way.dot(normal));
    let usual = (normal + bounced * BOUNCE)
        .try_normalize()
        .unwrap_or(normal);
    let aside = Quat::from_axis_angle(usual, side * TAU) * usual.any_orthonormal_vector();
    // The square root spreads the ways evenly over the cone.
    let mut out = Quat::from_axis_angle(aside, tilt.sqrt() * SPREAD) * usual;
    if out.dot(normal) < OFF_SURFACE {
        let along = (out - normal * out.dot(normal)).normalize_or_zero();
        out = normal * OFF_SURFACE + along * (1.0 - OFF_SURFACE * OFF_SURFACE).sqrt();
    }
    Quat::from_rotation_arc(Vec3::Y, out.normalize()) * Quat::from_rotation_y(roll * TAU)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way that each of 200 shots sends its sparks.
    fn ways(normal: Vec3, way: Vec3) -> Vec<Vec3> {
        (0..200)
            .map(|n| turn(normal, way, rolls(n)) * Vec3::Y)
            .collect()
    }

    #[test]
    fn sparks_leave_the_surface_and_never_repeat() {
        for normal in [Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::new(0.6, 0.0, -0.8)] {
            for way in [
                -normal,
                (normal.any_orthonormal_vector() * 5.0 - normal).normalize(),
            ] {
                let ways = ways(normal, way);
                for (i, a) in ways.iter().enumerate() {
                    assert!(a.is_normalized());
                    assert!(a.dot(normal) > OFF_SURFACE - 0.001, "{normal} {way}: {a}");
                    assert!(ways[..i].iter().all(|b| a.distance(*b) > 0.001));
                }
            }
        }
    }

    #[test]
    fn sparks_fly_on_the_way_the_shot_would_bounce() {
        let way = Vec3::new(1.0, -1.0, 0.0).normalize();
        let ways = ways(Vec3::Y, way);
        let middle = ways.iter().sum::<Vec3>() / ways.len() as f32;
        assert!(middle.x > 0.2 && middle.y > 0.5, "{middle}");
        assert!(middle.z.abs() < 0.1, "{middle}");
        // A shot that did not move still sends its sparks off the surface.
        assert!((turn(Vec3::X, Vec3::ZERO, [0.0; 3]) * Vec3::Y).dot(Vec3::X) > 0.99);
    }

    #[test]
    fn a_metal_floor_sparks_and_a_rug_does_not() {
        use fmt_swtor::math::{Quat as Turn, Transform as Place};
        use swtor_world::collision::{Collision, Face, Triangle};
        use swtor_world::platforms::{PlatformPath, Round, Stop};
        let v = V3::new;
        for sparks in [true, false] {
            let floor = Face {
                tri: Triangle::new(v(-2.0, 0.0, -2.0), v(2.0, 0.0, -2.0), v(0.0, 0.0, 3.0)),
                sparks,
            };
            let stop = |y: f32| Stop {
                at: Place::new(v(0.0, y, 0.0), Turn::IDENTITY),
                hold_secs: 0.0,
                speed: 0.001,
            };
            let path = PlatformPath::new(&[stop(0.0), stop(0.002)], Round::BackAndForth).unwrap();
            let mut area = Collision::default();
            area.add_platform(
                vec![floor],
                std::sync::Arc::new(path),
                Place::IDENTITY,
                v(1.0, 1.0, 1.0),
            )
            .unwrap();
            let met = surface(&area, Vec3::ZERO, Vec3::NEG_Y).expect("the floor is there");
            assert_eq!(met.sparks, sparks);
            assert!(met.normal.y > 0.99, "{}", met.normal);
        }
    }
}
