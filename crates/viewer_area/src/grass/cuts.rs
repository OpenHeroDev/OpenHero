//! Cuttable Grass: lightsabers cut terrain grass, which SWTOR does not have.
//!
//! - Each frame, every lit lightsaber that turns fast enough to be swung is
//!   followed from its last pose to this one. A blade that is only carried cuts
//!   nothing.
//! - Where the blade passes low enough over the terrain, the cells of the
//!   ground under it are cut at the height it passed at and with the tilt of
//!   the swing. `grass.wgsl` reads the cells from one image and leaves out what
//!   is above the cut.
//! - A cut lasts about a minute. The shader works out from its time how far the grass
//!   has grown back, so the image is only written when something is cut or
//!   forgotten.
//! - The map repeats over the ground. A cut is therefore forgotten once the
//!   camera is so far away that it would show in a second place.
//! - Some of the blades that are cut throw a clipping. It is a piece of the
//!   blade's own sprite, drawn with the grass's own material, so it has the
//!   colour and the light of the grass around it.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use swtor_world::collision::Collision;
use swtor_world::detail::Blade;
use viewer::grass::{
    CUT_CELL, CUT_DEEP, CUT_GROWS_SECS, CUT_LOWEST, CUT_RANGE, CUT_SIDE, CUT_STAYS_SECS, LOOSE,
    cut_cell, cut_growth, cut_texel, write_cuts,
};
use viewer::{MainCamera, Walk, bevy_to_area};
use viewer_bodies::driven::WeaponFxAnchor;
use viewer_fx::saber_marks::BLADE_LENGTH;

use super::{Cards, GrassField, Kind, card_mesh};

/// How fast a blade has to turn to cut, in radians a second. This is also where
/// Lightsaber Smear starts. A lightsaber that is carried turns more slowly, and
/// one that is twirled between attacks turns as fast as in an attack.
const SWING: f32 = 12.0;
/// How far to each side of the blade the grass is cut, in metres. A card of
/// grass is about a metre wide, so a blade cuts it before it reaches its foot.
const REACH: f32 = 0.35;
/// How far under the blade the grass is cut, in metres. Many attacks pass
/// just over short grass: that of Tython is about 0.6 m tall.
const BELOW: f32 = 0.5;
/// A blade higher over the ground than this cuts nothing, in metres. Grass is
/// not taller.
const HIGHEST: f32 = 1.8;
/// A swing is followed in steps of this many metres.
const STEP: f32 = 0.2;
const MOST_STEPS: usize = 20;
/// Where along the blade the grass is cut: this many places.
const PLACES: usize = 7;
/// The most a cut rises for each metre. This is 45 degrees.
const STEEPEST: f32 = 1.0;
/// A swing that goes almost straight down has no side to tilt to. Below this
/// share of the upright part of its plane's normal, the cut levels out. This is
/// a swing within about 15 degrees of straight down.
const UPRIGHT: f32 = 0.26;
/// A cell is cut again when the blade passes this much lower, in metres.
const DEEPER: f32 = 0.03;
/// A blade that moved farther than this in a frame was put somewhere else.
const JUMP: f32 = 4.0;
/// Blades farther than this from the camera cut nothing, in metres.
const RANGE: f32 = 40.0;
/// How long a blade takes to grow out of its hilt before it can cut.
const IGNITE_SECS: f32 = 0.25;
/// How far the camera moves before far cuts are looked for, in metres, and how
/// long before old ones are, in seconds.
const TIDY_METRES: f32 = 1.0;
const TIDY_SECS: f64 = 1.0;
/// How far from the camera a cut is kept along each axis, in metres.
const KEPT: f32 = CUT_RANGE + 2.0;

