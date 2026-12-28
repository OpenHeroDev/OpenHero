//! Works out SWTOR's mark conventions from a stage's own data.
//!
//! The camera code needs to know how a mark's three angles turn it
//! ([`Euler`]: the forward and up at zero angles, each turn's sign and
//! their order), which of the record's three floats is which angle, which
//! way the field of view is measured, and the way a body faces at a yaw of
//! zero. None of that is documented. But a stage checks itself: each
//! camera mark names the actors it frames (NPC1, PC1), so under the right
//! conventions every camera looks toward its actors, stands above the
//! floor they stand on, and holds level; and two actors talking face each
//! other.
//!
//! [`find`] tries every combination (forward and up among the six axes,
//! three signs, six orders, six ways to read the record's angles: 6,912
//! in all), scores each against those expectations, and ranks them. It
//! then settles the field of view and the actors' forward for the winner.
//!
//! What a stage cannot tell: SWTOR space's handedness (a mirror image of a
//! stage passes every test as well) and its units. Take both from the room
//! loader, which already places the rooms. Nor can it tell a roll's sign:
//! a camera rolled either way looks at the same spot and leans by the same
//! amount, so check one rolled shot against the game.

use crate::camera::{ActorMark, CameraMark, Conventions, Euler, FovAxis, Order};
use crate::math::V3;

/// A camera mark and the actor marks it frames, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct FramedCamera {
    pub name: String,
    pub mark: CameraMark,
    pub frames: Vec<String>,
}

/// A stage's marks, as the decoder reads them (stage-relative, SWTOR
/// space, the camera angles as stored).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stage {
    pub cameras: Vec<FramedCamera>,
    pub actors: Vec<(String, ActorMark)>,
}

impl Stage {
    fn actor(&self, name: &str) -> Option<&ActorMark> {
        self.actors.iter().find(|(n, _)| n == name).map(|(_, a)| a)
    }

    /// The marks of a decoded stage (`fmt_swtor::stg`), ready for [`find`].
    ///
    /// `AUTO` marks are presets, neither cameras nor bodies, so they are left
    /// out. A mark with no stored rotation faces the zero angle, and a camera
    /// with no stored field of view gets 0°, which settles no shot's framing:
    /// both show up in [`Findings`] rather than being guessed at. The angles
    /// stay as stored; [`find`] and [`Candidate::angles`] work out which
    /// float is which.
    pub fn from_stage(stage: &fmt_swtor::stg::Stage) -> Stage {
        let angles = |m: &fmt_swtor::stg::Mark| m.angles.unwrap_or([0.0; 3]);
        let cameras = stage
            .cameras()
            .map(|m| FramedCamera {
                name: m.name.clone(),
                mark: CameraMark {
                    position: V3::from_array(m.position),
                    angles: angles(m),
                    field_of_view: m.field_of_view.unwrap_or(0.0),
                },
                frames: m.frames.clone(),
            })
            .collect();
        let actors = stage
            .actors()
            .map(|m| {
                (
                    m.name.clone(),
                    ActorMark {
                        position: V3::from_array(m.position),
                        angles: angles(m),
                    },
                )
            })
            .collect();
        Stage { cameras, actors }
    }
}

/// One way to read the marks, and how well it fits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub euler: Euler,
    /// Which stored float is pitch, yaw and roll: the angles to pass on are
    /// `[stored[slots[0]], stored[slots[1]], stored[slots[2]]]`.
    pub slots: [usize; 3],
    /// Lower is better (degrees, with penalties).
    pub score: f32,
    /// The mean angle between where cameras look and the actors they frame.
    pub aim_error: f32,
}

impl Candidate {
    /// A record's stored angles as (pitch, yaw, roll) for [`Euler`].
    pub fn angles(&self, stored: [f32; 3]) -> [f32; 3] {
        [
            stored[self.slots[0]],
            stored[self.slots[1]],
            stored[self.slots[2]],
        ]
    }
}

/// What the stage settles about the field of view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FovVerdict {
    /// Two-actor shots that frame both actors if the field of view is
    /// vertical (at `aspect`), and if it is horizontal.
    pub both_in_if_vertical: usize,
    pub both_in_if_horizontal: usize,
    pub two_actor_shots: usize,
    /// The reading that fits clearly better, if one does.
    pub verdict: Option<FovAxis>,
}

