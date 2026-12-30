//! Which casters each shadow map draws.
//!
//! Bevy keeps a caster in a cascade when it touches the square the cascade's
//! map covers. The square is as wide as the longest diagonal of the slice of
//! the view the cascade shades, so much of it lies outside the slice, and a
//! caster there can only shade ground nobody sees. [`cull_cascade_casters`]
//! runs after Bevy's test. It drops the casters whose shadow cannot reach the
//! slice, and the small casters the game leaves out of its far cascades.
//!
//! A lamp's map is a square as well, and Bevy keeps every caster in it out to
//! the lamp's reach. [`cull_lamp_casters`] drops the casters outside the box
//! and the narrower rectangle that the lamp's shadow is read from.
//!
//! Bevy's `NotShadowCaster` takes an object out of every shadow map.
//! [`NoSunShadow`] and [`NoLampShadow`] take it out of one kind only, and the
//! same two systems drop the objects that carry them.
//!
//! [`track_lamp_casters`] then tells the renderer which lamps have casters that
//! stand still. The renderer keeps the maps of those lamps from one frame to
//! the next.

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{CascadesVisibleEntities, NoFrustumCulling, VisibleMeshEntities};
use bevy::ecs::entity::EntityHashMap;
use bevy::light::{CascadeShadowConfig, Cascades, NotShadowCaster, SimulationLightSystems};
use bevy::math::Vec3A;
use bevy::mesh::morph::MeshMorphWeights;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::pbr::SpotLightShadowRevision;
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use viewer::swtor_lights::{
    SWTOR_LIGHT_TYPE_DIRECTIONAL, SWTOR_LIGHT_TYPE_OMNI, SwtorLocalLightSource,
};

/// The most cascades a light draws, as in Bevy's `MAX_CASCADES_PER_LIGHT`.
const MAX_CASCADES: usize = 4;
/// How many of a cascade's texels the slice is widened by. The normal bias
/// moves a lookup by up to about 2.3 texels and the filter by up to 3.4.
const MARGIN_TEXELS: f32 = 6.0;
/// How far, in metres, the slice is widened as well, for leaves that sway out
/// of their box and for the depth bias.
const MARGIN_M: f32 = 0.5;
/// How far, in metres, a lamp's volume is widened, for the same leaves and for
/// the bias and the filter of its map.
const LAMP_MARGIN_M: f32 = 0.5;

/// A cascade that starts at least this far away, in metres, leaves out small
/// casters. The game does so in its cascades that start at 80 m, 91 m and
/// 130 m, for eight, six and four cascades.
const FAR_CASCADE_START_M: f32 = 75.0;
/// A caster with a smaller radius than this is in no far cascade.
const FAR_CASTER_MIN_RADIUS_M: f32 = 3.0;
/// A caster with this radius or more is in the far cascades at any distance.
const FAR_CASTER_ANY_DISTANCE_RADIUS_M: f32 = 20.0;
/// How far away the casters between those two sizes still cast.
const FAR_CASTER_MAX_DISTANCE_M: f32 = 300.0;

/// The radius in metres of the largest prop in a merged mesh. The mesh's own
/// box spans every prop in it, which says nothing about their size.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ShadowCasterRadius(pub f32);

/// Leaves an object out of the sun's shadow maps. Lamps still draw it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoSunShadow;

/// Leaves an object out of the shadow maps of lamps. The sun still draws it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoLampShadow;

/// The kinds of shadow map an object is drawn into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShadowCasterKind {
    /// The maps of the sun and of lamps.
    #[default]
    SunAndLamps,
    SunOnly,
    LampsOnly,
    /// No shadow map at all.
    Nothing,
}

impl ShadowCasterKind {
    pub fn new(sun: bool, lamps: bool) -> ShadowCasterKind {
        match (sun, lamps) {
            (true, true) => ShadowCasterKind::SunAndLamps,
            (true, false) => ShadowCasterKind::SunOnly,
            (false, true) => ShadowCasterKind::LampsOnly,
            (false, false) => ShadowCasterKind::Nothing,
        }
    }

    pub fn sun(self) -> bool {
        matches!(
            self,
            ShadowCasterKind::SunAndLamps | ShadowCasterKind::SunOnly
        )
    }

    pub fn lamps(self) -> bool {
        matches!(
            self,
            ShadowCasterKind::SunAndLamps | ShadowCasterKind::LampsOnly
        )
    }

    /// Gives a new object the marker of its kind. An object in no map gets
    /// Bevy's own marker, so Bevy never puts it in a list.
    pub fn mark(self, object: &mut EntityCommands) {
        match self {
            ShadowCasterKind::SunAndLamps => {}
            ShadowCasterKind::SunOnly => {
                object.insert(NoLampShadow);
            }
            ShadowCasterKind::LampsOnly => {
                object.insert(NoSunShadow);
            }
            ShadowCasterKind::Nothing => {
                object.insert(NotShadowCaster);
            }
        }
    }
}

/// How many casters each cascade had last frame, over every light and view.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CascadeCasterCounts {
    /// What Bevy's test kept.
    pub found: [usize; MAX_CASCADES],
    /// What is drawn.
    pub drawn: [usize; MAX_CASCADES],
}

/// How many casters the lamps' shadow maps had last frame, over every lamp.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LampCasterCounts {
    /// The lamps with a shadow map.
    pub lamps: usize,
    /// What Bevy's test kept.
    pub found: usize,
    /// What is drawn.
    pub drawn: usize,
}

