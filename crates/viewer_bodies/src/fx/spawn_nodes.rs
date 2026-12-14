use std::collections::HashSet;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_world::fx::{
    EmitterShape, ModelBlend, ResolvedDummy, ResolvedEmitter, ResolvedModel, TransformCurve,
};
use viewer::state::SharedInstall;

use super::*;
use crate::SkinnedBody;

pub(super) fn spawn_dummy_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    d: &ResolvedDummy,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    super::place::spawn_placed(commands, inst, &d.name, &d.place, (), bodies, places);
    if !d.name.is_empty() {
        inst.events.push(FxEvent::Started(d.name.clone()));
    }
}

pub(super) fn register_anim_vfx(
    mat_id: AssetId<StandardMaterial>,
    slot: &swtor_world::fx::ResolvedModelMaterial,
    flat_colour: [f32; 4],
    cache: &mut FxTextureCache,
    install: Option<&SharedInstall>,
    images: &mut Assets<Image>,
) {
    let Some(vfx) = &slot.anim_vfx else {
        return;
    };
    let tex = |path: Option<&str>, cache: &mut FxTextureCache, images: &mut Assets<Image>| {
        let p = path?;
        let norm = fmt_swtor::fxspec::normalize_fx_path(p, "/resources")
            .unwrap_or_else(|| format!("/{p}"));
        cache.texture_addressed(Some(norm.as_str()), false, install, images)
    };
    let rotation_map1 = tex(vfx.rotation_map1.as_deref(), cache, images);
    let layer2 = tex(vfx.animated_texture1.as_deref(), cache, images);
    let layer3 = tex(vfx.animated_texture2.as_deref(), cache, images);
    let ext = viewer::animated_vfx::AnimatedVfxExt {
        uniform: viewer::animated_vfx::AnimatedVfxUniform::from_anim_vfx(
            vfx,
            flat_colour,
            slot.hue_stops,
            rotation_map1.is_some(),
        ),
        rotation_map1,
        layer2,
        layer3,
    };
    viewer::animated_vfx::register(mat_id, viewer::animated_vfx::LayeredVfx { ext });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_model_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    m: &ResolvedModel,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    distortion_materials: &mut Assets<crate::distortion::DistortionMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    // The model's scene node goes where the client puts it. Its meshes
    // hang from it, so a transformer that moves the node moves them too.
    let node =
        super::place::spawn_placed(commands, inst, &m.name, &m.place, (), bodies, places).entity;
    let parent_ent = Some(node);
    let tf = Transform::IDENTITY;
    if let Some(tr) = &m.transformer {
        inst.transformers.push(ActiveTransformer {
            entity: node,
            tr: tr.clone(),
            age: 0.0,
            last_cycle: 0,
            base_pos: Vec3::ZERO,
            base_rot: Quat::IDENTITY,
            base_scale: Vec3::ONE,
            initialized: false,
        });
    }
    if m.ignore_external_projectors {
        commands.entity(node).insert(IgnoreExternalProjectors);
    }
    if !m.name.is_empty() {
        inst.events.push(FxEvent::Started(m.name.clone()));
    }

    // Invisible/dummy/test-axis/zero-scale models (e.g. `fx_dummy_cube.gr2`,
    // `andy_test_axis.gr2`, `fx_invis_sphere_double.gr2`), and models using the
    // all-black `fx_transparent_d.dds` placeholder without an in-FX projector,
    // act as parent transform anchors and trigger downstream nodes.
    let res_lower = m.resource.to_ascii_lowercase();
    let is_transparent_placeholder = m
        .diffuse_texture
        .as_deref()
        .is_some_and(|p| p.to_ascii_lowercase().ends_with("fx_transparent_d.dds"));
    let fx_only_projector = if is_transparent_placeholder || res_lower.contains("fx_invis_") {
        inst.spec
            .projectors
            .iter()
            .find(|p| !p.project_on_world && p.texture.is_some())
            .cloned()
    } else {
        None
    };
    let is_invisible_anchor = res_lower.ends_with("fx_dummy_cube.gr2")
        || res_lower.contains("test_axis")
        || (res_lower.contains("fx_invis_") && fx_only_projector.is_none())
        || (is_transparent_placeholder && fx_only_projector.is_none())
        || (m.scale[0].abs() < 1e-4 && m.scale[1].abs() < 1e-4 && m.scale[2].abs() < 1e-4);
    let mesh_list_opt = if is_invisible_anchor {
        None
    } else {
        cache.model_meshes(&m.resource, install, meshes)
    };
    let Some(mesh_list) = mesh_list_opt else {
        return;
    };
    let mut c0 = m
        .color
        .as_ref()
        .map(|c| c.sample(0.0))
        .unwrap_or([1.0, 1.0, 1.0, 1.0]);
    if m.fade_in > 0.005 {
        c0[3] = 0.0;
    }

    let is_distortion_model = res_lower.contains("distort")
        || res_lower.contains("refract")
        || res_lower.contains("heatwave")
        || res_lower.contains("shockwave")
        || m.materials
            .iter()
            .any(|s| s.material_name.to_ascii_lowercase().contains("distort"));
    let distortion_mat = if is_distortion_model {
        let primary_tex = cache.texture_masked(m.diffuse_texture.as_deref(), None, install, images);
        let second_tex = cache.texture_masked(m.mask_texture.as_deref(), None, install, images);
        Some(
            distortion_materials.add(crate::distortion::DistortionMaterial {
                base: StandardMaterial {
                    base_color: Color::srgba(
                        c0[0] * m.tint[0],
                        c0[1] * m.tint[1],
                        c0[2] * m.tint[2],
                        c0[3] * m.tint[3],
                    ),
                    base_color_texture: primary_tex,
                    specular_transmission: 0.9,
                    ior: 1.08,
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    cull_mode: None,
                    ..default()
                },
                extension: crate::distortion::DistortionExt {
                    pan: Vec2::new(m.uv_scroll[0], m.uv_scroll[1]),
                    rot_speed: 0.4,
                    uv_scale: 1.0,
                    strength: 1.0,
                    alpha_max: (c0[3] * m.tint[3]).clamp(0.15, 1.0),
                    fresnel_hue0: Vec4::new(
                        c0[0] * m.tint[0],
                        c0[1] * m.tint[1],
                        c0[2] * m.tint[2],
                        1.0,
                    ),
                    has_second_map: u32::from(second_tex.is_some()),
                    second_map: second_tex,
                },
            }),
        )
    } else {
        None
    };

    let mut build_mat = |diffuse: Option<&str>,
                         mask: Option<&str>,
                         tint: [f32; 4],
                         blend: ModelBlend|
     -> Option<(Handle<StandardMaterial>, bool, bool)> {
        let tex = cache.texture_masked(diffuse, mask, install, images);
        if tex.is_none() && blend != ModelBlend::Opaque {
            return None;
        }
        let (alpha_mode, unlit, is_opaque, additive) = match blend {
            ModelBlend::Opaque => (AlphaMode::Opaque, false, true, false),
            ModelBlend::AlphaBlend => (AlphaMode::Blend, true, false, false),
            ModelBlend::Additive => (AlphaMode::Add, true, false, true),
        };
        let fade = if additive {
            (c0[3] * tint[3]).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let handle = materials.add(StandardMaterial {
            base_color: Color::srgba(
                c0[0] * tint[0] * fade,
                c0[1] * tint[1] * fade,
                c0[2] * tint[2] * fade,
                if additive { 1.0 } else { c0[3] * tint[3] },
            ),
            base_color_texture: tex,
            emissive: LinearRgba::BLACK,
            unlit,
            alpha_mode,
            cull_mode: if is_opaque {
                Some(bevy::render::render_resource::Face::Back)
            } else {
                None
            },
            ..default()
        });
        Some((handle, is_opaque, additive))
    };

    #[allow(clippy::type_complexity)]
    let slot_mats: Vec<(
        String,
        Option<(Handle<StandardMaterial>, [f32; 4], [f32; 2], bool, bool)>,
    )> = m
        .materials
        .iter()
        .map(|slot| {
            let built = build_mat(
                slot.diffuse_texture.as_deref(),
                slot.mask_texture.as_deref(),
                slot.tint,
                slot.blend,
            )
            .map(|(h, op, add)| (h, slot.tint, slot.uv_scroll, op, add));
            (slot.material_name.to_ascii_lowercase(), built)
        })
        .collect();

    let Some((primary_mat, primary_opaque, primary_additive)) = fx_only_projector
        .as_ref()
        .and_then(|proj| {
            let pc = proj.color.sample(0.25);
            // Multiply by 2.5 to compensate for 4 overlapping projectors in SWTOR
            // and sRGB-to-linear darkening on StandardMaterial::base_color.
            let tint = [
                (pc[0].max(0.15) * 2.5).min(4.0),
                (pc[1].max(0.15) * 2.5).min(4.0),
                (pc[2].max(0.15) * 2.5).min(4.0),
                pc[3].clamp(0.6, 1.0),
            ];
            build_mat(proj.texture.as_deref(), None, tint, ModelBlend::Additive)
        })
        .or_else(|| {
            build_mat(
                m.diffuse_texture.as_deref(),
                m.mask_texture.as_deref(),
                m.tint,
                m.blend,
            )
        })
        .or_else(|| {
            slot_mats
                .iter()
                .find_map(|(_, s)| s.as_ref().map(|(h, _, _, op, add)| (h.clone(), *op, *add)))
        })
    else {
        return;
    };
    for (slot, (_, built)) in m.materials.iter().zip(&slot_mats) {
        if let Some((h, tint, _, _, _)) = built {
            let flat = [
                c0[0] * tint[0],
                c0[1] * tint[1],
                c0[2] * tint[2],
                c0[3] * tint[3],
            ];
            register_anim_vfx(h.id(), slot, flat, cache, install, images);
        }
    }
    if fx_only_projector.is_none()
        && let Some(first_slot) = m.materials.first()
    {
        let flat = [
            c0[0] * m.tint[0],
            c0[1] * m.tint[1],
            c0[2] * m.tint[2],
            c0[3] * m.tint[3],
        ];
        register_anim_vfx(primary_mat.id(), first_slot, flat, cache, install, images);
    }

    if !m.name.is_empty() {
        inst.events.push(FxEvent::Started(m.name.clone()));
    }

    if fx_log_enabled() {
        println!(
            "fx[{}] model '{}' res={} parent={:?} slots={} blend={:?} pos={:?} scale={:?}",
            inst.spec.name,
            m.name,
            m.resource,
            m.attach_to_node,
            slot_mats.len(),
            m.blend,
            tf.translation,
            tf.scale
        );
    }
    let dur = m.duration.max(0.05);
    let to_interp = |tc: TransformCurve| match tc {
        TransformCurve::Smooth | TransformCurve::Twist => fmt_swtor::fxspec::Interp::Smooth,
        TransformCurve::EaseIn | TransformCurve::Square => fmt_swtor::fxspec::Interp::EaseIn,
        TransformCurve::EaseOut | TransformCurve::InvSquare => fmt_swtor::fxspec::Interp::EaseOut,
        TransformCurve::Hold => fmt_swtor::fxspec::Interp::Hold,
        TransformCurve::Linear => fmt_swtor::fxspec::Interp::Linear,
    };
    let has_explicit_alpha_curve = m
        .color
        .as_ref()
        .is_some_and(|c| c.keys.len() > 1 && c.keys.iter().any(|k| k.value[3] < 0.99));
    let model_fade_in = (m.fade_in > 0.005 && m.fade_in < dur * 0.9 && !has_explicit_alpha_curve)
        .then(|| {
            let t_in = (m.fade_in / dur).clamp(0.01, 0.9);
            let interp = to_interp(m.fade_in_curve);
            Curve {
                keys: vec![
                    fmt_swtor::fxspec::Keyframe {
                        t: 0.0,
                        value: 0.0,
                        interp,
                    },
                    fmt_swtor::fxspec::Keyframe {
                        t: t_in,
                        value: 1.0,
                        interp: fmt_swtor::fxspec::Interp::Linear,
                    },
                    fmt_swtor::fxspec::Keyframe {
                        t: 1.0,
                        value: 1.0,
                        interp: fmt_swtor::fxspec::Interp::Linear,
                    },
                ],
                loop_mode: fmt_swtor::fxspec::CurveLoopMode::Once,
                cycle_duration: None,
            }
        });
    let model_fade_out = (m.fade_out > 0.005).then(|| {
        let t_out = (1.0 - m.fade_out / dur).clamp(0.0, 0.99);
        let interp = to_interp(m.fade_out_curve);
        Curve {
            keys: vec![
                fmt_swtor::fxspec::Keyframe {
                    t: 0.0,
                    value: 1.0,
                    interp: fmt_swtor::fxspec::Interp::Linear,
                },
                fmt_swtor::fxspec::Keyframe {
                    t: t_out,
                    value: 1.0,
                    interp,
                },
                fmt_swtor::fxspec::Keyframe {
                    t: 1.0,
                    value: 0.0,
                    interp: fmt_swtor::fxspec::Interp::Linear,
                },
            ],
            loop_mode: fmt_swtor::fxspec::CurveLoopMode::Once,
            cycle_duration: None,
        }
    });
    let burst_count = m.burst_count.clamp(1, 12);
    let burst_seed = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let is_burst = burst_count > 1 || m.initial_speed > 0.01 || m.delta_rot_3d != [0.0; 3];
    for burst_idx in 0..burst_count {
        let mut piece_tf = tf;
        let p_seed = burst_seed.wrapping_add(burst_idx.wrapping_mul(2654435761));
        let ir = [
            m.initial_rot_3d[0].sample(fx_hash_f32(p_seed, 11)),
            m.initial_rot_3d[1].sample(fx_hash_f32(p_seed, 12)),
            m.initial_rot_3d[2].sample(fx_hash_f32(p_seed, 13)),
        ];
        if ir[0].abs() > 1e-4 || ir[1].abs() > 1e-4 || ir[2].abs() > 1e-4 {
            piece_tf.rotation *= rot_deg_yxz(ir);
        }
        let piece_vel = if is_burst {
            let (spread, vel) = shape_offset_and_vel(
                EmitterShape::Ellipsoid,
                m.emitter_radius,
                false,
                0.0,
                0.0,
                1.0,
                1.0,
                45.0,
                m.initial_speed,
                burst_idx,
                burst_count,
            );
            piece_tf.translation += spread;
            vel
        } else {
            Vec3::ZERO
        };
        let root = commands
            .spawn((
                piece_tf,
                Visibility::Visible,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: m.duration,
                    base_pos: piece_tf.translation,
                    // The node carries the model's scale.
                    base_scale: Vec3::ONE,
                    velocity: piece_vel,
                    delta_rot_3d: Vec3::from_array(m.delta_rot_3d),
                    delta_rot_local: m.delta_rot_local,
                    buoyancy: m.buoyancy,
                    drag: m.drag,
                    animated_position: None,
                    animated_scale: None,
                    animated_rotation: None,
                    animated_full_rotation_deg: None,
                    base_rot: piece_tf.rotation,
                    fade_in: model_fade_in.clone(),
                    fade_out: model_fade_out.clone(),
                    color: m.color.clone(),
                    tint: fx_only_projector
                        .as_ref()
                        .map(|p| {
                            let pc = p.color.sample(0.25);
                            [
                                (pc[0].max(0.15) * 2.5).min(4.0),
                                (pc[1].max(0.15) * 2.5).min(4.0),
                                (pc[2].max(0.15) * 2.5).min(4.0),
                                pc[3].clamp(0.6, 1.0),
                            ]
                        })
                        .unwrap_or(m.tint),
                    u_scroll: if fx_only_projector.is_some() && m.uv_scroll == [0.0, 0.0] {
                        0.35
                    } else {
                        m.uv_scroll[0]
                    },
                    v_scroll: if fx_only_projector.is_some() && m.uv_scroll == [0.0, 0.0] {
                        0.25
                    } else {
                        m.uv_scroll[1]
                    },
                    u_tile: 1.0,
                    v_tile: 1.0,
                    is_opaque: primary_opaque,
                    additive: primary_additive,
                    material: Some(primary_mat.clone()),
                    decal_material: None,
                    batched_mesh: if distortion_mat.is_none()
                        && mesh_list.len() == 1
                        && parent_ent.is_none()
                    {
                        Some(mesh_list[0].1.clone())
                    } else {
                        None
                    },
                },
            ))
            .id();
        if let Some(parent) = parent_ent {
            try_add_child(commands, parent, root);
        }
        if m.ignore_external_projectors {
            commands.entity(root).insert(IgnoreExternalProjectors);
        }
        if !(distortion_mat.is_none() && mesh_list.len() == 1 && parent_ent.is_none()) {
            let mut animated_extra_slots: HashSet<String> = HashSet::new();
            for (mat_name, mesh) in &mesh_list {
                if let Some(ref dmat) = distortion_mat {
                    let child = commands
                        .spawn((
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(dmat.clone()),
                            Transform::IDENTITY,
                            NotShadowCaster,
                        ))
                        .id();
                    try_add_child(commands, root, child);
                    continue;
                }
                let mat_key = mat_name.trim().to_ascii_lowercase();
                let chosen = if fx_only_projector.is_none() {
                    slot_mats
                        .iter()
                        .find(|(k, _)| *k == mat_key)
                        .and_then(|(_, s)| s.as_ref())
                } else {
                    None
                };
                let child_mat = chosen
                    .map(|(h, _, _, _, _)| h.clone())
                    .unwrap_or_else(|| primary_mat.clone());
                let mut child_cmd = commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(child_mat.clone()),
                    Transform::IDENTITY,
                ));
                if !(m.cast_shadows && primary_opaque) {
                    child_cmd.insert(NotShadowCaster);
                }
                if burst_idx == 0
                    && let Some((_, tint, uv_scroll, is_opaque, additive)) = chosen
                    && animated_extra_slots.insert(mat_key)
                {
                    child_cmd.insert(FxTimedMesh {
                        age: 0.0,
                        delay: 0.0,
                        duration: m.duration,
                        base_pos: Vec3::ZERO,
                        base_scale: Vec3::ONE,
                        velocity: Vec3::ZERO,
                        delta_rot_3d: Vec3::ZERO,
                        delta_rot_local: true,
                        buoyancy: 0.0,
                        drag: 0.0,
                        animated_position: None,
                        animated_scale: None,
                        animated_rotation: None,
                        animated_full_rotation_deg: None,
                        base_rot: Quat::IDENTITY,
                        fade_in: model_fade_in.clone(),
                        fade_out: model_fade_out.clone(),
                        color: m.color.clone(),
                        tint: *tint,
                        u_scroll: uv_scroll[0],
                        v_scroll: uv_scroll[1],
                        u_tile: 1.0,
                        v_tile: 1.0,
                        is_opaque: *is_opaque,
                        additive: *additive,
                        material: Some(child_mat),
                        decal_material: None,
                        batched_mesh: None,
                    });
                }
                let child = child_cmd.id();
                try_add_child(commands, root, child);
            }
        }
        inst.owned.push(root);
        if burst_idx == 0 && !m.name.is_empty() {
            inst.node_materials
                .insert(m.name.to_ascii_lowercase(), primary_mat.clone());
        }
    }
}

