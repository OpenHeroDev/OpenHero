use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_world::fx::{ResolvedLight, ResolvedProjector};
use viewer::state::{SharedInstall, Walk};

use super::*;
use crate::SkinnedBody;

/// Builds an 8x8 subdivided ground projector mesh draped onto the live area
/// collision/terrain surface so AoE telegraphs conform to hills, ramps, and stairs.
pub(super) fn build_terrain_projector_mesh(
    base_pos: Vec3,
    base_rot: Quat,
    base_scale: Vec3,
    walk: Option<&Walk>,
    quad: &Handle<Mesh>,
    meshes: &mut Assets<Mesh>,
) -> Handle<Mesh> {
    let Some(walk) = walk.filter(|w| !w.collision.is_empty()) else {
        return quad.clone();
    };
    const N: usize = 8;
    let tf = Transform::from_translation(base_pos)
        .with_rotation(base_rot)
        .with_scale(base_scale);
    let inv_tf = tf.to_matrix().inverse();
    let mut positions = Vec::with_capacity((N + 1) * (N + 1));
    let mut normals = Vec::with_capacity((N + 1) * (N + 1));
    let mut uvs = Vec::with_capacity((N + 1) * (N + 1));
    let mut indices = Vec::with_capacity(N * N * 6);
    for iy in 0..=N {
        let v = iy as f32 / N as f32;
        let ly = v - 0.5;
        for ix in 0..=N {
            let u = ix as f32 / N as f32;
            let lx = u - 0.5;
            let mut world_p = tf.transform_point(Vec3::new(lx, ly, 0.0));
            let area_p = viewer::bevy_to_area(world_p);
            if let Some(area_y) = walk.collision.floor_y_near(area_p, 2.5) {
                let bevy_y =
                    viewer::area_to_bevy(swtor_prep::math::V3::new(area_p.x, area_y, area_p.z)).y;
                if (bevy_y - base_pos.y).abs() <= 2.5 {
                    world_p.y = bevy_y + 0.04;
                }
            }
            let local_p = inv_tf.transform_point3(world_p);
            positions.push(local_p.to_array());
            normals.push([0.0, 0.0, 1.0]);
            uvs.push([u, 1.0 - v]);
        }
    }
    for iy in 0..N {
        for ix in 0..N {
            let a = (iy * (N + 1) + ix) as u32;
            let b = a + 1;
            let c = a + (N + 1) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    meshes.add(mesh)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_projector_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    p: &ResolvedProjector,
    quad: &Handle<Mesh>,
    volume: &Handle<Mesh>,
    install: Option<&SharedInstall>,
    walk: Option<&Walk>,
    cache: &mut FxTextureCache,
    meshes: &mut Assets<Mesh>,
    _materials: &mut Assets<StandardMaterial>,
    decal_materials: &mut Assets<ProjectorDecalMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
    children: &Query<&Children>,
) {
    if !p.name.is_empty() {
        inst.events.push(FxEvent::Started(p.name.clone()));
    }
    // A projector with `_fxProjectOnModelsInFxOnly` paints the effect's own
    // models rather than the world, so the attach node's meshes take the
    // projector's material. Force Barrier's shield is one of these.
    if p.project_on_models_in_fx_only {
        spawn_fx_model_projector(
            commands,
            inst,
            p,
            install,
            cache,
            decal_materials,
            images,
            places,
            children,
        );
        return;
    }
    // UVSPACE and character-only projectors paint rim/hit flashes and energy
    // shields onto character meshes. Render a Fresnel-modulated translucent
    // decal shell on the target/caster's own pieces with the projector's
    // actual texture and scroll/tile UVs.
    let character_only = p.project_on_characters
        && !p.project_on_objects
        && !p.project_on_heightmaps
        && !p.project_on_models_in_fx_only;
    if p.projection_shape.eq_ignore_ascii_case("UVSPACE") || character_only {
        let _placed = super::place::spawn_placed(commands, inst, &p.name, &p.place, (), bodies, places);
        let body = match super::place::resolve_ref(inst, &p.place.attach, bodies) {
            Some(super::place::End::Object(b)) => Some(b),
            _ => None,
        };
        if let Some(body) = body {
            let c0 = p.color.sample(0.5);
            let p_scrolling =
                p.u_scroll != 0.0 || p.v_scroll != 0.0 || p.u_tile != 1.0 || p.v_tile != 1.0;
            let (proj_use_hue, proj_hue0, proj_hue1, proj_hue2) = match p.hue_ramp.as_ref() {
                Some(ramp) => {
                    let (h0, h1, h2) = curve_to_three_hue_stops(ramp);
                    (1u32, h0, h1, h2)
                }
                None => (
                    0u32,
                    Vec4::new(0.0, 0.0, 0.0, 0.0),
                    Vec4::new(0.5, 0.5, 0.5, 0.5),
                    Vec4::new(1.0, 1.0, 1.0, 1.0),
                ),
            };
            if let Some(tex) =
                cache.texture_projector(p.texture.as_deref(), None, p_scrolling, install, images)
            {
                let (f_edge0, f_face0) = projector_fresnel(
                    p.fresnel_edge.as_ref(),
                    p.fresnel_facing.as_ref(),
                    0.0,
                    p.duration,
                );
                let shell_mat = decal_materials.add(ProjectorDecalMaterial {
                    base: StandardMaterial {
                        base_color: Color::srgba(
                            c0[0].max(0.0),
                            c0[1].max(0.0),
                            c0[2].max(0.0),
                            c0[3].clamp(0.0, 1.0),
                        ),
                        base_color_texture: Some(tex),
                        emissive: LinearRgba::BLACK,
                        unlit: true,
                        alpha_mode: if p.additive {
                            AlphaMode::Add
                        } else {
                            AlphaMode::Blend
                        },
                        cull_mode: None,
                        depth_bias: 0.02,
                        ..default()
                    },
                    extension: ProjectorDecalExt {
                        fresnel_edge: f_edge0,
                        fresnel_facing: f_face0,
                        is_additive: u32::from(p.additive),
                        intensity: p.color_intensity,
                        project_two_sided: 1,
                        box_falloff: 0,
                        use_hue_ramp: proj_use_hue,
                        has_layer1: 0,
                        hue0: proj_hue0,
                        hue1: proj_hue1,
                        hue2: proj_hue2,
                        world_to_proj: Mat4::IDENTITY,
                        layer1_blend_mode: 0,
                        layer1_use_hue_ramp: 0,
                        layer1_intensity: 1.0,
                        layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
                        layer1_color: Vec4::ONE,
                        layer1_hue0: Vec4::ONE,
                        layer1_hue1: Vec4::ONE,
                        layer1_hue2: Vec4::ONE,
                        fresnel1: Vec4::new(1.0, 1.0, 0.0, 0.0),
                        angle0: angle_vec(p.falloff_angle_start, p.falloff_angle_stop),
                        angle1: angle_vec(
                            p.layer1.as_ref().map(|l| l.falloff_angle_start).unwrap_or(0.0),
                            p.layer1.as_ref().map(|l| l.falloff_angle_stop).unwrap_or(0.0),
                        ),
                        layer1_texture: None,
                    },
                });
                let shell_dur = p.duration.clamp(0.18, 4.0);
                let u_scroll = p.u_scroll;
                let v_scroll = p.v_scroll;
                let u_tile = p.u_tile;
                let v_tile = p.v_tile;
                let base_intensity = p.color_intensity.clamp(0.25, 2.5);
                let fade_in = p.fade_in.clone();
                let fade_out = p.fade_out.clone();
                // Project directly onto the target/caster's actual skinned armor/body meshes
                // (reusing their exact `Mesh3d` and `SkinnedMesh` handles, zero capsule approximation).
                // One controller entity drives the shared material and is registered in `inst.owned`.
                let controller_ent = commands
                    .spawn((
                        FxNode,
                        FxDecalShell {
                            age: 0.0,
                            duration: shell_dur,
                            u_scroll,
                            v_scroll,
                            u_tile,
                            v_tile,
                            base_intensity,
                            fade_in,
                            fade_out,
                            material: shell_mat.clone(),
                            overlays: Vec::new(),
                        },
                    ))
                    .id();
                inst.owned.push(controller_ent);
                commands.entity(controller_ent).insert(FxProjectorFresnel {
                    age: 0.0,
                    duration: shell_dur,
                    edge0: p.fresnel_edge.clone(),
                    facing0: p.fresnel_facing.clone(),
                    edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
                    facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
                    material: shell_mat.clone(),
                });
                commands.queue(move |world: &mut World| {
                    if world.get_entity(controller_ent).is_err() {
                        return;
                    }
                    if world.get::<IgnoreExternalProjectors>(body).is_some() {
                        return;
                    }
                    let pieces: Vec<Entity> = world
                        .get::<SkinnedBody>(body)
                        .map(|sb| sb.pieces.clone())
                        .unwrap_or_default();
                    let mut overlays = Vec::new();
                    for piece_ent in pieces {
                        if world.get::<IgnoreExternalProjectors>(piece_ent).is_some() {
                            continue;
                        }
                        let mesh = world.get::<Mesh3d>(piece_ent).cloned();
                        let skin = world
                            .get::<bevy::mesh::skinning::SkinnedMesh>(piece_ent)
                            .cloned();
                        if let Some(m) = mesh {
                            overlays.push((m, skin));
                        }
                    }
                    let mut spawned_overlays = Vec::with_capacity(overlays.len());
                    let decal_layers = bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]);
                    for (m, skin) in overlays {
                        let mut ec = world.spawn((
                            m,
                            MeshMaterial3d(shell_mat.clone()),
                            Transform::IDENTITY,
                            NotShadowCaster,
                            FxNode,
                            decal_layers.clone(),
                            FxDecalOverlay(controller_ent),
                        ));
                        if let Some(s) = skin {
                            ec.insert(s);
                        }
                        let overlay_ent = ec.id();
                        spawned_overlays.push(overlay_ent);
                        if let Ok(mut body_mut) = world.get_entity_mut(body) {
                            body_mut.add_child(overlay_ent);
                        }
                    }
                    if let Some(mut shell) = world.get_mut::<FxDecalShell>(controller_ent) {
                        shell.overlays = spawned_overlays;
                    }
                });
            }
        }
        return;
    }
    if p.texture.as_deref().is_some_and(|t| {
        let lower = t.to_ascii_lowercase();
        lower.ends_with("solidwhite_wrap.dds") || lower.ends_with("/white.dds")
    }) {
        return;
    }
    let p_scrolling = p.u_scroll != 0.0 || p.v_scroll != 0.0 || p.u_tile != 1.0 || p.v_tile != 1.0;
    let Some(tex) =
        cache.texture_projector(p.texture.as_deref(), None, p_scrolling, install, images)
    else {
        return;
    };
    // The projector's node goes where the client puts it. Its rotation
    // already holds `_fxRotation` (free) or the attach rotation (attached).
    let placed = super::place::spawn_placed(commands, inst, &p.name, &p.place, (), bodies, places);
    let (_, body_rot, pos) = placed.world.to_scale_rotation_translation();
    let mut c0 = p.color.sample(0.0);
    if p.use_external_hue
        && let Some(rgb) = bodies
            .iter()
            .find(|(_, b, _, _)| b.0 == inst.owner_caster)
            .and_then(|(_, _, skinned, _)| {
                skinned
                    .and_then(|s| s.weapon_color.as_deref())
                    .and_then(swtor_world::appearance::saber_colour_from_name)
            })
    {
        c0 = [c0[0] * rgb[0], c0[1] * rgb[1], c0[2] * rgb[2], c0[3]];
    }
    let (f_edge0, f_face0) = projector_fresnel(
        p.fresnel_edge.as_ref(),
        p.fresnel_facing.as_ref(),
        0.0,
        p.duration,
    );
    let (l1_edge, l1_face) = p
        .layer1
        .as_ref()
        .map(|l| {
            projector_fresnel(
                l.fresnel_edge.as_ref(),
                l.fresnel_facing.as_ref(),
                0.0,
                p.duration,
            )
        })
        .unwrap_or((1.0, 1.0));
    let (l0_use_hue, l0_h0, l0_h1, l0_h2) = match p.hue_ramp.as_ref() {
        Some(ramp) => {
            let (h0, h1, h2) = curve_to_three_hue_stops(ramp);
            (1u32, h0, h1, h2)
        }
        None => (
            0u32,
            Vec4::new(0.0, 0.0, 0.0, 0.0),
            Vec4::new(0.5, 0.5, 0.5, 0.5),
            Vec4::new(1.0, 1.0, 1.0, 1.0),
        ),
    };
    let is_attached_volume =
        placed.attached && p.projection_shape.to_ascii_uppercase().contains("CUBE");
    let base_pos = if is_attached_volume {
        pos
    } else {
        // A ground projector paints the floor under its node.
        let mut ground_y = pos.y;
        if let Some(w) = walk
            && let Some(fy) = w
                .collision
                .floor_y_near(viewer::bevy_to_area(Vec3::new(pos.x, pos.y, pos.z)), 2.5)
        {
            ground_y = fy;
        }
        Vec3::new(pos.x, ground_y + 0.04, pos.z)
    };
    // A ground projector lies flat on the floor. An attached CUBE projector
    // fills its node's box instead, so its faces take the node's own rotation
    // and all three of the box's extents.
    let flush_rot = body_rot * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let base_rot = if is_attached_volume {
        body_rot
    } else {
        flush_rot
    };
    let base_scale = if is_attached_volume {
        Vec3::new(
            p.scale[0].abs().max(0.01),
            p.scale[1].abs().max(0.01),
            p.scale[2].abs().max(0.01),
        )
    } else {
        Vec3::new(p.scale[0].max(0.01), p.scale[1].max(0.01), 1.0)
    };
    // The box's half extents. A ground drape keeps its old depth, which only
    // the drape's own flat plane ever touches.
    let proj_volume_scale = if is_attached_volume {
        base_scale * 0.5
    } else {
        Vec3::new(
            base_scale.x * 0.5,
            base_scale.y * 0.5,
            p.scale[2].abs().max(0.01),
        )
    };
    let world_to_proj = Transform::from_translation(base_pos)
        .with_rotation(base_rot)
        .with_scale(proj_volume_scale)
        .to_matrix()
        .inverse();
    let mat = decal_materials.add(ProjectorDecalMaterial {
        base: StandardMaterial {
            base_color: Color::srgba(
                c0[0] * p.color_intensity,
                c0[1] * p.color_intensity,
                c0[2] * p.color_intensity,
                c0[3],
            ),
            base_color_texture: Some(tex),
            emissive: LinearRgba::BLACK,
            unlit: true,
            alpha_mode: if p.additive {
                AlphaMode::Add
            } else {
                AlphaMode::Blend
            },
            cull_mode: if p.project_two_sided && !is_attached_volume {
                None
            } else {
                // A closed box keeps only the faces nearest the camera, since
                // its far faces would stack a second copy of the same glow
                // behind them.
                Some(bevy::render::render_resource::Face::Back)
            },
            ..default()
        },
        extension: ProjectorDecalExt {
            fresnel_edge: f_edge0,
            fresnel_facing: f_face0,
            is_additive: u32::from(p.additive),
            intensity: 1.0,
            project_two_sided: u32::from(p.project_two_sided),
            box_falloff: if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
                3
            } else {
                2
            },
            use_hue_ramp: if p.use_hueing { l0_use_hue } else { 0 },
            has_layer1: 0,
            hue0: l0_h0,
            hue1: l0_h1,
            hue2: l0_h2,
            world_to_proj,
            layer1_blend_mode: 0,
            layer1_use_hue_ramp: 0,
            layer1_intensity: 1.0,
            layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
            layer1_color: Vec4::ONE,
            layer1_hue0: Vec4::ONE,
            layer1_hue1: Vec4::ONE,
            layer1_hue2: Vec4::ONE,
            fresnel1: Vec4::new(l1_edge, l1_face, 0.0, 0.0),
            angle0: angle_vec(p.falloff_angle_start, p.falloff_angle_stop),
            angle1: angle_vec(
                p.layer1.as_ref().map(|l| l.falloff_angle_start).unwrap_or(0.0),
                p.layer1.as_ref().map(|l| l.falloff_angle_stop).unwrap_or(0.0),
            ),
            layer1_texture: None,
        },
    });
    let ground_mesh = if is_attached_volume {
        volume.clone()
    } else {
        build_terrain_projector_mesh(base_pos, base_rot, base_scale, walk, quad, meshes)
    };
    let attached_parent = is_attached_volume.then_some(placed.entity);
    // A ground drape is a world-space sheet at its own size. An attached
    // volume is a child of the projector node, and that node's transform
    // already carries `_fxScale`, so the child divides that scale back out to
    // sit at the box's own half extents.
    let node_scale = placed.world.compute_transform().scale;
    let inv_scale = Vec3::new(
        if node_scale.x.abs() > 1e-6 {
            1.0 / node_scale.x
        } else {
            1.0
        },
        if node_scale.y.abs() > 1e-6 {
            1.0 / node_scale.y
        } else {
            1.0
        },
        if node_scale.z.abs() > 1e-6 {
            1.0 / node_scale.z
        } else {
            1.0
        },
    );
    let mesh_scale = if attached_parent.is_some() {
        proj_volume_scale * inv_scale
    } else {
        base_scale
    };
    let (spawn_tf, tm_base_pos, tm_base_rot) = if attached_parent.is_some() {
        (
            Transform::from_scale(mesh_scale),
            Vec3::ZERO,
            Quat::IDENTITY,
        )
    } else {
        (
            Transform::from_translation(base_pos)
                .with_rotation(base_rot)
                .with_scale(base_scale),
            base_pos,
            base_rot,
        )
    };
    let mut surface_layers = vec![0usize];
    if p.project_on_water {
        surface_layers.push(3);
    }
    if p.project_on_speed_tree {
        surface_layers.push(4);
    }
    let ent = commands
        .spawn((
            Mesh3d(ground_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            spawn_tf,
            Visibility::Visible,
            NotShadowCaster,
            FxNode,
            bevy::camera::visibility::RenderLayers::from_layers(&surface_layers),
            ProjectorSurfaceMask {
                speed_tree: p.project_on_speed_tree,
                water: p.project_on_water,
            },
            FxTimedMesh {
                age: 0.0,
                delay: 0.0,
                duration: p.duration,
                base_pos: tm_base_pos,
                base_scale: mesh_scale,
                velocity: Vec3::ZERO,
                delta_rot_3d: Vec3::ZERO,
                delta_rot_local: false,
                buoyancy: 0.0,
                drag: 0.0,
                animated_position: p.animated_position.clone(),
                animated_scale: p.animated_scale.clone(),
                animated_rotation: p.animated_rotation.clone(),
                animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
                base_rot: tm_base_rot,
                fade_in: p.fade_in.clone(),
                fade_out: p.fade_out.clone(),
                color: Some(p.color.clone()),
                tint: [p.color_intensity, p.color_intensity, p.color_intensity, 1.0],
                u_scroll: p.u_scroll,
                v_scroll: p.v_scroll,
                u_tile: p.u_tile,
                v_tile: p.v_tile,
                is_opaque: false,
                additive: p.additive,
                material: None,
                decal_material: Some(mat.clone()),
                batched_mesh: None,
            },
        ))
        .id();
    if let Some(parent) = attached_parent {
        try_add_child(commands, parent, ent);
    }
    inst.owned.push(ent);
    commands.entity(ent).insert(FxProjectorFresnel {
        age: 0.0,
        duration: p.duration,
        edge0: p.fresnel_edge.clone(),
        facing0: p.fresnel_facing.clone(),
        edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
        facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
        material: mat.clone(),
    });
    if let Some(tr) = &p.transformer {
        inst.transformers.push(ActiveTransformer {
            entity: if is_attached_volume { placed.entity } else { ent },
            tr: tr.clone(),
            age: 0.0,
            last_cycle: 0,
            base_pos: Vec3::ZERO,
            base_rot: Quat::IDENTITY,
            base_scale: Vec3::ONE,
            initialized: false,
        });
    }
    let shape_upper = p.projection_shape.to_ascii_uppercase();
    if shape_upper == "DUAL_PLANAR" || shape_upper == "CYLINDER" {
        let vert_pos = base_pos + Vec3::Y * (base_scale.y * 0.35);
        let vert_rot = body_rot;
        let vert_ent = commands
            .spawn((
                Mesh3d(quad.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(vert_pos)
                    .with_rotation(vert_rot)
                    .with_scale(base_scale),
                Visibility::Visible,
                NotShadowCaster,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: p.duration,
                    base_pos: vert_pos,
                    base_scale,
                    velocity: Vec3::ZERO,
                    delta_rot_3d: Vec3::ZERO,
                    delta_rot_local: true,
                    buoyancy: 0.0,
                    drag: 0.0,
                    animated_position: p.animated_position.clone(),
                    animated_scale: p.animated_scale.clone(),
                    animated_rotation: p.animated_rotation.clone(),
                    animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
                    base_rot: vert_rot,
                    fade_in: p.fade_in.clone(),
                    fade_out: p.fade_out.clone(),
                    color: Some(p.color.clone()),
                    tint: [p.color_intensity, p.color_intensity, p.color_intensity, 1.0],
                    u_scroll: p.u_scroll,
                    v_scroll: p.v_scroll,
                    u_tile: p.u_tile,
                    v_tile: p.v_tile,
                    is_opaque: false,
                    additive: p.additive,
                    material: None,
                    decal_material: None,
                    batched_mesh: None,
                },
            ))
            .id();
        inst.owned.push(vert_ent);
    }
    if let Some(l1) = &p.layer1
        && !l1.texture.as_deref().is_some_and(|t| {
            let lower = t.to_ascii_lowercase();
            lower.ends_with("solidwhite_wrap.dds") || lower.ends_with("/white.dds")
        })
        && let Some(tex1) = cache.texture_projector(
            l1.texture.as_deref(),
            None,
            l1.u_scroll != 0.0 || l1.v_scroll != 0.0 || l1.u_tile != 1.0 || l1.v_tile != 1.0,
            install,
            images,
        )
    {
        let lc0 = l1.color.sample(0.0);
        let lci = l1.color_intensity;
        let (l1_use_hue, l1_h0, l1_h1, l1_h2) = match l1.hue_ramp.as_ref() {
            Some(ramp) => {
                let (h0, h1, h2) = curve_to_three_hue_stops(ramp);
                (1u32, h0, h1, h2)
            }
            None => (
                0u32,
                Vec4::new(0.0, 0.0, 0.0, 0.0),
                Vec4::new(0.5, 0.5, 0.5, 0.5),
                Vec4::new(1.0, 1.0, 1.0, 1.0),
            ),
        };
        let static_l1 = l1.animated_position.is_none()
            && l1.animated_scale.is_none()
            && l1.animated_rotation.is_none()
            && l1.animated_full_rotation_deg.is_none();
        if static_l1 && let Some(mut primary_mat) = decal_materials.get_mut(&mat) {
            primary_mat.extension.has_layer1 = 1;
            primary_mat.extension.layer1_blend_mode = l1.blend_mode;
            primary_mat.extension.layer1_use_hue_ramp = l1_use_hue;
            primary_mat.extension.layer1_intensity = lci;
            primary_mat.extension.layer1_uv_scale_offset =
                Vec4::new(l1.u_tile, l1.v_tile, 0.0, 0.0);
            primary_mat.extension.layer1_color = Vec4::from_array(lc0);
            primary_mat.extension.layer1_hue0 = l1_h0;
            primary_mat.extension.layer1_hue1 = l1_h1;
            primary_mat.extension.layer1_hue2 = l1_h2;
            primary_mat.extension.layer1_texture = Some(tex1);
            if l1.u_scroll != 0.0 || l1.v_scroll != 0.0 || l1.u_tile != 1.0 || l1.v_tile != 1.0 {
                commands.entity(ent).insert(FxProjectorLayer1Scroll {
                    u_scroll: l1.u_scroll,
                    v_scroll: l1.v_scroll,
                    u_tile: l1.u_tile,
                    v_tile: l1.v_tile,
                });
            }
            return;
        }
        let mat1 = decal_materials.add(ProjectorDecalMaterial {
            base: StandardMaterial {
                base_color: Color::srgba(lc0[0] * lci, lc0[1] * lci, lc0[2] * lci, lc0[3]),
                base_color_texture: Some(tex1),
                emissive: LinearRgba::BLACK,
                unlit: true,
                alpha_mode: if l1.additive {
                    AlphaMode::Add
                } else {
                    AlphaMode::Blend
                },
                cull_mode: if is_attached_volume {
                    Some(bevy::render::render_resource::Face::Back)
                } else {
                    None
                },
                ..default()
            },
            extension: ProjectorDecalExt {
                fresnel_edge: 1.0,
                fresnel_facing: 1.0,
                is_additive: u32::from(l1.additive),
                intensity: 1.0,
                project_two_sided: 1,
                box_falloff: if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
                    3
                } else {
                    2
                },
                use_hue_ramp: l1_use_hue,
                has_layer1: 0,
                hue0: l1_h0,
                hue1: l1_h1,
                hue2: l1_h2,
                world_to_proj,
                layer1_blend_mode: 0,
                layer1_use_hue_ramp: 0,
                layer1_intensity: 1.0,
                layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
                layer1_color: Vec4::ONE,
                layer1_hue0: Vec4::ONE,
                layer1_hue1: Vec4::ONE,
                layer1_hue2: Vec4::ONE,
                fresnel1: Vec4::new(1.0, 1.0, 0.0, 0.0),
                angle0: angle_vec(l1.falloff_angle_start, l1.falloff_angle_stop),
                angle1: angle_vec(l1.falloff_angle_start, l1.falloff_angle_stop),
                layer1_texture: None,
            },
        });
        // The second layer's shell follows the first one: a world sheet just
        // above the ground, or the same box under the projector node.
        let (l1_tf, l1_pos, l1_scale, l1_rot) = if attached_parent.is_some() {
            (
                Transform::from_scale(mesh_scale),
                Vec3::ZERO,
                mesh_scale,
                Quat::IDENTITY,
            )
        } else {
            (
                Transform::from_translation(base_pos + Vec3::Y * 0.006)
                    .with_rotation(base_rot)
                    .with_scale(base_scale),
                base_pos + Vec3::Y * 0.006,
                base_scale,
                base_rot,
            )
        };
        let ent1 = commands
            .spawn((
                Mesh3d(ground_mesh),
                MeshMaterial3d(mat1.clone()),
                l1_tf,
                Visibility::Visible,
                NotShadowCaster,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: p.duration,
                    base_pos: l1_pos,
                    base_scale: l1_scale,
                    velocity: Vec3::ZERO,
                    delta_rot_3d: Vec3::ZERO,
                    delta_rot_local: true,
                    buoyancy: 0.0,
                    drag: 0.0,
                    animated_position: l1
                        .animated_position
                        .clone()
                        .or_else(|| p.animated_position.clone()),
                    animated_scale: l1
                        .animated_scale
                        .clone()
                        .or_else(|| p.animated_scale.clone()),
                    animated_rotation: l1
                        .animated_rotation
                        .clone()
                        .or_else(|| p.animated_rotation.clone()),
                    animated_full_rotation_deg: l1
                        .animated_full_rotation_deg
                        .clone()
                        .or_else(|| p.animated_full_rotation_deg.clone()),
                    base_rot: l1_rot,
                    fade_in: p.fade_in.clone(),
                    fade_out: p.fade_out.clone(),
                    color: Some(l1.color.clone()),
                    tint: [lci, lci, lci, 1.0],
                    u_scroll: l1.u_scroll,
                    v_scroll: l1.v_scroll,
                    u_tile: l1.u_tile,
                    v_tile: l1.v_tile,
                    is_opaque: false,
                    additive: l1.additive,
                    material: None,
                    decal_material: Some(mat1),
                    batched_mesh: None,
                },
            ))
            .id();
        if let Some(parent) = attached_parent {
            try_add_child(commands, parent, ent1);
        }
        inst.owned.push(ent1);
    }
}