/// Adds [`cull_cascade_casters`] and [`cull_lamp_casters`].
/// With `OPENHERO_SHADOW_CASTER_CULL=0` they drop only the casters marked
/// [`NoSunShadow`] or [`NoLampShadow`].
///
/// Adds [`track_lamp_casters`] as well, unless `OPENHERO_LAMP_SHADOW_CACHE=0`.
/// Every lamp's map is then drawn in every frame.
pub(crate) fn plugin(app: &mut App) {
    let off = std::env::var("OPENHERO_SHADOW_CASTER_CULL").is_ok_and(|v| v.trim() == "0");
    app.init_resource::<CascadeCasterCounts>()
        .init_resource::<LampCasterCounts>()
        .insert_resource(CullShadowCasters(!off))
        .add_systems(
            PostUpdate,
            (cull_cascade_casters, cull_lamp_casters)
                .after(SimulationLightSystems::CheckLightVisibility),
        );
    if std::env::var("OPENHERO_LAMP_SHADOW_CACHE").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    app.add_systems(PostUpdate, track_lamp_casters.after(cull_lamp_casters));
}

/// Whether the systems here drop the casters whose shadow nobody can see.
#[derive(Resource)]
struct CullShadowCasters(bool);

/// The part of the world whose casters can shade one slice of the view: the
/// slice's outline as the light sees it, stretched along the light. Each
/// plane holds its normal, which points inward, and its offset.
struct ShadowColumn {
    planes: [(Vec3A, f32); 8],
    len: usize,
}

impl ShadowColumn {
    /// The column of the slice with these corners in the world, widened by
    /// `margin` metres. `right` and `up` are the light's own axes.
    fn new(corners: &[Vec3A; 8], right: Vec3A, up: Vec3A, margin: f32) -> ShadowColumn {
        let points = corners.map(|corner| Vec2::new(corner.dot(right), corner.dot(up)));
        let (outline, count) = convex_outline(points);
        let mut column = ShadowColumn {
            planes: [(Vec3A::ZERO, 0.0); 8],
            len: 0,
        };
        for edge in outline[..count].windows(2) {
            let along = edge[1] - edge[0];
            let length = along.length();
            if length < 1e-4 || column.len == column.planes.len() {
                continue;
            }
            // The outline runs counterclockwise, so its inside is on the left.
            let inward = Vec2::new(-along.y, along.x) / length;
            column.planes[column.len] = (
                right * inward.x + up * inward.y,
                margin - inward.dot(edge[0]),
            );
            column.len += 1;
        }
        column
    }

    /// Whether a box can shade the slice. `axes` are the box's half edges in
    /// the world.
    fn reaches(&self, centre: Vec3A, axes: &[Vec3A; 3]) -> bool {
        box_touches(&self.planes[..self.len], centre, axes)
    }
}

/// Whether a box has a part on the inner side of every plane. `axes` are the
/// box's half edges in the world.
fn box_touches(planes: &[(Vec3A, f32)], centre: Vec3A, axes: &[Vec3A; 3]) -> bool {
    planes.iter().all(|&(normal, offset)| {
        let radius =
            normal.dot(axes[0]).abs() + normal.dot(axes[1]).abs() + normal.dot(axes[2]).abs();
        normal.dot(centre) + offset + radius >= 0.0
    })
}

/// A caster's box in the world, as its centre and its three half edges.
fn world_box(aabb: &Aabb, transform: &GlobalTransform) -> (Vec3A, [Vec3A; 3]) {
    let to_world = transform.affine();
    (
        to_world.transform_point3a(aabb.center),
        [
            to_world.matrix3.x_axis * aabb.half_extents.x,
            to_world.matrix3.y_axis * aabb.half_extents.y,
            to_world.matrix3.z_axis * aabb.half_extents.z,
        ],
    )
}

/// The part of the world where a caster can shade something `lamp` lights.
///
/// The lamp lights points inside its box, and it reads its shadow map only
/// inside the map's rectangle. Both shapes are convex and hold the lamp, so
/// everything between the lamp and such a point is inside both of them.
///
/// The light of a directional lamp does not start at the lamp. It crosses the
/// whole box, so the part of the box behind the lamp counts as well.
fn lamp_volume(lamp: &SwtorLocalLightSource, at: Vec3A) -> Vec<(Vec3A, f32)> {
    let ahead = Vec3A::from(lamp.dir);
    let right = Vec3A::from(lamp.proj_right);
    let up = Vec3A::from(lamp.proj_up);
    let half = lamp.half_extents.max(Vec3::splat(0.1));
    let mut planes = Vec::with_capacity(10);
    let mut add = |normal: Vec3A, reach: f32| {
        planes.push((normal, reach + LAMP_MARGIN_M - normal.dot(at)));
    };
    let behind = if lamp.light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL {
        half.z
    } else {
        0.0
    };
    add(ahead, behind);
    add(-ahead, half.z);
    // A spot's light is not held to the sides of its box.
    if matches!(
        lamp.light_type,
        SWTOR_LIGHT_TYPE_OMNI | SWTOR_LIGHT_TYPE_DIRECTIONAL
    ) {
        for (side, reach) in [(right, half.x), (up, half.y)] {
            add(side, reach);
            add(-side, reach);
        }
    }
    if let Some(tan) = lamp.shadow_half_tangents() {
        for (side, tan) in [(right, tan.x), (up, tan.y)] {
            for side in [side, -side] {
                add((ahead * tan + side).normalize(), 0.0);
            }
        }
    }
    planes
}

