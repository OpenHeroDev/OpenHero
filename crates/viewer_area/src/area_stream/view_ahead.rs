//! Gets the next picture ready before the camera takes it.
//!
//! Props are only placed near the camera, and they get their textures when the
//! camera sees them. A camera that jumps to another place would find no props
//! there at first, and then grey ones. So whoever moves the camera can name the
//! place ahead of time ([`ViewsAhead`]). The props around it are placed, and
//! those that the camera will see get their textures, at the size that they
//! will need, and their shaders.

use viewer::piece_ready::{PieceProbe, PiecesAhead};

use super::*;
use crate::uploads::MipStreamState;

/// For how many frames in a row no texture may be on its way before the shaders
/// are asked for. A full size texture is asked for one frame after the prop got
/// its material, and the prop is drawn with the new material a frame later.
const QUIET_FRAMES: u32 = 3;

/// How many more frames the shaders may take. A prop whose shader fails would
/// otherwise keep a view from ever being ready.
const SHADER_FRAMES: u32 = 120;

/// A place the camera will be at.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewAhead {
    pub camera: Transform,
    /// The camera's vertical field of view there, in radians, if it is not the
    /// one that the camera has now.
    pub fov: Option<f32>,
    /// The room that is on show there, if the program knows it by name.
    pub room: Option<String>,
}

/// The places that are made ready. The one that is needed first comes first.
#[derive(Resource, Default)]
pub struct ViewsAhead {
    views: Vec<Planned>,
    /// The measuring of the textures in which the views were last counted.
    measured: Option<u64>,
}

struct Planned {
    view: ViewAhead,
    /// The field of view, the aspect ratio and the height in pixels that it was
    /// planned for.
    lens: Option<(f32, f32, f32)>,
    /// What the camera will see. `None` until all props around it are placed.
    props: Option<Vec<Coming>>,
    /// For how many frames in a row no texture was on its way.
    quiet: u32,
    ready: bool,
}

/// A prop that the camera will see.
struct Coming {
    prop: Entity,
    /// The pixels that its longest edge will cover.
    pixels: f32,
    /// Its decoded material was handed on to be put on it.
    sent: bool,
}

impl Planned {
    fn new(view: ViewAhead) -> Self {
        Self {
            view,
            lens: None,
            props: None,
            quiet: 0,
            ready: false,
        }
    }
}

impl ViewsAhead {
    /// Names the places to make ready. What was done for a place that was named
    /// before is kept.
    pub fn set(&mut self, views: impl IntoIterator<Item = ViewAhead>) {
        let mut before = std::mem::take(&mut self.views);
        for view in views {
            let known = before.iter().position(|planned| planned.view == view);
            self.views.push(match known {
                Some(at) => before.swap_remove(at),
                None => Planned::new(view),
            });
        }
    }

    /// The places that were named last.
    pub fn named(&self) -> impl Iterator<Item = &ViewAhead> {
        self.views.iter().map(|planned| &planned.view)
    }

    /// Whether everything that the camera will see from there can be drawn.
    pub fn ready(&self, view: &ViewAhead) -> bool {
        self.views
            .iter()
            .any(|planned| planned.ready && planned.view == *view)
    }

    /// Where the places are on the map, for the props around them.
    pub(super) fn places(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.views.iter().map(|planned| {
            let at = planned.view.camera.translation;
            Vec2::new(at.x, at.z)
        })
    }
}

/// What tells which rooms can be seen from a place.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Rooms<'w> {
    lighting: Option<Res<'w, viewer_lighting::AreaLighting>>,
    pvs: Option<Res<'w, RoomPvs>>,
    walk: Option<Res<'w, Walk>>,
    floors: Option<Res<'w, viewer_lighting::FloorRooms>>,
}

