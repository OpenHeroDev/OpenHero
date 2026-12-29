//! Which casters each cascade of the sun's shadow map draws.
//!
//! Bevy keeps a caster in a cascade when it touches the square the cascade's
//! map covers. The square is as wide as the longest diagonal of the slice of
//! the view the cascade shades, so much of it lies outside the slice, and a
//! caster there can only shade ground nobody sees. [`cull_cascade_casters`]
//! runs after Bevy's test. It drops the casters whose shadow cannot reach the
//! slice, and the small casters the game leaves out of its far cascades.

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{CascadesVisibleEntities, NoFrustumCulling};
use bevy::light::{CascadeShadowConfig, Cascades, SimulationLightSystems};
use bevy::math::Vec3A;
use bevy::prelude::*;

/// The most cascades a light draws, as in Bevy's `MAX_CASCADES_PER_LIGHT`.
const MAX_CASCADES: usize = 4;
/// How many of a cascade's texels the slice is widened by. The normal bias
/// moves a lookup by up to about 2.3 texels and the filter by up to 3.4.
const MARGIN_TEXELS: f32 = 6.0;
/// How far, in metres, the slice is widened as well, for leaves that sway out
/// of their box and for the depth bias.
const MARGIN_M: f32 = 0.5;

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

/// How many casters each cascade had last frame, over every light and view.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CascadeCasterCounts {
    /// What Bevy's test kept.
    pub found: [usize; MAX_CASCADES],
    /// What is drawn.
    pub drawn: [usize; MAX_CASCADES],
}

/// Adds [`cull_cascade_casters`]. `OPENHERO_SHADOW_CASTER_CULL=0` leaves
/// Bevy's lists as they are and only counts them.
pub(crate) fn plugin(app: &mut App) {
    let off = std::env::var("OPENHERO_SHADOW_CASTER_CULL").is_ok_and(|v| v.trim() == "0");
    app.init_resource::<CascadeCasterCounts>()
        .insert_resource(CullCascadeCasters(!off))
        .add_systems(
            PostUpdate,
            cull_cascade_casters.after(SimulationLightSystems::CheckLightVisibility),
        );
}

/// Whether [`cull_cascade_casters`] drops casters.
#[derive(Resource)]
struct CullCascadeCasters(bool);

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
        self.planes[..self.len].iter().all(|&(normal, offset)| {
            let radius =
                normal.dot(axes[0]).abs() + normal.dot(axes[1]).abs() + normal.dot(axes[2]).abs();
            normal.dot(centre) + offset + radius >= 0.0
        })
    }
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

/// Drops the casters that cannot shade what a cascade is sampled for. The
/// lists stay sorted, which Bevy's extraction needs.
fn cull_cascade_casters(
    on: Res<CullCascadeCasters>,
    views: Query<(&GlobalTransform, &Projection)>,
    mut lights: Query<(
        &DirectionalLight,
        &GlobalTransform,
        &CascadeShadowConfig,
        &Cascades,
        &mut CascadesVisibleEntities,
    )>,
    casters: Query<
        (&Aabb, &GlobalTransform, Option<&ShadowCasterRadius>),
        Without<NoFrustumCulling>,
    >,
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
                    list.entities.retain(|&caster| {
                        // A caster without a box, or one never culled, stays.
                        let Ok((aabb, transform, largest)) = casters.get(caster) else {
                            return true;
                        };
                        let to_world = transform.affine();
                        let centre = to_world.transform_point3a(aabb.center);
                        let axes = [
                            to_world.matrix3.x_axis * aabb.half_extents.x,
                            to_world.matrix3.y_axis * aabb.half_extents.y,
                            to_world.matrix3.z_axis * aabb.half_extents.z,
                        ];
                        if far_cascade {
                            let own = (axes[0].length_squared()
                                + axes[1].length_squared()
                                + axes[2].length_squared())
                            .sqrt();
                            // A merged mesh is as near as its nearest prop
                            // could be.
                            let radius = largest.map_or(own, |r| r.0.min(own));
                            let distance = (centre.distance(eye) - (own - radius)).max(0.0);
                            if too_small_for_far_cascade(radius, distance) {
                                return false;
                            }
                        }
                        column.reaches(centre, &axes)
                    });
                }
                now.drawn[slot] += list.entities.len();
            }
        }
    }
    counts.set_if_neq(now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::visibility::VisibleMeshEntities;
    use bevy::light::cascade::Cascade;

    const BOUNDS: [f32; 4] = [8.0, 32.0, 126.0, 500.0];

    /// A camera at the origin that looks along -Z, under a sun straight
    /// overhead, with every caster in the lists of all four cascades.
    fn scene(on: bool, spawn: impl FnOnce(&mut World) -> Vec<Entity>) -> (App, Entity, Entity) {
        let mut app = App::new();
        app.init_resource::<CascadeCasterCounts>()
            .insert_resource(CullCascadeCasters(on))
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
