//! The burn and the glow a lit lightsaber leaves where it touches a wall or
//! the floor.
//!
//! Adapted from KJK's `saber_marks` module (MIT, see
//! `THIRD_PARTY_NOTICES.md`). No such effect was found in SWTOR, so its look is
//! OpenHero's own, and the Lightsabers & Blasters page can turn it off.
//!
//! - Each frame, every lit blade is traced from its hilt to its tip against
//!   the area's collision. A fast swing is traced at several places between
//!   its last pose and this one.
//! - While a blade stays on a surface, each few centimetres it moves along it
//!   lay one strip. A strip starts on the edge the one before ended on, so a
//!   drag is one unbroken line. It narrows at both ends.
//! - A strip on a placed model is cut out of the model's own triangles, which
//!   are the ones drawn, so it follows corners and curves and never hangs
//!   past an edge. A strip on terrain takes the terrain's height at its
//!   corners.
//! - Every strip is drawn twice: a dark burn, alpha-blended, that lasts
//!   [`BURN_SECS`], and a glow, added, that cools from near white through
//!   orange to nothing in [`GLOW_SECS`].
//! - A mark goes at once when the model it is on goes, as a door does when it
//!   opens.
//! - A blade that lays a strip sounds as well, at most every
//!   [`SOUND_SECS`], and each sound cuts off the blade's last one. KJK times
//!   its wall sound so. A blade that rests on a surface lays no strip and is
//!   not heard.
//!
//! The two textures are made here, so no game file is needed for them.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use swtor_combat_data::combat_audio::{SABER_SCORCH, SABER_SCORCH_GAIN};
use swtor_world::collision::{Collision, Surface};
use viewer::{MainCamera, Walk, area_to_bevy, bevy_to_area};
use viewer_bodies::driven::{CombatSoundEvent, CombatSoundQueue, WeaponFxAnchor};

/// How far a lit blade reaches from the hilt's `fx_saber` point, in metres.
pub const BLADE_LENGTH: f32 = 1.0;
/// How long a burn lasts, and how much of its end it fades over.
pub const BURN_SECS: f32 = 10.0;
const BURN_FADE_SECS: f32 = 2.0;
/// How long a glow lasts.
pub const GLOW_SECS: f32 = 1.5;
/// The least time between two sounds of one blade.
const SOUND_SECS: f32 = 0.1;
/// How far off its surface a burn sounds, so that the wall it is on does not
/// muffle it, in metres.
const SOUND_OFF: f32 = 0.25;
/// Half the width of a strip, in metres. The textures fade out well inside
/// it.
const HALF_WIDTH: f32 = 0.05;
/// A drag widens from its tip to its full width over this length, in metres.
const TAPER: f32 = 0.15;
/// The width at a drag's two ends, as a share of the full width.
const TIP_SHARE: f32 = 0.15;
/// How far past its last contact a drag narrows to its end, in metres.
const END_LENGTH: f32 = 0.06;
/// The least a contact moves before another strip is laid, in metres.
const MIN_STEP: f32 = 0.04;
/// The most a contact moves in one step and is still the same drag.
const MAX_STEP: f32 = 1.5;
/// How far off the last contact's plane a contact may be in the same drag.
const OFF_PLANE: f32 = 0.1;
/// How far a mark is drawn off its surface, in metres.
pub(crate) const LIFT: f32 = 0.006;
/// Where a mark's burn comes in the order in which see-through things are
/// drawn, in metres of extra distance. A mark lies on a solid surface, so every
/// effect that can be seen near it is in front of it. The mark is drawn first,
/// and the lightsaber's glow then goes over it. The same number also moves the
/// mark back in depth, by far less than it stands out of the surface.
pub(crate) const BURN_ORDER: f32 = -200.0;
/// The same for a mark's glow, which goes over its burn.
pub(crate) const GLOW_ORDER: f32 = -198.0;
/// How far in front of and behind a strip triangles are cut, in metres.
const SLAB: f32 = 0.06;
/// The length of surface one repeat of the texture covers, in metres.
const TEXTURE_METRES: f32 = 0.4;
/// The most pieces kept. The oldest goes first. One swing along a detailed
/// wall lays about 200.
const MOST_MARKS: usize = 3000;
/// How often the burns are drawn anew, in seconds. A fresh burn is under its
/// own glow, which is drawn anew every frame, so the wait does not show.
const BURN_REDRAW_SECS: f32 = 0.1;
/// The most pieces one strip is cut into.
const MOST_PIECES: usize = 48;
/// A swing is traced once for each this many metres the blade moved.
const TRACE_STEP: f32 = 0.20;
const MOST_TRACES: usize = 16;
/// A blade that moved further than this in a frame was put somewhere else,
/// not swung.
const JUMP: f32 = 4.0;
/// Blades further than this from the camera leave no marks, in metres.
const RANGE: f32 = 40.0;
/// How long a blade takes to grow out of its hilt before it can burn.
const IGNITE_SECS: f32 = 0.25;

/// One piece of a strip: a flat convex polygon with its texture coordinates.
pub(crate) struct Mark {
    pub points: Vec<(Vec3, [f32; 2])>,
    pub normal: Vec3,
    pub laid: f32,
    pub surface: Surface,
}