impl Rooms<'_> {
    /// [`rooms_in_sight`] from `view`.
    fn seen_from(
        &self,
        view: &ViewAhead,
        projection: &Projection,
    ) -> Option<std::collections::HashSet<String>> {
        let lighting = self.lighting.as_deref();
        let no_lists = std::collections::HashMap::new();
        let open = open_rooms::OpenRooms::new(
            lighting?
                .zones
                .iter()
                .map(|z| open_rooms::RoomLook::of(&z.zone)),
            &lighting?.portal_quads,
            self.pvs
                .as_deref()
                .map_or(&no_lists, |pvs| &pvs.visible_rooms),
        );
        rooms_in_sight(
            lighting,
            self.pvs.as_deref(),
            &open,
            (self.walk.as_deref(), self.floors.as_deref()),
            view.room
                .as_deref()
                .and_then(|room| zone_named(lighting, room)),
            &view.camera,
            projection,
        )
    }
}

type PropParts<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static AreaProp,
        Option<&'static PropRoom>,
        Option<&'static PropDetail>,
    ),
>;

/// The props that the camera will see from `view`, chosen like [`occlude`]
/// chooses them. What will be the largest on the screen comes first.
fn props_in_view(
    view: &ViewAhead,
    lens: &PerspectiveProjection,
    height: f32,
    area: &AreaMaterials,
    rooms: Option<&std::collections::HashSet<String>>,
    props: &PropParts,
) -> Vec<Coming> {
    let eye = view.camera.translation;
    let scale = distance_scale(height, lens.fov);
    let (mut entities, mut bounds, mut occluders) = (vec![], vec![], vec![]);
    for (entity, prop, room, detail) in props {
        let in_sight = match (rooms, room) {
            (Some(rooms), Some(PropRoom(room))) => {
                swtor_world::lighting::is_global_room(room)
                    || is_placeable_room(room)
                    || rooms.contains(&room.to_ascii_lowercase())
            }
            _ => true,
        };
        if in_sight && detail.is_none_or(|detail| detail.drawn(eye, scale)) {
            entities.push(entity);
            bounds.push(prop.bounds);
            occluders.push(prop.occluder.filter(|_| area.enabled));
        }
    }
    let mut keep = vec![];
    PropBudget {
        draw_distance: area.draw_distance,
        max_visible: area.prop_budget,
    }
    .select(eye.to_array(), &bounds, &mut keep);
    let seen_by = View {
        eye: eye.to_array(),
        right: view.camera.right().to_array(),
        up: view.camera.up().to_array(),
        forward: view.camera.forward().to_array(),
        fov_y: lens.fov.to_degrees(),
        aspect: lens.aspect_ratio,
    };
    let mut grid = Occlusion::new(seen_by, swtor_world::occlusion::COLUMNS);
    let (mut chosen, mut in_front) = (vec![], vec![]);
    swtor_world::occlusion::occluders_in_frame_split_into(
        &seen_by,
        &bounds,
        &occluders,
        &keep,
        &mut chosen,
        &mut in_front,
    );
    for occluder in in_front.iter().filter_map(|&at| occluders[at]) {
        grid.add(&occluder);
    }
    let pixels_per_slope = 0.5 * height / (lens.fov * 0.5).tan();
    let mut seen: Vec<Coming> = (0..entities.len())
        .filter(|&at| keep[at] && grid.sight(&bounds[at]) == Sight::Visible)
        .map(|at| Coming {
            prop: entities[at],
            pixels: size_on_screen(&bounds[at], eye.to_array(), pixels_per_slope),
            sent: false,
        })
        .collect();
    seen.sort_by(|a, b| b.pixels.total_cmp(&a.pixels));
    seen
}