/// The convex outline of eight points, counterclockwise. The first point is
/// repeated at the end. Also returns how many entries are in use.
fn convex_outline(mut points: [Vec2; 8]) -> ([Vec2; 16], usize) {
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut outline = [Vec2::ZERO; 16];
    let mut len = 0;
    let mut add = |point: Vec2, floor: usize, len: &mut usize| {
        while *len >= floor
            && (outline[*len - 1] - outline[*len - 2]).perp_dot(point - outline[*len - 1]) <= 0.0
        {
            *len -= 1;
        }
        outline[*len] = point;
        *len += 1;
    };
    for &point in &points {
        add(point, 2, &mut len);
    }
    let floor = len + 1;
    for &point in points[..7].iter().rev() {
        add(point, floor, &mut len);
    }
    (outline, len)
}

/// Whether the game leaves a caster out of its far cascades. The distance is
/// from the camera to the caster's centre.
fn too_small_for_far_cascade(radius: f32, distance: f32) -> bool {
    if radius < FAR_CASTER_MIN_RADIUS_M {
        return true;
    }
    if radius >= FAR_CASTER_ANY_DISTANCE_RADIUS_M {
        return false;
    }
    // About 183 m for the smallest, and 300 m from a radius of 15.6 m up.
    let reach_sq =
        (4500.0 * radius + 20_000.0).min(FAR_CASTER_MAX_DISTANCE_M * FAR_CASTER_MAX_DISTANCE_M);
    distance * distance >= reach_sq
}

/// Drops the casters marked [`NoSunShadow`] and those that cannot shade what a
/// cascade is sampled for. The lists stay sorted, which Bevy's extraction
/// needs.
fn cull_cascade_casters(
    on: Res<CullShadowCasters>,
    views: Query<(&GlobalTransform, &Projection)>,
    mut lights: Query<(
        &DirectionalLight,
        &GlobalTransform,
        &CascadeShadowConfig,
        &Cascades,
        &mut CascadesVisibleEntities,
    )>,
    casters: Query<(
        Has<NoSunShadow>,
        Has<NoFrustumCulling>,
        Option<&Aabb>,
        &GlobalTransform,
        Option<&ShadowCasterRadius>,
    )>,
    mut counts: ResMut<CascadeCasterCounts>,
) {
    let mut now = CascadeCasterCounts::default();
    for (light, light_transform, config, cascades, mut visible) in &mut lights {
        if !light.shadow_maps_enabled {
            continue;
        }
        let rotation = light_transform.rotation();
        let right = Vec3A::from(rotation * Vec3::X);
        let up = Vec3A::from(rotation * Vec3::Y);
        for (view, lists) in &mut visible.entities {
            let view_parts = views.get(*view).ok().zip(cascades.cascades.get(view));
            for (index, list) in lists.iter_mut().enumerate() {
                let slot = index.min(MAX_CASCADES - 1);
                now.found[slot] += list.entities.len();
                // What the cascade is sampled for, or `None` to keep every
                // caster that is not marked.
                let mut sampled = None;
                if on.0
                    && let Some(((view_transform, projection), view_cascades)) = view_parts
                    && let Some(cascade) = view_cascades.get(index)
                    && let Some(&far) = config.bounds.get(index)
                {
                    // The same slice Bevy fits the cascade's map around.
                    let near = match index.checked_sub(1) {
                        Some(before) => (1.0 - config.overlap_proportion) * config.bounds[before],
                        None => config.minimum_distance,
                    };
                    let from_view = view_transform.affine();
                    let corners = projection
                        .get_frustum_corners(-near, -far)
                        .map(|corner| from_view.transform_point3a(corner));
                    let margin = MARGIN_TEXELS * cascade.texel_size + MARGIN_M;
                    let column = ShadowColumn::new(&corners, right, up, margin);
                    let eye = view_transform.translation_vec3a();
                    let far_cascade = near >= FAR_CASCADE_START_M;
                    sampled = Some((column, eye, far_cascade));
                }
                list.entities.retain(|&caster| {
                    let Ok((marked, never_culled, aabb, transform, largest)) = casters.get(caster)
                    else {
                        return true;
                    };
                    if marked {
                        return false;
                    }
                    // A caster without a box, or one never culled, stays.
                    let (Some((column, eye, far_cascade)), Some(aabb), false) =
                        (&sampled, aabb, never_culled)
                    else {
                        return true;
                    };
                    let (centre, axes) = world_box(aabb, transform);
                    if *far_cascade {
                        let own = (axes[0].length_squared()
                            + axes[1].length_squared()
                            + axes[2].length_squared())
                        .sqrt();
                        // A merged mesh is as near as its nearest prop could
                        // be.
                        let radius = largest.map_or(own, |r| r.0.min(own));
                        let distance = (centre.distance(*eye) - (own - radius)).max(0.0);
                        if too_small_for_far_cascade(radius, distance) {
                            return false;
                        }
                    }
                    column.reaches(centre, &axes)
                });
                now.drawn[slot] += list.entities.len();
            }
        }
    }
    counts.set_if_neq(now);
}