/// Where a blade is touching a surface.
#[derive(Clone, Copy)]
struct Contact {
    at: Vec3,
    normal: Vec3,
    surface: Surface,
    /// How far this drag has gone, in metres.
    run: f32,
    /// The edge the last strip ended on (left, right) and the way it went.
    edge: Option<([Vec3; 2], Vec3)>,
}

/// One blade between frames.
#[derive(Default)]
struct Blade {
    /// The hilt and the tip as last traced.
    pose: Option<(Vec3, Vec3)>,
    lit_secs: f32,
    contact: Option<Contact>,
    /// Where it laid a strip that has not been heard yet.
    burned: Option<Vec3>,
    /// When it last sounded.
    sounded: Option<f32>,
}

/// The two mesh entities the marks are drawn with.
struct Drawn {
    burn: (Entity, Handle<Mesh>),
    glow: (Entity, Handle<Mesh>),
}

/// The marks on the area's surfaces, and the blades that make them.
#[derive(Resource, Default)]
pub struct SaberMarks {
    marks: VecDeque<Mark>,
    blades: HashMap<Entity, Blade>,
    drawn: Option<Drawn>,
    /// Marks were laid or taken away since they were last drawn.
    changed: bool,
    /// When the burns were last drawn.
    burns_drawn: f32,
}

impl SaberMarks {
    /// How many pieces of marks there are.
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// The corners of every mark, in world space.
    pub fn points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.marks
            .iter()
            .flat_map(|m| m.points.iter().map(|(p, _)| *p))
    }

    /// Takes away every mark and forgets where every blade was.
    pub fn clear(&mut self) {
        self.changed |= !self.marks.is_empty();
        self.marks.clear();
        self.blades.clear();
    }

    /// Moves `blade` to `hilt` and `tip`, laying what it burns on the way.
    fn swing(
        &mut self,
        blade: Entity,
        (hilt, tip): (Vec3, Vec3),
        now: f32,
        _dt: f32,
        area: &Collision,
    ) {
        let mut state = self.blades.remove(&blade).unwrap_or_default();
        let moved = state.pose.map_or(f32::INFINITY, |(h, t)| {
            h.distance(hilt).max(t.distance(tip))
        });
        if moved < MIN_STEP * 0.5 && state.contact.is_some() {
            self.blades.insert(blade, state);
            return;
        }
        let from = state.pose.replace((hilt, tip));
        if moved > JUMP {
            state.contact = None;
        }
        let (from, steps) = match from {
            Some(from) if moved <= JUMP => (
                from,
                ((moved / TRACE_STEP).ceil() as usize).clamp(1, MOST_TRACES),
            ),
            _ => ((hilt, tip), 1),
        };
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let (h, p) = (from.0.lerp(hilt, t), from.1.lerp(tip, t));
            self.touch(&mut state, (h, p), now, area);
        }
        self.blades.insert(blade, state);
    }

    /// Where `blade` is to sound now, if it has burned something.
    fn sound(&mut self, blade: Entity, now: f32) -> Option<Vec3> {
        let blade = self.blades.get_mut(&blade)?;
        let at = blade.burned.take()?;
        if blade.sounded.is_some_and(|last| now - last < SOUND_SECS) {
            return None;
        }
        blade.sounded = Some(now);
        Some(at)
    }

    /// One trace of a blade.
    fn touch(&mut self, blade: &mut Blade, (hilt, tip): (Vec3, Vec3), now: f32, area: &Collision) {
        let hit = area.segment_hit(bevy_to_area(hilt), bevy_to_area(tip));
        let Some(hit) = hit else {
            if let Some(contact) = blade.contact.take() {
                self.finish(&contact, now, area);
            }
            return;
        };
        let (at, normal) = (area_to_bevy(hit.point), area_to_bevy(hit.normal));
        let fresh = Contact {
            at,
            normal,
            surface: hit.surface,
            run: 0.0,
            edge: None,
        };
        let Some(last) = blade.contact else {
            blade.contact = Some(fresh);
            return;
        };
        let moved = at - last.at;
        let same_drag = normal.dot(last.normal) > 0.7
            && moved.dot(last.normal).abs() < OFF_PLANE.max(moved.length() * 0.5)
            && moved.length() < MAX_STEP;
        if !same_drag {
            self.finish(&last, now, area);
            blade.contact = Some(fresh);
            return;
        }
        if moved.length() < MIN_STEP {
            return;
        }
        let edge = self.strip(&last, (at, normal, hit.surface), None, now, area);
        blade.burned = Some(at + normal * SOUND_OFF);
        blade.contact = Some(Contact {
            run: last.run + moved.length(),
            edge,
            ..fresh
        });
    }

    /// Narrows a drag to its end, just past where the blade left the surface.
    fn finish(&mut self, contact: &Contact, now: f32, area: &Collision) {
        let Some((_, along)) = contact.edge else {
            return;
        };
        let end = contact.at + along * END_LENGTH;
        self.strip(
            contact,
            (end, contact.normal, contact.surface),
            Some(TIP_SHARE),
            now,
            area,
        );
    }

    /// Lays the strip from `from` to `to`, and tells the edge it ends on.
    /// `end_share` is the width at its end; by default the drag widens.
    fn strip(
        &mut self,
        from: &Contact,
        (to, normal, surface): (Vec3, Vec3, Surface),
        end_share: Option<f32>,
        now: f32,
        area: &Collision,
    ) -> Option<([Vec3; 2], Vec3)> {
        let along = (to - from.at).reject_from(normal).try_normalize()?;
        let across = along.cross(normal);
        let length = (to - from.at).dot(along);
        let width_at = |run: f32| HALF_WIDTH * (run / TAPER).clamp(TIP_SHARE, 1.0);
        let start_width = width_at(from.run);
        let end_width =
            end_share.map_or_else(|| width_at(from.run + length), |share| HALF_WIDTH * share);
        // A sharp turn starts on an edge of its own: the last one would fold
        // the strip over itself.
        let start = match from.edge {
            Some((edge, way)) if way.dot(along) > 0.7 => edge,
            _ => [
                from.at - across * start_width,
                from.at + across * start_width,
            ],
        };
        let end = [to - across * end_width, to + across * end_width];
        let outline = [start[0], end[0], end[1], start[1]];

        let uv = |p: Vec3| {
            let d = p - from.at;
            let gone = d.dot(along);
            let half = start_width.lerp(end_width, (gone / length).clamp(0.0, 1.0));
            [
                (from.run + gone) / TEXTURE_METRES,
                0.5 + 0.5 * d.dot(across) / half,
            ]
        };
        let pieces = if surface == Surface::Terrain {
            vec![(on_terrain(outline, area), surface)]
        } else {
            cut_out(outline, normal, area)
        };
        for (piece, surface) in pieces {
            self.marks.push_back(Mark {
                points: piece
                    .into_iter()
                    .map(|p| (p + normal * LIFT, uv(p)))
                    .collect(),
                normal,
                laid: now,
                surface,
            });
            self.changed = true;
        }
        let over = self.marks.len().saturating_sub(MOST_MARKS);
        self.marks.drain(..over);
        Some((end, along))
    }

    /// Takes away the marks that are over, or whose surface is gone.
    fn expire(&mut self, now: f32, area: &Collision) {
        let before = self.marks.len();
        self.marks
            .retain(|m| now - m.laid < BURN_SECS && area.surface_active(m.surface));
        self.changed |= self.marks.len() != before;
    }
}

