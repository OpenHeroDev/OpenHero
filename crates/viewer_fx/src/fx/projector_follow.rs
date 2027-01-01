//! Keeps a projector's picture under the node it hangs from.
//!
//! The game throws a projector's picture from the projector's node every
//! frame, so an attached projector paints whatever its parent carries it over.
//! Here the picture lies on a mesh cut from the area's surfaces, and that mesh
//! must not move with the node. The box in the material moves instead, and the
//! surfaces are cut again when the box leaves the ones it has.
//!
//! A projector whose node stands still keeps its box and its mesh. Its
//! material is not written, because a changed material costs the render thread
//! its whole bind group.

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use viewer::state::Walk;

use super::projector_mesh::{Motion, Reach, Surfaces, cut_mesh};
use super::{ProjectorDecalMaterial, SkipUnseenFx};

/// How far a new cut reaches past a moving box, in metres. It grows with the
/// box between these two values, so that a moving box is not cut every frame.
const LEAST_SPARE: f32 = 1.0;
const MOST_SPARE: f32 = 3.0;
/// The movement that is worth a new material, as a share of the box's largest
/// half extent. It is about half a texel of a picture 512 texels wide.
const LEAST_MOVE: f32 = 0.002;

/// The box of a projector that paints the area's surfaces. It sits on the
/// entity that draws the surfaces, and it follows the projector's node.
#[derive(Component)]
pub struct FxProjectorBox {
    node: Entity,
    /// Where the node was last seen.
    node_at: GlobalTransform,
    /// The node's scale when the projector started.
    node_scale: Vec3,
    /// The box's half extents when the projector started.
    half: Vec3,
    position: Option<Curve<[f32; 3]>>,
    scale: Option<Curve<[f32; 3]>>,
    rotation: Option<Curve<f32>>,
    full_rotation_deg: Option<Curve<[f32; 3]>>,
    age: f32,
    duration: f32,
    surfaces: Surfaces,
    every_side: bool,
    /// The reach of the present cut.
    covered: Reach,
    /// The layers the surfaces are drawn on when there are any.
    layers: RenderLayers,
    material: Handle<ProjectorDecalMaterial>,
    /// The box the material holds.
    shown: Transform,
    /// The node's `GlobalTransform` is worked out from the second frame on.
    node_placed: bool,
    /// The box changed while nobody could see it.
    behind: bool,
}

/// What a new [`FxProjectorBox`] is made from.
pub(super) struct BoxSetup<'a> {
    pub node: Entity,
    pub node_at: GlobalTransform,
    /// The box's half extents, in metres.
    pub half: Vec3,
    pub motion: Motion<'a>,
    pub duration: f32,
    pub surfaces: Surfaces,
    pub every_side: bool,
    pub covered: Reach,
    pub layers: RenderLayers,
    pub material: Handle<ProjectorDecalMaterial>,
}

impl FxProjectorBox {
    pub(super) fn new(setup: BoxSetup) -> Self {
        let mut made = FxProjectorBox {
            node: setup.node,
            node_at: setup.node_at,
            node_scale: setup.node_at.to_scale_rotation_translation().0,
            half: setup.half,
            position: setup.motion.position.cloned(),
            scale: setup.motion.scale.cloned(),
            rotation: setup.motion.rotation.cloned(),
            full_rotation_deg: setup.motion.full_rotation_deg.cloned(),
            age: 0.0,
            duration: setup.duration,
            surfaces: setup.surfaces,
            every_side: setup.every_side,
            covered: setup.covered,
            layers: setup.layers,
            material: setup.material,
            shown: Transform::IDENTITY,
            node_placed: false,
            behind: false,
        };
        made.shown = made.motion().at(made.base(), 0.0, made.duration);
        made
    }