/// Drops the casters marked [`NoLampShadow`] and those that cannot shade what a
/// lamp's shadow map is read for. The lists stay sorted, which Bevy's
/// extraction needs. A spot light that is not one of the game's lamps loses
/// only the marked casters, and it is not counted.
fn cull_lamp_casters(
    on: Res<CullShadowCasters>,
    mut lamps: Query<(
        &SpotLight,
        &GlobalTransform,
        &ViewVisibility,
        Option<&SwtorLocalLightSource>,
        &mut VisibleMeshEntities,
    )>,
    casters: Query<(
        Has<NoLampShadow>,
        Has<NoFrustumCulling>,
        Option<&Aabb>,
        &GlobalTransform,
    )>,
    mut counts: ResMut<LampCasterCounts>,
) {
    let mut now = LampCasterCounts::default();
    for (light, placed, seen, source, mut list) in &mut lamps {
        // Bevy draws no map for a lamp whose reach the camera cannot see, and
        // leaves its old list as it was.
        if !light.shadow_maps_enabled || !seen.get() {
            continue;
        }
        let found = list.entities.len();
        let volume = source
            .filter(|_| on.0)
            .map(|source| lamp_volume(source, placed.translation_vec3a()));
        list.entities.retain(|&caster| {
            let Ok((marked, never_culled, aabb, transform)) = casters.get(caster) else {
                return true;
            };
            if marked {
                return false;
            }
            // A caster without a box, or one never culled, stays.
            let (Some(volume), Some(aabb), false) = (&volume, aabb, never_culled) else {
                return true;
            };
            let (centre, axes) = world_box(aabb, transform);
            box_touches(volume, centre, &axes)
        });
        if source.is_some() {
            now.lamps += 1;
            now.found += found;
            now.drawn += list.entities.len();
        }
    }
    counts.set_if_neq(now);
}

/// What the casters of one lamp were in the last frame.
struct LampCasters {
    casters: Vec<Entity>,
    revision: u64,
    /// The frame in which the lamp was last in view.
    frame: u64,
}

