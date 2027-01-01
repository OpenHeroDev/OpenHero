//! Finds the moment and the place at which the weapons meet in a blocked blow.
//!
//! The attacker's clip says roughly when its blow lands, and some clips do not say
//! it at all. So the drawn weapons of both fighters are followed around that
//! moment. The clash goes off where and when they touch. Weapons that pass each
//! other, as they do when the fighters stand far apart, clash when the blow lands.
//!
//! [`meet_blades`] only finds the contact. The sounds, the sparks and the reactions
//! belong to the fight's input step, which takes the contacts with
//! [`viewer_bodies::driven::take_blades_met`].

use bevy::prelude::*;
use viewer_bodies::driven::{self, BlockContact, CONTACT_EARLY_SECS};

use super::contact::Held;

/// How near the middle lines of two weapons come when they touch, in metres.
const TOUCH: f32 = 0.1;
/// Weapons that come no nearer than this pass each other, in metres. The sparks
/// then play at the weapon of the one who blocks.
const NEAR: f32 = 0.6;
/// How long after the blow lands weapons that still close in have to touch, in
/// seconds.
const LATE: f32 = 0.15;
/// How much nearer two weapons come in a frame when they close in, in metres.
const CLOSING: f32 = 0.005;
/// How many places between two frames are looked at, because a tip can go further
/// than a weapon's width in a frame.
const LOOKS: u8 = 4;

type Line = (Vec3, Vec3);

/// A blocked blow whose weapons have yet to meet.
pub struct Watch {
    contact: BlockContact,
    since: f32,
    /// The weapons of the attacker and of the one who blocks in the last frame.
    were: Option<(Vec<Line>, Vec<Line>)>,
    /// How near they were then.
    last: f32,
}

/// The distance of two lines and the middle between their nearest points.
fn nearest((a, b): Line, (c, d): Line) -> (f32, Vec3) {
    let (u, v, w) = (b - a, d - c, a - c);
    let (uu, uv, vv) = (u.length_squared(), u.dot(v), v.length_squared());
    let (uw, vw) = (u.dot(w), v.dot(w));
    let share = |over: f32, under: f32| {
        if under > 1e-8 {
            (over / under).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let s = share(uv * vw - vv * uw, uu * vv - uv * uv);
    let t = share(uv * s + vw, vv);
    // The place on the second line can have been cut off at an end, so the place
    // on the first one is looked for again.
    let s = share(uv * t - uw, uu);
    let (p, q) = (a + u * s, c + v * t);
    (p.distance(q), (p + q) / 2.0)
}

/// How near the weapons of two fighters come between the last frame and this one,
/// and where. It stops at the first touch.
fn come_near(were: Option<&(Vec<Line>, Vec<Line>)>, now: &(Vec<Line>, Vec<Line>)) -> (f32, Vec3) {
    let same = |w: &&(Vec<Line>, Vec<Line>)| w.0.len() == now.0.len() && w.1.len() == now.1.len();
    let were = were.filter(same).unwrap_or(now);
    let mut best = (f32::INFINITY, Vec3::ZERO);
    for look in 1..=LOOKS {
        let share = f32::from(look) / f32::from(LOOKS);
        let at = |w: &Line, n: &Line| (w.0.lerp(n.0, share), w.1.lerp(n.1, share));
        for (w, n) in were.0.iter().zip(&now.0) {
            for (v, m) in were.1.iter().zip(&now.1) {
                let found = nearest(at(w, n), at(v, m));
                if found.0 < best.0 {
                    best = found;
                }
            }
        }
        if best.0 <= TOUCH {
            break;
        }
    }
    best
}

/// Whether the clash goes off now. `near` and `last` are the distances of the
/// weapons in this frame and in the one before, and `time` counts from
/// [`CONTACT_EARLY_SECS`] before the blow lands.
fn clashes(near: f32, last: f32, time: f32) -> bool {
    let closing = near <= NEAR && near < last - CLOSING;
    near <= TOUCH || time >= CONTACT_EARLY_SECS + LATE || (time >= CONTACT_EARLY_SECS && !closing)
}

/// Follows the weapons of each blocked blow until they meet. It runs when the
/// bodies stand as they are drawn in the frame.
pub fn meet_blades(time: Res<Time>, held: Held, mut watches: Local<Vec<Watch>>) {
    let now = time.elapsed_secs();
    watches.extend(
        driven::take_block_contacts()
            .into_iter()
            .map(|contact| Watch {
                contact,
                since: now,
                were: None,
                last: f32::INFINITY,
            }),
    );
    watches.retain_mut(|watch| {
        let weapons = |id| {
            held.body(id)
                .map(|(_, body)| held.blades(body, None))
                .unwrap_or_default()
        };
        let lines = (weapons(watch.contact.by), weapons(watch.contact.on));
        let (near, at) = come_near(watch.were.as_ref(), &lines);
        if clashes(near, watch.last, now - watch.since) {
            driven::note_blades_met(BlockContact {
                at: (near <= NEAR).then_some(at),
                ..watch.contact
            });
            return false;
        }
        watch.last = near;
        watch.were = Some(lines);
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUARD: Line = (Vec3::new(-0.5, 1.0, 0.0), Vec3::new(0.5, 1.0, 0.0));

    /// An upright weapon at the distance `z` in front of the guard.
    fn blade(z: f32) -> Line {
        (Vec3::new(0.1, 0.5, z), Vec3::new(0.1, 1.5, z))
    }

    #[test]
    fn two_weapons_are_as_near_as_their_nearest_points() {
        let (near, at) = nearest(blade(0.4), GUARD);
        assert!((near - 0.4).abs() < 1e-5);
        assert!(at.distance(Vec3::new(0.1, 1.0, 0.2)) < 1e-5);
        // One that ends under the guard is measured from its tip.
        let low = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.7, 0.0));
        assert!((nearest(low, GUARD).0 - 0.3).abs() < 1e-5);
        // Two that lie along each other.
        let over = (GUARD.0 + Vec3::Y * 0.2, GUARD.1 + Vec3::Y * 0.2);
        assert!((nearest(over, GUARD).0 - 0.2).abs() < 1e-5);
    }

    #[test]
    fn a_fast_weapon_does_not_pass_through_the_guard_unseen() {
        let frame = |z: f32| (vec![blade(z)], vec![GUARD]);
        let (near, at) = come_near(Some(&frame(0.3)), &frame(-0.3));
        assert!(near <= TOUCH, "{near}");
        assert!((at.y - 1.0).abs() < 1e-4);
        // Both ends of the way alone are too far away.
        assert!(come_near(None, &frame(-0.3)).0 > TOUCH);
        // A fighter without a weapon has none to meet.
        assert!(come_near(None, &(Vec::new(), vec![GUARD])).0.is_infinite());
    }

    #[test]
    fn the_clash_waits_for_the_touch_and_not_for_ever() {
        let lands = CONTACT_EARLY_SECS;
        assert!(clashes(0.05, 0.3, 0.0), "they touch before the blow lands");
        assert!(!clashes(0.4, 0.5, lands - 0.05));
        assert!(!clashes(0.4, 0.5, lands + 0.05), "they still close in");
        assert!(clashes(0.5, 0.4, lands), "they part");
        assert!(clashes(0.4, 0.5, lands + LATE));
        assert!(clashes(2.0, 2.5, lands), "they are far apart");
        assert!(clashes(f32::INFINITY, f32::INFINITY, lands), "no weapon");
    }
}
