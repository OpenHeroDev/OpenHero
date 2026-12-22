//! `tor walk <area id>`: the capsule walks from an area's arrival point for a
//! number of ticks and prints where it ends up, so collision can be checked
//! without opening the viewer.
//!
//! It walks the same geometry the viewer builds (`Collision::from_placed`) and
//! steps it the way the viewer does (`Collision::step` at the sim's tick), so
//! a floor missing under the arrival point, a wall that does not stop you or a
//! step that is too tall all show up here as a number.

use fmt_swtor::math::{Quat, V3};
use swtor_world::collision::{Body, Collision, Motion};
use swtor_story::placeables::area_models_with_placeables;
use swtor_world::spawners::GR2_TO_METRES;
use tor_vfs::Install;

use crate::json;

/// The sim's tick; the viewer steps collision once for each.
const TICK: f32 = 0.025;

/// What to walk.
pub struct Ask {
    pub id: String,
    pub steps: usize,
    /// Degrees from the area's forward (-z), as placements turn models.
    /// `None` takes the arrival point's own yaw.
    pub heading: Option<f32>,
    /// Metres walked per tick.
    pub stride: f32,
    pub json: bool,
}

/// What a walk found.
struct Report {
    area: String,
    placements: usize,
    triangles: usize,
    start: V3,
    end: V3,
    heading: f32,
    steps: usize,
    stride: f32,
    grounded: bool,
    problems: Vec<String>,
}

impl Report {
    fn walked(&self) -> f32 {
        let (x, z) = (self.end.x - self.start.x, self.end.z - self.start.z);
        (x * x + z * z).sqrt()
    }

    /// How far it fell, if it fell.
    fn fell(&self) -> f32 {
        (self.start.y - self.end.y).max(0.0)
    }

    fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "{}: {} triangles from {} placements; {} rooms not read",
            self.area,
            self.triangles,
            self.placements,
            self.problems.len()
        )];
        out.push(format!(
            "  from {:.2},{:.2},{:.2} heading {:.0} degrees, {} steps of {:.2} m",
            self.start.x, self.start.y, self.start.z, self.heading, self.steps, self.stride
        ));
        let mut end = format!(
            "  end  {:.2},{:.2},{:.2}: {}",
            self.end.x,
            self.end.y,
            self.end.z,
            if self.grounded {
                "standing on the floor"
            } else {
                "in the air, nothing under it"
            }
        );
        end.push_str(&format!(
            "; walked {:.2} m of {:.2} m planned",
            self.walked(),
            self.steps as f32 * self.stride
        ));
        if self.fell() > 0.01 {
            end.push_str(&format!(", fell {:.2} m", self.fell()));
        }
        out.push(end);
        for problem in &self.problems {
            out.push(format!("  room not read: {problem}"));
        }
        out
    }

    fn json(&self) -> String {
        let point = |p: V3| format!("[{:.3},{:.3},{:.3}]", p.x, p.y, p.z);
        let problems: Vec<String> = self.problems.iter().map(|p| json::str(p)).collect();
        format!(
            "{{\"area\":{},\"triangles\":{},\"placements\":{},\"steps\":{},\"stride\":{:.3},\"heading\":{:.1},\"from\":{},\"to\":{},\"grounded\":{},\"walked\":{:.3},\"problems\":[{}]}}",
            json::str(&self.area),
            self.triangles,
            self.placements,
            self.steps,
            self.stride,
            self.heading,
            point(self.start),
            point(self.end),
            self.grounded,
            self.walked(),
            problems.join(",")
        )
    }
}

/// Walk it, and print what happened.
pub fn show(install: &Install, ask: &Ask) {
    match run(install, ask) {
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
        Ok(report) => {
            if ask.json {
                println!("{}", report.json());
            } else {
                for line in report.lines() {
                    println!("{line}");
                }
            }
        }
    }
}

fn run(install: &Install, ask: &Ask) -> Result<Report, String> {
    let (area, placed, problems) = area_models_with_placeables(install, &ask.id)?;
    let walked: Vec<_> = placed
        .into_iter()
        .filter(swtor_story::placeables::blocks_walking)
        .collect();
    let placed = walked;
    let collision = Collision::from_placed(&placed);
    let Some(point) = area.arrival().and_then(|p| p.points.first()) else {
        return Err(format!("area {}: no arrival point", area.name));
    };
    let start = V3::from_array(point.position) * GR2_TO_METRES;
    let heading = ask
        .heading
        .unwrap_or_else(|| point.rotation[1].to_degrees());
    // The area reads x right, y up, -z forward; a heading turns like a
    // placement does.
    let forward = Quat::from_axis_degrees(V3::Y, heading).rotate(V3::new(0.0, 0.0, -1.0));
    let body = Body::default();
    let mut motion = Motion {
        feet: start,
        ..Default::default()
    };
    for _ in 0..ask.steps {
        collision.step(&body, &mut motion, forward * ask.stride, TICK);
    }
    Ok(Report {
        area: area.name.clone(),
        placements: placed.len(),
        triangles: collision.len(),
        start,
        end: motion.feet,
        heading,
        steps: ask.steps,
        stride: ask.stride,
        grounded: motion.grounded,
        problems,
    })
}
