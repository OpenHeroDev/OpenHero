//! `tor occlusion <area id> [--eye x,y,z] [--look x,y,z] [--fov deg]
//! [--sweep [--step deg]]`: what one frame of an area would hide, which
//! structures cover it, and what the pass costs, without a window or a GPU;
//! swept, the same from every way round, so the headings where the pass
//! hides too much stand out and the structure doing it is named.
//!
//! The parts, their boxes, which of them are solid and which are rastered
//! are all `swtor_world`'s, the grid is the viewer's own, and the frame's
//! view, shape and eye height are `play::camera`'s, the same ones the run
//! draws from. So from the same eye this prints what the viewer would do:
//! the same structures, the same props hidden, the same cells covered. It
//! reads each model once and no texture at all, so a whole ship's sweep
//! takes a second or two.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fmt_swtor::area::Area;
use fmt_swtor::math::V3;
use play::camera::{ASPECT, EYE_HEIGHT, FOV_Y, PITCH_LIMIT};
use swtor_story::placeables::area_models_with_placeables;
use swtor_world::areas::{Placed, PlacedPart, placed_parts};
use swtor_world::occlusion::{Box3, COLUMNS, Occluder, Occlusion, Sight, View, occluders_in_frame};
use swtor_world::spawners::{GR2_TO_METRES, placement_turn};
use tor_vfs::Install;

use crate::json;

/// How many structures a hidden part's line names before it says how many
/// more there are.
const NAMED: usize = 3;

/// Degrees between headings when a sweep is asked for and none is given:
/// twenty-four ways round.
const SWEEP_STEP: f32 = 15.0;

/// How many suspects and props a sweep's summary names.
const TOP: usize = 5;

/// How many frames of a sweep are named as the worst.
const WORST: usize = 3;

/// Degrees between a sweep's pitches: level, and up and down in these steps
/// as far as the player's camera can look.
const PITCH_STEP: f32 = 30.0;

/// A structure is a suspect when its box is under this fraction of the
/// prop's on both of its smaller sides — a small thing, or a sliver, hiding
/// something much bigger.
const NARROWER: f32 = 3.0;

/// And when it is under this fraction of the prop's bulk: covering by
/// being nearer is what makes a pair worth looking at.
const BULKIER: f32 = 8.0;

/// What the command line asked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ask<'a> {
    pub eye: Option<&'a str>,
    pub look: Option<&'a str>,
    pub fov: Option<&'a str>,
    /// Turn from the arrival point all the way round, a frame a heading.
    pub sweep: bool,
    /// Degrees between a sweep's headings.
    pub step: Option<&'a str>,
    pub json: bool,
}

/// A camera pose for the check: where the eye is, the way it looks, and its
/// vertical field of view in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub fov_y: f32,
    /// Whether the eye came from the area's arrival path rather than the
    /// command line.
    pub from_arrival: bool,
}

/// The pose the command line asks for, or the arrival path's when it asks
/// for none: the point the player's camera orbits, raised to eye height, and
/// looking the way the arrival point is turned.
pub fn pose(
    area: &Area,
    eye: Option<&str>,
    look: Option<&str>,
    fov: Option<&str>,
) -> Result<Pose, String> {
    let arrival = area
        .arrival()
        .and_then(|path| path.points.first().map(|point| (path, point)));
    let from_arrival = eye.is_none();
    let eye = match (eye, arrival) {
        (Some(text), _) => vec3(text, "--eye")?,
        (None, Some((_, point))) => {
            let at = point.position.map(|x| x * GR2_TO_METRES);
            [at[0], at[1] + EYE_HEIGHT, at[2]]
        }
        (None, None) => {
            return Err(format!(
                "area {} has no arrival path; pass --eye x,y,z",
                area.name
            ));
        }
    };
    let forward = match look {
        Some(text) => vec3(text, "--look")?,
        None => match arrival {
            Some((_, point)) => placement_turn(point.rotation)
                .rotate(V3::new(0.0, 0.0, -1.0))
                .to_array(),
            None => [0.0, 0.0, -1.0],
        },
    };
    let fov_y = match fov {
        Some(text) => text
            .parse::<f32>()
            .map_err(|_| format!("--fov {text}: not a number of degrees"))?,
        None => FOV_Y,
    };
    if !(1.0..179.0).contains(&fov_y) {
        return Err(format!(
            "--fov {fov_y}: a vertical view is between 1 and 179 degrees"
        ));
    }
    Ok(Pose {
        eye,
        forward,
        fov_y,
        from_arrival,
    })
}

/// The view a pose makes: the camera's own frame, its three axes square to
/// each other and of length one. A look straight up or down has no right
/// side to it, and is given Bevy's.
pub fn view(pose: &Pose) -> View {
    let forward = V3::from_array(pose.forward)
        .normalized()
        .unwrap_or(V3::new(0.0, 0.0, -1.0));
    let right = forward.cross(V3::Y).normalized().unwrap_or(V3::X);
    let up = right.cross(forward);
    View {
        eye: pose.eye,
        right: right.to_array(),
        up: up.to_array(),
        forward: forward.to_array(),
        fov_y: pose.fov_y,
        aspect: ASPECT,
    }
}