/// One blade of grass in this many can throw a clipping.
pub(super) const STALK_OF: usize = 4;
/// The most clippings in the air, and the most that one frame adds.
const MOST_CLIPPINGS: usize = 256;
const MOST_NEW: usize = 40;
/// How long a clipping lasts, in seconds. It shrinks over the last part.
const CLIPPING_SECS: f32 = 1.8;
const CLIPPING_FADE_SECS: f32 = 0.5;
/// The most a clipping measures each way, in metres.
const CLIPPING_SIZE: f32 = 0.32;
/// The part of a card's height that its picture usually fills.
const FILLED: f32 = 0.7;
/// How fast a clipping falls, and how strongly the air slows it.
const GRAVITY: f32 = 6.0;
const DRAG: f32 = 2.2;

/// A blade of grass that a clipping can be cut from.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stalk {
    /// Its kind, by its place in [`GrassField::kinds`].
    pub kind: usize,
    pub blade: Blade,
}

/// How one cell of the ground is cut.
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// The height of the cut in the world at the cell's middle, in metres.
    height: f32,
    /// How far the cut rises for each metre along x and z.
    tilt: Vec2,
    /// When it was made, in seconds since the start.
    at: f64,
}

impl Cut {
    /// How high the grass reaches by now, where it grows back quickest.
    fn top(self, now: f64) -> f32 {
        self.height + cut_growth((now - self.at) as f32)
    }

    fn over(self, now: f64) -> bool {
        now - self.at >= f64::from(CUT_STAYS_SECS + CUT_GROWS_SECS)
    }
}

/// What this frame did to one cell: how high the grass reached before, how high
/// it is cut, and how the cut is tilted.
#[derive(Debug, Clone, Copy)]
struct Fresh {
    was: f32,
    height: f32,
    tilt: Vec2,
}

/// One lightsaber between frames.
#[derive(Default)]
struct Saber {
    pose: Option<(Vec3, Vec3)>,
    lit_secs: f32,
    seen: u64,
}

/// A piece of cut grass in the air.
#[derive(Debug, Clone, Copy)]
struct Clipping {
    kind: usize,
    at: Vec3,
    speed: Vec3,
    /// The height of the ground under it.
    ground: f32,
    /// How far it is turned in the plane of the screen, and how fast it turns.
    turn: f32,
    spin: f32,
    /// Half its width and half its height, in metres.
    half: Vec2,
    /// Its place in the sprite sheet: left, top, right and bottom.
    sheet: [u16; 4],
    normal: [i8; 4],
    colour: [u8; 3],
    age: f32,
}

/// The cuts in the grass, and the clippings in the air.
#[derive(Resource, Default)]
pub struct GrassCuts {
    cells: HashMap<IVec2, Cut>,
    sabers: HashMap<Entity, Saber>,
    clippings: Vec<Clipping>,
    /// The entity and the mesh that draw the clippings of each kind.
    drawn: HashMap<usize, (Entity, Handle<Mesh>)>,
    fresh: HashMap<IVec2, Fresh>,
    dirty: Vec<(IVec2, Option<[u16; 4]>)>,
    /// Where the camera was and the time when cells were last forgotten.
    tidied: Option<(Vec2, f64)>,
    frame: u64,
    dice: u32,
    /// The fastest a lit blade turned in the last frame, in radians a second.
    pub fastest: f32,
}

impl GrassField {
    /// How many blades of grass near `at` can throw a clipping. It is 0 until
    /// the grass there is built.
    pub fn loaded_near(&self, at: Vec3) -> usize {
        let near = |s: &&Stalk| Vec3::from(s.blade.foot.to_array()).distance(at) < 3.0;
        self.stalks.values().flatten().filter(near).count()
    }
}

impl GrassCuts {
    /// How many cells of the ground are cut.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// How many clippings are in the air.
    pub fn clippings(&self) -> usize {
        self.clippings.len()
    }

    /// The middle of each cut cell on the ground plane, with the height of the
    /// cut as y.
    pub fn cut_places(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.cells.iter().map(|(cell, cut)| {
            let at = middle(*cell);
            Vec3::new(at.x, cut.height, at.y)
        })
    }

