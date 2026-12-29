//! Which natural cover spot the crosshair marks in the action camera.

use crate::CoverPoint;
use crate::targeting::{dot, len, sub};

/// How far from the crosshair a spot can be and still be marked, in radians
/// (about 12 degrees).
pub const COVER_CONE_RAD: f32 = 0.21;
/// How far the marked spot can drift before the mark drops, in radians.
pub const COVER_KEEP_CONE_RAD: f32 = 0.27;
/// How much closer to the crosshair another spot has to be before the mark
/// moves to it, in radians. Real areas have spots less than 50 cm apart, and
/// without a margin the mark would flicker between them.
pub const COVER_SWITCH_MARGIN_RAD: f32 = 0.05;
/// What each metre from the camera adds to a spot's angle. Of two spots in
/// line with the crosshair, the nearer one wins.
const DISTANCE_WEIGHT: f32 = 0.002;
/// How many spots better than the marked one `usable` is asked about in one
/// call at most, and how many of the others.
const MAX_CHECKS: usize = 12;
/// The highest point of a cover's edge the crosshair looks for, in
/// centimetres above the spot. The game's data has edges below the spot and
/// edges several metres up, which the player does not aim at.
const MAX_AIM_HEIGHT_CM: i32 = 120;

/// The cover spot the player means: the usable one nearest to the crosshair
/// within [`COVER_CONE_RAD`]. `current` is the spot marked now, and it stays
/// marked until another one is clearly better.
///
/// `eye` and `dir` are the camera's, in the sim's axes, with `eye` in
/// centimetres. `points` gives each spot with its index. `usable` says
/// whether the player can go to a spot. It has to say no to the spot the
/// player is in. It may be slow, so only spots near the crosshair are asked
/// about, the best one first.
pub fn pick_cover(
    eye: [f32; 3],
    dir: [f32; 3],
    points: impl Iterator<Item = (usize, CoverPoint)>,
    usable: impl Fn(usize) -> bool,
    current: Option<usize>,
) -> Option<usize> {
    let length = len(dir);
    if length <= f32::EPSILON {
        return None;
    }
    let dir = dir.map(|v| v / length);
    let mut kept = None;
    let mut near: Vec<(f32, usize)> = Vec::new();
    for (i, point) in points {
        let Some((angle, dist_cm)) = aim_at(eye, dir, &point) else {
            continue;
        };
        let score = angle + dist_cm / 100.0 * DISTANCE_WEIGHT;
        if current == Some(i) {
            if angle <= COVER_KEEP_CONE_RAD {
                kept = Some((score, i));
            }
        } else if angle <= COVER_CONE_RAD {
            near.push((score, i));
        }
    }
    // Only a clearly better spot takes the mark from the current one.
    let limit = kept.map_or(f32::INFINITY, |(score, _)| score - COVER_SWITCH_MARGIN_RAD);
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let better = near.partition_point(|(score, _)| *score < limit);
    let ask = |spots: &[(f32, usize)]| {
        spots
            .iter()
            .take(MAX_CHECKS)
            .map(|(_, i)| *i)
            .find(|i| usable(*i))
    };
    ask(&near[..better])
        .or_else(|| kept.map(|(_, i)| i).filter(|i| usable(*i)))
        .or_else(|| ask(&near[better..]))
}

