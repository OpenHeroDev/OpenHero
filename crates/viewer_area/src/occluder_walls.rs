//! Leaves out of the main camera's picture what stands behind the occluder
//! walls that the game's level designers placed
//! ([`swtor_world::occluder_walls`]).

use std::collections::HashSet;

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoFrustumCulling, VisibleEntities};
use bevy::prelude::*;
use fmt_swtor::math::V3;
use swtor_world::occluder_walls::{WallGrid, Walls};
use swtor_world::occlusion::View;
use viewer::MainCamera;

use crate::area_stream::{AreaProp, PropDetail, TerrainTile};

/// How far in metres the camera may be from where the rooms in sight were
/// last chosen. Beyond it the camera was cut or moved to another place, and
/// nothing is hidden until the rooms are chosen again.
const MOVED: f32 = 2.0;

/// The loaded area's occluder walls. Only an area that places some has this.
#[derive(Resource)]
pub struct OccluderWalls {
    walls: Walls,
    grid: WallGrid,
    /// Where the camera was when the rooms in sight were last chosen.
    chosen_from: Option<Vec3>,
    /// How many objects the walls hid in the last frame.
    pub hidden: usize,
    /// How many milliseconds the pass takes, smoothed.
    pub cost_ms: f32,
}

impl OccluderWalls {
    pub fn new(mut walls: Walls) -> OccluderWalls {
        for room in &mut walls.rooms {
            room.used = false;
        }
        OccluderWalls {
            walls,
            grid: WallGrid::new(),
            chosen_from: None,
            hidden: 0,
            cost_ms: 0.0,
        }
    }

    /// Says which rooms' walls count. From indoors, `visible` holds the rooms
    /// that can be seen through the doorways. From outdoors it is `None`, and
    /// only the outdoor rooms' walls count, because an indoor room's walls
    /// may cross open ground. The walls of a global room always count.
    pub fn choose_rooms(
        &mut self,
        eye: Vec3,
        visible: Option<&HashSet<String>>,
        outdoor: &HashSet<String>,
    ) {
        self.chosen_from = Some(eye);
        for room in &mut self.walls.rooms {
            room.used = swtor_world::lighting::is_global_room(&room.name)
                || visible.unwrap_or(outdoor).contains(&room.name);
        }
    }

    /// Whether [`choose_rooms`](Self::choose_rooms) has run for this area.
    pub fn rooms_chosen(&self) -> bool {
        self.chosen_from.is_some()
    }

    /// What the frame rate log says about the walls.
    pub fn report(&self) -> String {
        format!(
            ", {} behind {} of {} walls in {:.2} ms",
            self.hidden,
            self.grid.filled(),
            self.walls.len(),
            self.cost_ms
        )
    }
}

fn v3(v: impl Into<Vec3>) -> V3 {
    V3::from_array(v.into().to_array())
}