    /// How far each cut rises for each metre along x and z.
    pub fn cut_tilts(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.cells.values().map(|cut| cut.tilt)
    }

    /// Forgets every cut and takes the clippings away.
    fn clear(&mut self, images: &mut Assets<Image>, commands: &mut Commands) {
        self.sabers.clear();
        self.clippings.clear();
        self.tidied = None;
        self.fastest = 0.0;
        for (_, (entity, _)) in self.drawn.drain() {
            commands.entity(entity).try_despawn();
        }
        if !self.cells.is_empty() {
            self.dirty.clear();
            self.dirty
                .extend(self.cells.drain().map(|(cell, _)| (cell, None)));
            write_cuts(images, &self.dirty);
            self.dirty.clear();
        }
    }

    /// Forgets the cuts that have grown back and those far from the camera.
    fn tidy(&mut self, eye: Vec2, now: f64) {
        if self
            .tidied
            .is_some_and(|(at, when)| at.distance(eye) < TIDY_METRES && now - when < TIDY_SECS)
        {
            return;
        }
        self.tidied = Some((eye, now));
        let dirty = &mut self.dirty;
        self.cells.retain(|cell, cut| {
            let away = (middle(*cell) - eye).abs().max_element();
            let kept = away <= KEPT && !cut.over(now);
            if !kept {
                dirty.push((*cell, None));
            }
            kept
        });
    }