/// Samples a projector's `_fxFresnelEdge` and `_fxFresnelFacing` curves.
fn projector_fresnel(
    edge: Option<&Curve<f32>>,
    facing: Option<&Curve<f32>>,
    age: f32,
    duration: f32,
) -> (f32, f32) {
    let e = edge.map(|c| c.sample_at(age, duration)).unwrap_or(1.0);
    let f = facing.map(|c| c.sample_at(age, duration)).unwrap_or(1.0);
    (e, f)
}

/// The angle falloff as `(on, cos(start), cos(stop), 0)`.
///
/// The client takes the cosine of both authored angles and ramps between them
/// on the surface normal in projector space. A surface facing the projector
/// inside the start angle keeps full strength, and one past the stop angle
/// gets nothing. Equal angles mean no falloff.
fn angle_vec(start: f32, stop: f32) -> Vec4 {
    if (stop - start).abs() < 0.5 {
        return Vec4::new(0.0, 0.0, 0.0, 0.0);
    }
    Vec4::new(
        1.0,
        start.clamp(0.0, 180.0).to_radians().cos(),
        stop.clamp(0.0, 180.0).to_radians().cos(),
        0.0,
    )
}

/// Paints a `_fxProjectOnModelsInFxOnly` projector onto the effect's own
/// models: every mesh under the attach node takes a copy of the projector's
/// material, clipped by the projector's box.
///
/// The client gathers these models from the effect node's own model list. The
/// attach node's children hold the same meshes in OpenHero, so walking them
/// gives the same set. This is an inference: the client's gathering function
/// was not read end to end.
#[allow(clippy::too_many_arguments)]
fn spawn_fx_model_projector(
    commands: &mut Commands,
    inst: &mut FxInstance,
    p: &ResolvedProjector,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    decal_materials: &mut Assets<ProjectorDecalMaterial>,
    images: &mut Assets<Image>,
    places: &Query<&GlobalTransform>,
    children: &Query<&Children>,
) {
    let Some(att) = p
        .attach_to_node
        .as_deref()
        .map(|n| n.to_ascii_lowercase())
        .and_then(|n| inst.nodes.get(&n).copied())
    else {
        return;
    };
    let scrolling =
        p.u_scroll != 0.0 || p.v_scroll != 0.0 || p.u_tile != 1.0 || p.v_tile != 1.0;
    let Some(tex) = cache.texture_projector(p.texture.as_deref(), None, scrolling, install, images)
    else {
        return;
    };
    let world = super::place::world_of(inst, att, places);
    let (_, rot, pos) = world.to_scale_rotation_translation();
    let c0 = p.color.sample(0.0);
    let (f_edge0, f_face0) = projector_fresnel(
        p.fresnel_edge.as_ref(),
        p.fresnel_facing.as_ref(),
        0.0,
        p.duration,
    );
    let scale = Vec3::new(
        p.scale[0].abs().max(0.01),
        p.scale[1].abs().max(0.01),
        p.scale[2].abs().max(0.01),
    );
    let world_to_proj = Transform::from_translation(pos)
        .with_rotation(rot)
        .with_scale(scale)
        .to_matrix()
        .inverse();
    let mat = decal_materials.add(ProjectorDecalMaterial {
        base: StandardMaterial {
            base_color: Color::srgba(
                c0[0] * p.color_intensity,
                c0[1] * p.color_intensity,
                c0[2] * p.color_intensity,
                c0[3],
            ),
            base_color_texture: Some(tex),
            emissive: LinearRgba::BLACK,
            unlit: true,
            alpha_mode: if p.additive {
                AlphaMode::Add
            } else {
                AlphaMode::Blend
            },
            cull_mode: if p.project_two_sided {
                None
            } else {
                Some(bevy::render::render_resource::Face::Back)
            },
            depth_bias: 0.02,
            ..default()
        },
        extension: ProjectorDecalExt {
            fresnel_edge: f_edge0,
            fresnel_facing: f_face0,
            is_additive: u32::from(p.additive),
            intensity: 1.0,
            project_two_sided: u32::from(p.project_two_sided),
            box_falloff: 2,
            use_hue_ramp: 0,
            has_layer1: 0,
            hue0: Vec4::new(0.0, 0.0, 0.0, 0.0),
            hue1: Vec4::new(0.5, 0.5, 0.5, 0.5),
            hue2: Vec4::ONE,
            world_to_proj,
            layer1_blend_mode: 0,
            layer1_use_hue_ramp: 0,
            layer1_intensity: 1.0,
            layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
            layer1_color: Vec4::ONE,
            layer1_hue0: Vec4::ONE,
            layer1_hue1: Vec4::ONE,
            layer1_hue2: Vec4::ONE,
            fresnel1: Vec4::new(1.0, 1.0, 0.0, 0.0),
            angle0: angle_vec(p.falloff_angle_start, p.falloff_angle_stop),
            angle1: angle_vec(
                p.layer1.as_ref().map(|l| l.falloff_angle_start).unwrap_or(0.0),
                p.layer1.as_ref().map(|l| l.falloff_angle_stop).unwrap_or(0.0),
            ),
            layer1_texture: None,
        },
    });
    let controller = commands
        .spawn((
            FxNode,
            FxDecalShell {
                age: 0.0,
                duration: p.duration,
                u_scroll: p.u_scroll,
                v_scroll: p.v_scroll,
                u_tile: p.u_tile,
                v_tile: p.v_tile,
                base_intensity: 1.0,
                fade_in: p.fade_in.clone(),
                fade_out: p.fade_out.clone(),
                material: mat.clone(),
                overlays: Vec::new(),
            },
            FxProjectorFresnel {
                age: 0.0,
                duration: p.duration,
                edge0: p.fresnel_edge.clone(),
                facing0: p.fresnel_facing.clone(),
                edge1: None,
                facing1: None,
                material: mat.clone(),
            },
        ))
        .id();
    inst.owned.push(controller);
    let targets: Vec<Entity> = children.iter_descendants(att).collect();
    commands.queue(move |world: &mut World| {
        let mut spawned = Vec::new();
        for e in targets {
            let Some(mesh) = world.get::<Mesh3d>(e).cloned() else {
                continue;
            };
            let tf = world.get::<Transform>(e).copied().unwrap_or(Transform::IDENTITY);
            let parent = world.get::<ChildOf>(e).map(|c| c.parent());
            let overlay = world
                .spawn((
                    mesh,
                    MeshMaterial3d(mat.clone()),
                    tf,
                    NotShadowCaster,
                    FxNode,
                    bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
                    FxDecalOverlay(controller),
                ))
                .id();
            if let Some(parent) = parent
                && let Ok(mut pm) = world.get_entity_mut(parent)
            {
                pm.add_child(overlay);
            }
            spawned.push(overlay);
        }
        if let Some(mut shell) = world.get_mut::<FxDecalShell>(controller) {
            shell.overlays = spawned;
        }
    });
}