/// Starts an emitter node. The node goes where the client puts it (attached
/// to a bone or node, or free with `_fxRotation`), and its particle system
/// runs in that node's frame.
///
/// The client makes particles only when the emitter file names a particle
/// file (`EmitSpec`) of type `BILLBOARD_POINT`, `GRANNY` or `FXSPEC` with a
/// lifespan. Any other emitter, a `DUMMY_EMITTER` among them, is a bare
/// scene node that other nodes can attach to or move.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_emitter_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    e: &ResolvedEmitter,
    lifespan_override: Option<f32>,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    soft_materials: &mut Assets<SoftParticleMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let placed = super::place::spawn_placed(commands, inst, &e.name, &e.place, (), bodies, places);
    if let Some(tr) = &e.transformer {
        // The transformer moves the emitter's node.
        inst.transformers.push(ActiveTransformer {
            entity: placed.entity,
            tr: tr.clone(),
            age: 0.0,
            last_cycle: 0,
            base_pos: Vec3::ZERO,
            base_rot: Quat::IDENTITY,
            base_scale: Vec3::ONE,
            initialized: false,
        });
    }
    if !e.name.is_empty() {
        inst.events.push(FxEvent::Started(e.name.clone()));
    }
    let Some(tree) = &e.tree else {
        return;
    };
    if super::particle_sim::simulated_kind(tree).is_none() {
        return;
    }
    // The crystal colour of the caster's weapon picks a texture when the
    // particle file lists one per weapon colour.
    let weapon_color = bodies
        .iter()
        .find(|(_, b, _, _)| b.0 == inst.owner_caster)
        .and_then(|(_, _, skinned, _)| skinned.and_then(|s| s.weapon_color.as_deref()));
    super::particle_sim::spawn_particle_system(
        commands,
        inst,
        e,
        tree,
        placed.entity,
        weapon_color,
        lifespan_override,
        install,
        cache,
        meshes,
        materials,
        soft_materials,
        images,
    );
}