    /// Moves a blade from `from` to `to`, each its hilt and its tip, and cuts
    /// the grass it passes over.
    fn sweep(
        &mut self,
        from: (Vec3, Vec3),
        to: (Vec3, Vec3),
        eye: Vec2,
        now: f64,
        area: &Collision,
    ) {
        let moved = from.0.distance(to.0).max(from.1.distance(to.1));
        let steps = ((moved / STEP).ceil() as usize).clamp(1, MOST_STEPS);
        let (hilt_moved, tip_moved) = (to.0 - from.0, to.1 - from.1);
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let (hilt, tip) = (from.0.lerp(to.0, t), from.1.lerp(to.1, t));
            for place in 0..PLACES {
                let along = (place + 1) as f32 / PLACES as f32;
                let p = hilt.lerp(tip, along);
                let Some(ground) = area.terrain_y(bevy_to_area(p)) else {
                    continue;
                };
                let above = p.y - ground;
                if (-CUT_DEEP..=HIGHEST).contains(&above)
                    && (p.xz() - eye).abs().max_element() < KEPT
                {
                    let tilt = tilt_of(tip - hilt, hilt_moved.lerp(tip_moved, along));
                    let lowest = ground + CUT_LOWEST;
                    self.stamp(p.xz(), p.y - BELOW, tilt, lowest, now);
                }
            }
        }
    }

    /// Cuts the cells within [`REACH`] of `at` down to a plane that is `level`
    /// high there and rises by `tilt`, but not below `lowest`.
    fn stamp(&mut self, at: Vec2, level: f32, tilt: Vec2, lowest: f32, now: f64) {
        let (low, high) = (cut_cell(at - REACH), cut_cell(at + REACH));
        for y in low.y..=high.y {
            for x in low.x..=high.x {
                let cell = IVec2::new(x, y);
                if middle(cell).distance_squared(at) > REACH * REACH {
                    continue;
                }
                let height = (level + tilt.dot(middle(cell) - at)).max(lowest);
                let was = match self.cells.get(&cell) {
                    Some(cut) if !cut.over(now) => cut.top(now),
                    _ => f32::INFINITY,
                };
                if height > was - DEEPER {
                    continue;
                }
                let at = now;
                self.cells.insert(cell, Cut { height, tilt, at });
                let was = self.fresh.get(&cell).map_or(was, |fresh| fresh.was);
                self.fresh.insert(cell, Fresh { was, height, tilt });
            }
        }
    }

    /// A number from 0 up to 1.
    fn roll(&mut self) -> f32 {
        self.dice = self
            .dice
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.dice >> 8) as f32 / (1 << 24) as f32
    }

    /// Throws a clipping off a blade that was cut from `was` down to `height`
    /// by a lightsaber that moves by `swing` metres a second.
    fn throw(&mut self, stalk: &Stalk, kind: &Kind, fresh: Fresh, swing: Vec3) {
        let blade = &stalk.blade;
        let foot = Vec3::from(blade.foot.to_array());
        let bottom = (fresh.height - foot.y).max(CUT_LOWEST);
        let top = (fresh.was - foot.y).min(blade.height * FILLED);
        if fresh.height - foot.y < -CUT_DEEP || top - bottom < 0.06 {
            return;
        }
        let tall = (top - bottom).min(CLIPPING_SIZE);
        let wide = blade.width.min(CLIPPING_SIZE);
        // A window of the blade's own picture, just above the cut.
        let (cols, rows) = (kind.detail.cells.0.max(1), kind.detail.cells.1.max(1));
        let (col, row) = (blade.cell % cols, (blade.cell / cols) % rows);
        let share = wide / blade.width.max(0.001);
        let left = (1.0 - share) * self.roll();
        let up = (bottom + blade.sunk) / blade.height.max(0.001);
        let down = 1.0 - up.clamp(0.0, 1.0);
        let above = (down - tall / blade.height.max(0.001)).max(0.0);
        let u = |part: f32| ((col as f32 + part) / cols as f32 * 65535.0).round() as u16;
        let v = |part: f32| ((row as f32 + part) / rows as f32 * 65535.0).round() as u16;
        let aside = Vec3::new(self.roll() - 0.5, 0.0, self.roll() - 0.5);
        let push = (swing * 0.12).with_y(0.0).clamp_length_max(1.6);
        let speed = push + aside * 1.6 + Vec3::Y * (1.4 + 1.6 * self.roll());
        let spin = (self.roll() - 0.5) * 14.0;
        let [x, y, z] = blade.normal.to_array().map(|c| (c * 127.0).round() as i8);
        self.clippings.push(Clipping {
            kind: stalk.kind,
            at: foot + Vec3::Y * (bottom + tall * 0.5),
            speed,
            ground: foot.y,
            turn: 0.0,
            spin,
            half: Vec2::new(wide, tall) * 0.5,
            sheet: [u(left), v(above), u(left + share), v(down)],
            normal: [x, y, z, 0],
            colour: blade.colour,
            age: 0.0,
        });
    }

    /// Moves every clipping `dt` seconds on.
    fn fly(&mut self, dt: f32) {
        for c in &mut self.clippings {
            c.age += dt;
            let rest = c.ground + 0.04;
            if c.at.y <= rest && c.speed.y <= 0.0 {
                c.at.y = rest;
                c.speed = Vec3::ZERO;
                c.spin = 0.0;
                continue;
            }
            c.speed.y -= GRAVITY * dt;
            c.speed *= (-DRAG * dt).exp();
            c.at += c.speed * dt;
            c.turn += c.spin * dt;
        }
        self.clippings.retain(|c| c.age < CLIPPING_SECS);
    }
}

/// How far the cut of a blade that points along `blade` and moves along `moved`
/// rises for each metre along x and z. It lies in the plane of the swing.
fn tilt_of(blade: Vec3, moved: Vec3) -> Vec2 {
    let across = blade.normalize_or_zero().cross(moved.normalize_or_zero());
    // A blade that moves along its own length sweeps no plane.
    let Some(normal) = across.try_normalize().filter(|_| across.length() > 0.05) else {
        return Vec2::ZERO;
    };
    let up = normal.y.abs();
    let slope = -normal.xz() * normal.y.signum() / up.max(0.001);
    slope.clamp_length_max(STEEPEST) * (up / UPRIGHT).min(1.0)
}

/// The middle of a cell on the ground plane, in metres.
fn middle(cell: IVec2) -> Vec2 {
    (cell.as_vec2() + 0.5) * CUT_CELL
}