/// `forward` turned `degrees` about the vertical, counter-clockwise seen
/// from above, in the space the placements are in (x right, y forward, z
/// up). Its rise or fall is kept: a sweep looks round, it does not tilt.
pub fn turned(forward: [f32; 3], degrees: f32) -> [f32; 3] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [
        forward[0] * cos - forward[1] * sin,
        forward[0] * sin + forward[1] * cos,
        forward[2],
    ]
}

/// A direction's heading: the same way, level. A look straight up or down
/// has none, and is given the placements' +y.
fn level(forward: [f32; 3]) -> [f32; 3] {
    let length = (forward[0] * forward[0] + forward[1] * forward[1]).sqrt();
    if length < 1e-6 {
        [0.0, 1.0, 0.0]
    } else {
        [forward[0] / length, forward[1] / length, 0.0]
    }
}

/// The pitches a sweep looks at, from the level up and down: as far as the
/// player's camera can reach, a step at a time.
pub fn pitches() -> Vec<f32> {
    let reach = (PITCH_LIMIT.to_degrees() / PITCH_STEP).floor() * PITCH_STEP;
    let mut out = Vec::new();
    let mut pitch = reach;
    while pitch >= -reach - 1e-3 {
        out.push(pitch);
        pitch -= PITCH_STEP;
    }
    out
}

/// The ways a sweep looks: how far each heading is turned from `base`'s own,
/// the pitch it looks at, and the way it looks — every heading a step at a
/// time all the way round, the pitch going first. A pitch is an elevation
/// from the level, in degrees.
pub fn ways(base: [f32; 3], step: f32) -> Vec<(f32, f32, [f32; 3])> {
    let heading = level(base);
    let count = (360.0 / step).floor().max(1.0) as usize;
    let mut out = Vec::new();
    for pitch in pitches() {
        let (sin, cos) = pitch.to_radians().sin_cos();
        for at in 0..count {
            let turn = at as f32 * step;
            let turned = turned(heading, turn);
            out.push((turn, pitch, [turned[0] * cos, turned[1] * cos, sin]));
        }
    }
    out
}

/// `x,y,z` as a point or a direction.
fn vec3(text: &str, flag: &str) -> Result<[f32; 3], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!("{flag} {text}: three numbers, as x,y,z"));
    }
    let mut out = [0.0; 3];
    for (at, part) in parts.iter().enumerate() {
        out[at] = part
            .parse::<f32>()
            .map_err(|_| format!("{flag} {text}: `{part}` is not a number"))?;
    }
    Ok(out)
}

/// Says what was asked for wrongly and stops.
fn fail(problem: &str) -> ! {
    eprintln!("{problem}");
    std::process::exit(1)
}

/// The area, its parts, and what a frame makes of each of them: what every
/// report this command prints is drawn from.
struct Scene<'a> {
    id: &'a str,
    area: &'a Area,
    placed: &'a [Placed],
    parts: &'a [PlacedPart],
    /// Each part's box and, when it is solid enough to hide what stands
    /// behind it, the structure the pass rasteres.
    props: &'a [(Box3, Option<Occluder>)],
    solid: usize,
    /// Placements whose model could not be read.
    problems: usize,
}

impl Scene<'_> {
    /// A part as the report names it: the model's file name and the part's
    /// number in it.
    fn name(&self, at: usize) -> String {
        let part = &self.parts[at];
        let path = &self.placed[part.placement].path;
        let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
        format!("{file}#{}", part.index)
    }

    /// A part's box in metres, wide by tall by deep.
    fn size(&self, at: usize) -> [f32; 3] {
        self.parts[at].bounds.half().map(|h| h * 2.0)
    }
}

/// One frame's outcome.
struct Frame {
    /// The parts the pass hides, each with the structures that covered it,
    /// as positions in `chosen`.
    hidden: Vec<(usize, Vec<usize>)>,
    /// The parts rastered as structures, in the order they went in.
    chosen: Vec<usize>,
    in_view: usize,
    away: usize,
    columns: u32,
    rows: u32,
    pass: Duration,
}

/// Builds one frame's grid from the box of every part solid enough to hide
/// something, and asks it about every prop: the work the viewer's pass does
/// each frame, on the same selection.
fn frame(view: &View, props: &[(Box3, Option<Occluder>)]) -> Frame {
    let started = Instant::now();
    let mut grid = Occlusion::new(*view, COLUMNS);
    let chosen = occluders_in_frame(view, props);
    for at in &chosen {
        if let Some(occluder) = props[*at].1 {
            grid.add(&occluder);
        }
    }
    let mut hidden = Vec::new();
    let (mut in_view, mut away) = (0, 0);
    for (at, (bounds, _)) in props.iter().enumerate() {
        match grid.sight(bounds) {
            Sight::Hidden => hidden.push((at, grid.covering(bounds))),
            Sight::Visible => in_view += 1,
            Sight::OutOfFrame => away += 1,
        }
    }
    Frame {
        hidden,
        chosen,
        in_view,
        away,
        columns: grid.columns(),
        rows: grid.rows(),
        pass: started.elapsed(),
    }
}

