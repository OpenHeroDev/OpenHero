//! Lightning nodes, simulated and drawn the way the client does it.
//!
//! The simulation runs in effect file units. One effect unit is
//! [`FX_TO_METRES`] metres. The node's start and end points and the camera are
//! converted into effect units, and the ribbon is converted back to metres.
//! `docs/FX-LIGHTNING-SPEC.md` describes every step.

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxlightning::LightningSpec;
use fmt_swtor::fxparam::{ColorParam, ScalarParam};
use swtor_combat_data::fx::{FX_TO_METRES, ResolvedLightning};
use viewer::state::SharedInstall;

use super::*;
use viewer_bodies::{Body, SkinnedBody};

/// The most ribbon segments one bolt draws in a frame.
const MAX_SEGMENTS: usize = 250;

/// One control point of a bolt.
#[derive(Debug, Clone, Copy)]
struct CPoint {
    /// The point's place along the bolt, from 0 at the start to 1 at the end.
    t: f32,
    /// The point's offset inside the envelope, each from -1 to 1.
    u: f32,
    v: f32,
    /// The world position, in effect units. A new point starts at zero.
    pos: Vec3,
    /// How far the point has risen, in effect units.
    rise: f32,
}

/// The bolt's frame for one update, in effect units.
#[derive(Debug, Clone, Copy)]
struct BoltFrame {
    start: Vec3,
    side: Vec3,
    up: Vec3,
    dir: Vec3,
    len: f32,
}

/// The ribbon a bolt draws in one frame, in metres.
#[derive(Debug, Default)]
pub struct Ribbon {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl Ribbon {
    pub(super) fn clear(&mut self) {
        self.positions.clear();
        self.normals.clear();
        self.uvs.clear();
        self.colors.clear();
        self.indices.clear();
    }
}

/// A uniform random number from 0 up to but not including 1.
fn rand01(seed: &mut u32) -> f32 {
    let mut x = *seed;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *seed = x;
    (x >> 8) as f32 / 16_777_216.0
}

/// Packs a colour channel into a byte the way the client does. The value is
/// scaled by 255 and truncated, and only the low 8 bits are kept, so a
/// value above 1 wraps around.
fn channel_byte(v: f32) -> u8 {
    let x = v * 255.0;
    let i = if x.is_finite() && x > -2_147_483_648.0 && x < 2_147_483_648.0 {
        x as i32
    } else {
        i32::MIN
    };
    (i as u32 & 0xff) as u8
}

/// The client's spline through four control points. It is a Hermite curve
/// with tangents of half the neighbour difference, and a straight line when
/// the first two points are the same.
fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    if p0 == p1 {
        return p1.lerp(p2, t);
    }
    let m1 = (p2 - p0) * 0.5;
    let m2 = (p3 - p1) * 0.5;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    p1 * h00 + m1 * h10 + p2 * h01 + m2 * h11
}

/// A running lightning node.
#[derive(Debug, Clone)]
pub struct LightningSim {
    spec: LightningSpec,
    seed: u32,
    start_clock: f64,
    dyn_start_clock: f64,
    tension: f32,
    max_width: f32,
    min_width: f32,
    tessellation: f32,
    tile: f32,
    max_radius: f32,
    min_radius: f32,
    envelope_length: f32,
    recreate_timer: f32,
    anim_timer: f32,
    rotate_rate: f32,
    random_factor: f32,
    uv_scroll_rate: f32,
    uv_offset: f32,
    u_range: (f32, f32),
    spacing: f32,
    inv_color_range: f32,
    ramp_start: f32,
    /// The last width base divided by the maximum width.
    width_ratio: f32,
    points: Vec<CPoint>,
}

impl LightningSim {
    /// Starts the node at game clock `clock`.
    pub(super) fn start(spec: &LightningSpec, clock: f64, seed: u32) -> Self {
        let mut spec = spec.clone();
        let c = clock as f32;
        // The node fills four missing curves with defaults.
        spec.envelope_shape
            .get_or_insert_with(|| ScalarParam::parse("0").unwrap());
        spec.lightning_shape
            .get_or_insert_with(|| ScalarParam::parse("1").unwrap());
        spec.simulation_influence
            .get_or_insert_with(|| ScalarParam::parse("1").unwrap());
        spec.length_color
            .get_or_insert_with(|| ColorParam::parse("<1,1,1>").unwrap());
        for p in [
            &mut spec.envelope_shape,
            &mut spec.lightning_shape,
            &mut spec.simulation_influence,
        ]
        .into_iter()
        .flatten()
        {
            p.set_range(0.0, 1.0);
        }
        if let Some(lc) = spec.length_color.as_mut() {
            lc.set_range(0.0, 1.0);
        }
        let mut seed = seed.max(1);
        for p in [
            &mut spec.width_amt,
            &mut spec.height_amt,
            &mut spec.depth_amt,
            &mut spec.spacing,
            &mut spec.recreate_time,
            &mut spec.travel,
            &mut spec.rotate,
            &mut spec.rise,
            &mut spec.uv_scroll_rate,
            &mut spec.texture_anim_timer,
            &mut spec.ramp_start,
            &mut spec.color_range,
        ]
        .into_iter()
        .flatten()
        {
            p.get_ranged(c, 0.0, 0.0, &mut seed, c);
        }
        if let Some(dc) = spec.dynamic_color.as_mut() {
            dc.get_ranged(c, 0.0, 0.0);
        }
        let mut sim = Self {
            tension: (spec.tension.powi(4) + 0.01).min(1.0),
            max_width: spec.max_width.abs(),
            min_width: spec.min_width.abs().max(0.001),
            tessellation: spec.tessellation_dist.abs().max(0.01),
            tile: spec.tile_dist.abs(),
            max_radius: spec.max_radius.abs(),
            min_radius: spec.min_radius.abs(),
            envelope_length: spec.envelope_length,
            spec,
            seed,
            start_clock: clock,
            dyn_start_clock: clock,
            recreate_timer: 0.0,
            anim_timer: 0.0,
            rotate_rate: 0.0,
            random_factor: 1.0,
            uv_scroll_rate: 0.0,
            uv_offset: 0.0,
            u_range: (0.0, 1.0),
            spacing: 0.25,
            inv_color_range: 1.0,
            ramp_start: 0.0,
            width_ratio: 1.0,
            points: Vec::new(),
        };
        sim.recreate_timer = sim.read(|s| &s.recreate_time, 0.0, 0.0);
        sim.anim_timer = sim.read(|s| &s.texture_anim_timer, 0.0, 0.0);
        sim.reset_uv();
        sim.rotate_rate = sim.read(|s| &s.rotate, 0.0, 0.0).to_radians();
        sim.random_factor = sim.random_width_factor(0.0);
        sim.uv_scroll_rate = sim.read(|s| &s.uv_scroll_rate, 0.0, 0.0);
        sim
    }

    /// Reads a time curve at `elapsed` seconds since the node started, or
    /// returns `missing` when the node has no such curve. When the curve is a
    /// Perlin noise parameter, passes `pos` for spatial `X/Y/Z` axes.
    fn read_pos(
        &mut self,
        pick: impl Fn(&LightningSpec) -> &Option<ScalarParam>,
        elapsed: f32,
        missing: f32,
        pos: Vec3,
    ) -> f32 {
        let clock = (self.start_clock + f64::from(elapsed)) as f32;
        match pick(&self.spec) {
            Some(ScalarParam::Perlin(p)) => p.get(clock, Some(pos.to_array())),
            Some(p) => p.get(elapsed, &mut self.seed, clock),
            None => missing,
        }
    }

