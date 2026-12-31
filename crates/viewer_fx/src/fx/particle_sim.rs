//! Billboard particles, simulated the way the client simulates them.
//!
//! An emitter node runs its particle file chain. The emitter file decides
//! when, how many and where particles are born. The particle file it names
//! decides how each particle lives, moves and looks. The rules are in
//! `docs/FX-PARTICLE-SPEC.md`.
//!
//! The simulation runs in the effect files' own units (a tenth of a world
//! metre) and converts to metres only for drawing.

use std::sync::Arc;

use bevy::math::Vec3A;
use bevy::prelude::*;
use fmt_swtor::fxparticle::{Collision, Orientation, ParticleSpec, Shape};
use fmt_swtor::fxspec::lcg_next;
use swtor_combat_data::fx::{CollisionResponse, OrientationAxis, ParticleTree};

use super::lightning::Ribbon;
use super::particle_trail::{ParticleState, Trail};

const FX_TO_METRES: f32 = 10.0;
/// The most particles one emission makes.
const MAX_PER_EMISSION: u32 = 50;
/// The client kills a particle beyond this distance from the camera when the
/// file sets no maximum distance. In effect units.
const DEFAULT_MAX_DISTANCE: f32 = 20.0;

/// One live particle. Positions and velocities are in effect units. A linked
/// particle keeps them in its emitter's frame.
#[derive(Debug, Clone)]
struct Particle {
    birth: f64,
    life: f32,
    pos: Vec3,
    vel: Vec3,
    /// Vertical speed gathered from buoyancy.
    vy: f32,
    rot: f32,
    drot: Option<f32>,
    size: Option<f32>,
    scale_2d: Option<(f32, f32)>,
    pivot: Option<(f32, f32)>,
    frame: u32,
    next_frame: u32,
    frame_timer: f32,
    frame_blend: f32,
    uv_rect: (f32, f32, f32, f32),
    dead: bool,
    resting: bool,
    normal: Vec3,
    /// The particle's number within its system.
    id: u64,
    /// A model particle's rotation in radians, as pitch, yaw and roll.
    rot3: Vec3,
    /// A model particle's constant spin, drawn once.
    drot3: Option<Vec3>,
    /// A model particle's constant `Scale3D` and `UniformScale3D`.
    scale3: Vec3,
    uscale: f32,
}

/// What each particle of a system is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleKind {
    Billboard,
    Model,
    Effect,
    ChildEmitter,
}

impl ParticleKind {
    pub fn of(tree: &ParticleTree) -> Option<Self> {
        use fmt_swtor::fxparticle::ParticleType;
        // The client picks the particle maker by the particle file's type,
        // and makes none when that file has no lifespan.
        let child_tree = tree.child.as_ref()?;
        let child = &child_tree.spec;
        if tree.spec.do_child_emitter && child.particle_type == ParticleType::BasicEmitter {
            return Self::of(child_tree).map(|_| Self::ChildEmitter);
        }
        child.life_span.as_ref()?;
        match child.particle_type {
            ParticleType::BillboardPoint => Some(Self::Billboard),
            ParticleType::Granny => Some(Self::Model),
            ParticleType::FxSpec => Some(Self::Effect),
            _ => None,
        }
    }
}

/// One model particle's pose and colour for this frame, in world metres.
pub struct ModelDraw {
    pub id: u64,
    pub transform: Transform,
    /// `DiffuseColor`, with its alpha multiplied by the distance fade.
    pub color: [f32; 4],
}

/// One emitter node's particle system.
pub struct EmitterSim {
    tree: Arc<ParticleTree>,
    start: f64,
    acc: f32,
    started: bool,
    next_emit: f64,
    carry: f32,
    last_pos: Vec3,
    seed: u32,
    /// The node's `_fxParticleLifeSpanModifier`.
    life_mod: f32,
    /// The node's `_fxTintColor`.
    tint: [f32; 4],
    /// The shared draw of a constant scale pair.
    scale_cache: Option<(f32, f32)>,
    parts: Vec<Particle>,
    kind: ParticleKind,
    next_id: u64,
    /// Particles born since the last call to [`EmitterSim::take_events`],
    /// with their offset in the emitter's frame.
    born: Vec<(u64, Vec3)>,
    /// Particles that died since the last call.
    died: Vec<u64>,
    /// World positions (metres) and surface normals of dying particles for `EmitAtDeathSpec`.
    died_positions: Vec<(Vec3, Vec3)>,
    /// True after `RunUp` pre-warming so the first frame rebases `start`/births to live clock.
    clock_rebase: bool,
    /// The trails of live particles and the fading trails of dead ones.
    trails: Vec<Trail>,
    /// The node's `_fxTrailDecayModifier`.
    trail_decay_mod: f32,
    /// Whether `Orientation::None` billboards face the camera (`_fxFacing`).
    facing: bool,
    /// Optional per-weapon-color `TextureNumber` override for 2x2 atlas selection.
    texture_number_override: Option<u32>,
    /// The emitter's own `LifeSpan` in seconds (`0.0` = infinite).
    emitter_life: f32,
}

/// The emitter's frame in effect units.
#[derive(Clone, Copy)]
pub struct Frame {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

impl Frame {
    pub fn from_world(world: &GlobalTransform) -> Self {
        let (scale, rot, pos) = world.to_scale_rotation_translation();
        Self {
            pos: pos / FX_TO_METRES,
            rot,
            scale,
        }
    }
}

impl EmitterSim {
    pub fn new(
        tree: Arc<ParticleTree>,
        clock: f64,
        seed: u32,
        life_mod: f32,
        tint: [f32; 4],
    ) -> Self {
        let mut emitter_seed = 0u32;
        let emitter_life = tree
            .spec
            .life_span
            .as_ref()
            .map_or(0.0, |p| p.get(0.0, &mut emitter_seed, 0.0).max(0.0));
        Self {
            start: clock,
            acc: 0.0,
            started: false,
            next_emit: clock,
            carry: 0.0,
            last_pos: Vec3::ZERO,
            seed: seed | 1,
            life_mod,
            tint,
            scale_cache: None,
            parts: Vec::new(),
            kind: ParticleKind::of(&tree).unwrap_or(ParticleKind::Billboard),
            next_id: 0,
            born: Vec::new(),
            died: Vec::new(),
            died_positions: Vec::new(),
            clock_rebase: false,
            trails: Vec::new(),
            trail_decay_mod: 1.0,
            facing: true,
            texture_number_override: None,
            emitter_life,
            tree,
        }
    }

    pub fn with_facing(mut self, facing: bool) -> Self {
        self.facing = facing;
        self
    }

    pub fn with_texture_number(mut self, texture_number: Option<u32>) -> Self {
        self.texture_number_override = texture_number;
        self
    }

    /// Sets the node's `_fxTrailDecayModifier`.
    pub fn with_trail_decay_modifier(mut self, m: f32) -> Self {
        self.trail_decay_mod = m;
        self
    }

    /// True while particles live or trails still fade.
    pub fn busy(&self) -> bool {
        !self.parts.is_empty() || !self.trails.is_empty()
    }

    /// Ends every particle that lives in the emitter's own space. A particle of
    /// an emitter without `LinkChildren` lives in the world and stays.
    fn end_linked(&mut self, clock: f64) {
        if !self.emitter().link_children {
            return;
        }
        for t in &mut self.trails {
            if t.owner.is_some() {
                t.detach(clock);
            }
        }
        self.died.extend(self.parts.drain(..).map(|p| p.id));
    }

    /// Hands over the births and deaths since the last call.
    pub fn take_events(&mut self) -> (Vec<(u64, Vec3)>, Vec<u64>) {
        (
            std::mem::take(&mut self.born),
            std::mem::take(&mut self.died),
        )
    }

    /// Hands over world-space positions (metres) and normals of particles that died this frame.
    pub fn take_death_positions(&mut self) -> Vec<(Vec3, Vec3)> {
        std::mem::take(&mut self.died_positions)
    }

    fn emitter(&self) -> &ParticleSpec {
        &self.tree.spec
    }

    /// The file that describes each particle. An emitter file with no
    /// `EmitSpec` describes its own particles.
    fn particle(&self) -> &ParticleSpec {
        self.tree
            .child
            .as_ref()
            .map_or(&self.tree.spec, |c| &c.spec)
    }

    #[cfg(test)]
    pub fn live_count(&self) -> usize {
        self.parts.len()
    }

    fn rand(&mut self) -> f32 {
        lcg_next(&mut self.seed)
    }

    /// Advances the system by `dt` seconds. A stopped emitter only moves its
    /// live particles.
    pub fn update(&mut self, dt: f32, clock: f64, frame: Frame, cam: Vec3, stopped: bool) {
        self.update_with_env(dt, clock, frame, cam, stopped, None, |_| None);
    }

    /// Advances the system by `dt` seconds with optional chase target position
    /// (in effect units) and world floor query (input in effect units, returning
    /// hit position in metres and unit normal).
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_env(
        &mut self,
        dt: f32,
        clock: f64,
        frame: Frame,
        cam: Vec3,
        stopped: bool,
        chase_pos_fx: Option<Vec3>,
        floor_at: impl Fn(Vec3) -> Option<(Vec3, Vec3)>,
    ) {
        let cam = cam / FX_TO_METRES;
        if self.clock_rebase {
            self.clock_rebase = false;
            self.start += clock;
            self.next_emit += clock;
            for part in &mut self.parts {
                part.birth += clock;
            }
        }
        if self.start.is_nan() {
            // The system starts on its first step.
            self.start = clock - f64::from(dt);
            self.next_emit = self.start;
        }
        self.acc += dt;
        let step = dt.max(self.emitter().update_rate);
        if self.started && step > self.acc {
            self.update_trails(clock, frame, &[]);
            self.step_billboard_visuals(dt, clock);
            return;
        }
        let mut c = clock - f64::from(self.acc);
        if !self.started {
            let expired = self.emitter_life > 0.0 && (c - self.start) as f32 >= self.emitter_life;
            if !stopped && !expired {
                self.emit(c, frame, cam);
            }
            self.next_emit = c + f64::from(self.interval(c, frame, cam));
            self.started = true;
        }
        while self.acc >= step {
            self.step_particles(step, c, frame, cam, chase_pos_fx, &floor_at);
            let expired = self.emitter_life > 0.0 && (c - self.start) as f32 >= self.emitter_life;
            if !stopped && !expired {
                self.emit(c, frame, cam);
            }
            c += f64::from(step);
            self.acc -= step;
        }
        let link = self.emitter().link_children;
        let has_death_spec = self.emitter().emit_at_death_spec.is_some();
        let mut gone = Vec::new();
        let mut deaths = Vec::new();
        self.parts.retain(|p| {
            // Zero-lifespan particles live until emitter stops or HIDE removes them.
            let end_infinite = stopped && p.life <= 0.0;
            if p.dead || end_infinite {
                gone.push(p.id);
                if has_death_spec {
                    let world = if link {
                        frame.pos + frame.rot * p.pos
                    } else {
                        p.pos
                    };
                    deaths.push((world * FX_TO_METRES, p.normal));
                }
                false
            } else {
                true
            }
        });
        self.update_trails(clock, frame, &gone);
        self.died.extend(gone);
        self.died_positions.extend(deaths);
        self.step_billboard_visuals(dt, clock);
    }

    /// Makes, moves, detaches and expires the particles' trails. The client
    /// runs this with each particle's update, on the frame clock.
    fn update_trails(&mut self, clock: f64, frame: Frame, gone: &[u64]) {
        let tree = self.tree.clone();
        let p = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
        for t in &mut self.trails {
            if t.owner.is_some_and(|o| gone.contains(&o)) {
                t.detach(clock);
            }
        }
        if p.do_trail {
            let link = tree.spec.link_children;
            let axes = [
                frame.rot * Vec3::X * frame.scale.x,
                frame.rot * Vec3::Y * frame.scale.y,
                frame.rot * Vec3::Z * frame.scale.z,
            ];
            let count = 1 + usize::from(p.do_secondary_trail);
            let mut seed = self.seed;
            for part in &self.parts {
                let state = ParticleState {
                    pos: if link {
                        frame.pos + frame.rot * part.pos
                    } else {
                        part.pos
                    },
                    vel: if link { frame.rot * part.vel } else { part.vel },
                    age: (clock - part.birth) as f32,
                    life: part.life,
                    emitter_axes: axes,
                };
                for k in 0..count {
                    let secondary = k == 1;
                    let idx = match self
                        .trails
                        .iter()
                        .position(|t| t.owner == Some(part.id) && t.is_secondary() == secondary)
                    {
                        Some(i) => i,
                        None => {
                            self.trails.push(Trail::new(
                                part.id,
                                secondary,
                                p.do_secondary_trail,
                                clock,
                                part.life,
                            ));
                            self.trails.len() - 1
                        }
                    };
                    self.trails[idx].update(
                        p,
                        Some(&state),
                        self.trail_decay_mod,
                        clock,
                        &mut seed,
                    );
                }
            }
            self.seed = seed;
        } else {
            // DoTrail off detaches every trail.
            for t in &mut self.trails {
                if t.owner.is_some() {
                    t.detach(clock);
                }
            }
        }
        let mut seed = self.seed;
        for t in &mut self.trails {
            if t.owner.is_none() {
                t.update(p, None, self.trail_decay_mod, clock, &mut seed);
            }
        }
        self.trails.retain(|t| !t.is_dead());
    }

    /// Writes every trail's strip into `out`, in world metres.
    pub fn draw_trails(&self, clock: f64, out: &mut Ribbon) {
        let mut pairs = Vec::new();
        self.draw_trails_with_scratch(clock, out, &mut pairs);
    }

    /// Writes every trail's `TriangleList` quads into `out`, reusing `pairs`.
    pub fn draw_trails_with_scratch(
        &self,
        clock: f64,
        out: &mut Ribbon,
        pairs: &mut Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    ) {
        out.clear();
        let p = self.particle();
        for t in &self.trails {
            t.draw_with_scratch(p, self.tint, clock, out, pairs);
        }
    }

    /// Appends every trail into a shared `TriangleStrip` `Ribbon` using
    /// degenerate joins, reusing `pairs`.
    pub fn draw_trails_strip(
        &self,
        clock: f64,
        out: &mut Ribbon,
        pairs: &mut Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    ) {
        let p = self.particle();
        for t in &self.trails {
            t.draw_strip_with_scratch(p, self.tint, clock, out, pairs);
        }
    }

    /// Run-up. The client steps a new emitter through one particle lifespan
    /// (read at age 0, at most 60 seconds) before its first frame. The step is
    /// the longer of 1% of that span and the emitter's emit interval, and the
    /// last step is cut to fit. `RunUpCycles` above 0 only turns run-up on.
    pub fn run_up(&mut self, start_frame: Frame) {
        let mut s_tmp = 0;
        let span = self
            .tree
            .child
            .as_ref()
            .and_then(|c| c.spec.life_span.as_ref())
            .map_or(0.0, |s| s.get(0.0, &mut s_tmp, 0.0))
            .min(60.0);
        if span > 0.0 {
            let sim_cam_m = start_frame.pos * FX_TO_METRES;
            let mut pre_clock = -f64::from(span);
            self.start = pre_clock;
            self.next_emit = pre_clock;
            let mut step = f64::from(span) * 0.01;
            step = step.max(f64::from(self.interval(pre_clock, start_frame, sim_cam_m)));
            while pre_clock < 0.0 {
                let dt = step.min(-pre_clock);
                pre_clock += dt;
                self.update(dt as f32, pre_clock, start_frame, sim_cam_m, false);
                step = dt;
            }
        }
        self.died.clear();
        self.died_positions.clear();
        self.clock_rebase = true;
    }

    fn interval(&mut self, c: f64, frame: Frame, cam: Vec3) -> f32 {
        let age = (c - self.start) as f32;
        let mut seed = self.seed;
        let e = self.emitter();
        let mut v = e
            .emit_frequency
            .as_ref()
            .map_or(0.0, |p| p.read_ranged(age, 0.0, 0.0, &mut seed, c as f32));
        let max = e.max_distance_from_camera;
        let min = e.min_distance_from_camera;
        let d = (frame.pos - cam).length();
        if max != 0.0 && d > min {
            let u = (d - min) / (max - min);
            let f = (1.0 + (e.distance_rate_adjustment - 1.0) * u * u).max(1e-30);
            v /= f;
        }
        self.seed = seed;
        v
    }

    fn emit(&mut self, c: f64, frame: Frame, cam: Vec3) {
        if self.started && c < self.next_emit {
            return;
        }
        if self.started {
            self.next_emit = c + f64::from(self.interval(c, frame, cam));
        }
        let e = self.emitter();
        let sub_frame = e.sub_frame;
        let mppm = e.min_particles_per_meter;
        let max_active = e.max_active_emissions;
        let mut count = e
            .number_to_emit
            .min(MAX_PER_EMISSION)
            .max(u32::from(!sub_frame));
        if mppm > 0.0 {
            let moved = (frame.pos - self.last_pos).length() * FX_TO_METRES;
            self.carry += (MAX_PER_EMISSION as f32 / mppm).min(moved);
            let mut n = (self.carry * mppm) as i32;
            if !self.started {
                self.carry = 0.0;
                n = n.min(1);
            }
            count = count.max(n.max(0) as u32);
            self.carry = (self.carry - count as f32 / mppm).max(0.0);
        }
        if max_active != 0 {
            let live = self.parts.len() as u32;
            if live + count > max_active {
                count = max_active.saturating_sub(live);
            }
        }
        for i in 0..count {
            let (p, off) = self.new_particle(c, i, count, frame);
            self.born.push((p.id, off));
            self.parts.push(p);
        }
        if sub_frame || mppm > 0.0 {
            self.last_pos = frame.pos;
        }
    }

    /// Picks a birth offset and a birth velocity from the emitter's shape,
    /// both in the emitter's frame.
    fn shape_sample(&mut self, age: f32) -> (Vec3, Vec3) {
        let mut seed = self.seed;
        let clk = age;
        let tree = self.tree.clone();
        let e = &tree.spec;
        let read = |p: &Option<fmt_swtor::fxparam::ScalarParam>, default: f32, seed: &mut u32| {
            p.as_ref()
                .map_or(default, |p| p.read_ranged(age, 0.0, 0.0, seed, clk))
        };
        let speed = read(&e.initial_particle_velocity, 0.0, &mut seed);
        let shell = read(&e.shell_thickness, 1.0, &mut seed).clamp(0.0, 1.0);
        self.seed = seed;
        let (off, vel) = match e.shape {
            Shape::Point => {
                let r = e.emitter_radius.as_ref().map_or([0.0; 3], |v| {
                    v.read_ranged(age, 0.0, 0.0, &mut self.seed, clk)
                });
                let off = Vec3::new(
                    (self.rand() - 0.5) * r[0],
                    (self.rand() - 0.5) * r[1],
                    (self.rand() - 0.5) * r[2],
                );
                let dir = if off == Vec3::ZERO {
                    Vec3::new(
                        self.rand() * 2.0 - 1.0,
                        self.rand() * 2.0 - 1.0,
                        self.rand() * 2.0 - 1.0,
                    )
                    .normalize_or_zero()
                } else {
                    off.normalize()
                };
                (off, dir * speed)
            }
            Shape::Box => {
                let s = e.box_size.as_ref().map_or([1.0; 3], |v| {
                    v.read_ranged(age, 0.0, 0.0, &mut self.seed, clk)
                });
                let mut u = Vec3::new(self.rand() - 0.5, self.rand() - 0.5, self.rand() - 0.5);
                if shell < 1.0 {
                    // Push one axis into the outer band of the box.
                    let axis = ((self.rand() * 3.0) as usize).min(2);
                    let band = 0.5 * (1.0 - self.rand() * shell);
                    u[axis] = if u[axis] < 0.0 { -band } else { band };
                }
                let off = u * Vec3::from_array(s);
                (off, off.normalize_or_zero() * speed)
            }
            Shape::Ellipsoid => {
                let r = e.ellipsoid_radii.as_ref().map_or([1.0; 3], |v| {
                    v.read_ranged(age, 0.0, 0.0, &mut self.seed, clk)
                });
                let dir = self.unit_vector();
                let k = 1.0 - self.rand() * shell;
                (dir * k * Vec3::from_array(r), dir * speed)
            }
            Shape::Capsule => {
                let mut seed = self.seed;
                let radius = read(&e.capsule_radius, 0.0, &mut seed);
                let height = read(&e.height, 0.0, &mut seed);
                self.seed = seed;
                let a = self.rand() * std::f32::consts::TAU;
                let k = 1.0 - self.rand() * shell;
                let radial = Vec3::new(a.cos(), 0.0, a.sin());
                let y = (self.rand() - 0.5) * height;
                (radial * radius * k + Vec3::Y * y, radial * speed)
            }
            Shape::Spray => {
                let mut seed = self.seed;
                let angle = read(&e.spray_angle, 0.0, &mut seed).to_radians();
                self.seed = seed;
                let theta = (1.0 - self.rand() * shell) * angle;
                let phi = self.rand() * std::f32::consts::TAU;
                let dir = Vec3::new(
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    theta.sin() * phi.sin(),
                );
                (Vec3::ZERO, dir * speed)
            }
        };
        (off, vel)
    }

    fn unit_vector(&mut self) -> Vec3 {
        let z = self.rand() * 2.0 - 1.0;
        let a = self.rand() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        Vec3::new(r * a.cos(), z, r * a.sin())
    }

    fn new_particle(&mut self, c: f64, i: u32, count: u32, frame: Frame) -> (Particle, Vec3) {
        let age_e = (c - self.start) as f32;
        let (off, shape_vel) = self.shape_sample(age_e);
        let link = self.emitter().link_children;
        let tree = self.tree.clone();
        let p = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
        let mut seed = self.seed;
        let clk = c as f32;
        let traj = p
            .trajectory
            .as_ref()
            .map_or(Vec3::ZERO, |v| Vec3::from_array(v.get(clk, &mut seed, clk)));
        let life = p
            .life_span
            .as_ref()
            .map_or(0.0, |s| s.get(0.0, &mut seed, clk))
            * self.life_mod;
        // The client reads the starting rotation from the emitter's file, not
        // from the particle's.
        let e = &tree.spec;
        let life_for_rot = e
            .life_span
            .as_ref()
            .map_or(0.0, |s| s.get(0.0, &mut seed, clk));
        let rot = e
            .initial_rotation_2d
            .as_ref()
            .map_or(0.0, |s| {
                s.read_ranged(age_e, 0.0, life_for_rot, &mut seed, clk)
            })
            .to_radians();
        self.seed = seed;
        let (pos, vel) = if link {
            (off, traj + shape_vel)
        } else {
            let base = if self.started && count > 1 && self.emitter().sub_frame {
                let f = (i + 1) as f32 / count as f32;
                self.last_pos * f + frame.pos * (1.0 - f)
            } else {
                frame.pos
            };
            (
                base + frame.rot * off,
                frame.rot * traj + frame.rot * shape_vel,
            )
        };
        let frames = p.row_size * p.column_size;
        let (frame_no, next, uv_rect) = if frames > 1 {
            let start = if p.start_frame < 0 {
                (self.rand() * frames as f32) as i32
            } else {
                p.start_frame
            };
            let f = (start.max(0) as u32).min(frames - 1);
            (f, self.next_frame_of(f), (0.0, 0.0, 1.0, 1.0))
        } else {
            let mask = self.texture_number_override.unwrap_or(p.texture_number);
            let pick = (self.rand() * 4.0) as u32;
            let flip_u = ((self.next_id + 1) & 1) != 0;
            (0, 0, quadrant_uv_rect(mask, pick, flip_u))
        };
        let (rot3, scale3, uscale) = if self.kind == ParticleKind::Model {
            self.model_init(p)
        } else {
            (Vec3::ZERO, Vec3::ONE, 1.0)
        };
        self.next_id += 1;
        let part = Particle {
            birth: c,
            life,
            pos,
            vel,
            vy: 0.0,
            rot,
            drot: None,
            size: None,
            scale_2d: None,
            pivot: None,
            frame: frame_no,
            next_frame: next,
            frame_timer: 0.0,
            frame_blend: 0.0,
            uv_rect,
            dead: false,
            resting: false,
            normal: if tree.spec.align_to_normal {
                (frame.rot * Vec3::Y).normalize_or(Vec3::Y)
            } else {
                Vec3::Y
            },
            id: self.next_id,
            rot3,
            drot3: None,
            scale3,
            uscale,
        };
        let birth_loc = match self.kind {
            ParticleKind::Effect | ParticleKind::ChildEmitter => {
                if link {
                    off
                } else {
                    pos
                }
            }
            _ => {
                if link {
                    off
                } else {
                    Vec3::ZERO
                }
            }
        };
        (part, birth_loc)
    }

    /// A model particle's starting rotation and constant scales. The
    /// rotation is `InitialRotation3D` in degrees, plus a random turn about
    /// the axes `OrientationAxis` names. `LieFlat` keeps the rotation at zero.
    fn model_init(&mut self, p: &ParticleSpec) -> (Vec3, Vec3, f32) {
        let mut seed = self.seed;
        let clk = 0.0;
        let scale3 = match &p.scale_3d {
            Some(v) if v.is_value() => {
                Vec3::from_array(v.read_ranged(0.0, 0.0, 0.0, &mut seed, clk))
            }
            _ => Vec3::ONE,
        };
        let uscale = match &p.uniform_scale_3d {
            Some(v) if v.is_value() => v.read_ranged(0.0, 0.0, 0.0, &mut seed, clk),
            _ => 1.0,
        };
        self.seed = seed;
        let mut rot = Vec3::ZERO;
        if !p.lie_flat {
            let mut seed = self.seed;
            rot = p.initial_rotation_3d.as_ref().map_or(Vec3::ZERO, |v| {
                Vec3::from_array(v.read_ranged(0.0, 0.0, 0.0, &mut seed, clk))
            }) * 0.017_453_3;
            self.seed = seed;
            let tau = std::f32::consts::TAU;
            match p.orientation {
                Orientation::Xyz => {
                    rot.x += self.rand() * tau;
                    rot.y += self.rand() * tau;
                    rot.z += self.rand() * tau;
                }
                Orientation::X => rot.x += self.rand() * tau,
                Orientation::Y => rot.y += self.rand() * tau,
                Orientation::Z => rot.z += self.rand() * tau,
                Orientation::None => {}
            }
            rot = wrap_tau(rot);
        }
        (rot, scale3, uscale)
    }

    /// Every model particle's pose and colour for this frame.
    pub fn models(&mut self, clock: f64, frame: Frame, cam_pos: Vec3, out: &mut Vec<ModelDraw>) {
        out.clear();
        let tree = self.tree.clone();
        let p = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
        let link = tree.spec.link_children;
        let cam = cam_pos / FX_TO_METRES;
        let clk = clock as f32;
        let mut seed = self.seed;
        for part in &self.parts {
            let age = (clock - part.birth) as f32;
            let color = p
                .diffuse_color
                .as_ref()
                .map_or([1.0; 4], |c| c.read_ranged(age, 0.0, part.life));
            let world = if link {
                frame.pos + frame.rot * part.pos
            } else {
                part.pos
            };
            let d = (world - cam).length();
            let alpha = alpha_falloff(p, world, frame.rot, cam) * color[3];
            if alpha <= 0.001 {
                continue;
            }
            let s3 = match &p.scale_3d {
                Some(v) if !v.is_value() => {
                    Vec3::from_array(v.read_ranged(age, 0.0, part.life, &mut seed, clk))
                }
                Some(_) => part.scale3,
                None => Vec3::ONE,
            };
            let u = match &p.uniform_scale_3d {
                Some(v) if !v.is_value() => v.read_ranged(age, 0.0, part.life, &mut seed, clk),
                _ => part.uscale,
            };
            let scale = s3 * u * distance_scale(p, d);
            let r = part.rot3;
            let mut rotation = Quat::from_euler(EulerRot::YXZ, r.y, r.x, r.z);
            if link || p.orientation == Orientation::None {
                rotation = frame.rot * rotation;
            }
            if p.align_to_trajectory {
                let wv = if link { frame.rot * part.vel } else { part.vel };
                if wv.length_squared() > 1e-6 {
                    rotation = Quat::from_rotation_arc(Vec3::Z, wv.normalize()) * rotation;
                }
            } else if tree.spec.align_to_normal && part.normal.length_squared() > 0.5 {
                rotation = Quat::from_rotation_arc(Vec3::Y, part.normal.normalize()) * rotation;
            }
            out.push(ModelDraw {
                id: part.id,
                transform: Transform {
                    translation: world * FX_TO_METRES,
                    rotation,
                    scale,
                },
                color: [color[0], color[1], color[2], alpha],
            });
        }
        self.seed = seed;
    }