/// Gives a lamp's [`SpotLightShadowRevision`] a new number whenever its shadow
/// map could look different.
///
/// That is the case when a caster came, left, moved or changed its mesh. A
/// character moves its bones all the time, and a plant sways in the wind on
/// the graphics card, so a lamp with one of them gets a new number in every
/// frame. The renderer itself notices new materials and a lamp that moved.
#[allow(clippy::type_complexity)]
fn track_lamp_casters(
    mut commands: Commands,
    mut lamps: Query<(
        Entity,
        &SpotLight,
        &ViewVisibility,
        &VisibleMeshEntities,
        Option<&mut SpotLightShadowRevision>,
    )>,
    casters: Query<(
        Ref<GlobalTransform>,
        Option<Ref<Mesh3d>>,
        Has<SkinnedMesh>,
        Has<MeshMorphWeights>,
        Has<MeshMaterial3d<viewer::vegetation::VegetationMaterial>>,
    )>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    mut known: Local<EntityHashMap<LampCasters>>,
    mut last_revision: Local<u64>,
    mut frame: Local<u64>,
) {
    *frame += 1;
    let changed_meshes: HashSet<AssetId<Mesh>> = mesh_events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect();
    let stands_still = |&caster: &Entity| {
        let Ok((place, mesh, skinned, morphed, sways)) = casters.get(caster) else {
            return false;
        };
        !(skinned || morphed || sways || place.is_changed())
            && mesh.is_none_or(|mesh| !mesh.is_changed() && !changed_meshes.contains(&mesh.id()))
    };
    for (lamp, light, seen, list, revision) in &mut lamps {
        if !light.shadow_maps_enabled || !seen.get() {
            continue;
        }
        let new = LampCasters {
            casters: Vec::new(),
            revision: 0,
            frame: 0,
        };
        let state = known.entry(lamp).or_insert(new);
        let same = state.revision != 0
            && state.casters == list.entities
            && list.entities.iter().all(stands_still);
        state.frame = *frame;
        if !same {
            state.casters.clone_from(&list.entities);
            *last_revision += 1;
            state.revision = *last_revision;
        }
        let now = SpotLightShadowRevision(state.revision);
        match revision {
            Some(mut revision) => {
                revision.set_if_neq(now);
            }
            None => {
                commands.entity(lamp).insert(now);
            }
        }
    }
    // Nobody watched the casters of a lamp that was out of view, so it starts
    // with a new number when it comes back.
    known.retain(|_, state| state.frame == *frame);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::visibility::SetViewVisibility;
    use bevy::light::cascade::Cascade;

    const BOUNDS: [f32; 4] = [8.0, 32.0, 126.0, 500.0];

    /// A camera at the origin that looks along -Z, under a sun straight
    /// overhead, with every caster in the lists of all four cascades.
    fn scene(on: bool, spawn: impl FnOnce(&mut World) -> Vec<Entity>) -> (App, Entity, Entity) {
        let mut app = App::new();
        app.init_resource::<CascadeCasterCounts>()
            .insert_resource(CullShadowCasters(on))
            .add_systems(Update, cull_cascade_casters);
        let world = app.world_mut();
        let view = world
            .spawn((
                GlobalTransform::IDENTITY,
                Projection::Perspective(PerspectiveProjection {
                    fov: 50f32.to_radians(),
                    aspect_ratio: 16.0 / 9.0,
                    ..default()
                }),
            ))
            .id();
        let mut casters = spawn(world);
        casters.sort_unstable();
        let mut cascades = Cascades::default();
        cascades.cascades.insert(
            view,
            BOUNDS
                .iter()
                .map(|far| Cascade {
                    texel_size: far * 1.9 / 2048.0,
                    ..default()
                })
                .collect(),
        );
        let mut visible = CascadesVisibleEntities::default();
        visible.entities.insert(
            view,
            vec![VisibleMeshEntities { entities: casters }; BOUNDS.len()],
        );
        let light = world
            .spawn((
                DirectionalLight {
                    shadow_maps_enabled: true,
                    ..default()
                },
                GlobalTransform::from(
                    Transform::from_xyz(0.0, 1.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z),
                ),
                CascadeShadowConfig {
                    bounds: BOUNDS.to_vec(),
                    overlap_proportion: 0.1,
                    minimum_distance: 0.1,
                },
                cascades,
                visible,
            ))
            .id();
        app.update();
        (app, light, view)
    }

    fn cube(at: Vec3, half: f32) -> (Aabb, GlobalTransform) {
        (
            Aabb::from_min_max(Vec3::splat(-half), Vec3::splat(half)),
            GlobalTransform::from_translation(at),
        )
    }

    /// The cascades that still draw `caster`.
    fn cascades_of(app: &App, light: Entity, view: Entity, caster: Entity) -> Vec<usize> {
        app.world()
            .get::<CascadesVisibleEntities>(light)
            .unwrap()
            .entities
            .get(&view)
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, list)| list.entities.contains(&caster))
            .map(|(index, _)| index)
            .collect()
    }

    /// An omni lamp at the origin that looks straight down. Its box is 4 m
    /// wide, 12 m long and 8 m deep, and its map is as narrow as the box's
    /// proportions times `tan`.
    fn test_lamp(tan: f32) -> SwtorLocalLightSource {
        let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        );
        SwtorLocalLightSource {
            light_type: SWTOR_LIGHT_TYPE_OMNI,
            color: [1.0; 3],
            intensity: 1.0,
            range: 8.0,
            half_extents: Vec3::new(2.0, 6.0, 8.0),
            inv_rear_falloff: 1.0,
            dir,
            proj_right,
            proj_up,
            inner_angle: 0.5,
            outer_angle: 1.0,
            shadow_angle: tan.atan(),
            shadow_dead_zone: 0.1,
            shadow_depth_bias: 0.0,
            range_factor: 1.0,
            flags: viewer::swtor_lights::SWTOR_LIGHT_FLAG_CASTS_SHADOWS,
            gobo_uv_rect: [0.0; 4],
            falloff_v: -1.0,
            ramp_v: -1.0,
            room: "room_a".into(),
            restrict_to_room: false,
            fade: 1.0,
            target_fade: 1.0,
        }
    }

    fn touches(lamp: &SwtorLocalLightSource, at: Vec3, half: f32) -> bool {
        let volume = lamp_volume(lamp, Vec3A::ZERO);
        let axes = [Vec3A::X * half, Vec3A::Y * half, Vec3A::Z * half];
        box_touches(&volume, Vec3A::from(at), &axes)
    }

    #[test]
    fn a_lamp_draws_only_casters_in_its_box_and_its_picture() {
        let lamp = test_lamp(1.0);
        // A person under the lamp, and a pillar's edge at the side of the box.
        assert!(touches(&lamp, Vec3::new(0.0, -6.0, 0.0), 0.3));
        assert!(touches(&lamp, Vec3::new(2.6, -8.0, 0.0), 0.3));
        // Beside the box, below it and above the lamp.
        assert!(!touches(&lamp, Vec3::new(3.5, -8.0, 0.0), 0.3));
        assert!(!touches(&lamp, Vec3::new(0.0, -9.5, 0.0), 0.3));
        assert!(!touches(&lamp, Vec3::new(0.0, 1.5, 0.0), 0.3));
        // The box is 6 m long to this side, but close below the lamp the
        // picture is much narrower.
        assert!(!touches(&lamp, Vec3::new(0.0, -1.0, 5.0), 0.3));
        assert!(touches(&lamp, Vec3::new(0.0, -7.0, 5.0), 0.3));
        // A spot's light has no sides of a box, only those of its picture.
        let mut spot = test_lamp(4.0);
        assert!(!touches(&spot, Vec3::new(5.0, -7.0, 0.0), 0.3));
        spot.light_type = viewer::swtor_lights::SWTOR_LIGHT_TYPE_SPOT;
        assert!(touches(&spot, Vec3::new(5.0, -7.0, 0.0), 0.3));
        // The light of a directional lamp crosses its whole box, 8 m to each
        // side of the lamp, and its picture is as wide everywhere.
        let mut directional = test_lamp(1.0);
        directional.light_type = SWTOR_LIGHT_TYPE_DIRECTIONAL;
        assert!(touches(&directional, Vec3::new(0.0, 7.0, 5.0), 0.3));
        assert!(touches(&directional, Vec3::new(0.0, -1.0, 5.0), 0.3));
        assert!(!touches(&directional, Vec3::new(0.0, 9.5, 0.0), 0.3));
        assert!(!touches(&directional, Vec3::new(3.5, 7.0, 0.0), 0.3));
    }

    #[test]
    fn a_lamps_list_is_trimmed_and_stays_sorted() {
        let mut app = App::new();
        app.init_resource::<LampCasterCounts>()
            .insert_resource(CullShadowCasters(true))
            .add_systems(Update, cull_lamp_casters);
        let world = app.world_mut();
        let mut casters: Vec<Entity> = (0..20)
            .map(|i| {
                let x = if i % 2 == 0 { 0.0 } else { 9.0 };
                world.spawn(cube(Vec3::new(x, -5.0, 0.0), 0.5)).id()
            })
            .collect();
        // One without a box and one never culled, both far away.
        let far = Vec3::new(90.0, 0.0, 0.0);
        casters.push(world.spawn(GlobalTransform::from_translation(far)).id());
        casters.push(world.spawn((cube(far, 0.5), NoFrustumCulling)).id());
        casters.sort_unstable();
        let light = SpotLight {
            shadow_maps_enabled: true,
            ..default()
        };
        let list = VisibleMeshEntities { entities: casters };
        let lamp = world
            .spawn((light, GlobalTransform::IDENTITY, test_lamp(1.0), list))
            .id();
        world.get_mut::<ViewVisibility>(lamp).unwrap().set_visible();
        app.update();
        let kept = &app
            .world()
            .get::<VisibleMeshEntities>(lamp)
            .unwrap()
            .entities;
        assert_eq!(kept.len(), 12);
        assert!(kept.is_sorted());
        let counts = LampCasterCounts {
            lamps: 1,
            found: 22,
            drawn: 12,
        };
        assert_eq!(*app.world().resource::<LampCasterCounts>(), counts);
    }

    #[test]
    fn a_lamp_gets_a_new_revision_only_when_its_casters_change() {
        let mut app = App::new();
        app.add_message::<AssetEvent<Mesh>>()
            .add_systems(Update, track_lamp_casters);
        let world = app.world_mut();
        let mesh = AssetId::<Mesh>::from(bevy::asset::uuid::Uuid::from_u128(1));
        let handle = Handle::from(bevy::asset::uuid::Uuid::from_u128(1));
        let casters: Vec<Entity> = (0..3)
            .map(|_| {
                world
                    .spawn((GlobalTransform::IDENTITY, Mesh3d(handle.clone())))
                    .id()
            })
            .collect();
        let light = SpotLight {
            shadow_maps_enabled: true,
            ..default()
        };
        let list = VisibleMeshEntities {
            entities: casters[..2].to_vec(),
        };
        let lamp = world.spawn((light, GlobalTransform::IDENTITY, list)).id();
        world.get_mut::<ViewVisibility>(lamp).unwrap().set_visible();
        let mut last = None;
        // Whether the lamp got a new number since the last call.
        let mut renewed = |app: &mut App| {
            app.update();
            let now = app.world().get::<SpotLightShadowRevision>(lamp).copied();
            assert!(now.is_some());
            std::mem::replace(&mut last, now) != now
        };
        assert!(renewed(&mut app));
        assert!(!renewed(&mut app));
        assert!(!renewed(&mut app));

        let place = |app: &mut App, caster: Entity, x: f32| {
            *app.world_mut().get_mut::<GlobalTransform>(caster).unwrap() =
                GlobalTransform::from_xyz(x, 0.0, 0.0);
        };
        place(&mut app, casters[1], 1.0);
        assert!(renewed(&mut app), "a caster moved");
        assert!(!renewed(&mut app));
        place(&mut app, casters[2], 1.0);
        assert!(!renewed(&mut app), "an object the lamp does not reach");

        app.world_mut()
            .write_message(AssetEvent::Modified { id: mesh });
        assert!(renewed(&mut app), "a mesh changed");
        assert!(!renewed(&mut app));

        app.world_mut()
            .get_mut::<VisibleMeshEntities>(lamp)
            .unwrap()
            .entities
            .push(casters[2]);
        assert!(renewed(&mut app), "a caster came");
        assert!(!renewed(&mut app));

        // A caster moves while the lamp is out of view.
        app.world_mut()
            .entity_mut(lamp)
            .insert(ViewVisibility::HIDDEN);
        assert!(!renewed(&mut app));
        place(&mut app, casters[0], 2.0);
        assert!(!renewed(&mut app));
        app.world_mut()
            .get_mut::<ViewVisibility>(lamp)
            .unwrap()
            .set_visible();
        assert!(renewed(&mut app), "the lamp is in view again");
        assert!(!renewed(&mut app));

        // Bones move without a change of the character itself.
        app.world_mut()
            .entity_mut(casters[0])
            .insert(SkinnedMesh::default());
        assert!(renewed(&mut app));
        assert!(renewed(&mut app));
    }

    /// Twelve objects at one place. Three have no marker, three carry
    /// [`NoLampShadow`], three carry [`NoSunShadow`] and three carry both. The
    /// first of each three has a box, the second has none and the third is
    /// never culled.
    fn marked_casters(world: &mut World, at: Vec3) -> Vec<Entity> {
        let mut made = Vec::new();
        for (sun, lamps) in [(true, true), (true, false), (false, true), (false, false)] {
            for shape in 0..3 {
                let mut object = world.spawn(GlobalTransform::from_translation(at));
                if shape != 1 {
                    object.insert(cube(at, 0.5));
                }
                if shape == 2 {
                    object.insert(NoFrustumCulling);
                }
                if !sun {
                    object.insert(NoSunShadow);
                }
                if !lamps {
                    object.insert(NoLampShadow);
                }
                made.push(object.id());
            }
        }
        made
    }

    #[test]
    fn the_suns_maps_leave_out_only_what_is_marked_for_them() {
        for on in [true, false] {
            let mut made = Vec::new();
            let (app, light, view) = scene(on, |world| {
                made = marked_casters(world, Vec3::new(0.0, 0.0, -20.0));
                made.clone()
            });
            for (index, &caster) in made.iter().enumerate() {
                let drawn = cascades_of(&app, light, view, caster).contains(&1);
                assert_eq!(drawn, index < 6, "object {index}, culling {on}");
            }
            let lists = &app
                .world()
                .get::<CascadesVisibleEntities>(light)
                .unwrap()
                .entities;
            assert!(lists.get(&view).unwrap()[1].entities.is_sorted());
        }
    }

    #[test]
    fn a_lamps_map_leaves_out_only_what_is_marked_for_it() {
        // The last light is a spot light of the menus, not one of the game's.
        for (on, game_lamp) in [(true, true), (false, true), (true, false)] {
            let mut app = App::new();
            app.init_resource::<LampCasterCounts>()
                .insert_resource(CullShadowCasters(on))
                .add_systems(Update, cull_lamp_casters);
            let world = app.world_mut();
            let made = marked_casters(world, Vec3::new(0.0, -5.0, 0.0));
            let mut list = made.clone();
            list.sort_unstable();
            let light = SpotLight {
                shadow_maps_enabled: true,
                ..default()
            };
            let list = VisibleMeshEntities { entities: list };
            let mut lamp = world.spawn((light, GlobalTransform::IDENTITY, list));
            if game_lamp {
                lamp.insert(test_lamp(1.0));
            }
            let lamp = lamp.id();
            world.get_mut::<ViewVisibility>(lamp).unwrap().set_visible();
            app.update();
            let kept = &app
                .world()
                .get::<VisibleMeshEntities>(lamp)
                .unwrap()
                .entities;
            for (index, caster) in made.iter().enumerate() {
                let wanted = index / 3 == 0 || index / 3 == 2;
                assert_eq!(kept.contains(caster), wanted, "object {index}");
            }
            assert!(kept.is_sorted());
            let counts = app.world().resource::<LampCasterCounts>();
            assert_eq!(counts.lamps, usize::from(game_lamp));
        }
    }

    #[test]
    fn a_kind_gives_its_own_marker() {
        for (sun, lamps) in [(true, true), (true, false), (false, true), (false, false)] {
            let kind = ShadowCasterKind::new(sun, lamps);
            assert_eq!((kind.sun(), kind.lamps()), (sun, lamps));
            let mut world = World::new();
            let object = world.spawn_empty().id();
            kind.mark(&mut world.commands().entity(object));
            world.flush();
            let object = world.entity(object);
            let nowhere = !sun && !lamps;
            assert_eq!(object.contains::<NotShadowCaster>(), nowhere);
            assert_eq!(object.contains::<NoSunShadow>(), !sun && !nowhere);
            assert_eq!(object.contains::<NoLampShadow>(), !lamps && !nowhere);
        }
    }

    /// Whatever the lamp's turn, a caster is kept when it stands between the
    /// lamp and a point its shadow map is read for.
    #[test]
    fn no_caster_that_shades_a_lit_point_is_dropped() {
        let mut seed = 11u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..500 {
            let mut lamp = test_lamp(0.3 + random() * 3.0);
            let turn = Quat::from_euler(
                EulerRot::YXZ,
                random() * std::f32::consts::TAU,
                random() * std::f32::consts::TAU,
                random() * std::f32::consts::TAU,
            );
            (lamp.dir, lamp.proj_right, lamp.proj_up) =
                SwtorLocalLightSource::projection_basis(turn);
            lamp.half_extents = Vec3::new(
                1.0 + random() * 9.0,
                1.0 + random() * 9.0,
                1.0 + random() * 9.0,
            );
            let tan = lamp.shadow_half_tangents().unwrap();
            let ahead = random() * lamp.half_extents.z;
            let x = (tan.x * ahead).min(lamp.half_extents.x) * (random() * 2.0 - 1.0);
            let y = (tan.y * ahead).min(lamp.half_extents.y) * (random() * 2.0 - 1.0);
            let lit = lamp.dir * ahead + lamp.proj_right * x + lamp.proj_up * y;
            let half = 0.1 + random();
            let offset = Vec3::new(random() - 0.5, random() - 0.5, random() - 0.5) * half;
            assert!(touches(&lamp, lit * random() + offset, half));
        }
    }

    #[test]
    fn a_caster_stays_only_where_its_shadow_can_be_seen() {
        let mut made = Vec::new();
        let (app, light, view) = scene(true, |world| {
            // In the second slice, beside it, behind the camera, and high
            // above the view, where only the shadow is seen.
            for at in [
                Vec3::new(0.0, 0.0, -20.0),
                Vec3::new(40.0, 0.0, -20.0),
                Vec3::new(0.0, 0.0, 20.0),
                Vec3::new(0.0, 60.0, -20.0),
            ] {
                made.push(world.spawn(cube(at, 1.0)).id());
            }
            made.clone()
        });
        let kept: Vec<_> = made
            .iter()
            .map(|&caster| cascades_of(&app, light, view, caster))
            .collect();
        assert_eq!(kept, [vec![1], vec![], vec![], vec![1]]);
        let counts = *app.world().resource::<CascadeCasterCounts>();
        assert_eq!(counts.found, [4; 4]);
        assert_eq!(counts.drawn, [0, 2, 0, 0]);
    }

    #[test]
    fn lists_stay_whole_and_only_counted_when_turned_off() {
        let (app, light, view) = scene(false, |world| {
            vec![world.spawn(cube(Vec3::new(0.0, 0.0, 20.0), 1.0)).id()]
        });
        let world = app.world();
        let lists = &world
            .get::<CascadesVisibleEntities>(light)
            .unwrap()
            .entities;
        assert!(
            lists
                .get(&view)
                .unwrap()
                .iter()
                .all(|l| l.entities.len() == 1)
        );
        assert_eq!(world.resource::<CascadeCasterCounts>().drawn, [1; 4]);
    }

    #[test]
    fn casters_without_a_box_or_never_culled_stay() {
        let mut made = Vec::new();
        let (app, light, view) = scene(true, |world| {
            let behind = Vec3::new(0.0, 0.0, 300.0);
            made.push(world.spawn(GlobalTransform::from_translation(behind)).id());
            made.push(world.spawn((cube(behind, 1.0), NoFrustumCulling)).id());
            made.clone()
        });
        for caster in made {
            assert_eq!(cascades_of(&app, light, view, caster), [0, 1, 2, 3]);
        }
    }

    #[test]
    fn the_lists_stay_sorted() {
        let (app, light, view) = scene(true, |world| {
            (0..200)
                .map(|i| {
                    let x = (i * 37 % 100) as f32 - 50.0;
                    world.spawn(cube(Vec3::new(x, 0.0, -25.0), 1.0)).id()
                })
                .collect()
        });
        let world = app.world();
        let lists = &world
            .get::<CascadesVisibleEntities>(light)
            .unwrap()
            .entities;
        let second = &lists.get(&view).unwrap()[1].entities;
        assert!(!second.is_empty() && second.len() < 200);
        assert!(second.is_sorted());
    }

    #[test]
    fn small_casters_leave_the_far_cascade_only() {
        let mut made = Vec::new();
        let (app, light, view) = scene(true, |world| {
            let at = |z: f32| Vec3::new(0.0, 0.0, -z);
            // Half edges of 1 m and 4 m are radii of 1.7 m and 6.9 m.
            made.push(world.spawn(cube(at(60.0), 1.0)).id());
            made.push(world.spawn(cube(at(150.0), 1.0)).id());
            made.push(world.spawn(cube(at(150.0), 4.0)).id());
            made.push(world.spawn(cube(at(400.0), 4.0)).id());
            made.push(world.spawn(cube(at(400.0), 15.0)).id());
            // Two merged meshes of the same size. One holds small props.
            made.push(
                world
                    .spawn((cube(at(200.0), 40.0), ShadowCasterRadius(2.5)))
                    .id(),
            );
            made.push(
                world
                    .spawn((cube(at(200.0), 40.0), ShadowCasterRadius(5.0)))
                    .id(),
            );
            made.clone()
        });
        let far: Vec<_> = made
            .iter()
            .map(|&caster| cascades_of(&app, light, view, caster).contains(&3))
            .collect();
        assert_eq!(far, [false, false, true, false, true, false, true]);
        assert_eq!(cascades_of(&app, light, view, made[0]), [2]);
    }

    #[test]
    fn the_far_limit_grows_with_the_caster() {
        assert!(too_small_for_far_cascade(2.9, 100.0));
        assert!(!too_small_for_far_cascade(3.0, 180.0));
        assert!(too_small_for_far_cascade(3.0, 185.0));
        assert!(!too_small_for_far_cascade(16.0, 299.0));
        assert!(too_small_for_far_cascade(19.9, 300.0));
        assert!(!too_small_for_far_cascade(20.0, 490.0));
    }

    /// Whatever the sun and camera angles, a caster is kept when any point of
    /// the slice lies in its shadow.
    #[test]
    fn no_caster_that_shades_the_slice_is_dropped() {
        let mut seed = 7u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let projection = PerspectiveProjection {
            fov: 50f32.to_radians(),
            aspect_ratio: 16.0 / 9.0,
            ..default()
        };
        let projection = Projection::Perspective(projection);
        for _ in 0..500 {
            let view = Transform::from_xyz(random() * 2000.0, random() * 100.0, random() * 2000.0)
                .with_rotation(Quat::from_euler(
                    EulerRot::YXZ,
                    random() * std::f32::consts::TAU,
                    random() - 0.5,
                    0.0,
                ));
            let sun = Quat::from_euler(
                EulerRot::YXZ,
                random() * std::f32::consts::TAU,
                -0.2 - random() * 1.3,
                0.0,
            );
            let index = (random() * 4.0) as usize % 4;
            let near = if index == 0 {
                0.1
            } else {
                0.9 * BOUNDS[index - 1]
            };
            let corners = projection
                .get_frustum_corners(-near, -BOUNDS[index])
                .map(|corner| Vec3A::from(view.transform_point(Vec3::from(corner))));
            let column = ShadowColumn::new(
                &corners,
                Vec3A::from(sun * Vec3::X),
                Vec3A::from(sun * Vec3::Y),
                0.01,
            );
            assert!(column.len >= 3);
            // A point of the slice, as a mix of its corners.
            let weights: [f32; 8] = std::array::from_fn(|_| random());
            let total: f32 = weights.iter().sum();
            let shaded = corners
                .iter()
                .zip(weights)
                .fold(Vec3A::ZERO, |sum, (&corner, w)| sum + corner * (w / total));
            // A caster toward the light from it, whose box just covers the
            // ray.
            let toward_light = Vec3A::from(sun * Vec3::Z);
            let half = 0.5 + random() * 10.0;
            let offset = Vec3A::new(random() - 0.5, random() - 0.5, random() - 0.5) * half;
            let centre = shaded + toward_light * (random() * 300.0) + offset;
            let axes = [Vec3A::X * half, Vec3A::Y * half, Vec3A::Z * half];
            assert!(column.reaches(centre, &axes));
        }
    }
}
