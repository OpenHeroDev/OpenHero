//! Where a lift or moving platform is at a moment.
//!
//! A platform waits at a point of its path, travels in a straight line to
//! the next, and repeats that for ever. Where it is depends on the time and
//! nothing else, so the drawn model, what the player walks on and how far a
//! rider is carried all come from one clock and never drift apart.

use fmt_swtor::math::{Transform, V3};

/// The speed of a platform whose path point gives none, in metres a second:
/// the 0.1 area units Korriban's lifts give. [estimate]
pub const DEFAULT_SPEED: f32 = 1.0;

/// One point of a platform's path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    /// Where the platform is here: metres, and its turn.
    pub at: Transform,
    /// Seconds it waits here.
    pub hold_secs: f32,
    /// Metres a second it leaves with.
    pub speed: f32,
}

/// What a platform does at the last point of its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    /// Goes back the way it came.
    BackAndForth,
    /// Goes straight to the first point again.
    Circuit,
}

/// A wait at one stop, then the way to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Leg {
    from: Transform,
    to: Transform,
    /// Seconds into the round at which the wait begins.
    start: f64,
    hold: f64,
    travel: f64,
}

/// A platform's whole round.
#[derive(Debug, Clone, PartialEq)]
pub struct PlatformPath {
    legs: Vec<Leg>,
    round_secs: f64,
}

impl PlatformPath {
    /// `None` for a path with fewer than two stops, or one that goes nowhere.
    pub fn new(stops: &[Stop], round: Round) -> Option<Self> {
        if stops.len() < 2 {
            return None;
        }
        let mut order: Vec<Stop> = stops.to_vec();
        if round == Round::BackAndForth {
            order.extend(stops[1..stops.len() - 1].iter().rev());
        }
        let mut legs = Vec::with_capacity(order.len());
        let mut start = 0.0;
        let mut length = 0.0;
        for (i, stop) in order.iter().enumerate() {
            let next = order[(i + 1) % order.len()];
            let way = (next.at.translation - stop.at.translation).length();
            let speed = if stop.speed.is_finite() && stop.speed > 0.0 {
                stop.speed
            } else {
                DEFAULT_SPEED
            };
            let hold = if stop.hold_secs.is_finite() {
                f64::from(stop.hold_secs.max(0.0))
            } else {
                0.0
            };
            let travel = f64::from(way / speed);
            legs.push(Leg {
                from: stop.at,
                to: next.at,
                start,
                hold,
                travel,
            });
            start += hold + travel;
            length += way;
        }
        (length.is_finite() && length > 1e-3).then_some(PlatformPath {
            legs,
            round_secs: start,
        })
    }

    /// Seconds one whole round takes, waits included.
    pub fn round_secs(&self) -> f64 {
        self.round_secs
    }

    /// Every place the platform stops or turns.
    pub fn stops(&self) -> impl Iterator<Item = Transform> + '_ {
        self.legs.iter().map(|leg| leg.from)
    }

    /// Where the platform is `secs` after it first arrived at its first stop.
    pub fn at(&self, secs: f64) -> Transform {
        let into = secs.rem_euclid(self.round_secs);
        let i = self.legs.partition_point(|leg| leg.start <= into).max(1) - 1;
        let leg = &self.legs[i];
        let gone = into - leg.start - leg.hold;
        if gone <= 0.0 || leg.travel <= 0.0 {
            return leg.from;
        }
        let t = (gone / leg.travel).min(1.0) as f32;
        Transform::new(
            leg.from.translation.lerp(leg.to.translation, t),
            leg.from.rotation.slerp(leg.to.rotation, t),
        )
    }

    /// Where a point that rides the platform is carried to between two
    /// moments, however far apart they are.
    pub fn carry(&self, point: V3, from_secs: f64, to_secs: f64) -> V3 {
        let (from, to) = (self.at(from_secs), self.at(to_secs));
        if from == to {
            return point;
        }
        to.apply(from.inverse().apply(point))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::math::{Quat, close_v3};

    fn stop(y: f32, hold_secs: f32, speed: f32) -> Stop {
        Stop {
            at: Transform::new(V3::new(1.0, y, 2.0), Quat::IDENTITY),
            hold_secs,
            speed,
        }
    }

    fn height(path: &PlatformPath, secs: f64) -> f32 {
        path.at(secs).translation.y
    }

    #[test]
    fn a_lift_waits_rises_waits_and_comes_back() {
        // The Sith Academy lift's waits: 3 s, none, 3 s.
        let stops = [
            stop(0.0, 3.0, 1.0),
            stop(4.0, 0.0, 2.0),
            stop(10.0, 3.0, 1.0),
        ];
        let path = PlatformPath::new(&stops, Round::BackAndForth).unwrap();
        // 3 + 4 up, 3 more up, 3 + 6 down, 2 more down.
        assert!((path.round_secs() - 21.0).abs() < 1e-6);
        for (secs, y) in [
            (0.0, 0.0),
            (2.9, 0.0),
            (5.0, 2.0),
            (7.0, 4.0),
            (8.5, 7.0),
            (10.0, 10.0),
            (12.9, 10.0),
            (16.0, 7.0),
            (20.0, 2.0),
            (21.0, 0.0),
            (26.0, 2.0),
        ] {
            assert!((height(&path, secs) - y).abs() < 1e-3, "{secs} s");
        }
    }

    #[test]
    fn a_circuit_goes_straight_back_to_its_first_stop() {
        let stops = [
            stop(0.0, 1.0, 1.0),
            stop(2.0, 0.0, 1.0),
            stop(6.0, 0.0, 2.0),
        ];
        let path = PlatformPath::new(&stops, Round::Circuit).unwrap();
        assert!((path.round_secs() - 10.0).abs() < 1e-6);
        assert!((height(&path, 8.5) - 3.0).abs() < 1e-3);
    }

    #[test]
    fn a_path_that_goes_nowhere_is_no_path() {
        let still = [stop(1.0, 3.0, 1.0), stop(1.0, 3.0, 1.0)];
        assert!(PlatformPath::new(&still, Round::BackAndForth).is_none());
        assert!(PlatformPath::new(&still[..1], Round::Circuit).is_none());
    }

    #[test]
    fn a_missing_speed_is_a_korriban_lifts() {
        for speed in [0.0, -1.0, f32::NAN] {
            let stops = [stop(0.0, 0.0, speed), stop(5.0, 0.0, speed)];
            let path = PlatformPath::new(&stops, Round::BackAndForth).unwrap();
            assert!((path.round_secs() - 10.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_rider_turns_with_the_platform() {
        let mut stops = [stop(0.0, 0.0, 1.0), stop(4.0, 1.0, 1.0)];
        stops[1].at.rotation = Quat::from_axis_degrees(V3::Y, 90.0);
        let path = PlatformPath::new(&stops, Round::BackAndForth).unwrap();
        let rider = V3::new(2.0, 0.0, 2.0);
        let turned = V3::new(1.0, 4.0, 2.0) + stops[1].at.rotation.rotate(V3::X);
        assert!(close_v3(path.carry(rider, 0.0, 4.5), turned, 1e-3));
        // And back where it stood after the whole round.
        let round = path.round_secs();
        assert!(close_v3(path.carry(rider, 0.0, round), rider, 1e-3));
    }
}