/// The mesh of the clippings of one kind.
fn clipping_mesh<'a>(clippings: impl Iterator<Item = &'a Clipping>) -> Option<Mesh> {
    let mut cards = Cards::default();
    for c in clippings {
        let left = ((CLIPPING_SECS - c.age) / CLIPPING_FADE_SECS).clamp(0.0, 1.0);
        let turn = Vec2::from_angle(c.turn);
        let base = cards.feet.len() as u32;
        let [u0, v0, u1, v1] = c.sheet;
        for (side, u, v) in [
            (Vec2::new(-1.0, -1.0), u0, v1),
            (Vec2::new(1.0, -1.0), u1, v1),
            (Vec2::new(1.0, 1.0), u1, v0),
            (Vec2::new(-1.0, 1.0), u0, v0),
        ] {
            cards.feet.push(c.at.to_array());
            let corner = turn.rotate(side * c.half * left);
            cards.corners.push(corner.to_array());
            cards.sheet.push([u, v]);
            cards.ground.push(c.normal);
            let [red, green, blue] = c.colour;
            cards.tints.push([red, green, blue, LOOSE]);
        }
        cards
            .indices
            .extend([0, 1, 2, 0, 2, 3].map(|corner| base + corner));
    }
    (!cards.feet.is_empty()).then(|| card_mesh(cards, RenderAssetUsages::default()))
}

