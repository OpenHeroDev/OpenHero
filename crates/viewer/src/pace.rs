//! How fast the left stick makes the character go, and how the legs keep up.
//!
//! The further the player tilts the stick, the faster the character goes, from
//! a slow walk over a faster one and a jog to the run. SWTOR has one clip for
//! a walk and one for a run, and none for what lies between them. So a faster
//! walk is the walk played faster, and a jog is the run played slower.
//!
//! All speeds here are in centimetres a step of the sim, as `sim` has them.

/// The slowest pace of the stick, as a share of the speed that the walk toggle
/// gives.
const SLOWEST: f32 = 0.7;
/// A walk becomes a jog above this speed. That is where the walk plays about
/// as much too fast as the run plays too slowly.
const JOG_ABOVE: f32 = 11.5;
/// A jog becomes a walk again below this speed. It is lower, so that a stick
/// held between the two does not switch back and forth.
const WALK_BELOW: f32 = 10.5;

/// The speed for a `pace` of the stick from 0.0 to 1.0. `full` is the speed
/// that the character has with the stick at its rim.
pub fn speed(pace: f32, full: f32) -> f32 {
    let slowest = (sim::WALK_SPEED as f32 * SLOWEST).min(full);
    slowest + (full - slowest) * pace.clamp(0.0, 1.0)
}

/// How the legs move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Legs {
    /// They play the run, and otherwise the walk.
    pub run: bool,
    /// How fast the clip plays. 1.0 is its own pace.
    pub rate: f32,
}

/// The legs of a character that goes at `speed`. `ran` says whether they
/// played the run so far. `speedup` is how much of a speed above the run's
/// also goes into the clip (`sprint_clip_speedup` in
/// `data/tuning/movement.txt`).
pub fn legs(speed: f32, ran: bool, speedup: f32) -> Legs {
    let run = speed > if ran { WALK_BELOW } else { JOG_ABOVE };
    let own = if run {
        sim::BASE_RUN_SPEED
    } else {
        sim::WALK_SPEED
    };
    let share = speed / own as f32;
    let rate = if run && share > 1.0 {
        1.0 + (share - 1.0) * speedup
    } else {
        share
    };
    Legs { run, rate }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: f32 = sim::BASE_RUN_SPEED as f32;
    const WALK: f32 = sim::WALK_SPEED as f32;

    #[test]
    fn the_speed_rises_evenly_from_a_slow_walk_to_full_speed() {
        for full in [RUN, sim::SPRINT_SPEED as f32] {
            assert!((speed(0.0, full) - 5.6).abs() < 1e-4);
            assert!((speed(1.0, full) - full).abs() < 1e-4);
            let middle = (speed(0.0, full) + speed(1.0, full)) / 2.0;
            assert!((speed(0.5, full) - middle).abs() < 1e-4);
        }
        // A character that is slowed below the slowest walk gets no faster.
        assert_eq!(speed(0.0, 4.0), 4.0);
        assert_eq!(speed(1.0, 4.0), 4.0);
    }

    #[test]
    fn the_legs_go_from_the_walk_to_the_run_without_a_jump_in_pace() {
        let mut ran = false;
        let mut last = 0.0;
        let mut changes = 0;
        for step in 0..=100 {
            let speed = speed(step as f32 / 100.0, RUN);
            let now = legs(speed, ran, 1.0);
            // The feet always cover the ground that the character covers.
            let covered = now.rate * if now.run { RUN } else { WALK };
            assert!((covered - speed).abs() < 1e-3);
            assert!(covered >= last);
            // No clip plays far from its own pace.
            assert!((0.69..1.45).contains(&now.rate), "{now:?} at {speed}");
            changes += i32::from(now.run != ran);
            (ran, last) = (now.run, covered);
        }
        assert!(ran && changes == 1);
        assert_eq!(
            legs(RUN, true, 1.0),
            Legs {
                run: true,
                rate: 1.0
            }
        );
        // Between the two speeds the legs keep what they do.
        assert!(legs(11.0, true, 1.0).run && !legs(11.0, false, 1.0).run);
    }

    #[test]
    fn the_run_keeps_up_with_sprint_as_far_as_the_tuning_says() {
        let sprint = RUN * 1.35;
        assert!((legs(sprint, true, 1.0).rate - 1.35).abs() < 1e-4);
        assert!((legs(sprint, true, 0.5).rate - 1.175).abs() < 1e-4);
        assert!((legs(sprint, true, 0.0).rate - 1.0).abs() < 1e-4);
    }
}