/// A strip's corners moved onto the terrain under them.
pub(crate) fn on_terrain(outline: [Vec3; 4], area: &Collision) -> Vec<Vec3> {
    outline
        .into_iter()
        .map(|p| match area.terrain_y(bevy_to_area(p)) {
            Some(y) if (y - p.y).abs() < 0.5 => Vec3::new(p.x, y, p.z),
            _ => p,
        })
        .collect()
}

/// The parts of the area's triangles that lie under `outline`, a convex
/// polygon on the plane of `normal`. Triangles that stand steeply to it, or
/// further than [`SLAB`] from it, are left out.
pub(crate) fn cut_out(
    outline: [Vec3; 4],
    normal: Vec3,
    area: &Collision,
) -> Vec<(Vec<Vec3>, Surface)> {
    let middle = outline.iter().sum::<Vec3>() / 4.0;
    // Each plane keeps the points where `point · normal >= distance`.
    let mut planes = Vec::with_capacity(6);
    for i in 0..4 {
        let side = outline[(i + 1) % 4] - outline[i];
        let Some(mut inward) = side.cross(normal).try_normalize() else {
            continue;
        };
        if inward.dot(middle - outline[i]) < 0.0 {
            inward = -inward;
        }
        planes.push((inward, inward.dot(outline[i])));
    }
    planes.push((normal, normal.dot(middle) - SLAB));
    planes.push((-normal, -normal.dot(middle) - SLAB));

    let pad = Vec3::splat(SLAB);
    let low = outline.into_iter().fold(middle, Vec3::min) - pad;
    let high = outline.into_iter().fold(middle, Vec3::max) + pad;
    let mut pieces: Vec<(Vec<Vec3>, Surface)> = Vec::new();
    let mut centres: Vec<Vec3> = Vec::new();
    area.visit_surfaces(bevy_to_area(low), bevy_to_area(high), |tri, surface| {
        if pieces.len() >= MOST_PIECES || area_to_bevy(tri.normal()).dot(normal).abs() < 0.5 {
            return;
        }
        let mut piece = vec![
            area_to_bevy(tri.a),
            area_to_bevy(tri.b),
            area_to_bevy(tri.c),
        ];
        for &(way, distance) in &planes {
            piece = keep_inside(&piece, way, distance);
            if piece.len() < 3 {
                return;
            }
        }
        // A two-sided surface can have the same triangle twice, which would
        // glow twice as bright.
        let centre = piece.iter().sum::<Vec3>() / piece.len() as f32;
        if centres.iter().any(|c| c.distance_squared(centre) < 1e-8) {
            return;
        }
        centres.push(centre);
        pieces.push((piece, surface));
    });
    pieces
}

