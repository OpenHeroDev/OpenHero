//! Particle trails, built and drawn the way the client builds them.
//!
//! A particle file with `DoTrail` gives each of its particles a trail. A
//! trail is a strip of point pairs. Every `TrailAddRate` seconds the trail
//! takes the particle's two `TrailVertex` points, placed in the particle's
//! frame, as a new pair. Each pair lasts `TrailDecay` seconds. When the
//! particle dies the trail stays behind and fades out over 1.5 seconds. The
//! rules are in `docs/FX-PARTICLE-SPEC.md`.
//!
//! Positions are in the effect files' units (a tenth of a metre), in world
//! space.

use std::collections::VecDeque;

use bevy::prelude::*;
use fmt_swtor::fxparticle::ParticleSpec;

use super::lightning::Ribbon;

const FX_TO_METRES: f32 = 10.0;
/// The most pairs one trail keeps. The oldest pair goes when a new one
/// arrives.
const MAX_SEGMENTS: usize = 100;
/// How long a trail fades after its particle dies, in seconds.
const DETACH_FADE: f64 = 1.5;
/// The shortest step between pair midpoints that the smoothing looks at.
const SMOOTH_MIN_STEP: f32 = 0.05;
/// The smoothing leaves a turn alone when the cosine of its angle is above
/// this.
const SMOOTH_MAX_DOT: f32 = 0.996;
/// The smoothing adds one pair for each turn of this many radians (about
/// 5 degrees).
const SMOOTH_STEP_ANGLE: f32 = 0.087_366_5;

#[derive(Debug, Clone, Copy)]
struct Segment {
    v1: Vec3,
    v2: Vec3,
    time: f64,
}

/// The frame a trail's points are placed in: three axes and an origin.
#[derive(Debug, Clone, Copy)]
pub(super) struct TrailFrame {
    x: Vec3,
    y: Vec3,
    z: Vec3,
    origin: Vec3,
}

impl TrailFrame {
    fn place(&self, local: Vec3) -> Vec3 {
        self.origin + self.x * local.x + self.y * local.y + self.z * local.z
    }
}

/// What a trail needs to know about its particle in one frame.
pub(super) struct ParticleState {
    /// The particle's position in world space.
    pub pos: Vec3,
    /// The particle's velocity in world space.
    pub vel: Vec3,
    /// The particle's age and its full life, in seconds.
    pub age: f32,
    pub life: f32,
    /// The emitter's world axes, scale included.
    pub emitter_axes: [Vec3; 3],
}

/// One trail of one particle.
#[derive(Debug)]
pub(super) struct Trail {
    /// The particle the trail follows, until it dies.
    pub owner: Option<u64>,
    secondary: bool,
    birth: f64,
    /// The particle's life when the trail was made. Colours are read over it.
    span: f32,
    /// Turn the trail to follow the particle's motion.
    follow_motion: bool,
    /// The trail's `TrailDecay`, times the emitter's modifier.
    decay: f32,
    last_add: f64,
    segs: VecDeque<Segment>,
    /// The last pair added and the one before it.
    head: Option<(Vec3, Vec3)>,
    prev: Option<(Vec3, Vec3)>,
    /// The particle's current edge points in its own frame.
    local: (Vec3, Vec3),
    frame: Option<TrailFrame>,
    last_origin: Option<Vec3>,
    last_dir: Vec3,
    detached: Option<f64>,
    dead: bool,
}

impl Trail {
    pub fn new(owner: u64, secondary: bool, follow_motion: bool, clock: f64, life: f32) -> Self {
        Self {
            owner: Some(owner),
            secondary,
            birth: clock,
            span: life,
            follow_motion,
            decay: 0.0,
            last_add: f64::NEG_INFINITY,
            segs: VecDeque::new(),
            head: None,
            prev: None,
            local: (Vec3::ZERO, Vec3::ZERO),
            frame: None,
            last_origin: None,
            last_dir: Vec3::ZERO,
            detached: None,
            dead: false,
        }
    }