    /// The flipbook frame after `cur`. A move direction of 0 picks a random
    /// different frame.
    fn next_frame_of(&mut self, cur: u32) -> u32 {
        let p = self.particle();
        let frames = (p.row_size * p.column_size) as i32;
        let dir = p.frame_move_direction;
        if frames <= 1 {
            return 0;
        }
        if dir == 0 {
            loop {
                let f = (self.rand() * frames as f32) as i32;
                if f != cur as i32 {
                    return f.rem_euclid(frames) as u32;
                }
            }
        }
        (cur as i32 + dir).rem_euclid(frames) as u32
    }

    fn step_particles(
        &mut self,
        dt: f32,
        c: f64,
        frame: Frame,
        cam: Vec3,
        chase_pos_fx: Option<Vec3>,
        floor_at: &impl Fn(Vec3) -> Option<(Vec3, Vec3)>,
    ) {
        let tree = self.tree.clone();
        let p = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
        let e = &tree.spec;
        let link = e.link_children;
        let age_e = (c - self.start) as f32;
        let max_d = if p.max_distance_from_camera == 0.0 {
            DEFAULT_MAX_DISTANCE
        } else {
            p.max_distance_from_camera
        };
        let min_d = p.min_distance_from_camera;
        let mut seed = self.seed;
        let clk = c as f32;
        let strength = e
            .attractor_strength
            .as_ref()
            .map_or(0.0, |s| s.read_ranged(age_e, 0.0, 0.0, &mut seed, clk));
        let attractor_local = e.attractor_position.as_ref().map_or(Vec3::ZERO, |v| {
            Vec3::from_array(v.read_ranged(age_e, 0.0, 0.0, &mut seed, clk))
        });
        let collision_resp = match p.collision {
            Collision::Ignore => CollisionResponse::None,
            Collision::Die => CollisionResponse::Die,
            Collision::Stop => CollisionResponse::Stop,
            Collision::Bounce => CollisionResponse::Bounce,
            Collision::BounceDie => CollisionResponse::BounceDie,
        };
        for part in &mut self.parts {
            let age = (c - part.birth) as f32;
            if part.life > 0.0 && age > part.life {
                part.dead = true;
                continue;
            }
            let world = if link {
                frame.pos + frame.rot * part.pos
            } else {
                part.pos
            };
            let d2 = (world - cam).length_squared();
            if (d2 != 0.0 && d2 > max_d * max_d) || d2 < min_d * min_d {
                part.dead = true;
                continue;
            }
            if part.resting {
                continue;
            }
            if self.kind == ParticleKind::Model && !p.lie_flat {
                let rate = match &p.delta_rotation_3d {
                    Some(v) if v.is_value() => *part.drot3.get_or_insert_with(|| {
                        Vec3::from_array(v.read_ranged(age, 0.0, part.life, &mut seed, clk))
                    }),
                    Some(v) => Vec3::from_array(v.read_ranged(age, 0.0, part.life, &mut seed, clk)),
                    None => Vec3::ZERO,
                };
                part.rot3 = wrap_tau(part.rot3 + rate * dt);
            }
            if self.kind == ParticleKind::Billboard
                && let Some(dr) = &p.delta_rotation_2d
            {
                let rate = if dr.is_value() {
                    *part
                        .drot
                        .get_or_insert_with(|| dr.read_ranged(0.0, 0.0, 0.0, &mut seed, clk))
                } else {
                    dr.read_ranged(age, 0.0, part.life, &mut seed, clk)
                };
                part.rot += dt * rate;
            }
            let f = 1.0
                - p.drag
                    .as_ref()
                    .map_or(0.0, |s| s.read_ranged(age, 0.0, part.life, &mut seed, clk));
            if f == 0.0 {
                continue;
            }
            let bv = (1.0
                - p.buoyancy
                    .as_ref()
                    .map_or(0.0, |s| s.read_ranged(age, 0.0, part.life, &mut seed, clk)))
                * -0.5;
            if bv != 0.0 {
                part.vy += bv * dt;
            }
            if let Some(cp) = chase_pos_fx {
                let target_local = if link {
                    frame.rot.inverse() * (cp - frame.pos)
                } else {
                    cp
                };
                let to_target = target_local - part.pos;
                if to_target.length_squared() > 1e-6 {
                    let speed = part.vel.length().max(0.2);
                    let desired = to_target.normalize() * speed;
                    part.vel = part.vel.lerp(desired, (dt * 6.0).clamp(0.0, 1.0));
                }
            }
            if strength != 0.0 {
                let a = if link {
                    attractor_local
                } else {
                    frame.pos + frame.rot * attractor_local
                };
                let diff = a - part.pos;
                part.vel += strength / diff.length_squared().max(1e-5) * diff * dt;
            }
            let motion = p.motion.as_ref().map_or(Vec3::ZERO, |v| {
                Vec3::from_array(v.read_ranged(age, 0.0, part.life, &mut seed, clk))
            });
            let mut delta = (part.vel + motion) * dt * f;
            delta.y += part.vy * dt * f;
            let old = part.pos;
            part.pos += delta;
            if collision_resp != CollisionResponse::None {
                let old_w = if link {
                    frame.pos + frame.rot * old
                } else {
                    old
                };
                let new_w = if link {
                    frame.pos + frame.rot * part.pos
                } else {
                    part.pos
                };
                if let Some((hit_m, hit_n)) = floor_at(new_w)
                    && new_w.y * FX_TO_METRES <= hit_m.y
                    && old_w.y * FX_TO_METRES >= hit_m.y - 0.5
                {
                    let mut pos_m = new_w * FX_TO_METRES;
                    let mut vel_m =
                        (if link { frame.rot * part.vel } else { part.vel }) * FX_TO_METRES;
                    let mut vy_m = part.vy * FX_TO_METRES;
                    let res = crate::fx_eval::step_particle_collision(
                        collision_resp,
                        &mut pos_m,
                        &mut vel_m,
                        &mut vy_m,
                        hit_m,
                        hit_n,
                    );
                    if res.collided {
                        part.normal = hit_n;
                        part.pos = if link {
                            frame.rot.inverse() * (pos_m / FX_TO_METRES - frame.pos)
                        } else {
                            pos_m / FX_TO_METRES
                        };
                        part.vel = if link {
                            frame.rot.inverse() * (vel_m / FX_TO_METRES)
                        } else {
                            vel_m / FX_TO_METRES
                        };
                        part.vy = vy_m / FX_TO_METRES;
                        if res.kill || res.emit_death {
                            part.dead = true;
                        }
                        if res.resting {
                            part.resting = true;
                        }
                    }
                }
            }
            if e.collide_with_attractor && strength != 0.0 {
                let a = if link {
                    attractor_local
                } else {
                    frame.pos + frame.rot * attractor_local
                };
                let seg = part.pos - old;
                let t = if seg.length_squared() > 0.0 {
                    (a - old).dot(seg) / seg.length_squared()
                } else {
                    -1.0
                };
                if (a - part.pos).length_squared() < 0.01 || (0.0..=0.1).contains(&t) {
                    part.dead = true;
                }
            }
        }
        self.seed = seed;
    }

    /// Advances billboard visual state (flipbook animation and cached size,
    /// scale, and pivot) in the always-running simulation step so culling
    /// never freezes animation or leaves particle sizes unpopulated.
    fn step_billboard_visuals(&mut self, dt: f32, clock: f64) {
        if self.kind != ParticleKind::Billboard {
            return;
        }
        let tree = self.tree.clone();
        let p = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
        let clk = clock as f32;
        let mut seed = self.seed;
        let x_const = p.x_scale_2d.as_ref().is_none_or(|x| x.is_value());
        let y_const = p.y_scale_2d.as_ref().is_none_or(|y| y.is_value());
        let scale_pair = if x_const && y_const {
            Some(*self.scale_cache.get_or_insert_with(|| {
                (
                    p.x_scale_2d
                        .as_ref()
                        .map_or(1.0, |x| x.read_ranged(0.0, 0.0, 0.0, &mut seed, clk)),
                    p.y_scale_2d
                        .as_ref()
                        .map_or(1.0, |y| y.read_ranged(0.0, 0.0, 0.0, &mut seed, clk)),
                )
            }))
        } else {
            None
        };
        let u_const = p.u_pivot.as_ref().is_none_or(|s| s.is_value());
        let v_const = p.v_pivot.as_ref().is_none_or(|s| s.is_value());
        let frames = p.row_size * p.column_size;
        let animate = p.animation_speed > 0.0 && frames > 1;
        let mut next_frames: Vec<(usize, u32)> = Vec::new();
        for (idx, part) in self.parts.iter_mut().enumerate() {
            let age = (clock - part.birth) as f32;
            if p.resize_each_update || part.size.is_none() {
                let s = p
                    .size_2d
                    .as_ref()
                    .map_or(0.01, |s| s.read_ranged(age, 0.0, part.life, &mut seed, clk));
                let s = if s < 1e-5 {
                    0.0
                } else if s > 1000.0 {
                    1.0
                } else {
                    s
                };
                part.size = Some(s);
            }
            if let Some(pair) = scale_pair {
                if part.scale_2d.is_none() {
                    part.scale_2d = Some(pair);
                }
            } else if p.scale_each_update || part.scale_2d.is_none() {
                let pair = (
                    p.x_scale_2d
                        .as_ref()
                        .map_or(1.0, |x| x.read_ranged(age, 0.0, part.life, &mut seed, clk)),
                    p.y_scale_2d
                        .as_ref()
                        .map_or(1.0, |y| y.read_ranged(age, 0.0, part.life, &mut seed, clk)),
                );
                part.scale_2d = Some(pair);
            }
            if part.pivot.is_none() || !u_const || !v_const {
                let u = p
                    .u_pivot
                    .as_ref()
                    .map_or(0.0, |s| s.read_ranged(age, 0.0, part.life, &mut seed, clk));
                let v = p
                    .v_pivot
                    .as_ref()
                    .map_or(0.0, |s| s.read_ranged(age, 0.0, part.life, &mut seed, clk));
                part.pivot = Some((u, v));
            }
            if animate {
                part.frame_timer += dt;
                while part.frame_timer > p.animation_speed {
                    next_frames.push((idx, part.next_frame));
                    part.frame = part.next_frame;
                    part.frame_timer -= p.animation_speed;
                }
                part.frame_blend = (part.frame_timer / p.animation_speed).clamp(0.0, 1.0);
            }
        }
        self.seed = seed;
        for (idx, cur) in next_frames {
            let nf = self.next_frame_of(cur);
            if let Some(part) = self.parts.get_mut(idx) {
                part.next_frame = nf;
            }
        }
    }

    /// Writes every live particle's quad into `out`, in world metres.
    pub fn draw(
        &self,
        _dt: f32,
        clock: f64,
        frame: Frame,
        cam_pos: Vec3,
        cam_rot: Quat,
        out: &mut Ribbon,
    ) {
        out.clear();
        let p = self.particle();
        let link = self.tree.spec.link_children;
        let cam = cam_pos / FX_TO_METRES;
        let cam_right = cam_rot * Vec3::X;
        let cam_up = cam_rot * Vec3::Y;
        let scale_pair = self.scale_cache;
        for part in &self.parts {
            let age = (clock - part.birth) as f32;
            let world = if link {
                frame.pos + frame.rot * part.pos
            } else {
                part.pos
            };
            let d = (world - cam).length();
            // Size.
            let size = part.size.unwrap_or(0.0);
            let (xs, ys) = scale_pair.unwrap_or_else(|| part.scale_2d.unwrap_or((1.0, 1.0)));
            let ds = distance_scale(p, d);
            let w = size * xs * ds * frame.scale.x;
            let h = size * ys * ds * frame.scale.y;
            if w <= 0.0 && h <= 0.0 {
                continue;
            }
            // Colour.
            let mut col = p
                .diffuse_color
                .as_ref()
                .map_or([1.0; 4], |c| c.read_ranged(age, 0.0, part.life));
            if !p.fast {
                let a = alpha_falloff(p, world, frame.rot, cam);
                if a <= 0.001 {
                    continue;
                }
                col[3] *= a;
                if col[3] <= 0.001 {
                    continue;
                }
            }
            for i in 0..4 {
                col[i] *= self.tint[i];
            }
            let col = saturate_to_bytes(col);
            let (pu, pv) = part.pivot.unwrap_or((0.0, 0.0));
            // Facing.
            let (mut r, mut u) = match p.orientation {
                Orientation::Xyz => (cam_right, cam_up),
                Orientation::None => {
                    if p.lie_flat {
                        (frame.rot * Vec3::X, frame.rot * Vec3::NEG_Z)
                    } else {
                        (frame.rot * Vec3::X, frame.rot * Vec3::Y)
                    }
                }
                axis => {
                    let a = match axis {
                        Orientation::X => frame.rot * Vec3::X,
                        Orientation::Y => frame.rot * Vec3::Y,
                        _ => frame.rot * Vec3::Z,
                    };
                    let to_cam = (cam - world).normalize_or(Vec3::Z);
                    let side = a.cross(to_cam).normalize_or(cam_right);
                    (side, a)
                }
            };
            let mut angle = part.rot;
            if p.align_to_trajectory {
                let own = part.vel + Vec3::Y * part.vy;
                let v = if link { frame.rot * own } else { own };
                angle = along_motion(v.dot(cam_right), v.dot(cam_up)).unwrap_or(angle);
            }
            if angle != 0.0 {
                let (s, c) = angle.sin_cos();
                let (r0, u0) = (r, u);
                r = r0 * c + u0 * s;
                u = u0 * c - r0 * s;
            }
            let rw = r * w;
            let uh = u * h;
            let (u0, v0, u1, v1) = if p.row_size > 1 || p.column_size > 1 {
                frame_rect(part.frame, p.row_size, p.column_size)
            } else {
                part.uv_rect
            };
            let base = out.positions.len() as u32;
            let normal = if matches!(p.orientation, Orientation::None) {
                let n = if p.lie_flat { Vec3::Y } else { Vec3::Z };
                (frame.rot * n).to_array()
            } else {
                (cam - world).normalize_or(Vec3::Y).to_array()
            };
            for (cx, cy, uv) in [
                (-1.0, -1.0, [u0, v1]),
                (1.0, -1.0, [u1, v1]),
                (1.0, 1.0, [u1, v0]),
                (-1.0, 1.0, [u0, v0]),
            ] {
                let corner = world + rw * (cx - pu) + uh * (cy - pv);
                out.positions.push((corner * FX_TO_METRES).to_array());
                out.normals.push(normal);
                out.uvs.push(uv);
                out.colors.push(col);
            }
            out.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    /// The mask level under which a particle is cut away, `age` seconds after
    /// its birth. Each particle reads the file's curve with its own age, and a
    /// random value stays the same for the particle's whole life.
    fn erode_threshold(&self, part: &Particle, age: f32, clock: f64) -> f32 {
        let p = self.particle();
        let Some(reference) = &p.alpha_test_reference else {
            return 0.0;
        };
        let (age, span) = if p.alpha_ref_uses_emitter_lifespan {
            ((clock - self.start) as f32, self.emitter_life)
        } else {
            (age, part.life)
        };
        let mut seed = (part.id as u32).wrapping_mul(0x9E37_79B9) | 1;
        reference.read_ranged(age, 0.0, span, &mut seed, clock as f32)
    }

    /// Appends compact per-particle GPU instance texels (5 `vec4<f32>` per
    /// particle) into `out` for GPU-instanced billboard rendering.
    pub fn draw_instances(
        &self,
        clock: f64,
        frame: Frame,
        cam_pos: Vec3,
        cam_rot: Quat,
        out: &mut Vec<[f32; 4]>,
    ) {
        let p = self.particle();
        let link = self.tree.spec.link_children;
        let cam = cam_pos / FX_TO_METRES;
        let cam_right = cam_rot * Vec3::X;
        let cam_up = cam_rot * Vec3::Y;
        let scale_pair = self.scale_cache;
        for part in &self.parts {
            let age = (clock - part.birth) as f32;
            let world = if link {
                frame.pos + frame.rot * part.pos
            } else {
                part.pos
            };
            let d = (world - cam).length();
            let size = part.size.unwrap_or(0.0);
            let (xs, ys) = scale_pair.unwrap_or_else(|| part.scale_2d.unwrap_or((1.0, 1.0)));
            let ds = distance_scale(p, d);
            let w = size * xs * ds * frame.scale.x;
            let h = size * ys * ds * frame.scale.y;
            if w <= 0.0 && h <= 0.0 {
                continue;
            }
            let mut col = p
                .diffuse_color
                .as_ref()
                .map_or([1.0; 4], |c| c.read_ranged(age, 0.0, part.life));
            if !p.fast {
                let a = alpha_falloff(p, world, frame.rot, cam);
                if a <= 0.001 {
                    continue;
                }
                col[3] *= a;
                if col[3] <= 0.001 {
                    continue;
                }
            }
            for i in 0..4 {
                col[i] *= self.tint[i];
            }
            let (pu, pv) = part.pivot.unwrap_or((0.0, 0.0));
            let (mut r, mut u) = match p.orientation {
                Orientation::Xyz => (cam_right, cam_up),
                Orientation::None => {
                    if p.lie_flat {
                        (frame.rot * Vec3::X, frame.rot * Vec3::NEG_Z)
                    } else {
                        (frame.rot * Vec3::X, frame.rot * Vec3::Y)
                    }
                }
                axis => {
                    let a = match axis {
                        Orientation::X => frame.rot * Vec3::X,
                        Orientation::Y => frame.rot * Vec3::Y,
                        _ => frame.rot * Vec3::Z,
                    };
                    let to_cam = (cam - world).normalize_or(Vec3::Z);
                    let side = a.cross(to_cam).normalize_or(cam_right);
                    (side, a)
                }
            };
            let mut angle = part.rot;
            if p.align_to_trajectory {
                let own = part.vel + Vec3::Y * part.vy;
                let v = if link { frame.rot * own } else { own };
                angle = along_motion(v.dot(cam_right), v.dot(cam_up)).unwrap_or(angle);
            }
            if angle != 0.0 {
                let (s, c) = angle.sin_cos();
                let (r0, u0) = (r, u);
                r = r0 * c + u0 * s;
                u = u0 * c - r0 * s;
            }
            let rw_m = r * (w * FX_TO_METRES);
            let uh_m = u * (h * FX_TO_METRES);
            let world_m = world * FX_TO_METRES;
            let (u0, v0, u1, v1) = if p.row_size > 1 || p.column_size > 1 {
                frame_rect(part.frame, p.row_size, p.column_size)
            } else {
                part.uv_rect
            };
            out.push([world_m.x, world_m.y, world_m.z, pu]);
            out.push([rw_m.x, rw_m.y, rw_m.z, pv]);
            let erode = self.erode_threshold(part, age, clock);
            out.push([uh_m.x, uh_m.y, uh_m.z, erode]);
            out.push([u0, v0, u1, v1]);
            out.push(saturate_to_bytes(col));
        }
    }
}

/// Builds a bounding sphere in world metres around all live particles (including
/// their rendered quad size) and any trail ribbon vertices.
fn culling_bounds(
    sim: &EmitterSim,
    frame: Frame,
    cam_pos: Vec3,
    trail_positions: Option<&[[f32; 3]]>,
) -> Option<bevy::camera::primitives::Sphere> {
    let mut min_m = Vec3::splat(f32::INFINITY);
    let mut max_m = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    let link = sim.emitter().link_children;
    let p = sim.particle();
    let cam_fx = cam_pos / FX_TO_METRES;
    let is_billboard = sim.kind == ParticleKind::Billboard;
    for part in &sim.parts {
        let world_fx = if link {
            frame.pos + frame.rot * part.pos
        } else {
            part.pos
        };
        let world_m = world_fx * FX_TO_METRES;
        let r_m = if is_billboard {
            let d_fx = (world_fx - cam_fx).length();
            let ds = distance_scale(p, d_fx);
            let size = part.size.unwrap_or(0.0);
            let (xs, ys) = sim
                .scale_cache
                .unwrap_or_else(|| part.scale_2d.unwrap_or((1.0, 1.0)));
            let (pu, pv) = part.pivot.unwrap_or((0.0, 0.0));
            let hx = size * xs.abs() * ds * frame.scale.x.abs() * (1.0 + pu.abs());
            let hy = size * ys.abs() * ds * frame.scale.y.abs() * (1.0 + pv.abs());
            hx.hypot(hy) * FX_TO_METRES
        } else {
            FX_TO_METRES
        };
        let ext = Vec3::splat(r_m);
        min_m = min_m.min(world_m - ext);
        max_m = max_m.max(world_m + ext);
        any = true;
    }
    if let Some(pts) = trail_positions {
        for &pt in pts {
            let pt_m = Vec3::from_array(pt);
            min_m = min_m.min(pt_m);
            max_m = max_m.max(pt_m);
            any = true;
        }
    }
    if !any {
        return None;
    }
    let center = (min_m + max_m) * 0.5;
    let radius = (max_m - center).length().max(0.01);
    Some(bevy::camera::primitives::Sphere {
        center: center.into(),
        radius,
    })
}

/// Hashable key for deduplicating static `SoftParticleMaterial` instances and
/// batching billboard emitters that share identical material and blend state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct BillboardBatchKey {
    texture: bevy::asset::AssetId<Image>,
    mask_texture: Option<bevy::asset::AssetId<Image>>,
    source_blend: u32,
    dest_blend: u32,
    blend_mode: u32,
    back_face: bool,
    draw_order: i32,
    soft_depth_bits: u32,
    sharpness_bits: u32,
    blur_factor_bits: u32,
    normal_curvature_bits: u32,
    lit_intensity_bits: u32,
    has_mask: u32,
    tex2_atlassed: u32,
    mask_uv_scale_bits: [u32; 2],
    hue_bits: [[u32; 4]; 4],
    use_hue_ramp: u32,
    bloom_gain_bits: u32,
    /// The room ramp a lit look samples. `None` for an unlit one.
    room_ramp: Option<bevy::asset::AssetId<Image>>,
    /// The emitter has the slow Z flag. Its place in the draw order comes from
    /// its whole effect, and its particles are not sorted.
    slow_z: bool,
}

impl BillboardBatchKey {
    /// Key for deduplicating and batching `FxBeam` lightning materials.
    pub(super) fn for_lightning(
        texture: bevy::asset::AssetId<Image>,
        source_blend: u32,
        dest_blend: u32,
        blend_mode: u32,
        hue: [Vec4; 4],
        use_hue_ramp: bool,
        bloom_gain: f32,
    ) -> Self {
        Self {
            texture,
            mask_texture: None,
            source_blend,
            dest_blend,
            blend_mode,
            back_face: true,
            draw_order: 0,
            soft_depth_bits: 0.0f32.to_bits(),
            sharpness_bits: 1.0f32.to_bits(),
            blur_factor_bits: 0.0f32.to_bits(),
            normal_curvature_bits: 0.0f32.to_bits(),
            lit_intensity_bits: 0.0f32.to_bits(),
            has_mask: 0,
            tex2_atlassed: 0,
            mask_uv_scale_bits: [1.0f32.to_bits(), 1.0f32.to_bits()],
            hue_bits: hue.map(|v| v.to_array().map(f32::to_bits)),
            use_hue_ramp: u32::from(use_hue_ramp),
            bloom_gain_bits: bloom_gain.to_bits(),
            room_ramp: None,
            slow_z: false,
        }
    }
}

/// A pooled batch's place in its pool. Additive emitters that share a look
/// share one batch, because the order they are added in does not change the
/// picture. Opaque ones share too, because the depth buffer orders them. Every
/// other blend depends on the order, and a batch has only one sort distance, so
/// each of those emitters keeps a batch of its own. So does an emitter with the
/// slow Z flag, because its place depends on its effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct BatchSlotKey {
    look: BillboardBatchKey,
    emitter: Option<Entity>,
}

impl BillboardBatchKey {
    fn is_opaque(&self) -> bool {
        (self.source_blend, self.dest_blend) == (2, 1)
    }

    pub(super) fn slot_for(self, emitter: Entity) -> BatchSlotKey {
        let own = self.slow_z || (self.blend_mode == 0 && !self.is_opaque());
        BatchSlotKey {
            look: self,
            emitter: own.then_some(emitter),
        }
    }

    /// A place for this emitter only.
    pub(super) fn slot_of_its_own(self, emitter: Entity) -> BatchSlotKey {
        BatchSlotKey {
            look: self,
            emitter: Some(emitter),
        }
    }
}

impl BatchSlotKey {
    /// Whether the batch belonged to one emitter and that emitter is gone.
    pub(super) fn is_orphaned(&self, entities: &bevy::ecs::entity::Entities) -> bool {
        self.emitter.is_some_and(|e| !entities.contains(e))
    }
}

/// Rounds a particle's colour to the 8-bit steps the client draws with. Values
/// outside the range from 0 to 1 are cut off.
fn saturate_to_bytes(col: [f32; 4]) -> [f32; 4] {
    col.map(|c| {
        if c >= 1.0 {
            1.0
        } else if c <= 0.0 {
            0.0
        } else {
            ((c * 255.0 + 0.5) as u32) as f32 / 255.0
        }
    })
}

const INSTANCE_TEX_WIDTH: u32 = 5;

/// Whether the picture changes with the order these particles are drawn in.
/// Added and multiplied colours come out the same in any order, and opaque
/// particles are ordered by the depth buffer.
fn order_matters(source_blend: u32, dest_blend: u32) -> bool {
    !matches!(
        (source_blend, dest_blend),
        (2, 1) | (2, 2) | (5, 2) | (9, 1) | (9, 3) | (1, 3)
    )
}

/// Orders one emitter's particles from the farthest to the nearest, by the
/// distance from the camera to the particle's own place.
fn sort_back_to_front(texels: &mut [[f32; 4]], cam_pos: Vec3) {
    let (quads, _) = texels.as_chunks_mut::<{ INSTANCE_TEX_WIDTH as usize }>();
    let distance = |quad: &[[f32; 4]; INSTANCE_TEX_WIDTH as usize]| {
        Vec3::new(quad[0][0], quad[0][1], quad[0][2]).distance_squared(cam_pos)
    };
    quads.sort_unstable_by(|a, b| distance(b).total_cmp(&distance(a)));
}

/// The lowest and highest corner of the box around every quad in `texels`, in
/// world metres. `None` when there are no quads.
fn instance_bounds(texels: &[[f32; 4]]) -> Option<(Vec3, Vec3)> {
    let mut min = Vec3::INFINITY;
    let mut max = Vec3::NEG_INFINITY;
    for quad in texels.chunks_exact(INSTANCE_TEX_WIDTH as usize) {
        let xyz = |i: usize| Vec3::new(quad[i][0], quad[i][1], quad[i][2]);
        let (right, up) = (xyz(1), xyz(2));
        let middle = xyz(0) - right * quad[0][3] - up * quad[1][3];
        let half = right.abs() + up.abs();
        min = min.min(middle - half);
        max = max.max(middle + half);
    }
    (min.is_finite() && max.is_finite()).then_some((min, max))
}

/// The middle of the box around every quad in `texels`, in world metres.
/// `None` when there are no quads.
fn instance_centre(texels: &[[f32; 4]]) -> Option<Vec3> {
    instance_bounds(texels).map(|(min, max)| (min + max) * 0.5)
}

/// How much closer to the camera one step of draw order moves a sort point,
/// in metres. The renderer sorts by one number, so the draw order has to be
/// part of that number.
const DRAW_ORDER_STEP: f32 = 0.05;

fn draw_order_bias(draw_order: i32) -> f32 {
    -(draw_order.clamp(-10, 10) as f32) * DRAW_ORDER_STEP
}

/// One emitter with the slow Z flag that draws this frame.
struct SlowDraw {
    entity: Entity,
    /// The live effect the emitter belongs to.
    group: Entity,
    draw_order: i32,
    /// From the camera to the emitter, squared.
    emitter_distance: f32,
    min: Vec3,
    max: Vec3,
    /// From the camera to the middle of the box around the whole group.
    group_distance: f32,
    group_depth: f32,
    /// Where the entity stands, so that the renderer draws it in its turn.
    place: Vec3,
}

/// Puts the slow Z emitters in the order they draw in and gives each a place
/// that makes the renderer keep that order. They draw after every other
/// particle. The farthest group draws first, then the highest draw order, then
/// the farthest emitter. The renderer sorts by the depth of the entity's place
/// along the view, so each place is the middle of the quads moved along the
/// view until the depths rise from one draw to the next.
///
/// `back` points from the scene to the camera along the view. `nearest` is the
/// sort depth of the nearest other particle draw, measured along `back`.
fn order_slow_draws(draws: &mut [SlowDraw], cam_pos: Vec3, back: Vec3, nearest: f32) {
    const STEP: f32 = 0.01;
    draws.sort_unstable_by_key(|d| d.group);
    for group in draws.chunk_by_mut(|a, b| a.group == b.group) {
        let min = group.iter().fold(Vec3::INFINITY, |m, d| m.min(d.min));
        let max = group.iter().fold(Vec3::NEG_INFINITY, |m, d| m.max(d.max));
        let from_cam = (min + max) * 0.5 - cam_pos;
        for d in group {
            d.group_distance = from_cam.length_squared();
            d.group_depth = from_cam.dot(back);
        }
    }
    draws.sort_unstable_by(|a, b| {
        b.group_distance
            .total_cmp(&a.group_distance)
            .then(b.draw_order.cmp(&a.draw_order))
            .then(b.emitter_distance.total_cmp(&a.emitter_distance))
            .then(a.entity.cmp(&b.entity))
    });
    let mut floor = nearest + STEP;
    for d in draws {
        let depth = d.group_depth.max(floor);
        let middle = (d.min + d.max) * 0.5;
        d.place = middle + back * (depth - (middle - cam_pos).dot(back));
        floor = depth + STEP;
    }
}

/// The entities that draw instanced billboards.
type BillboardDrawer = (
    Or<(With<FxParticleSystem>, With<FxParticleTrail>)>,
    Without<Camera3d>,
);

/// Moves an entity that draws instanced billboards to its sort point, which is
/// the middle of its quads unless it has the slow Z flag. Transparent draws are
/// sorted by the middle of the mesh in the world. The quads come from the
/// instance texture and the mesh itself is a single point, so the entity's
/// place is the only thing the sort can use. The shader takes the quads'
/// positions from the texture and ignores the entity's place.
fn place_for_sorting(
    commands: &mut Commands,
    places: &mut Query<(&mut Transform, &mut GlobalTransform), BillboardDrawer>,
    entity: Entity,
    at: Vec3,
) {
    let place = Transform::from_translation(at);
    // Transforms have already been propagated this frame, so both are written.
    if let Ok((mut local, mut global)) = places.get_mut(entity) {
        *local = place;
        *global = GlobalTransform::from(place);
    } else {
        commands
            .entity(entity)
            .try_insert((place, GlobalTransform::from(place)));
    }
}

fn static_billboard_mesh(quad_capacity: usize) -> Mesh {
    let verts = quad_capacity * 4;
    let mut indices = Vec::with_capacity(quad_capacity * 6);
    for q in 0..quad_capacity {
        let base = (q * 4) as u32;
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; verts]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; verts]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; verts]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; verts]);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    mesh
}