/// Works on the first of the [`ViewsAhead`] that is not ready. It runs after
/// [`occlude`], so that what the camera sees now gets its textures first.
#[allow(clippy::too_many_arguments)]
pub fn look_ahead(
    mut ahead: ResMut<ViewsAhead>,
    area: Option<Res<AreaMaterials>>,
    pending: Option<ResMut<PendingPropMaterials>>,
    mut mips: Option<ResMut<MipStreamState>>,
    chunks: Option<Res<PropChunks>>,
    rooms: Rooms,
    camera: Query<(Entity, &Projection, Option<&Camera>), With<MainCamera>>,
    props: PropParts,
    reveals: Query<&Reveal>,
    probe: Option<Res<PieceProbe>>,
    mut pieces: ResMut<PiecesAhead>,
) {
    let Some(mut pending) = pending else {
        return;
    };
    if ahead.views.is_empty() {
        if pending.untextured_ahead > 0 || pieces.0.is_some() {
            pending.untextured_ahead = 0;
            pieces.0 = None;
        }
        return;
    }
    let (Ok((camera, projection, view_camera)), Some(area)) = (camera.single(), area) else {
        return;
    };
    let Projection::Perspective(perspective) = projection else {
        return;
    };
    let _slow = SlowSystem::new("look_ahead");
    let ahead = &mut *ahead;
    let height = view_height(view_camera);
    let lens_for = |view: &ViewAhead| PerspectiveProjection {
        fov: view.fov.unwrap_or(perspective.fov),
        ..perspective.clone()
    };
    for planned in &mut ahead.views {
        let lens = lens_for(&planned.view);
        let lens = Some((lens.fov, lens.aspect_ratio, height));
        if planned.lens != lens {
            *planned = Planned::new(planned.view.clone());
            planned.lens = lens;
        }
    }

    let mut waiting = 0;
    let mut ask = None;
    if let Some(next) = ahead.views.iter_mut().find(|planned| !planned.ready) {
        let eye = next.view.camera.translation;
        let place = Vec2::new(eye.x, eye.z);
        let placed = chunks.is_none_or(|chunks| {
            [&chunks.regular, &chunks.large]
                .iter()
                .all(|tier| tier.missing_around(place).next().is_none())
        });
        if next.props.is_none() && placed {
            let lens = lens_for(&next.view);
            let seen = rooms.seen_from(&next.view, &Projection::Perspective(lens.clone()));
            next.props = Some(props_in_view(
                &next.view,
                &lens,
                height,
                &area,
                seen.as_ref(),
                &props,
            ));
            ahead.measured = None;
        }
        if let Some(coming) = &mut next.props {
            waiting = coming
                .iter()
                .filter(|coming| reveals.contains(coming.prop))
                .count();
            pending.untextured_ahead = waiting;
            let pace = pending.pace();
            for coming in coming.iter_mut().filter(|coming| !coming.sent) {
                let Ok(Reveal(name)) = reveals.get(coming.prop) else {
                    continue;
                };
                if area.decoded.contains(name) || sync_materials() {
                    pending.reveals.push((coming.prop, name.clone()));
                    coming.sent = true;
                } else if !area.decoding.contains_key(name)
                    && !pending.mat_decode_tasks.contains_key(name)
                    && area.decoding.len() + pending.mat_decode_tasks.len() < pace.decodes()
                {
                    let task = spawn_prop_material_decode(pace, area.install.clone(), name.clone());
                    pending.mat_decode_tasks.insert(name.clone(), task);
                }
            }
            let busy = waiting > 0 || mips.as_deref().is_some_and(MipStreamState::on_its_way);
            next.quiet = if busy { 0 } else { next.quiet + 1 };
            if next.quiet >= QUIET_FRAMES {
                // An answer counts from the frame after the question on.
                let asked = pieces.0.is_some();
                let drawable = probe.is_none_or(|probe| probe.ready(camera));
                if coming.is_empty()
                    || (asked && drawable)
                    || next.quiet >= QUIET_FRAMES + SHADER_FRAMES
                {
                    next.ready = true;
                } else {
                    ask = Some((camera, coming.iter().map(|coming| coming.prop).collect()));
                }
            }
        }
    }
    pending.untextured_ahead = waiting;
    if ask.is_some() || pieces.0.is_some() {
        pieces.0 = ask;
    }

    // `occlude` only counts what the camera sees now. Without this the textures
    // here would shrink again.
    if let Some(mips) = mips.as_deref_mut()
        && ahead.measured != Some(mips.passes)
    {
        for coming in ahead
            .views
            .iter()
            .flat_map(|planned| &planned.props)
            .flatten()
        {
            mips.measure_entity(coming.prop, coming.pixels);
        }
        ahead.measured = Some(mips.passes);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::schedule::SingleThreadedExecutor;
    use swtor_world::lighting::{Lighting, Profile, RoomZone};
    use viewer_lighting::{AreaLighting, LightRoom, LoadedZone, RoomLight, RoomTransition};

    use super::super::m4_tests::{make_temp_install, test_area_materials};
    use super::*;

    /// A prop of two metres with a material of its own.
    fn blueprint(name: &str, x: f32, z: f32) -> PropBlueprint {
        let bounds = Box3::new([x - 1.0, 0.0, z - 1.0], [x + 1.0, 2.0, z + 1.0]);
        PropBlueprint {
            mesh: Handle::default(),
            aabb: None,
            transform: Transform::IDENTITY,
            bounds,
            occluder: None,
            material_name: Some(name.into()),
            caster: ShadowCasterKind::default(),
            caster_radius: None,
            detail: PropDetail::new(&bounds, (0.0, 1_000.0)),
            lod: None,
            room_ramp: viewer::uber::SwtorRoomHandle {
                ramp: Handle::default(),
                lighting: Handle::default(),
                cloud_texture: Handle::default(),
                cloud_mask_texture: Handle::default(),
            },
            room: String::new(),
            env_blend: None,
        }
    }

    fn world(install: std::sync::Arc<tor_vfs::Install>) -> (World, Schedule) {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<MipStreamState>();
        world.init_resource::<crate::uploads::TextureVramTracker>();
        world.init_resource::<ViewsAhead>();
        world.init_resource::<PiecesAhead>();
        world.insert_resource(test_area_materials(install));
        world.insert_resource(PendingPropMaterials::default());
        world.spawn((
            MainCamera,
            Transform::from_xyz(0.0, 2.0, 0.0),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        let mut schedule = Schedule::default();
        schedule.set_executor(SingleThreadedExecutor::new());
        schedule.add_systems(
            (
                stream_prop_chunks,
                occlude,
                look_ahead,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );
        (world, schedule)
    }

    /// The names of the props that are placed and have no material yet.
    fn bare(world: &mut World) -> Vec<String> {
        let mut props = world.query::<&Reveal>();
        let mut names: Vec<String> = props.iter(world).map(|prop| prop.0.clone()).collect();
        names.sort();
        names
    }

    fn placed(world: &World) -> usize {
        let chunks = world.resource::<PropChunks>();
        chunks.regular.loaded.len() + chunks.large.loaded.len()
    }

    #[test]
    fn a_place_is_ready_before_the_camera_is_there() {
        let (tmp, install) = make_temp_install("view-ahead");
        let (mut world, mut schedule) = world(install);
        let tier = |props: Vec<((i32, i32), Vec<PropBlueprint>)>| PropChunkTier {
            cell_size: 40.0,
            load_radius: 200.0,
            unload_radius: 260.0,
            chunks: props.into_iter().collect(),
            loaded: Default::default(),
        };
        let there = 1_000.0;
        world.insert_resource(PropChunks {
            regular: tier(vec![
                ((0, -1), vec![blueprint(r"\art\here", 1.0, -10.0)]),
                (
                    (25, -1),
                    vec![
                        blueprint(r"\art\there", there, -10.0),
                        blueprint(r"\art\there_far", there, -30.0),
                    ],
                ),
                ((25, 0), vec![blueprint(r"\art\there_behind", there, 20.0)]),
            ]),
            large: tier(vec![]),
            grey: Handle::default(),
            defer_materials: true,
            last_eye: None,
            total_streamed_props: 4,
        });
        let view = ViewAhead {
            camera: Transform::from_xyz(there, 2.0, 0.0),
            fov: None,
            room: None,
        };
        let run = |world: &mut World, schedule: &mut Schedule| {
            schedule.run(world);
            world.flush();
        };
        run(&mut world, &mut schedule);
        assert_eq!(placed(&world), 1, "only what is near the camera");

        world.resource_mut::<ViewsAhead>().set([view.clone()]);
        let mut passes = 0;
        while !world.resource::<ViewsAhead>().ready(&view) {
            assert!(passes < 5_000);
            passes += 1;
            run(&mut world, &mut schedule);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(placed(&world), 3);
        assert_eq!(
            bare(&mut world),
            [r"\art\there_behind"],
            "nobody will see that one"
        );

        // Another place that is needed first does not undo this.
        let other = ViewAhead {
            camera: Transform::from_xyz(there, 2.0, 100.0),
            fov: None,
            room: None,
        };
        world
            .resource_mut::<ViewsAhead>()
            .set([other.clone(), view.clone()]);
        assert!(world.resource::<ViewsAhead>().ready(&view));
        assert!(!world.resource::<ViewsAhead>().ready(&other));

        // The camera jumps. In the same frame everything in view is drawn, and
        // nothing waits for its material.
        let mut cameras = world.query_filtered::<&mut Transform, With<MainCamera>>();
        *cameras.single_mut(&mut world).unwrap() = view.camera;
        world.resource_mut::<ViewsAhead>().set([]);
        run(&mut world, &mut schedule);
        let pending = world.resource::<PendingPropMaterials>();
        assert!(pending.untextured.as_ref().unwrap().is_empty());
        assert_eq!(pending.untextured_ahead, 0);
        let mut props = world.query::<(&AreaProp, &Visibility)>();
        let drawn = props
            .iter(&world)
            .filter(|(prop, visibility)| {
                prop.bounds.max[2] < 0.0 && **visibility == Visibility::Inherited
            })
            .count();
        assert_eq!(drawn, 2);
        assert_eq!(placed(&world), 2, "the first place is far away now");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_place_can_have_a_lens_of_its_own() {
        let (tmp, install) = make_temp_install("view-ahead-lens");
        let (mut world, mut schedule) = world(install);
        for (name, x) in [(r"\art\ahead", 0.0), (r"\art\aside", 12.0)] {
            let prop = blueprint(name, x, -30.0);
            world.spawn((
                AreaProp {
                    bounds: prop.bounds,
                    occluder: None,
                },
                Visibility::Hidden,
                Reveal(name.into()),
            ));
        }
        // The camera itself looks the other way.
        let mut cameras = world.query_filtered::<&mut Transform, With<MainCamera>>();
        let mut camera = cameras.single_mut(&mut world).unwrap();
        camera.look_to(Vec3::Z, Vec3::Y);
        let view = |degrees: f32| ViewAhead {
            camera: Transform::from_xyz(0.0, 2.0, 0.0),
            fov: Some(degrees.to_radians()),
            room: None,
        };
        let planned = |world: &World| {
            let views = &world.resource::<ViewsAhead>().views;
            let seen = |planned: &Planned| planned.props.as_ref().map(|props| props.len());
            views.iter().map(seen).collect::<Vec<_>>()
        };
        for (degrees, seen) in [(15.0, 1), (60.0, 2)] {
            world.resource_mut::<ViewsAhead>().set([view(degrees)]);
            schedule.run(&mut world);
            assert_eq!(planned(&world), [Some(seen)], "{degrees} degrees");
        }

        // A scene gives the camera another lens with every shot. What is
        // planned for the next one stays.
        world.resource_mut::<ViewsAhead>().views[0].quiet = 7;
        let mut lenses = world.query::<&mut Projection>();
        *lenses.single_mut(&mut world).unwrap() = Projection::Perspective(PerspectiveProjection {
            fov: 0.3,
            ..default()
        });
        world.resource_mut::<ViewsAhead>().views[0].props = Some(vec![]);
        schedule.run(&mut world);
        assert_eq!(planned(&world), [Some(0)]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_texture_keeps_the_size_that_the_next_place_needs() {
        let (tmp, install) = make_temp_install("view-ahead-size");
        let (mut world, mut schedule) = world(install);
        let bounds = Box3::new([-1.0, 0.0, 9.0], [1.0, 2.0, 11.0]);
        let prop = world
            .spawn((
                AreaProp {
                    bounds,
                    occluder: None,
                },
                Visibility::Hidden,
            ))
            .id();
        let picture = world.resource_mut::<Assets<Image>>().add(Image::default());
        let tail = crate::uploads::StreamedTail {
            path: "behind_d.dds".into(),
            linear: false,
            full_max_side: None,
            full_bytes: 4_000,
            full_side: 512,
            image: Image::default(),
        };
        let mut tracker = crate::uploads::TextureVramTracker::default();
        let mut mips = MipStreamState::default();
        mips.register(picture.id(), tail, None, &mut tracker);
        mips.link_entity_image(prop, picture.id());
        world.insert_resource(mips);
        world.insert_resource(tracker);
        let needed = |world: &World| {
            let mips = world.resource::<MipStreamState>();
            mips.entries[&picture.id()].texels_per_pixel.is_finite()
        };
        schedule.run(&mut world);
        assert!(!needed(&world), "the prop is behind the camera");

        let back = Quat::from_rotation_y(std::f32::consts::PI);
        world.resource_mut::<ViewsAhead>().set([ViewAhead {
            camera: Transform::from_xyz(0.0, 2.0, 0.0).with_rotation(back),
            fov: None,
            room: None,
        }]);
        schedule.run(&mut world);
        assert!(needed(&world));
        // The next look at what the camera sees now starts from nothing.
        world.resource_mut::<MipStreamState>().needs_measure = true;
        schedule.run(&mut world);
        assert!(needed(&world));
        world.resource_mut::<ViewsAhead>().set([]);
        world.resource_mut::<MipStreamState>().needs_measure = true;
        schedule.run(&mut world);
        assert!(!needed(&world));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The rooms of character select. Their boxes lie within each other, and
    /// from each one only its own inside can be seen.
    fn rooms_in_each_other() -> (AreaLighting, RoomPvs) {
        let profile = Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let zone = |room: &str, size: f32| LoadedZone {
            zone: RoomZone {
                room: room.into(),
                min: [-size; 3],
                max: [size; 3],
                lighting: Lighting::of(&profile),
            },
            room: RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: vec![],
            },
            ramp: None,
            ramp_shadow: None,
            lamps: vec![],
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };
        let lighting = AreaLighting {
            lighting: Lighting::of(&profile),
            lamps: vec![],
            fx_lights: vec![],
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![zone("Knight", 50.0), zone("Smuggler", 400.0)],
            portals: Default::default(),
            portal_quads: vec![],
            sky_anchors: Default::default(),
        };
        let own = |room: &str| (room.to_string(), vec![room.to_string()]);
        let pvs = RoomPvs {
            visible_rooms: [own("knight"), own("smuggler")].into_iter().collect(),
        };
        (lighting, pvs)
    }

    #[test]
    fn a_room_that_is_named_is_the_one_that_is_seen() {
        let (tmp, install) = make_temp_install("view-ahead-room");
        let (mut world, mut schedule) = world(install);
        let (lighting, pvs) = rooms_in_each_other();
        world.insert_resource(lighting);
        world.insert_resource(pvs);
        world.insert_resource(RoomTransition {
            active_zone: Some(0),
            active_sky: None,
            lut_blend: 1.0,
            active_rim: 0.0,
        });
        world.init_resource::<LightRoom>();
        let bounds = Box3::new([-1.0, 0.0, -11.0], [1.0, 2.0, -9.0]);
        let prop = world
            .spawn((
                AreaProp {
                    bounds,
                    occluder: None,
                },
                PropRoom("Smuggler".into()),
                Visibility::Hidden,
                Reveal(r"\art\crate".into()),
            ))
            .id();
        let run = |world: &mut World, schedule: &mut Schedule| {
            schedule.run(world);
            world.flush();
        };
        let camera = Transform::from_xyz(0.0, 2.0, 0.0);
        let view = |room: Option<&str>| ViewAhead {
            fov: None,
            camera,
            room: room.map(str::to_string),
        };
        let ready = |world: &mut World, schedule: &mut Schedule, view: &ViewAhead| {
            world.resource_mut::<ViewsAhead>().set([view.clone()]);
            let mut passes = 0;
            while !world.resource::<ViewsAhead>().ready(view) {
                assert!(passes < 5_000);
                passes += 1;
                run(world, schedule);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        ready(&mut world, &mut schedule, &view(None));
        assert_eq!(bare(&mut world).len(), 1, "it is in another room");
        ready(&mut world, &mut schedule, &view(Some("Smuggler")));
        assert!(bare(&mut world).is_empty());
        let shown = |world: &World| *world.get::<Visibility>(prop).unwrap();
        assert_eq!(shown(&world), Visibility::Hidden);

        // The light is still that of the Knight's room.
        world.resource_mut::<LightRoom>().0 = Some("Smuggler".into());
        run(&mut world, &mut schedule);
        assert_eq!(shown(&world), Visibility::Inherited);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