/// The part of a convex polygon where `point · way >= distance`.
fn keep_inside(polygon: &[Vec3], way: Vec3, distance: f32) -> Vec<Vec3> {
    let mut kept = Vec::with_capacity(polygon.len() + 1);
    for (i, &p) in polygon.iter().enumerate() {
        let q = polygon[(i + 1) % polygon.len()];
        let (dp, dq) = (p.dot(way) - distance, q.dot(way) - distance);
        if dp >= 0.0 {
            kept.push(p);
        }
        if (dp > 0.0 && dq < 0.0) || (dp < 0.0 && dq > 0.0) {
            kept.push(p.lerp(q, dp / (dp - dq)));
        }
    }
    kept
}

/// The glow's colour `age` seconds after it was laid. Values above 1 bloom.
pub(crate) fn glow_colour(age: f32) -> Vec3 {
    const KEYS: [(f32, Vec3); 5] = [
        (0.0, Vec3::new(3.0, 2.2, 1.2)),
        (0.15, Vec3::new(2.4, 1.0, 0.2)),
        (0.5, Vec3::new(1.4, 0.35, 0.04)),
        (1.0, Vec3::new(0.4, 0.05, 0.0)),
        (GLOW_SECS, Vec3::ZERO),
    ];
    KEYS.windows(2)
        .find(|pair| age <= pair[1].0)
        .map_or(Vec3::ZERO, |pair| {
            let ((a, from), (b, to)) = (pair[0], pair[1]);
            from.lerp(to, ((age - a) / (b - a)).clamp(0.0, 1.0))
        })
}

/// How much of a burn is left `age` seconds after it was laid.
fn burn_strength(age: f32) -> f32 {
    ((BURN_SECS - age) / BURN_FADE_SECS).clamp(0.0, 1.0)
}

/// Follows every lit lightsaber, lays the marks it burns, and draws them.
#[allow(clippy::too_many_arguments)]
pub fn burn_marks(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<viewer::Game>>,
    walk: Option<Res<Walk>>,
    mut state: ResMut<SaberMarks>,
    mut sounds: Option<ResMut<CombatSoundQueue>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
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
    // Leaving an area takes its entities away, these two among them.
    if let Some(drawn) = &state.drawn
        && !(alive.contains(drawn.burn.0) && alive.contains(drawn.glow.0))
    {
        for (entity, _) in [&drawn.burn, &drawn.glow] {
            commands.entity(*entity).try_despawn();
        }
        state.drawn = None;
        state.clear();
    }
    let on = game.is_none_or(|g| g.menu.gameplay.graphics.saber_marks);
    let area = walk.as_ref().map(|w| w.collision.as_ref());
    let now = time.elapsed_secs();
    match area {
        Some(area) if on && !area.is_empty() => {
            state.expire(now, area);
            let eye = camera.iter().next().map(GlobalTransform::translation);
            let mut lit = HashSet::new();
            for (entity, anchor, place, visible) in &anchors {
                let hilt = place.translation();
                if !anchor.lit
                    || !anchor.saber
                    || visible.is_some_and(|v| !v.get())
                    || !place.affine().is_finite()
                    || eye.is_some_and(|eye| eye.distance_squared(hilt) > RANGE * RANGE)
                {
                    continue;
                }
                lit.insert(entity);
                let blade = state.blades.entry(entity).or_default();
                blade.lit_secs += time.delta_secs();
                if blade.lit_secs < IGNITE_SECS {
                    continue;
                }
                let tip = place.transform_point(Vec3::Y * BLADE_LENGTH);
                state.swing(entity, (hilt, tip), now, time.delta_secs(), area);
                if let Some(at) = state.sound(entity, now)
                    && let Some(sounds) = sounds.as_deref_mut()
                {
                    let sound = CombatSoundEvent::one_shot(SABER_SCORCH, at, SABER_SCORCH_GAIN);
                    sounds.0.push(sound.with_voice(entity));
                }
            }
            // A blade put out mid-drag still ends its mark in a point.
            let out: Vec<Entity> = state
                .blades
                .keys()
                .filter(|e| !lit.contains(*e))
                .copied()
                .collect();
            for entity in out {
                if let Some(contact) = state.blades.remove(&entity).and_then(|b| b.contact) {
                    state.finish(&contact, now, area);
                }
            }
        }
        _ => state.clear(),
    }

    let Some(newest) = state.marks.back().map(|m| m.laid) else {
        if std::mem::take(&mut state.changed)
            && let Some(drawn) = &state.drawn
        {
            for (entity, _) in [&drawn.burn, &drawn.glow] {
                commands.entity(*entity).try_insert(Visibility::Hidden);
            }
        }
        return;
    };
    let drawn = state
        .drawn
        .get_or_insert_with(|| spawn(&mut commands, &mut meshes, &mut materials, &mut images));
    // The glow cools every frame; a burn changes only near its end.
    let glowing = now - newest < GLOW_SECS + 0.1;
    let fading = state
        .marks
        .front()
        .is_some_and(|m| now - m.laid > BURN_SECS - BURN_FADE_SECS);
    let changed = state.changed;
    let wait = now - state.burns_drawn;
    if (changed || fading) && !(0.0..BURN_REDRAW_SECS).contains(&wait) {
        state.changed = false;
        state.burns_drawn = now;
        let mesh = mesh_of(
            state
                .marks
                .iter()
                .map(|m| (m, [1.0, 1.0, 1.0, burn_strength(now - m.laid)])),
        );
        show(&mut commands, &mut meshes, &drawn.burn, mesh);
    }
    if changed || glowing {
        let mesh = mesh_of(
            state
                .marks
                .iter()
                .filter(|m| now - m.laid < GLOW_SECS)
                .map(|m| (m, glow_colour(now - m.laid).extend(1.0).to_array())),
        );
        show(&mut commands, &mut meshes, &drawn.glow, mesh);
    }
}