fn new_instance_image(quad_capacity: usize) -> Image {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let texels = vec![0u8; quad_capacity * INSTANCE_TEX_WIDTH as usize * 16];
    Image::new(
        Extent3d {
            width: INSTANCE_TEX_WIDTH,
            height: quad_capacity as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        texels,
        TextureFormat::Rgba32Float,
        bevy::asset::RenderAssetUsages::default(),
    )
}

fn write_instance_image(img: &mut Image, tex_cap: &mut usize, texels: &[[f32; 4]]) {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let inst_count = texels.len() / INSTANCE_TEX_WIDTH as usize;
    let needed = inst_count.max(64).next_power_of_two();
    if needed > *tex_cap {
        *tex_cap = needed;
        let byte_len = needed * INSTANCE_TEX_WIDTH as usize * 16;
        *img = Image::new(
            Extent3d {
                width: INSTANCE_TEX_WIDTH,
                height: needed as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0u8; byte_len],
            TextureFormat::Rgba32Float,
            bevy::asset::RenderAssetUsages::default(),
        );
    }
    let data = img
        .data
        .get_or_insert_with(|| vec![0u8; *tex_cap * INSTANCE_TEX_WIDTH as usize * 16]);
    let src_bytes = texels.len() * 16;
    if data.len() < src_bytes {
        data.resize(src_bytes, 0);
    }
    for (i, t) in texels.iter().enumerate() {
        let off = i * 16;
        for (c, &f) in t.iter().enumerate() {
            data[off + c * 4..off + c * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
    }
}

struct BillboardBatchEntry {
    entity: Entity,
    mesh: Handle<Mesh>,
    mesh_cap: usize,
    material: Handle<super::SoftParticleMaterial>,
    instance_tex: Handle<Image>,
    tex_cap: usize,
    instances: Vec<[f32; 4]>,
    /// The effect and the place of the slow Z emitter this batch belongs to.
    slow_from: Option<(Entity, Vec3)>,
    was_visible: bool,
    idle_frames: u32,
}

/// Pooled GPU-instanced billboard batches. Emitters with the same
/// [`BatchSlotKey`] are drawn in a single draw call.
#[derive(Resource, Default)]
pub struct FxBillboardBatchPool {
    batches: std::collections::HashMap<BatchSlotKey, BillboardBatchEntry>,
    static_meshes: std::collections::HashMap<usize, Handle<Mesh>>,
}

impl FxBillboardBatchPool {
    /// Every batch that drew in the last step: its entity, its material and
    /// its instance texels, five for each particle in the order they draw.
    pub fn drawn(
        &self,
    ) -> impl Iterator<Item = (Entity, &Handle<super::SoftParticleMaterial>, &[[f32; 4]])> {
        self.batches
            .values()
            .filter(|b| !b.instances.is_empty())
            .map(|b| (b.entity, &b.material, b.instances.as_slice()))
    }

    fn static_mesh(&mut self, cap: usize, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        self.static_meshes
            .entry(cap)
            .or_insert_with(|| meshes.add(static_billboard_mesh(cap)))
            .clone()
    }

    fn entry_or_spawn(
        &mut self,
        key: BatchSlotKey,
        template_mat: &Handle<super::SoftParticleMaterial>,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        soft_materials: &mut Assets<super::SoftParticleMaterial>,
        images: &mut Assets<Image>,
        entities: &bevy::ecs::entity::Entities,
    ) -> &mut BillboardBatchEntry {
        if self
            .batches
            .get(&key)
            .is_some_and(|entry| !entities.contains(entry.entity))
        {
            self.batches.remove(&key);
        }
        if !self.batches.contains_key(&key) {
            let cap = 64usize;
            let mesh = self.static_mesh(cap, meshes);
            let instance_tex = images.add(new_instance_image(cap));
            let batch_mat = if let Some(tpl) = soft_materials.get(template_mat) {
                let mut cloned = tpl.clone();
                cloned.extension.instance_data = Some(instance_tex.clone());
                cloned.extension.instance_count = 0;
                soft_materials.add(cloned)
            } else {
                template_mat.clone()
            };
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(batch_mat.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    bevy::light::NotShadowCaster,
                    bevy::camera::visibility::NoFrustumCulling,
                    super::FxNode,
                    FxParticleTrail,
                ))
                .id();
            self.batches.insert(
                key,
                BillboardBatchEntry {
                    entity,
                    mesh,
                    mesh_cap: cap,
                    material: batch_mat,
                    instance_tex,
                    tex_cap: cap,
                    instances: Vec::new(),
                    slow_from: None,
                    was_visible: false,
                    idle_frames: 0,
                },
            );
        }
        self.batches.get_mut(&key).unwrap()
    }

    #[cfg(test)]
    pub(crate) fn batch_count(&self) -> usize {
        self.batches.len()
    }
}

struct TrailBatchEntry {
    entity: Entity,
    mesh: Handle<Mesh>,
    ribbon: Ribbon,
    was_visible: bool,
    idle_frames: u32,
}

/// Pooled `TriangleStrip` batches merging compatible trail emitters with
/// degenerate joins.
#[derive(Default)]
struct FxTrailBatchPool {
    batches: std::collections::HashMap<BatchSlotKey, TrailBatchEntry>,
}

impl FxTrailBatchPool {
    fn begin_frame(&mut self, commands: &mut Commands, entities: &bevy::ecs::entity::Entities) {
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

    fn entry_or_spawn(
        &mut self,
        key: BatchSlotKey,
        material: &Handle<super::SoftParticleMaterial>,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        entities: &bevy::ecs::entity::Entities,
    ) -> &mut TrailBatchEntry {
        if self
            .batches
            .get(&key)
            .is_some_and(|entry| !entities.contains(entry.entity))
        {
            self.batches.remove(&key);
        }
        self.batches.entry(key).or_insert_with(|| {
            let mesh = meshes.add(super::lightning::empty_strip_mesh());
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    bevy::light::NotShadowCaster,
                    bevy::camera::visibility::NoFrustumCulling,
                    super::FxNode,
                    FxParticleTrail,
                ))
                .id();
            TrailBatchEntry {
                entity,
                mesh,
                ribbon: Ribbon::default(),
                was_visible: false,
                idle_frames: 0,
            }
        })
    }
}

/// Prebuilt template for `EmitAtDeathSpec` or `DoChildEmitter` sub-emitters.
#[derive(Clone)]
pub(super) struct DeathBurstTemplate {
    tree: Arc<ParticleTree>,
    kind: ParticleKind,
    billboard_material: Option<Handle<super::SoftParticleMaterial>>,
    batch_key: Option<BillboardBatchKey>,
    trail_material: Option<Handle<super::SoftParticleMaterial>>,
    trail_batch_key: Option<BillboardBatchKey>,
    model: Option<ModelParts>,
    effect: Option<EffectParts>,
    life_mod: f32,
    tint: [f32; 4],
    trail_decay_mod: f32,
    facing: bool,
}

#[derive(Clone)]
struct ModelMeshSlot {
    mesh: Handle<Mesh>,
    template: Handle<StandardMaterial>,
    /// Whether the material multiplies the vertex colour in linear light, as
    /// `StandardMaterial` does. The animated effect shader multiplies it in
    /// sRGB and converts afterwards, so it takes the authored tint as it is.
    linear_tint: bool,
    batch_entity: Option<Entity>,
    batch_mesh: Option<Handle<Mesh>>,
    was_visible: bool,
    active_count: usize,
}

/// What a model particle system draws with: one slot per model mesh.
#[derive(Clone)]
struct ModelParts {
    slots: Vec<ModelMeshSlot>,
}

/// What a nested-effect particle system starts.
#[derive(Clone)]
struct EffectParts {
    fx: Arc<swtor_combat_data::fx::ResolvedFx>,
    caster: play::EntityId,
    target: Option<play::EntityId>,
    ability: play::AbilityId,
}

/// Removes the meshes a particle system drew into when the system goes. An
/// effect that is stopped at once removes its systems without letting them
/// finish, and those meshes would otherwise stay in the air for good.
fn remove_drawn_meshes(
    mut world: bevy::ecs::world::DeferredWorld,
    ctx: bevy::ecs::lifecycle::HookContext,
) {
    let Some(sys) = world.get::<FxParticleSystem>(ctx.entity) else {
        return;
    };
    let drawn: Vec<Entity> = sys
        .model
        .iter()
        .flat_map(|m| m.slots.iter().filter_map(|s| s.batch_entity))
        .chain(sys.trail.as_ref().map(|t| t.entity))
        .collect();
    for e in drawn {
        world.commands().entity(e).try_despawn();
    }
}

/// An emitter node's particle system.
#[derive(Component)]
#[component(on_remove = remove_drawn_meshes)]
pub struct FxParticleSystem {
    sim: EmitterSim,
    /// The emitter's scene node.
    node: Entity,
    /// The billboard mesh, rebuilt every frame when unbatched.
    mesh: Handle<Mesh>,
    vert_count: usize,
    model: Option<ModelParts>,
    effect: Option<EffectParts>,
    billboard_material: Option<Handle<super::SoftParticleMaterial>>,
    batch_key: Option<BillboardBatchKey>,
    instance_tex: Option<Handle<Image>>,
    instance_tex_cap: usize,
    mesh_cap: usize,
    chase_target: Option<Entity>,
    one_shot: bool,
    despawn_node_on_finish: bool,
    parent_system: Option<Entity>,
    emit_at_death: Option<Box<DeathBurstTemplate>>,
    child_emitter: Option<Box<DeathBurstTemplate>>,
    child_emitters_live: std::collections::HashMap<u64, (Entity, Entity)>,
    /// The instances of live nested effects, by particle number.
    live: std::collections::HashMap<u64, (Entity, Vec<(usize, Handle<StandardMaterial>)>)>,
    /// The particles' trails, drawn as one mesh on their own entity when unbatched.
    trail: Option<TrailDraw>,
    trail_material: Option<Handle<super::SoftParticleMaterial>>,
    trail_batch_key: Option<BillboardBatchKey>,
    /// A stopped emitter makes no new particles. It is removed once its
    /// particles are gone.
    pub(super) stopped: bool,
    /// The live effect this emitter belongs to. Emitters with the slow Z flag
    /// are ordered by the box around their whole effect.
    sort_group: Option<Entity>,
    /// The shared material a weapon's emitter has its own copy of. The planes
    /// of one blade that look the same share it.
    pub(super) look: Option<Handle<super::SoftParticleMaterial>>,
    /// The weapon's anchor, for a particle of a weapon's own effect.
    pub(super) weapon: Option<Entity>,
    /// Who swings, for the trail the game draws behind a swung lightsaber. It
    /// is not drawn while that body's blades have smears.
    swung_by: Option<play::EntityId>,
    /// The flying object this emitter's effect hangs from, when it is the bolt
    /// of a gun. Its +X points along the flight.
    bolt: Option<Entity>,
    /// How many of a bolt's flat quads the last step turned to the camera.
    round_quads: usize,
    pub(super) draw_order: i32,
    /// The upright quad a weapon's emitter drew last, when it drew just one.
    pub(super) quad: Option<BladeQuad>,
    /// Last visibility state pushed to the entity, so `Visibility` is only
    /// inserted on transitions.
    was_visible: bool,
    /// The sky this emitter belongs to, looked up in its first step.
    sky: SkyLink,
}

impl FxParticleSystem {
    /// The effect and the particle system this one was started by.
    pub(super) fn started_by(&self) -> [Option<Entity>; 2] {
        [self.sort_group, self.parent_system]
    }

    pub(super) fn trail_entity(&self) -> Option<Entity> {
        self.trail.as_ref().map(|t| t.entity)
    }

    /// Gives an emitter that shares its meshes with others some of its own. One
    /// that is drawn apart from the world must not be in a mesh with one that
    /// is not.
    fn leave_batches(
        &mut self,
        entity: Entity,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: Option<&mut Assets<super::SoftParticleMaterial>>,
    ) {
        if self.batch_key.is_some()
            && let Some(materials) = materials
            && let Some(own) = self
                .billboard_material
                .as_ref()
                .and_then(|shared| materials.get(shared).cloned())
        {
            let own = materials.add(own);
            commands
                .entity(entity)
                .try_insert(MeshMaterial3d(own.clone()));
            self.billboard_material = Some(own);
            self.batch_key = None;
        }
        if self.trail_batch_key.is_some()
            && let Some(material) = &self.trail_material
        {
            self.trail = Some(spawn_trail(commands, meshes, material));
            self.trail_batch_key = None;
        }
    }
}

/// Whether an emitter is part of a sky scene.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SkyLink {
    Unknown,
    None,
    /// The marker the sky's effect hangs from.
    Root(Entity),
}

/// The marker of the sky scene that `node` hangs from, if it hangs from one.
fn sky_link(node: Entity, parents: &Query<&ChildOf>, skies: &SkyRoots) -> SkyLink {
    let mut at = node;
    loop {
        if skies.contains(at) {
            return SkyLink::Root(at);
        }
        match parents.get(at) {
            Ok(parent) => at = parent.parent(),
            Err(_) => return SkyLink::None,
        }
    }
}

type SkyRoots<'w, 's> = Query<
    'w,
    's,
    (
        &'static viewer::skydome::SkysceneFxRoot,
        &'static InheritedVisibility,
    ),
>;

impl Frame {
    /// This frame as the sky's own camera sees it: relative to the camera, at
    /// the size the sky was authored in. `cam` is in effect units.
    fn in_sky(self, cam: Vec3, sky_scale: f32) -> Self {
        Self {
            pos: (self.pos - cam) / sky_scale,
            rot: self.rot,
            scale: self.scale / sky_scale,
        }
    }
}

/// The angle that lays the up direction of a quad along its motion, which goes
/// `right` and `up` on the screen. `None` when it does not move there. A spark's
/// `YScale2D` is its length along the way it flies.
fn along_motion(right: f32, up: f32) -> Option<f32> {
    (right != 0.0 || up != 0.0).then(|| (-right).atan2(up))
}

/// Moves drawn particles from the sky's own size to the size it is drawn at,
/// around the camera at `cam` metres.
fn instances_from_sky(texels: &mut [[f32; 4]], cam: Vec3, sky_scale: f32) {
    for quad in texels.chunks_exact_mut(INSTANCE_TEX_WIDTH as usize) {
        for k in 0..3 {
            quad[0][k] = cam[k] + quad[0][k] * sky_scale;
            quad[1][k] *= sky_scale;
            quad[2][k] *= sky_scale;
        }
    }
}

/// Turns the flat quads of a blaster bolt that lie along its flight `way`
/// toward the camera, so that they do not show as crossed or spinning planes.
/// Quads that are not longer than wide, or lie across the flight, stay. Answers
/// how many it turned.
fn round_bolt_quads(texels: &mut [[f32; 4]], way: Vec3, eye: Vec3) -> usize {
    let xyz = |t: &[f32; 4]| Vec3::new(t[0], t[1], t[2]);
    let mut turned = 0;
    for quad in texels.chunks_exact_mut(INSTANCE_TEX_WIDTH as usize) {
        let (at, right, up) = (xyz(&quad[0]), xyz(&quad[1]), xyz(&quad[2]));
        let upright = up.length_squared() >= right.length_squared();
        let (long, wide) = if upright {
            (up, right.length())
        } else {
            (right, up.length())
        };
        if !(long.length() > wide * 1.5 && long.normalize_or_zero().dot(way).abs() > 0.9) {
            continue;
        }
        let (long, side) = crate::blaster::face(at, long, wide, eye);
        // Either way round, the front of the quad faces the camera.
        let (right, up) = if upright { (side, long) } else { (long, -side) };
        quad[1][..3].copy_from_slice(&right.to_array());
        quad[2][..3].copy_from_slice(&up.to_array());
        turned += 1;
    }
    turned
}

/// [`instances_from_sky`] for model particles.
fn models_from_sky(draws: &mut [ModelDraw], cam: Vec3, sky_scale: f32) {
    for draw in draws {
        draw.transform.translation = cam + draw.transform.translation * sky_scale;
        draw.transform.scale *= sky_scale;
    }
}

impl FxParticleSystem {
    /// The particles alive now.
    pub fn particle_count(&self) -> usize {
        self.sim.parts.len()
    }

    /// The trails drawn now, fading ones included.
    pub fn trail_count(&self) -> usize {
        self.sim.trails.len()
    }

    /// The blade plane a weapon's emitter drew last, and its draw order.
    pub fn blade_quad(&self) -> Option<(BladeQuad, i32)> {
        self.quad.map(|q| (q, self.draw_order))
    }

    /// How many flat quads of a blaster bolt it drew toward the camera last.
    pub fn round_quads(&self) -> usize {
        self.round_quads
    }

    /// The look of its billboards, which emitters that look the same share.
    pub(super) fn material(&self) -> Option<&Handle<super::SoftParticleMaterial>> {
        self.look.as_ref().or(self.billboard_material.as_ref())
    }

    /// Whether the simulation wants its billboards on screen.
    pub(super) fn shown(&self) -> bool {
        self.was_visible
    }
}

/// One upright quad of a weapon's effect: a flat plane of a lightsaber's blade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BladeQuad {
    /// The middles of its lower and its upper edge, in the world.
    pub base: Vec3,
    pub tip: Vec3,
    /// From its middle line to its side.
    pub side: Vec3,
    /// The same ends seen from the weapon's anchor.
    pub local_base: Vec3,
    pub local_tip: Vec3,
    /// The texture at the lower left and the upper right corner.
    pub uv: [f32; 4],
    pub colour: [f32; 4],
}

impl BladeQuad {
    /// Reads the quad from the instances drawn. Anything that is not a single
    /// quad at least twice as long as it is wide is no blade.
    fn read(drawn: &[[f32; 4]], anchor: Option<&GlobalTransform>) -> Option<Self> {
        let [at, right, up, uv, colour] = drawn else {
            return None;
        };
        let xyz = |t: &[f32; 4]| Vec3::new(t[0], t[1], t[2]);
        // The pivot moves the quad off its particle.
        let middle = xyz(at) - xyz(right) * at[3] - xyz(up) * right[3];
        let (base, tip, side) = (middle - xyz(up), middle + xyz(up), xyz(right));
        let long = base.distance(tip);
        if !(long > 0.05 && long > side.length() * 4.0 && side.length() > 1e-4) {
            return None;
        }
        let to_local = anchor?.affine().inverse();
        Some(Self {
            base,
            tip,
            side,
            local_base: to_local.transform_point3(base),
            local_tip: to_local.transform_point3(tip),
            uv: [uv[0], uv[3], uv[2], uv[1]],
            colour: *colour,
        })
    }
}

/// The entity and mesh that draw a system's trails.
struct TrailDraw {
    entity: Entity,
    mesh: Handle<Mesh>,
    vert_count: usize,
    was_visible: bool,
}

/// Marks a nested effect started by a particle system. When the system is
/// gone, the effect is stopped.
#[derive(Component)]
pub struct FxParticleEffect {
    pub(super) system: Entity,
    stop_sent: bool,
}

/// The kind of particle this emitter makes, when the particle simulation
/// handles it.
pub(super) fn simulated_kind(tree: &ParticleTree) -> Option<ParticleKind> {
    ParticleKind::of(tree)
}

/// The blend mode the client gives a model particle for its source and
/// destination blend pair.
fn model_alpha_mode(src: u32, dst: u32) -> AlphaMode {
    match (src, dst) {
        // ONE and ZERO.
        (2, 1) => AlphaMode::Opaque,
        // ONE and ONE, or SRCALPHA and ONE.
        (2, 2) | (5, 2) => AlphaMode::Add,
        // SRCALPHA and INVSRCALPHA.
        (5, 6) => AlphaMode::Blend,
        _ => AlphaMode::Opaque,
    }
}

/// Builds material/model/effect templates for `tree` and optionally spawns a live `FxParticleSystem`.
#[allow(clippy::too_many_arguments)]
fn build_tree_template(
    inst: &super::FxInstance,
    e: &swtor_combat_data::fx::ResolvedEmitter,
    tree: &Arc<ParticleTree>,
    weapon_color: Option<&str>,
    life_mod: f32,
    install: Option<&viewer::state::SharedInstall>,
    cache: &mut super::FxTextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    soft_materials: &mut Assets<super::SoftParticleMaterial>,
    images: &mut Assets<Image>,
) -> Option<DeathBurstTemplate> {
    let kind = simulated_kind(tree)?;
    let child = tree.child.as_ref()?;
    let p = &child.spec;
    let mut model = None;
    let mut effect = None;
    let mut billboard_material = None;
    let mut batch_key = None;
    match kind {
        ParticleKind::Billboard => {
            let texture_path =
                by_weapon_color(&e.weapon_color_textures, weapon_color).or_else(|| {
                    p.texture.as_deref().and_then(|t| {
                        fmt_swtor::fxspec::normalize_fx_path(t, "/resources/art/fx/texture")
                    })
                });
            let texture =
                cache.texture_addressed(texture_path.as_deref(), false, install, images)?;
            let (mat, key) = billboard_material_for(
                p,
                None,
                e.emitter_use_hue,
                e.hue_ramp.as_ref(),
                e.particle_hues,
                e.draw_order,
                // A weapon's layers are sorted by their draw order, so that the
                // smear finds its place between a blade's glow and its core.
                e.slow_z_sort && inst.target_entity.is_none(),
                texture,
                install,
                cache,
                images,
                soft_materials,
            );
            billboard_material = Some(mat);
            batch_key = key;
        }
        ParticleKind::Model => {
            let path = p
                .granny_file
                .as_deref()
                .and_then(|g| fmt_swtor::fxspec::normalize_fx_path(g, "/resources"))?;
            let list = cache.model_meshes(&path, install, meshes)?;
            let alpha_mode = model_alpha_mode(p.source_blend, p.dest_blend);
            let opaque = alpha_mode == AlphaMode::Opaque;
            let effective_alpha_mode = if opaque
                && (e.tint[3] < 0.999
                    || p.diffuse_color.is_some()
                    || p.alpha_falloff > 0.0
                    || p.far_alpha_falloff > 0.0)
            {
                AlphaMode::Blend
            } else {
                alpha_mode
            };
            let mut slots = Vec::new();
            for (slot, handle) in list {
                let info = e
                    .particle_model_materials
                    .iter()
                    .find(|m| m.material_name.trim().eq_ignore_ascii_case(&slot))
                    .or_else(|| e.particle_model_materials.first());
                let tex = cache.texture_masked(
                    info.and_then(|m| m.diffuse_texture.as_deref()),
                    info.and_then(|m| m.mask_texture.as_deref()),
                    install,
                    images,
                );
                let mut mat_s = StandardMaterial {
                    base_color: Color::WHITE,
                    base_color_texture: tex,
                    unlit: !opaque,
                    alpha_mode: effective_alpha_mode,
                    cull_mode: if opaque {
                        Some(bevy::render::render_resource::Face::Back)
                    } else {
                        None
                    },
                    ..default()
                };
                viewer::materials::sync_double_sided_cull_mode(&mut mat_s);
                let mat = materials.add(mat_s);
                if let Some(slot) = info {
                    super::spawn_nodes::register_anim_vfx(
                        mat.id(),
                        slot,
                        [1.0; 4],
                        cache,
                        install,
                        images,
                    );
                }
                slots.push(ModelMeshSlot {
                    mesh: handle,
                    template: mat,
                    linear_tint: info.is_none_or(|m| m.anim_vfx.is_none()),
                    batch_entity: None,
                    batch_mesh: None,
                    was_visible: false,
                    active_count: 0,
                });
            }
            model = Some(ModelParts { slots });
        }
        ParticleKind::Effect => {
            let fx = e.particle_fx.clone()?;
            effect = Some(EffectParts {
                fx,
                caster: inst.owner_caster,
                target: inst.target,
                ability: inst.ability,
            });
        }
        ParticleKind::ChildEmitter => {}
    }
    let (trail_material, trail_batch_key) = if p.do_trail {
        let path = by_weapon_color(&e.weapon_color_trail_textures, weapon_color).or_else(|| {
            p.trail_texture
                .as_deref()
                .and_then(|t| fmt_swtor::fxspec::normalize_fx_path(t, "/resources/art/fx/texture"))
        });
        if let Some(t) = cache.texture_addressed(path.as_deref(), false, install, images) {
            let (m, k) = billboard_material_for(
                p,
                Some((5, 2)),
                e.emitter_use_hue,
                e.hue_ramp.as_ref(),
                e.particle_hues,
                e.draw_order,
                // Trails add light, so their order does not change the picture.
                false,
                t,
                install,
                cache,
                images,
                soft_materials,
            );
            (Some(m), k)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    Some(DeathBurstTemplate {
        tree: tree.clone(),
        kind,
        billboard_material,
        batch_key,
        trail_material,
        trail_batch_key,
        model,
        effect,
        life_mod,
        tint: e.tint,
        trail_decay_mod: e.trail_decay_modifier,
        facing: e.facing,
    })
}

/// An emitter's own mesh for its trail.
fn spawn_trail(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    material: &Handle<super::SoftParticleMaterial>,
) -> TrailDraw {
    let mesh = meshes.add(super::lightning::empty_ribbon_mesh());
    let entity = commands
        .spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::IDENTITY,
            Visibility::Hidden,
            bevy::light::NotShadowCaster,
            bevy::camera::visibility::NoFrustumCulling,
            super::FxNode,
            FxParticleTrail,
        ))
        .id();
    TrailDraw {
        entity,
        mesh,
        vert_count: 0,
        was_visible: false,
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_from_template(
    commands: &mut Commands,
    tpl: &DeathBurstTemplate,
    node: Entity,
    one_shot: bool,
    despawn_node_on_finish: bool,
    parent_system: Option<Entity>,
    sort_group: Option<Entity>,
    meshes: &mut Assets<Mesh>,
) -> Entity {
    let mesh = meshes.add(super::lightning::empty_ribbon_mesh());
    let trail = if tpl.trail_batch_key.is_none() {
        tpl.trail_material
            .as_ref()
            .map(|m| spawn_trail(commands, meshes, m))
    } else {
        None
    };
    let billboard_material = tpl.billboard_material.clone();
    let mut ent = commands.spawn((
        Mesh3d(mesh.clone()),
        Transform::IDENTITY,
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
        bevy::camera::visibility::NoFrustumCulling,
        super::FxNode,
    ));
    if let Some(m) = &billboard_material {
        ent.insert(MeshMaterial3d(m.clone()));
    }
    let seed = super::CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let sim = EmitterSim::new(tpl.tree.clone(), f64::NAN, seed, tpl.life_mod, tpl.tint)
        .with_trail_decay_modifier(tpl.trail_decay_mod)
        .with_facing(tpl.facing);
    ent.insert(FxParticleSystem {
        sim,
        node,
        mesh,
        vert_count: 0,
        model: tpl.model.clone(),
        effect: tpl.effect.clone(),
        billboard_material,
        batch_key: tpl.batch_key,
        instance_tex: None,
        instance_tex_cap: 0,
        mesh_cap: 0,
        chase_target: None,
        one_shot,
        despawn_node_on_finish,
        parent_system,
        emit_at_death: None,
        child_emitter: None,
        child_emitters_live: std::collections::HashMap::new(),
        live: std::collections::HashMap::new(),
        trail,
        trail_material: tpl.trail_material.clone(),
        trail_batch_key: tpl.trail_batch_key,
        stopped: false,
        sort_group,
        look: None,
        weapon: None,
        swung_by: None,
        bolt: None,
        round_quads: 0,
        draw_order: 0,
        quad: None,
        was_visible: false,
        sky: SkyLink::Unknown,
    });
    ent.id()
}

/// Whether an emitter draws the trail most lightsaber attacks leave behind the
/// blade. The game has one particle file for each kind of attack that uses it
/// (normal, critical, fading, fan and gradient), and all their names hold this
/// text. An ability's own swing effect has a file of another name.
fn draws_saber_trail(tree: &ParticleTree) -> bool {
    tree.path
        .to_ascii_lowercase()
        .contains("dynamic_saber_trail")
}

/// Starts an emitter node's particle system on its placed node.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_particle_system(
    commands: &mut Commands,
    inst: &mut super::FxInstance,
    // The entity `inst` is on.
    group: Entity,
    e: &swtor_combat_data::fx::ResolvedEmitter,
    tree: &Arc<ParticleTree>,
    node: Entity,
    initial_world: &GlobalTransform,
    chase_target: Option<Entity>,
    weapon_color: Option<&str>,
    lifespan_override: Option<f32>,
    install: Option<&viewer::state::SharedInstall>,
    cache: &mut super::FxTextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    soft_materials: &mut Assets<super::SoftParticleMaterial>,
    images: &mut Assets<Image>,
) {
    let log = super::attach::fx_log_enabled();
    let life_mod = lifespan_override.unwrap_or(e.lifespan_modifier);
    let Some(mut tpl) = build_tree_template(
        inst,
        e,
        tree,
        weapon_color,
        life_mod,
        install,
        cache,
        meshes,
        materials,
        soft_materials,
        images,
    ) else {
        if log {
            println!(
                "fx[{}] emitter '{}' makes no particles",
                inst.spec.name, e.name
            );
        }
        return;
    };
    let child_emitter = if tpl.kind == ParticleKind::ChildEmitter
        && let Some(child_tree) = tree.child.as_ref()
    {
        build_tree_template(
            inst,
            e,
            child_tree,
            weapon_color,
            life_mod,
            install,
            cache,
            meshes,
            materials,
            soft_materials,
            images,
        )
        .map(Box::new)
    } else {
        None
    };
    let emit_at_death = e.emit_at_death_tree.as_ref().and_then(|dt| {
        build_tree_template(
            inst,
            e,
            dt,
            weapon_color,
            life_mod,
            install,
            cache,
            meshes,
            materials,
            soft_materials,
            images,
        )
        .map(Box::new)
    });
    // A weapon's own effect keeps meshes of its own. Blades of one colour in
    // one mesh would sort from a point between them, and the smear could not be
    // put between each blade's glow and core. The material holds the quads that
    // are drawn, so each emitter gets a copy.
    let mut look = None;
    if inst.target_entity.is_some()
        && let Some(own) = tpl
            .billboard_material
            .as_ref()
            .and_then(|shared| soft_materials.get(shared).cloned())
    {
        look = tpl.billboard_material.replace(soft_materials.add(own));
        tpl.batch_key = None;
    }
    let mesh = meshes.add(super::lightning::empty_ribbon_mesh());
    let seed = super::CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let trail = if tpl.trail_batch_key.is_none() {
        tpl.trail_material.as_ref().map(|m| {
            let trail = spawn_trail(commands, meshes, m);
            inst.owned.push(trail.entity);
            trail
        })
    } else {
        None
    };
    let mut ent = commands.spawn((
        Mesh3d(mesh.clone()),
        Transform::IDENTITY,
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
        bevy::camera::visibility::NoFrustumCulling,
        super::FxNode,
    ));
    if let Some(m) = &tpl.billboard_material {
        ent.insert(MeshMaterial3d(m.clone()));
    }
    let p_spec = tree.child.as_ref().map_or(&tree.spec, |c| &c.spec);
    let tex_num_override = weapon_color.and_then(|wc| {
        p_spec
            .weapon_texture_numbers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(wc))
            .map(|(_, n)| *n)
    });
    let mut sim = EmitterSim::new(tree.clone(), f64::NAN, seed, life_mod, e.tint)
        .with_trail_decay_modifier(e.trail_decay_modifier)
        .with_facing(e.facing)
        .with_texture_number(tex_num_override);
    if tree.spec.run_up || tree.spec.run_up_cycles != 0 {
        sim.run_up(Frame::from_world(initial_world));
    }
    ent.insert(FxParticleSystem {
        sim,
        node,
        mesh,
        vert_count: 0,
        model: tpl.model,
        effect: tpl.effect,
        billboard_material: tpl.billboard_material,
        batch_key: tpl.batch_key,
        instance_tex: None,
        instance_tex_cap: 0,
        mesh_cap: 0,
        chase_target,
        one_shot: false,
        despawn_node_on_finish: false,
        parent_system: None,
        emit_at_death,
        child_emitter,
        child_emitters_live: std::collections::HashMap::new(),
        live: std::collections::HashMap::new(),
        trail,
        trail_material: tpl.trail_material,
        trail_batch_key: tpl.trail_batch_key,
        stopped: false,
        sort_group: Some(group),
        look,
        weapon: inst.target_entity,
        swung_by: draws_saber_trail(tree).then_some(inst.owner_caster),
        bolt: inst
            .carrier
            .filter(|_| inst.carrier_flight.is_some() && super::holds_gun(inst.owner_caster)),
        round_quads: 0,
        draw_order: e.draw_order,
        quad: None,
        was_visible: false,
        sky: SkyLink::Unknown,
    });
    let ent = ent.id();
    if log {
        println!(
            "fx[{}] emitter '{}' started a {:?} particle system {ent:?} on node {node:?}",
            inst.spec.name, e.name, tpl.kind
        );
    }
    inst.owned.push(ent);
    if !e.name.is_empty() {
        inst.node_emitters.insert(e.name.to_ascii_lowercase(), ent);
    }
}