/// What one frame hides, which structures covered it, and what it cost.
pub fn show(install: &Install, id: &str, ask: Ask) {
    let step = match (ask.sweep, ask.step) {
        (false, Some(_)) => fail("--step needs --sweep"),
        (_, None) => SWEEP_STEP,
        (_, Some(text)) => text
            .parse::<f32>()
            .ok()
            .filter(|degrees| (0.0..=360.0).contains(degrees) && *degrees > 0.0)
            .unwrap_or_else(|| fail(&format!("--step {text}: degrees more than 0, at most 360"))),
    };
    let (area, placed, problems) = match area_models_with_placeables(install, id) {
        Ok(found) => found,
        Err(e) => fail(&format!("area {id}: {e}")),
    };
    let pose = pose(&area, ask.eye, ask.look, ask.fov).unwrap_or_else(|e| fail(&e));
    let parts = placed_parts(install, &placed);
    let props: Vec<(Box3, Option<Occluder>)> = parts
        .iter()
        .map(|part| (part.bounds, part.occluder))
        .collect();
    let scene = Scene {
        id,
        area: &area,
        placed: &placed,
        parts: &parts,
        props: &props,
        solid: props.iter().filter(|(_, solid)| solid.is_some()).count(),
        problems: problems.len(),
    };
    if ask.sweep {
        sweep(&scene, &pose, step, ask.json);
    } else {
        single(&scene, &pose, ask.json);
    }
}

/// The frame from one pose, part by part.
fn single(scene: &Scene, pose: &Pose, as_json: bool) {
    let view = view(pose);
    let frame = frame(&view, scene.props);
    let pass_ms = frame.pass.as_secs_f64() * 1000.0;

    if as_json {
        let hidden: Vec<String> = frame
            .hidden
            .iter()
            .map(|(at, covering)| {
                let centre = scene.parts[*at].bounds.centre();
                let covered_by: Vec<String> = covering
                    .iter()
                    .map(|chosen| json::str(&scene.name(frame.chosen[*chosen])))
                    .collect();
                format!(
                    "{{\"part\":{},\"at\":[{:.2},{:.2},{:.2}],\"covered_by\":[{}]}}",
                    json::str(&scene.name(*at)),
                    centre[0],
                    centre[1],
                    centre[2],
                    covered_by.join(",")
                )
            })
            .collect();
        println!(
            "{{\"area\":{},\"placements\":{},\"parts\":{},\"solid\":{},\"rastered\":{},\"grid\":[{},{}],\"eye\":[{:.2},{:.2},{:.2}],\"forward\":[{:.4},{:.4},{:.4}],\"fov_y\":{:.2},\"aspect\":{:.3},\"pass_ms\":{:.3},\"hidden\":{},\"in_view\":{},\"off_frame\":{},\"hidden_parts\":[{}]}}",
            json::str(scene.id),
            scene.placed.len(),
            scene.parts.len(),
            scene.solid,
            frame.chosen.len(),
            frame.columns,
            frame.rows,
            pose.eye[0],
            pose.eye[1],
            pose.eye[2],
            view.forward[0],
            view.forward[1],
            view.forward[2],
            pose.fov_y,
            view.aspect,
            pass_ms,
            frame.hidden.len(),
            frame.in_view,
            frame.away,
            hidden.join(",")
        );
        return;
    }

    println!(
        "area {} ({}): {} placements, {} parts, {} solid enough to hide what stands behind them{}",
        scene.area.name,
        scene.id,
        scene.placed.len(),
        scene.parts.len(),
        scene.solid,
        if scene.problems > 0 {
            format!("; {} could not be read", scene.problems)
        } else {
            String::new()
        },
    );
    println!(
        "view: eye ({:.1}, {:.1}, {:.1}), forward ({:.2}, {:.2}, {:.2}), {:.0} deg vertical, {:.3}:1{}",
        pose.eye[0],
        pose.eye[1],
        pose.eye[2],
        view.forward[0],
        view.forward[1],
        view.forward[2],
        pose.fov_y,
        view.aspect,
        if pose.from_arrival {
            ", eye from the arrival path"
        } else {
            ""
        }
    );
    println!(
        "grid: {}x{}, {} structures rastered of the {} solid",
        frame.columns,
        frame.rows,
        frame.chosen.len(),
        scene.solid
    );
    println!(
        "pass: {pass_ms:.2} ms, {} parts hidden, {} in view, {} off frame",
        frame.hidden.len(),
        frame.in_view,
        frame.away
    );
    for (at, covering) in &frame.hidden {
        let centre = scene.parts[*at].bounds.centre();
        let names: Vec<String> = covering
            .iter()
            .map(|chosen| scene.name(frame.chosen[*chosen]))
            .collect();
        let more = names.len().saturating_sub(NAMED);
        println!(
            "  {} at ({:.1}, {:.1}, {:.1}): hidden by {}{}",
            scene.name(*at),
            centre[0],
            centre[1],
            centre[2],
            names
                .iter()
                .take(NAMED)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        );
    }
}

/// One frame of a sweep: the way it looked, and what it made of the area.
#[derive(Debug, Clone, Copy)]
struct Sample {
    turn: f32,
    pitch: f32,
    hidden: usize,
    in_view: usize,
    away: usize,
    pass: Duration,
    /// The structure that hid the most props here, and how many.
    most: Option<(usize, usize)>,
}

/// A pair that looks wrong: a structure much smaller than the prop it hid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Suspect {
    prop: usize,
    coverer: usize,
    /// How many frames hid the prop through it.
    frames: usize,
}