/// Puts a freshly built mesh on its entity, or hides it when there is none.
pub(crate) fn show(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    (entity, handle): &(Entity, Handle<Mesh>),
    mesh: Option<Mesh>,
) {
    let visibility = if let Some(mesh) = mesh
        && let Some(mut slot) = meshes.get_mut(handle)
    {
        *slot = mesh;
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    commands.entity(*entity).try_insert(visibility);
}

/// One mesh of all the marks given, each in its colour. `None` when there
/// are none.
pub(crate) fn mesh_of<'a>(marks: impl Iterator<Item = (&'a Mark, [f32; 4])>) -> Option<Mesh> {
    // Most pieces have four or five corners.
    let room = marks.size_hint().0 * 5;
    let mut at = Vec::with_capacity(room);
    let mut normals = Vec::with_capacity(room);
    let mut uvs = Vec::with_capacity(room);
    let mut colours = Vec::with_capacity(room);
    let mut indices: Vec<u32> = Vec::with_capacity(room * 2);
    for (mark, colour) in marks {
        let first = at.len() as u32;
        for (p, uv) in &mark.points {
            at.push(p.to_array());
            uvs.push(*uv);
            normals.push(mark.normal.to_array());
            colours.push(colour);
        }
        for i in 1..(mark.points.len() as u32).saturating_sub(1) {
            indices.extend([first, first + i, first + i + 1]);
        }
    }
    (!indices.is_empty()).then(|| build_mesh(at, normals, uvs, colours, indices))
}

pub(crate) fn build_mesh(
    at: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colours)
    .with_inserted_indices(Indices::U32(indices))
}

/// A hidden entity that draws marks on surfaces with `texture`. [`show`] gives
/// it its marks.
pub(crate) fn spawn_marks(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    texture: Image,
    (alpha_mode, depth_bias, name): (AlphaMode, f32, &'static str),
) -> (Entity, Handle<Mesh>) {
    // One triangle with no area, so the mesh is never empty.
    let mesh = meshes.add(build_mesh(
        vec![[0.0; 3]; 3],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![[0.0; 2]; 3],
        vec![[0.0; 4]; 3],
        vec![0, 1, 2],
    ));
    let material = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(texture)),
        unlit: true,
        fog_enabled: alpha_mode != AlphaMode::Add,
        alpha_mode,
        cull_mode: None,
        depth_bias,
        ..default()
    });
    let entity = commands
        .spawn((
            Name::new(name),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            Visibility::Hidden,
            NotShadowCaster,
            NoFrustumCulling,
        ))
        .id();
    (entity, mesh)
}

/// The burn's and the glow's entities, hidden until they have a mark.
fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Drawn {
    let burn = (AlphaMode::Blend, BURN_ORDER, "lightsaber burns");
    let glow = (AlphaMode::Add, GLOW_ORDER, "lightsaber glow");
    Drawn {
        burn: spawn_marks(commands, meshes, materials, images, burn_texture(), burn),
        glow: spawn_marks(commands, meshes, materials, images, glow_texture(), glow),
    }
}

const TEXTURE_SIZE: (u32, u32) = (128, 32);

/// Smooth noise from 0 to 1 that repeats every `cells` along `x`.
pub(crate) fn noise(x: f32, y: f32, cells: u32, seed: u32) -> f32 {
    let value = |i: i32, j: i32| {
        let i = i.rem_euclid(cells as i32) as u32;
        let mut h = i
            .wrapping_mul(0x9E37_79B1)
            .wrapping_add((j as u32).wrapping_mul(0x85EB_CA77))
            .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
        ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
    };
    let (i, j) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (smooth(x - i), smooth(y - j));
    let (i, j) = (i as i32, j as i32);
    let top = value(i, j).lerp(value(i + 1, j), fx);
    let bottom = value(i, j + 1).lerp(value(i + 1, j + 1), fx);
    top.lerp(bottom, fy)
}

/// A texture that repeats along the drag. `texel` is given how far across the
/// strip a point is (0 in the middle, 1 at either edge) and its two noises.
fn texture(texel: impl Fn(f32, f32, f32) -> [f32; 4]) -> Image {
    paint(TEXTURE_SIZE, ImageAddressMode::Repeat, |u, v| {
        let coarse = noise(u * 10.0, v * 3.0, 10, 1);
        let fine = noise(u * 40.0, v * 10.0, 40, 2);
        texel((v * 2.0 - 1.0).abs(), coarse, fine)
    })
}