/// The texture a particle file lists for a weapon colour, if it lists one
/// per colour and the caster has a weapon colour.
fn by_weapon_color(list: &[(String, String)], color: Option<&str>) -> Option<String> {
    let color = color?;
    list.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(color))
        .map(|(_, p)| p.clone())
}

/// A mesh without a size and the material for each different look among the
/// billboards of a weapon's effect, made the way [`spawn_particle_system`]
/// makes them. Two looks are the same when one program draws both.
pub(super) fn ready_layers(
    fx: &swtor_combat_data::fx::ResolvedFx,
    weapon_color: &str,
    install: &viewer::state::SharedInstall,
    cache: &mut super::FxTextureCache,
    images: &mut Assets<Image>,
    soft_materials: &mut Assets<super::SoftParticleMaterial>,
) -> Vec<(Mesh, Handle<super::SoftParticleMaterial>)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for e in &fx.emitters {
        let Some(tree) = &e.tree else { continue };
        if simulated_kind(tree) != Some(ParticleKind::Billboard) {
            continue;
        }
        let Some(child) = tree.child.as_ref() else {
            continue;
        };
        let p = &child.spec;
        let path = by_weapon_color(&e.weapon_color_textures, Some(weapon_color)).or_else(|| {
            p.texture
                .as_deref()
                .and_then(|t| fmt_swtor::fxspec::normalize_fx_path(t, "/resources/art/fx/texture"))
        });
        let Some(texture) = cache.texture_addressed(path.as_deref(), false, Some(install), images)
        else {
            continue;
        };
        let (shared, _) = billboard_material_for(
            p,
            None,
            e.emitter_use_hue,
            e.hue_ramp.as_ref(),
            e.particle_hues,
            e.draw_order,
            false,
            texture,
            Some(install),
            cache,
            images,
            soft_materials,
        );
        let Some(mut own) = soft_materials.get(&shared).cloned() else {
            continue;
        };
        let ext = &own.extension;
        if !seen.insert((
            ext.source_blend,
            ext.dest_blend,
            ext.use_hue_ramp,
            ext.has_mask,
            ext.lit_intensity > 0.0,
            own.base.cull_mode,
            e.draw_order,
        )) {
            continue;
        }
        own.extension.instance_count = 0;
        out.push((static_billboard_mesh(1), soft_materials.add(own)));
    }
    out
}

/// `emitter_use_hue` turns on effect-level `fxhuecolors.tbl` hueing when `_fxUseHue` is set.
/// The particle file's own `UseParticleHueing` turns on particle-level hueing independently.
#[allow(clippy::too_many_arguments)]
fn billboard_material_for(
    p: &ParticleSpec,
    blend_override: Option<(u32, u32)>,
    emitter_use_hue: bool,
    emitter_hue: Option<&fmt_swtor::fxspec::Curve<[f32; 4]>>,
    emitter_hues: [[f32; 4]; 4],
    draw_order: i32,
    slow_z: bool,
    texture: Handle<Image>,
    install: Option<&viewer::state::SharedInstall>,
    cache: &mut super::FxTextureCache,
    images: &mut Assets<Image>,
    soft_materials: &mut Assets<super::SoftParticleMaterial>,
) -> (
    Handle<super::SoftParticleMaterial>,
    Option<BillboardBatchKey>,
) {
    let (source_blend, dest_blend) = blend_override.unwrap_or((p.source_blend, p.dest_blend));
    let blend_mode = match (source_blend, dest_blend) {
        (2, 2) => 1u32,
        (5, 2) => 2u32,
        _ => 0u32,
    };
    let use_emitter_ramp = emitter_use_hue && emitter_hue.is_some();
    let [h0, h1, h2, h3] = if use_emitter_ramp {
        emitter_hues.map(Vec4::from_array)
    } else if p.particle_hue_colors.is_some() {
        super::client_hue_stops(p.particle_hue_colors.as_ref())
    } else {
        p.particle_hues.map(Vec4::from_array)
    };
    let mut seed = 1u32;
    let soft_depth = if p.use_soft_particles {
        p.soft_max_depth
            .as_ref()
            .map_or(0.0, |s| s.get(0.0, &mut seed, 0.0))
            * FX_TO_METRES
    } else {
        0.0
    };
    let sharpness = p
        .soft_sharpness
        .as_ref()
        .map_or(0.0, |s| s.get(0.0, &mut seed, 0.0));
    let mask_texture = p.texture2.as_deref().and_then(|t| {
        let norm = fmt_swtor::fxspec::normalize_fx_path(t, "/resources/art/fx/texture")?;
        cache.texture_addressed_linear(Some(norm.as_str()), false, true, install, images)
    });
    let has_mask = if mask_texture.is_some() {
        if p.alpha_test_reference.is_some() {
            2
        } else {
            1
        }
    } else {
        0
    };
    let erode_threshold = p
        .alpha_test_reference
        .as_ref()
        .map_or(0.0, |a| a.get(0.0, &mut seed, 0.0));
    let tex2_atlassed = u32::from(p.texture2_atlassed) | (u32::from(p.texture2_anim_blend) << 1);
    let mask_uv_scale = if p.texture2_atlassed {
        Vec2::new(
            1.0 / p.row_size.max(1) as f32,
            1.0 / p.column_size.max(1) as f32,
        )
    } else {
        Vec2::ONE
    };
    let (lit_intensity, normal_curvature) = if p.use_lighting {
        (p.light_multiplier, p.normal_curvature)
    } else {
        (0.0, 0.0)
    };
    // Trails are ribbons and have no corners to bend the normal with.
    let room_ramp = if p.use_lighting && blend_override.is_none() {
        cache.room_ramp.clone()
    } else {
        None
    };
    let alpha_mode = match (source_blend, dest_blend) {
        (2, 1) => AlphaMode::Opaque,
        (2, 2) | (5, 2) => AlphaMode::Add,
        _ => AlphaMode::Blend,
    };
    let use_hue_ramp = u32::from(p.use_particle_hueing || use_emitter_ramp);
    let bloom_gain = super::bloom_hdr_weight(p.bloom_mode, true);
    // A particle's own threshold is in its instance data. A trail has no
    // instances and reads the material's, so an eroding trail is not shared.
    let batch_key = if blend_override.is_none() || p.alpha_test_reference.is_none() {
        Some(BillboardBatchKey {
            texture: texture.id(),
            mask_texture: mask_texture.as_ref().map(|h| h.id()),
            source_blend,
            dest_blend,
            blend_mode,
            back_face: p.back_face,
            draw_order,
            soft_depth_bits: soft_depth.to_bits(),
            sharpness_bits: sharpness.to_bits(),
            blur_factor_bits: p.blur_factor.to_bits(),
            normal_curvature_bits: normal_curvature.to_bits(),
            lit_intensity_bits: lit_intensity.to_bits(),
            has_mask,
            tex2_atlassed,
            mask_uv_scale_bits: [mask_uv_scale.x.to_bits(), mask_uv_scale.y.to_bits()],
            hue_bits: [
                h0.to_array().map(f32::to_bits),
                h1.to_array().map(f32::to_bits),
                h2.to_array().map(f32::to_bits),
                h3.to_array().map(f32::to_bits),
            ],
            use_hue_ramp,
            bloom_gain_bits: bloom_gain.to_bits(),
            room_ramp: room_ramp.as_ref().map(|h| h.id()),
            slow_z,
        })
    } else {
        None
    };
    if let Some(key) = batch_key
        && let Some(cached) = cache.billboard_materials.get(&key)
    {
        return (cached.clone(), Some(key));
    }
    let handle = soft_materials.add(super::SoftParticleMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(texture),
            unlit: true,
            alpha_mode,
            cull_mode: if p.back_face {
                None
            } else {
                Some(bevy::render::render_resource::Face::Back)
            },
            double_sided: p.back_face,
            // A slow Z emitter's place already holds its draw order.
            depth_bias: if slow_z {
                0.0
            } else {
                draw_order_bias(draw_order)
            },
            ..default()
        },
        extension: viewer::bindless::Bindless(super::SoftParticleExt {
            max_depth: soft_depth,
            is_additive: blend_mode,
            source_blend,
            dest_blend,
            sharpness,
            blur_factor: p.blur_factor,
            normal_curvature,
            reflect_strength: 0.0,
            has_mask,
            tex2_atlassed,
            mask_uv_scale,
            mask_uv_offset: Vec2::ZERO,
            hue0: h0,
            hue1: h1,
            hue2: h2,
            hue3: h3,
            use_hue_ramp,
            bloom_gain,
            erode_threshold,
            lit_intensity,
            instance_count: 0,
            mask_texture,
            instance_data: None,
            room_ramp,
        }),
    });
    if let Some(key) = batch_key {
        cache.billboard_materials.insert(key, handle.clone());
    }
    (handle, batch_key)
}

/// Marker for model-particle root entities so `step_particle_systems` can
/// update their transform and visibility directly via `Query` and despawn
/// orphans if the owning `FxParticleSystem` is despawned externally.
#[derive(Component)]
pub struct FxModelParticleRoot {
    pub owner: Entity,
}

/// Marker for child-emitter node entities so `step_particle_systems` can
/// update their transform directly via `Query` without per-frame `Commands`.
#[derive(Component)]
pub struct FxChildEmitterNode;

/// Marker for particle-trail mesh entities so `step_particle_systems` can
/// toggle their visibility directly via `Query` without per-frame `Commands`.
#[derive(Component)]
pub struct FxParticleTrail;

#[derive(Default)]
struct ModelBatchScratch {
    src_pos: Vec<[f32; 3]>,
    src_norm: Vec<[f32; 3]>,
    src_uv: Vec<[f32; 2]>,
    src_col: Vec<[f32; 4]>,
    src_idx: Vec<u32>,
    out_pos: Vec<[f32; 3]>,
    out_norm: Vec<[f32; 3]>,
    out_uv: Vec<[f32; 2]>,
    out_col: Vec<[f32; 4]>,
    out_idx: Vec<u32>,
}

/// Copies `src_mesh` once per draw into `scratch`, moved and tinted. Returns
/// false when the mesh has no vertices to read. `linear_tint` turns the tint's
/// red, green and blue from sRGB to linear, see [`ModelMeshSlot::linear_tint`].
fn fill_model_batch_scratch(
    src_mesh: &Mesh,
    draws: &[ModelDraw],
    linear_tint: bool,
    scratch: &mut ModelBatchScratch,
) -> bool {
    use bevy::mesh::{Indices, VertexAttributeValues};
    // A mesh whose vertices have left the main world gives an error here.
    let Ok(VertexAttributeValues::Float32x3(pos)) =
        src_mesh.try_attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return false;
    };
    let v_count = pos.len();
    if v_count == 0 {
        return false;
    }
    scratch.src_pos.clear();
    scratch.src_pos.extend_from_slice(pos);

    scratch.src_norm.clear();
    if let Ok(VertexAttributeValues::Float32x3(norm)) =
        src_mesh.try_attribute(Mesh::ATTRIBUTE_NORMAL)
        && norm.len() == v_count
    {
        scratch.src_norm.extend_from_slice(norm);
    } else {
        scratch.src_norm.resize(v_count, [0.0, 1.0, 0.0]);
    }

    scratch.src_uv.clear();
    if let Ok(VertexAttributeValues::Float32x2(uv)) = src_mesh.try_attribute(Mesh::ATTRIBUTE_UV_0)
        && uv.len() == v_count
    {
        scratch.src_uv.extend_from_slice(uv);
    } else {
        scratch.src_uv.resize(v_count, [0.0, 0.0]);
    }

    scratch.src_col.clear();
    if let Ok(VertexAttributeValues::Float32x4(col)) = src_mesh.try_attribute(Mesh::ATTRIBUTE_COLOR)
        && col.len() == v_count
    {
        scratch.src_col.extend_from_slice(col);
    } else {
        scratch.src_col.resize(v_count, [1.0, 1.0, 1.0, 1.0]);
    }

    scratch.src_idx.clear();
    match src_mesh.try_indices() {
        Ok(Indices::U16(idx)) => {
            scratch.src_idx.extend(idx.iter().map(|&i| u32::from(i)));
        }
        Ok(Indices::U32(idx)) => {
            scratch.src_idx.extend_from_slice(idx);
        }
        Err(_) => {
            scratch.src_idx.extend(0..v_count as u32);
        }
    }

    scratch.out_pos.clear();
    scratch.out_norm.clear();
    scratch.out_uv.clear();
    scratch.out_col.clear();
    scratch.out_idx.clear();

    let n_inst = draws.len();
    scratch.out_pos.reserve(v_count * n_inst);
    scratch.out_norm.reserve(v_count * n_inst);
    scratch.out_uv.reserve(v_count * n_inst);
    scratch.out_col.reserve(v_count * n_inst);
    scratch.out_idx.reserve(scratch.src_idx.len() * n_inst);

    for d in draws {
        let base = scratch.out_pos.len() as u32;
        let xf = d.transform.to_matrix();
        let rot = d.transform.rotation;
        let [r, g, b, a] = d.color;
        let tint = if linear_tint {
            Color::srgba(r, g, b, a).to_linear().to_f32_array()
        } else {
            d.color
        };
        for i in 0..v_count {
            scratch.out_pos.push(
                xf.transform_point3(Vec3::from_array(scratch.src_pos[i]))
                    .to_array(),
            );
            scratch.out_norm.push(
                rot.mul_vec3(Vec3::from_array(scratch.src_norm[i]))
                    .normalize_or(Vec3::Y)
                    .to_array(),
            );
            scratch.out_uv.push(scratch.src_uv[i]);
            let sc = scratch.src_col[i];
            scratch.out_col.push([
                sc[0] * tint[0],
                sc[1] * tint[1],
                sc[2] * tint[2],
                sc[3] * tint[3],
            ]);
        }
        for &idx in &scratch.src_idx {
            scratch.out_idx.push(base + idx);
        }
    }
    true
}

fn write_model_batch_mesh(dst: &mut Mesh, scratch: &ModelBatchScratch) {
    dst.insert_attribute(Mesh::ATTRIBUTE_POSITION, scratch.out_pos.clone());
    dst.insert_attribute(Mesh::ATTRIBUTE_NORMAL, scratch.out_norm.clone());
    dst.insert_attribute(Mesh::ATTRIBUTE_UV_0, scratch.out_uv.clone());
    dst.insert_attribute(Mesh::ATTRIBUTE_COLOR, scratch.out_col.clone());
    dst.insert_indices(bevy::mesh::Indices::U32(scratch.out_idx.clone()));
}

#[derive(Default)]
pub struct ParticleStepScratch {
    trail_pool: FxTrailBatchPool,
    ribbon: Ribbon,
    instances: Vec<[f32; 4]>,
    trail_pairs: Vec<(Vec3, Vec3, Vec4, Vec4, f32)>,
    models: Vec<ModelDraw>,
    model_batch: ModelBatchScratch,
    orphans: Vec<Entity>,
    slow: Vec<SlowDraw>,
}