/// Cuts the grass where lightsabers are swung, while Cuttable Grass is on.
/// Runs after the bodies have their final places and before the changed images
/// and meshes go to the renderer.
#[allow(clippy::too_many_arguments)]
pub fn cut(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<crate::Game>>,
    walk: Option<Res<Walk>>,
    field: Option<Res<GrassField>>,
    mut state: ResMut<GrassCuts>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    anchors: Query<(
        Entity,
        &WeaponFxAnchor,
        &GlobalTransform,
        Option<&InheritedVisibility>,
    )>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    alive: Query<(), With<Mesh3d>>,
) {
    let state = &mut *state;
    let on = game.is_none_or(|g| {
        let graphics = &g.menu.gameplay.graphics;
        graphics.cuttable_grass && super::density(graphics) > 0.0
    });
    // A new area has a new field, and the old area's cuts are not in it.
    let field = field.filter(|f| !f.is_added());
    let (true, Some(field), Some(walk), Some(eye)) = (on, field, walk, camera.iter().next()) else {
        state.clear(&mut images, &mut commands);
        return;
    };
    let eye = eye.translation();
    let (now, dt) = (time.elapsed_secs_f64(), time.delta_secs());
    // Leaving an area takes the drawn entities away.
    state.drawn.retain(|_, (entity, _)| alive.contains(*entity));
    state.dirty.clear();
    state.tidy(eye.xz(), now);

    state.frame += 1;
    state.fastest = 0.0;
    for (entity, anchor, place, visible) in &anchors {
        let hilt = place.translation();
        if !anchor.lit
            || !anchor.saber
            || visible.is_some_and(|v| !v.get())
            || !place.affine().is_finite()
            || eye.distance_squared(hilt) > RANGE * RANGE
        {
            continue;
        }
        let tip = place.transform_point(Vec3::Y * BLADE_LENGTH);
        let frame = state.frame;
        let saber = state.sabers.entry(entity).or_default();
        saber.seen = frame;
        saber.lit_secs += dt;
        let from = saber.pose.replace((hilt, tip));
        let grown = saber.lit_secs >= IGNITE_SECS;
        let (Some(from), true, true) = (from, grown, dt > 0.0) else {
            continue;
        };
        let turn = (from.1 - from.0).angle_between(tip - hilt) / dt;
        if !turn.is_finite() || from.0.distance(hilt).max(from.1.distance(tip)) > JUMP {
            continue;
        }
        state.fastest = state.fastest.max(turn);
        if turn < SWING {
            continue;
        }
        state.fresh.clear();
        state.sweep(from, (hilt, tip), eye.xz(), now, &walk.collision);
        if state.fresh.is_empty() {
            continue;
        }
        let clock = time.elapsed_secs_wrapped();
        let fresh = std::mem::take(&mut state.fresh);
        state.dirty.extend(
            fresh
                .iter()
                .map(|(cell, f)| (*cell, Some(cut_texel(f.height, f.tilt, clock)))),
        );
        let swing = (tip - from.1) / dt;
        let mut added = 0;
        'chunks: for (key, stalks) in &field.stalks {
            // A chunk is 32 m across.
            let near = |c: &Vec2| (*c - hilt.xz()).abs().max_element() < 16.0 * 1.5 + 2.0;
            if !field.centres_map.get(key).is_some_and(near) {
                continue;
            }
            for stalk in stalks {
                let foot = Vec3::from(stalk.blade.foot.to_array());
                let cell = cut_cell(foot.xz());
                let Some(mut hit) = fresh.get(&cell).copied() else {
                    continue;
                };
                hit.height += hit.tilt.dot(foot.xz() - middle(cell));
                if added >= MOST_NEW || state.clippings.len() >= MOST_CLIPPINGS {
                    break 'chunks;
                }
                let before = state.clippings.len();
                state.throw(stalk, &field.kinds[stalk.kind], hit, swing);
                added += state.clippings.len() - before;
            }
        }
        state.fresh = fresh;
    }
    let frame = state.frame;
    state.sabers.retain(|_, saber| saber.seen == frame);
    if !state.dirty.is_empty() {
        write_cuts(&mut images, &state.dirty);
    }

    if state.clippings.is_empty() && state.drawn.is_empty() {
        return;
    }
    state.fly(dt);
    for (kind, material) in field.materials.iter().enumerate() {
        let mesh = clipping_mesh(state.clippings.iter().filter(|c| c.kind == kind));
        match (mesh, state.drawn.get(&kind)) {
            (Some(mesh), Some((_, handle))) => {
                if let Some(mut slot) = meshes.get_mut(handle) {
                    *slot = mesh;
                }
            }
            (Some(mesh), None) => {
                let handle = meshes.add(mesh);
                let entity = commands
                    .spawn((
                        Name::new("grass clippings"),
                        Mesh3d(handle.clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        NotShadowCaster,
                        NoFrustumCulling,
                    ))
                    .id();
                state.drawn.insert(kind, (entity, handle));
            }
            (None, Some((entity, _))) => {
                commands.entity(*entity).try_despawn();
                state.drawn.remove(&kind);
            }
            (None, None) => {}
        }
    }
}

// Two cuts that are kept never share a place in the map, and what shows never
// repeats.
const _: () = assert!(2.0 * KEPT + TIDY_METRES < CUT_SIDE as f32 * CUT_CELL);
const _: () = assert!(CUT_RANGE < KEPT);

#[cfg(test)]
mod tests {
    use super::*;
    use viewer::grass::CUT_QUICK_SECS;

    /// Flat ground at `height`, 32 m wide.
    fn ground(height: f32) -> Collision {
        let mut area = Collision::default();
        area.add_terrain_tiles(&[super::super::tests::flat_tile(height)]);
        area
    }

    fn sweep(cuts: &mut GrassCuts, y: f32, now: f64, area: &Collision) {
        let pose = |angle: f32| {
            let hilt = Vec3::new(0.0, y, 0.0);
            (hilt, hilt + Vec3::new(angle.cos(), 0.0, angle.sin()))
        };
        cuts.fresh.clear();
        cuts.sweep(pose(0.0), pose(1.0), Vec2::ZERO, now, area);
    }