    fn read(
        &mut self,
        pick: impl Fn(&LightningSpec) -> &Option<ScalarParam>,
        elapsed: f32,
        missing: f32,
    ) -> f32 {
        self.read_pos(pick, elapsed, missing, Vec3::ZERO)
    }

    fn random_width_factor(&mut self, elapsed: f32) -> f32 {
        if self.spec.random_width_percent.is_none() {
            return 1.0;
        }
        let pct = self.read(|s| &s.random_width_percent, elapsed, 0.0);
        ((rand01(&mut self.seed) * 2.0 - 1.0) * pct + 1.0).abs()
    }

    fn spacing_at(&mut self, elapsed: f32) -> f32 {
        if self.spec.spacing.is_none() {
            return 0.25;
        }
        self.read(|s| &s.spacing, elapsed, 0.0).abs().max(0.05)
    }

    fn reset_uv(&mut self) {
        self.uv_offset = if self.spec.random_initial_uv {
            rand01(&mut self.seed)
        } else {
            0.0
        };
        self.u_range = if self.spec.animate_texture {
            match (rand01(&mut self.seed) * 4.0) as i32 {
                0 => (0.0, 0.25),
                1 => (0.25, 0.5),
                2 => (0.5, 0.75),
                _ => (0.75, 1.0),
            }
        } else {
            (0.0, 1.0)
        };
    }

    fn new_point(&mut self, t: f32) -> CPoint {
        let a = rand01(&mut self.seed) * 2.0 - 1.0;
        let b = rand01(&mut self.seed) * 2.0 - 1.0;
        let len = (a * a + b * b).sqrt();
        let (u, v) = if len > 0.0 {
            (a.abs() / len * a, b.abs() / len * b)
        } else {
            (0.0, 0.0)
        };
        CPoint {
            t,
            u,
            v,
            pos: Vec3::ZERO,
            rise: 0.0,
        }
    }

    fn init_points(&mut self, len: f32, elapsed: f32) {
        self.points.clear();
        self.spacing = self.spacing_at(elapsed);
        let mut acc = 0.0;
        let mut pushed = 0;
        while len > acc {
            let p = self.new_point(acc / len);
            self.points.push(p);
            pushed += 1;
            acc += self.spacing_at(elapsed);
        }
        if pushed < 2 {
            let p = self.new_point(0.5);
            self.points.push(p);
        }
        let p = self.new_point(1.0);
        self.points.push(p);
    }

    fn envelope_radius(&mut self, t: f32, len: f32, clock: f32, pos: Vec3) -> f32 {
        let base = if self.envelope_length > len {
            self.min_radius
                .max(len / self.envelope_length * self.max_radius)
        } else {
            self.max_radius
        };
        match &self.spec.envelope_shape {
            Some(ScalarParam::Perlin(p)) => p.get(clock, Some(pos.to_array())).abs() * base,
            Some(p) => p.get(t, &mut self.seed, clock).abs() * base,
            None => 0.0,
        }
    }

    fn lightning_width(&mut self, t: f32, len: f32, clock: f32, pos: Vec3) -> f32 {
        let base = if self.envelope_length > len {
            self.min_width
                .max(len / self.envelope_length * self.max_width)
        } else {
            self.max_width
        };
        let ratio = base / self.max_width;
        self.width_ratio = if ratio.is_finite() { ratio } else { 1.0 };
        let shape = match &self.spec.lightning_shape {
            Some(ScalarParam::Perlin(p)) => p.get(clock, Some(pos.to_array())).abs(),
            Some(p) => p.get(t, &mut self.seed, clock).abs(),
            None => 1.0,
        };
        shape * self.random_factor * base
    }