    pub fn is_secondary(&self) -> bool {
        self.secondary
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// The particle died. A trail with no decay goes at once. Otherwise it
    /// stays and fades.
    pub fn detach(&mut self, clock: f64) {
        self.owner = None;
        self.detached = Some(clock);
        if self.decay <= 0.0 {
            self.dead = true;
        }
    }

    /// The trail's frame for the particle's current state.
    fn compute_frame(&mut self, s: &ParticleState) -> TrailFrame {
        let origin = s.pos;
        let mut axes = None;
        if self.follow_motion {
            let mut d = self.last_origin.map_or(Vec3::ZERO, |o| origin - o);
            if d.length() == 0.0 {
                d = self.last_dir;
            }
            if d.length() == 0.0 {
                d = s.vel;
            }
            let len = d.length();
            if len > 0.0 {
                let d = d / len;
                let side = Vec3::new(-d.z, 0.0, d.x).normalize_or_zero();
                let up = side.cross(d);
                self.last_dir = d;
                axes = Some([side, up, d]);
            }
        }
        let [x, y, z] = axes.unwrap_or(s.emitter_axes);
        self.last_origin = Some(origin);
        TrailFrame { x, y, z, origin }
    }

    /// Moves the trail with its particle, adds a pair when it is due and
    /// drops pairs older than the decay.
    pub fn update(
        &mut self,
        spec: &ParticleSpec,
        s: Option<&ParticleState>,
        decay_mod: f32,
        clock: f64,
        seed: &mut u32,
    ) {
        if self.dead {
            return;
        }
        let clk = clock as f32;
        if let Some(s) = s {
            self.decay = spec
                .trail_decay
                .as_ref()
                .map_or(0.0, |d| d.read_ranged(s.age, 0.0, s.life, seed, clk))
                * decay_mod;
            let frame = self.compute_frame(s);
            self.frame = Some(frame);
            if clock >= self.last_add + f64::from(spec.trail_add_rate) {
                let pts = if self.secondary {
                    &spec.secondary_trail_vertex
                } else {
                    &spec.trail_vertex
                };
                let read = |v: &Option<fmt_swtor::fxparam::VectorParam>, seed: &mut u32| {
                    v.as_ref().map_or(Vec3::ZERO, |v| {
                        Vec3::from_array(v.read_ranged(s.age, 0.0, s.life, seed, clk))
                    })
                };
                let l1 = read(&pts[0], seed);
                let l2 = read(&pts[1], seed);
                self.local = (l1, l2);
                self.add(frame.place(l1), frame.place(l2), clock);
            }
        }
        if self.decay > 0.0 {
            let life = f64::from(self.decay);
            while !self.segs.is_empty()
                && self.segs[0].time + life < clock
                && (self.segs.len() == 1 || self.segs[1].time + life < clock)
            {
                self.segs.pop_front();
            }
            if self.segs.is_empty() {
                self.prev = None;
            }
        }
        // Detached trails fade for 1.5 seconds. A trail with fewer than two
        // pairs draws nothing.
        if let Some(t) = self.detached
            && (clock - t > DETACH_FADE || self.segs.len() < 2)
        {
            self.dead = true;
        }
    }

    fn push(&mut self, v1: Vec3, v2: Vec3, time: f64) {
        if self.segs.len() >= MAX_SEGMENTS {
            self.segs.pop_front();
        }
        self.segs.push_back(Segment { v1, v2, time });
    }

    /// Adds a pair. A pair that repeats the last one is skipped. A sharp
    /// turn is filled in with a smooth curve, one pair for every 5 degrees.
    fn add(&mut self, v1: Vec3, v2: Vec3, clock: f64) {
        if self.head == Some((v1, v2)) {
            return;
        }
        if self.segs.is_empty() {
            self.push(v1, v2, clock);
            self.prev = None;
            self.head = Some((v1, v2));
            self.last_add = clock;
            return;
        }
        let head = self.head.unwrap_or((v1, v2));
        let prev = self.prev.unwrap_or(head);
        let mid = |p: (Vec3, Vec3)| (p.0 + p.1) * 0.5;
        let d1 = mid(head) - mid(prev);
        let d2 = mid((v1, v2)) - mid(head);
        let mut pieces = 1;
        if d1.length() > SMOOTH_MIN_STEP && d2.length() > SMOOTH_MIN_STEP {
            let dot = d1.normalize().dot(d2.normalize());
            if dot.abs() <= SMOOTH_MAX_DOT {
                pieces = ((dot.clamp(-1.0, 1.0).acos() / SMOOTH_STEP_ANGLE) as usize).max(1);
            }
        }
        if pieces > 1 && self.head.is_some() {
            // Cubic Hermite between the last pair and the new one. Each
            // edge's tangent at the last pair runs from the pair before it
            // to the new pair, and at the new pair along the last step.
            let h = |a: Vec3, b: Vec3, ta: Vec3, tb: Vec3, s: f32| {
                let s2 = s * s;
                let s3 = s2 * s;
                a * (2.0 * s3 - 3.0 * s2 + 1.0)
                    + b * (3.0 * s2 - 2.0 * s3)
                    + ta * (s3 - 2.0 * s2 + s)
                    + tb * (s3 - s2)
            };
            let t1a = (v1 - prev.0) * 0.5;
            let t2a = (v2 - prev.1) * 0.5;
            let t1b = v1 - head.0;
            let t2b = v2 - head.1;
            for k in 0..pieces {
                let s = (k + 1) as f32 / pieces as f32;
                let time = self.last_add + f64::from(s) * (clock - self.last_add);
                self.push(h(head.0, v1, t1a, t1b, s), h(head.1, v2, t2a, t2b, s), time);
            }
        } else {
            self.push(v1, v2, clock);
        }
        self.prev = Some(head);
        self.head = Some((v1, v2));
        self.last_add = clock;
    }

    /// Writes the trail's strip into `out`, in world metres. `tint` is the
    /// emitter node's tint.
    pub fn draw(&self, spec: &ParticleSpec, tint: [f32; 4], clock: f64, out: &mut Ribbon) {
        let mut pairs = Vec::with_capacity(self.segs.len() + 1);
        self.draw_with_scratch(spec, tint, clock, out, &mut pairs);
    }

    /// Populates `pairs` with `(v1, v2, col1, col2, u)` for each segment of this trail.
    fn fill_pairs(
        &self,
        spec: &ParticleSpec,
        tint: [f32; 4],
        clock: f64,
        pairs: &mut Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    ) -> bool {
        pairs.clear();
        if self.dead || self.segs.is_empty() {
            return false;
        }
        let a = (clock - self.birth) as f32;
        let read = |c: &Option<fmt_swtor::fxparam::ColorParam>| {
            Vec4::from_array(
                c.as_ref()
                    .map_or([1.0; 4], |c| c.read_ranged(a, 0.0, self.span)),
            )
        };
        let mut length = spec.trail_length_modifier.as_ref().map_or(1.0, |l| {
            l.read_ranged(a, 0.0, self.span, &mut 1, clock as f32)
        });
        if self.decay > 0.0 && a / self.decay < 1.0 {
            // The trail grows in over its first decay.
            length *= a / self.decay;
        }
        // `ColorParam::read_ranged` uses stack-local `[lo, hi]` and ping-pong flags per
        // call, so sharing `spec.trail_colors` and `spec.animated_tint` across trails keeps
        // each trail's `[0, self.span]` range and ping-pong direction isolated.
        let t = read(&spec.animated_tint) * Vec4::from_array(tint);
        let mut c = [0usize, 1, 2, 3].map(|i| read(&spec.trail_colors[i]) * t);
        if let Some(d) = self.detached {
            let f = (1.0 - ((clock - d) / DETACH_FADE) as f32).max(0.0);
            for v in &mut c {
                *v *= f;
            }
        }
        let [c1, c2, c3, c4] = c;
        for s in &self.segs {
            let r = (clock - s.time) as f32 / self.decay / length;
            let k = if r.is_nan() { 1.0 } else { r.min(1.0) };
            pairs.push((s.v1, s.v2, c3 + (c1 - c3) * k, c4 + (c2 - c4) * k, 1.0 - r));
        }
        if self.detached.is_none()
            && let Some(f) = self.frame
        {
            pairs.push((f.place(self.local.0), f.place(self.local.1), c3, c4, 1.0));
        }
        pairs.len() >= 2
    }

    /// Writes the trail's `TriangleList` quads into `out`, reusing `pairs`.
    pub fn draw_with_scratch(
        &self,
        spec: &ParticleSpec,
        tint: [f32; 4],
        clock: f64,
        out: &mut Ribbon,
        pairs: &mut Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    ) {
        if !self.fill_pairs(spec, tint, clock, pairs) {
            return;
        }
        let pack = |v: Vec4| v.clamp(Vec4::ZERO, Vec4::ONE).to_array();
        for w in pairs.windows(2) {
            let base = out.positions.len() as u32;
            for (p, col, u, v) in [
                (w[0].0, w[0].2, w[0].4, 0.0),
                (w[0].1, w[0].3, w[0].4, 1.0),
                (w[1].0, w[1].2, w[1].4, 0.0),
                (w[1].1, w[1].3, w[1].4, 1.0),
            ] {
                out.positions.push((p * FX_TO_METRES).to_array());
                out.normals.push([0.0, 1.0, 0.0]);
                out.uvs.push([if u.is_finite() { u } else { 0.0 }, v]);
                out.colors.push(pack(col));
            }
            out.indices.extend_from_slice(&[
                base,
                base + 1,
                base + 2,
                base + 1,
                base + 3,
                base + 2,
            ]);
        }
    }

    /// Appends the trail into a shared `TriangleStrip` `Ribbon` using two
    /// degenerate join vertices when `out` is non-empty, reusing `pairs`.
    pub fn draw_strip_with_scratch(
        &self,
        spec: &ParticleSpec,
        tint: [f32; 4],
        clock: f64,
        out: &mut Ribbon,
        pairs: &mut Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    ) {
        if !self.fill_pairs(spec, tint, clock, pairs) {
            return;
        }
        let pack = |v: Vec4| v.clamp(Vec4::ZERO, Vec4::ONE).to_array();
        let u0 = if pairs[0].4.is_finite() {
            pairs[0].4
        } else {
            0.0
        };
        if let Some(&last_pos) = out.positions.last() {
            let last_norm = out.normals.last().copied().unwrap_or([0.0, 1.0, 0.0]);
            let last_uv = out.uvs.last().copied().unwrap_or([0.0, 0.0]);
            let last_col = out.colors.last().copied().unwrap_or([0.0; 4]);
            out.positions.push(last_pos);
            out.normals.push(last_norm);
            out.uvs.push(last_uv);
            out.colors.push(last_col);

            out.positions.push((pairs[0].0 * FX_TO_METRES).to_array());
            out.normals.push([0.0, 1.0, 0.0]);
            out.uvs.push([u0, 0.0]);
            out.colors.push(pack(pairs[0].2));
        }
        for &(v1, v2, c1, c2, u_raw) in pairs.iter() {
            let u = if u_raw.is_finite() { u_raw } else { 0.0 };
            out.positions.push((v1 * FX_TO_METRES).to_array());
            out.normals.push([0.0, 1.0, 0.0]);
            out.uvs.push([u, 0.0]);
            out.colors.push(pack(c1));

            out.positions.push((v2 * FX_TO_METRES).to_array());
            out.normals.push([0.0, 1.0, 0.0]);
            out.uvs.push([u, 1.0]);
            out.colors.push(pack(c2));
        }
    }
}