/// Everything [`find`] concluded.
#[derive(Debug, Clone, PartialEq)]
pub struct Findings {
    /// The best candidates, best first (at most 10).
    pub ranked: Vec<Candidate>,
    /// How many candidates scored within a hair of the best: readings the
    /// stage cannot tell apart (they give the same shots).
    pub tied: usize,
    pub fov: FovVerdict,
    /// The way a body faces at yaw 0 (SWTOR space), and the mean angle by
    /// which talking actors miss facing each other under it.
    pub actor_forward: Option<(V3, f32)>,
    /// The axis along which actors' positions spread least (they stand on
    /// one floor), signed toward the cameras: a check on the winner's up.
    pub up_by_spread: Option<V3>,
    /// The median distance between an actor and the nearest other one, in
    /// SWTOR units: conversation partners stand about 1.5–2.5 m apart, so
    /// this hints at the units.
    pub actor_spacing: Option<f32>,
}

impl Findings {
    pub fn best(&self) -> Option<&Candidate> {
        self.ranked.first()
    }

    /// A plain summary for a log or a journal.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let axis = |v: V3| axis_name(v);
        match self.best() {
            None => out.push_str("No camera framed an actor the stage has: nothing to judge.\n"),
            Some(b) => {
                let e = b.euler;
                out.push_str(&format!(
                    "Best reading: forward {}, up {}, yaw sign {:+}, pitch sign {:+}, roll sign {:+}, order {:?}; stored angles [{}, {}, {}] are (pitch, yaw, roll).\n",
                    axis(e.forward),
                    axis(e.up),
                    e.yaw_sign,
                    e.pitch_sign,
                    e.roll_sign,
                    e.order,
                    slot_name(b.slots, 0),
                    slot_name(b.slots, 1),
                    slot_name(b.slots, 2),
                ));
                out.push_str(&format!(
                    "Cameras miss their actors by {:.1}° on average (score {:.1}).\n",
                    b.aim_error, b.score
                ));
                if self.tied > 1 {
                    out.push_str(&format!(
                        "{} readings tie with it: they give the same shots, so any of them works.\n",
                        self.tied
                    ));
                }
                if let Some(next) = self.ranked.iter().find(|c| c.score > b.score + TIE) {
                    out.push_str(&format!(
                        "The next different reading scores {:.1}.\n",
                        next.score
                    ));
                }
            }
        }
        out.push_str(
            "Roll sign: a stage cannot show it; check one rolled shot against the game.\n",
        );
        let f = self.fov;
        out.push_str(&format!(
            "Field of view: of {} two-actor shots, {} frame both if it is vertical, {} if horizontal: {}.\n",
            f.two_actor_shots,
            f.both_in_if_vertical,
            f.both_in_if_horizontal,
            match f.verdict {
                Some(FovAxis::Vertical) => "vertical".to_string(),
                Some(FovAxis::Horizontal { .. }) => "horizontal".to_string(),
                None => "not settled".to_string(),
            }
        ));
        if let Some((v, miss)) = self.actor_forward {
            out.push_str(&format!(
                "Bodies face {} at yaw 0 (talking actors miss facing each other by {:.1}°).\n",
                axis(v),
                miss
            ));
        }
        if let Some(v) = self.up_by_spread {
            out.push_str(&format!("The actors' floor says up is {}.\n", axis(v)));
        }
        if let Some(d) = self.actor_spacing {
            out.push_str(&format!(
                "Actors stand {d:.2} units from their nearest partner (about 1.5–2.5 m in a conversation).\n"
            ));
        }
        out
    }
}

/// Scores within this of the best count as ties.
const TIE: f32 = 0.05;
/// A camera rolled past this is penalised (degrees).
const LEVEL_ROLL: f32 = 25.0;
/// The penalty for a camera below its actors' floor.
const BELOW_FLOOR: f32 = 60.0;
/// A camera's pitch past this is penalised: conversation shots hold near
/// level (degrees).
const STEEP: f32 = 45.0;
/// The picture's width over height, for the field-of-view test.
pub const ASPECT: f32 = 16.0 / 9.0;