/// Takes what the walls hide out of the main camera's list of meshes to draw.
///
/// It runs once the camera stands where it draws from and Bevy has made the
/// list anew, so a cut never shows last frame's answer. The lights keep lists
/// of their own, so a hidden object still casts its shadow. Only props, their
/// merged batches and terrain are asked about. Everything else is drawn.
pub fn hide_behind_walls(
    walls: Option<ResMut<OccluderWalls>>,
    mut camera: Query<
        (&Camera, &GlobalTransform, &Projection, &mut VisibleEntities),
        With<MainCamera>,
    >,
    objects: Query<
        (&Aabb, &GlobalTransform),
        (
            Or<(With<AreaProp>, With<TerrainTile>, With<PropDetail>)>,
            Without<NoFrustumCulling>,
            Without<MeshMaterial3d<viewer::water::WaterMaterial>>,
            Without<MeshMaterial3d<viewer::waterfall::WaterfallMaterial>>,
            Without<MeshMaterial3d<viewer::animated_vfx::AnimatedVfxMaterial>>,
        ),
    >,
) {
    let Some(mut walls) = walls else {
        return;
    };
    let walls = &mut *walls;
    walls.hidden = 0;
    let Ok((camera, transform, Projection::Perspective(lens), mut visible)) = camera.single_mut()
    else {
        return;
    };
    let eye = transform.translation();
    if !camera.is_active || walls.chosen_from.is_none_or(|at| at.distance(eye) > MOVED) {
        return;
    }
    let started = std::time::Instant::now();
    let view = View {
        eye: eye.to_array(),
        right: transform.right().to_array(),
        up: transform.up().to_array(),
        forward: transform.forward().to_array(),
        fov_y: lens.fov.to_degrees(),
        aspect: lens.aspect_ratio,
    };
    if walls.grid.fill(&walls.walls, &view) {
        let grid = &walls.grid;
        let meshes = visible.get_mut(std::any::TypeId::of::<Mesh3d>());
        let before = meshes.len();
        // `retain` keeps the order, which the renderer relies on.
        meshes.retain(|&entity| {
            let Ok((aabb, transform)) = objects.get(entity) else {
                return true;
            };
            let place = transform.affine();
            let turn = place.matrix3;
            let half = aabb.half_extents;
            !grid.hides(
                v3(place.transform_point3a(aabb.center)),
                [
                    v3(turn.x_axis * half.x),
                    v3(turn.y_axis * half.y),
                    v3(turn.z_axis * half.z),
                ],
            )
        });
        walls.hidden = before - meshes.len();
    }
    let took = started.elapsed().as_secs_f32() * 1000.0;
    walls.cost_ms += (took - walls.cost_ms) * 0.05;
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::occluder_walls::Shape;

    /// A sheet 100 m wide and high that faces the eye from 20 m away.
    fn sheet() -> OccluderWalls {
        let points = [
            [-50.0, -50.0, 0.0],
            [50.0, -50.0, 0.0],
            [50.0, 50.0, 0.0],
            [-50.0, 50.0, 0.0],
        ];
        let shape = Shape::new(&points, &[0, 1, 2, 0, 2, 3]).expect("a sheet");
        let mut walls = Walls::default();
        walls.place(
            &shape,
            [0.0, 0.0, -20.0],
            fmt_swtor::math::Quat::IDENTITY,
            [1.0; 3],
            "Valley",
        );
        OccluderWalls::new(walls)
    }

    fn outdoors() -> HashSet<String> {
        HashSet::from(["valley".to_string()])
    }

    /// An app with one wall, and a camera whose list holds a prop behind it,
    /// a prop before it, a mesh that is no prop behind it, and a terrain tile
    /// behind it.
    fn app(mut walls: OccluderWalls, chosen_from: Option<Vec3>) -> (App, Entity, [Entity; 4]) {
        if let Some(at) = chosen_from {
            walls.choose_rooms(at, None, &outdoors());
        }
        let mut app = App::new();
        app.insert_resource(walls)
            .add_systems(PostUpdate, hide_behind_walls);
        let world = app.world_mut();
        let place = |z: f32| GlobalTransform::from_translation(Vec3::new(0.0, 0.0, z));
        let ball = Aabb::from_min_max(Vec3::splat(-1.0), Vec3::splat(1.0));
        let bounds = swtor_world::occlusion::Box3::new([-1.0; 3], [1.0; 3]);
        let prop = || AreaProp {
            bounds,
            occluder: None,
        };
        let ids = [
            world
                .spawn((ball, place(-40.0), prop(), Visibility::Inherited))
                .id(),
            world
                .spawn((ball, place(-10.0), prop(), Visibility::Inherited))
                .id(),
            world.spawn((ball, place(-40.0))).id(),
            world
                .spawn((
                    ball,
                    place(-40.0),
                    TerrainTile {
                        bounds,
                        fine: default(),
                        reduced: Vec::new(),
                        lod: 0,
                    },
                ))
                .id(),
        ];
        let mut visible = VisibleEntities::default();
        visible
            .get_mut(std::any::TypeId::of::<Mesh3d>())
            .extend(ids);
        let camera = world
            .spawn((
                MainCamera,
                Camera::default(),
                Projection::Perspective(PerspectiveProjection::default()),
                GlobalTransform::IDENTITY,
                visible,
            ))
            .id();
        (app, camera, ids)
    }

    fn listed(app: &App, camera: Entity) -> Vec<Entity> {
        app.world()
            .get::<VisibleEntities>(camera)
            .expect("the camera's list")
            .get(std::any::TypeId::of::<Mesh3d>())
            .to_vec()
    }

    #[test]
    fn props_and_terrain_behind_a_wall_leave_the_camera_s_list_only() {
        let (mut app, camera, ids) = app(sheet(), Some(Vec3::ZERO));
        app.update();
        assert_eq!(listed(&app, camera), [ids[1], ids[2]], "in the same order");
        assert_eq!(app.world().resource::<OccluderWalls>().hidden, 2);
        // The lights go by the prop itself, which is as it was.
        let hidden = app.world().entity(ids[0]);
        assert_eq!(hidden.get::<Visibility>(), Some(&Visibility::Inherited));
        assert!(!hidden.contains::<bevy::light::NotShadowCaster>());
        assert!(!hidden.contains::<bevy::camera::visibility::RenderLayers>());
    }

    #[test]
    fn nothing_is_hidden_right_after_a_cut_or_before_the_rooms_are_known() {
        for from in [None, Some(Vec3::new(0.0, 0.0, 500.0))] {
            let (mut app, camera, ids) = app(sheet(), from);
            app.update();
            assert_eq!(listed(&app, camera), ids, "{from:?}");
        }
    }

    #[test]
    fn an_indoor_room_s_walls_count_only_while_it_is_in_sight() {
        let mut walls = sheet();
        let used = |walls: &OccluderWalls| walls.walls.rooms[0].used;
        assert!(!used(&walls));
        walls.choose_rooms(Vec3::ZERO, None, &HashSet::new());
        assert!(!used(&walls), "seen from outdoors, the room is not");
        walls.choose_rooms(Vec3::ZERO, Some(&outdoors()), &HashSet::new());
        assert!(used(&walls), "through a doorway");
        walls.choose_rooms(Vec3::ZERO, Some(&HashSet::new()), &outdoors());
        assert!(!used(&walls), "from indoors with no way to it");
    }
}