    #[test]
    fn a_low_swing_cuts_its_own_fan_and_nothing_else() {
        let area = ground(0.2);
        let level = area.terrain_y(bevy_to_area(Vec3::ZERO)).expect("ground");
        assert!(level > 0.1);
        let mut cuts = GrassCuts::default();
        sweep(&mut cuts, level + 0.9, 10.0, &area);
        // The fan is 0.5 m², and the edge around it adds at most 1.5 m².
        let covered = cuts.len() as f32 * CUT_CELL * CUT_CELL;
        assert!((0.8..2.2).contains(&covered), "{covered} m²");
        for at in cuts.cut_places() {
            assert!((at.y - level - 0.4).abs() < 0.001, "{at}");
            assert!(at.xz().length() < 1.0 + REACH + 0.01, "{at}");
        }
        assert!(cuts.cut_tilts().all(|tilt| tilt.length() < 0.001));
        // Behind the hilt nothing is cut.
        assert!(!cuts.cells.contains_key(&cut_cell(Vec2::new(-0.6, -0.6))));
    }

    #[test]
    fn a_cut_has_the_tilt_of_the_swing() {
        // The blade points along z and moves along x, up by `rise` a metre.
        let swing = |rise: f32| tilt_of(Vec3::Z, Vec3::new(1.0, rise, 0.0));
        for rise in [0.0, 0.3, -0.3, 0.9] {
            assert!(swing(rise).abs_diff_eq(Vec2::new(rise, 0.0), 0.001));
            // The way back lies in the same plane.
            let back = tilt_of(Vec3::Z, Vec3::new(-1.0, -rise, 0.0));
            assert!(back.abs_diff_eq(swing(rise), 0.001));
        }
        // A blade that points down tilts the cut as much as its path does.
        let down = tilt_of(Vec3::new(0.0, -0.5, 1.0), Vec3::X);
        assert!(down.abs_diff_eq(Vec2::new(0.0, -0.5), 0.001), "{down}");
        // Steep swings stop at 45 degrees, and a straight chop cuts level.
        // Nothing jumps from one side to the other in between.
        assert!(swing(2.0).abs_diff_eq(Vec2::X, 0.001));
        assert!(swing(1000.0).length() < 0.01 && swing(-1000.0).length() < 0.01);
        assert_eq!(tilt_of(Vec3::Z, Vec3::NEG_Y), Vec2::ZERO);
        // A stab, and a blade that does not move.
        assert_eq!(tilt_of(Vec3::Z, Vec3::Z), Vec2::ZERO);
        assert_eq!(tilt_of(Vec3::Z, Vec3::ZERO), Vec2::ZERO);
    }

    #[test]
    fn a_diagonal_swing_leaves_one_slanted_plane() {
        let area = ground(0.0);
        let mut cuts = GrassCuts::default();
        let pose = |x: f32| {
            let hilt = Vec3::new(x, 1.0 + 0.4 * x, 0.0);
            (hilt, hilt + Vec3::Z)
        };
        cuts.sweep(pose(-0.6), pose(0.6), Vec2::ZERO, 0.0, &area);
        assert!(cuts.len() > 40);
        for at in cuts.cut_places() {
            let plane = 1.0 - BELOW + 0.4 * at.x;
            assert!((at.y - plane.max(CUT_LOWEST)).abs() < 0.001, "{at}");
        }
        let slanted = Vec2::new(0.4, 0.0);
        assert!(cuts.cut_tilts().all(|t| t.abs_diff_eq(slanted, 0.001)));
    }

    #[test]
    fn high_and_buried_blades_cut_nothing_and_no_cut_goes_under_the_stubble() {
        let area = ground(0.0);
        let mut cuts = GrassCuts::default();
        for y in [HIGHEST + 0.1, -CUT_DEEP - 0.1] {
            sweep(&mut cuts, y, 0.0, &area);
            assert!(cuts.is_empty(), "{y}");
        }
        sweep(&mut cuts, 0.05, 0.0, &area);
        assert!(!cuts.is_empty());
        assert!(cuts.cut_places().all(|p| (p.y - CUT_LOWEST).abs() < 0.001));
        // Away from terrain there is no grass.
        let mut none = GrassCuts::default();
        sweep(&mut none, 0.5, 0.0, &Collision::default());
        assert!(none.is_empty());
    }