    fn color(&mut self, t: f32, clock: f64) -> [f32; 4] {
        let x = (t - self.ramp_start) * self.inv_color_range;
        let a = self
            .spec
            .length_color
            .as_ref()
            .map_or([1.0; 4], |c| c.get(x));
        let dyn_t = (clock - self.dyn_start_clock) as f32;
        let b = self
            .spec
            .dynamic_color
            .as_mut()
            .map_or([1.0; 4], |c| c.get_ranged(dyn_t, 0.0, 0.0));
        [0, 1, 2, 3].map(|i| f32::from(channel_byte(a[i] * b[i])) / 255.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn point_world(
        &mut self,
        p: &CPoint,
        f: &BoltFrame,
        amounts: (f32, f32, f32),
        clock: f32,
    ) -> Vec3 {
        let approx = f.start + f.dir * (f.len * p.t);
        let r = self.envelope_radius(p.t, f.len, clock, approx);
        let (w_amt, h_amt, d_amt) = amounts;
        let x = r * p.u * w_amt;
        let y = r * (-d_amt + (h_amt + d_amt) * ((p.v + 1.0) * 0.5));
        let z = f.len * p.t;
        f.start + f.side * x + f.up * y + f.dir * z
    }

    /// Advances the node by `dt` seconds. Returns the bolt frame, or `None`
    /// when the bolt is shorter than 0.001 effect units and draws nothing.
    fn update(&mut self, dt: f32, clock: f64, start: Vec3, end: Vec3) -> Option<BoltFrame> {
        let d = end - start;
        let len = d.length();
        if len < 0.001 {
            return None;
        }
        let dir = d / len;
        let up = if dir.y > 0.999 { Vec3::X } else { Vec3::Y };
        let side = dir.cross(up).normalize();
        let up = side.cross(dir);
        let frame = BoltFrame {
            start,
            side,
            up,
            dir,
            len,
        };
        let e = (clock - self.start_clock) as f32;

        if self.recreate_timer > 0.0 {
            self.recreate_timer -= dt;
            if self.recreate_timer <= 0.0 {
                self.recreate_timer = self.read(|s| &s.recreate_time, e, 0.0);
                self.rotate_rate = self.read(|s| &s.rotate, e, 0.0).to_radians();
                self.random_factor = self.random_width_factor(e);
                self.uv_scroll_rate = self.read(|s| &s.uv_scroll_rate, e, 0.0);
                self.reset_uv();
                self.points.clear();
                if self.spec.reset_dynamic_color_on_regenerate {
                    self.dyn_start_clock = clock;
                }
            }
        }
        if self.anim_timer > 0.0 {
            self.anim_timer -= dt;
            if self.anim_timer <= 0.0 {
                self.anim_timer = self.read(|s| &s.texture_anim_timer, e, 0.0);
                self.reset_uv();
            }
        }
        if self.points.is_empty() {
            self.init_points(len, e);
        }
        if self.spec.rotate_per_frame {
            self.rotate_rate = self.read(|s| &s.rotate, e, 0.0).to_radians();
        }
        if self.spec.random_width_per_frame {
            self.random_factor = self.random_width_factor(e);
        }
        if self.spec.uv_scroll_per_frame {
            self.uv_scroll_rate = self.read(|s| &s.uv_scroll_rate, e, 0.0);
        }
        self.inv_color_range = if self.spec.color_range.is_some() {
            1.0 / self.read(|s| &s.color_range, e, 1.0).abs().max(0.001)
        } else {
            1.0
        };
        self.ramp_start = self.read(|s| &s.ramp_start, e, 0.0);
        let travel = self.read(|s| &s.travel, e, 0.0) * dt;
        let amounts = (
            self.read(|s| &s.width_amt, e, 1.0).abs(),
            self.read(|s| &s.height_amt, e, 1.0).abs(),
            self.read(|s| &s.depth_amt, e, 1.0).abs(),
        );

        // A new point is born at the start once the second point has moved
        // past the spacing. The client compares the spacing, a distance, with
        // the point's place along the bolt, which runs from 0 to 1.
        if self.points.len() >= 2 && self.points[1].t > self.spacing {
            self.points[0].t = self.points[1].t - self.spacing;
            let born = self.new_point(0.0);
            // The client stores the new point's position on the old second
            // point, not on the new point.
            let born_pos = self.point_world(&born, &frame, amounts, clock as f32);
            self.points[1].pos = born_pos;
            self.points.insert(0, born);
            self.spacing = self.spacing_at(e);
        }

        let clock_f = clock as f32;
        let (sin_r, cos_r) = (dt * self.rotate_rate).sin_cos();
        for i in 0..self.points.len() {
            let mut p = self.points[i];
            if i != 0 {
                p.t += travel;
                if p.t > 1.0 {
                    p.t = 1.0;
                }
            }
            let (u, v) = (p.u, p.v);
            p.u = u * cos_r - v * sin_r;
            p.v = u * sin_r + v * cos_r;
            let prev = p.pos;
            let mut world = self.point_world(&p, &frame, amounts, clock_f);
            let rise_step = self.read_pos(|s| &s.rise, e, 0.0, world) * dt;
            p.rise += rise_step;
            let w = match &self.spec.simulation_influence {
                Some(ScalarParam::Perlin(perlin)) => {
                    perlin.get(clock_f, Some(world.to_array())).max(0.0)
                }
                Some(s) => s.get(p.t, &mut self.seed, clock_f).max(0.0),
                None => 0.0,
            };
            world.y += w * p.rise;
            p.pos = if self.tension >= 1.0 || prev == Vec3::ZERO {
                world
            } else {
                prev + (world - prev) * (1.0 + (self.tension - 1.0) * w)
            };
            self.points[i] = p;
        }
        let n = self.points.len();
        if n >= 3 && self.points[n - 2].t >= 1.0 {
            self.points.pop();
        }
        Some(frame)
    }

    /// Advances the node and builds its ribbon for this frame. `start`, `end`
    /// and `cam` are in metres, and so is the ribbon. The ribbon is empty when
    /// the bolt draws nothing.
    pub(super) fn step(
        &mut self,
        dt: f32,
        clock: f64,
        start: Vec3,
        end: Vec3,
        cam: Vec3,
        out: &mut Ribbon,
    ) {
        out.clear();
        let k = FX_TO_METRES;
        let Some(frame) = self.update(dt, clock, start / k, end / k) else {
            return;
        };
        let cam = cam / k;
        self.uv_offset -= dt * self.uv_scroll_rate;
        let pts: Vec<(Vec3, f32)> = self.points.iter().map(|p| (p.pos, p.t)).collect();
        if pts.len() < 2 {
            return;
        }
        let counts: Vec<usize> = pts
            .windows(2)
            .map(|w| {
                (((w[1].0 - w[0].0).length() / self.tessellation + 0.25) as i32).max(2) as usize
            })
            .collect();
        let total = counts.iter().sum::<usize>().min(MAX_SEGMENTS);
        let max_verts = 3 * total + 2;
        let mut v_acc = self.uv_offset;
        let len = frame.len;

        let emit = |sim: &mut Self,
                    out: &mut Ribbon,
                    v_acc: &mut f32,
                    pp: Vec3,
                    p: Vec3,
                    side: Vec3,
                    width: f32,
                    col: [f32; 4]| {
            *v_acc += (p - pp).length() / (sim.width_ratio * sim.tile);
            let count = out.positions.len();
            let need = if count >= 2 { 3 } else { 2 };
            if count + need > max_verts {
                return;
            }
            let (u0, u1) = sim.u_range;
            let normal = (cam - p).normalize_or(Vec3::Y);
            if count >= 2 {
                let prev_v = out.uvs[count - 1][1];
                out.positions.push(((pp + p) * 0.5 * k).to_array());
                out.uvs.push([(u0 + u1) * 0.5, (*v_acc + prev_v) * 0.5]);
                out.colors.push(col);
                out.normals.push(normal.to_array());
            }
            let half = side * (width * 0.5);
            out.positions.push(((p + half) * k).to_array());
            out.uvs.push([u0, *v_acc]);
            out.positions.push(((p - half) * k).to_array());
            out.uvs.push([u1, *v_acc]);
            out.colors.extend([col, col]);
            out.normals.extend([normal.to_array(), normal.to_array()]);
        };

        let side_of = |p: Vec3, tangent: Vec3| -> Vec3 {
            let s = (p - cam).cross(tangent);
            let l = s.length();
            if l != 0.0 { s / l } else { s }
        };

        let first = pts[0].0;
        let mut pp = first;
        let mut p = first;
        let mut fresh = first;
        for i in 0..pts.len() - 1 {
            let p0 = if i == 0 { pts[0].0 } else { pts[i - 1].0 };
            let (p1, t_a) = pts[i];
            let (p2, t_b) = pts[i + 1];
            let p3 = pts.get(i + 2).map_or(p2, |q| q.0);
            let n = counts[i];
            for j in 0..n {
                let tt = t_a + (j as f32 / n as f32) * (t_b - t_a);
                let col = self.color(tt, clock);
                fresh = catmull_rom(p0, p1, p2, p3, (j + 1) as f32 / n as f32);
                let side = side_of(p, fresh - pp);
                let width = self.lightning_width(tt, len, clock as f32, p);
                emit(self, out, &mut v_acc, pp, p, side, width, col);
                pp = p;
                p = fresh;
            }
        }
        let side = side_of(p, fresh - pp);
        let width = self.lightning_width(1.0, len, clock as f32, p);
        let col = self.color(1.0, clock);
        emit(self, out, &mut v_acc, pp, p, side, width, col);

        let pairs = (out.positions.len() + 1) / 3;
        for kk in 0..pairs.saturating_sub(1) as u32 {
            let b = kk * 3;
            out.indices.extend_from_slice(&[
                b,
                b + 2,
                b + 1,
                b,
                b + 3,
                b + 2,
                b + 2,
                b + 4,
                b + 1,
                b + 2,
                b + 3,
                b + 4,
            ]);
        }
    }
}

/// Starts a lightning node. The bolt is drawn each frame by [`step_beam`].
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_lightning_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    zap: &ResolvedLightning,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    _meshes: &mut Assets<Mesh>,
    soft_materials: &mut Assets<SoftParticleMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    // The node sits where the client puts it, and its bolt starts there. The
    // bolt ends at the object `_fxTargetName` names.
    let placed =
        super::place::spawn_placed(commands, inst, &zap.name, &zap.place, (), bodies, places);
    let log = super::attach::fx_log_enabled();
    let (to_entity, to_pos) = match super::place::resolve_ref(inst, &zap.place.bolt_end, bodies) {
        Some(super::place::End::Point(p)) => (None, p),
        Some(super::place::End::Object(_)) => {
            let Some(e) = super::place::ref_entity(inst, &zap.place.bolt_end, &[], bodies) else {
                if log {
                    println!(
                        "fx[{}] lightning '{}' skipped: its end object {:?} has no entity",
                        inst.spec.name, zap.name, zap.place.bolt_end
                    );
                }
                return;
            };
            (Some(e), Vec3::ZERO)
        }
        None => {
            if log {
                println!(
                    "fx[{}] lightning '{}' skipped: its end {:?} resolves to nothing",
                    inst.spec.name, zap.name, zap.place.bolt_end
                );
            }
            return;
        }
    };
    // The client draws nothing for a lightning node without a texture.
    let Some(texture) = cache.texture_addressed(
        zap.texture.as_deref(),
        zap.spec.tile_texture,
        install,
        images,
    ) else {
        if log {
            println!(
                "fx[{}] lightning '{}' skipped: texture {:?} did not load (install {})",
                inst.spec.name,
                zap.name,
                zap.texture,
                install.is_some()
            );
        }
        return;
    };
    if log {
        println!(
            "fx[{}] lightning '{}' started from {:?} to {:?} {:?}, hue {}",
            inst.spec.name,
            zap.name,
            placed.entity,
            to_entity,
            to_pos,
            zap.spec.texture_hueing || zap.spec.use_hue
        );
    }
    let use_effect_hue = (zap.use_hue || zap.spec.use_hue) && zap.hue_stops.is_some();
    let hue = use_effect_hue || zap.spec.texture_hueing;
    let [h0, h1, h2, h3] = if use_effect_hue {
        zap.hue_stops.unwrap().map(Vec4::from_array)
    } else {
        client_hue_stops(zap.spec.hue_ramp.as_ref())
    };
    let (src_blend, dst_blend, is_additive) = if zap.spec.alpha_blend {
        (5u32, 6u32, 0u32)
    } else {
        (2u32, 2u32, 1u32)
    };
    let bloom_gain = bloom_hdr_weight(zap.spec.bloom_mode, true);
    let batch_key = super::particle_sim::BillboardBatchKey::for_lightning(
        texture.id(),
        src_blend,
        dst_blend,
        is_additive,
        [h0, h1, h2, h3],
        hue,
        bloom_gain,
    );
    let material = if let Some(cached) = cache.billboard_materials.get(&batch_key) {
        cached.clone()
    } else {
        let handle = soft_materials.add(SoftParticleMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(texture),
                unlit: true,
                alpha_mode: if zap.spec.alpha_blend {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Add
                },
                cull_mode: None,
                double_sided: true,
                ..default()
            },
            extension: viewer::bindless::Bindless(SoftParticleExt {
                max_depth: 0.0,
                is_additive,
                source_blend: src_blend,
                dest_blend: dst_blend,
                sharpness: 1.0,
                blur_factor: 0.0,
                normal_curvature: 0.0,
                reflect_strength: 0.0,
                has_mask: 0,
                tex2_atlassed: 0,
                mask_uv_scale: Vec2::ONE,
                mask_uv_offset: Vec2::ZERO,
                hue0: h0,
                hue1: h1,
                hue2: h2,
                hue3: h3,
                use_hue_ramp: u32::from(hue),
                bloom_gain,
                erode_threshold: 0.0,
                lit_intensity: 0.0,
                instance_count: 0,
                mask_texture: None,
                instance_data: None,
                room_ramp: None,
            }),
        });
        cache.billboard_materials.insert(batch_key, handle.clone());
        handle
    };
    let linked_light = (!zap.spec.light_name.is_empty())
        .then(|| {
            inst.nodes
                .get(&zap.spec.light_name.to_ascii_lowercase())
                .copied()
        })
        .flatten();
    let mut links: Vec<(Entity, Option<Entity>, Vec3, Option<Entity>)> =
        vec![(placed.entity, to_entity, to_pos, linked_light)];
    if zap.multi_target_mode != fmt_swtor::fxspec::MultiTargetBehavior::Normal
        && !inst.extra_targets.is_empty()
    {
        let mut prev_ent = to_entity.unwrap_or(placed.entity);
        for &tid in &inst.extra_targets {
            if let Some((t_ent, _, _, _)) = bodies.iter().find(|(_, b, _, _)| b.0 == tid) {
                let target_ent = super::place::bone_on(t_ent, &[], bodies);
                let from_ent = match zap.multi_target_mode {
                    fmt_swtor::fxspec::MultiTargetBehavior::Spread => placed.entity,
                    _ => prev_ent,
                };
                links.push((from_ent, Some(target_ent), Vec3::ZERO, None));
                prev_ent = target_ent;
            }
        }
    }
    for (hop_idx, (hop_from, hop_to_ent, hop_to_pos, hop_light)) in links.into_iter().enumerate() {
        let seed = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let beam_ent = commands
            .spawn((
                Transform::IDENTITY,
                Visibility::Hidden,
                FxNode,
                FxBeam {
                    spec: zap.spec.clone(),
                    sim: None,
                    seed,
                    from_entity: hop_from,
                    to_entity: hop_to_ent,
                    to_pos: hop_to_pos,
                    linked_light: hop_light,
                    mesh: Handle::default(),
                    material: material.clone(),
                    batch_key,
                    vert_count: 0,
                },
            ))
            .id();
        inst.owned.push(beam_ent);
        if hop_idx == 0 && !zap.name.is_empty() {
            // The node's name keeps pointing at its placed node, which the bolt
            // starts from and other nodes attach to. Stopping the node by name
            // removes its bolt too.
            inst.node_emitters
                .insert(zap.name.to_ascii_lowercase(), beam_ent);
            inst.events.push(FxEvent::Started(zap.name.clone()));
        }
    }
}