    fn motion(&self) -> Motion<'_> {
        Motion {
            position: self.position.as_ref(),
            scale: self.scale.as_ref(),
            rotation: self.rotation.as_ref(),
            full_rotation_deg: self.full_rotation_deg.as_ref(),
        }
    }

    /// The box at the node's present place, without the projector's own
    /// motion. A node that grows takes its box with it.
    fn base(&self) -> Transform {
        let (scale, rotation, translation) = self.node_at.to_scale_rotation_translation();
        let grown = |axis: usize| {
            let start = self.node_scale[axis];
            if start.abs() > 1e-6 {
                (scale[axis] / start).abs()
            } else {
                1.0
            }
        };
        Transform {
            translation,
            rotation,
            scale: (self.half * Vec3::new(grown(0), grown(1), grown(2))).max(Vec3::splat(0.005)),
        }
    }
}

/// Whether two boxes lie far enough apart for the eye to tell.
fn box_moved(was: &Transform, now: &Transform) -> bool {
    let side = |t: &Transform, axis: Vec3| t.rotation * (axis * t.scale);
    let moved = was.translation.distance(now.translation)
        + [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .map(|axis| side(was, axis).distance(side(now, axis)))
            .sum::<f32>();
    moved > (now.scale.max_element() * LEAST_MOVE).clamp(0.0005, 0.01)
}

/// Moves each ground projector's box to its node, and cuts the surfaces again
/// when the box has left the ones it has. Runs after the transforms are
/// propagated, so the box stands where its node is drawn this frame.
#[allow(clippy::type_complexity)]
pub fn follow_projector_boxes(
    time: Res<Time>,
    walk: Option<Res<Walk>>,
    skip_unseen: Option<Res<SkipUnseenFx>>,
    places: Query<&GlobalTransform, Without<FxProjectorBox>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ProjectorDecalMaterial>>,
    mut boxes: Query<(
        &mut FxProjectorBox,
        &mut Mesh3d,
        &mut Transform,
        &mut GlobalTransform,
        &mut RenderLayers,
        Option<&ViewVisibility>,
    )>,
) {
    let dt = time.delta_secs();
    for (mut b, mut mesh, mut tf, mut drawn_at, mut layers, seen) in &mut boxes {
        let b = &mut *b;
        b.age += dt;
        // A node spawned in this frame has no `GlobalTransform` of its own yet.
        if !b.node_placed {
            b.node_placed = true;
            continue;
        }
        // A stopped projector's node can be gone while its picture fades. The
        // box then stays where the node was.
        let mut carried = false;
        if let Ok(node_at) = places.get(b.node)
            && *node_at != b.node_at
        {
            b.node_at = *node_at;
            carried = true;
        }
        if !carried && !b.behind && !b.motion().moves() {
            continue;
        }
        let base = b.base();
        if carried {
            let mut reach = Reach::new(base, b.motion());
            if b.every_side {
                reach = reach.from_every_side();
            }
            // This happens for unseen projectors too, because the camera
            // decides from the cut whether it sees the projector.
            if !b.covered.serves(&reach) {
                let spare = (base.scale.max_element() * 0.5).clamp(LEAST_SPARE, MOST_SPARE);
                b.covered = reach.with_spare(spare);
                let cut = cut_mesh(base.translation, b.covered, b.surfaces, walk.as_deref());
                let shown_on = if cut.is_some() {
                    b.layers.clone()
                } else {
                    RenderLayers::none()
                };
                layers.set_if_neq(shown_on);
                mesh.0 = cut.map(|cut| meshes.add(cut)).unwrap_or_default();
                *tf = Transform::from_translation(base.translation);
                // The transforms of this frame are already propagated, and the
                // new mesh is drawn in this frame.
                *drawn_at = GlobalTransform::from(*tf);
            }
        }
        if skip_unseen.is_some() && seen.is_some_and(|seen| !seen.get()) {
            b.behind = true;
            continue;
        }
        b.behind = false;
        let now = b.motion().at(base, b.age, b.duration);
        if box_moved(&b.shown, &now)
            && let Some(mut material) = materials.get_mut(&b.material)
        {
            material.extension.world_to_proj = now.to_matrix().inverse();
            b.shown = now;
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use std::time::Duration;

    use fmt_swtor::fxspec::StartGate;
    use play::{AbilityId, EntityId};
    use swtor_combat_data::fx::{
        AttachTarget, FxTrigger, NodeRef, Placement, ResolvedFx, ResolvedProjector,
    };
    use viewer::bevy_to_area;
    use viewer::collision::{Collision, Triangle};

    use super::super::graph::FxInstanceOverrides;
    use super::super::*;
    use super::*;

    const HALF: f32 = 1.0;

    /// A square projector 2 m wide that looks down on the floor.
    pub(in crate::fx) fn projector(place: Placement) -> ResolvedProjector {
        ResolvedProjector {
            place,
            gate: StartGate::default(),
            name: "ground_proj".into(),
            owner_name: "grp".into(),
            texture: Some("/resources/art/fx/test_ground.dds".into()),
            hue_ramp: None,
            hue_stops: None,
            use_hue: false,
            use_hueing: false,
            use_external_hue: false,
            fresnel_edge: None,
            fresnel_facing: None,
            falloff_angle_start: Curve::constant(180.0),
            falloff_angle_stop: Curve::constant(180.0),
            project_on_models_in_fx_only: false,
            project_on_characters: false,
            project_on_caster: false,
            project_on_objects: true,
            project_on_heightmaps: true,
            attach_target: AttachTarget::Caster,
            attach_bone: String::new(),
            attach_to_node: None,
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: String::new(),
            when_to_stop: FxTrigger::Never,
            stop_fx_name: String::new(),
            start_delay: 0.0,
            stop_delay: 0.0,
            start_tick: 0,
            stop_tick: 0,
            duration: f32::INFINITY,
            offset: [0.0; 3],
            local_offset: [0.0; 3],
            rotation: [0.0; 3],
            local_rotation: [0.0; 3],
            scale: [HALF * 2.0; 3],
            animated_position: None,
            animated_scale: None,
            animated_rotation: None,
            animated_full_rotation_deg: None,
            fade_in: None,
            fade_out: None,
            color: Curve::constant([1.0; 4]),
            color_intensity: Curve::constant(1.0),
            additive: true,
            projection_shape: "PLANAR".into(),
            projection_type: "ADDITIVE".into(),
            how_to_start: "NORMAL".into(),
            how_to_stop: "NORMAL".into(),
            u_scroll: 0.0,
            v_scroll: 0.0,
            u_tile: 1.0,
            v_tile: 1.0,
            project_on_world: true,
            project_two_sided: false,
            project_on_speed_tree: false,
            project_on_water: false,
            transformer: None,
            layer1: None,
        }
    }

    /// A level floor 100 m wide, one character on it at `feet`, and an effect
    /// of theirs with one ground projector. Answers the character.
    fn scene(place: Placement, feet: Vec3) -> (World, Schedule, Entity) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());
        let [a, b, c, d] = [[-50.0, -50.0], [-50.0, 50.0], [50.0, 50.0], [50.0, -50.0]]
            .map(|[x, z]| bevy_to_area(Vec3::new(x, 0.0, z)));
        world.insert_resource(Walk {
            collision: Arc::new(Collision::from_triangles([
                Triangle::new(a, b, c),
                Triangle::new(a, c, d),
            ])),
            ..default()
        });
        let picture = world.resource_mut::<Assets<Image>>().add(Image::default());
        world.resource_mut::<FxTextureCache>().by_key.insert(
            ("/resources/art/fx/test_ground.dds".to_string(), 0),
            Some(picture),
        );

        let at = Transform::from_translation(feet);
        let body = world
            .spawn((FxId(EntityId(30)), at, GlobalTransform::from(at)))
            .id();
        world.spawn(FxInstance {
            weapon_points: None,
            spec: Arc::new(ResolvedFx {
                name: "test_ground_follow".into(),
                master_name: "grp".into(),
                master_critical: true,
                projectors: vec![projector(place)],
                ..Default::default()
            }),
            owner_caster: EntityId(30),
            caster: EntityId(30),
            target: Some(EntityId(30)),
            extra_targets: Vec::new(),
            ability: AbilityId(1),
            appearance: None,
            saw_arrival: false,
            anchor_override: None,
            ground_pos: None,
            age: 0.0,
            master_next_fire: f32::NAN,
            tick_count: 0,
            oneshot_fired: false,
            sounds_started: HashSet::new(),
            start_delay: 0.0,
            started: true,
            implicit_applied: true,
            lost_target_fired: false,
            max_age: f32::INFINITY,
            effect_scale: Vec3::ONE,
            target_bone_override: None,
            target_entity: None,
            caster_bone_override: None,
            carrier: None,
            carrier_flight: None,
            launch: None,
            spawn_world: HashMap::new(),
            node_emitters: HashMap::new(),
            nodes: HashMap::new(),
            node_materials: HashMap::new(),
            fired: HashSet::new(),
            group_names: Vec::new(),
            events: vec![FxEvent::FxStart],
            group_timeouts: Vec::new(),
            group_fire: Vec::new(),
            groups_stopped: HashSet::new(),
            master_stop_fired: false,
            master_stopped: false,
            master_destroy_at: None,
            master_timed_out: false,
            remove_once_started: false,
            pending: Vec::new(),
            movers: Vec::new(),
            transformers: Vec::new(),
            spins: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            fx_model_nodes: Vec::new(),
            fx_model_projectors: Vec::new(),
            overrides: FxInstanceOverrides::default(),
        });

        // The order the game runs them in.
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                bevy::transform::systems::mark_dirty_trees,
                bevy::transform::systems::sync_simple_transforms,
                bevy::transform::systems::propagate_parent_transforms,
                step_fx_instances,
                step_fx,
                follow_projector_boxes,
                step_projector_fresnel,
            )
                .chain(),
        );
        for _ in 0..3 {
            step(&mut world, &mut schedule);
        }
        (world, schedule, body)
    }

    fn step(world: &mut World, schedule: &mut Schedule) {
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(0.02));
        schedule.run(world);
    }

    fn decal(world: &mut World) -> (Handle<Mesh>, Handle<ProjectorDecalMaterial>, Vec3) {
        let mut q = world.query::<(
            &Mesh3d,
            &MeshMaterial3d<ProjectorDecalMaterial>,
            &GlobalTransform,
        )>();
        let (mesh, material, at) = q.single(world).expect("one decal");
        (mesh.0.clone(), material.0.clone(), at.translation())
    }

    /// Checks that the middle of the picture is at `feet`, and that the drawn
    /// floor reaches the picture's edges.
    fn assert_paints_at(world: &mut World, feet: Vec3) {
        let (mesh, material, at) = decal(world);
        let to_box = world
            .resource::<Assets<ProjectorDecalMaterial>>()
            .get(&material)
            .unwrap()
            .extension
            .world_to_proj;
        let middle = to_box.transform_point3(feet);
        assert!(middle.length() < 0.01, "the picture is at {middle}");
        let edge = to_box.transform_point3(feet + Vec3::X * HALF);
        assert!((edge.length() - 1.0).abs() < 0.01, "the edge is at {edge}");
        let mesh = world.resource::<Assets<Mesh>>().get(&mesh).unwrap();
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .unwrap()
        {
            let p = Vec3::from_array(*p) + at;
            (low, high) = (low.min(p), high.max(p));
        }
        assert!((low.y).abs() < 0.1 && (high.y).abs() < 0.1, "{low} {high}");
        assert!(low.x < feet.x - HALF + 0.02 && high.x > feet.x + HALF - 0.02);
        assert!(low.z < feet.z - HALF + 0.02 && high.z > feet.z + HALF - 0.02);
    }

    fn attached() -> Placement {
        Placement {
            attach: NodeRef::Caster,
            attach_rotation: [-90.0, 0.0, 0.0],
            ..Default::default()
        }
    }

    /// Writes a value no box has into the material, to see whether anything
    /// writes the box again.
    fn mark(world: &mut World, material: &Handle<ProjectorDecalMaterial>) {
        world
            .resource_mut::<Assets<ProjectorDecalMaterial>>()
            .get_mut(material)
            .unwrap()
            .extension
            .world_to_proj = Mat4::ZERO;
    }

    fn is_marked(world: &World, material: &Handle<ProjectorDecalMaterial>) -> bool {
        world
            .resource::<Assets<ProjectorDecalMaterial>>()
            .get(material)
            .unwrap()
            .extension
            .world_to_proj
            == Mat4::ZERO
    }

    #[test]
    fn an_attached_decal_follows_its_moving_parent() {
        let (mut world, mut schedule, body) = scene(attached(), Vec3::ZERO);
        assert_paints_at(&mut world, Vec3::ZERO);
        // The first step leaves the surfaces that were cut at the start, the
        // second stays inside the next cut, and the third goes far past it. A
        // run of small steps follows.
        let mut stops = vec![
            Vec3::new(0.3, 0.0, 0.0),
            Vec3::new(0.6, 0.0, 0.0),
            Vec3::new(20.0, 0.0, -12.0),
        ];
        stops.extend((1..40).map(|i| Vec3::new(20.0 - 0.2 * i as f32, 0.0, -12.0)));
        for feet in stops {
            world.get_mut::<Transform>(body).unwrap().translation = feet;
            step(&mut world, &mut schedule);
            assert_paints_at(&mut world, feet);
        }
    }

    #[test]
    fn a_resting_attached_decal_writes_neither_its_material_nor_its_mesh() {
        let (mut world, mut schedule, _) = scene(attached(), Vec3::new(3.0, 0.0, 4.0));
        let (mesh, material, _) = decal(&mut world);
        mark(&mut world, &material);
        for _ in 0..5 {
            step(&mut world, &mut schedule);
        }
        assert!(is_marked(&world, &material));
        assert_eq!(decal(&mut world).0, mesh);
    }

    #[test]
    fn a_decal_that_is_not_attached_stays_where_it_started() {
        let place = Placement {
            attach: NodeRef::None,
            start: NodeRef::Caster,
            rotation: [-90.0, 0.0, 0.0],
            ..Default::default()
        };
        let feet = Vec3::new(3.0, 0.0, 4.0);
        let (mut world, mut schedule, body) = scene(place, feet);
        assert_paints_at(&mut world, feet);
        let (mesh, material, at) = decal(&mut world);
        world.get_mut::<Transform>(body).unwrap().translation = Vec3::new(20.0, 0.0, -12.0);
        for _ in 0..5 {
            step(&mut world, &mut schedule);
        }
        assert_paints_at(&mut world, feet);
        let after = decal(&mut world);
        assert_eq!((after.0, after.2), (mesh, at));
        mark(&mut world, &material);
        step(&mut world, &mut schedule);
        assert!(is_marked(&world, &material));
    }

    #[test]
    fn a_decal_that_starts_in_the_air_appears_on_landing() {
        let (mut world, mut schedule, body) = scene(attached(), Vec3::new(0.0, 5.0, 0.0));
        let mut q = world.query::<(&FxProjectorBox, &RenderLayers)>();
        assert!(*q.single(&world).unwrap().1 == RenderLayers::none());
        world.get_mut::<Transform>(body).unwrap().translation = Vec3::ZERO;
        step(&mut world, &mut schedule);
        assert_paints_at(&mut world, Vec3::ZERO);
        assert!(*q.single(&world).unwrap().1 == RenderLayers::layer(0));
    }
}