/// What a sweep counted, frame by frame: how many hid each part, and how
/// many hid it through each structure. Plain counting, so a test can hand it
/// made-up frames and read an answer with no install in sight.
#[derive(Debug, Clone, Default)]
struct Tally {
    frames: usize,
    hidden_from: Vec<usize>,
    /// Each prop and the structure it was hidden by, and the frames it was.
    pairs: BTreeMap<(usize, usize), usize>,
}

impl Tally {
    fn new(parts: usize) -> Tally {
        Tally {
            frames: 0,
            hidden_from: vec![0; parts],
            pairs: BTreeMap::new(),
        }
    }

    /// One frame's hiding: each prop, and the structures that covered it.
    fn add(&mut self, hidden: &[(usize, Vec<usize>)]) {
        self.frames += 1;
        for (prop, coverers) in hidden {
            self.hidden_from[*prop] += 1;
            for coverer in coverers {
                *self.pairs.entry((*prop, *coverer)).or_insert(0) += 1;
            }
        }
    }

    /// The parts hidden from every frame, in part order.
    fn everywhere(&self) -> Vec<usize> {
        (0..self.hidden_from.len())
            .filter(|at| self.frames > 0 && self.hidden_from[*at] == self.frames)
            .collect()
    }

    /// The pairs that look wrong, worst first: those where the prop's box is
    /// much the larger of the two.
    fn suspects(&self, sizes: &[[f32; 3]]) -> Vec<Suspect> {
        let mut out: Vec<(f32, Suspect)> = self
            .pairs
            .iter()
            .filter(|((prop, coverer), _)| looks_wrong(sizes[*coverer], sizes[*prop]))
            .map(|(&(prop, coverer), &frames)| {
                (
                    volume(sizes[prop]) / volume(sizes[coverer]).max(1e-6),
                    Suspect {
                        prop,
                        coverer,
                        frames,
                    },
                )
            })
            .collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.into_iter().map(|(_, suspect)| suspect).collect()
    }
}

/// Whether a structure's box looks too small to have covered the prop it
/// did: under a third of the prop on both of its smaller sides, and under an
/// eighth of its bulk. A wall is long in two sides, so it never is — hiding
/// what stands behind it is what it is for. A crate in front of a bulkhead,
/// or a rod in front of a crate, is worth a look.
fn looks_wrong(structure: [f32; 3], prop: [f32; 3]) -> bool {
    let structure = extents(structure);
    let prop = extents(prop);
    structure[0] * NARROWER <= prop[0]
        && structure[1] * NARROWER <= prop[1]
        && volume(prop) >= BULKIER * volume(structure)
}

/// A box's sides, smallest first.
fn extents(size: [f32; 3]) -> [f32; 3] {
    let mut out = size;
    out.sort_by(f32::total_cmp);
    out
}

/// A box's bulk, in cubic metres.
fn volume(size: [f32; 3]) -> f32 {
    size[0].abs() * size[1].abs() * size[2].abs()
}

/// The structure that hid the most props in one frame, and how many.
fn most_hiding(hidden: &[(usize, Vec<usize>)], parts: usize) -> Option<(usize, usize)> {
    let mut by = vec![0usize; parts];
    for (_, coverers) in hidden {
        for coverer in coverers {
            by[*coverer] += 1;
        }
    }
    by.iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .max_by_key(|(_, count)| **count)
        .map(|(at, count)| (at, *count))
}