/// An image made by asking `texel` for the colour at each `(u, v)`.
pub(crate) fn paint(
    (width, height): (u32, u32),
    along: ImageAddressMode,
    texel: impl Fn(f32, f32) -> [f32; 4],
) -> Image {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            data.extend(texel(u, v).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: along,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// How strong a band is `across` the strip: whole in the middle, nothing from
/// `edge` outwards.
pub(crate) fn band(across: f32, edge: f32) -> f32 {
    let t = (1.0 - across / edge).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A near-black scorch with a ragged edge.
fn burn_texture() -> Image {
    texture(|across, coarse, fine| {
        let edge = 0.6 + 0.35 * coarse;
        let soot = band(across, edge);
        let alpha = (soot * 1.6).min(1.0) * (0.75 + 0.2 * fine);
        [0.05, 0.04, 0.035, alpha]
    })
}

/// A white line with a soft halo; its colour comes from the marks.
fn glow_texture() -> Image {
    texture(|across, coarse, fine| {
        let core = band(across, 0.3 + 0.12 * coarse);
        let halo = 0.3 * band(across, 0.95);
        let alpha = (core * (0.8 + 0.2 * fine) + halo).min(1.0);
        [1.0, 1.0, 1.0, alpha]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_drawn_before_the_effects_near_them() {
        // The more negative number is drawn first. Lightsaber effects stay
        // within a metre of 0.
        assert!(BURN_ORDER < GLOW_ORDER);
        assert!(GLOW_ORDER < -100.0);
        // The sky's effects still come before everything else.
        assert!(BURN_ORDER > viewer::skydome::SKY_FX_SORT_BIAS);
    }
    use swtor_world::collision::Triangle;

    /// A wall on the plane x = 1, 4 m wide and 4 m high, as two triangles.
    fn wall() -> Collision {
        let p = |y: f32, z: f32| bevy_to_area(Vec3::new(1.0, y, z));
        Collision::from_triangles([
            Triangle::new(p(0.0, -2.0), p(4.0, -2.0), p(4.0, 2.0)),
            Triangle::new(p(0.0, -2.0), p(4.0, 2.0), p(0.0, 2.0)),
        ])
    }

    /// Swings a blade pointing at the wall from `from` to `to` along z.
    fn drag(marks: &mut SaberMarks, area: &Collision, from: f32, to: f32, frames: usize) {
        for i in 0..=frames {
            let z = from.lerp(to, i as f32 / frames as f32);
            let hilt = Vec3::new(0.3, 1.0, z);
            let pose = (hilt, hilt + Vec3::X);
            marks.swing(Entity::PLACEHOLDER, pose, i as f32 / 60.0, 1.0 / 60.0, area);
        }
    }

    fn area_of(marks: &SaberMarks) -> f32 {
        marks
            .marks
            .iter()
            .flat_map(|m| {
                (1..m.points.len() - 1).map(|i| {
                    let p = |k: usize| m.points[k].0;
                    (p(i) - p(0)).cross(p(i + 1) - p(0)).length() / 2.0
                })
            })
            .sum()
    }

    #[test]
    fn a_drag_lays_one_unbroken_line_on_the_wall() {
        let (area, mut marks) = (wall(), SaberMarks::default());
        drag(&mut marks, &area, -1.0, 1.0, 40);
        assert!(!marks.is_empty());
        for p in marks.points() {
            assert!((p.x - (1.0 - LIFT)).abs() < 1e-4, "off the wall: {p}");
            assert!((p.y - 1.0).abs() <= HALF_WIDTH + 1e-4);
        }
        // 2 m long and 0.1 m wide, less the taper: no gaps and no overlaps.
        let covered = area_of(&marks);
        assert!((0.185..0.2).contains(&covered), "covers {covered} m²");
    }

    #[test]
    fn a_slow_or_a_fast_swing_covers_the_same_length() {
        for frames in [3, 400] {
            let (area, mut marks) = (wall(), SaberMarks::default());
            drag(&mut marks, &area, -0.8, 0.8, frames);
            let (low, high) = marks
                .points()
                .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.z), h.max(p.z)));
            assert!(low < -0.75 && high > 0.75, "{frames} frames: {low}..{high}");
        }
    }

    #[test]
    fn marks_stop_at_the_wall_s_edge() {
        let (area, mut marks) = (wall(), SaberMarks::default());
        drag(&mut marks, &area, 1.0, 3.0, 40);
        let far = marks.points().map(|p| p.z).fold(f32::MIN, f32::max);
        assert!((1.9..=2.0 + 1e-3).contains(&far), "reaches {far}");
    }

    #[test]
    fn a_still_blade_a_short_blade_and_a_moved_body_leave_nothing() {
        let area = wall();
        let mut marks = SaberMarks::default();
        for i in 0..30 {
            let pose = (Vec3::new(0.3, 1.0, 0.0), Vec3::new(1.3, 1.0, 0.0));
            marks.swing(
                Entity::PLACEHOLDER,
                pose,
                i as f32 / 60.0,
                1.0 / 60.0,
                &area,
            );
        }
        assert!(marks.is_empty());
        for i in 0..30 {
            let z = i as f32 / 30.0;
            let pose = (Vec3::new(-1.0, 1.0, z), Vec3::new(0.0, 1.0, z));
            marks.swing(
                Entity::PLACEHOLDER,
                pose,
                i as f32 / 60.0,
                1.0 / 60.0,
                &area,
            );
        }
        assert!(marks.is_empty());
        let mut marks = SaberMarks::default();
        for (i, y) in [-9.0, 1.0].into_iter().enumerate() {
            let pose = (Vec3::new(0.3, y, 0.0), Vec3::new(1.3, y, 0.0));
            marks.swing(
                Entity::PLACEHOLDER,
                pose,
                i as f32 / 60.0,
                1.0 / 60.0,
                &area,
            );
        }
        assert!(marks.is_empty());
    }

    #[test]
    fn a_corner_starts_a_new_drag_and_marks_lie_on_both_sides() {
        let p = |x: f32, y: f32, z: f32| bevy_to_area(Vec3::new(x, y, z));
        // The wall at x = 1 and a floor at y = 0.
        let area = Collision::from_triangles([
            Triangle::new(p(1.0, 0.0, -9.0), p(1.0, 9.0, -9.0), p(1.0, 0.0, 9.0)),
            Triangle::new(p(1.0, 0.0, -9.0), p(1.0, 0.0, 9.0), p(-9.0, 0.0, -9.0)),
        ]);
        let mut marks = SaberMarks::default();
        for i in 0..=60 {
            let angle = -1.4 * i as f32 / 60.0;
            let hilt = Vec3::new(0.4, 0.5, -3.0);
            let tip = hilt + Vec3::new(angle.cos(), angle.sin(), 0.0) * 1.2;
            marks.swing(
                Entity::PLACEHOLDER,
                (hilt, tip),
                i as f32 / 60.0,
                1.0 / 60.0,
                &area,
            );
        }
        let on_wall = marks.points().filter(|p| (p.x - 1.0).abs() < 0.01).count();
        let on_floor = marks.points().filter(|p| p.y.abs() < 0.01).count();
        assert!(on_wall > 4 && on_floor > 4, "{on_wall} and {on_floor}");
        for p in marks.points() {
            assert!((p.x - 1.0).abs() < 0.01 || p.y.abs() < 0.01, "floats: {p}");
        }
    }

    #[test]
    fn a_drag_on_sloping_terrain_follows_the_ground() {
        use fmt_swtor::hms::{Sample, Tile};
        // 8 by 8 points, 2 m apart, climbing half a metre from each to the
        // next along x.
        let samples = (0..64u16)
            .map(|n| Sample {
                i: n % 8,
                j: n / 8,
                height: 0.1 + 0.05 * f32::from(n % 8),
                tangent: [1.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
            })
            .collect();
        let mut area = Collision::default();
        area.add_terrain_tiles(&[swtor_world::terrain::PlacedTile {
            room: "outdoor".into(),
            instance: 1,
            asset: "ground.hms".into(),
            position: [0.0; 3],
            turn: fmt_swtor::math::Quat::IDENTITY,
            scale: [1.0; 3],
            tile: Tile {
                samples,
                triangles: vec![],
                lod_triangles: vec![],
                layers: 1,
                lowest: 0.1,
                unknown: 0,
                field: None,
            },
        }]);
        let ground = |x: f32, z: f32| {
            area.terrain_y(bevy_to_area(Vec3::new(x, 0.0, z)))
                .expect("on the tile")
        };
        assert!((ground(1.0, 0.0) - ground(-1.0, 0.0) - 0.5).abs() < 1e-3);
        let mut marks = SaberMarks::default();
        for i in 0..=60 {
            let x = -1.5 + i as f32 / 20.0;
            let hilt = Vec3::new(x, ground(x, 0.3) + 0.6, 0.3);
            let pose = (hilt, hilt + Vec3::NEG_Y);
            marks.swing(
                Entity::PLACEHOLDER,
                pose,
                i as f32 / 60.0,
                1.0 / 60.0,
                &area,
            );
        }
        assert!(marks.len() > 20, "{} pieces", marks.len());
        for p in marks.points() {
            let above = p.y - ground(p.x, p.z);
            assert!((0.0..0.01).contains(&above), "{above} m above the ground");
        }
    }

    #[test]
    #[ignore = "prints a timing"]
    fn the_most_marks_draw_quickly() {
        let (area, mut marks) = (wall(), SaberMarks::default());
        while marks.len() < MOST_MARKS {
            marks.blades.clear();
            drag(&mut marks, &area, -1.5, 1.5, 60);
        }
        let start = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(mesh_of(marks.marks.iter().map(|m| (m, [1.0; 4]))));
        }
        eprintln!("{} pieces: {:?} a mesh", marks.len(), start.elapsed() / 100);
    }

    #[test]
    fn a_glow_cools_and_a_burn_fades() {
        assert!(glow_colour(0.0).x > 1.0);
        assert_eq!(glow_colour(GLOW_SECS), Vec3::ZERO);
        assert_eq!(glow_colour(99.0), Vec3::ZERO);
        assert_eq!(burn_strength(5.0), 1.0);
        assert_eq!(burn_strength(BURN_SECS), 0.0);
        let (area, mut marks) = (wall(), SaberMarks::default());
        drag(&mut marks, &area, -1.0, 1.0, 40);
        marks.expire(5.0, &area);
        assert!(!marks.is_empty());
        marks.expire(BURN_SECS + 1.0, &area);
        assert!(marks.is_empty());
    }

    #[test]
    fn the_system_draws_a_lit_blade_s_marks_and_the_option_clears_them() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(16),
            ))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<SaberMarks>()
            .insert_resource(Walk {
                collision: std::sync::Arc::new(wall()),
                ..default()
            })
            .add_systems(Update, burn_marks);
        // The blade points along +Y of its anchor, turned here to face +X.
        let place = |z: f32| {
            GlobalTransform::from(
                Transform::from_xyz(0.3, 1.0, z)
                    .with_rotation(Quat::from_rotation_arc(Vec3::Y, Vec3::X)),
            )
        };
        let mut anchor = WeaponFxAnchor::new(
            "all_lightsaber_dynamic".into(),
            None,
            "blue".into(),
            "RIGHT",
        );
        let blade = app.world_mut().spawn((anchor.clone(), place(-1.0))).id();
        let sweep = |app: &mut App| {
            for i in 0..60 {
                let z = -1.0 + i as f32 / 30.0;
                *app.world_mut().get_mut::<GlobalTransform>(blade).unwrap() = place(z);
                app.update();
            }
        };
        sweep(&mut app);
        assert!(app.world().resource::<SaberMarks>().is_empty(), "unlit");

        anchor.lit = true;
        app.world_mut().entity_mut(blade).insert(anchor);
        sweep(&mut app);
        assert!(!app.world().resource::<SaberMarks>().is_empty());
        let shown = |app: &mut App| {
            let world = app.world_mut();
            let mut q = world.query::<(&Mesh3d, &Visibility)>();
            q.iter(world)
                .filter(|(_, v)| **v == Visibility::Visible)
                .count()
        };
        assert_eq!(shown(&mut app), 2, "the burn and the glow");

        // Leaving the area takes the two entities away; the marks go too.
        let world = app.world_mut();
        let gone: Vec<Entity> = world
            .query_filtered::<Entity, With<Mesh3d>>()
            .iter(world)
            .collect();
        for e in gone {
            world.despawn(e);
        }
        app.update();
        assert!(app.world().resource::<SaberMarks>().is_empty());
        sweep(&mut app);
        assert_eq!(shown(&mut app), 2, "marks come back in the next area");
    }

    #[test]
    fn a_blade_sounds_while_it_burns_and_not_while_it_rests() {
        let area = wall();
        let mut marks = SaberMarks::default();
        let blade = Entity::PLACEHOLDER;
        let mut heard = Vec::new();
        for i in 0..=120 {
            let now = i as f32 / 60.0;
            // A drag of one second, and a second at rest.
            let hilt = Vec3::new(0.3, 1.0, -1.0 + 2.0 * now.min(1.0));
            marks.swing(blade, (hilt, hilt + Vec3::X), now, 1.0 / 60.0, &area);
            heard.extend(marks.sound(blade, now).map(|_| now));
        }
        assert!((8..=11).contains(&heard.len()), "{heard:?}");
        assert!(heard.windows(2).all(|w| w[1] - w[0] >= SOUND_SECS - 1e-4));
        assert!(heard.iter().all(|t| *t <= 1.1), "{heard:?}");
    }

    #[test]
    fn fast_swing_leaves_continuous_marks_at_30_45_and_144_fps() {
        let area = wall();
        let mut areas = Vec::new();
        for fps in [30.0f32, 45.0, 144.0] {
            let mut marks = SaberMarks::default();
            let dt = 1.0 / fps;
            let duration = 0.1f32;
            let frames = (duration / dt).round() as usize;
            for i in 0..=frames {
                let t = i as f32 / frames as f32;
                let z = (-1.5f32).lerp(1.5, t);
                let hilt = Vec3::new(0.3, 1.0, z);
                marks.swing(
                    Entity::PLACEHOLDER,
                    (hilt, hilt + Vec3::X),
                    i as f32 * dt,
                    dt,
                    &area,
                );
            }
            assert!(!marks.is_empty(), "fps={fps} produced no marks");
            // Check that consecutive mark polygons have no gap wider than one mark step.
            let mut z_ranges: Vec<(f32, f32)> = marks
                .marks
                .iter()
                .map(|m| {
                    let min_z = m
                        .points
                        .iter()
                        .map(|(p, _)| p.z)
                        .fold(f32::INFINITY, f32::min);
                    let max_z = m
                        .points
                        .iter()
                        .map(|(p, _)| p.z)
                        .fold(f32::NEG_INFINITY, f32::max);
                    (min_z, max_z)
                })
                .collect();
            z_ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in z_ranges.windows(2) {
                let gap = w[1].0 - w[0].1;
                assert!(gap <= 0.02, "fps={fps} had gap {gap} between marks");
            }
            areas.push(area_of(&marks));
        }
        // 30 fps and 45 fps must cover the same area as 144 fps without dropped segments.
        for &a in &areas[..2] {
            assert!(
                (a - areas[2]).abs() <= areas[2] * 0.1,
                "fast swing area mismatch across frame rates: {areas:?}"
            );
        }
    }
}