/// Steps every particle system, draws its particles and starts or stops its
/// nested effects.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_particle_systems(
    mut commands: Commands,
    entities: &bevy::ecs::entity::Entities,
    time: Res<Time>,
    walk: Option<Res<viewer::state::Walk>>,
    cameras: Query<
        (
            &GlobalTransform,
            Option<&bevy::camera::primitives::Frustum>,
            Has<viewer::MainCamera>,
        ),
        With<Camera3d>,
    >,
    mut node_xfs: ParamSet<(
        Query<&GlobalTransform, (Without<FxParticleSystem>, Without<FxModelParticleRoot>)>,
        Query<
            (&mut Transform, &mut GlobalTransform),
            (
                With<FxChildEmitterNode>,
                Without<FxParticleSystem>,
                Without<FxModelParticleRoot>,
                Without<Camera3d>,
            ),
        >,
        Query<(&mut Transform, &mut GlobalTransform), BillboardDrawer>,
    )>,
    mut systems: Query<(
        Entity,
        &mut FxParticleSystem,
        Option<&mut Visibility>,
        Option<&mut Mesh3d>,
    )>,
    mut trail_vis: Query<
        &mut Visibility,
        (
            With<FxParticleTrail>,
            Without<FxParticleSystem>,
            Without<FxModelParticleRoot>,
        ),
    >,
    mut model_roots: Query<
        (Entity, &FxModelParticleRoot, &mut Visibility),
        (
            Without<FxParticleSystem>,
            Without<FxChildEmitterNode>,
            Without<FxParticleTrail>,
            Without<Camera3d>,
        ),
    >,
    mut instances: Query<(&mut super::FxInstance, Option<&mut FxParticleEffect>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut soft_materials: Option<ResMut<Assets<super::SoftParticleMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut batch_pool: Option<ResMut<FxBillboardBatchPool>>,
    mut step_scratch: Local<ParticleStepScratch>,
    (parents, skies, smears, blasters, apart): (
        Query<&ChildOf>,
        SkyRoots,
        Option<Res<crate::saber_smear::SaberSmears>>,
        Option<Res<crate::blaster::BlasterBatchSystem>>,
        Query<&viewer_bodies::custom_saber::DrawnApart>,
    ),
) {
    let round_bolts = blasters.is_some_and(|b| b.round_from.is_some());
    let ParticleStepScratch {
        trail_pool,
        ribbon: scratch,
        instances: instance_scratch,
        trail_pairs: trail_pairs_scratch,
        models: model_scratch,
        model_batch: model_batch_scratch,
        orphans: orphan_scratch,
        slow: slow_scratch,
    } = &mut *step_scratch;
    let dt = time.delta_secs();
    let clock = time.elapsed_secs_f64();
    if let Some(pool) = batch_pool.as_deref_mut() {
        pool.batches.retain(|key, entry| {
            if key.is_orphaned(entities) {
                commands.entity(entry.entity).try_despawn();
                false
            } else if entities.contains(entry.entity) {
                entry.instances.clear();
                true
            } else {
                false
            }
        });
    }
    trail_pool.begin_frame(&mut commands, entities);
    let cam_entry = cameras
        .iter()
        .find(|(_, _, main)| *main)
        .or_else(|| cameras.iter().next());
    let has_camera = cam_entry.is_some();
    let cam_frustum = cam_entry.and_then(|(_, f, _)| f);
    let (cam_pos, cam_rot) = cam_entry
        .map(|(c, _, _)| {
            let (_, r, t) = c.to_scale_rotation_translation();
            (t, r)
        })
        .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
    orphan_scratch.clear();
    orphan_scratch.extend(systems.iter().filter_map(|(child_ent, s, _, _)| {
        s.parent_system
            .filter(|parent_ent| !systems.contains(*parent_ent))
            .map(|_| child_ent)
    }));
    for &child_ent in orphan_scratch.iter() {
        if let Ok((_, mut child_sys, _, _)) = systems.get_mut(child_ent) {
            child_sys.stopped = true;
        }
    }
    let mut spawn_child_systems: Vec<(DeathBurstTemplate, Entity, Option<Entity>)> = Vec::new();
    let mut stop_child_systems: Vec<Entity> = Vec::new();
    let floor_query = |pos_fx: Vec3| -> Option<(Vec3, Vec3)> {
        let w = walk.as_deref()?;
        if w.collision.is_empty() {
            return None;
        }
        let pos_m = pos_fx * FX_TO_METRES;
        let area_p = viewer::bevy_to_area(pos_m);
        let fy_area = w.collision.floor_y_near(area_p, 2.5)?;
        let fy = viewer::area_to_bevy(swtor_prep::math::V3::new(area_p.x, fy_area, area_p.z)).y;
        Some((Vec3::new(pos_m.x, fy, pos_m.z), Vec3::Y))
    };
    orphan_scratch.clear();
    for (root_entity, root, ..) in &model_roots {
        if !systems.contains(root.owner) {
            orphan_scratch.push(root_entity);
        }
    }
    for orphan in orphan_scratch.drain(..) {
        commands.entity(orphan).try_despawn();
    }

    for (entity, mut sys, mut sys_vis, mut sys_mesh) in &mut systems {
        let sys = &mut *sys;
        sys.quad = None;
        // One that is drawn for another camera than the player's looks at that.
        let apart = apart.get(entity).ok();
        if apart.is_some() {
            let materials = soft_materials.as_deref_mut();
            sys.leave_batches(entity, &mut commands, &mut meshes, materials);
        }
        let (cam_pos, cam_rot, cam_frustum) = apart
            .and_then(|a| cameras.get(a.camera).ok())
            .map_or((cam_pos, cam_rot, cam_frustum), |(at, frustum, _)| {
                let (_, rot, pos) = at.to_scale_rotation_translation();
                (pos, rot, frustum)
            });
        // A removed node stops its emitter where it was.
        let (mut frame, chase_pos_fx) = {
            let nodes = node_xfs.p0();
            let frame = match nodes.get(sys.node) {
                Ok(g) => Frame::from_world(g),
                Err(_) => {
                    sys.stopped = true;
                    // Some blades grow on a node that is removed when the blade
                    // is lit. A plane that hung from it has no place, turn or
                    // size any more, and would stay in the air at full size.
                    if sys.weapon.is_some() {
                        sys.sim.end_linked(clock);
                    }
                    Frame {
                        pos: sys.sim.last_pos,
                        rot: Quat::IDENTITY,
                        scale: Vec3::ONE,
                    }
                }
            };
            let chase = sys
                .chase_target
                .and_then(|t| nodes.get(t).ok())
                .map(|xf| xf.translation() / FX_TO_METRES);
            (frame, chase)
        };
        if sys.sky == SkyLink::Unknown {
            sys.sky = sky_link(sys.node, &parents, &skies);
        }
        let sky = match sys.sky {
            SkyLink::Root(root) => skies.get(root).ok(),
            _ => None,
        };
        // The particles are drawn on entities of their own, which do not hang
        // from the sky, so a hidden sky's particles are left out here.
        let sky_hidden = sky.is_some_and(|(_, shown)| !shown.get());
        // A sky is drawn many times its authored size, while a particle's
        // distance limits are written for the authored one. Its particles
        // therefore live in the sky's own space, around a camera at the
        // origin, and are enlarged when they are drawn. An emitter that draws
        // trails or starts other effects stays in the world's space, because
        // those are placed there.
        let sky_scale = sky
            .filter(|_| {
                sys.effect.is_none()
                    && sys.child_emitter.is_none()
                    && sys.emit_at_death.is_none()
                    && sys.trail.is_none()
                    && sys.trail_batch_key.is_none()
            })
            .map(|(root, _)| root.scale.max(1e-3));
        let sim_cam = if sky_scale.is_some() {
            Vec3::ZERO
        } else {
            cam_pos
        };
        if let Some(sky_scale) = sky_scale {
            frame = frame.in_sky(cam_pos / FX_TO_METRES, sky_scale);
        }
        if sys.sim.emitter().link_to_camera {
            frame.pos = sim_cam / FX_TO_METRES;
            frame.rot = cam_rot;
            frame.scale = Vec3::ONE;
        }
        // A hidden sky is not moved with the camera, so its particles would
        // find themselves out of range and die. They wait until it shows.
        if !sky_hidden || sys.stopped {
            sys.sim.update_with_env(
                dt,
                clock,
                frame,
                sim_cam,
                sys.stopped,
                chase_pos_fx,
                floor_query,
            );
        }
        if sys.one_shot {
            sys.stopped = true;
        }
        let (born, died) = sys.sim.take_events();
        let death_positions = sys.sim.take_death_positions();
        if let Some(death_tpl) = &sys.emit_at_death {
            for (dp_m, normal) in death_positions {
                let rot = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
                let node = commands
                    .spawn((
                        Transform::from_translation(dp_m).with_rotation(rot),
                        GlobalTransform::from(Transform::from_translation(dp_m).with_rotation(rot)),
                        Visibility::Visible,
                        super::FxNode,
                    ))
                    .id();
                spawn_child_systems.push((death_tpl.as_ref().clone(), node, sys.sort_group));
            }
        }
        for id in died {
            if let Some((_cnode, csys)) = sys.child_emitters_live.remove(&id) {
                stop_child_systems.push(csys);
            }
            let Some((e, _mats)) = sys.live.remove(&id) else {
                continue;
            };
            if sys.effect.is_some() {
                if let Ok((mut inst, _)) = instances.get_mut(e) {
                    super::graph::request_stop(&mut inst);
                }
            } else {
                commands.entity(e).try_despawn();
            }
        }
        for (id, off) in born {
            if let Some(child_tpl) = &sys.child_emitter {
                let pos_m = if sys.sim.emitter().link_children {
                    (frame.pos + frame.rot * off) * FX_TO_METRES
                } else {
                    off * FX_TO_METRES
                };
                let cnode = commands
                    .spawn((
                        Transform::from_translation(pos_m),
                        GlobalTransform::from_translation(pos_m),
                        Visibility::Visible,
                        super::FxNode,
                        FxChildEmitterNode,
                    ))
                    .id();
                let csys = spawn_from_template(
                    &mut commands,
                    child_tpl,
                    cnode,
                    false,
                    true,
                    Some(entity),
                    sys.sort_group,
                    &mut meshes,
                );
                sys.child_emitters_live.insert(id, (cnode, csys));
            } else if let Some(fx) = &sys.effect {
                let anchor = if sys.sim.emitter().link_children {
                    (frame.pos + frame.rot * off) * FX_TO_METRES
                } else {
                    off * FX_TO_METRES
                };
                let e = super::graph::spawn_fx_instance(
                    &mut commands,
                    fx.fx.clone(),
                    fx.caster,
                    fx.target,
                    fx.ability,
                    anchor,
                    f32::INFINITY,
                );
                let fx_scale = frame.scale;
                commands.queue(move |world: &mut World| {
                    if let Ok(mut em) = world.get_entity_mut(e)
                        && let Some(mut inst) = em.get_mut::<super::FxInstance>()
                    {
                        inst.effect_scale = fx_scale;
                    }
                });
                commands.entity(e).insert(FxParticleEffect {
                    system: entity,
                    stop_sent: false,
                });
                sys.live.insert(id, (e, Vec::new()));
            }
        }
        if !sys.child_emitters_live.is_empty() {
            let link = sys.sim.emitter().link_children;
            let mut child_nodes = node_xfs.p1();
            for part in &sys.sim.parts {
                if let Some((cnode, _)) = sys.child_emitters_live.get(&part.id) {
                    let w_m = (if link {
                        frame.pos + frame.rot * part.pos
                    } else {
                        part.pos
                    }) * FX_TO_METRES;
                    let next_tr = Transform::from_translation(w_m);
                    let next_gt = GlobalTransform::from_translation(w_m);
                    if let Ok((mut tr, mut gt)) = child_nodes.get_mut(*cnode) {
                        if *tr != next_tr {
                            *tr = next_tr;
                        }
                        if *gt != next_gt {
                            *gt = next_gt;
                        }
                    } else {
                        commands.entity(*cnode).try_insert((next_tr, next_gt));
                    }
                }
            }
        }
        if sys.stopped && !sys.sim.busy() {
            if let Some(t) = &sys.trail {
                commands.entity(t.entity).try_despawn();
            }
            if let Some(model) = &sys.model {
                for slot in &model.slots {
                    if let Some(e) = slot.batch_entity {
                        commands.entity(e).try_despawn();
                    }
                }
            }
            if sys.despawn_node_on_finish {
                commands.entity(sys.node).try_despawn();
            }
            commands.entity(entity).try_despawn();
            continue;
        }
        let can_cull_draw = has_camera
            && !sys.sim.emitter().link_to_camera
            && sys.effect.is_none()
            && sys.child_emitter.is_none()
            && sys.emit_at_death.is_none();
        let pos_m = frame.pos * FX_TO_METRES;
        let authored_max = sys.sim.particle().max_distance_from_camera;
        let beyond_range = can_cull_draw && authored_max > 0.0 && {
            let max_dist_m = authored_max * FX_TO_METRES + 12.0;
            pos_m.distance_squared(sim_cam) > max_dist_m * max_dist_m
        };
        let has_trail = sys.trail.is_some() || sys.trail_batch_key.is_some();
        let mut built_trails = false;
        if !beyond_range && has_trail {
            sys.sim
                .draw_trails_with_scratch(clock, scratch, trail_pairs_scratch);
            built_trails = true;
        }
        let off_screen = can_cull_draw
            && !beyond_range
            && cam_frustum.is_some_and(|f| {
                let trail_pts = if built_trails {
                    Some(scratch.positions.as_slice())
                } else {
                    None
                };
                culling_bounds(&sys.sim, frame, sim_cam, trail_pts).is_none_or(|mut sphere| {
                    if let Some(sky_scale) = sky_scale {
                        sphere.center = sphere.center * sky_scale + Vec3A::from(cam_pos);
                        sphere.radius *= sky_scale;
                    }
                    !f.intersects_sphere(&sphere, true)
                })
            });
        // A smear takes the place of the trail.
        let smeared = sys
            .swung_by
            .is_some_and(|who| smears.as_ref().is_some_and(|s| s.replaces_trails_of(who)));
        let draw_culled = sky_hidden || smeared || (can_cull_draw && (beyond_range || off_screen));
        if let (Some(t_key), Some(t_mat)) = (sys.trail_batch_key, sys.trail_material.as_ref()) {
            if !draw_culled && !sys.sim.trails.is_empty() {
                let entry = trail_pool.entry_or_spawn(
                    t_key.slot_for(entity),
                    t_mat,
                    &mut commands,
                    &mut meshes,
                    entities,
                );
                sys.sim
                    .draw_trails_strip(clock, &mut entry.ribbon, trail_pairs_scratch);
            }
        } else if let Some(t) = &mut sys.trail {
            if draw_culled {
                if t.was_visible {
                    if let Ok(mut vis) = trail_vis.get_mut(t.entity) {
                        if *vis != Visibility::Hidden {
                            *vis = Visibility::Hidden;
                        }
                    } else {
                        commands.entity(t.entity).try_insert(Visibility::Hidden);
                    }
                    t.was_visible = false;
                }
            } else {
                if !built_trails {
                    sys.sim
                        .draw_trails_with_scratch(clock, scratch, trail_pairs_scratch);
                }
                let mut t_vis = trail_vis.get_mut(t.entity).ok();
                upload_ribbon(
                    &mut commands,
                    &mut meshes,
                    t.entity,
                    t_vis.as_deref_mut(),
                    &t.mesh,
                    &mut t.vert_count,
                    &mut t.was_visible,
                    scratch,
                );
            }
        }
        if let Some(model) = &mut sys.model {
            if draw_culled {
                for slot in &mut model.slots {
                    if slot.was_visible
                        && let Some(e) = slot.batch_entity
                        && let Ok((_, _, mut vis)) = model_roots.get_mut(e)
                        && *vis != Visibility::Hidden
                    {
                        *vis = Visibility::Hidden;
                    }
                    slot.was_visible = false;
                    slot.active_count = 0;
                }
                continue;
            }
            sys.sim.models(clock, frame, sim_cam, model_scratch);
            if let Some(sky_scale) = sky_scale {
                models_from_sky(model_scratch, cam_pos, sky_scale);
            }
            let needed = model_scratch.len();
            for slot in &mut model.slots {
                if needed == 0 {
                    if slot.was_visible
                        && let Some(e) = slot.batch_entity
                        && let Ok((_, _, mut vis)) = model_roots.get_mut(e)
                        && *vis != Visibility::Hidden
                    {
                        *vis = Visibility::Hidden;
                    }
                    slot.was_visible = false;
                    slot.active_count = 0;
                    continue;
                }
                let filled = meshes.get(&slot.mesh).is_some_and(|src_mesh| {
                    fill_model_batch_scratch(
                        src_mesh,
                        model_scratch,
                        slot.linear_tint,
                        model_batch_scratch,
                    )
                });
                if !filled {
                    continue;
                }
                if let Some(bm) = &slot.batch_mesh {
                    if let Some(mut dst) = meshes.get_mut(bm) {
                        write_model_batch_mesh(&mut dst, model_batch_scratch);
                    }
                } else {
                    let mut m = Mesh::new(
                        bevy::mesh::PrimitiveTopology::TriangleList,
                        bevy::asset::RenderAssetUsages::default(),
                    );
                    write_model_batch_mesh(&mut m, model_batch_scratch);
                    slot.batch_mesh = Some(meshes.add(m));
                }
                if let Some(e) = slot.batch_entity {
                    if !slot.was_visible {
                        if let Ok((_, _, mut vis)) = model_roots.get_mut(e) {
                            if *vis != Visibility::Visible {
                                *vis = Visibility::Visible;
                            }
                        } else {
                            commands.entity(e).try_insert(Visibility::Visible);
                        }
                        slot.was_visible = true;
                    }
                } else if let Some(bm) = &slot.batch_mesh {
                    let e = commands
                        .spawn((
                            Mesh3d(bm.clone()),
                            MeshMaterial3d(slot.template.clone()),
                            Transform::IDENTITY,
                            GlobalTransform::IDENTITY,
                            Visibility::Visible,
                            bevy::light::NotShadowCaster,
                            bevy::camera::visibility::NoFrustumCulling,
                            super::FxNode,
                            FxModelParticleRoot { owner: entity },
                        ))
                        .id();
                    slot.batch_entity = Some(e);
                    slot.was_visible = true;
                }
                slot.active_count = needed;
            }
            continue;
        }
        if sys.effect.is_some() || sys.child_emitter.is_some() {
            continue;
        }
        if draw_culled {
            if sys.was_visible {
                if let Some(vis) = sys_vis.as_deref_mut() {
                    if *vis != Visibility::Hidden {
                        *vis = Visibility::Hidden;
                    }
                } else {
                    commands.entity(entity).try_insert(Visibility::Hidden);
                }
                sys.was_visible = false;
            }
            continue;
        }
        instance_scratch.clear();
        sys.sim
            .draw_instances(clock, frame, sim_cam, cam_rot, instance_scratch);
        if round_bolts
            && sys.sim.particle().orientation == Orientation::None
            && let Some(way) = sys
                .bolt
                .and_then(|c| node_xfs.p0().get(c).ok().map(|at| *at.right()))
        {
            sys.round_quads = round_bolt_quads(instance_scratch, way, cam_pos);
        }
        if let Some(anchor) = sys.weapon {
            sys.quad = BladeQuad::read(instance_scratch, node_xfs.p0().get(anchor).ok());
        }
        if let Some(sky_scale) = sky_scale {
            instances_from_sky(instance_scratch, cam_pos, sky_scale);
        }
        let slow_z = sys.batch_key.is_some_and(|k| k.slow_z);
        let p = sys.sim.particle();
        if !slow_z && order_matters(p.source_blend, p.dest_blend) {
            sort_back_to_front(instance_scratch, cam_pos);
        }
        let inst_count = instance_scratch.len() / INSTANCE_TEX_WIDTH as usize;
        if let (Some(key), Some(mat), Some(pool), Some(sm), Some(imgs)) = (
            sys.batch_key,
            sys.billboard_material.as_ref(),
            batch_pool.as_deref_mut(),
            soft_materials.as_deref_mut(),
            images.as_deref_mut(),
        ) {
            if sys.was_visible {
                if let Some(vis) = sys_vis.as_deref_mut() {
                    if *vis != Visibility::Hidden {
                        *vis = Visibility::Hidden;
                    }
                } else {
                    commands.entity(entity).try_insert(Visibility::Hidden);
                }
                sys.was_visible = false;
            }
            sys.vert_count = inst_count * 4;
            if inst_count > 0 {
                let entry = pool.entry_or_spawn(
                    key.slot_for(entity),
                    mat,
                    &mut commands,
                    &mut meshes,
                    sm,
                    imgs,
                    entities,
                );
                entry.instances.extend_from_slice(&instance_scratch);
                let drawn_at = sky_scale.map_or(pos_m, |scale| cam_pos + pos_m * scale);
                entry.slow_from = slow_z.then_some((sys.sort_group.unwrap_or(entity), drawn_at));
            }
        } else {
            sys.vert_count = inst_count * 4;
            if inst_count == 0 {
                if sys.was_visible {
                    if let Some(vis) = sys_vis.as_deref_mut() {
                        if *vis != Visibility::Hidden {
                            *vis = Visibility::Hidden;
                        }
                    } else {
                        commands.entity(entity).try_insert(Visibility::Hidden);
                    }
                    sys.was_visible = false;
                }
            } else {
                if let (Some(bm), Some(sm), Some(imgs)) = (
                    sys.billboard_material.as_ref(),
                    soft_materials.as_deref_mut(),
                    images.as_deref_mut(),
                ) {
                    let needed = inst_count.max(64).next_power_of_two();
                    if needed > sys.mesh_cap {
                        sys.mesh_cap = needed;
                        let new_mesh = meshes.add(static_billboard_mesh(needed));
                        sys.mesh = new_mesh.clone();
                        if let Some(m3d) = sys_mesh.as_deref_mut() {
                            m3d.0 = new_mesh;
                        } else {
                            commands.entity(entity).try_insert(Mesh3d(new_mesh));
                        }
                    }
                    if sys.instance_tex.is_none() {
                        let tex = imgs.add(new_instance_image(needed));
                        sys.instance_tex_cap = needed;
                        sys.instance_tex = Some(tex.clone());
                        if let Some(mut mat) = sm.get_mut(bm) {
                            mat.extension.instance_data = Some(tex);
                        }
                    }
                    if let Some(tex_h) = sys.instance_tex.as_ref()
                        && let Some(mut img) = imgs.get_mut(tex_h)
                    {
                        write_instance_image(&mut img, &mut sys.instance_tex_cap, instance_scratch);
                    }
                    // Writing to the material each frame also makes the
                    // renderer read the entity's sort point again.
                    if let Some(mut mat) = sm.get_mut(bm) {
                        mat.extension.instance_count = inst_count as u32;
                    }
                    if let Some(at) = instance_centre(instance_scratch) {
                        place_for_sorting(&mut commands, &mut node_xfs.p2(), entity, at);
                    }
                }
                if !sys.was_visible {
                    if let Some(vis) = sys_vis.as_deref_mut() {
                        if *vis != Visibility::Visible {
                            *vis = Visibility::Visible;
                        }
                    } else {
                        commands.entity(entity).try_insert(Visibility::Visible);
                    }
                    sys.was_visible = true;
                }
            }
        }
    }
    if let Some(pool) = batch_pool.as_deref_mut() {
        let mut stale_keys = Vec::new();
        slow_scratch.clear();
        let cam_back = cam_rot * Vec3::Z;
        let mut nearest_draw = f32::NEG_INFINITY;
        let mut updates: Vec<(
            BatchSlotKey,
            Entity,
            usize,
            Handle<super::SoftParticleMaterial>,
            Handle<Image>,
            bool,
        )> = Vec::new();
        for (&key, entry) in &pool.batches {
            let inst_count = entry.instances.len() / INSTANCE_TEX_WIDTH as usize;
            updates.push((
                key,
                entry.entity,
                inst_count,
                entry.material.clone(),
                entry.instance_tex.clone(),
                entry.was_visible,
            ));
        }
        for (key, b_ent, inst_count, b_mat, b_tex, was_vis) in updates {
            if inst_count == 0 {
                if was_vis {
                    if let Ok(mut vis) = trail_vis.get_mut(b_ent) {
                        if *vis != Visibility::Hidden {
                            *vis = Visibility::Hidden;
                        }
                    } else {
                        commands.entity(b_ent).try_insert(Visibility::Hidden);
                    }
                }
                if let Some(entry) = pool.batches.get_mut(&key) {
                    entry.was_visible = false;
                    entry.idle_frames = entry.idle_frames.saturating_add(1);
                    if entry.idle_frames > 300 {
                        stale_keys.push((key, b_ent));
                    }
                }
            } else {
                let needed = inst_count.max(64).next_power_of_two();
                let need_new_mesh = pool
                    .batches
                    .get(&key)
                    .is_some_and(|entry| needed > entry.mesh_cap);
                if need_new_mesh {
                    let new_mesh = pool.static_mesh(needed, &mut meshes);
                    if let Some(entry) = pool.batches.get_mut(&key) {
                        entry.mesh = new_mesh.clone();
                        entry.mesh_cap = needed;
                    }
                    commands.entity(b_ent).try_insert(Mesh3d(new_mesh));
                }
                if let Some(entry) = pool.batches.get_mut(&key) {
                    if let Some(imgs) = images.as_deref_mut()
                        && let Some(mut img) = imgs.get_mut(&b_tex)
                    {
                        write_instance_image(&mut img, &mut entry.tex_cap, &entry.instances);
                    }
                    // Writing to the material each frame also makes the
                    // renderer read the entity's sort point again.
                    if let Some(sm) = soft_materials.as_deref_mut()
                        && let Some(mut mat) = sm.get_mut(&b_mat)
                    {
                        mat.extension.instance_count = inst_count as u32;
                    }
                    if let Some((min, max)) = instance_bounds(&entry.instances) {
                        let centre = (min + max) * 0.5;
                        if let Some((group, at)) = entry.slow_from {
                            slow_scratch.push(SlowDraw {
                                entity: b_ent,
                                group,
                                draw_order: key.look.draw_order,
                                emitter_distance: at.distance_squared(cam_pos),
                                min,
                                max,
                                group_distance: 0.0,
                                group_depth: 0.0,
                                place: centre,
                            });
                        } else {
                            if !key.look.is_opaque() {
                                let depth = (centre - cam_pos).dot(cam_back);
                                nearest_draw =
                                    nearest_draw.max(depth + draw_order_bias(key.look.draw_order));
                            }
                            place_for_sorting(&mut commands, &mut node_xfs.p2(), b_ent, centre);
                        }
                    }
                    entry.idle_frames = 0;
                    if !entry.was_visible {
                        if let Ok(mut vis) = trail_vis.get_mut(b_ent) {
                            if *vis != Visibility::Visible {
                                *vis = Visibility::Visible;
                            }
                        } else {
                            commands.entity(b_ent).try_insert(Visibility::Visible);
                        }
                        entry.was_visible = true;
                    }
                }
            }
        }
        order_slow_draws(slow_scratch, cam_pos, cam_back, nearest_draw);
        for draw in slow_scratch.iter() {
            place_for_sorting(&mut commands, &mut node_xfs.p2(), draw.entity, draw.place);
        }
        for (key, b_ent) in stale_keys {
            pool.batches.remove(&key);
            commands.entity(b_ent).try_despawn();
        }
    }
    trail_pool.batches.retain(|_, entry| {
        if entry.ribbon.positions.len() < 4 {
            if entry.was_visible {
                if let Ok(mut vis) = trail_vis.get_mut(entry.entity) {
                    if *vis != Visibility::Hidden {
                        *vis = Visibility::Hidden;
                    }
                } else {
                    commands.entity(entry.entity).try_insert(Visibility::Hidden);
                }
                entry.was_visible = false;
            }
            entry.idle_frames = entry.idle_frames.saturating_add(1);
            if entry.idle_frames > 300 {
                commands.entity(entry.entity).try_despawn();
                return false;
            }
        } else {
            entry.idle_frames = 0;
            if let Some(mut mesh) = meshes.get_mut(&entry.mesh) {
                super::lightning::update_strip_mesh(&mut mesh, &entry.ribbon);
                if !entry.was_visible {
                    if let Ok(mut vis) = trail_vis.get_mut(entry.entity) {
                        if *vis != Visibility::Visible {
                            *vis = Visibility::Visible;
                        }
                    } else {
                        commands
                            .entity(entry.entity)
                            .try_insert(Visibility::Visible);
                    }
                    entry.was_visible = true;
                }
            }
        }
        true
    });
    for (tpl, node, group) in spawn_child_systems {
        spawn_from_template(
            &mut commands,
            &tpl,
            node,
            true,
            true,
            None,
            group,
            &mut meshes,
        );
    }
    for csys in stop_child_systems {
        if let Ok((_, mut child_sys, _, _)) = systems.get_mut(csys) {
            child_sys.stopped = true;
        }
    }
    // A nested effect whose system is gone stops, as the client stops it
    // when it destroys the particle.
    for (mut inst, owner) in &mut instances {
        if let Some(mut owner) = owner
            && !owner.stop_sent
            && !systems.contains(owner.system)
        {
            owner.stop_sent = true;
            super::graph::request_stop(&mut inst);
        }
    }
}

/// Updates an entity's pre-allocated ribbon mesh in place, or hides the
/// entity when the ribbon is empty. The `Handle<Mesh>` `AssetId` stays
/// persistent across vertex-count growth and shrinkage.
#[allow(clippy::too_many_arguments)]
fn upload_ribbon(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    entity: Entity,
    vis: Option<&mut Visibility>,
    handle: &Handle<Mesh>,
    vert_count: &mut usize,
    was_visible: &mut bool,
    ribbon: &Ribbon,
) {
    if ribbon.indices.is_empty() {
        if *was_visible {
            if let Some(v) = vis {
                if *v != Visibility::Hidden {
                    *v = Visibility::Hidden;
                }
            } else {
                commands.entity(entity).try_insert(Visibility::Hidden);
            }
            *was_visible = false;
        }
        *vert_count = 0;
        return;
    }
    *vert_count = ribbon.positions.len();
    if let Some(mut mesh) = meshes.get_mut(handle) {
        super::lightning::update_ribbon_mesh(&mut mesh, ribbon);
        if !*was_visible {
            if let Some(v) = vis {
                if *v != Visibility::Visible {
                    *v = Visibility::Visible;
                }
            } else {
                commands.entity(entity).try_insert(Visibility::Visible);
            }
            *was_visible = true;
        }
    }
}

/// Wraps each angle into 0 to 2π.
fn wrap_tau(v: Vec3) -> Vec3 {
    let tau = std::f32::consts::TAU;
    let w = |a: f32| {
        let r = a % tau;
        if r < 0.0 { r + tau } else { r }
    };
    Vec3::new(w(v.x), w(v.y), w(v.z))
}

/// The client's distance scale.
fn distance_scale(p: &ParticleSpec, d: f32) -> f32 {
    let clamp = p.scale_clamp_distance;
    let max = p.max_distance_from_camera;
    let start = clamp.max(p.min_distance_from_camera);
    let mut scale = 1.0;
    if max > 0.0 {
        if d > max {
            scale = 0.0;
        } else if d >= start && max > start {
            let u = (d - start) / (max - start);
            scale = 1.0 + (p.distance_scale_adjustment - 1.0) * u * u;
        }
    }
    if d < clamp {
        (d / clamp).min(scale)
    } else {
        scale
    }
}

/// The client's near and far alpha fade (including planar distance against
/// the emitter's transformed XZ plane when `Orientation::None`).
fn alpha_falloff(p: &ParticleSpec, world_fx: Vec3, base_rot: Quat, cam_fx: Vec3) -> f32 {
    let orient = match p.orientation {
        Orientation::None => OrientationAxis::None,
        Orientation::X => OrientationAxis::X,
        Orientation::Y => OrientationAxis::Y,
        Orientation::Z => OrientationAxis::Z,
        Orientation::Xyz => OrientationAxis::Xyz,
    };
    crate::fx_eval::eval_distance_alpha_falloff(
        world_fx * FX_TO_METRES,
        base_rot,
        orient,
        Some(cam_fx * FX_TO_METRES),
        p.min_distance_from_camera * FX_TO_METRES,
        p.max_distance_from_camera * FX_TO_METRES,
        p.alpha_falloff * FX_TO_METRES,
        p.far_alpha_falloff * FX_TO_METRES,
    )
}

/// The texture rectangle of flipbook frame `k`. `RowSize` frames run across.
fn frame_rect(k: u32, rows: u32, cols: u32) -> (f32, f32, f32, f32) {
    let rows = rows.max(1);
    let cols = cols.max(1);
    let du = 1.0 / rows as f32;
    let dv = 1.0 / cols as f32;
    let u0 = (k % rows) as f32 * du;
    let v0 = (k / rows) as f32 * dv;
    (u0, v0, u0 + du, v0 + dv)
}

