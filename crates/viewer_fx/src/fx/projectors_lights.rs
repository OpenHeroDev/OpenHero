use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_combat_data::fx::{ResolvedLight, ResolvedProjector};
use viewer::state::{SharedInstall, Walk};

use super::*;
use viewer_bodies::SkinnedBody;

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
) {
    if !p.name.is_empty() {
        inst.events.push(FxEvent::Started(p.name.clone()));
    }
    // A projector with `_fxProjectOnModelsInFxOnly` paints the effect's own
    // models rather than the world, so all model nodes in the effect take
    // the projector's material clipped by its box.
    if p.project_on_models_in_fx_only {
        spawn_fx_model_projector(
            commands,
            inst,
            p,
            install,
            cache,
            decal_materials,
            images,
            bodies,
            places,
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
        let placed =
            super::place::spawn_placed(commands, inst, &p.name, &p.place, (), bodies, places);
        let controller_ent = placed.entity;
        let body = match super::place::resolve_ref(inst, &p.place.attach, bodies) {
            Some(super::place::End::Object(b)) => Some(b),
            _ => None,
        };
        if let Some(body) = body {
            let c0 = p.color.sample_at(0.0, p.duration);
            let ci0 = p.color_intensity.sample_at(0.0, p.duration);
            let fade0 = p
                .fade_in
                .as_ref()
                .map(|fi| {
                    let period = fi.cycle_duration.unwrap_or(p.duration).max(0.01);
                    fi.sample_at(0.0, period).clamp(0.0, 2.0)
                })
                .unwrap_or(1.0);
            let base_color = if p.additive {
                let f = (c0[3] * fade0).clamp(0.0, 2.0);
                Color::srgba(
                    (c0[0] * f).max(0.0),
                    (c0[1] * f).max(0.0),
                    (c0[2] * f).max(0.0),
                    1.0,
                )
            } else {
                Color::srgba(
                    c0[0].max(0.0),
                    c0[1].max(0.0),
                    c0[2].max(0.0),
                    (c0[3] * fade0).clamp(0.0, 1.0),
                )
            };
            let p_scrolling =
                p.u_scroll != 0.0 || p.v_scroll != 0.0 || p.u_tile != 1.0 || p.v_tile != 1.0;
            let (proj_use_hue, [proj_hue0, proj_hue1, proj_hue2, proj_hue3]) = projector_hue_stops(
                p.hue_stops.as_ref(),
                p.hue_ramp.as_ref(),
                p.use_hueing
                    || (p.use_hue && p.hue_stops.is_some())
                    || (p.use_external_hue && p.hue_stops.is_some()),
            );
            if let Some(tex) =
                cache.texture_projector(p.texture.as_deref(), None, p_scrolling, install, images)
            {
                let (f_edge0, f_face0) = projector_fresnel(
                    p.fresnel_edge.as_ref(),
                    p.fresnel_facing.as_ref(),
                    0.0,
                    p.duration,
                );
                let l1_opt = resolve_layer1(p, cache, install, images);
                let fade_out_secs = p
                    .fade_out
                    .as_ref()
                    .and_then(|c| c.cycle_duration)
                    .unwrap_or(0.2);
                let shell_mat = decal_materials.add(ProjectorDecalMaterial {
                    base: StandardMaterial {
                        base_color,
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
                    extension: viewer::bindless::Bindless(ProjectorDecalExt {
                        fresnel_edge: f_edge0,
                        fresnel_facing: f_face0,
                        is_additive: u32::from(p.additive),
                        intensity: ci0,
                        project_two_sided: u32::from(p.project_two_sided),
                        box_falloff: 0,
                        use_hue_ramp: proj_use_hue,
                        has_layer1: u32::from(l1_opt.is_some()),
                        hue0: proj_hue0,
                        hue1: proj_hue1,
                        hue2: proj_hue2,
                        hue3: proj_hue3,
                        world_to_proj: Mat4::IDENTITY,
                        layer1_blend_mode: l1_opt.as_ref().map(|l| l.blend_mode).unwrap_or(0),
                        layer1_use_hue_ramp: l1_opt.as_ref().map(|l| l.use_hue).unwrap_or(0),
                        layer1_intensity: l1_opt.as_ref().map(|l| l.intensity0).unwrap_or(1.0),
                        layer1_uv_scale_offset: l1_opt
                            .as_ref()
                            .map(|l| Vec4::new(l.u_tile, l.v_tile, 0.0, 0.0))
                            .unwrap_or(Vec4::new(1.0, 1.0, 0.0, 0.0)),
                        layer1_color: l1_opt
                            .as_ref()
                            .map(|l| super::materials::srgba_to_linear_vec4(l.color0))
                            .unwrap_or(Vec4::ONE),
                        layer1_hue0: l1_opt.as_ref().map(|l| l.hues[0]).unwrap_or(Vec4::ONE),
                        layer1_hue1: l1_opt.as_ref().map(|l| l.hues[1]).unwrap_or(Vec4::ONE),
                        layer1_hue2: l1_opt.as_ref().map(|l| l.hues[2]).unwrap_or(Vec4::ONE),
                        layer1_hue3: l1_opt.as_ref().map(|l| l.hues[3]).unwrap_or(Vec4::ONE),
                        fresnel1: l1_opt
                            .as_ref()
                            .map(|l| Vec4::new(l.edge, l.facing, 0.0, 0.0))
                            .unwrap_or(Vec4::new(1.0, 1.0, 0.0, 0.0)),
                        angle0: super::materials::angle_vec(
                            p.falloff_angle_start.sample_at(0.0, p.duration),
                            p.falloff_angle_stop.sample_at(0.0, p.duration),
                        ),
                        angle1: super::materials::angle_vec(
                            p.layer1
                                .as_ref()
                                .map(|l| l.falloff_angle_start.sample_at(0.0, p.duration))
                                .unwrap_or(180.0),
                            p.layer1
                                .as_ref()
                                .map(|l| l.falloff_angle_stop.sample_at(0.0, p.duration))
                                .unwrap_or(180.0),
                        ),
                        layer1_texture: l1_opt.as_ref().map(|l| l.tex.clone()),
                    }),
                });
                let shell_dur = p.duration;
                let u_scroll = p.u_scroll;
                let v_scroll = p.v_scroll;
                let u_tile = p.u_tile;
                let v_tile = p.v_tile;
                let fade_in = p.fade_in.clone();
                let fade_out = p.fade_out.clone();
                // Project directly onto the target/caster's actual skinned armor/body meshes
                // (reusing their exact `Mesh3d` and `SkinnedMesh` handles, zero capsule approximation).
                // Attach shell components directly onto `placed.entity` so `inst.nodes` keeps
                // a live Transform/GlobalTransform node.
                commands.entity(controller_ent).insert((
                    FxDecalShell {
                        age: 0.0,
                        duration: shell_dur,
                        u_scroll,
                        v_scroll,
                        u_tile,
                        v_tile,
                        l1_u_scroll: l1_opt.as_ref().map(|l| l.u_scroll).unwrap_or(0.0),
                        l1_v_scroll: l1_opt.as_ref().map(|l| l.v_scroll).unwrap_or(0.0),
                        l1_u_tile: l1_opt.as_ref().map(|l| l.u_tile).unwrap_or(1.0),
                        l1_v_tile: l1_opt.as_ref().map(|l| l.v_tile).unwrap_or(1.0),
                        has_layer1: l1_opt.is_some(),
                        color0: p.color.clone(),
                        fade_in,
                        fade_out,
                        fade_out_secs,
                        how_to_stop: p.how_to_stop.clone(),
                        stopping: false,
                        stop_age: 0.0,
                        material: shell_mat.clone(),
                        overlays: Vec::new(),
                    },
                    FxProjectorFresnel {
                        age: 0.0,
                        duration: shell_dur,
                        edge0: p.fresnel_edge.clone(),
                        facing0: p.fresnel_facing.clone(),
                        intensity0: Some(p.color_intensity.clone()),
                        angle_start0: p.falloff_angle_start.clone(),
                        angle_stop0: p.falloff_angle_stop.clone(),
                        edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
                        facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
                        intensity1: p.layer1.as_ref().map(|l| l.color_intensity.clone()),
                        angle_start1: p
                            .layer1
                            .as_ref()
                            .map(|l| l.falloff_angle_start.clone())
                            .unwrap_or_else(|| Curve::constant(180.0)),
                        angle_stop1: p
                            .layer1
                            .as_ref()
                            .map(|l| l.falloff_angle_stop.clone())
                            .unwrap_or_else(|| Curve::constant(180.0)),
                        color1: p.layer1.as_ref().map(|l| l.color.clone()),
                        world_matrix: None,
                        material: shell_mat.clone(),
                    },
                ));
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
    let (world_scale, body_rot, pos) = placed.world.to_scale_rotation_translation();
    let c0 = p.color.sample_at(0.0, p.duration);
    let ci0 = p.color_intensity.sample_at(0.0, p.duration);
    let mut external_tint = [1.0f32; 4];
    if p.use_external_hue
        && p.hue_stops.is_none()
        && let Some(rgb) = bodies
            .iter()
            .find(|(_, b, _, _)| b.0 == inst.owner_caster)
            .and_then(|(_, _, skinned, _)| {
                skinned
                    .and_then(|s| s.weapon_color.as_deref())
                    .and_then(swtor_world::appearance::saber_colour_from_name)
            })
    {
        external_tint = [rgb[0], rgb[1], rgb[2], 1.0];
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
    let (l0_use_hue, [l0_h0, l0_h1, l0_h2, l0_h3]) = projector_hue_stops(
        p.hue_stops.as_ref(),
        p.hue_ramp.as_ref(),
        p.use_hueing
            || (p.use_hue && p.hue_stops.is_some())
            || (p.use_external_hue && p.hue_stops.is_some()),
    );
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
    let parent_node_scale = if is_attached_volume
        && matches!(&p.place.attach, swtor_combat_data::fx::NodeRef::Node(_))
    {
        Vec3::new(
            if p.place.scale[0].abs() > 1e-4 {
                (world_scale.x.abs() / p.place.scale[0].abs()).max(0.01)
            } else {
                1.0
            },
            if p.place.scale[1].abs() > 1e-4 {
                (world_scale.y.abs() / p.place.scale[1].abs()).max(0.01)
            } else {
                1.0
            },
            if p.place.scale[2].abs() > 1e-4 {
                (world_scale.z.abs() / p.place.scale[2].abs()).max(0.01)
            } else {
                1.0
            },
        )
    } else {
        Vec3::ONE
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
        .with_scale(proj_volume_scale * parent_node_scale)
        .to_matrix()
        .inverse();
    let mat = decal_materials.add(ProjectorDecalMaterial {
        base: StandardMaterial {
            base_color: Color::srgba(
                c0[0] * external_tint[0],
                c0[1] * external_tint[1],
                c0[2] * external_tint[2],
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
        extension: viewer::bindless::Bindless(ProjectorDecalExt {
            fresnel_edge: f_edge0,
            fresnel_facing: f_face0,
            is_additive: u32::from(p.additive),
            intensity: ci0,
            project_two_sided: u32::from(p.project_two_sided),
            box_falloff: if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
                3
            } else {
                2
            },
            use_hue_ramp: l0_use_hue,
            has_layer1: 0,
            hue0: l0_h0,
            hue1: l0_h1,
            hue2: l0_h2,
            hue3: l0_h3,
            world_to_proj,
            layer1_blend_mode: 0,
            layer1_use_hue_ramp: 0,
            layer1_intensity: 1.0,
            layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
            layer1_color: Vec4::ONE,
            layer1_hue0: Vec4::ONE,
            layer1_hue1: Vec4::ONE,
            layer1_hue2: Vec4::ONE,
            layer1_hue3: Vec4::ONE,
            fresnel1: Vec4::new(l1_edge, l1_face, 0.0, 0.0),
            angle0: super::materials::angle_vec(
                p.falloff_angle_start.sample_at(0.0, p.duration),
                p.falloff_angle_stop.sample_at(0.0, p.duration),
            ),
            angle1: super::materials::angle_vec(
                p.layer1
                    .as_ref()
                    .map(|l| l.falloff_angle_start.sample_at(0.0, p.duration))
                    .unwrap_or(180.0),
                p.layer1
                    .as_ref()
                    .map(|l| l.falloff_angle_stop.sample_at(0.0, p.duration))
                    .unwrap_or(180.0),
            ),
            layer1_texture: None,
        }),
    });
    let ground_mesh = if is_attached_volume {
        volume.clone()
    } else {
        build_terrain_projector_mesh(base_pos, base_rot, base_scale, walk, quad, meshes)
    };
    let attached_parent = is_attached_volume.then_some(placed.entity);
    // A ground drape is a world-space sheet at its own size. An attached
    // volume is a child of the projector node, and that node's transform
    // already carries `_fxScale`, so the child divides `place.scale` (or full
    // `node_scale` for non-node attachments) back out so its own
    // `GlobalTransform` carries the true half-extents.
    let node_scale = placed.world.compute_transform().scale;
    let div_scale = if matches!(&p.place.attach, swtor_combat_data::fx::NodeRef::Node(_)) {
        Vec3::from_array(p.place.scale)
    } else {
        node_scale
    };
    let inv_scale = Vec3::new(
        if div_scale.x.abs() > 1e-6 {
            1.0 / div_scale.x
        } else {
            1.0
        },
        if div_scale.y.abs() > 1e-6 {
            1.0 / div_scale.y
        } else {
            1.0
        },
        if div_scale.z.abs() > 1e-6 {
            1.0 / div_scale.z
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
                animated_position: p.animated_position.clone(),
                animated_scale: p.animated_scale.clone(),
                animated_rotation: p.animated_rotation.clone(),
                animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
                base_rot: tm_base_rot,
                fade_in: p.fade_in.clone(),
                fade_out: p.fade_out.clone(),
                fade_out_secs: p
                    .fade_out
                    .as_ref()
                    .and_then(|c| c.cycle_duration)
                    .unwrap_or(0.2),
                fade_out_on_fx_stop: false,
                how_to_stop: p.how_to_stop.clone(),
                stopping: false,
                stop_age: 0.0,
                color: Some(p.color.clone()),
                tint: external_tint,
                u_scroll: p.u_scroll,
                v_scroll: p.v_scroll,
                u_tile: p.u_tile,
                v_tile: p.v_tile,
                is_opaque: false,
                additive: p.additive,
                material: None,
                anim_vfx_material: None,
                anim_uv_material: None,
                anim_flipbook_material: None,
                decal_material: Some(mat.clone()),
            },
        ))
        .id();
    if let Some(parent) = attached_parent {
        try_add_child(commands, parent, ent);
    } else if p.place.attach != swtor_combat_data::fx::NodeRef::None || !p.name.is_empty() {
        // Ground projectors stay world-aligned, so track `ent` separately in `owned`.
    }
    inst.owned.push(ent);
    commands.entity(ent).insert(FxProjectorFresnel {
        age: 0.0,
        duration: p.duration,
        edge0: p.fresnel_edge.clone(),
        facing0: p.fresnel_facing.clone(),
        intensity0: Some(p.color_intensity.clone()),
        angle_start0: p.falloff_angle_start.clone(),
        angle_stop0: p.falloff_angle_stop.clone(),
        edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
        facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
        intensity1: p.layer1.as_ref().map(|l| l.color_intensity.clone()),
        angle_start1: p
            .layer1
            .as_ref()
            .map(|l| l.falloff_angle_start.clone())
            .unwrap_or_else(|| Curve::constant(180.0)),
        angle_stop1: p
            .layer1
            .as_ref()
            .map(|l| l.falloff_angle_stop.clone())
            .unwrap_or_else(|| Curve::constant(180.0)),
        color1: p.layer1.as_ref().map(|l| l.color.clone()),
        world_matrix: is_attached_volume.then_some((ent, Vec3::ONE)),
        material: mat.clone(),
    });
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
                Visibility::Inherited,
                NotShadowCaster,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: p.duration,
                    base_pos: vert_pos,
                    base_scale,
                    animated_position: p.animated_position.clone(),
                    animated_scale: p.animated_scale.clone(),
                    animated_rotation: p.animated_rotation.clone(),
                    animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
                    base_rot: vert_rot,
                    fade_in: p.fade_in.clone(),
                    fade_out: p.fade_out.clone(),
                    fade_out_secs: p
                        .fade_out
                        .as_ref()
                        .and_then(|c| c.cycle_duration)
                        .unwrap_or(0.2),
                    fade_out_on_fx_stop: false,
                    how_to_stop: p.how_to_stop.clone(),
                    stopping: false,
                    stop_age: 0.0,
                    color: Some(p.color.clone()),
                    tint: external_tint,
                    u_scroll: p.u_scroll,
                    v_scroll: p.v_scroll,
                    u_tile: p.u_tile,
                    v_tile: p.v_tile,
                    is_opaque: false,
                    additive: p.additive,
                    material: None,
                    decal_material: None,
                    anim_vfx_material: None,
                    anim_uv_material: None,
                    anim_flipbook_material: None,
                },
            ))
            .id();
        inst.owned.push(vert_ent);
    }
    if let Some(l1) = &p.layer1
        && let Some(l1_res) = resolve_layer1(p, cache, install, images)
    {
        let static_l1 = l1.animated_position.is_none()
            && l1.animated_scale.is_none()
            && l1.animated_rotation.is_none()
            && l1.animated_full_rotation_deg.is_none();
        if static_l1 && let Some(mut primary_mat) = decal_materials.get_mut(&mat) {
            primary_mat.extension.has_layer1 = 1;
            primary_mat.extension.layer1_blend_mode = l1_res.blend_mode;
            primary_mat.extension.layer1_use_hue_ramp = l1_res.use_hue;
            primary_mat.extension.layer1_intensity = l1_res.intensity0;
            primary_mat.extension.layer1_uv_scale_offset =
                Vec4::new(l1_res.u_tile, l1_res.v_tile, 0.0, 0.0);
            primary_mat.extension.layer1_color =
                super::materials::srgba_to_linear_vec4(l1_res.color0);
            primary_mat.extension.layer1_hue0 = l1_res.hues[0];
            primary_mat.extension.layer1_hue1 = l1_res.hues[1];
            primary_mat.extension.layer1_hue2 = l1_res.hues[2];
            primary_mat.extension.layer1_hue3 = l1_res.hues[3];
            primary_mat.extension.layer1_texture = Some(l1_res.tex);
            if l1_res.u_scroll != 0.0
                || l1_res.v_scroll != 0.0
                || l1_res.u_tile != 1.0
                || l1_res.v_tile != 1.0
            {
                commands.entity(ent).insert(FxProjectorLayer1Scroll {
                    u_scroll: l1_res.u_scroll,
                    v_scroll: l1_res.v_scroll,
                    u_tile: l1_res.u_tile,
                    v_tile: l1_res.v_tile,
                });
            }
            return;
        }
        let mat1 = decal_materials.add(ProjectorDecalMaterial {
            base: StandardMaterial {
                base_color: Color::srgba(
                    l1_res.color0[0],
                    l1_res.color0[1],
                    l1_res.color0[2],
                    l1_res.color0[3],
                ),
                base_color_texture: Some(l1_res.tex),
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
            extension: viewer::bindless::Bindless(ProjectorDecalExt {
                fresnel_edge: l1_res.edge,
                fresnel_facing: l1_res.facing,
                is_additive: u32::from(l1.additive),
                intensity: l1_res.intensity0,
                project_two_sided: u32::from(p.project_two_sided),
                box_falloff: if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
                    3
                } else {
                    2
                },
                use_hue_ramp: l1_res.use_hue,
                has_layer1: 0,
                hue0: l1_res.hues[0],
                hue1: l1_res.hues[1],
                hue2: l1_res.hues[2],
                hue3: l1_res.hues[3],
                world_to_proj,
                layer1_blend_mode: 0,
                layer1_use_hue_ramp: 0,
                layer1_intensity: 1.0,
                layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
                layer1_color: Vec4::ONE,
                layer1_hue0: Vec4::ONE,
                layer1_hue1: Vec4::ONE,
                layer1_hue2: Vec4::ONE,
                layer1_hue3: Vec4::ONE,
                fresnel1: Vec4::new(1.0, 1.0, 0.0, 0.0),
                angle0: super::materials::angle_vec(
                    l1.falloff_angle_start.sample_at(0.0, p.duration),
                    l1.falloff_angle_stop.sample_at(0.0, p.duration),
                ),
                angle1: super::materials::angle_vec(
                    l1.falloff_angle_start.sample_at(0.0, p.duration),
                    l1.falloff_angle_stop.sample_at(0.0, p.duration),
                ),
                layer1_texture: None,
            }),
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
                Visibility::Inherited,
                NotShadowCaster,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: p.duration,
                    base_pos: l1_pos,
                    base_scale: l1_scale,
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
                    fade_out_secs: p
                        .fade_out
                        .as_ref()
                        .and_then(|c| c.cycle_duration)
                        .unwrap_or(0.2),
                    fade_out_on_fx_stop: false,
                    how_to_stop: p.how_to_stop.clone(),
                    stopping: false,
                    stop_age: 0.0,
                    color: Some(l1.color.clone()),
                    tint: [1.0; 4],
                    u_scroll: l1.u_scroll,
                    v_scroll: l1.v_scroll,
                    u_tile: l1.u_tile,
                    v_tile: l1.v_tile,
                    is_opaque: false,
                    additive: l1.additive,
                    material: None,
                    anim_vfx_material: None,
                    anim_uv_material: None,
                    anim_flipbook_material: None,
                    decal_material: Some(mat1.clone()),
                },
            ))
            .id();
        commands.entity(ent1).insert(FxProjectorFresnel {
            age: 0.0,
            duration: p.duration,
            edge0: l1.fresnel_edge.clone(),
            facing0: l1.fresnel_facing.clone(),
            intensity0: Some(l1.color_intensity.clone()),
            angle_start0: l1.falloff_angle_start.clone(),
            angle_stop0: l1.falloff_angle_stop.clone(),
            edge1: None,
            facing1: None,
            intensity1: None,
            angle_start1: Curve::constant(180.0),
            angle_stop1: Curve::constant(180.0),
            color1: None,
            world_matrix: is_attached_volume.then_some((ent1, Vec3::ONE)),
            material: mat1,
        });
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

struct ResolvedLayer1Gpu {
    tex: Handle<Image>,
    blend_mode: u32,
    use_hue: u32,
    hues: [Vec4; 4],
    intensity0: f32,
    color0: [f32; 4],
    edge: f32,
    facing: f32,
    u_scroll: f32,
    v_scroll: f32,
    u_tile: f32,
    v_tile: f32,
}

fn projector_hue_stops(
    hue_stops: Option<&[[f32; 4]; 4]>,
    hue_ramp: Option<&Curve<[f32; 4]>>,
    enabled: bool,
) -> (u32, [Vec4; 4]) {
    if enabled {
        if let Some(stops) = hue_stops {
            return (1, stops.map(Vec4::from_array));
        }
        if let Some(ramp) = hue_ramp {
            return (1, curve_to_four_hue_stops(ramp));
        }
    }
    (
        0,
        [
            Vec4::new(0.0, 0.0, 0.0, 0.0),
            Vec4::new(0.33, 0.33, 0.33, 0.333),
            Vec4::new(0.67, 0.67, 0.67, 0.667),
            Vec4::new(1.0, 1.0, 1.0, 1.0),
        ],
    )
}

fn resolve_layer1(
    p: &ResolvedProjector,
    cache: &mut FxTextureCache,
    install: Option<&SharedInstall>,
    images: &mut Assets<Image>,
) -> Option<ResolvedLayer1Gpu> {
    let l1 = p.layer1.as_ref()?;
    if l1.texture.as_deref().is_some_and(|t| {
        let lower = t.to_ascii_lowercase();
        lower.ends_with("solidwhite_wrap.dds") || lower.ends_with("/white.dds")
    }) {
        return None;
    }
    let scrolling =
        l1.u_scroll != 0.0 || l1.v_scroll != 0.0 || l1.u_tile != 1.0 || l1.v_tile != 1.0;
    let tex = cache.texture_projector(l1.texture.as_deref(), None, scrolling, install, images)?;
    let (use_hue, hues) = projector_hue_stops(
        l1.hue_stops.as_ref(),
        l1.hue_ramp.as_ref(),
        l1.use_hueing
            || (p.use_hue && l1.hue_stops.is_some())
            || (l1.use_external_hue && l1.hue_stops.is_some()),
    );
    let (edge, facing) = projector_fresnel(
        l1.fresnel_edge.as_ref(),
        l1.fresnel_facing.as_ref(),
        0.0,
        p.duration,
    );
    Some(ResolvedLayer1Gpu {
        tex,
        blend_mode: l1.blend_mode,
        use_hue,
        hues,
        intensity0: l1.color_intensity.sample_at(0.0, p.duration),
        color0: l1.color.sample_at(0.0, p.duration),
        edge,
        facing,
        u_scroll: l1.u_scroll,
        v_scroll: l1.v_scroll,
        u_tile: l1.u_tile,
        v_tile: l1.v_tile,
    })
}

/// Defers overlay attachment for a `ModelsInFxOnly` projector onto all
/// `Mesh3d` descendants of `model_nodes`.
///
/// Deferred into `commands.queue` so meshes parented in the same frame via
/// `try_add_child` are found regardless of whether `StartModel` or
/// `StartProjector` runs first.
pub(super) fn queue_fx_model_overlays(
    commands: &mut Commands,
    controller: Entity,
    mat: Handle<ProjectorDecalMaterial>,
    model_nodes: Vec<Entity>,
) {
    if model_nodes.is_empty() {
        return;
    }
    commands.queue(move |world: &mut World| {
        if world.get_entity(controller).is_err() {
            return;
        }
        let mut targets = Vec::new();
        let mut stack = model_nodes;
        while let Some(e) = stack.pop() {
            if world.get::<Mesh3d>(e).is_some() && world.get::<FxDecalOverlay>(e).is_none() {
                targets.push(e);
            }
            if let Some(ch) = world.get::<Children>(e) {
                stack.extend(ch.iter());
            }
        }
        let mut spawned = Vec::new();
        let layers = bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]);
        for e in targets {
            let Some(mesh) = world.get::<Mesh3d>(e).cloned() else {
                continue;
            };
            let tf = world
                .get::<Transform>(e)
                .copied()
                .unwrap_or(Transform::IDENTITY);
            let parent = world.get::<ChildOf>(e).map(|c| c.parent());
            let overlay = world
                .spawn((
                    mesh,
                    MeshMaterial3d(mat.clone()),
                    tf,
                    Visibility::Visible,
                    NotShadowCaster,
                    FxNode,
                    layers.clone(),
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
            shell.overlays.extend(spawned);
        }
    });
}

/// Paints a `_fxProjectOnModelsInFxOnly` projector onto all active model nodes
/// in the same effect, clipped by the projector's box.
#[allow(clippy::too_many_arguments)]
fn spawn_fx_model_projector(
    commands: &mut Commands,
    inst: &mut FxInstance,
    p: &ResolvedProjector,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    decal_materials: &mut Assets<ProjectorDecalMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let placed = super::place::spawn_placed(commands, inst, &p.name, &p.place, (), bodies, places);
    let controller = placed.entity;
    let scrolling = p.u_scroll != 0.0 || p.v_scroll != 0.0 || p.u_tile != 1.0 || p.v_tile != 1.0;
    let Some(tex) = cache.texture_projector(p.texture.as_deref(), None, scrolling, install, images)
    else {
        return;
    };
    let (world_scale, rot, pos) = placed.world.to_scale_rotation_translation();
    let c0 = p.color.sample_at(0.0, p.duration);
    let ci0 = p.color_intensity.sample_at(0.0, p.duration);
    let fade0 = p
        .fade_in
        .as_ref()
        .map(|fi| {
            let period = fi.cycle_duration.unwrap_or(p.duration).max(0.01);
            fi.sample_at(0.0, period).clamp(0.0, 2.0)
        })
        .unwrap_or(1.0);
    let base_color = if p.additive {
        let f = (c0[3] * fade0).clamp(0.0, 2.0);
        Color::srgba(
            (c0[0] * f).max(0.0),
            (c0[1] * f).max(0.0),
            (c0[2] * f).max(0.0),
            1.0,
        )
    } else {
        Color::srgba(
            c0[0].max(0.0),
            c0[1].max(0.0),
            c0[2].max(0.0),
            (c0[3] * fade0).clamp(0.0, 1.0),
        )
    };
    let (f_edge0, f_face0) = projector_fresnel(
        p.fresnel_edge.as_ref(),
        p.fresnel_facing.as_ref(),
        0.0,
        p.duration,
    );
    let (use_hue, [h0, h1, h2, h3]) = projector_hue_stops(
        p.hue_stops.as_ref(),
        p.hue_ramp.as_ref(),
        p.use_hueing
            || (p.use_hue && p.hue_stops.is_some())
            || (p.use_external_hue && p.hue_stops.is_some()),
    );
    let l1_opt = resolve_layer1(p, cache, install, images);
    let unit_factor = Vec3::new(
        if p.place.scale[0].abs() > 1e-4 {
            p.scale[0].abs() / p.place.scale[0].abs()
        } else {
            1.0
        },
        if p.place.scale[1].abs() > 1e-4 {
            p.scale[1].abs() / p.place.scale[1].abs()
        } else {
            1.0
        },
        if p.place.scale[2].abs() > 1e-4 {
            p.scale[2].abs() / p.place.scale[2].abs()
        } else {
            1.0
        },
    );
    let half_mult = unit_factor * 0.5;
    let half_scale = Vec3::new(
        (world_scale.x.abs() * half_mult.x).max(0.01),
        (world_scale.y.abs() * half_mult.y).max(0.01),
        (world_scale.z.abs() * half_mult.z).max(0.01),
    );
    let world_to_proj = Transform::from_translation(pos)
        .with_rotation(rot)
        .with_scale(half_scale)
        .to_matrix()
        .inverse();
    let fade_out_secs = p
        .fade_out
        .as_ref()
        .and_then(|c| c.cycle_duration)
        .unwrap_or(0.2);
    let mat = decal_materials.add(ProjectorDecalMaterial {
        base: StandardMaterial {
            base_color,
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
        extension: viewer::bindless::Bindless(ProjectorDecalExt {
            fresnel_edge: f_edge0,
            fresnel_facing: f_face0,
            is_additive: u32::from(p.additive),
            intensity: ci0,
            project_two_sided: u32::from(p.project_two_sided),
            box_falloff: if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
                3
            } else {
                2
            },
            use_hue_ramp: use_hue,
            has_layer1: u32::from(l1_opt.is_some()),
            hue0: h0,
            hue1: h1,
            hue2: h2,
            hue3: h3,
            world_to_proj,
            layer1_blend_mode: l1_opt.as_ref().map(|l| l.blend_mode).unwrap_or(0),
            layer1_use_hue_ramp: l1_opt.as_ref().map(|l| l.use_hue).unwrap_or(0),
            layer1_intensity: l1_opt.as_ref().map(|l| l.intensity0).unwrap_or(1.0),
            layer1_uv_scale_offset: l1_opt
                .as_ref()
                .map(|l| Vec4::new(l.u_tile, l.v_tile, 0.0, 0.0))
                .unwrap_or(Vec4::new(1.0, 1.0, 0.0, 0.0)),
            layer1_color: l1_opt
                .as_ref()
                .map(|l| super::materials::srgba_to_linear_vec4(l.color0))
                .unwrap_or(Vec4::ONE),
            layer1_hue0: l1_opt.as_ref().map(|l| l.hues[0]).unwrap_or(Vec4::ONE),
            layer1_hue1: l1_opt.as_ref().map(|l| l.hues[1]).unwrap_or(Vec4::ONE),
            layer1_hue2: l1_opt.as_ref().map(|l| l.hues[2]).unwrap_or(Vec4::ONE),
            layer1_hue3: l1_opt.as_ref().map(|l| l.hues[3]).unwrap_or(Vec4::ONE),
            fresnel1: l1_opt
                .as_ref()
                .map(|l| Vec4::new(l.edge, l.facing, 0.0, 0.0))
                .unwrap_or(Vec4::new(1.0, 1.0, 0.0, 0.0)),
            angle0: super::materials::angle_vec(
                p.falloff_angle_start.sample_at(0.0, p.duration),
                p.falloff_angle_stop.sample_at(0.0, p.duration),
            ),
            angle1: super::materials::angle_vec(
                p.layer1
                    .as_ref()
                    .map(|l| l.falloff_angle_start.sample_at(0.0, p.duration))
                    .unwrap_or(180.0),
                p.layer1
                    .as_ref()
                    .map(|l| l.falloff_angle_stop.sample_at(0.0, p.duration))
                    .unwrap_or(180.0),
            ),
            layer1_texture: l1_opt.as_ref().map(|l| l.tex.clone()),
        }),
    });
    commands.entity(controller).insert((
        FxDecalShell {
            age: 0.0,
            duration: p.duration,
            u_scroll: p.u_scroll,
            v_scroll: p.v_scroll,
            u_tile: p.u_tile,
            v_tile: p.v_tile,
            l1_u_scroll: l1_opt.as_ref().map(|l| l.u_scroll).unwrap_or(0.0),
            l1_v_scroll: l1_opt.as_ref().map(|l| l.v_scroll).unwrap_or(0.0),
            l1_u_tile: l1_opt.as_ref().map(|l| l.u_tile).unwrap_or(1.0),
            l1_v_tile: l1_opt.as_ref().map(|l| l.v_tile).unwrap_or(1.0),
            has_layer1: l1_opt.is_some(),
            color0: p.color.clone(),
            fade_in: p.fade_in.clone(),
            fade_out: p.fade_out.clone(),
            fade_out_secs,
            how_to_stop: p.how_to_stop.clone(),
            stopping: false,
            stop_age: 0.0,
            material: mat.clone(),
            overlays: Vec::new(),
        },
        FxProjectorFresnel {
            age: 0.0,
            duration: p.duration,
            edge0: p.fresnel_edge.clone(),
            facing0: p.fresnel_facing.clone(),
            intensity0: Some(p.color_intensity.clone()),
            angle_start0: p.falloff_angle_start.clone(),
            angle_stop0: p.falloff_angle_stop.clone(),
            edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
            facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
            intensity1: p.layer1.as_ref().map(|l| l.color_intensity.clone()),
            angle_start1: p
                .layer1
                .as_ref()
                .map(|l| l.falloff_angle_start.clone())
                .unwrap_or_else(|| Curve::constant(180.0)),
            angle_stop1: p
                .layer1
                .as_ref()
                .map(|l| l.falloff_angle_stop.clone())
                .unwrap_or_else(|| Curve::constant(180.0)),
            color1: p.layer1.as_ref().map(|l| l.color.clone()),
            world_matrix: Some((controller, half_mult)),
            material: mat.clone(),
        },
        FxTimedMesh {
            age: 0.0,
            delay: 0.0,
            duration: p.duration,
            base_pos: placed.local.translation,
            base_scale: placed.local.scale,
            animated_position: p.animated_position.clone(),
            animated_scale: p.animated_scale.clone(),
            animated_rotation: p.animated_rotation.clone(),
            animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
            base_rot: placed.local.rotation,
            fade_in: None,
            fade_out: None,
            fade_out_secs,
            fade_out_on_fx_stop: false,
            how_to_stop: String::new(),
            stopping: false,
            stop_age: 0.0,
            color: None,
            tint: [1.0; 4],
            u_scroll: 0.0,
            v_scroll: 0.0,
            u_tile: 1.0,
            v_tile: 1.0,
            is_opaque: true,
            additive: p.additive,
            material: None,
            anim_vfx_material: None,
            anim_uv_material: None,
            anim_flipbook_material: None,
            decal_material: None,
        },
    ));
    inst.fx_model_projectors.push((controller, mat.clone()));
    queue_fx_model_overlays(commands, controller, mat, inst.fx_model_nodes.clone());
}

pub(super) fn spawn_light_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    l: &ResolvedLight,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let node =
        super::place::spawn_placed(commands, inst, &l.name, &l.place, (), bodies, places).entity;
    let sampled_intensity = l.intensity.sample_at(0.0, l.duration).max(0.0);
    // Some authored FX lights (such as `lightsaber_light` in `all_lightsaber_dynamic`)
    // author `_fxIntensity = 0` with `_fxHowToStart = FADEIN` and `_fxFadeIn` ramping
    // `0 -> 1`. Detect an all-zero intensity curve once at spawn so `fade_in` brings
    // the light up to `1.0` without distorting non-constant curves that start at `0.0`.
    let zero_intensity_curve =
        l.intensity.keys.is_empty() || l.intensity.keys.iter().all(|k| k.value <= 1e-4);
    let raw_intensity = if zero_intensity_curve && l.fade_in.is_some() {
        1.0
    } else {
        sampled_intensity
    };
    let is_player_fx = inst.caster == viewer::PLAYER || inst.owner_caster == viewer::PLAYER;
    let is_character_attached =
        inst.target_entity.is_some() || inst.caster.0 != 0 || inst.owner_caster.0 != 0;
    let priority = if is_player_fx || inst.target_entity.is_some() {
        0
    } else if is_character_attached {
        1
    } else {
        2
    };
    let init_mult = l
        .fade_in
        .as_ref()
        .map(|fi| {
            let fi_dur = fi.cycle_duration.unwrap_or(0.2).max(0.05);
            fi.sample_at(0.0, fi_dur).clamp(0.0, 2.0)
        })
        .unwrap_or(1.0);
    let init_swtor_intensity = raw_intensity * init_mult;
    let light_eval =
        crate::fx_eval::eval_light_params(raw_intensity, l.range_he, l.inner_angle, l.outer_angle);
    let base_lumens = light_eval.lumens;
    let init_lumens = crate::fx_eval::fx_light_lumens(init_swtor_intensity);
    let range = light_eval.range_m;
    let c0 = l.color.sample_at(0.0, l.duration);
    let color = Color::srgb(c0[0], c0[1], c0[2]);
    let fade_out_secs = l
        .fade_out
        .as_ref()
        .and_then(|c| c.cycle_duration)
        .unwrap_or(0.2);
    let light_comp = FxPointLight {
        age: 0.0,
        delay: 0.0,
        duration: if l.duration.is_finite() {
            l.duration.max(0.05)
        } else {
            f32::INFINITY
        },
        base_intensity: base_lumens,
        base_swtor_intensity: raw_intensity,
        zero_intensity_curve,
        priority,
        intensity_curve: l.intensity.clone(),
        color_curve: l.color.clone(),
        fade_in: l.fade_in.clone(),
        fade_out: l.fade_out.clone(),
        fade_out_secs,
        how_to_stop: l.how_to_stop.clone(),
        stopping: false,
        stop_age: 0.0,
    };
    let (dir, proj_right, proj_up) =
        viewer::swtor_lights::SwtorLocalLightSource::projection_basis(Quat::IDENTITY);
    let flags = viewer::swtor_lights::SwtorLocalLightSource::build_flags(
        l.do_characters || l.do_caster || l.do_target,
        l.do_specular,
        l.do_bump,
        l.reflect,
        l.do_heightmaps,
        l.do_granny,
        l.do_speed_tree,
        l.do_water,
        false,
        false,
        false,
        false,
    );
    let swtor_source = viewer::swtor_lights::SwtorLocalLightSource {
        light_type: if l.is_spot {
            viewer::swtor_lights::SWTOR_LIGHT_TYPE_SPOT
        } else {
            viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI
        },
        color: [c0[0].max(0.0), c0[1].max(0.0), c0[2].max(0.0)],
        intensity: init_swtor_intensity,
        range,
        half_extents: Vec3::splat(range),
        inv_rear_falloff: 1.0,
        dir,
        proj_right,
        proj_up,
        inner_angle: light_eval.inner_angle_rad,
        outer_angle: light_eval.outer_angle_rad,
        shadow_angle: std::f32::consts::FRAC_PI_2,
        shadow_dead_zone: 0.01,
        shadow_depth_bias: 0.015,
        flags,
        gobo_uv_rect: [0.0; 4],
        falloff_v: -1.0,
        ramp_v: -1.0,
        room: String::new(),
        restrict_to_room: false,
        fade: if init_swtor_intensity <= 1e-4 {
            0.0
        } else {
            1.0
        },
        target_fade: 1.0,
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
                intensity: init_lumens,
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
            swtor_source,
        ));
        if char_only {
            ec.insert(bevy::camera::visibility::RenderLayers::layer(2));
        }
        ec.id()
    } else {
        let mut ec = commands.spawn((
            PointLight {
                color,
                intensity: init_lumens,
                range,
                radius: light_radius,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::IDENTITY,
            FxNode,
            light_comp,
            swtor_source,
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