struct LightningBatchEntry {
    entity: Entity,
    mesh: Handle<Mesh>,
    ribbon: Ribbon,
    was_visible: bool,
    idle_frames: u32,
}

/// Pooled dynamic meshes batching lightning hops that share the same
/// [`super::particle_sim::BatchSlotKey`].
#[derive(Default)]
pub struct FxLightningBatchPool {
    batches: std::collections::HashMap<super::particle_sim::BatchSlotKey, LightningBatchEntry>,
}

impl FxLightningBatchPool {
    pub(super) fn begin_frame(
        &mut self,
        commands: &mut Commands,
        entities: &bevy::ecs::entity::Entities,
    ) {
        self.batches.retain(|key, entry| {
            if key.is_orphaned(entities) {
                commands.entity(entry.entity).try_despawn();
                false
            } else if entities.contains(entry.entity) {
                entry.ribbon.clear();
                true
            } else {
                false
            }
        });
    }

    /// The entity that draws a batch.
    pub(super) fn drawn_by(&self, key: &super::particle_sim::BatchSlotKey) -> Option<Entity> {
        self.batches.get(key).map(|entry| entry.entity)
    }

    pub(super) fn append(
        &mut self,
        key: super::particle_sim::BatchSlotKey,
        material: &Handle<SoftParticleMaterial>,
        src: &Ribbon,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        entities: &bevy::ecs::entity::Entities,
    ) {
        if self
            .batches
            .get(&key)
            .is_some_and(|entry| !entities.contains(entry.entity))
        {
            self.batches.remove(&key);
        }
        let entry = self.batches.entry(key).or_insert_with(|| {
            let mesh = meshes.add(empty_ribbon_mesh());
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    NotShadowCaster,
                    bevy::camera::visibility::NoFrustumCulling,
                    FxNode,
                ))
                .id();
            LightningBatchEntry {
                entity,
                mesh,
                ribbon: Ribbon::default(),
                was_visible: false,
                idle_frames: 0,
            }
        });
        let base = entry.ribbon.positions.len() as u32;
        entry.ribbon.positions.extend_from_slice(&src.positions);
        entry.ribbon.normals.extend_from_slice(&src.normals);
        entry.ribbon.uvs.extend_from_slice(&src.uvs);
        entry.ribbon.colors.extend_from_slice(&src.colors);
        entry
            .ribbon
            .indices
            .extend(src.indices.iter().map(|&i| i + base));
    }

    pub(super) fn flush(&mut self, commands: &mut Commands, meshes: &mut Assets<Mesh>) {
        self.batches.retain(|_, entry| {
            if entry.ribbon.indices.is_empty() {
                if entry.was_visible {
                    commands.entity(entry.entity).try_insert(Visibility::Hidden);
                    entry.was_visible = false;
                }
                entry.idle_frames = entry.idle_frames.saturating_add(1);
                if entry.idle_frames > 300 {
                    commands.entity(entry.entity).try_despawn();
                    return false;
                }
                return true;
            }
            entry.idle_frames = 0;
            if let Some(mut mesh) = meshes.get_mut(&entry.mesh) {
                update_ribbon_mesh(&mut mesh, &entry.ribbon);
                if !entry.was_visible {
                    commands
                        .entity(entry.entity)
                        .try_insert(Visibility::Visible);
                    entry.was_visible = true;
                }
            }
            true
        });
    }
}