const AXES: [V3; 6] = [
    V3::X,
    V3::new(-1.0, 0.0, 0.0),
    V3::Y,
    V3::new(0.0, -1.0, 0.0),
    V3::Z,
    V3::new(0.0, 0.0, -1.0),
];

const SLOTS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn axis_name(v: V3) -> String {
    let names = [(V3::X, "+X"), (V3::Y, "+Y"), (V3::Z, "+Z")];
    for (axis, name) in names {
        if v.dot(axis) > 0.99 {
            return name.to_string();
        }
        if v.dot(axis) < -0.99 {
            return name.replace('+', "-");
        }
    }
    format!("({:.2}, {:.2}, {:.2})", v.x, v.y, v.z)
}

fn slot_name(slots: [usize; 3], stored: usize) -> &'static str {
    match slots.iter().position(|s| *s == stored) {
        Some(0) => "pitch",
        Some(1) => "yaw",
        _ => "roll",
    }
}

fn angle_between(a: V3, b: V3) -> f32 {
    match (a.normalized(), b.normalized()) {
        (Some(a), Some(b)) => a.dot(b).clamp(-1.0, 1.0).acos().to_degrees(),
        _ => 90.0,
    }
}

/// What a camera frames: its actors' marks.
fn framed<'a>(stage: &'a Stage, camera: &FramedCamera) -> Vec<&'a ActorMark> {
    camera
        .frames
        .iter()
        .filter_map(|name| stage.actor(name))
        .collect()
}

/// The height of the actors' heads above their floor, in SWTOR units, as
/// the cameras suggest it under `up`: the median of each camera's height
/// above its actors, which conversation shots hold near head height.
fn head_height(stage: &Stage, up: V3) -> f32 {
    let mut heights: Vec<f32> = stage
        .cameras
        .iter()
        .filter_map(|c| {
            let actors = framed(stage, c);
            if actors.is_empty() {
                return None;
            }
            let floor =
                actors.iter().map(|a| a.position.dot(up)).sum::<f32>() / actors.len() as f32;
            Some(c.mark.position.dot(up) - floor)
        })
        .collect();
    if heights.is_empty() {
        return 0.0;
    }
    heights.sort_by(f32::total_cmp);
    heights[heights.len() / 2].max(0.0)
}

fn score(stage: &Stage, euler: &Euler, slots: [usize; 3]) -> Option<(f32, f32)> {
    let up = euler.up;
    let head = head_height(stage, up);
    let (mut total, mut aim, mut n) = (0.0f32, 0.0f32, 0usize);
    for camera in &stage.cameras {
        let actors = framed(stage, camera);
        if actors.is_empty() {
            continue;
        }
        let stored = camera.mark.angles;
        let angles = [stored[slots[0]], stored[slots[1]], stored[slots[2]]];
        let (forward, cam_up) = euler.aim(angles);
        let target = actors.iter().fold(V3::ZERO, |sum, a| sum + a.position)
            * (1.0 / actors.len() as f32)
            + up * head;
        let miss = angle_between(forward, target - camera.mark.position);
        let mut s = miss;
        // Held level: its top near the stage's up, once its pitch is taken out.
        if let Some(level_up) = (up - forward * up.dot(forward)).normalized() {
            let roll = angle_between(level_up, cam_up);
            s += (roll - LEVEL_ROLL).max(0.0);
        }
        let pitch = 90.0 - angle_between(forward, up);
        s += (pitch.abs() - STEEP).max(0.0);
        let floor = actors.iter().map(|a| a.position.dot(up)).sum::<f32>() / actors.len() as f32;
        if camera.mark.position.dot(up) < floor {
            s += BELOW_FLOOR;
        }
        total += s;
        aim += miss;
        n += 1;
    }
    (n > 0).then(|| (total / n as f32, aim / n as f32))
}