/// How far a point is from the eye, in metres.
fn distance(eye: [f32; 3], at: [f32; 3]) -> f32 {
    let d = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// A pitch as a line reads it: level, or so many degrees up or down.
fn pitch_text(pitch: f32) -> String {
    if pitch.abs() < 0.5 {
        "level".into()
    } else if pitch > 0.0 {
        format!("{pitch:.0} deg up")
    } else {
        format!("{:.0} deg down", -pitch)
    }
}

/// What a report says about the parts: what each is called, how big its box
/// is in metres, and how far it is from the eye. Plain slices, so a test can
/// write made-up parts and read the words a sweep would print.
struct Parts {
    names: Vec<String>,
    sizes: Vec<[f32; 3]>,
    distances: Vec<f32>,
}

/// The words a sweep prints, from the frames it took: each pitch's range, the
/// summary, the worst frames, what it cost, the pairs that look wrong and the
/// props hidden from every way. Nothing here needs an install or a GPU.
fn report(
    samples: &[Sample],
    parts: &Parts,
    suspects: &[Suspect],
    everywhere: &[usize],
    pass_ms: f64,
) -> Vec<String> {
    let mut out = Vec::new();
    for pitch in pitches() {
        let row: Vec<&Sample> = samples
            .iter()
            .filter(|sample| sample.pitch == pitch)
            .collect();
        if row.is_empty() {
            continue;
        }
        let counts: Vec<usize> = row.iter().map(|sample| sample.hidden).collect();
        let average = counts.iter().sum::<usize>() as f32 / counts.len() as f32;
        let most = row.iter().max_by_key(|sample| sample.hidden).copied();
        out.push(format!(
            "  {:>9}: {} to {} hidden ({average:.0} on average){}",
            pitch_text(pitch),
            counts.iter().min().copied().unwrap_or(0),
            counts.iter().max().copied().unwrap_or(0),
            match most {
                Some(sample) => format!(", most at +{:.0} deg", sample.turn),
                None => String::new(),
            }
        ));
    }
    let average = samples.iter().map(|sample| sample.hidden).sum::<usize>() as f32
        / samples.len().max(1) as f32;
    let least = samples.iter().min_by_key(|sample| sample.hidden);
    let most = samples.iter().max_by_key(|sample| sample.hidden);
    out.push(format!(
        "summary: {} to {} of {} hidden a frame ({average:.0} on average), least at +{:.0} deg {}, most at +{:.0} deg {}",
        least.map_or(0, |sample| sample.hidden),
        most.map_or(0, |sample| sample.hidden),
        parts.sizes.len(),
        least.map_or(0.0, |sample| sample.turn),
        pitch_text(least.map_or(0.0, |sample| sample.pitch)),
        most.map_or(0.0, |sample| sample.turn),
        pitch_text(most.map_or(0.0, |sample| sample.pitch))
    ));
    let mut worst: Vec<&Sample> = samples.iter().collect();
    worst.sort_by_key(|sample| std::cmp::Reverse(sample.hidden));
    if worst.first().is_some_and(|sample| sample.hidden > 0) {
        out.push("worst:".to_string());
        for sample in worst.iter().take(WORST) {
            out.push(format!(
                "  +{:.0} deg {}, {} of {} hidden ({} in view, {} off frame), {:.2} ms{}",
                sample.turn,
                pitch_text(sample.pitch),
                sample.hidden,
                parts.sizes.len(),
                sample.in_view,
                sample.away,
                sample.pass.as_secs_f64() * 1000.0,
                match sample.most {
                    Some((at, count)) => format!(", most by {} ({count})", parts.names[at]),
                    None => String::new(),
                }
            ));
        }
    }
    out.push(format!(
        "cost: {pass_ms:.1} ms for {} frames, {:.2} ms each",
        samples.len(),
        pass_ms / samples.len().max(1) as f64
    ));
    if suspects.is_empty() {
        out.push("suspects: none; nothing hid a prop much smaller than itself".to_string());
    } else {
        out.push(format!(
            "suspects: {} structure/prop pairs look wrong, worst first",
            suspects.len()
        ));
        for suspect in suspects.iter().take(TOP) {
            let coverer = parts.sizes[suspect.coverer];
            let prop = parts.sizes[suspect.prop];
            out.push(format!(
                "  {} ({:.1} x {:.1} x {:.1} m, {:.1} m away) hid {} ({:.1} x {:.1} x {:.1} m, {:.1} m away) in {} of {} frames, 1/{:.0} of its bulk",
                parts.names[suspect.coverer],
                coverer[0],
                coverer[1],
                coverer[2],
                parts.distances[suspect.coverer],
                parts.names[suspect.prop],
                prop[0],
                prop[1],
                prop[2],
                parts.distances[suspect.prop],
                suspect.frames,
                samples.len(),
                volume(prop) / volume(coverer).max(1e-6)
            ));
        }
        if suspects.len() > TOP {
            out.push(format!("  and {} more", suspects.len() - TOP));
        }
    }
    if !everywhere.is_empty() {
        let more = everywhere.len().saturating_sub(TOP);
        let named: Vec<&str> = everywhere
            .iter()
            .take(TOP)
            .map(|at| parts.names[*at].as_str())
            .collect();
        out.push(format!(
            "everywhere: {} hidden from all {} frames{}",
            named.join(", "),
            samples.len(),
            if more > 0 {
                format!(", and {more} more")
            } else {
                String::new()
            }
        ));
    }
    out
}

/// The frame from every way round the point: where the pass hides most,
/// which structures do it, and the coverings that look wrong.
fn sweep(scene: &Scene, base: &Pose, step: f32, as_json: bool) {
    let parts = Parts {
        names: (0..scene.parts.len()).map(|at| scene.name(at)).collect(),
        sizes: (0..scene.parts.len()).map(|at| scene.size(at)).collect(),
        distances: (0..scene.parts.len())
            .map(|at| distance(base.eye, scene.parts[at].bounds.centre()))
            .collect(),
    };
    let mut tally = Tally::new(scene.parts.len());
    let mut samples = Vec::new();
    let mut total = Duration::ZERO;
    for (turn, pitch, forward) in ways(base.forward, step) {
        let view = view(&Pose { forward, ..*base });
        let frame = frame(&view, scene.props);
        total += frame.pass;
        let hiding: Vec<(usize, Vec<usize>)> = frame
            .hidden
            .iter()
            .map(|(part, covering)| (*part, covering.iter().map(|at| frame.chosen[*at]).collect()))
            .collect();
        tally.add(&hiding);
        samples.push(Sample {
            turn,
            pitch,
            hidden: frame.hidden.len(),
            in_view: frame.in_view,
            away: frame.away,
            pass: frame.pass,
            most: most_hiding(&hiding, scene.parts.len()),
        });
    }
    let pass_ms = total.as_secs_f64() * 1000.0;
    let everywhere = tally.everywhere();
    let suspects = tally.suspects(&parts.sizes);

    if as_json {
        let frames: Vec<String> = samples
            .iter()
            .map(|sample| {
                let most = match sample.most {
                    Some((at, count)) => format!(
                        ",\"most_by\":{},\"most_by_hides\":{count}",
                        json::str(&scene.name(at))
                    ),
                    None => String::new(),
                };
                format!(
                    "{{\"turn\":{:.1},\"pitch\":{:.1},\"hidden\":{},\"in_view\":{},\"off_frame\":{},\"pass_ms\":{:.3}{most}}}",
                    sample.turn,
                    sample.pitch,
                    sample.hidden,
                    sample.in_view,
                    sample.away,
                    sample.pass.as_secs_f64() * 1000.0
                )
            })
            .collect();
        let suspects: Vec<String> = suspects
            .iter()
            .map(|suspect| {
                let coverer = scene.size(suspect.coverer);
                let prop = scene.size(suspect.prop);
                format!(
                    "{{\"prop\":{},\"coverer\":{},\"frames\":{},\"prop_size\":[{:.2},{:.2},{:.2}],\"coverer_size\":[{:.2},{:.2},{:.2}],\"bulk\":{:.1}}}",
                    json::str(&scene.name(suspect.prop)),
                    json::str(&scene.name(suspect.coverer)),
                    suspect.frames,
                    prop[0],
                    prop[1],
                    prop[2],
                    coverer[0],
                    coverer[1],
                    coverer[2],
                    volume(prop) / volume(coverer).max(1e-6)
                )
            })
            .collect();
        let everywhere: Vec<String> = everywhere
            .iter()
            .map(|at| json::str(&scene.name(*at)))
            .collect();
        println!(
            "{{\"area\":{},\"placements\":{},\"parts\":{},\"solid\":{},\"eye\":[{:.2},{:.2},{:.2}],\"fov_y\":{:.2},\"aspect\":{:.3},\"step\":{step:.1},\"pitch_step\":{PITCH_STEP:.1},\"frames\":[{}],\"pass_ms\":{pass_ms:.3},\"everywhere\":[{}],\"suspects\":[{}]}}",
            json::str(scene.id),
            scene.placed.len(),
            scene.parts.len(),
            scene.solid,
            base.eye[0],
            base.eye[1],
            base.eye[2],
            base.fov_y,
            ASPECT,
            frames.join(","),
            everywhere.join(","),
            suspects.join(",")
        );
        return;
    }

    println!(
        "area {} ({}): {} placements, {} parts, {} solid enough to hide what stands behind them{}",
        scene.area.name,
        scene.id,
        scene.placed.len(),
        scene.parts.len(),
        scene.solid,
        if scene.problems > 0 {
            format!("; {} could not be read", scene.problems)
        } else {
            String::new()
        },
    );
    let pitches = pitches();
    println!(
        "sweep: eye ({:.1}, {:.1}, {:.1}), {:.0} deg vertical, {:.3}:1, {} headings every {:.0} deg from {}, {} pitches every {:.0} deg, {:.0} up to {:.0} down",
        base.eye[0],
        base.eye[1],
        base.eye[2],
        base.fov_y,
        ASPECT,
        (360.0 / step).floor().max(1.0),
        step,
        if base.from_arrival {
            "the arrival's way"
        } else {
            "the way given"
        },
        pitches.len(),
        PITCH_STEP,
        pitches.first().copied().unwrap_or(0.0),
        pitches.last().copied().unwrap_or(0.0)
    );
    for line in report(&samples, &parts, &suspects, &everywhere, pass_ms) {
        println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::{Path, PathPoint};
    use fmt_swtor::math::Quat;

    fn area(points: Vec<PathPoint>) -> Area {
        Area {
            rooms: vec!["cockpit".into()],
            assets: vec![],
            paths: if points.is_empty() {
                vec![]
            } else {
                vec![Path {
                    id: 1,
                    name: "Arrival_Jedi_Knight".into(),
                    fqn: String::new(),
                    color: [1.0; 4],
                    circular: false,
                    smooth: false,
                    points,
                }]
            },
            name: "ship".into(),
            id: 5,
        }
    }

    #[test]
    fn a_pose_is_read_from_three_numbers() {
        assert_eq!(vec3("1, 2.5,-3", "--eye").unwrap(), [1.0, 2.5, -3.0]);
        assert!(vec3("1,2", "--eye").unwrap_err().contains("three numbers"));
        assert!(vec3("1,2,x", "--look").unwrap_err().contains("`x`"));
    }

    #[test]
    fn the_arrival_path_gives_the_pose_when_none_is_asked_for() {
        let place = PathPoint {
            id: 2,
            position: [1.0, 2.0, 3.0],
            // A quarter turn about the vertical.
            rotation: [0.0, 90.0, 0.0],
            properties: String::new(),
        };
        let pose = pose(&area(vec![place]), None, None, None).unwrap();
        // Metres, and the camera's own height above the path's point, from
        // the one place the run and the report both read.
        assert_eq!(pose.eye, [10.0, 20.0 + EYE_HEIGHT, 30.0]);
        assert!(pose.from_arrival);
        assert_eq!(pose.fov_y, FOV_Y);
        assert_eq!(view(&pose).aspect, ASPECT);
        // Turned a quarter about y, Bevy's forward (-z) points along -x.
        assert!(pose.forward[2].abs() < 1e-5, "{:?}", pose.forward);
        assert!(pose.forward[0].abs() > 0.99, "{:?}", pose.forward);
    }

    #[test]
    fn an_area_with_no_arrival_path_needs_an_eye() {
        let err = pose(&area(vec![]), None, None, None).unwrap_err();
        assert!(err.contains("no arrival path"), "{err}");
        let asked = pose(&area(vec![]), Some("1,2,3"), Some("0,0,-1"), None).unwrap();
        assert_eq!(asked.eye, [1.0, 2.0, 3.0]);
        assert!(!asked.from_arrival);
    }

    #[test]
    fn the_view_is_square_and_looks_where_it_is_told() {
        let pose = Pose {
            eye: [0.0; 3],
            forward: [0.0, 0.0, -2.0],
            fov_y: 60.0,
            from_arrival: false,
        };
        let frame = view(&pose);
        assert_eq!(frame.forward, [0.0, 0.0, -1.0], "normalised");
        assert_eq!(frame.right, [1.0, 0.0, 0.0]);
        assert_eq!(frame.up, [0.0, 1.0, 0.0]);
        // A look straight up has no right side; it still gets a frame.
        let upright = view(&Pose {
            forward: [0.0, 1.0, 0.0],
            ..pose
        });
        assert!(upright.right[0].abs() > 0.99 || upright.right[2].abs() > 0.99);
    }

    #[test]
    fn a_sweep_turns_all_the_way_round_and_looks_up_and_down() {
        // Looking along the placements' +y, a quarter turn to the left is
        // -x, another is -y.
        let base = [0.0, 1.0, 0.0];
        let quarter = turned(base, 90.0);
        assert!(quarter[0].abs() > 0.99 && quarter[0] < 0.0, "{quarter:?}");
        assert!(quarter[1].abs() < 1e-6, "{quarter:?}");
        let half = turned(base, 180.0);
        assert!(half[1] < -0.99, "{half:?}");
        // A look with a rise keeps it.
        assert_eq!(turned([0.0, 1.0, 0.5], 90.0)[2], 0.5);

        let looking = pitches();
        assert!(looking.len() > 2, "level and both ways: {looking:?}");
        assert!(looking.contains(&0.0), "{looking:?}");
        assert_eq!(looking[0], -looking[looking.len() - 1], "even either way");
        // The player's camera cannot look further than its own limit.
        for pitch in &looking {
            assert!(pitch.abs() <= PITCH_LIMIT.to_degrees(), "{looking:?}");
        }

        let looked = ways(base, 90.0);
        assert_eq!(looked.len(), 4 * looking.len());
        // Each pitch goes all the way round, and the level start is the way
        // the sweep was asked to look.
        let straight = looked
            .iter()
            .find(|(turn, pitch, _)| *turn == 0.0 && *pitch == 0.0);
        assert_eq!(straight.map(|(_, _, forward)| forward), Some(&base));
        let up = looked
            .iter()
            .find(|(turn, pitch, _)| *turn == 0.0 && *pitch > 0.0)
            .expect("a look up");
        assert!(
            (up.2[2] - up.1.to_radians().sin()).abs() < 1e-5,
            "a look up is raised by its pitch: {up:?}"
        );
        assert!(up.2[2] > 0.5, "{up:?}");
        assert!((looked[3].0 - 270.0).abs() < 1e-5);
        assert_eq!(ways(base, 15.0).len(), 24 * looking.len());
        // A step that does not divide the circle stops before repeating it.
        assert_eq!(ways(base, 7.0).len(), 51 * looking.len());
        assert_eq!(ways(base, 360.0).len(), looking.len());
    }

    #[test]
    fn a_wall_hiding_what_stands_behind_it_is_no_suspect() {
        // Long in two sides: hiding a crate, or a bigger hull plate, is what
        // a wall is for, so neither is named.
        assert!(!looks_wrong([6.0, 4.0, 0.2], [1.0, 1.0, 1.0]));
        assert!(!looks_wrong([6.0, 4.0, 0.2], [12.0, 8.0, 0.5]));
        // A crate standing in for a bulkhead, or a rod for a crate, is.
        assert!(looks_wrong([0.5, 0.4, 0.6], [2.0, 1.5, 3.0]));
        assert!(looks_wrong([0.05, 0.05, 2.0], [1.5, 1.5, 1.5]));
        // And a prop no bigger than the thing in front of it is no worry.
        assert!(!looks_wrong([0.5, 0.4, 0.6], [0.6, 0.6, 0.7]));
    }

    #[test]
    fn the_tally_counts_frames_and_names_the_pairs_that_look_wrong() {
        // Three frames: the crate (1) hides the bulkhead (2) in all of them,
        // and the wall (0) hides it in two.
        let mut tally = Tally::new(3);
        tally.add(&[(2, vec![1]), (1, vec![0])]);
        tally.add(&[(2, vec![1])]);
        tally.add(&[(2, vec![1]), (1, vec![0])]);
        assert_eq!(tally.everywhere(), vec![2], "only the bulkhead, always");
        let sizes = vec![
            [6.0, 0.3, 4.0], // a wall, however it is turned
            [0.2, 0.2, 0.2], // a crate
            [2.0, 1.0, 3.0], // a bulkhead
        ];
        assert_eq!(
            tally.suspects(&sizes),
            vec![Suspect {
                prop: 2,
                coverer: 1,
                frames: 3
            }],
            "the crate only, not the wall"
        );
    }

    #[test]
    fn a_frame_names_the_structure_that_hid_the_most() {
        let hidden = vec![(0, vec![3]), (1, vec![3]), (2, vec![4, 3])];
        assert_eq!(most_hiding(&hidden, 5), Some((3, 3)));
        assert_eq!(most_hiding(&[], 5), None);
    }

    /// A wall across the view and a prop behind it: one frame's plumbing,
    /// selection and all, without a GPU.
    #[test]
    fn a_frame_hides_what_a_structure_covers() {
        let wall = Box3::new([-6.0, -4.0, -2.2], [6.0, 4.0, -2.0]);
        let prop = Box3::new([-0.2, -0.2, -5.2], [0.2, 0.2, -4.8]);
        let props = vec![
            (prop, None),
            (
                wall,
                Some(Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            ),
        ];
        let view = View {
            eye: [0.0; 3],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            fov_y: FOV_Y,
            aspect: ASPECT,
        };
        let one = frame(&view, &props);
        assert_eq!(one.chosen, vec![1], "the wall is the only structure");
        assert_eq!(one.hidden.len(), 1, "the prop behind it");
        assert_eq!(one.hidden[0].0, 0);
        assert_eq!(one.hidden[0].1, vec![0], "covered by the wall");
        // The same prop, once the wall is out of the frame, is seen.
        let aside = View {
            forward: [1.0, 0.0, 0.0],
            right: [0.0, 0.0, 1.0],
            ..view
        };
        assert_eq!(frame(&aside, &props).hidden.len(), 0);
    }

    #[test]
    fn a_part_is_named_by_its_model_and_number() {
        let placed = vec![Placed {
            room: "main".into(),
            path: r"\world\areas\ship\prop.gr2".into(),
            position: [0.0; 3],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            model: std::sync::Arc::new(fmt_swtor::gr2::Model {
                kind: fmt_swtor::gr2::Kind::Model,
                bounds: Default::default(),
                meshes: vec![],
                materials: vec![],
                skeleton: vec![],
                attachments: vec![],
            }),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        }];
        let parts = vec![PlacedPart {
            placement: 0,
            index: 2,
            material: None,
            bounds: Box3::new([0.0; 3], [2.0, 4.0, 6.0]),
            occluder: None,
        }];
        let props = vec![(parts[0].bounds, None)];
        let scene = Scene {
            id: "ship",
            area: &area(vec![]),
            placed: &placed,
            parts: &parts,
            props: &props,
            solid: 0,
            problems: 0,
        };
        assert_eq!(scene.name(0), "prop.gr2#2");
        assert_eq!(scene.size(0), [2.0, 4.0, 6.0]);
    }

    /// The words a sweep prints, from frames a test made up: no install, no
    /// area, no GPU.
    #[test]
    fn a_sweep_reports_every_pitch_the_worst_frames_and_the_suspects() {
        let frames = |pitch: f32, hidden: [usize; 3]| -> Vec<Sample> {
            hidden
                .iter()
                .enumerate()
                .map(|(at, count)| Sample {
                    turn: at as f32 * 120.0,
                    pitch,
                    hidden: *count,
                    in_view: 10,
                    away: 2,
                    pass: Duration::from_micros(300),
                    most: Some((1, *count)),
                })
                .collect()
        };
        let mut samples = frames(60.0, [2, 4, 3]);
        samples.extend(frames(0.0, [5, 9, 7]));
        let parts = Parts {
            names: vec![
                "wall.gr2#0".into(),
                "crate.gr2#1".into(),
                "bulkhead.gr2#2".into(),
            ],
            sizes: vec![[6.0, 4.0, 0.3], [0.5, 0.4, 0.6], [2.0, 1.5, 3.0]],
            distances: vec![1.0, 2.1, 7.8],
        };
        let lines = report(
            &samples,
            &parts,
            &[Suspect {
                prop: 2,
                coverer: 1,
                frames: 4,
            }],
            &[2],
            0.36,
        );
        let text = lines.join("\n");
        // A row for each pitch looked at, and none for the ones that were not.
        assert!(
            text.contains("60 deg up: 2 to 4 hidden (3 on average), most at +120 deg"),
            "{text}"
        );
        assert!(
            text.contains("level: 5 to 9 hidden (7 on average), most at +120 deg"),
            "{text}"
        );
        assert!(
            !text.contains("30 deg"),
            "only the pitches looked at: {text}"
        );
        assert!(
            text.contains("summary: 2 to 9 of 3 hidden a frame"),
            "{text}"
        );
        assert!(
            text.contains("worst:\n  +120 deg level, 9 of 3 hidden"),
            "{text}"
        );
        assert!(
            text.contains("most by crate.gr2#1 (9)"),
            "the worst frame names what hid it: {text}"
        );
        assert!(
            text.contains("cost: 0.4 ms for 6 frames, 0.06 ms each"),
            "{text}"
        );
        assert!(
            text.contains("crate.gr2#1 (0.5 x 0.4 x 0.6 m, 2.1 m away) hid bulkhead.gr2#2 (2.0 x 1.5 x 3.0 m, 7.8 m away) in 4 of 6 frames, 1/75 of its bulk"),
            "{text}"
        );
        assert!(
            text.contains("everywhere: bulkhead.gr2#2 hidden from all 6 frames"),
            "{text}"
        );
        // A sweep that found nothing wrong says so, and names no suspects.
        let quiet = report(&samples, &parts, &[], &[], 0.36).join("\n");
        assert!(quiet.contains("suspects: none"), "{quiet}");
        assert!(!quiet.contains("everywhere:"), "{quiet}");
        assert!(!quiet.contains("structure/prop pairs"), "{quiet}");
    }
}