pub(super) fn spawn_light_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    l: &ResolvedLight,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let node = super::place::spawn_placed(commands, inst, &l.name, &l.place, (), bodies, places).entity;
    let light_eval = crate::fx_eval::eval_light_params(
        l.intensity,
        l.range,
        l.falloff_map.is_some() || l.illum_map.is_some() || l.ramp_map.is_some(),
        l.inner_angle,
        l.outer_angle,
    );
    let lumens = light_eval.lumens;
    let range = light_eval.range_m;
    let color = Color::srgb(l.color[0], l.color[1], l.color[2]);
    let light_comp = FxPointLight {
        age: 0.0,
        delay: 0.0,
        duration: if l.duration.is_finite() { l.duration.max(0.05) } else { f32::INFINITY },
        base_intensity: lumens,
        fade_in: l.fade_in.clone(),
        fade_out: l.fade_out.clone(),
    };
    let char_only = (l.do_characters || l.do_caster || l.do_target)
        && !l.do_granny
        && !l.do_heightmaps
        && !l.do_water
        && !l.do_speed_tree;
    let light_radius = if l.do_specular && l.do_bump {
        0.06
    } else if l.do_specular {
        0.08
    } else {
        0.45
    };
    let ent = if l.is_spot {
        let outer = light_eval.outer_angle_rad;
        let inner = light_eval.inner_angle_rad;
        // A light shines along its node's +Z, the way the client's facing
        // turns a node (inferred). Bevy's spot light shines along its -Z.
        let spot_rot = Quat::from_rotation_y(std::f32::consts::PI);
        let mut ec = commands.spawn((
            SpotLight {
                color,
                intensity: lumens,
                range,
                radius: light_radius,
                inner_angle: inner,
                outer_angle: outer,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_rotation(spot_rot),
            FxNode,
            light_comp,
        ));
        if char_only {
            ec.insert(bevy::camera::visibility::RenderLayers::layer(2));
        }
        ec.id()
    } else {
        let mut ec = commands.spawn((
            PointLight {
                color,
                intensity: lumens,
                range,
                radius: light_radius,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::IDENTITY,
            FxNode,
            light_comp,
        ));
        if char_only {
            ec.insert(bevy::camera::visibility::RenderLayers::layer(2));
        }
        ec.id()
    };
    try_add_child(commands, node, ent);
    inst.owned.push(ent);
    if !l.name.is_empty() {
        inst.events.push(FxEvent::Started(l.name.clone()));
    }
}