/// Every reading of the marks, scored, best first.
pub fn rank(stage: &Stage) -> Vec<Candidate> {
    let mut out = Vec::new();
    for forward in AXES {
        for up in AXES {
            if forward.dot(up).abs() > 0.5 {
                continue;
            }
            for signs in 0..8 {
                let sign = |bit: i32| if signs & (1 << bit) != 0 { -1.0 } else { 1.0 };
                for order in Order::ALL {
                    let euler = Euler {
                        forward,
                        up,
                        yaw_sign: sign(0),
                        pitch_sign: sign(1),
                        roll_sign: sign(2),
                        order,
                    };
                    for slots in SLOTS {
                        if let Some((score, aim_error)) = score(stage, &euler, slots) {
                            out.push(Candidate {
                                euler,
                                slots,
                                score,
                                aim_error,
                            });
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.score.total_cmp(&b.score));
    out
}

fn fov_verdict(stage: &Stage, best: &Candidate) -> FovVerdict {
    let up = best.euler.up;
    let head = head_height(stage, up);
    let mut verdict = FovVerdict {
        both_in_if_vertical: 0,
        both_in_if_horizontal: 0,
        two_actor_shots: 0,
        verdict: None,
    };
    for camera in &stage.cameras {
        let actors = framed(stage, camera);
        if actors.len() < 2 {
            continue;
        }
        verdict.two_actor_shots += 1;
        let (forward, cam_up) = best.euler.aim(best.angles(camera.mark.angles));
        let right = forward.cross(cam_up);
        // The widest the two actors spread across the picture, each side.
        let half = actors
            .iter()
            .map(|a| {
                let d = a.position + up * head - camera.mark.position;
                d.dot(right).atan2(d.dot(forward)).to_degrees().abs()
            })
            .fold(0.0f32, f32::max);
        let fov = camera.mark.field_of_view;
        let horizontal_if_vertical = {
            let h = (fov.to_radians() * 0.5).tan() * ASPECT;
            h.atan().to_degrees()
        };
        if half <= horizontal_if_vertical {
            verdict.both_in_if_vertical += 1;
        }
        if half <= fov * 0.5 {
            verdict.both_in_if_horizontal += 1;
        }
    }
    let (v, h) = (verdict.both_in_if_vertical, verdict.both_in_if_horizontal);
    // A horizontal reading frames less, so it can only frame as many shots
    // or fewer. Vertical wins when it frames clearly more; when both frame
    // the same most shots, the narrower horizontal reading is enough.
    if verdict.two_actor_shots > 0 && v >= h + 2 && v * 2 > verdict.two_actor_shots {
        verdict.verdict = Some(FovAxis::Vertical);
    } else if verdict.two_actor_shots > 0 && v == h && v * 2 > verdict.two_actor_shots {
        verdict.verdict = Some(FovAxis::Horizontal { aspect: ASPECT });
    }
    verdict
}

/// Each actor's nearest other actor, by index.
fn nearest(stage: &Stage, i: usize) -> Option<usize> {
    let a = stage.actors[i].1.position;
    (0..stage.actors.len()).filter(|j| *j != i).min_by(|x, y| {
        (stage.actors[*x].1.position - a)
            .length()
            .total_cmp(&(stage.actors[*y].1.position - a).length())
    })
}

/// Actors talking to each other: pairs that are each other's nearest, so a
/// bystander nearest to one of a pair is left out. Each pair appears once
/// from each side.
fn partners(stage: &Stage) -> Vec<(&ActorMark, &ActorMark)> {
    (0..stage.actors.len())
        .filter_map(|i| {
            let j = nearest(stage, i)?;
            (nearest(stage, j) == Some(i)).then(|| (&stage.actors[i].1, &stage.actors[j].1))
        })
        .collect()
}

fn actor_forward(stage: &Stage, best: &Candidate) -> Option<(V3, f32)> {
    let pairs = partners(stage);
    if pairs.is_empty() {
        return None;
    }
    let up = best.euler.up;
    AXES.iter()
        .filter(|a| a.dot(up).abs() < 0.5)
        .map(|&forward| {
            let euler = Euler {
                forward,
                ..best.euler
            };
            let miss = pairs
                .iter()
                .map(|(a, b)| {
                    // Actor marks store their angles in the same layout as
                    // camera marks.
                    let rotation = euler.rotation(best.angles(a.angles));
                    let facing = rotation.rotate(forward);
                    let toward = b.position - a.position;
                    let level = |v: V3| v - up * v.dot(up);
                    angle_between(level(facing), level(toward))
                })
                .sum::<f32>()
                / pairs.len() as f32;
            (forward, miss)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

fn up_by_spread(stage: &Stage) -> Option<V3> {
    if stage.actors.len() < 3 {
        return None;
    }
    let n = stage.actors.len() as f32;
    let mean = stage
        .actors
        .iter()
        .fold(V3::ZERO, |s, (_, a)| s + a.position)
        * (1.0 / n);
    let spread = |axis: V3| {
        stage
            .actors
            .iter()
            .map(|(_, a)| (a.position - mean).dot(axis).powi(2))
            .sum::<f32>()
            / n
    };
    let axis = [V3::X, V3::Y, V3::Z]
        .into_iter()
        .min_by(|a, b| spread(*a).total_cmp(&spread(*b)))?;
    let cameras = stage
        .cameras
        .iter()
        .map(|c| (c.mark.position - mean).dot(axis))
        .sum::<f32>();
    Some(if cameras < 0.0 { -axis } else { axis })
}

fn actor_spacing(stage: &Stage) -> Option<f32> {
    let mut d: Vec<f32> = partners(stage)
        .iter()
        .map(|(a, b)| (b.position - a.position).length())
        .collect();
    if d.is_empty() {
        return None;
    }
    d.sort_by(f32::total_cmp);
    Some(d[d.len() / 2])
}

/// The conventions a decoded stage settles about itself, and what it found:
/// the winning reading's turns and body facing, the field-of-view verdict,
/// and [`Conventions::GUESS`]'s frame and field of view where the stage
/// cannot settle them (a stage says nothing about the room mapping). `None`
/// when no camera framed an actor the stage has.
pub fn stage_conventions(stage: &fmt_swtor::stg::Stage) -> Option<(Conventions, Findings)> {
    let known = Stage::from_stage(stage);
    let findings = find(&known);
    let best = findings.best()?;
    let conventions = Conventions {
        frame: Conventions::GUESS.frame,
        euler: best.euler,
        fov: findings.fov.verdict.unwrap_or(Conventions::GUESS.fov),
        actor_forward: findings
            .actor_forward
            .map_or(best.euler.forward, |(forward, _)| forward),
    };
    Some((conventions, findings))
}

/// A camera mark as a reading takes it: its angles re-slotted into (pitch,
/// yaw, roll), ready for [`crate::camera::camera_pose`].
pub fn reading_mark(mark: &CameraMark, best: &Candidate) -> CameraMark {
    CameraMark {
        angles: best.angles(mark.angles),
        ..*mark
    }
}

/// Ranks every reading of the stage's marks and settles what else it can.
pub fn find(stage: &Stage) -> Findings {
    let all = rank(stage);
    let tied = all.first().map_or(0, |b| {
        all.iter().take_while(|c| c.score <= b.score + TIE).count()
    });
    let fov = all.first().map_or(
        FovVerdict {
            both_in_if_vertical: 0,
            both_in_if_horizontal: 0,
            two_actor_shots: 0,
            verdict: None,
        },
        |b| fov_verdict(stage, b),
    );
    let actor_forward = all.first().and_then(|b| actor_forward(stage, b));
    Findings {
        ranked: all.iter().take(10).copied().collect(),
        tied,
        fov,
        actor_forward,
        up_by_spread: up_by_spread(stage),
        actor_spacing: actor_spacing(stage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::close;

    /// The angles that aim a mark along `d` under a yaw-pitch-roll
    /// convention, with `roll` added (it does not move where it looks).
    fn aim_angles(e: &Euler, d: V3, roll: f32) -> [f32; 3] {
        assert_eq!(e.order, Order::YawPitchRoll);
        let d = d.normalized().unwrap();
        let (f, u) = (e.forward, e.up);
        let r = f.cross(u);
        let pitch = d.dot(u).asin().to_degrees();
        let yaw = (-d.dot(r)).atan2(d.dot(f)).to_degrees();
        [pitch / e.pitch_sign, yaw / e.yaw_sign, roll / e.roll_sign]
    }

    /// A stage built under `truth`: two actors 2 units apart facing each
    /// other, cameras round them at head height aiming at one or both, the
    /// angles stored in the order `store` gives.
    fn stage(truth: &Euler, store: [usize; 3], actor_forward: V3, rolls: [f32; 6]) -> Stage {
        let up = truth.up;
        let side = truth.forward.cross(up);
        let npc = truth.forward * 1.0;
        let pc = truth.forward * -1.0;
        let head = 1.6;
        // Face each other: NPC1 toward −forward, PC1 toward +forward. The
        // angles are stored in the record's order, as the cameras' are.
        let facing_angles = |toward: V3| {
            let e = Euler {
                forward: actor_forward,
                ..*truth
            };
            let angles = aim_angles(&e, toward, 0.0);
            let mut stored = [0.0; 3];
            for k in 0..3 {
                stored[store[k]] = angles[k];
            }
            stored
        };
        let actors = vec![
            (
                "NPC1".to_string(),
                ActorMark {
                    position: npc,
                    angles: facing_angles(pc - npc),
                },
            ),
            (
                "PC1".to_string(),
                ActorMark {
                    position: pc,
                    angles: facing_angles(npc - pc),
                },
            ),
            (
                "NPC2".to_string(),
                ActorMark {
                    position: side * 6.0 + truth.forward * 0.3,
                    angles: [0.0; 3],
                },
            ),
        ];
        let spots = [
            (side * 2.5 + up * 1.7, vec!["NPC1", "PC1"], 25.0),
            (
                pc + truth.forward * -1.2 + side * 0.4 + up * 1.65,
                vec!["NPC1"],
                15.0,
            ),
            (
                npc + truth.forward * 1.2 - side * 0.4 + up * 1.6,
                vec!["PC1"],
                15.0,
            ),
            (side * -3.0 + up * 1.9, vec!["NPC1", "PC1"], 25.0),
            (
                side * 1.5 + truth.forward * 2.5 + up * 1.4,
                vec!["PC1"],
                18.0,
            ),
            (
                side * 1.0 - truth.forward * 3.0 + up * 2.2,
                vec!["NPC1", "PC1"],
                22.0,
            ),
        ];
        let cameras = spots
            .into_iter()
            .enumerate()
            .map(|(i, (position, frames, fov))| {
                let actors: Vec<V3> = frames
                    .iter()
                    .map(|f| actors.iter().find(|(n, _)| n == f).unwrap().1.position)
                    .collect();
                let target = actors.iter().fold(V3::ZERO, |s, a| s + *a)
                    * (1.0 / actors.len() as f32)
                    + up * head;
                let angles = aim_angles(truth, target - position, rolls[i]);
                // Stored in the record's order: stored[store[k]] = angles[k].
                let mut stored = [0.0; 3];
                for k in 0..3 {
                    stored[store[k]] = angles[k];
                }
                FramedCamera {
                    name: format!("CAM{}", i + 1),
                    mark: CameraMark {
                        position,
                        angles: stored,
                        field_of_view: fov,
                    },
                    frames: frames.into_iter().map(String::from).collect(),
                }
            })
            .collect();
        Stage { cameras, actors }
    }

    fn truth() -> Euler {
        Euler {
            forward: V3::new(0.0, 0.0, -1.0),
            up: V3::Y,
            yaw_sign: -1.0,
            pitch_sign: 1.0,
            roll_sign: 1.0,
            order: Order::YawPitchRoll,
        }
    }

    /// Whether a candidate aims every camera as the truth does.
    fn same_shots(stage: &Stage, truth: &Euler, store: [usize; 3], c: &Candidate) -> bool {
        stage.cameras.iter().all(|cam| {
            let mut angles = [0.0; 3];
            for k in 0..3 {
                angles[k] = cam.mark.angles[store[k]];
            }
            let (want, _) = truth.aim(angles);
            let (got, _) = c.euler.aim(c.angles(cam.mark.angles));
            angle_between(want, got) < 0.5
        })
    }

    #[test]
    fn finds_the_convention_a_stage_was_built_with() {
        let t = truth();
        let store = [0, 1, 2];
        let s = stage(&t, store, V3::new(0.0, 0.0, -1.0), [0.0; 6]);
        let f = find(&s);
        let best = f.best().unwrap();
        // The finder guesses head height from the cameras, so a right
        // reading still misses by a degree or two.
        assert!(best.aim_error < 3.0, "{}", f.report());
        assert!(same_shots(&s, &t, store, best), "{}", f.report());
        assert!(
            close(best.euler.up.dot(V3::Y), 1.0, 1e-4),
            "up: {}",
            f.report()
        );
    }

    #[test]
    fn finds_which_stored_float_is_which() {
        let t = truth();
        // The record stores (yaw, roll, pitch).
        let store = [2, 0, 1];
        let s = stage(&t, store, V3::new(0.0, 0.0, -1.0), [0.0; 6]);
        let f = find(&s);
        let best = f.best().unwrap();
        assert!(same_shots(&s, &t, store, best), "{}", f.report());
        // Pitch and yaw land in the right slots (roll is 0 throughout, so
        // its slot may swap with no harm).
        assert_eq!(best.slots[0], 2, "{}", f.report());
        assert_eq!(best.slots[1], 0, "{}", f.report());
    }

    #[test]
    fn a_wrong_guess_scores_far_worse() {
        let t = truth();
        let s = stage(&t, [0, 1, 2], V3::new(0.0, 0.0, -1.0), [0.0; 6]);
        let best = find(&s).best().copied().unwrap();
        let guess = Candidate {
            euler: Euler::Y_UP_FORWARD_Z,
            slots: [0, 1, 2],
            score: 0.0,
            aim_error: 0.0,
        };
        let (score, aim) = super::score(&s, &guess.euler, guess.slots).unwrap();
        assert!(score > best.score + 20.0 && aim > 20.0, "{score} {aim}");
    }

    #[test]
    fn rolled_marks_still_aim_right_but_hide_the_roll_sign() {
        let t = truth();
        let rolls = [40.0, -35.0, 30.0, 45.0, -40.0, 30.0];
        let s = stage(&t, [0, 1, 2], V3::new(0.0, 0.0, -1.0), rolls);
        let f = find(&s);
        let best = f.best().copied().unwrap();
        assert!(same_shots(&s, &t, [0, 1, 2], &best), "{}", f.report());
        // Flipping the roll sign alone scores the same: the stage cannot
        // tell it.
        let flipped = Euler {
            roll_sign: -best.euler.roll_sign,
            ..best.euler
        };
        let (score, _) = super::score(&s, &flipped, best.slots).unwrap();
        assert!(close(score, best.score, 1e-3));
        assert!(f.report().contains("Roll sign: a stage cannot show it"));
    }

    #[test]
    fn settles_how_bodies_face_and_the_units() {
        let t = truth();
        let forward = V3::X;
        let s = stage(&t, [0, 1, 2], forward, [0.0; 6]);
        let f = find(&s);
        let (got, miss) = f.actor_forward.unwrap();
        assert!(miss < 1.0, "{}", f.report());
        // The facing found must turn the actors toward each other under the
        // winner's own yaw convention.
        let e = Euler {
            forward: got,
            ..f.best().unwrap().euler
        };
        let (npc, pc) = (&s.actors[0].1, &s.actors[1].1);
        let facing = e.rotation(f.best().unwrap().angles(npc.angles)).rotate(got);
        assert!(facing.dot(pc.position - npc.position) > 0.0);
        assert!(close(f.actor_spacing.unwrap(), 2.0, 1e-3));
        assert!(
            close(f.up_by_spread.unwrap().dot(V3::Y), 1.0, 1e-4),
            "{}",
            f.report()
        );
    }

    #[test]
    fn field_of_view_verdict_counts_two_actor_shots() {
        let t = truth();
        let s = stage(&t, [0, 1, 2], V3::new(0.0, 0.0, -1.0), [0.0; 6]);
        let f = find(&s);
        assert_eq!(f.fov.two_actor_shots, 3);
        assert!(f.fov.both_in_if_vertical >= f.fov.both_in_if_horizontal);
    }

    #[test]
    fn finds_another_convention_through_noise() {
        let t = Euler {
            forward: V3::X,
            up: V3::Z,
            yaw_sign: 1.0,
            pitch_sign: -1.0,
            roll_sign: 1.0,
            order: Order::YawPitchRoll,
        };
        // Stored as (roll, pitch, yaw).
        let store = [1, 2, 0];
        let mut s = stage(&t, store, V3::X, [0.0; 6]);
        // A little noise: positions off by up to 4 cm, angles by up to 1°,
        // in a fixed pattern so the test is repeatable.
        let wobble = |i: usize, k: usize| (((i * 7 + k * 13) % 9) as f32 - 4.0) / 4.0;
        for (i, c) in s.cameras.iter_mut().enumerate() {
            c.mark.position =
                c.mark.position + V3::new(wobble(i, 0), wobble(i, 1), wobble(i, 2)) * 0.04;
            for k in 0..3 {
                c.mark.angles[k] += wobble(i, k + 3);
            }
        }
        let f = find(&s);
        let best = f.best().unwrap();
        assert!(best.aim_error < 4.0, "{}", f.report());
        // Where every camera looks agrees with the truth within a few
        // degrees (the noise), whatever equivalent reading won.
        for cam in &s.cameras {
            let mut angles = [0.0; 3];
            for k in 0..3 {
                angles[k] = cam.mark.angles[store[k]];
            }
            let (want, _) = t.aim(angles);
            let (got, _) = best.euler.aim(best.angles(cam.mark.angles));
            assert!(
                angle_between(want, got) < 3.0,
                "{}: {}",
                cam.name,
                f.report()
            );
        }
        assert!(close(best.euler.up.dot(V3::Z), 1.0, 1e-4), "{}", f.report());
        let (facing, miss) = f.actor_forward.unwrap();
        assert!(miss < 1.0 && facing.dot(V3::X) > 0.99, "{}", f.report());
    }

    #[test]
    fn a_decoded_stage_becomes_the_finders_input() {
        let decoded = fmt_swtor::stg::Stage {
            marks: vec![
                fmt_swtor::stg::Mark {
                    name: "CAM1".into(),
                    kind: fmt_swtor::stg::Kind::Camera,
                    place: fmt_swtor::stg::Shape::Vector,
                    position: [0.0, -2.0, 1.7],
                    angles: Some([-3.0, 12.0, 0.0]),
                    angle_shape: Some(fmt_swtor::stg::Shape::Vector),
                    field_of_view: Some(20.0),
                    depth_of_field: None,
                    shot_type: None,
                    frames: vec!["NPC1".into()],
                    frames_refs: vec![],
                    actor_scale: None,
                    actor_action: None,
                    numbers: vec![],
                },
                fmt_swtor::stg::Mark {
                    name: "NPC1".into(),
                    kind: fmt_swtor::stg::Kind::Actor,
                    place: fmt_swtor::stg::Shape::Floats,
                    position: [0.0, 0.0, 0.0],
                    angles: None,
                    angle_shape: None,
                    field_of_view: None,
                    depth_of_field: None,
                    shot_type: None,
                    frames: vec![],
                    frames_refs: vec![],
                    actor_scale: None,
                    actor_action: None,
                    numbers: vec![],
                },
                fmt_swtor::stg::Mark {
                    name: "AUTO1".into(),
                    kind: fmt_swtor::stg::Kind::Auto,
                    place: fmt_swtor::stg::Shape::Vector,
                    position: [1.0, 1.0, 1.0],
                    angles: None,
                    angle_shape: None,
                    field_of_view: None,
                    depth_of_field: None,
                    shot_type: None,
                    frames: vec![],
                    frames_refs: vec![],
                    actor_scale: None,
                    actor_action: None,
                    numbers: vec![],
                },
            ],
            auto_cameras: vec![],
            numbers: vec![1.5],
        };
        let stage = Stage::from_stage(&decoded);
        assert_eq!(stage.cameras.len(), 1);
        assert_eq!(stage.actors.len(), 1, "AUTO marks are presets, not bodies");
        assert_eq!(stage.cameras[0].frames, ["NPC1"]);
        assert_eq!(stage.cameras[0].mark.field_of_view, 20.0);
        // The marks' angles stay in the record's own order.
        assert_eq!(stage.cameras[0].mark.angles, [-3.0, 12.0, 0.0]);
        assert_eq!(stage.actors[0].1.angles, [0.0; 3]);
        // The finder runs on it, and this camera looks toward its actor.
        let findings = find(&stage);
        assert!(findings.best().is_some(), "{}", findings.report());
    }

    #[test]
    fn report_reads() {
        let t = truth();
        let f = find(&stage(&t, [0, 1, 2], V3::new(0.0, 0.0, -1.0), [0.0; 6]));
        let text = f.report();
        assert!(text.starts_with("Best reading: forward"), "{text}");
        assert!(text.contains("Field of view"));
        let empty = find(&Stage::default()).report();
        assert!(empty.starts_with("No camera framed"));
    }
}