    #[test]
    fn only_a_lower_swing_or_regrown_grass_is_cut_again() {
        let area = ground(0.0);
        let mut cuts = GrassCuts::default();
        sweep(&mut cuts, 0.9, 0.0, &area);
        let all = cuts.fresh.len();
        assert!(cuts.fresh.values().all(|f| f.was.is_infinite()));
        sweep(&mut cuts, 1.0, 1.0, &area);
        assert_eq!(cuts.fresh.len(), 0);
        sweep(&mut cuts, 0.7, 2.0, &area);
        assert_eq!(cuts.fresh.len(), all);
        assert!(cuts.fresh.values().all(|f| (f.was - 0.4).abs() < 0.001));
        // Half grown back it reaches 0.2 + 0.625 m.
        let later = 2.0 + f64::from(CUT_STAYS_SECS + CUT_QUICK_SECS * 0.5);
        sweep(&mut cuts, 0.9, later, &area);
        assert_eq!(cuts.fresh.len(), all);
        assert!(cuts.fresh.values().all(|f| (f.was - 0.825).abs() < 0.01));
    }

    #[test]
    fn old_and_far_cuts_are_forgotten() {
        let area = ground(0.0);
        let mut cuts = GrassCuts::default();
        sweep(&mut cuts, 0.5, 0.0, &area);
        let all = cuts.len();
        cuts.tidy(Vec2::ZERO, 30.0);
        assert_eq!((cuts.len(), cuts.dirty.len()), (all, 0));
        cuts.tidy(Vec2::new(KEPT + 3.0, 0.0), 30.1);
        assert_eq!((cuts.len(), cuts.dirty.len()), (0, all));
        assert!(cuts.dirty.iter().all(|(_, texel)| texel.is_none()));
        cuts.dirty.clear();
        sweep(&mut cuts, 0.5, 40.0, &area);
        cuts.tidy(
            Vec2::ZERO,
            41.0 + f64::from(CUT_STAYS_SECS + CUT_GROWS_SECS),
        );
        assert_eq!((cuts.len(), cuts.dirty.len()), (0, all));
    }

    #[test]
    fn clippings_fly_up_land_and_go() {
        let mut cuts = GrassCuts::default();
        let kind = super::super::tests::test_kind();
        let stalk = Stalk {
            kind: 0,
            blade: Blade {
                foot: bevy_to_area(Vec3::ZERO),
                normal: bevy_to_area(Vec3::Y),
                height: 1.0,
                width: 1.0,
                sunk: 0.05,
                cell: 0,
                flip: false,
                colour: [10, 20, 30],
            },
        };
        let fresh = |was, height| Fresh {
            was,
            height,
            tilt: Vec2::ZERO,
        };
        // The blade is only 0.7 m tall, and a cut above it throws nothing.
        cuts.throw(&stalk, &kind, fresh(f32::INFINITY, 0.8), Vec3::X);
        assert_eq!(cuts.clippings(), 0);
        cuts.throw(&stalk, &kind, fresh(f32::INFINITY, 0.3), Vec3::X * 20.0);
        assert_eq!(cuts.clippings(), 1);
        let [left, top, right, bottom] = cuts.clippings[0].sheet;
        assert!(left < right && top < bottom, "{:?}", cuts.clippings[0]);
        let mut highest = 0.0f32;
        let mut frames = 0;
        while cuts.clippings() > 0 {
            assert!(clipping_mesh(cuts.clippings.iter()).is_some());
            highest = highest.max(cuts.clippings[0].at.y);
            assert!(cuts.clippings[0].at.y > 0.0);
            cuts.fly(1.0 / 60.0);
            frames += 1;
            assert!(frames < 120);
        }
        assert!((0.5..1.5).contains(&highest), "{highest}");
        assert!(clipping_mesh(cuts.clippings.iter()).is_none());
    }
}