/// The angle in radians between the look direction and the nearest part of a
/// spot's edge, and the distance to that part in centimetres. `None` when the
/// eye is on it.
fn aim_at(eye: [f32; 3], dir: [f32; 3], point: &CoverPoint) -> Option<(f32, f32)> {
    let mut middle = point.position.map(|v| v as f32);
    middle[2] += point.height_cm.clamp(0, MAX_AIM_HEIGHT_CM) as f32 * 0.5;
    // The edge runs across the direction the cover faces.
    let (s, c) = (point.facing_deg as f32).to_radians().sin_cos();
    let edge = [c, -s, 0.0];
    let half = (point.half_length_cm as f32).abs();
    let to = sub(middle, eye);
    // The point of the edge's line nearest to the look ray, kept on the edge.
    let across = dot(edge, dir);
    let room = 1.0 - across * across;
    let along = if room > 1e-4 {
        ((dot(to, dir) * across - dot(to, edge)) / room).clamp(-half, half)
    } else {
        0.0
    };
    let to = [to[0] + edge[0] * along, to[1] + edge[1] * along, to[2]];
    let dist = len(to);
    (dist > 1.0).then(|| ((dot(to, dir) / dist).clamp(-1.0, 1.0).acos(), dist))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const EYE: [f32; 3] = [0.0, 0.0, 160.0];

    /// A narrow waist-high spot that faces +y.
    fn spot(x: i32, y: i32) -> CoverPoint {
        CoverPoint {
            position: [x, y, 0],
            facing_deg: 0,
            half_length_cm: 15,
            height_cm: 100,
        }
    }

    /// The look direction from `EYE` to `at`.
    fn toward(at: [f32; 3]) -> [f32; 3] {
        sub(at, EYE)
    }

    fn pick(
        dir: [f32; 3],
        points: &[CoverPoint],
        usable: impl Fn(usize) -> bool,
        current: Option<usize>,
    ) -> Option<usize> {
        pick_cover(
            EYE,
            dir,
            points.iter().copied().enumerate(),
            usable,
            current,
        )
    }

    #[test]
    fn the_spot_nearest_the_crosshair_is_marked() {
        let points = [spot(-300, 1000), spot(0, 1000), spot(300, 1000)];
        let all = |_| true;
        assert_eq!(
            pick(toward([0.0, 1000.0, 50.0]), &points, all, None),
            Some(1)
        );
        assert_eq!(
            pick(toward([300.0, 1000.0, 50.0]), &points, all, None),
            Some(2)
        );
        // Far from every spot, and behind the player, there is no mark.
        assert_eq!(pick([1.0, 0.0, 0.0], &points, all, None), None);
        assert_eq!(pick([0.0, -1.0, 0.0], &points, all, None), None);
        assert_eq!(pick([0.0; 3], &points, all, None), None);
    }

    #[test]
    fn an_unusable_spot_gives_way_to_the_next() {
        let points = [spot(0, 1000), spot(100, 1000)];
        let dir = toward([0.0, 1000.0, 50.0]);
        // The player is in spot 0.
        assert_eq!(pick(dir, &points, |i| i != 0, Some(0)), Some(1));
        assert_eq!(pick(dir, &points, |_| false, Some(0)), None);
    }

    #[test]
    fn the_mark_stays_among_crowded_spots() {
        // Eleven spots 40 cm apart, 12 m away.
        let points: Vec<_> = (0..11).map(|i| spot(i * 40 - 200, 1200)).collect();
        let all = |_| true;
        let mut mark = pick(toward([0.0, 1200.0, 50.0]), &points, all, None);
        assert_eq!(mark, Some(5));
        // A hand that shakes by 25 cm to each side does not move the mark.
        for x in [25.0, -25.0, 20.0, -20.0] {
            mark = pick(toward([x, 1200.0, 50.0]), &points, all, mark);
            assert_eq!(mark, Some(5), "{x}");
        }
        // Clearly on another spot, the mark goes there.
        mark = pick(toward([200.0, 1200.0, 50.0]), &points, all, mark);
        assert_eq!(mark, Some(10));
    }

    #[test]
    fn the_mark_drops_when_the_player_looks_away() {
        let points = [spot(0, 1000)];
        let all = |_| true;
        let look = |angle: f32| [angle.sin(), angle.cos(), -0.1];
        // Between the two cones, only a spot already marked stays.
        assert_eq!(pick(look(0.25), &points, all, None), None);
        assert_eq!(pick(look(0.25), &points, all, Some(0)), Some(0));
        assert_eq!(pick(look(0.5), &points, all, Some(0)), None);
    }

    #[test]
    fn the_whole_edge_of_a_long_cover_counts() {
        let mut wall = spot(0, 1000);
        wall.half_length_cm = 400;
        let all = |_| true;
        let dir = toward([380.0, 1000.0, 50.0]);
        assert_eq!(pick(dir, &[wall], all, None), Some(0));
        // Turned a quarter, its edge runs away from the player instead.
        wall.facing_deg = 90;
        assert_eq!(pick(dir, &[wall], all, None), None);
    }

    #[test]
    fn odd_heights_do_not_hide_a_spot() {
        for height_cm in [-684, 0, 851] {
            let point = CoverPoint {
                height_cm,
                ..spot(0, 1000)
            };
            let dir = toward([0.0, 1000.0, 50.0]);
            assert_eq!(pick(dir, &[point], |_| true, None), Some(0), "{height_cm}");
        }
    }

    #[test]
    fn few_spots_are_asked_about_and_the_best_one_first() {
        let points: Vec<_> = (0..500).map(|i| spot(i % 20 * 10, 1000 + i)).collect();
        let dir = toward([0.0, 1000.0, 50.0]);
        let asked = RefCell::new(vec![]);
        let first = pick(
            dir,
            &points,
            |i| {
                asked.borrow_mut().push(i);
                true
            },
            None,
        );
        assert_eq!(asked.borrow().as_slice(), &[first.unwrap()]);
        asked.borrow_mut().clear();
        let none = pick(
            dir,
            &points,
            |i| {
                asked.borrow_mut().push(i);
                false
            },
            Some(0),
        );
        assert_eq!(none, None);
        assert!(asked.borrow().len() <= MAX_CHECKS * 2 + 1);
    }
}