pub(super) fn empty_ribbon_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    // One degenerate triangle keeps the mesh from being empty.
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 3]);
    mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 0, 0]));
    mesh
}

pub(super) fn empty_strip_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleStrip,
        bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 4]);
    mesh
}

/// Updates a `TriangleStrip` `mesh` in place from `r` using grow-only vertex
/// buffers without an index buffer.
pub(super) fn update_strip_mesh(mesh: &mut Mesh, r: &Ribbon) {
    use bevy::mesh::VertexAttributeValues;

    let v_count = r
        .positions
        .len()
        .min(r.normals.len())
        .min(r.uvs.len())
        .min(r.colors.len());
    let spare = r.positions.last().copied().unwrap_or([0.0; 3]);

    let cur_v_cap = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(v)) => v.len(),
        _ => 0,
    };
    let target_v = v_count.max(4);
    let v_cap = if cur_v_cap < target_v {
        target_v.max(32).next_power_of_two()
    } else {
        cur_v_cap
    };

    if let Some(VertexAttributeValues::Float32x3(pos)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        if pos.len() < v_cap {
            pos.resize(v_cap, [0.0; 3]);
        }
        pos[..v_count].copy_from_slice(&r.positions[..v_count]);
        pos[v_count..].fill(spare);
    } else {
        let mut pos = vec![spare; v_cap];
        pos[..v_count].copy_from_slice(&r.positions[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    }

    if let Some(VertexAttributeValues::Float32x3(norm)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        if norm.len() < v_cap {
            norm.resize(v_cap, [0.0, 1.0, 0.0]);
        }
        norm[..v_count].copy_from_slice(&r.normals[..v_count]);
        norm[v_count..].fill([0.0, 1.0, 0.0]);
    } else {
        let mut norm = vec![[0.0f32, 1.0, 0.0]; v_cap];
        norm[..v_count].copy_from_slice(&r.normals[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    }

    if let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        if uv.len() < v_cap {
            uv.resize(v_cap, [0.0; 2]);
        }
        uv[..v_count].copy_from_slice(&r.uvs[..v_count]);
        uv[v_count..].fill([0.0; 2]);
    } else {
        let mut uv = vec![[0.0f32; 2]; v_cap];
        uv[..v_count].copy_from_slice(&r.uvs[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    }

    if let Some(VertexAttributeValues::Float32x4(col)) = mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR) {
        if col.len() < v_cap {
            col.resize(v_cap, [0.0; 4]);
        }
        col[..v_count].copy_from_slice(&r.colors[..v_count]);
        col[v_count..].fill([0.0; 4]);
    } else {
        let mut col = vec![[0.0f32; 4]; v_cap];
        col[..v_count].copy_from_slice(&r.colors[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
    }
}

/// Advances one lightning node and appends its ribbon into `batch_pool`.
/// Returns `(linked_light_entity, computed_range_m)` when the bolt has a
/// linked light with `_fxAdditionalLight*` bounds.
#[allow(clippy::too_many_arguments)]
pub(super) fn step_beam(
    commands: &mut Commands,
    entity: Entity,
    beam: &mut FxBeam,
    // Its place among the batches.
    slot: super::particle_sim::BatchSlotKey,
    dt: f32,
    clock: f64,
    cam_pos: Option<Vec3>,
    places: &Query<&GlobalTransform, Without<FxTimedMesh>>,
    node_transforms: &mut Query<&mut Transform, Without<FxTimedMesh>>,
    meshes: &mut Assets<Mesh>,
    entities: &bevy::ecs::entity::Entities,
    batch_pool: &mut FxLightningBatchPool,
    scratch: &mut Ribbon,
) -> Option<(Entity, f32)> {
    // A node spawned this frame has not been placed in the world yet, and
    // its transform still reads as the world origin. The bolt waits for it
    // rather than drawing one frame from the origin.
    let unplaced = |e: Entity| places.get(e).is_ok_and(|g| *g == GlobalTransform::IDENTITY);
    if beam.sim.is_none() && (unplaced(beam.from_entity) || beam.to_entity.is_some_and(unplaced)) {
        return None;
    }
    let sim = beam
        .sim
        .get_or_insert_with(|| LightningSim::start(&beam.spec, clock, beam.seed));
    let from = places
        .get(beam.from_entity)
        .ok()
        .map(GlobalTransform::translation);
    let to = match beam.to_entity {
        Some(e) => places.get(e).ok().map(GlobalTransform::translation),
        None => Some(beam.to_pos),
    };
    // Without a start or an end the bolt has no length and draws nothing.
    let (start, end) = match (from, to) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, a),
        _ => (Vec3::ZERO, Vec3::ZERO),
    };
    sim.step(dt, clock, start, end, cam_pos.unwrap_or(start), scratch);
    let mut linked_range = None;
    if let Some(light_ent) = beam.linked_light {
        if let Ok(mut tf) = node_transforms.get_mut(light_ent) {
            tf.translation = (start + end) * 0.5;
        }
        let extra = beam.spec.additional_light;
        if extra[0] != 0.0 || extra[1] != 0.0 || extra[2] != 0.0 {
            let span_m = start.distance(end);
            let env_m = beam.spec.max_radius.abs() * 2.0 * FX_TO_METRES;
            let len_m = (span_m + extra[0] * FX_TO_METRES).max(0.5);
            let wid_m = (env_m + extra[1] * FX_TO_METRES).max(0.5);
            let hgt_m = (env_m + extra[2] * FX_TO_METRES).max(0.5);
            let half_diag = (len_m * 0.5)
                .hypot(wid_m * 0.5)
                .hypot(hgt_m * 0.5)
                .max(0.01);
            linked_range = Some((light_ent, half_diag));
        }
    }
    if scratch.indices.is_empty() {
        return linked_range;
    }
    let count = scratch.positions.len();
    if beam.vert_count == 0 && super::attach::fx_log_enabled() {
        let peak = scratch
            .colors
            .iter()
            .fold(0.0f32, |a, c| a.max(c[0].max(c[1]).max(c[2])));
        println!(
            "fx lightning {entity:?} first drawn: {start:?} to {end:?} (from {}, to {}), {count} vertices, peak colour {peak:.2}",
            from.is_some(),
            to.is_some()
        );
    }
    beam.vert_count = count;
    batch_pool.append(slot, &beam.material, scratch, commands, meshes, entities);
    linked_range
}

/// Updates `mesh` in place from `r` using grow-only vertex and index buffers.
///
/// Capacity grows lazily by powers of two when `r` exceeds the current buffer
/// size. When `r` shrinks or is empty, trailing vertices are zeroed and
/// trailing triangle indices are set to `(0, 0, 0)` so the same `Handle<Mesh>`
/// `AssetId` remains valid without reallocating the mesh asset.
pub(super) fn update_ribbon_mesh(mesh: &mut Mesh, r: &Ribbon) {
    use bevy::mesh::{Indices, VertexAttributeValues};

    let v_count = r
        .positions
        .len()
        .min(r.normals.len())
        .min(r.uvs.len())
        .min(r.colors.len());
    let i_count = r.indices.len();
    // Spare vertices wait on the first real one. A transparent mesh is sorted
    // by the middle of its bounds, and vertices left at the world's origin
    // would pull that toward the origin: a lightsaber's white core was then
    // drawn under its glow from some sides.
    let spare = r.positions.first().copied().unwrap_or([0.0; 3]);

    let cur_v_cap = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(v)) => v.len(),
        _ => 0,
    };
    let target_v = v_count.max(3);
    let v_cap = if cur_v_cap < target_v {
        target_v.max(32).next_power_of_two()
    } else {
        cur_v_cap
    };

    if let Some(VertexAttributeValues::Float32x3(pos)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        if pos.len() < v_cap {
            pos.resize(v_cap, [0.0; 3]);
        }
        pos[..v_count].copy_from_slice(&r.positions[..v_count]);
        pos[v_count..].fill(spare);
    } else {
        let mut pos = vec![spare; v_cap];
        pos[..v_count].copy_from_slice(&r.positions[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    }

    if let Some(VertexAttributeValues::Float32x3(norm)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        if norm.len() < v_cap {
            norm.resize(v_cap, [0.0, 1.0, 0.0]);
        }
        norm[..v_count].copy_from_slice(&r.normals[..v_count]);
        norm[v_count..].fill([0.0, 1.0, 0.0]);
    } else {
        let mut norm = vec![[0.0f32, 1.0, 0.0]; v_cap];
        norm[..v_count].copy_from_slice(&r.normals[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, norm);
    }

    if let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        if uv.len() < v_cap {
            uv.resize(v_cap, [0.0; 2]);
        }
        uv[..v_count].copy_from_slice(&r.uvs[..v_count]);
        uv[v_count..].fill([0.0; 2]);
    } else {
        let mut uv = vec![[0.0f32; 2]; v_cap];
        uv[..v_count].copy_from_slice(&r.uvs[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    }

    if let Some(VertexAttributeValues::Float32x4(col)) = mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR) {
        if col.len() < v_cap {
            col.resize(v_cap, [0.0; 4]);
        }
        col[..v_count].copy_from_slice(&r.colors[..v_count]);
        col[v_count..].fill([0.0; 4]);
    } else {
        let mut col = vec![[0.0f32; 4]; v_cap];
        col[..v_count].copy_from_slice(&r.colors[..v_count]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
    }

    let cur_i_cap = match mesh.indices() {
        Some(Indices::U32(idx)) => idx.len(),
        _ => 0,
    };
    let target_i = i_count.max(3);
    let i_cap = if cur_i_cap < target_i {
        target_i.max(36).next_power_of_two().div_ceil(3) * 3
    } else {
        cur_i_cap
    };

    if let Some(Indices::U32(idx)) = mesh.indices_mut() {
        if idx.len() < i_cap {
            idx.resize(i_cap, 0);
        }
        idx[..i_count].copy_from_slice(&r.indices[..i_count]);
        idx[i_count..].fill(0);
    } else {
        let mut idx = vec![0u32; i_cap];
        idx[..i_count].copy_from_slice(&r.indices[..i_count]);
        mesh.insert_indices(Indices::U32(idx));
    }
}

/// Synchronizes combat stealth translucency (`StealthActor`) with `sim::World`
/// and draws a cyan scan beam while a timed placeable interaction channel
/// (`Game::interact_channel`) is active.
///
/// The scan beam is OpenHero's own. No SWTOR effect file describes it, so it
/// uses a fixed lightning spec drawn by the same simulator.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_stealth_and_interact_vfx(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<viewer::Game>>,
    cameras: Query<(&GlobalTransform, Has<viewer::MainCamera>), With<Camera3d>>,
    bodies: Query<(
        Entity,
        &Body,
        Option<&SkinnedBody>,
        &GlobalTransform,
        Option<&viewer::force_ghost::StealthActor>,
    )>,
    places: Query<&GlobalTransform>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut scan: Local<Option<LightningSim>>,
    mut ribbon: Local<Ribbon>,
    mut beam: Local<Option<(Entity, Handle<Mesh>)>>,
) {
    let Some(game) = game else {
        return;
    };

    for (ent, body, _, _, has_stealth) in &bodies {
        let want_stealth = game.world.unit(body.0).is_some_and(|u| u.stealthed);
        if want_stealth && has_stealth.is_none() {
            commands
                .entity(ent)
                .try_insert(viewer::force_ghost::StealthActor);
        } else if !want_stealth && has_stealth.is_some() {
            commands
                .entity(ent)
                .remove::<viewer::force_ghost::StealthActor>();
        }
    }

    let Some(ch) = game.interact_channel else {
        if let Some((e, _)) = beam.as_ref() {
            commands.entity(*e).try_insert(Visibility::Hidden);
        }
        *scan = None;
        return;
    };
    let Some(item) = game.interactables.iter().find(|i| i.id == ch.target_id) else {
        return;
    };
    let Some((_, _, skinned, root_xf, _)) =
        bodies.iter().find(|(_, b, _, _, _)| b.0 == viewer::PLAYER)
    else {
        return;
    };
    let from = skinned
        .and_then(|s| {
            ["vfx_hand_right", "RightWeapon", "vfx_chest", "Chest"]
                .iter()
                .find_map(|name| {
                    s.set
                        .compiled
                        .index_of(name)
                        .and_then(|idx| s.joint(idx))
                        .and_then(|j| places.get(j).ok())
                        .map(|xf| xf.translation())
                })
        })
        .unwrap_or_else(|| root_xf.translation() + Vec3::Y * 1.25);
    let to = Vec3::from_array(item.position) + Vec3::Y * 1.05;
    let cam_pos = super::view_camera(cameras.iter()).map_or(from, |c| c.translation());
    let clock = time.elapsed_secs_f64();
    let sim = scan.get_or_insert_with(|| {
        let mut m = std::collections::BTreeMap::new();
        m.insert("_fxEnvelopeMaxRadius", "0.03");
        m.insert("_fxEnvelopeMinRadius", "0.0");
        m.insert("_fxEnvelopeLength", "0.4");
        m.insert("_fxEnvelopeShape", "[.0:.0:S][.5:1.0:S][1.0:.0:L]O");
        m.insert("_fxCPointSpacing", "0.05");
        m.insert("_fxCPointRecreateTime", "0.08");
        m.insert("_fxLightningMaxWidth", "0.006");
        m.insert("_fxLightningMinWidth", "0.004");
        m.insert("_fxTessellationDist", "0.015");
        m.insert("_fxLightningLengthColor", "#.25,.82,1.0,.85");
        LightningSim::start(&LightningSpec::read(&m), clock, 0x5ca9)
    });
    sim.step(time.delta_secs(), clock, from, to, cam_pos, &mut ribbon);
    // The beam draws on one entity of its own, made the first time and
    // hidden while no channel runs.
    let (ent, mesh) = beam.get_or_insert_with(|| {
        let mesh = meshes.add(empty_ribbon_mesh());
        let material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            double_sided: true,
            ..default()
        });
        let ent = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::camera::visibility::NoFrustumCulling,
            ))
            .id();
        (ent, mesh)
    });
    if ribbon.indices.is_empty() {
        commands.entity(*ent).try_insert(Visibility::Hidden);
    } else {
        if let Some(mut m) = meshes.get_mut(&*mesh) {
            update_ribbon_mesh(&mut m, &ribbon);
        }
        commands.entity(*ent).try_insert(Visibility::Visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn force_lightning_spec() -> LightningSpec {
        let mut m = std::collections::BTreeMap::new();
        m.insert(
            "_fxEnvelopeShape",
            "[.0:.005:L][.134:.346:L][.419:.798:L][.77:.903:S][1.0:.7:L]P",
        );
        m.insert("_fxEnvelopeMaxRadius", "0.25");
        m.insert("_fxEnvelopeMinRadius", "0.15");
        m.insert("_fxEnvelopeLength", "2");
        m.insert("_fxEnvelopeWidthAmt", "0.75");
        m.insert("_fxEnvelopeDepthAmt", "0.5");
        m.insert("_fxCPointSpacing", "<.1,.2,1.0,.0>");
        m.insert("_fxCPointRecreateTime", "<.1,.6,.5,.0>");
        m.insert("_fxCPointTravelDistPerSec", "<.6,.8,.5,.0>");
        m.insert("_fxCPointRotateDegPerSec", "");
        m.insert("_fxLightningMaxWidth", "0.25");
        m.insert("_fxLightningMinWidth", "0.15");
        m.insert("_fxLightningRandomWidthPercent", "<.1,.2,.5,.0>");
        m.insert("_fxTessellationDist", "0.075");
        m.insert("_fxTextureTileDist", "2");
        m.insert("_fxUVScrollRate", "<.5,1.5,.5,.0>");
        m.insert(
            "_fxLightningLengthColor",
            "[.0:#1,1,1,1:L][.7:#1,1,1,1:S][1.0:#1,1,1,0:L]O",
        );
        m.insert(
            "_fxLightningLengthColorRampStart",
            "[.0:-1.0:I][1.0:1.0:S]L;.4",
        );
        m.insert("_fxBloomMode", "LOW");
        LightningSpec::read(&m)
    }

    #[test]
    fn force_lightning_draws_a_steady_ribbon_every_frame() {
        let spec = force_lightning_spec();
        let mut sim = LightningSim::start(&spec, 100.0, 7);
        let mut r = Ribbon::default();
        let start = Vec3::new(0.0, 1.5, 0.0);
        let end = Vec3::new(0.0, 1.2, 8.0);
        let cam = Vec3::new(4.0, 3.0, -4.0);
        let mut clock = 100.0;
        for frame in 0..240 {
            clock += 1.0 / 60.0;
            sim.step(1.0 / 60.0, clock, start, end, cam, &mut r);
            assert!(!r.indices.is_empty(), "frame {frame} drew nothing");
            assert!(r.positions.iter().flatten().all(|v| v.is_finite()));
            assert_eq!(r.positions.len() % 3, 2);
            assert!(r.indices.iter().all(|&i| (i as usize) < r.positions.len()));
            // The bolt stays near the line from start to end.
            for p in &r.positions {
                let p = Vec3::from_array(*p);
                let along = (p - start).dot((end - start).normalize());
                assert!(along > -1.0 && along < 9.0, "frame {frame}: {p}");
            }
        }
        // After the colour sweep, the ribbon is lit along most of its length.
        let lit = r.colors.iter().filter(|c| c[3] > 0.5).count();
        assert!(lit * 2 > r.colors.len(), "{lit} of {}", r.colors.len());
    }

    #[test]
    fn colour_bytes_wrap_like_the_client() {
        assert_eq!(channel_byte(1.0), 255);
        assert_eq!(channel_byte(0.5), 127);
        assert_eq!(channel_byte(1.2), 50);
        assert_eq!(channel_byte(f32::NAN), 0);
    }

    #[test]
    fn a_bolt_with_no_length_draws_nothing() {
        let mut sim = LightningSim::start(&force_lightning_spec(), 0.0, 3);
        let mut r = Ribbon::default();
        sim.step(0.016, 0.016, Vec3::ONE, Vec3::ONE, Vec3::ZERO, &mut r);
        assert!(r.indices.is_empty());
    }

    fn trace_nodes(
        install: &tor_vfs::Install,
        abl_name: &str,
        fx: &str,
        resolved: &swtor_combat_data::fx::ResolvedFx,
    ) -> usize {
        let mut nodes = 0;
        for z in &resolved.lightning {
            nodes += 1;
            let tex_ok = z
                .texture
                .as_deref()
                .is_some_and(|t| install.read(t).is_some_and(|r| r.is_ok()));
            let mut sim = LightningSim::start(&z.spec, 50.0, 11);
            let mut r = Ribbon::default();
            let (start, end) = (Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.3, 1.1, 10.0));
            let mut clock = 50.0;
            let (mut drawn, mut max_verts, mut peak_a, mut max_w) = (0, 0, 0.0f32, 0.0f32);
            let mut peak_rgb = 0.0f32;
            for _ in 0..120 {
                clock += 1.0 / 60.0;
                sim.step(
                    1.0 / 60.0,
                    clock,
                    start,
                    end,
                    Vec3::new(5.0, 3.0, 0.0),
                    &mut r,
                );
                if !r.indices.is_empty() {
                    drawn += 1;
                }
                assert!(
                    r.positions.iter().flatten().all(|v| v.is_finite()),
                    "{abl_name} {}",
                    z.name
                );
                max_verts = max_verts.max(r.positions.len());
                peak_a = r.colors.iter().fold(peak_a, |a, c| a.max(c[3]));
                peak_rgb = r
                    .colors
                    .iter()
                    .fold(peak_rgb, |a, c| a.max(c[0].max(c[1]).max(c[2])));
                for pair in r.positions.chunks(3) {
                    if pair.len() == 3 {
                        let w = Vec3::from_array(pair[1]).distance(Vec3::from_array(pair[2]));
                        max_w = max_w.max(w);
                    }
                }
            }
            eprintln!(
                "{abl_name} {} node {} start {:?} stop {:?}: texture {} {:?}, {drawn}/120 frames drawn, up to {max_verts} vertices, peak alpha {peak_a:.2}, peak rgb {peak_rgb:.2}, hue {}, widest {max_w:.2} m, blend {}, bloom {}",
                fx,
                z.name,
                z.when_to_start,
                z.when_to_stop,
                if tex_ok { "found" } else { "MISSING" },
                z.texture,
                z.spec.texture_hueing || z.spec.use_hue,
                if z.spec.alpha_blend {
                    "alpha"
                } else {
                    "additive"
                },
                z.spec.bloom_mode,
            );
            if tex_ok {
                assert_eq!(
                    drawn, 120,
                    "{abl_name} {} drew on only {drawn} of 120 frames",
                    z.name
                );
            }
        }
        nodes
    }

    /// Traces real lightning abilities from the live archives through the
    /// ability record, its appearance scripts, the effect resolver and the
    /// lightning simulator. It does nothing when no SWTOR install is found.
    #[test]
    fn live_lightning_abilities_draw_steady_bolts() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        let table =
            swtor_combat_data::actions::table_for_body(&install, "bfnnew").unwrap_or_default();
        let mut abilities: Vec<String> = [
            "abl.sith_inquisitor.force_lightning",
            "abl.sith_inquisitor.shock",
            "abl.sith_inquisitor.lightning_strike",
            "abl.sith_inquisitor.electrocute",
            "abl.sith_inquisitor.force_storm",
            "abl.sith_inquisitor.chain_lightning",
        ]
        .map(String::from)
        .to_vec();
        for wanted in ["electrocute", "chain_lightning"] {
            let found: Vec<String> = catalog
                .names_starting_with("abl.sith_inquisitor")
                .into_iter()
                .filter(|n| n.contains(wanted))
                .collect();
            eprintln!("records ending with {wanted}: {found:?}");
            abilities.extend(found.into_iter().filter(|n| n.starts_with("abl.")).take(2));
        }
        let mut traced = 0;
        for abl_name in abilities.iter().map(String::as_str) {
            let Ok(fields) = catalog.fields_by_name(&install, abl_name) else {
                eprintln!("{abl_name}: not in the catalog");
                continue;
            };
            let abl = swtor_combat_data::abilities::Ability::from_record(abl_name, &fields)
                .with_effects(&source);
            let scripts =
                swtor_combat_data::actions::plays(&install, &catalog, &abl.scripts, &table, None);
            let mut nodes = 0;
            for sc in &scripts {
                for cmd in &sc.effects {
                    let Some(resolved) = swtor_combat_data::fx::resolve_with_params(
                        &install,
                        &cmd.fx,
                        false,
                        &cmd.params,
                    ) else {
                        continue;
                    };
                    nodes += trace_nodes(&install, abl_name, &cmd.fx, &resolved);
                }
            }
            eprintln!(
                "{abl_name}: {} scripts, {nodes} lightning nodes",
                scripts.len()
            );
            if nodes > 0 {
                traced += 1;
            }
        }
        {
            let fx = "abilities/sith_inquisitor/si_electrocute_target_01";
            let resolved = swtor_combat_data::fx::resolve(&install, fx, true)
                .expect("resolve the Electrocute hit effect");
            let n = trace_nodes(&install, "electrocute hit effect", fx, &resolved);
            eprintln!(
                "{fx}: {n} lightning nodes, {} emitters, {} models",
                resolved.emitters.len(),
                resolved.models.len()
            );
        }
        assert!(traced >= 3, "only {traced} abilities had lightning nodes");
    }

    fn test_ribbon(vertex_count: usize) -> Ribbon {
        let mut r = Ribbon::default();
        for i in 0..vertex_count {
            let x = (i as f32) * 0.25 + 1.0;
            r.positions.push([x, 1.0, 2.0]);
            r.normals.push([0.0, 1.0, 0.0]);
            r.uvs.push([0.5, 0.25]);
            r.colors.push([0.2, 0.6, 1.0, 0.9]);
        }
        let quads = vertex_count / 4;
        for q in 0..quads {
            let b = (q * 4) as u32;
            r.indices
                .extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        r
    }

    #[test]
    fn ribbon_mesh_preserves_asset_id_and_bounds_across_growth_and_shrink() {
        use bevy::mesh::{Indices, VertexAttributeValues};

        let mut meshes = Assets::<Mesh>::default();
        let handle = meshes.add(empty_ribbon_mesh());
        let initial_id = handle.id();

        let mut prev_cap = 0usize;
        for count in [0usize, 32, 16, 64] {
            let ribbon = test_ribbon(count);
            {
                let mut mesh = meshes.get_mut(&handle).expect("mesh asset present");
                update_ribbon_mesh(&mut mesh, &ribbon);
            }
            assert_eq!(
                handle.id(),
                initial_id,
                "Handle<Mesh> AssetId changed at count={count}"
            );

            let mesh = meshes.get(&handle).expect("mesh asset present");
            let Some(VertexAttributeValues::Float32x3(pos)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("missing position attribute");
            };
            let Some(VertexAttributeValues::Float32x3(norm)) =
                mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
            else {
                panic!("missing normal attribute");
            };
            let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                panic!("missing uv attribute");
            };
            let Some(VertexAttributeValues::Float32x4(col)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
            else {
                panic!("missing color attribute");
            };
            let Some(Indices::U32(idx)) = mesh.indices() else {
                panic!("missing u32 indices");
            };

            let v_cap = pos.len();
            assert!(v_cap >= count.max(3));
            assert!(
                v_cap >= prev_cap,
                "vertex buffer shrank from {prev_cap} to {v_cap}"
            );
            prev_cap = v_cap;

            assert_eq!(norm.len(), v_cap);
            assert_eq!(uv.len(), v_cap);
            assert_eq!(col.len(), v_cap);
            assert_eq!(idx.len() % 3, 0);
            assert!(idx.len() >= ribbon.indices.len().max(3));
            assert!(
                idx.iter().all(|&i| (i as usize) < v_cap),
                "index out of bounds for v_cap={v_cap}"
            );

            // Active vertices and indices match the submitted ribbon.
            assert_eq!(&pos[..count], &ribbon.positions[..]);
            assert_eq!(&col[..count], &ribbon.colors[..]);
            assert_eq!(&idx[..ribbon.indices.len()], &ribbon.indices[..]);

            // Trailing vertices rest on the first real one, so they do not
            // move the middle the ribbon is sorted by. Trailing triangles are
            // degenerate (0, 0, 0).
            let rest = pos
                .first()
                .copied()
                .filter(|_| count > 0)
                .unwrap_or_default();
            assert!(pos[count..].iter().all(|&p| p == rest));
            assert!(col[count..].iter().all(|&c| c == [0.0, 0.0, 0.0, 0.0]));
            assert!(idx[ribbon.indices.len()..].iter().all(|&i| i == 0));
        }
    }

    #[test]
    fn step_beam_updates_linked_light_directly_and_keeps_mesh_handle() {
        let mut world = World::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        world.insert_resource(time);
        world.insert_resource(Assets::<Mesh>::default());

        let from_ent = world
            .spawn((GlobalTransform::from_translation(Vec3::new(0.0, 2.0, 0.0)),))
            .id();
        let to_ent = world
            .spawn((GlobalTransform::from_translation(Vec3::new(4.0, 2.0, 6.0)),))
            .id();
        let light_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY, FxNode))
            .id();

        let mesh_handle = world
            .resource_mut::<Assets<Mesh>>()
            .add(empty_ribbon_mesh());
        let batch_key = super::particle_sim::BillboardBatchKey::for_lightning(
            bevy::asset::AssetId::invalid(),
            2,
            2,
            1,
            [Vec4::ONE; 4],
            false,
            1.0,
        );

        let beam_ent = world
            .spawn((
                Visibility::Hidden,
                FxBeam {
                    spec: force_lightning_spec(),
                    sim: None,
                    seed: 7,
                    from_entity: from_ent,
                    to_entity: Some(to_ent),
                    to_pos: Vec3::ZERO,
                    linked_light: Some(light_ent),
                    mesh: mesh_handle,
                    material: Handle::default(),
                    batch_key,
                    vert_count: 0,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(
            |mut commands: Commands,
             entities: &bevy::ecs::entity::Entities,
             time: Res<Time>,
             places: Query<&GlobalTransform, Without<FxTimedMesh>>,
             mut node_transforms: Query<&mut Transform, Without<FxTimedMesh>>,
             mut meshes: ResMut<Assets<Mesh>>,
             mut beams: Query<(Entity, &mut FxBeam)>,
             mut batch_pool: Local<FxLightningBatchPool>,
             mut scratch: Local<Ribbon>| {
                batch_pool.begin_frame(&mut commands, entities);
                for (entity, mut beam) in &mut beams {
                    let slot = beam.batch_key.slot_for(entity);
                    step_beam(
                        &mut commands,
                        entity,
                        &mut beam,
                        slot,
                        time.delta_secs(),
                        time.elapsed_secs_f64(),
                        Some(Vec3::new(2.0, 3.0, -4.0)),
                        &places,
                        &mut node_transforms,
                        &mut meshes,
                        entities,
                        &mut batch_pool,
                        &mut scratch,
                    );
                }
                batch_pool.flush(&mut commands, &mut meshes);
            },
        );

        for step_idx in 0..4 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
            schedule.run(&mut world);
            let light_tf = world
                .get::<Transform>(light_ent)
                .expect("light transform present");
            let expected_mid = Vec3::new(2.0, 2.0, 3.0);
            assert!(
                light_tf.translation.distance(expected_mid) < 1e-4,
                "step {step_idx}: expected midpoint {expected_mid:?}, got {:?}",
                light_tf.translation
            );
            let beam = world.get::<FxBeam>(beam_ent).expect("beam present");
            assert!(beam.vert_count > 0);
        }
    }
}