/// Selects a 2x2 atlas quadrant from `TextureNumber` (4-bit mask:
/// bit 0 = top-left, bit 1 = bottom-left, bit 2 = top-right, bit 3 = bottom-right),
/// matching the client's 2x2 billboard quadrant selection.
fn quadrant_uv_rect(mask: u32, pick: u32, flip_u: bool) -> (f32, f32, f32, f32) {
    let m = mask & 0x0f;
    if m == 0 {
        return (0.0, 0.0, 1.0, 1.0);
    }
    let mut choices = [0u8; 4];
    let mut n = 0usize;
    for bit in 0..4u8 {
        if (m & (1 << bit)) != 0 {
            choices[n] = bit + 1;
            n += 1;
        }
    }
    let q = choices[(pick as usize) % n];
    let (mut u0, v0, mut u1, v1) = match q {
        1 => (0.0, 0.0, 0.5, 0.5),
        2 => (0.0, 0.5, 0.5, 1.0),
        3 => (0.5, 0.0, 1.0, 0.5),
        4 => (0.5, 0.5, 1.0, 1.0),
        _ => (0.0, 0.0, 1.0, 1.0),
    };
    if flip_u {
        std::mem::swap(&mut u0, &mut u1);
    }
    (u0, v0, u1, v1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn tree(emitter: &[(&str, &str)], particle: &[(&str, &str)]) -> Arc<ParticleTree> {
        let child = ParticleSpec::read(&particle.iter().copied().collect::<BTreeMap<_, _>>());
        let mut e: BTreeMap<&str, &str> = emitter.iter().copied().collect();
        e.insert("EmitSpec", "child.prt");
        Arc::new(ParticleTree {
            path: "e".into(),
            spec: ParticleSpec::read(&e),
            child: Some(Arc::new(ParticleTree {
                path: "c".into(),
                spec: child,
                child: None,
            })),
        })
    }

    fn frame() -> Frame {
        Frame {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// A sun as the skies author it: 316 m from the sky's camera, seen up to
    /// 1,000 m away. The sky it is in is drawn 10 times its own size.
    #[test]
    fn a_skys_sun_keeps_its_authored_distance_limits() {
        let live = |in_sky: bool| {
            let t = tree(
                &[
                    ("ParticleType", "BASIC_EMITTER"),
                    ("EmitFrequency", "120"),
                    ("NumberToEmit", "1"),
                    ("LinkChildren", "true"),
                    ("MaxDistanceFromCamera", "100"),
                ],
                &[
                    ("ParticleType", "BILLBOARD_POINT"),
                    ("LifeSpan", "120"),
                    ("OrientationAxis", "XYZ"),
                    ("Size2D", "9"),
                    ("MaxDistanceFromCamera", "100"),
                ],
            );
            let mut world = World::new();
            world.insert_resource(Time::<()>::default());
            world.insert_resource(Assets::<Mesh>::default());
            let at = Transform::from_xyz(3160.0, 0.0, 0.0).with_scale(Vec3::splat(10.0));
            let marker = world.spawn((at, GlobalTransform::from(at))).id();
            if in_sky {
                world.entity_mut(marker).insert((
                    viewer::skydome::SkysceneFxRoot { scale: 10.0 },
                    InheritedVisibility::VISIBLE,
                ));
            }
            let node = world
                .spawn((
                    Transform::IDENTITY,
                    GlobalTransform::from(at),
                    ChildOf(marker),
                ))
                .id();
            let system = world
                .spawn((
                    Visibility::Hidden,
                    FxParticleSystem {
                        sim: EmitterSim::new(t, f64::NAN, 7, 1.0, [1.0; 4]),
                        node,
                        mesh: Handle::default(),
                        vert_count: 0,
                        model: None,
                        effect: None,
                        billboard_material: None,
                        batch_key: None,
                        instance_tex: None,
                        instance_tex_cap: 0,
                        mesh_cap: 0,
                        chase_target: None,
                        one_shot: false,
                        despawn_node_on_finish: false,
                        parent_system: None,
                        emit_at_death: None,
                        child_emitter: None,
                        child_emitters_live: std::collections::HashMap::new(),
                        live: std::collections::HashMap::new(),
                        trail: None,
                        trail_material: None,
                        trail_batch_key: None,
                        stopped: false,
                        sort_group: None,
                        look: None,
                        weapon: None,
                        swung_by: None,
                        bolt: None,
                        round_quads: 0,
                        draw_order: 0,
                        quad: None,
                        was_visible: false,
                        sky: SkyLink::Unknown,
                    },
                ))
                .id();
            let mut schedule = Schedule::default();
            schedule.add_systems(step_particle_systems);
            let mut run = |world: &mut World| {
                for _ in 0..3 {
                    world
                        .resource_mut::<Time>()
                        .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
                    schedule.run(world);
                }
                let system = world.get::<FxParticleSystem>(system).unwrap();
                (system.particle_count(), system.vert_count)
            };
            let shown = run(&mut world);
            if in_sky {
                // The player walks away under another sky and comes back.
                let left_behind = GlobalTransform::from_xyz(90_000.0, 0.0, 0.0);
                world.entity_mut(marker).insert(InheritedVisibility::HIDDEN);
                world.entity_mut(node).insert(left_behind);
                assert_eq!(run(&mut world).0, 1, "a hidden sky keeps its sun");
                world
                    .entity_mut(marker)
                    .insert(InheritedVisibility::VISIBLE);
                world.entity_mut(node).insert(GlobalTransform::from(at));
                assert_eq!(run(&mut world).0, 1);
            }
            shown
        };
        assert_eq!(live(true), (1, 4), "the sun is alive and drawn");
        assert_eq!(live(false).0, 0, "in the world it is out of range");
    }

    #[test]
    fn a_skys_particles_are_drawn_around_the_camera_at_the_skys_size() {
        let cam = Vec3::new(100.0, 5.0, -40.0);
        let placed = Frame {
            pos: (cam + Vec3::new(3000.0, 0.0, 0.0)) / FX_TO_METRES,
            rot: Quat::IDENTITY,
            scale: Vec3::splat(10.0),
        };
        let own = placed.in_sky(cam / FX_TO_METRES, 10.0);
        assert!((own.pos * FX_TO_METRES - Vec3::new(300.0, 0.0, 0.0)).length() < 1e-2);
        assert!((own.scale - Vec3::ONE).length() < 1e-5);

        let mut texels = vec![
            [300.0, 0.0, 0.0, 0.25],
            [90.0, 0.0, 0.0, 0.5],
            [0.0, 90.0, 0.0, 0.75],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
        ];
        instances_from_sky(&mut texels, cam, 10.0);
        assert_eq!(texels[0], [3100.0, 5.0, -40.0, 0.25]);
        assert_eq!(texels[1], [900.0, 0.0, 0.0, 0.5]);
        assert_eq!(texels[2], [0.0, 900.0, 0.0, 0.75]);
        assert_eq!(texels[3], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(texels[4], [1.0; 4]);
    }

    #[test]
    fn run_up_fills_the_emitter_over_one_lifespan() {
        let t = tree(
            &[
                ("NumberToEmit", "1"),
                ("EmitFrequency", "0.1"),
                ("RunUpCycles", "8"),
            ],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "1.0"),
                ("Size2D", "0.1"),
            ],
        );
        assert!(t.spec.run_up_cycles != 0);
        let mut sim = EmitterSim::new(t, f64::NAN, 1, 1.0, [1.0; 4]);
        sim.run_up(frame());
        // One particle every 0.1 s, each living 1 s: about 10 are alive.
        assert!((8..=11).contains(&sim.live_count()), "{}", sim.live_count());
    }

    #[test]
    fn emits_at_the_update_rate_and_expires_by_lifespan() {
        let t = tree(
            &[("NumberToEmit", "2"), ("EmitFrequency", "0.1")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "0.25"),
                ("Size2D", "0.1"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let mut clock = 0.0;
        for _ in 0..60 {
            clock += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, frame(), Vec3::new(0.0, 0.0, 30.0), false);
        }
        // Two particles every 0.1 s, each living 0.25 s.
        assert!((4..=8).contains(&sim.live_count()), "{}", sim.live_count());
    }

    /// Runs the trails of real abilities' particles and prints what they
    /// draw. Skipped without a SWTOR install.
    #[test]
    fn live_ability_trails_draw() {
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
        let mut fxs: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for abl_name in [
            "abl.jedi_knight.force_leap",
            "abl.jedi_knight.blade_storm",
            "abl.jedi_knight.blade_barrage",
            "abl.jedi_consular.telekinetic_throw",
            "abl.jedi_consular.force_wave",
            "abl.sith_warrior.ravage",
            "abl.trooper.full_auto",
            "abl.trooper.mortar_volley",
            "abl.bounty_hunter.tracer_missile",
            "abl.smuggler.charged_burst",
        ] {
            let Ok(fields) = catalog.fields_by_name(&install, abl_name) else {
                eprintln!("{abl_name}: not in the catalog");
                continue;
            };
            let abl = swtor_combat_data::abilities::Ability::from_record(abl_name, &fields)
                .with_effects(&source);
            for p in
                swtor_combat_data::actions::plays(&install, &catalog, &abl.scripts, &table, None)
            {
                for cmd in &p.effects {
                    fxs.push((cmd.fx.clone(), cmd.params.clone()));
                }
            }
        }
        fxs.sort();
        fxs.dedup();
        let mut trailed = 0;
        for (fx, params) in &fxs {
            let Some(resolved) =
                swtor_combat_data::fx::resolve_with_params(&install, fx, false, params)
            else {
                continue;
            };
            for e in &resolved.emitters {
                let Some(tree) = &e.tree else { continue };
                let Some(c) = tree.child.as_ref().map(|c| &c.spec) else {
                    continue;
                };
                if !c.do_trail || simulated_kind(tree).is_none() {
                    continue;
                }
                let mut sim = EmitterSim::new(tree.clone(), 0.0, 7, e.lifespan_modifier, e.tint)
                    .with_trail_decay_modifier(e.trail_decay_modifier);
                let mut r = Ribbon::default();
                let (mut peak, mut max_a, mut max_len) = (0usize, 0.0f32, 0.0f32);
                let mut clock = 0.0;
                let mut f = frame();
                for _ in 0..90 {
                    clock += 1.0 / 60.0;
                    // The node moves 3 m a second, as a thrown or flying node does.
                    f.pos.z += 0.3 / 60.0;
                    sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), false);
                    sim.draw_trails(clock, &mut r);
                    peak = peak.max(r.positions.len() / 4);
                    for c in &r.colors {
                        max_a = max_a.max(c[3]);
                    }
                    if let (Some(a), Some(b)) = (r.positions.first(), r.positions.last()) {
                        max_len = max_len.max(Vec3::from(*a).distance(Vec3::from(*b)));
                    }
                }
                eprintln!(
                    "{fx} / {}: {} -> {} colour trail textures, trail tex {:?}, decay {:?}, add {} s, secondary {}, modifier {}: peak {peak} quads, longest {max_len:.2} m, alpha {max_a:.2}",
                    e.name,
                    c.name,
                    e.weapon_color_trail_textures.len(),
                    c.trail_texture,
                    c.trail_decay
                        .as_ref()
                        .map(|d| d.read_ranged(0.0, 0.0, 1.0, &mut 1, 0.0)),
                    c.trail_add_rate,
                    c.do_secondary_trail,
                    e.trail_decay_modifier
                );
                trailed += usize::from(peak > 0);
            }
        }
        eprintln!("{trailed} trailed emitters drew");
    }

    #[test]
    fn trails_follow_the_particle_then_fade_after_it_dies() {
        let t = tree(
            &[
                ("NumberToEmit", "1"),
                ("EmitFrequency", "100"),
                ("LinkChildren", "true"),
            ],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("Buoyancy", "1"),
                ("LifeSpan", "1"),
                ("DoTrail", "true"),
                ("TrailDecay", "0.25"),
                ("TrailAddRate", "0"),
                ("TrailVertex1", "(0.01,0,0)"),
                ("TrailVertex2", "(-0.01,0,0)"),
                ("TrailColor1", "#1,0,0,0"),
                ("TrailColor2", "#1,0,0,0"),
                ("TrailColor3", "#0,0,1,1"),
                ("TrailColor4", "#0,0,1,1"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let mut r = Ribbon::default();
        let mut clock = 0.0;
        let mut f = frame();
        for _ in 0..30 {
            clock += 1.0 / 60.0;
            f.pos.z += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), false);
        }
        sim.draw_trails(clock, &mut r);
        // The trail keeps the last 0.25 s of points, about 15 pairs, plus the
        // head pair at the particle.
        let pairs = r.positions.len() / 4 + 1;
        assert!((14..=19).contains(&pairs), "{pairs} pairs");
        // The head is at the particle and coloured TrailColor3; the tail has
        // faded toward TrailColor1.
        let head = r.colors[r.colors.len() - 1];
        assert!(head[2] > 0.99 && head[0] < 0.01, "{head:?}");
        let tail = r.colors[0];
        assert!(tail[0] > 0.5 && tail[3] < 0.5, "{tail:?}");
        let last = Vec3::from(r.positions[r.positions.len() - 2]);
        assert!(
            (last.z - f.pos.z * FX_TO_METRES).abs() < 1e-3 && (last.x - 0.1).abs() < 1e-3,
            "{last:?}"
        );
        // The particle dies at 1 s. Its trail stays behind, fading, until its
        // points expire (0.25 s) or 1.5 s pass, whichever is first.
        while clock < 1.08 {
            clock += 1.0 / 60.0;
            f.pos.z += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), true);
        }
        assert_eq!(sim.live_count(), 0);
        assert!(sim.busy());
        while clock < 2.7 {
            clock += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), true);
        }
        assert!(!sim.busy());
    }

    #[test]
    fn stationary_live_particle_trail_expires_completely_after_decay() {
        let t = tree(
            &[
                ("NumberToEmit", "1"),
                ("EmitFrequency", "100"),
                ("LinkChildren", "true"),
            ],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("Buoyancy", "1"),
                ("LifeSpan", "0"),
                ("DoTrail", "true"),
                ("TrailDecay", "0.25"),
                ("TrailAddRate", "0"),
                ("TrailVertex1", "(0.01,0,0)"),
                ("TrailVertex2", "(-0.01,0,0)"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let mut r = Ribbon::default();
        let mut clock = 0.0;
        let mut f = frame();
        // Move the live particle (e.g. a lightsaber blade swinging).
        for _ in 0..20 {
            clock += 1.0 / 60.0;
            f.pos.z += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), false);
        }
        sim.draw_trails(clock, &mut r);
        assert!(!r.positions.is_empty(), "moving trail should draw");

        // Stop moving while the particle stays alive past TrailDecay (0.25 s).
        for _ in 0..30 {
            clock += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, f, Vec3::new(0.0, 0.0, 30.0), false);
        }
        let mut r_after = Ribbon::default();
        sim.draw_trails(clock, &mut r_after);
        assert!(
            r_after.positions.is_empty(),
            "stationary live trail must expire completely instead of lingering: {} verts",
            r_after.positions.len()
        );
    }

    #[test]
    fn a_lifespan_of_zero_never_expires() {
        // A buoyancy of 1 floats, so the particle stays near the camera.
        let t = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "100")],
            &[("ParticleType", "BILLBOARD_POINT"), ("Buoyancy", "1")],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let mut clock = 0.0;
        for _ in 0..600 {
            clock += 1.0 / 60.0;
            sim.update(1.0 / 60.0, clock, frame(), Vec3::new(0.0, 0.0, 30.0), false);
        }
        assert_eq!(sim.live_count(), 1);
    }

    #[test]
    fn quads_are_twice_the_size_wide() {
        let t = tree(
            &[],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("Size2D", "0.1"),
                ("LifeSpan", "1"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        sim.update(0.05, 0.05, frame(), Vec3::new(0.0, 0.0, 30.0), false);
        let mut r = Ribbon::default();
        sim.draw(
            0.05,
            0.05,
            frame(),
            Vec3::new(0.0, 0.0, 30.0),
            Quat::IDENTITY,
            &mut r,
        );
        // The first step emits once on start and once in the step loop.
        assert_eq!(r.positions.len(), 8);
        let width = r.positions[1][0] - r.positions[0][0];
        // Size 0.1 effect units is a half-width of 1 metre.
        assert!((width - 2.0).abs() < 1e-4, "{width}");
    }
    /// Runs the emitters of real abilities through the particle simulation
    /// and prints what each one draws. It does nothing when no SWTOR install
    /// is found.
    #[test]
    fn live_ability_emitters_draw_particles() {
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
        let mut fxs: Vec<(String, Vec<(String, String)>)> = vec![(
            "abilities/sith_inquisitor/si_electrocute_target_01".into(),
            Vec::new(),
        )];
        for abl_name in [
            "abl.sith_inquisitor.force_storm",
            "abl.sith_inquisitor.force_barrier",
            "abl.jedi_knight.saber_ward",
            "abl.jedi_consular.disturbance",
            "abl.sith_warrior.saber_ward",
        ] {
            let Ok(fields) = catalog.fields_by_name(&install, abl_name) else {
                eprintln!("{abl_name}: not in the catalog");
                continue;
            };
            let abl = swtor_combat_data::abilities::Ability::from_record(abl_name, &fields)
                .with_effects(&source);
            for p in
                swtor_combat_data::actions::plays(&install, &catalog, &abl.scripts, &table, None)
            {
                for cmd in &p.effects {
                    fxs.push((cmd.fx.clone(), cmd.params.clone()));
                }
            }
        }
        let mut drawn = 0;
        for (fx, params) in &fxs {
            let Some(resolved) =
                swtor_combat_data::fx::resolve_with_params(&install, fx, false, params)
            else {
                eprintln!("{fx}: does not resolve");
                continue;
            };
            for e in &resolved.emitters {
                let Some(tree) = &e.tree else {
                    eprintln!("{fx} / {}: no particle file", e.name);
                    continue;
                };
                let kind = tree
                    .child
                    .as_ref()
                    .map(|c| format!("{:?}", c.spec.particle_type));
                match simulated_kind(tree) {
                    Some(ParticleKind::Billboard) => {}
                    Some(ParticleKind::Model) => {
                        let mut sim =
                            EmitterSim::new(tree.clone(), 0.0, 7, e.lifespan_modifier, e.tint);
                        let mut out = Vec::new();
                        let (mut peak, mut clock) = (0usize, 0.0);
                        for _ in 0..120 {
                            clock += 1.0 / 60.0;
                            sim.update(
                                1.0 / 60.0,
                                clock,
                                frame(),
                                Vec3::new(0.0, 0.0, 30.0),
                                false,
                            );
                            sim.models(clock, frame(), Vec3::new(0.0, 0.0, 30.0), &mut out);
                            peak = peak.max(out.len());
                        }
                        eprintln!(
                            "{fx} / {}: {} -> model particles, peak {peak}, {} materials",
                            e.name,
                            tree.path,
                            e.particle_model_materials.len()
                        );
                        drawn += usize::from(peak > 0);
                        continue;
                    }
                    Some(ParticleKind::Effect) | Some(ParticleKind::ChildEmitter) => {
                        let mut sim =
                            EmitterSim::new(tree.clone(), 0.0, 7, e.lifespan_modifier, e.tint);
                        let (mut born, mut clock) = (0usize, 0.0);
                        for _ in 0..120 {
                            clock += 1.0 / 60.0;
                            sim.update(
                                1.0 / 60.0,
                                clock,
                                frame(),
                                Vec3::new(0.0, 0.0, 30.0),
                                false,
                            );
                            born += sim.take_events().0.len();
                        }
                        eprintln!(
                            "{fx} / {}: {} -> nested effect started {born} times, resolved {}",
                            e.name,
                            tree.path,
                            e.particle_fx.is_some()
                        );
                        continue;
                    }
                    None => {
                        eprintln!(
                            "{fx} / {}: {} -> {kind:?}, not simulated",
                            e.name, tree.path
                        );
                        continue;
                    }
                }
                let mut sim = EmitterSim::new(tree.clone(), 0.0, 7, e.lifespan_modifier, e.tint);
                let mut r = Ribbon::default();
                let (mut peak, mut max_w, mut max_a) = (0usize, 0.0f32, 0.0f32);
                let mut clock = 0.0;
                for _ in 0..120 {
                    clock += 1.0 / 60.0;
                    sim.update(1.0 / 60.0, clock, frame(), Vec3::new(0.0, 0.0, 30.0), false);
                    sim.draw(
                        1.0 / 60.0,
                        clock,
                        frame(),
                        Vec3::new(0.0, 0.0, 30.0),
                        Quat::IDENTITY,
                        &mut r,
                    );
                    peak = peak.max(r.positions.len() / 4);
                    for q in r.positions.chunks(4) {
                        max_w = max_w.max(Vec3::from(q[0]).distance(Vec3::from(q[1])));
                    }
                    for c in &r.colors {
                        max_a = max_a.max(c[3]);
                    }
                }
                let c = &tree.child.as_ref().unwrap().spec;
                eprintln!(
                    "{fx} / {}: {} -> {}: peak {peak} quads, widest {max_w:.2} m, alpha {max_a:.2}, tex {:?}, orient {:?}, lieflat {}",
                    e.name, tree.path, c.name, c.texture, c.orientation, c.lie_flat
                );
                if peak > 0 {
                    drawn += 1;
                }
            }
        }
        assert!(drawn > 0, "no emitter drew a particle");
    }

    #[test]
    fn non_facing_orientation_none_draws_in_local_space() {
        use fmt_swtor::fxparam::ScalarParam;
        use fmt_swtor::fxparticle::ParticleType;
        use fmt_swtor::fxspec::Range;

        let mut child = ParticleSpec::default();
        child.particle_type = ParticleType::BillboardPoint;
        child.life_span = Some(ScalarParam::Value(Range::fixed(1.0)));
        child.size_2d = Some(ScalarParam::Value(Range::fixed(0.1)));
        child.orientation = Orientation::None;

        let mut root = ParticleSpec::default();
        root.particle_type = ParticleType::BasicEmitter;
        root.emit_frequency = Some(ScalarParam::Value(Range::fixed(10.0)));
        root.number_to_emit = 1;
        root.link_children = true;

        let tree = Arc::new(ParticleTree {
            path: "test_non_facing".to_string(),
            spec: root,
            child: Some(Arc::new(ParticleTree {
                path: "test_non_facing_p".to_string(),
                spec: child,
                child: None,
            })),
        });

        let mut sim = EmitterSim::new(tree, 0.0, 1, 1.0, [1.0; 4]).with_facing(false);
        let f = Frame {
            pos: Vec3::ZERO,
            rot: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            scale: Vec3::ONE,
        };
        sim.update(0.1, 0.1, f, Vec3::new(0.0, 0.0, 5.0), false);

        let mut r1 = Ribbon::default();
        sim.draw(
            0.1,
            0.1,
            f,
            Vec3::new(0.0, 0.0, 5.0),
            Quat::IDENTITY,
            &mut r1,
        );
        let mut r2 = Ribbon::default();
        sim.draw(
            0.1,
            0.1,
            f,
            Vec3::new(0.0, 5.0, 0.0),
            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            &mut r2,
        );
        assert_eq!(r1.positions.len(), 4);
        assert_eq!(
            r1.positions, r2.positions,
            "non-facing quads must stay in emitter local space regardless of camera rotation"
        );
    }

    #[test]
    fn non_facing_orientation_xyz_billboards_to_camera() {
        use fmt_swtor::fxparam::ScalarParam;
        use fmt_swtor::fxparticle::ParticleType;
        use fmt_swtor::fxspec::Range;

        let mut child = ParticleSpec::default();
        child.particle_type = ParticleType::BillboardPoint;
        child.life_span = Some(ScalarParam::Value(Range::fixed(1.0)));
        child.size_2d = Some(ScalarParam::Value(Range::fixed(0.1)));
        child.orientation = Orientation::Xyz;

        let mut root = ParticleSpec::default();
        root.particle_type = ParticleType::BasicEmitter;
        root.emit_frequency = Some(ScalarParam::Value(Range::fixed(10.0)));
        root.number_to_emit = 1;
        root.link_children = true;

        let tree = Arc::new(ParticleTree {
            path: "test_xyz_non_facing".to_string(),
            spec: root,
            child: Some(Arc::new(ParticleTree {
                path: "test_xyz_non_facing_p".to_string(),
                spec: child,
                child: None,
            })),
        });

        let mut sim = EmitterSim::new(tree, 0.0, 1, 1.0, [1.0; 4]).with_facing(false);
        let f = Frame {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        sim.update(0.1, 0.1, f, Vec3::new(0.0, 0.0, 5.0), false);

        let mut r1 = Ribbon::default();
        sim.draw(
            0.1,
            0.1,
            f,
            Vec3::new(0.0, 0.0, 5.0),
            Quat::IDENTITY,
            &mut r1,
        );
        let mut r2 = Ribbon::default();
        sim.draw(
            0.1,
            0.1,
            f,
            Vec3::new(5.0, 0.0, 0.0),
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            &mut r2,
        );
        assert_eq!(r1.positions.len(), 4);
        assert_ne!(
            r1.positions, r2.positions,
            "Orientation::Xyz quads must billboard toward the camera even when _fxFacing=false"
        );
    }

    fn make_test_ribbon(vertex_count: usize) -> Ribbon {
        let mut r = Ribbon::default();
        for i in 0..vertex_count {
            r.positions.push([i as f32 * 0.1, 0.5, 0.0]);
            r.normals.push([0.0, 1.0, 0.0]);
            r.uvs.push([0.0, 1.0]);
            r.colors.push([1.0, 0.5, 0.25, 1.0]);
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
    fn upload_ribbon_preserves_asset_id_across_growth_and_shrink() {
        use bevy::ecs::system::SystemState;
        use bevy::mesh::{Indices, VertexAttributeValues};

        let mut world = World::new();
        world.insert_resource(Assets::<Mesh>::default());
        let handle = world
            .resource_mut::<Assets<Mesh>>()
            .add(super::super::lightning::empty_ribbon_mesh());
        let initial_id = handle.id();
        let ent = world
            .spawn((Mesh3d(handle.clone()), Visibility::Hidden))
            .id();
        let mut vert_count = 0usize;
        let mut was_visible = false;

        let mut state: SystemState<(Commands, ResMut<Assets<Mesh>>, Query<&mut Visibility>)> =
            SystemState::new(&mut world);
        for count in [0usize, 32, 16, 64] {
            let ribbon = make_test_ribbon(count);
            {
                let (mut commands, mut meshes, mut vis_q) = state.get_mut(&mut world).unwrap();
                let mut vis = vis_q.get_mut(ent).ok();
                upload_ribbon(
                    &mut commands,
                    &mut meshes,
                    ent,
                    vis.as_deref_mut(),
                    &handle,
                    &mut vert_count,
                    &mut was_visible,
                    &ribbon,
                );
            }
            state.apply(&mut world);

            assert_eq!(handle.id(), initial_id);
            let meshes = world.resource::<Assets<Mesh>>();
            let mesh = meshes.get(&handle).expect("ribbon mesh exists");
            let Some(VertexAttributeValues::Float32x3(pos)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("missing positions");
            };
            let Some(Indices::U32(idx)) = mesh.indices() else {
                panic!("missing indices");
            };
            assert!(pos.len() >= count.max(3));
            assert_eq!(idx.len() % 3, 0);
            assert!(idx.iter().all(|&i| (i as usize) < pos.len()));
        }
    }

    #[test]
    fn model_particle_material_pool_bounds_assets_and_isolates_colors() {
        use fmt_swtor::fxparticle::ParticleType;

        let t = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "0.06")],
            &[
                ("ParticleType", "GRANNY"),
                ("LifeSpan", "0.16"),
                ("DiffuseColor", "[0.0:#1,0,0,1:L][1.0:#0,0,1,0.2:L]O"),
            ],
        );

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());

        let node_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
            .id();
        let mesh_handle = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(0.1, 0.1, 0.1)));
        let sys_mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(super::super::lightning::empty_ribbon_mesh());
        let template = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());

        assert_eq!(
            ParticleKind::of(&t),
            Some(ParticleKind::Model),
            "test fixture must resolve to ParticleKind::Model"
        );
        assert_eq!(
            t.child.as_ref().unwrap().spec.particle_type,
            ParticleType::Granny
        );

        let sys_ent = world
            .spawn((
                Mesh3d(sys_mesh.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
                FxParticleSystem {
                    sim: EmitterSim::new(t, f64::NAN, 7, 1.0, [1.0; 4]),
                    node: node_ent,
                    mesh: sys_mesh,
                    vert_count: 0,
                    model: Some(ModelParts {
                        slots: vec![ModelMeshSlot {
                            mesh: mesh_handle,
                            template: template.clone(),
                            linear_tint: true,
                            batch_entity: None,
                            batch_mesh: None,
                            was_visible: false,
                            active_count: 0,
                        }],
                    }),
                    effect: None,
                    billboard_material: None,
                    batch_key: None,
                    instance_tex: None,
                    instance_tex_cap: 0,
                    mesh_cap: 0,
                    chase_target: None,
                    one_shot: false,
                    despawn_node_on_finish: false,
                    parent_system: None,
                    emit_at_death: None,
                    child_emitter: None,
                    child_emitters_live: std::collections::HashMap::new(),
                    live: std::collections::HashMap::new(),
                    trail: None,
                    trail_material: None,
                    trail_batch_key: None,
                    stopped: false,
                    sort_group: None,
                    look: None,
                    weapon: None,
                    swung_by: None,
                    bolt: None,
                    round_quads: 0,
                    draw_order: 0,
                    quad: None,
                    was_visible: false,
                    sky: SkyLink::Unknown,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);

        let mut peak_live = 0usize;
        let mut total_born = 0usize;
        let mut prev_ids = std::collections::HashSet::new();
        let mut saw_distinct_concurrent_colors = false;

        for _ in 0..150 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
            schedule.run(&mut world);

            let sys = world
                .get::<FxParticleSystem>(sys_ent)
                .expect("particle system alive");
            for part in &sys.sim.parts {
                if prev_ids.insert(part.id) {
                    total_born += 1;
                }
            }
            peak_live = peak_live.max(sys.sim.parts.len());

            if sys.sim.parts.len() >= 2
                && let Some(slot) = sys.model.as_ref().and_then(|m| m.slots.first())
                && slot.active_count >= 2
                && let Some(bm) = &slot.batch_mesh
                && let Some(mesh) = world.resource::<Assets<Mesh>>().get(bm)
                && let Some(bevy::mesh::VertexAttributeValues::Float32x4(cols)) =
                    mesh.attribute(Mesh::ATTRIBUTE_COLOR)
            {
                let first = cols[0];
                if cols.iter().any(|&c| (c[0] - first[0]).abs() > 1e-4) {
                    saw_distinct_concurrent_colors = true;
                }
            }
        }

        let mat_count = world.resource::<Assets<StandardMaterial>>().len();
        assert!(
            total_born >= 25,
            "expected >= 25 particles spawned over 2.5s, got {total_born}"
        );
        assert!(
            (2..=6).contains(&peak_live),
            "unexpected peak_live={peak_live}"
        );
        assert_eq!(
            mat_count, 1,
            "ParticleKind::Model must reuse the single template material instead of cloning per tint (mat_count={mat_count})"
        );
        assert!(
            saw_distinct_concurrent_colors,
            "batched model mesh must preserve distinct per-instance vertex colors"
        );
        let slot = world
            .get::<FxParticleSystem>(sys_ent)
            .unwrap()
            .model
            .as_ref()
            .unwrap()
            .slots[0]
            .clone();
        let batch_ent = slot.batch_entity.expect("batched entity spawned");
        assert_eq!(
            world
                .get::<MeshMaterial3d<StandardMaterial>>(batch_ent)
                .unwrap()
                .0
                .id(),
            template.id(),
            "batched model entity must keep the template material handle so animated VFX registrations remain active"
        );
    }

    #[test]
    fn billboard_emitters_sharing_material_batch_into_single_pooled_mesh() {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(FxBillboardBatchPool::default());

        let mut images = Assets::<Image>::default();
        let mut soft = Assets::<super::super::SoftParticleMaterial>::default();
        let img = images.add(Image::default());
        let mut cache = super::super::FxTextureCache::default();
        let t = tree(
            &[("NumberToEmit", "2"), ("EmitFrequency", "0.05")],
            &[("LifeSpan", "1.0"), ("Size", "1.0")],
        );
        let p = &t.child.as_ref().unwrap().spec;
        let (mat1, key1) = billboard_material_for(
            p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            img.clone(),
            None,
            &mut cache,
            &mut images,
            &mut soft,
        );
        let (mat2, key2) = billboard_material_for(
            p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            img,
            None,
            &mut cache,
            &mut images,
            &mut soft,
        );
        world.insert_resource(images);
        world.insert_resource(soft);
        assert_eq!(key1, key2);
        assert!(key1.is_some());
        assert_eq!(
            mat1.id(),
            mat2.id(),
            "identical billboard specs must share one SoftParticleMaterial"
        );
        assert_eq!(
            world
                .resource::<Assets<super::super::SoftParticleMaterial>>()
                .len(),
            1
        );

        let node_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
            .id();
        let mut sys_ents = Vec::new();
        for i in 0..5u32 {
            let sys_mesh = world
                .resource_mut::<Assets<Mesh>>()
                .add(super::super::lightning::empty_ribbon_mesh());
            let e = world
                .spawn((
                    Mesh3d(sys_mesh.clone()),
                    MeshMaterial3d(mat1.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    FxParticleSystem {
                        sim: EmitterSim::new(t.clone(), f64::NAN, i + 1, 1.0, [1.0; 4]),
                        node: node_ent,
                        mesh: sys_mesh,
                        vert_count: 0,
                        model: None,
                        effect: None,
                        billboard_material: Some(mat1.clone()),
                        batch_key: key1,
                        instance_tex: None,
                        instance_tex_cap: 0,
                        mesh_cap: 0,
                        chase_target: None,
                        one_shot: false,
                        despawn_node_on_finish: false,
                        parent_system: None,
                        emit_at_death: None,
                        child_emitter: None,
                        child_emitters_live: std::collections::HashMap::new(),
                        live: std::collections::HashMap::new(),
                        trail: None,
                        trail_material: None,
                        trail_batch_key: None,
                        stopped: false,
                        sort_group: None,
                        look: None,
                        weapon: None,
                        swung_by: None,
                        bolt: None,
                        round_quads: 0,
                        draw_order: 0,
                        quad: None,
                        was_visible: false,
                        sky: SkyLink::Unknown,
                    },
                ))
                .id();
            sys_ents.push(e);
        }

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);
        for _ in 0..3 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }

        let pool = world.resource::<FxBillboardBatchPool>();
        assert_eq!(
            pool.batch_count(),
            1,
            "5 identical billboard emitters must share 1 pooled batch mesh"
        );
        let batch = pool.batches.values().next().unwrap();
        let total_emitter_verts: usize = sys_ents
            .iter()
            .map(|&e| world.get::<FxParticleSystem>(e).unwrap().vert_count)
            .sum();
        assert!(
            total_emitter_verts >= 40,
            "expected >= 40 vertices across 5 emitters, got {total_emitter_verts}"
        );
        assert_eq!(
            (batch.instances.len() / INSTANCE_TEX_WIDTH as usize) * 4,
            total_emitter_verts
        );
        assert_eq!(
            world.get::<Visibility>(batch.entity),
            Some(&Visibility::Visible)
        );
        for &e in &sys_ents {
            assert_eq!(world.get::<Visibility>(e), Some(&Visibility::Hidden));
        }
    }

    #[test]
    fn despawned_billboard_batch_entity_is_respawned_and_visible() {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(FxBillboardBatchPool::default());

        let mut images = Assets::<Image>::default();
        let mut soft = Assets::<super::super::SoftParticleMaterial>::default();
        let img = images.add(Image::default());
        let mut cache = super::super::FxTextureCache::default();
        let t = tree(
            &[("NumberToEmit", "2"), ("EmitFrequency", "0.05")],
            &[("LifeSpan", "1.0"), ("Size", "1.0")],
        );
        let p = &t.child.as_ref().unwrap().spec;
        let (mat, key) = billboard_material_for(
            p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            img,
            None,
            &mut cache,
            &mut images,
            &mut soft,
        );
        world.insert_resource(images);
        world.insert_resource(soft);

        let node_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
            .id();
        let sys_mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(super::super::lightning::empty_ribbon_mesh());
        world.spawn((
            Mesh3d(sys_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::IDENTITY,
            Visibility::Hidden,
            FxParticleSystem {
                sim: EmitterSim::new(t, f64::NAN, 1, 1.0, [1.0; 4]),
                node: node_ent,
                mesh: sys_mesh,
                vert_count: 0,
                model: None,
                effect: None,
                billboard_material: Some(mat),
                batch_key: key,
                instance_tex: None,
                instance_tex_cap: 0,
                mesh_cap: 0,
                chase_target: None,
                one_shot: false,
                despawn_node_on_finish: false,
                parent_system: None,
                emit_at_death: None,
                child_emitter: None,
                child_emitters_live: std::collections::HashMap::new(),
                live: std::collections::HashMap::new(),
                trail: None,
                trail_material: None,
                trail_batch_key: None,
                stopped: false,
                sort_group: None,
                look: None,
                weapon: None,
                swung_by: None,
                bolt: None,
                round_quads: 0,
                draw_order: 0,
                quad: None,
                was_visible: false,
                sky: SkyLink::Unknown,
            },
        ));

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);
        for _ in 0..2 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }

        let old_entity = world
            .resource::<FxBillboardBatchPool>()
            .batches
            .values()
            .next()
            .expect("batch entity spawned")
            .entity;
        assert_eq!(
            world.get::<Visibility>(old_entity),
            Some(&Visibility::Visible)
        );

        // Simulate area switch or external despawn of the pooled batch entity.
        assert!(world.despawn(old_entity));

        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        let pool = world.resource::<FxBillboardBatchPool>();
        assert_eq!(pool.batch_count(), 1);
        let new_entity = pool.batches.values().next().unwrap().entity;
        assert_ne!(new_entity, old_entity);
        assert!(world.get_entity(new_entity).is_ok());
        assert_eq!(
            world.get::<Visibility>(new_entity),
            Some(&Visibility::Visible)
        );
    }

    #[test]
    fn orientation_none_lie_flat_lies_on_xz_while_xyz_faces_camera() {
        use fmt_swtor::fxparam::ScalarParam;
        use fmt_swtor::fxparticle::ParticleType;
        use fmt_swtor::fxspec::Range;

        let make_tree = |orientation: Orientation, lie_flat: bool| {
            let mut child = ParticleSpec::default();
            child.particle_type = ParticleType::BillboardPoint;
            child.life_span = Some(ScalarParam::Value(Range::fixed(1.0)));
            child.size_2d = Some(ScalarParam::Value(Range::fixed(0.1)));
            child.orientation = orientation;
            child.lie_flat = lie_flat;

            let mut root = ParticleSpec::default();
            root.particle_type = ParticleType::BasicEmitter;
            root.emit_frequency = Some(ScalarParam::Value(Range::fixed(10.0)));
            root.number_to_emit = 1;
            root.link_children = true;

            Arc::new(ParticleTree {
                path: "test_orient".to_string(),
                spec: root,
                child: Some(Arc::new(ParticleTree {
                    path: "test_orient_p".to_string(),
                    spec: child,
                    child: None,
                })),
            })
        };

        let f = Frame {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let cam_pos = Vec3::new(0.0, 2.0, 5.0);
        let cam_rot = Transform::from_translation(cam_pos)
            .looking_at(Vec3::ZERO, Vec3::Y)
            .rotation;

        // Orientation::None + LieFlat lays quad flat in a horizontal XZ plane (all Y equal).
        let mut sim_flat =
            EmitterSim::new(make_tree(Orientation::None, true), 0.0, 1, 1.0, [1.0; 4]);
        sim_flat.update(0.1, 0.1, f, cam_pos, false);
        let mut r_flat = Ribbon::default();
        sim_flat.draw(0.1, 0.1, f, cam_pos, cam_rot, &mut r_flat);
        assert_eq!(r_flat.positions.len(), 4);
        let y0 = r_flat.positions[0][1];
        assert!(
            r_flat.positions.iter().all(|p| (p[1] - y0).abs() < 1e-5),
            "Orientation::None + LieFlat must lie on a horizontal XZ plane: {:?}",
            r_flat.positions
        );

        // Orientation::Xyz faces the camera (quad vertices vary in Y when camera is tilted).
        let mut sim_cam =
            EmitterSim::new(make_tree(Orientation::Xyz, false), 0.0, 1, 1.0, [1.0; 4]);
        sim_cam.update(0.1, 0.1, f, cam_pos, false);
        let mut r_cam = Ribbon::default();
        sim_cam.draw(0.1, 0.1, f, cam_pos, cam_rot, &mut r_cam);
        assert_eq!(r_cam.positions.len(), 4);
        let max_y = r_cam
            .positions
            .iter()
            .map(|p| p[1].abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_y > 0.1,
            "Orientation::Xyz must face camera with non-zero Y extent: {:?}",
            r_cam.positions
        );
    }

    #[test]
    fn trail_material_forces_additive_alpha_blend() {
        let mut p = ParticleSpec::default();
        p.source_blend = 5; // D3DBLEND_SRCALPHA
        p.dest_blend = 6; // D3DBLEND_INVSRCALPHA
        p.do_trail = true;

        let mut cache = super::super::FxTextureCache::default();
        let mut images = Assets::<Image>::default();
        let mut soft_materials = Assets::<super::super::SoftParticleMaterial>::default();

        let (bb_handle, _) = billboard_material_for(
            &p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            Handle::default(),
            None,
            &mut cache,
            &mut images,
            &mut soft_materials,
        );
        let (trail_handle, _) = billboard_material_for(
            &p,
            Some((5, 2)),
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            Handle::default(),
            None,
            &mut cache,
            &mut images,
            &mut soft_materials,
        );

        let bb_mat = soft_materials.get(&bb_handle).expect("billboard material");
        assert_eq!(bb_mat.base.alpha_mode, AlphaMode::Blend);
        assert_eq!(bb_mat.extension.source_blend, 5);
        assert_eq!(bb_mat.extension.dest_blend, 6);
        assert_eq!(bb_mat.extension.is_additive, 0);

        let trail_mat = soft_materials.get(&trail_handle).expect("trail material");
        assert_eq!(trail_mat.base.alpha_mode, AlphaMode::Add);
        assert_eq!(trail_mat.extension.source_blend, 5);
        assert_eq!(trail_mat.extension.dest_blend, 2);
        assert_eq!(trail_mat.extension.is_additive, 2);
    }

    #[test]
    fn texture_number_selects_2x2_quadrant_uvs() {
        assert_eq!(quadrant_uv_rect(0, 0, false), (0.0, 0.0, 1.0, 1.0));
        for pick in 0..4 {
            let (u0, v0, u1, v1) = quadrant_uv_rect(15, pick, false);
            assert!((u1 - u0 - 0.5).abs() < 1e-6);
            assert!((v1 - v0 - 0.5).abs() < 1e-6);
        }
        for pick in 0..4 {
            let (u0, v0, u1, v1) = quadrant_uv_rect(10, pick, true);
            assert!((u0 - u1).abs() - 0.5 < 1e-6);
            assert!((v0 - 0.5).abs() < 1e-6 && (v1 - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn draw_order_depth_bias_sorts_core_in_front_of_glow() {
        let p = ParticleSpec::default();
        let mut cache = super::super::FxTextureCache::default();
        let mut images = Assets::<Image>::default();
        let mut soft_materials = Assets::<super::super::SoftParticleMaterial>::default();

        let (core, _) = billboard_material_for(
            &p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            false,
            Handle::default(),
            None,
            &mut cache,
            &mut images,
            &mut soft_materials,
        );
        let (glow, _) = billboard_material_for(
            &p,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            1,
            false,
            Handle::default(),
            None,
            &mut cache,
            &mut images,
            &mut soft_materials,
        );

        let core_bias = soft_materials.get(&core).unwrap().base.depth_bias;
        let glow_bias = soft_materials.get(&glow).unwrap().base.depth_bias;
        assert!(
            core_bias > glow_bias && (core_bias - glow_bias) >= 0.04,
            "saber core (draw_order=0, bias={core_bias}) must sort on top of glow (draw_order=1, bias={glow_bias})"
        );
    }

    #[test]
    fn emitter_lifespan_stops_new_emissions_while_existing_particles_finish() {
        let t = tree(
            &[
                ("NumberToEmit", "1"),
                ("EmitFrequency", "0.1"),
                ("LifeSpan", "0.25"),
            ],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "1.0"),
                ("Size2D", "1"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        for step in 1..=6 {
            sim.update(0.1, f64::from(step) * 0.1, frame(), Vec3::Z * 10.0, false);
        }
        let limited = sim.live_count();
        assert_eq!(limited, 2);

        // Without an emitter LifeSpan, the same emitter keeps spawning past 0.25s.
        let inf = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "0.1")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "1.0"),
                ("Size2D", "1"),
            ],
        );
        let mut sim_inf = EmitterSim::new(inf, 0.0, 1, 1.0, [1.0; 4]);
        for step in 1..=6 {
            sim_inf.update(0.1, f64::from(step) * 0.1, frame(), Vec3::Z * 10.0, false);
        }
        assert!(sim_inf.live_count() > limited);
    }

    #[test]
    fn pivot_offset_subtracts_pivot_so_negative_v_pivot_extends_upward() {
        let t = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "4"),
                ("OrientationAxis", "NONE"),
                ("Size2D", "0.1"),
                ("XScale2D", "0.1"),
                ("YScale2D", "0.5"),
                ("VPivotOffset", "-0.82"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let rot = Quat::from_rotation_arc(Vec3::Y, axis);
        let f = Frame {
            pos: Vec3::ZERO,
            rot,
            scale: Vec3::ONE,
        };
        sim.update(0.1, 0.1, f, Vec3::new(0.0, 2.0, 10.0), false);
        let mut r = Ribbon::default();
        sim.draw(
            0.1,
            0.1,
            f,
            Vec3::new(0.0, 2.0, 10.0),
            Quat::IDENTITY,
            &mut r,
        );
        assert_eq!(r.positions.len(), 4);
        // h = 0.1 * 0.5 * 10 = 0.5 m; (cy - pv) spans [-0.18, +1.82] along +axis (+Z).
        let min_z = r
            .positions
            .iter()
            .map(|p| p[2])
            .fold(f32::INFINITY, f32::min);
        let max_z = r
            .positions
            .iter()
            .map(|p| p[2])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((min_z - (-0.09)).abs() < 1e-4, "min_z={min_z}");
        assert!((max_z - 0.91).abs() < 1e-4, "max_z={max_z}");
    }

    #[test]
    fn alpha_ref_uses_emitter_lifespan_samples_emitter_span() {
        let mut e_map: BTreeMap<&str, &str> = [
            ("EmitSpec", "child.prt"),
            ("NumberToEmit", "1"),
            ("EmitFrequency", "1"),
            ("LifeSpan", "4.0"),
        ]
        .into_iter()
        .collect();
        let p_once = ParticleSpec::read(
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "10.0"),
                ("Size2D", "0.1"),
                ("AlphaRefUsesEmitterLifeSpan", "true"),
                ("AlphaTestReference", "[0.0:0.1:L][1.0:0.9:L]O"),
            ]
            .into_iter()
            .collect(),
        );
        let tree_with_life = Arc::new(ParticleTree {
            path: "e".into(),
            spec: ParticleSpec::read(&e_map),
            child: Some(Arc::new(ParticleTree {
                path: "c".into(),
                spec: p_once.clone(),
                child: None,
            })),
        });
        let sim = EmitterSim::new(tree_with_life, 0.0, 1, 1.0, [1.0; 4]);
        assert!((sim.emitter_life - 4.0).abs() < 1e-5);
        let atr = p_once.alpha_test_reference.clone().unwrap();
        let mid = atr.read_ranged(2.0, 0.0, sim.emitter_life, &mut 1, 2.0);
        assert!((mid - 0.5).abs() < 1e-5, "mid={mid}");

        // Without emitter LifeSpan, ONCE returns its end value when emitter_life == 0.0,
        // while LOOP falls back to period 1.0.
        e_map.remove("LifeSpan");
        let sim_no_life = EmitterSim::new(
            Arc::new(ParticleTree {
                path: "e2".into(),
                spec: ParticleSpec::read(&e_map),
                child: Some(Arc::new(ParticleTree {
                    path: "c2".into(),
                    spec: p_once,
                    child: None,
                })),
            }),
            0.0,
            1,
            1.0,
            [1.0; 4],
        );
        assert_eq!(sim_no_life.emitter_life, 0.0);
        let end_val = atr.read_ranged(0.5, 0.0, sim_no_life.emitter_life, &mut 1, 0.5);
        assert!((end_val - 0.9).abs() < 1e-5, "end_val={end_val}");

        let p_loop = ParticleSpec::read(
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "10.0"),
                ("AlphaRefUsesEmitterLifeSpan", "true"),
                ("AlphaTestReference", "[0.0:0.1:L][1.0:0.9:L]L"),
            ]
            .into_iter()
            .collect(),
        );
        let loop_mid = p_loop.alpha_test_reference.as_ref().unwrap().read_ranged(
            0.5,
            0.0,
            sim_no_life.emitter_life,
            &mut 1,
            0.5,
        );
        assert!((loop_mid - 0.5).abs() < 1e-5, "loop_mid={loop_mid}");
    }

    #[test]
    fn do_child_emitter_despawns_cnode_when_child_finishes() {
        let leaf = Arc::new(ParticleTree {
            path: "leaf".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BILLBOARD_POINT"),
                    ("LifeSpan", "0.1"),
                    ("Size2D", "0.1"),
                    ("TextureName", "missing.dds"),
                ]
                .into_iter()
                .collect(),
            ),
            child: None,
        });
        let child_emitter = Arc::new(ParticleTree {
            path: "child_emit".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BASIC_EMITTER"),
                    ("EmitSpec", "leaf.prt"),
                    ("NumberToEmit", "1"),
                    ("EmitFrequency", "10.0"),
                ]
                .into_iter()
                .collect(),
            ),
            child: Some(leaf.clone()),
        });
        let root = Arc::new(ParticleTree {
            path: "root_emit".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BASIC_EMITTER"),
                    ("EmitSpec", "child_emit.prt"),
                    ("DoChildEmitter", "true"),
                    ("NumberToEmit", "1"),
                    ("EmitFrequency", "10.0"),
                ]
                .into_iter()
                .collect(),
            ),
            child: Some(child_emitter.clone()),
        });

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());

        let node_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
            .id();
        let sys_mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(super::super::lightning::empty_ribbon_mesh());
        let child_tpl = DeathBurstTemplate {
            tree: child_emitter,
            kind: ParticleKind::Billboard,
            billboard_material: None,
            batch_key: None,
            trail_material: None,
            trail_batch_key: None,
            model: None,
            effect: None,
            life_mod: 1.0,
            tint: [1.0; 4],
            trail_decay_mod: 1.0,
            facing: true,
        };
        let sys_ent = world
            .spawn((
                Mesh3d(sys_mesh.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
                FxParticleSystem {
                    sim: EmitterSim::new(root, f64::NAN, 1, 1.0, [1.0; 4]),
                    node: node_ent,
                    mesh: sys_mesh,
                    vert_count: 0,
                    model: None,
                    effect: None,
                    billboard_material: None,
                    batch_key: None,
                    instance_tex: None,
                    instance_tex_cap: 0,
                    mesh_cap: 0,
                    chase_target: None,
                    one_shot: false,
                    despawn_node_on_finish: false,
                    parent_system: None,
                    emit_at_death: None,
                    child_emitter: Some(Box::new(child_tpl)),
                    child_emitters_live: std::collections::HashMap::new(),
                    live: std::collections::HashMap::new(),
                    trail: None,
                    trail_material: None,
                    trail_batch_key: None,
                    stopped: false,
                    sort_group: None,
                    look: None,
                    weapon: None,
                    swung_by: None,
                    bolt: None,
                    round_quads: 0,
                    draw_order: 0,
                    quad: None,
                    was_visible: false,
                    sky: SkyLink::Unknown,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);

        // Step once to spawn child emitter and its cnode.
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);
        let cnode = {
            let sys = world.get::<FxParticleSystem>(sys_ent).unwrap();
            assert_eq!(sys.child_emitters_live.len(), 1);
            sys.child_emitters_live.values().next().unwrap().0
        };
        assert!(world.get_entity(cnode).is_ok());

        // Stop parent emitter and advance past child particle lifespan (0.1s).
        world.get_mut::<FxParticleSystem>(sys_ent).unwrap().stopped = true;
        for _ in 0..10 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }
        assert!(
            world.get_entity(cnode).is_err(),
            "DoChildEmitter cnode {cnode:?} leaked after child emitter finished"
        );
    }

    #[test]
    fn do_child_emitter_cleans_up_csys_and_cnode_when_parent_despawned() {
        let leaf = Arc::new(ParticleTree {
            path: "leaf".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BILLBOARD_POINT"),
                    ("LifeSpan", "0.1"),
                    ("SizeX", "1.0"),
                    ("SizeY", "1.0"),
                ]
                .into_iter()
                .collect(),
            ),
            child: None,
        });
        let child_emitter = Arc::new(ParticleTree {
            path: "child_emit".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BASIC_EMITTER"),
                    ("EmitSpec", "leaf.prt"),
                    ("NumberToEmit", "1"),
                    ("EmitFrequency", "10.0"),
                ]
                .into_iter()
                .collect(),
            ),
            child: Some(leaf.clone()),
        });
        let root = Arc::new(ParticleTree {
            path: "root_emit".into(),
            spec: ParticleSpec::read(
                &[
                    ("ParticleType", "BASIC_EMITTER"),
                    ("EmitSpec", "child_emit.prt"),
                    ("DoChildEmitter", "true"),
                    ("NumberToEmit", "1"),
                    ("EmitFrequency", "10.0"),
                ]
                .into_iter()
                .collect(),
            ),
            child: Some(child_emitter.clone()),
        });

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());

        let node_ent = world
            .spawn((Transform::IDENTITY, GlobalTransform::IDENTITY))
            .id();
        let sys_mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(super::super::lightning::empty_ribbon_mesh());
        let child_tpl = DeathBurstTemplate {
            tree: child_emitter,
            kind: ParticleKind::Billboard,
            billboard_material: None,
            batch_key: None,
            trail_material: None,
            trail_batch_key: None,
            model: None,
            effect: None,
            life_mod: 1.0,
            tint: [1.0; 4],
            trail_decay_mod: 1.0,
            facing: true,
        };
        let sys_ent = world
            .spawn((
                Mesh3d(sys_mesh.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
                FxParticleSystem {
                    sim: EmitterSim::new(root, f64::NAN, 1, 1.0, [1.0; 4]),
                    node: node_ent,
                    mesh: sys_mesh,
                    vert_count: 0,
                    model: None,
                    effect: None,
                    billboard_material: None,
                    batch_key: None,
                    instance_tex: None,
                    instance_tex_cap: 0,
                    mesh_cap: 0,
                    chase_target: None,
                    one_shot: false,
                    despawn_node_on_finish: false,
                    parent_system: None,
                    emit_at_death: None,
                    child_emitter: Some(Box::new(child_tpl)),
                    child_emitters_live: std::collections::HashMap::new(),
                    live: std::collections::HashMap::new(),
                    trail: None,
                    trail_material: None,
                    trail_batch_key: None,
                    stopped: false,
                    sort_group: None,
                    look: None,
                    weapon: None,
                    swung_by: None,
                    bolt: None,
                    round_quads: 0,
                    draw_order: 0,
                    quad: None,
                    was_visible: false,
                    sky: SkyLink::Unknown,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);

        // Step once to spawn child emitter (csys) and its node (cnode).
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);
        let (cnode, csys) = {
            let sys = world.get::<FxParticleSystem>(sys_ent).unwrap();
            assert_eq!(sys.child_emitters_live.len(), 1);
            *sys.child_emitters_live.values().next().unwrap()
        };
        assert!(world.get_entity(cnode).is_ok());
        assert!(world.get_entity(csys).is_ok());

        // Directly despawn the parent FxParticleSystem entity while child particles are alive.
        world.entity_mut(sys_ent).despawn();
        for _ in 0..10 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }
        assert!(
            world.get_entity(csys).is_err(),
            "DoChildEmitter csys {csys:?} leaked after direct parent despawn"
        );
        assert!(
            world.get_entity(cnode).is_err(),
            "DoChildEmitter cnode {cnode:?} leaked after direct parent despawn"
        );
    }

    fn spawn_culling_test_world(
        emitter_pos_m: Vec3,
        emitter_kv: &[(&str, &str)],
        particle_kv: &[(&str, &str)],
        with_trail: bool,
    ) -> (World, Schedule, Entity, Option<Entity>) {
        use bevy::camera::Projection;

        let mut world = World::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs_f32(0.05));
        world.insert_resource(time);
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());

        let proj = Projection::Perspective(PerspectiveProjection {
            far: 500.0,
            ..default()
        });
        let cam_gt = GlobalTransform::IDENTITY;
        let frustum = proj.compute_frustum(&cam_gt);
        world.spawn((Camera3d::default(), cam_gt, frustum, viewer::MainCamera));

        let node_ent = world
            .spawn((
                Transform::from_translation(emitter_pos_m),
                GlobalTransform::from_translation(emitter_pos_m),
            ))
            .id();

        let t = tree(emitter_kv, particle_kv);
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let sys_mesh = meshes.add(crate::fx::lightning::empty_ribbon_mesh());
        let trail_ent = if with_trail {
            let trail_mesh = meshes.add(crate::fx::lightning::empty_ribbon_mesh());
            Some((
                world
                    .spawn((
                        Mesh3d(trail_mesh.clone()),
                        Transform::IDENTITY,
                        Visibility::Hidden,
                        FxParticleTrail,
                    ))
                    .id(),
                trail_mesh,
            ))
        } else {
            None
        };

        let trail_draw = trail_ent.as_ref().map(|(e, m)| TrailDraw {
            entity: *e,
            mesh: m.clone(),
            vert_count: 0,
            was_visible: false,
        });
        let trail_id = trail_ent.as_ref().map(|(e, _)| *e);

        let sys_ent = world
            .spawn((
                Mesh3d(sys_mesh.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
                FxParticleSystem {
                    sim: EmitterSim::new(t, f64::NAN, 1, 1.0, [1.0; 4]),
                    node: node_ent,
                    mesh: sys_mesh,
                    vert_count: 0,
                    model: None,
                    effect: None,
                    billboard_material: None,
                    batch_key: None,
                    instance_tex: None,
                    instance_tex_cap: 0,
                    mesh_cap: 0,
                    chase_target: None,
                    one_shot: false,
                    despawn_node_on_finish: false,
                    parent_system: None,
                    emit_at_death: None,
                    child_emitter: None,
                    child_emitters_live: std::collections::HashMap::new(),
                    live: std::collections::HashMap::new(),
                    trail: trail_draw,
                    trail_material: None,
                    trail_batch_key: None,
                    stopped: false,
                    sort_group: None,
                    look: None,
                    weapon: None,
                    swung_by: None,
                    bolt: None,
                    round_quads: 0,
                    draw_order: 0,
                    quad: None,
                    was_visible: false,
                    sky: SkyLink::Unknown,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);
        (world, schedule, sys_ent, trail_id)
    }

    #[test]
    fn trail_with_offscreen_emitter_stays_visible_when_points_are_in_frustum() {
        // Emitter is 100 m to the left (outside the camera frustum at z = -50 m),
        // while its particle + trail travel right at 300 m/s into x = 0..50 m.
        let (mut world, mut schedule, _sys_ent, trail_id) = spawn_culling_test_world(
            Vec3::new(-100.0, 0.0, -50.0),
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "0.5"),
                ("Trajectory", "(30,0,0)"),
                ("DoTrail", "true"),
                ("TrailDecay", "2.0"),
                ("TrailAddRate", "0"),
                ("TrailVertex1", "(0,0.2,0)"),
                ("TrailVertex2", "(0,-0.2,0)"),
            ],
            true,
        );
        for _ in 0..8 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }
        let trail_ent = trail_id.expect("trail entity");
        assert_eq!(
            world.get::<Visibility>(trail_ent).copied(),
            Some(Visibility::Visible),
            "trail with points inside the frustum must remain visible even when its emitter is off screen"
        );
    }

    #[test]
    fn effect_at_200m_with_no_authored_limit_is_not_culled() {
        let (mut world, mut schedule, sys_ent, _) = spawn_culling_test_world(
            Vec3::new(0.0, 0.0, -200.0),
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "1.0"),
            ],
            false,
        );
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        let sys = world.get::<FxParticleSystem>(sys_ent).unwrap();
        assert!(
            sys.was_visible,
            "effect at 200 m with no authored limit must be visible"
        );
        assert!(
            sys.vert_count > 0,
            "effect at 200 m must emit billboard vertices"
        );
        assert_eq!(
            world.get::<Visibility>(sys_ent).copied(),
            Some(Visibility::Visible)
        );
    }

    #[test]
    fn effect_with_authored_limit_is_culled_beyond_range() {
        // MaxDistanceFromCamera = 5.0 fx units (50 m -> cull threshold 62 m).
        let (mut world, mut schedule, sys_ent, _) = spawn_culling_test_world(
            Vec3::new(0.0, 0.0, -80.0),
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "1.0"),
                ("MaxDistanceFromCamera", "5.0"),
            ],
            false,
        );
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        let sys = world.get::<FxParticleSystem>(sys_ent).unwrap();
        assert!(
            !sys.was_visible,
            "effect beyond authored MaxDistanceFromCamera must be culled"
        );
        assert_eq!(
            world.get::<Visibility>(sys_ent).copied(),
            Some(Visibility::Hidden)
        );
    }

    #[test]
    fn flipbook_advances_while_offscreen_culled() {
        let (mut world, mut schedule, sys_ent, _) = spawn_culling_test_world(
            Vec3::new(-100.0, 0.0, -10.0),
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "0.5"),
                ("RowSize", "2"),
                ("ColumnSize", "2"),
                ("AnimationSpeed", "0.1"),
                ("FrameMoveDirection", "1"),
            ],
            false,
        );
        for _ in 0..4 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }
        let sys = world.get::<FxParticleSystem>(sys_ent).unwrap();
        assert!(
            !sys.was_visible,
            "offscreen emitter should be culled from drawing"
        );
        assert!(
            sys.sim.parts[0].frame > 0,
            "flipbook frame must still advance in update while draw is culled (frame={})",
            sys.sim.parts[0].frame
        );
    }

    #[test]
    fn draw_instances_emits_compact_texels_preserving_orientation() {
        let t = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "1.0"),
                ("OrientationAxis", "Y"),
            ],
        );
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
        let frame = Frame {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        sim.update(0.05, 0.05, frame, Vec3::new(0.0, 0.0, 20.0), false);
        let mut out = Vec::new();
        sim.draw_instances(
            0.05,
            frame,
            Vec3::new(0.0, 0.0, 20.0),
            Quat::IDENTITY,
            &mut out,
        );
        assert_eq!(out.len(), 5, "each billboard instance packs 5 RGBA texels");
        // Orientation::Y keeps the up vector aligned with +Y (scaled by FX_TO_METRES = 10).
        assert!((out[2][1] - 10.0).abs() < 1e-4, "up_h.y={}", out[2][1]);
        assert!(out[2][0].abs() < 1e-4 && out[2][2].abs() < 1e-4);
    }

    /// SWTOR's standard blaster bolt: a strip that is three times as high as
    /// wide, turned by its emitter so that it lies along the flight.
    #[test]
    fn the_emitters_file_sets_the_starting_rotation() {
        let long_side = |emitter: &str, particle: &str| {
            let t = tree(
                &[
                    ("NumberToEmit", "1"),
                    ("EmitFrequency", "10"),
                    ("InitialRotation2D", emitter),
                ],
                &[
                    ("ParticleType", "BILLBOARD_POINT"),
                    ("LifeSpan", "10"),
                    ("Size2D", "0.1"),
                    ("XScale2D", "0.2"),
                    ("YScale2D", "0.6"),
                    ("OrientationAxis", "NONE"),
                    ("InitialRotation2D", particle),
                ],
            );
            let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [1.0; 4]);
            let cam = Vec3::new(0.0, 0.0, 2.0);
            sim.update(0.05, 0.05, frame(), cam, false);
            let mut out = Vec::new();
            sim.draw_instances(0.05, frame(), cam, Quat::IDENTITY, &mut out);
            Vec3::new(out[2][0], out[2][1], out[2][2]).normalize()
        };
        assert!(long_side("90", "").dot(Vec3::X).abs() > 0.999);
        assert!(long_side("", "90").dot(Vec3::Y).abs() > 0.999);
    }

    #[test]
    fn a_spark_is_long_along_its_motion() {
        for (x, y) in [(1.0, 0.0), (0.0, 1.0), (-0.6, 0.8), (0.3, -2.0)] {
            let (sin, cos) = along_motion(x, y).unwrap().sin_cos();
            // The up direction of a quad after the turn that `draw` makes.
            let up = Vec2::Y * cos - Vec2::X * sin;
            assert!(up.distance(Vec2::new(x, y).normalize()) < 1e-5, "{x} {y}");
        }
        assert_eq!(along_motion(0.0, 0.0), None);
    }

    #[test]
    fn the_flat_quads_of_a_bolt_turn_toward_the_camera() {
        let eye = Vec3::new(4.0, 3.0, 9.0);
        let quad = |right: Vec3, up: Vec3| {
            [
                [0.0, 0.0, 0.0, 0.0],
                right.extend(0.0).to_array(),
                up.extend(0.25).to_array(),
                [0.0, 0.0, 1.0, 1.0],
                [1.0; 4],
            ]
        };
        let xyz = |t: [f32; 4]| Vec3::new(t[0], t[1], t[2]);
        for turn in [0.0f32, 0.7, 2.0, 4.0] {
            let across = Quat::from_rotation_x(turn) * Vec3::Y * 0.2;
            for mut texels in [quad(across, Vec3::X * 0.6), quad(Vec3::X * -0.6, across)] {
                let before = texels;
                assert_eq!(round_bolt_quads(&mut texels, Vec3::X, eye), 1);
                let (right, up) = (xyz(texels[1]), xyz(texels[2]));
                assert!(right.cross(up).normalize().dot(eye.normalize()) > 0.99 * 0.8);
                let long = if before[2][0] > 0.5 { up } else { right };
                assert!((long.length() - 0.6).abs() < 1e-4);
                assert_eq!(texels[2][3], 0.25, "the texel's other value stays");
                assert_eq!((texels[0], texels[3]), (before[0], before[3]));
            }
        }
        // A square glow, and a quad across the flight.
        for keep in [
            quad(Vec3::Y * 0.2, Vec3::X * 0.2),
            quad(Vec3::X * 0.2, Vec3::Y * 0.6),
        ] {
            let mut texels = keep;
            assert_eq!(round_bolt_quads(&mut texels, Vec3::X, eye), 0);
            assert_eq!(texels, keep);
        }
    }

    #[test]
    fn instance_colours_saturate_to_bytes_like_the_drawn_ribbon() {
        let t = tree(
            &[("NumberToEmit", "1"), ("EmitFrequency", "10")],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "1.0"),
            ],
        );
        let cam = Vec3::new(0.0, 0.0, 20.0);
        let mut sim = EmitterSim::new(t, 0.0, 1, 1.0, [3.0, -1.0, 0.25, 1.0]);
        sim.update(0.05, 0.05, frame(), cam, false);
        let mut texels = Vec::new();
        sim.draw_instances(0.05, frame(), cam, Quat::IDENTITY, &mut texels);
        // 0.25 of 255 is 63.75, which rounds to 64.
        assert_eq!(texels[4], [1.0, 0.0, 64.0 / 255.0, 1.0]);

        let mut ribbon = Ribbon::default();
        sim.draw(0.05, 0.05, frame(), cam, Quat::IDENTITY, &mut ribbon);
        assert_eq!(ribbon.colors[0], texels[4]);
    }

    #[test]
    fn model_batch_skips_a_mesh_that_left_the_main_world() {
        let draws = [ModelDraw {
            id: 1,
            transform: Transform::IDENTITY,
            color: [1.0; 4],
        }];
        let mut scratch = ModelBatchScratch::default();
        let mut mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
        assert!(fill_model_batch_scratch(&mesh, &draws, true, &mut scratch));
        assert!(!scratch.out_pos.is_empty());

        mesh.take_gpu_data().expect("first extraction");
        assert!(!fill_model_batch_scratch(&mesh, &draws, true, &mut scratch));
    }

    #[test]
    fn model_tint_is_linear_for_standard_materials_only() {
        let draws = [ModelDraw {
            id: 1,
            transform: Transform::IDENTITY,
            color: [0.5, 1.0, 0.0, 0.5],
        }];
        let mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
        let mut scratch = ModelBatchScratch::default();

        assert!(fill_model_batch_scratch(&mesh, &draws, true, &mut scratch));
        let c = scratch.out_col[0];
        assert!((c[0] - 0.214_04).abs() < 1e-4, "sRGB 0.5 is {}", c[0]);
        assert!((c[1] - 1.0).abs() < 1e-6 && c[2].abs() < 1e-6);
        assert_eq!(c[3], 0.5, "alpha is not a colour and stays as authored");

        assert!(fill_model_batch_scratch(&mesh, &draws, false, &mut scratch));
        assert_eq!(scratch.out_col[0], [0.5, 1.0, 0.0, 0.5]);
    }

    /// One billboard emitter at each place, in world metres, all with the same
    /// material. `pooled` draws them through the batch pool.
    fn billboard_world(
        dest_blend: &str,
        places: &[Vec3],
        pooled: bool,
    ) -> (World, Schedule, Vec<Entity>) {
        let (world, schedule, emitters, _) =
            billboard_world_with(dest_blend, &[], false, places, pooled);
        (world, schedule, emitters)
    }

    /// [`billboard_world`] with more particle fields and the slow Z flag. The
    /// look the emitters share comes back too.
    fn billboard_world_with(
        dest_blend: &str,
        particle: &[(&str, &str)],
        slow_z: bool,
        places: &[Vec3],
        pooled: bool,
    ) -> (World, Schedule, Vec<Entity>, BillboardBatchKey) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(FxBillboardBatchPool::default());
        let mut images = Assets::<Image>::default();
        let mut soft = Assets::<super::super::SoftParticleMaterial>::default();
        let img = images.add(Image::default());
        let mut cache = super::super::FxTextureCache::default();
        let mut fields = vec![
            ("ParticleType", "BILLBOARD_POINT"),
            ("LifeSpan", "2.0"),
            ("Size2D", "0.1"),
            // Full buoyancy cancels gravity, so the billboard stays put.
            ("Buoyancy", "1.0"),
            ("SourceBlend", "D3DBLEND_SRCALPHA"),
            ("DestBlend", dest_blend),
        ];
        fields.extend_from_slice(particle);
        let t = tree(&[("NumberToEmit", "1"), ("EmitFrequency", "0.05")], &fields);
        let (mat, key) = billboard_material_for(
            &t.child.as_ref().unwrap().spec,
            None,
            false,
            None,
            [[1.0; 4]; 4],
            0,
            slow_z,
            img,
            None,
            &mut cache,
            &mut images,
            &mut soft,
        );
        let look = key.expect("the fixture's look can be batched");
        world.insert_resource(images);
        world.insert_resource(soft);

        let mut emitters = Vec::new();
        for (i, &at) in places.iter().enumerate() {
            let node = world
                .spawn((
                    Transform::from_translation(at),
                    GlobalTransform::from_translation(at),
                ))
                .id();
            let mesh = world
                .resource_mut::<Assets<Mesh>>()
                .add(super::super::lightning::empty_ribbon_mesh());
            let emitter = world
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    FxParticleSystem {
                        sim: EmitterSim::new(t.clone(), f64::NAN, i as u32 + 1, 1.0, [1.0; 4]),
                        node,
                        mesh,
                        vert_count: 0,
                        model: None,
                        effect: None,
                        billboard_material: Some(mat.clone()),
                        batch_key: key.filter(|_| pooled),
                        instance_tex: None,
                        instance_tex_cap: 0,
                        mesh_cap: 0,
                        chase_target: None,
                        one_shot: false,
                        despawn_node_on_finish: false,
                        parent_system: None,
                        emit_at_death: None,
                        child_emitter: None,
                        child_emitters_live: std::collections::HashMap::new(),
                        live: std::collections::HashMap::new(),
                        trail: None,
                        trail_material: None,
                        trail_batch_key: None,
                        stopped: false,
                        sort_group: None,
                        look: None,
                        weapon: None,
                        swung_by: None,
                        bolt: None,
                        round_quads: 0,
                        draw_order: 0,
                        quad: None,
                        was_visible: false,
                        sky: SkyLink::Unknown,
                    },
                ))
                .id();
            emitters.push(emitter);
        }
        let mut schedule = Schedule::default();
        schedule.add_systems(step_particle_systems);
        for _ in 0..3 {
            step_billboards(&mut world, &mut schedule);
        }
        (world, schedule, emitters, look)
    }

    fn step_billboards(world: &mut World, schedule: &mut Schedule) {
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(world);
    }

    /// Where the batch entities stand, from the lowest x to the highest.
    fn batch_places(world: &World) -> Vec<Vec3> {
        let mut places: Vec<Vec3> = world
            .resource::<FxBillboardBatchPool>()
            .batches
            .values()
            .map(|b| {
                let global = world.get::<GlobalTransform>(b.entity).unwrap();
                let local = world.get::<Transform>(b.entity).unwrap();
                assert_eq!(global.translation(), local.translation);
                global.translation()
            })
            .collect();
        places.sort_by(|a, b| a.x.total_cmp(&b.x));
        places
    }

    #[test]
    fn a_blade_plane_is_read_from_its_instance() {
        let drawn = [
            // The particle is at the hilt. The pivot puts the quad above it.
            [5.0, 1.0, 2.0, 0.0],
            [0.1, 0.0, 0.0, -1.0],
            [0.0, 0.5, 0.0, 0.0],
            [0.25, 0.0, 0.5, 1.0],
            [1.0, 0.5, 0.25, 1.0],
        ];
        let anchor = GlobalTransform::from_xyz(5.0, 1.0, 2.0);
        let quad = BladeQuad::read(&drawn, Some(&anchor)).expect("a blade");
        assert_eq!(quad.base, Vec3::new(5.0, 1.0, 2.0));
        assert_eq!(quad.tip, Vec3::new(5.0, 2.0, 2.0));
        assert_eq!(quad.side, Vec3::X * 0.1);
        assert_eq!((quad.local_base, quad.local_tip), (Vec3::ZERO, Vec3::Y));
        // The lower left corner has the texture's lower edge.
        assert_eq!(quad.uv, [0.25, 1.0, 0.5, 0.0]);
        assert_eq!(quad.colour, [1.0, 0.5, 0.25, 1.0]);
        // Two quads, or a square one, are no blade.
        assert!(BladeQuad::read(&[drawn, drawn].concat(), Some(&anchor)).is_none());
        let mut square = drawn;
        square[1][0] = 0.5;
        assert!(BladeQuad::read(&square, Some(&anchor)).is_none());
    }

    #[test]
    fn a_weapons_linked_particles_go_with_their_node() {
        let places = [Vec3::X, Vec3::X * 2.0, Vec3::X * 3.0];
        let (mut world, mut schedule, emitters) = billboard_world("D3DBLEND_ONE", &places, false);
        let [linked, loose, no_weapon] = emitters[..] else {
            panic!("three emitters");
        };
        let link = tree(
            &[
                ("NumberToEmit", "1"),
                ("EmitFrequency", "0.05"),
                ("LinkChildren", "true"),
            ],
            &[
                ("ParticleType", "BILLBOARD_POINT"),
                ("LifeSpan", "2.0"),
                ("Size2D", "0.1"),
                ("Buoyancy", "1.0"),
            ],
        );
        let anchor = world.spawn(GlobalTransform::default()).id();
        for (emitter, links, weapon) in [
            (linked, true, Some(anchor)),
            (loose, false, Some(anchor)),
            (no_weapon, true, None),
        ] {
            let mut sys = world.get_mut::<FxParticleSystem>(emitter).unwrap();
            if links {
                sys.sim.tree = link.clone();
            }
            sys.weapon = weapon;
            assert!(sys.particle_count() > 0);
            let node = sys.node;
            world.despawn(node);
        }
        step_billboards(&mut world, &mut schedule);
        assert!(
            world.get_entity(linked).is_err(),
            "it would hang in the air"
        );
        for kept in [loose, no_weapon] {
            let sys = world.get::<FxParticleSystem>(kept).expect("it lives on");
            assert!(sys.stopped && sys.particle_count() > 0);
        }
    }

    #[test]
    fn instance_centre_follows_the_quads_and_their_pivots() {
        assert_eq!(instance_centre(&[]), None);
        // A quad 2 wide and 4 high. The pivot moves it up by its half height.
        let quad = |x: f32| {
            [
                [x, 0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, -1.0],
                [0.0, 2.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 1.0],
                [1.0; 4],
            ]
        };
        assert_eq!(
            instance_centre(&quad(10.0)),
            Some(Vec3::new(10.0, 2.0, 0.0))
        );
        let two = [quad(10.0), quad(20.0)].concat();
        assert_eq!(instance_centre(&two), Some(Vec3::new(15.0, 2.0, 0.0)));
    }

    #[test]
    fn billboards_are_sorted_where_they_are_drawn() {
        let at = Vec3::new(40.0, 5.0, -30.0);

        let (world, _, _) = billboard_world("D3DBLEND_ONE", &[at], true);
        let places = batch_places(&world);
        assert_eq!(places.len(), 1);
        assert!(places[0].distance(at) < 0.01, "pooled at {}", places[0]);

        let (mut world, mut schedule, emitters) = billboard_world("D3DBLEND_ONE", &[at], false);
        let place = |world: &World| {
            world
                .get::<GlobalTransform>(emitters[0])
                .unwrap()
                .translation()
        };
        assert_eq!(
            world.get::<Visibility>(emitters[0]),
            Some(&Visibility::Visible)
        );
        assert!(place(&world).distance(at) < 0.01, "at {}", place(&world));
        step_billboards(&mut world, &mut schedule);
        assert!(place(&world).distance(at) < 0.01, "at {}", place(&world));
    }

    #[test]
    fn alpha_blended_emitters_keep_their_own_sort_point() {
        let (a, b) = (Vec3::new(-40.0, 0.0, -10.0), Vec3::new(40.0, 0.0, -10.0));

        let (mut world, mut schedule, emitters) =
            billboard_world("D3DBLEND_INVSRCALPHA", &[a, b], true);
        let places = batch_places(&world);
        assert_eq!(places.len(), 2, "each emitter needs its own distance");
        assert!(places[0].distance(a) < 0.01 && places[1].distance(b) < 0.01);

        // A batch goes with its emitter instead of waiting to be reused.
        world.despawn(emitters[0]);
        step_billboards(&mut world, &mut schedule);
        let places = batch_places(&world);
        assert_eq!(places.len(), 1);
        assert!(places[0].distance(b) < 0.01);
        let drawers = world
            .query_filtered::<(), With<FxParticleTrail>>()
            .iter(&world)
            .count();
        assert_eq!(drawers, 1, "the first emitter's batch entity is removed");

        let (world, _, _) = billboard_world("D3DBLEND_ONE", &[a, b], true);
        assert_eq!(
            batch_places(&world).len(),
            1,
            "additive emitters with the same look share a batch"
        );
    }

    #[test]
    fn batch_slots_split_by_emitter_only_when_order_matters() {
        let mut world = World::new();
        let (a, b) = (world.spawn_empty().id(), world.spawn_empty().id());
        let look = |dest_blend: u32, blend_mode: u32| {
            BillboardBatchKey::for_lightning(
                bevy::asset::AssetId::invalid(),
                5,
                dest_blend,
                blend_mode,
                [Vec4::ONE; 4],
                false,
                1.0,
            )
        };
        assert_eq!(look(2, 2).slot_for(a), look(2, 2).slot_for(b));
        assert_ne!(look(6, 0).slot_for(a), look(6, 0).slot_for(b));
        let opaque = BillboardBatchKey {
            source_blend: 2,
            ..look(1, 0)
        };
        assert_eq!(opaque.slot_for(a), opaque.slot_for(b));
        world.despawn(a);
        assert!(look(6, 0).slot_for(a).is_orphaned(world.entities()));
        assert!(!look(6, 0).slot_for(b).is_orphaned(world.entities()));
        assert!(!look(2, 2).slot_for(a).is_orphaned(world.entities()));
    }

    #[test]
    fn external_particle_system_despawn_cleans_up_model_particle_roots() {
        let (mut world, mut schedule, owner, _) =
            spawn_culling_test_world(Vec3::ZERO, &[("NumberToEmit", "1")], &[], false);
        let root = world
            .spawn((
                FxModelParticleRoot { owner },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::Visible,
                MeshMaterial3d(Handle::<StandardMaterial>::default()),
            ))
            .id();

        schedule.run(&mut world);
        assert!(
            world.get_entity(root).is_ok(),
            "model particle root stays alive while owning FxParticleSystem exists"
        );

        world.entity_mut(owner).despawn();
        schedule.run(&mut world);
        assert!(
            world.get_entity(root).is_err(),
            "external despawn of FxParticleSystem must despawn orphaned FxModelParticleRoot"
        );
    }

    /// One quad of `size` metres at `at`, as five instance texels.
    fn texels_at(at: Vec3, size: f32) -> [[f32; 4]; 5] {
        [
            [at.x, at.y, at.z, 0.0],
            [size, 0.0, 0.0, 0.0],
            [0.0, size, 0.0, 0.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
        ]
    }

    #[test]
    fn particles_sort_by_distance_and_keep_their_own_texels() {
        let cam = Vec3::new(0.0, 0.0, 10.0);
        // The size tells the quads apart after the sort.
        let places = [(5.0, 1.0), (-20.0, 2.0), (30.0, 3.0), (0.0, 4.0)];
        let mut texels: Vec<[f32; 4]> = places
            .iter()
            .flat_map(|&(z, size)| texels_at(Vec3::new(0.0, 0.0, z), size))
            .collect();
        sort_back_to_front(&mut texels, cam);
        let order: Vec<(f32, f32)> = texels.chunks_exact(5).map(|q| (q[0][2], q[1][0])).collect();
        assert_eq!(order, [(-20.0, 2.0), (30.0, 3.0), (0.0, 4.0), (5.0, 1.0)]);
    }

    #[test]
    fn only_blends_that_depend_on_order_are_sorted() {
        // Source alpha over inverse source alpha, and one over the same.
        assert!(order_matters(5, 6) && order_matters(2, 6));
        // Added, multiplied and opaque.
        assert!(!order_matters(5, 2) && !order_matters(2, 2));
        assert!(!order_matters(9, 1) && !order_matters(2, 1));
    }

    /// The squared distance from the camera to each particle the pool drew.
    fn drawn_distances(world: &World) -> Vec<f32> {
        let mut drawn = world.resource::<FxBillboardBatchPool>().drawn();
        let (_, _, texels) = drawn.next().expect("the emitter draws");
        assert!(drawn.next().is_none(), "one emitter, one batch");
        texels
            .chunks_exact(5)
            .map(|q| Vec3::new(q[0][0], q[0][1], q[0][2]).length_squared())
            .collect()
    }

    #[test]
    fn an_emitter_draws_its_farthest_particle_first_unless_it_has_slow_z() {
        // The emitter moves away, so each new particle is farther away than
        // the one before it.
        let run = |blend: &str, slow_z: bool| {
            let (mut world, mut schedule, emitters, _) =
                billboard_world_with(blend, &[], slow_z, &[Vec3::new(0.0, 0.0, -10.0)], true);
            let node = world.get::<FxParticleSystem>(emitters[0]).unwrap().node;
            for i in 1..6 {
                let at = Transform::from_xyz(0.0, 0.0, -10.0 - 5.0 * i as f32);
                world
                    .entity_mut(node)
                    .insert((at, GlobalTransform::from(at)));
                step_billboards(&mut world, &mut schedule);
            }
            let far = drawn_distances(&world);
            assert!(far.len() >= 4, "{} particles", far.len());
            far
        };
        let sorted = run("D3DBLEND_INVSRCALPHA", false);
        assert!(sorted.is_sorted_by(|a, b| a >= b), "{sorted:?}");
        assert!(sorted[0] > sorted[sorted.len() - 1]);
        for kept in [
            run("D3DBLEND_INVSRCALPHA", true),
            run("D3DBLEND_ONE", false),
        ] {
            assert!(kept.is_sorted(), "birth order stays: {kept:?}");
            assert!(kept[0] < kept[kept.len() - 1]);
        }
    }

    #[test]
    fn slow_z_draws_order_by_group_then_draw_order_then_distance() {
        let mut world = World::new();
        let [near_group, far_group] = [(); 2].map(|_| world.spawn_empty().id());
        let mut draw = |group: Entity, draw_order: i32, z: f32| {
            let at = Vec3::new(0.0, 0.0, z);
            SlowDraw {
                entity: world.spawn_empty().id(),
                group,
                draw_order,
                emitter_distance: at.length_squared(),
                min: at - Vec3::ONE,
                max: at + Vec3::ONE,
                group_distance: 0.0,
                group_depth: 0.0,
                place: at,
            }
        };
        // One emitter of the near effect is farther away than the whole far
        // effect, but the middle of the near effect is not.
        let mut draws = [
            draw(near_group, 0, -4.0),
            draw(near_group, 0, -50.0),
            draw(near_group, 3, -5.0),
            draw(far_group, 0, -39.0),
            draw(far_group, 0, -41.0),
        ];
        let want = [
            draws[4].entity,
            draws[3].entity,
            draws[2].entity,
            draws[1].entity,
            draws[0].entity,
        ];
        let nearest = -2.0;
        order_slow_draws(&mut draws, Vec3::ZERO, Vec3::Z, nearest);
        assert_eq!(draws.each_ref().map(|d| d.entity), want);
        let depths = draws.each_ref().map(|d| d.place.z);
        assert!(depths[0] > nearest, "they draw after the other particles");
        assert!(depths.is_sorted_by(|a, b| a < b), "{depths:?}");
    }

    #[test]
    fn slow_z_emitters_draw_after_a_nearer_ordinary_one() {
        let slow = Vec3::new(0.0, 0.0, -60.0);
        let near = Vec3::new(1.0, 0.0, -5.0);
        let (mut world, mut schedule, emitters, look) =
            billboard_world_with("D3DBLEND_INVSRCALPHA", &[], true, &[slow, near], true);
        assert!(look.slow_z);
        // The second emitter becomes an ordinary one.
        world
            .get_mut::<FxParticleSystem>(emitters[1])
            .unwrap()
            .batch_key = Some(BillboardBatchKey {
            slow_z: false,
            ..look
        });
        world.insert_resource(FxBillboardBatchPool::default());
        step_billboards(&mut world, &mut schedule);
        step_billboards(&mut world, &mut schedule);
        let places = batch_places(&world);
        assert_eq!(places.len(), 2);
        assert!((places[1] - near).length() < 0.01);
        assert!(
            places[0].z > places[1].z,
            "the slow Z emitter sorts in front: {places:?}"
        );
    }

    #[test]
    fn each_particle_erodes_by_its_own_age_in_one_batch() {
        let erode = [("AlphaTestReference", "[0.0:0.0:L][1.0:1.0:L]O")];
        let places = [Vec3::new(0.0, 0.0, -10.0), Vec3::new(2.0, 0.0, -10.0)];
        let (world, ..) = billboard_world_with("D3DBLEND_ONE", &erode, false, &places, true);
        let pool = world.resource::<FxBillboardBatchPool>();
        assert_eq!(
            pool.batches.len(),
            1,
            "the threshold is not in the batch key"
        );
        let (_, _, texels) = pool.drawn().next().unwrap();
        let mut thresholds: Vec<f32> = texels.chunks_exact(5).map(|q| q[2][3]).collect();
        assert!(thresholds.iter().all(|t| (0.0..=1.0).contains(t)));
        thresholds.sort_by(f32::total_cmp);
        thresholds.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        assert!(
            thresholds.len() >= 2,
            "particles of different ages differ: {thresholds:?}"
        );
    }

    #[test]
    fn an_emitter_clocked_threshold_is_the_same_for_every_particle() {
        let erode = [
            ("AlphaTestReference", "[0.0:0.1:L][1.0:0.9:L]L"),
            ("AlphaRefUsesEmitterLifeSpan", "true"),
        ];
        let at = [Vec3::new(0.0, 0.0, -10.0)];
        let (world, ..) = billboard_world_with("D3DBLEND_ONE", &erode, false, &at, true);
        let pool = world.resource::<FxBillboardBatchPool>();
        let (_, _, texels) = pool.drawn().next().unwrap();
        let thresholds: Vec<f32> = texels.chunks_exact(5).map(|q| q[2][3]).collect();
        assert!(thresholds.len() >= 2);
        assert!(thresholds[0] >= 0.1, "{thresholds:?}");
        assert!(thresholds.iter().all(|t| (t - thresholds[0]).abs() < 1e-5));
    }
}
