use std::collections::HashSet;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_combat_data::fx::{
    ModelBlend, ResolvedDummy, ResolvedEmitter, ResolvedModel, TransformCurve,
};
use viewer::state::SharedInstall;

use super::*;
use viewer_bodies::SkinnedBody;

pub(super) struct FxCustomShaderMaterials<'w> {
    pub(super) vfx: Option<&'w mut Assets<viewer::animated_vfx::AnimatedVfxMaterial>>,
    pub(super) uv: Option<&'w mut Assets<viewer::animated_uv::AnimatedUvMaterial>>,
    pub(super) flipbook:
        Option<&'w mut Assets<viewer::animated_flipbook::AnimatedFlipbookMaterial>>,
}

#[derive(Clone)]
pub(super) enum BuiltSlotMaterial {
    Standard(Handle<StandardMaterial>),
    AnimVfx(Handle<viewer::animated_vfx::AnimatedVfxMaterial>),
    AnimUv(Handle<viewer::animated_uv::AnimatedUvMaterial>),
    AnimFlipbook(Handle<viewer::animated_flipbook::AnimatedFlipbookMaterial>),
    /// A solid world surface. Effects share it, so none of them changes it.
    World(Handle<StandardMaterial>),
}

impl BuiltSlotMaterial {
    fn standard_only(&self) -> Option<Handle<StandardMaterial>> {
        match self {
            Self::Standard(h) => Some(h.clone()),
            _ => None,
        }
    }

    fn anim_vfx_only(&self) -> Option<Handle<viewer::animated_vfx::AnimatedVfxMaterial>> {
        match self {
            Self::AnimVfx(h) => Some(h.clone()),
            _ => None,
        }
    }

    fn anim_uv_only(&self) -> Option<Handle<viewer::animated_uv::AnimatedUvMaterial>> {
        match self {
            Self::AnimUv(h) => Some(h.clone()),
            _ => None,
        }
    }

    fn anim_flipbook_only(
        &self,
    ) -> Option<Handle<viewer::animated_flipbook::AnimatedFlipbookMaterial>> {
        match self {
            Self::AnimFlipbook(h) => Some(h.clone()),
            _ => None,
        }
    }
}

pub(super) fn spawn_dummy_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    d: &ResolvedDummy,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let placed = super::place::spawn_placed(commands, inst, &d.name, &d.place, (), bodies, places);
    start_spin(inst, placed.entity, d.spin.as_ref());
    if !d.name.is_empty() {
        inst.events.push(FxEvent::Started(d.name.clone()));
    }
}

/// Turns a bare node by its own file's rate from now on. The flat strip of the
/// standard blaster bolt hangs from such a node, which spins it around the
/// bolt's length so fast that it looks round.
fn start_spin(inst: &mut FxInstance, node: Entity, rate: Option<&fmt_swtor::fxparam::VectorParam>) {
    let Some(rate) = rate else { return };
    let mut seed = node.to_bits() as u32;
    let rate = Vec3::from_array(rate.read_ranged(0.0, 0.0, 0.0, &mut seed, 0.0));
    if rate != Vec3::ZERO && rate.is_finite() {
        inst.spins.push((node, rate));
    }
}

fn build_anim_vfx_ext(
    vfx: &fmt_swtor::mat::AnimVfx,
    flat_colour: [f32; 4],
    hue_stops: Option<[[f32; 4]; 4]>,
    cache: &mut FxTextureCache,
    install: Option<&SharedInstall>,
    images: &mut Assets<Image>,
) -> viewer::animated_vfx::AnimatedVfxExt {
    let tex = |path: Option<&str>, cache: &mut FxTextureCache, images: &mut Assets<Image>| {
        let p = path?;
        let norm = fmt_swtor::fxspec::normalize_fx_path(p, "/resources")
            .unwrap_or_else(|| format!("/{p}"));
        cache.texture_addressed_linear(Some(norm.as_str()), true, true, install, images)
    };
    let rotation_map1 = tex(vfx.rotation_map1.as_deref(), cache, images);
    let layer2 = tex(vfx.animated_texture1.as_deref(), cache, images);
    let layer3 = tex(vfx.animated_texture2.as_deref(), cache, images);
    viewer::animated_vfx::AnimatedVfxExt {
        uniform: viewer::animated_vfx::AnimatedVfxUniform::from_anim_vfx(
            vfx,
            flat_colour,
            hue_stops,
            rotation_map1.is_some(),
        ),
        rotation_map1,
        layer2,
        layer3,
        room_ramp: cache.room_ramp.clone(),
    }
}

fn build_anim_uv_ext(
    layers: &fmt_swtor::mat::AnimLayers,
    hue_stops: Option<[[f32; 4]; 4]>,
    cache: &mut FxTextureCache,
    install: Option<&SharedInstall>,
    images: &mut Assets<Image>,
) -> viewer::animated_uv::AnimatedUvExt {
    let tex = |path: Option<&str>, cache: &mut FxTextureCache, images: &mut Assets<Image>| {
        let p = path?;
        let norm = fmt_swtor::fxspec::normalize_fx_path(p, "/resources")
            .unwrap_or_else(|| format!("/{p}"));
        cache.texture_addressed_linear(Some(norm.as_str()), true, true, install, images)
    };
    let layer1 = tex(Some(layers.layer1.as_str()), cache, images);
    let layer2 = tex(layers.layer2.as_deref(), cache, images);
    let fresnel = tex(layers.fresnel.as_deref(), cache, images);
    let v = Vec4::from_array;
    let f = |b: bool| if b { 1.0 } else { 0.0 };
    let hues = hue_stops
        .map(|[h0, h1, h2, _]| [h0, h1, h2])
        .or(layers.particle_hues);
    let [ph0, ph1, ph2] = hues.unwrap_or([
        [0.0, 0.0, 0.0, 0.0],
        [0.3, 0.3, 0.3, 0.3],
        [0.6, 0.6, 0.6, 0.6],
    ]);
    viewer::animated_uv::AnimatedUvExt {
        uniform: viewer::animated_uv::AnimatedUvUniform {
            tint0: v(layers.tints[0]),
            tint1: v(layers.tints[1]),
            tint2: v(layers.tints[2]),
            hue0: v(layers.hues[0]),
            hue1: v(layers.hues[1]),
            flat: Vec4::ONE,
            scroll01: Vec4::new(
                layers.scrolls[0][0],
                layers.scrolls[0][1],
                layers.scrolls[1][0],
                layers.scrolls[1][1],
            ),
            scroll2: Vec4::new(
                layers.scrolls[2][0],
                layers.scrolls[2][1],
                if fresnel.is_some() { 1.0 } else { 0.0 },
                0.0,
            ),
            bloom: Vec4::new(layers.bloom[0], layers.bloom[1], 0.0, 0.0),
            flags: Vec4::new(
                f(layers.is_alpha_blend),
                f(layers.is_hueable && hues.is_some()),
                f(layer2.is_some()),
                0.0,
            ),
            particle_hue0: v(ph0),
            particle_hue1: v(ph1),
            particle_hue2: v(ph2),
            ..Default::default()
        }
        .with_motion(layers),
        layer1,
        layer2,
        fresnel,
        room_ramp: cache.room_ramp.clone(),
    }
}

fn build_anim_flipbook_ext(
    fb: &fmt_swtor::mat::AnimFlipbook,
    hue_stops: Option<[[f32; 4]; 4]>,
    seed: f32,
) -> viewer::animated_flipbook::AnimatedFlipbookExt {
    viewer::animated_flipbook::AnimatedFlipbookExt {
        uniform: viewer::animated_flipbook::AnimatedFlipbookUniform::from_anim_flipbook(
            fb,
            fb.flat_color,
            hue_stops,
            seed,
        ),
    }
}

pub(super) fn register_anim_vfx(
    mat_id: AssetId<StandardMaterial>,
    slot: &swtor_combat_data::fx::ResolvedModelMaterial,
    flat_colour: [f32; 4],
    cache: &mut FxTextureCache,
    install: Option<&SharedInstall>,
    images: &mut Assets<Image>,
) {
    if let Some(vfx) = &slot.anim_vfx {
        let ext = build_anim_vfx_ext(vfx, flat_colour, slot.hue_stops, cache, install, images);
        viewer::animated_vfx::register(mat_id, viewer::animated_vfx::LayeredVfx { ext });
    } else if let Some(layers) = &slot.anim_layers {
        let ext = build_anim_uv_ext(layers, slot.hue_stops, cache, install, images);
        viewer::animated_uv::register(mat_id, viewer::animated_uv::Layered { ext });
    } else if let Some(fb) = &slot.anim_flipbook {
        let ext = build_anim_flipbook_ext(fb, slot.hue_stops, 0.0);
        viewer::animated_flipbook::register(
            mat_id,
            viewer::animated_flipbook::LayeredFlipbook { ext },
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_model_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    m: &ResolvedModel,
    // Whether the effect budget lets the model draw. Other nodes may hang
    // from the node or start at it, so the node is placed either way.
    drawn: bool,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    custom_shaders: &mut FxCustomShaderMaterials<'_>,
    distortion_materials: &mut Assets<crate::distortion::DistortionMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    // The model's scene node goes where the client puts it. Its meshes
    // hang from it, so a transformer that moves the node moves them too.
    let node = super::place::spawn_placed_scaled(
        commands,
        inst,
        &m.name,
        &m.place,
        m.use_body_type_scale,
        (),
        bodies,
        places,
    )
    .entity;
    let _parent_ent = Some(node);
    let tf = Transform::IDENTITY;
    if m.ignore_external_projectors {
        commands.entity(node).insert(IgnoreExternalProjectors);
    }
    if !m.name.is_empty() {
        inst.events.push(FxEvent::Started(m.name.clone()));
    }
    if !drawn {
        return;
    }

    // Invisible/dummy/test-axis/zero-scale models (e.g. `fx_dummy_cube.gr2`,
    // `andy_test_axis.gr2`, `fx_invis_sphere_double.gr2`, and `fx_transparent_d.dds`)
    // never draw a visible surface; `fx_invis_*` and `fx_transparent_d.dds` keep
    // hidden `Mesh3d` geometry so `ModelsInFxOnly` projectors can target them.
    let res_lower = m.resource.to_ascii_lowercase();
    let is_transparent_placeholder = m
        .diffuse_texture
        .as_deref()
        .is_some_and(|p| p.to_ascii_lowercase().ends_with("fx_transparent_d.dds"));
    let is_zero_scale =
        m.scale[0].abs() < 1e-4 && m.scale[1].abs() < 1e-4 && m.scale[2].abs() < 1e-4;
    let is_dummy_only = res_lower.ends_with("fx_dummy_cube.gr2")
        || res_lower.contains("test_axis")
        || is_zero_scale;
    if is_dummy_only {
        return;
    }
    let is_invisible_anchor = res_lower.contains("fx_invis_") || is_transparent_placeholder;
    let Some(mesh_list) = cache.model_meshes(&m.resource, install, meshes) else {
        return;
    };
    if is_invisible_anchor {
        for (_, mesh) in mesh_list {
            let child = commands
                .spawn((mesh_bundle_hidden(mesh), Transform::IDENTITY))
                .id();
            try_add_child(commands, node, child);
        }
        inst.fx_model_nodes.push(node);
        for (controller, mat) in &inst.fx_model_projectors {
            super::projectors_lights::queue_fx_model_overlays(
                commands,
                *controller,
                mat.clone(),
                vec![node],
            );
        }
        return;
    }
    let mut c0 = m
        .color
        .as_ref()
        .map(|c| c.sample(0.0))
        .unwrap_or([1.0, 1.0, 1.0, 1.0]);
    let initial_alpha = (c0[3] * m.tint[3]).clamp(0.0, 1.0);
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
                        initial_alpha,
                    ),
                    base_color_texture: primary_tex,
                    specular_transmission: 0.9,
                    ior: 1.08,
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    cull_mode: None,
                    ..default()
                },
                extension: viewer::bindless::Bindless(crate::distortion::DistortionExt {
                    pan: Vec2::new(m.uv_scroll[0], m.uv_scroll[1]),
                    rot_speed: 0.4,
                    uv_scale: 1.0,
                    strength: 1.0,
                    // Opacity is carried in `base_color.a`; keep multiplier at 1.0 without an arbitrary floor.
                    alpha_max: 1.0,
                    fresnel_hue0: Vec4::new(
                        c0[0] * m.tint[0],
                        c0[1] * m.tint[1],
                        c0[2] * m.tint[2],
                        1.0,
                    ),
                    has_second_map: u32::from(second_tex.is_some()),
                    second_map: second_tex,
                }),
            }),
        )
    } else {
        None
    };

    // Models share their world materials, so one whose colour changes as it
    // plays keeps a material of its own.
    let changes_colour = m.color.as_ref().is_some_and(|c| {
        c.keys
            .windows(2)
            .any(|k| k[0].value[..3] != k[1].value[..3])
    });

    let mut build_mat = |diffuse: Option<&str>,
                         mask: Option<&str>,
                         tint: [f32; 4],
                         blend: ModelBlend,
                         slot: Option<&swtor_combat_data::fx::ResolvedModelMaterial>|
     -> Option<(BuiltSlotMaterial, bool, bool)> {
        if let Some(slot) = slot
            && slot.world_surface
            && !changes_colour
            && let Some(handle) = cache.world_surface(
                &slot.material_name,
                [c0[0] * tint[0], c0[1] * tint[1], c0[2] * tint[2]],
                install,
                materials,
                images,
            )
        {
            return Some((BuiltSlotMaterial::World(handle), true, false));
        }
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
        let mut std_mat = StandardMaterial {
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
        };
        viewer::materials::sync_double_sided_cull_mode(&mut std_mat);
        if let Some(slot) = slot {
            if let Some(vfx) = &slot.anim_vfx {
                if let Some(vfx_assets) = custom_shaders.vfx.as_deref_mut() {
                    let ext =
                        build_anim_vfx_ext(vfx, [1.0; 4], slot.hue_stops, cache, install, images);
                    let handle = vfx_assets.add(viewer::animated_vfx::AnimatedVfxMaterial {
                        base: std_mat,
                        extension: viewer::bindless::Bindless(ext),
                    });
                    return Some((BuiltSlotMaterial::AnimVfx(handle), is_opaque, additive));
                }
            } else if let Some(layers) = &slot.anim_layers {
                if let Some(uv_assets) = custom_shaders.uv.as_deref_mut() {
                    let ext = build_anim_uv_ext(layers, slot.hue_stops, cache, install, images);
                    let handle = uv_assets.add(viewer::animated_uv::AnimatedUvMaterial {
                        base: std_mat,
                        extension: viewer::bindless::Bindless(ext),
                    });
                    return Some((BuiltSlotMaterial::AnimUv(handle), is_opaque, additive));
                }
            } else if let Some(fb) = &slot.anim_flipbook
                && let Some(fb_assets) = custom_shaders.flipbook.as_deref_mut()
            {
                let seed = (CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 1000)
                    as f32
                    * 0.001;
                let ext = build_anim_flipbook_ext(fb, slot.hue_stops, seed);
                let handle = fb_assets.add(viewer::animated_flipbook::AnimatedFlipbookMaterial {
                    base: std_mat,
                    extension: viewer::bindless::Bindless(ext),
                });
                return Some((BuiltSlotMaterial::AnimFlipbook(handle), is_opaque, additive));
            }
        }
        let handle = materials.add(std_mat);
        if let Some(slot) = slot {
            register_anim_vfx(handle.id(), slot, [1.0; 4], cache, install, images);
        }
        Some((BuiltSlotMaterial::Standard(handle), is_opaque, additive))
    };

    #[allow(clippy::type_complexity)]
    let slot_mats: Vec<(
        String,
        Option<(BuiltSlotMaterial, [f32; 4], [f32; 2], bool, bool)>,
    )> = m
        .materials
        .iter()
        .map(|slot| {
            if slot.hidden {
                return (slot.material_name.to_ascii_lowercase(), None);
            }
            let built = build_mat(
                slot.diffuse_texture.as_deref(),
                slot.mask_texture.as_deref(),
                slot.tint,
                slot.blend,
                Some(slot),
            )
            .map(|(h, op, add)| (h, slot.tint, slot.uv_scroll, op, add));
            (slot.material_name.to_ascii_lowercase(), built)
        })
        .collect();

    let Some((primary_mat, primary_opaque, primary_additive)) = build_mat(
        m.diffuse_texture.as_deref(),
        m.mask_texture.as_deref(),
        m.tint,
        m.blend,
        // A main material that is a world surface is drawn as one. Any other
        // takes the effect shader of the first material.
        super::materials::main_material(m)
            .filter(|slot| slot.world_surface)
            .or_else(|| m.materials.first().filter(|slot| !slot.world_surface)),
    )
    .or_else(|| {
        slot_mats
            .iter()
            .find_map(|(_, s)| s.as_ref().map(|(h, _, _, op, add)| (h.clone(), *op, *add)))
    }) else {
        return;
    };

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
    let model_fade_in = (m.fade_in > 0.005 && !has_explicit_alpha_curve).then(|| {
        let interp = to_interp(m.fade_in_curve);
        Curve {
            keys: vec![
                fmt_swtor::fxspec::Keyframe {
                    t: 0.0,
                    value: 0.0,
                    interp,
                },
                fmt_swtor::fxspec::Keyframe {
                    t: 1.0,
                    value: 1.0,
                    interp: fmt_swtor::fxspec::Interp::Linear,
                },
            ],
            loop_mode: fmt_swtor::fxspec::CurveLoopMode::Once,
            cycle_duration: Some(m.fade_in),
        }
    });
    let model_fade_out = (m.fade_out > 0.005).then(|| {
        let interp = to_interp(m.fade_out_curve);
        Curve {
            keys: vec![
                fmt_swtor::fxspec::Keyframe {
                    t: 0.0,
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
            cycle_duration: Some(m.fade_out),
        }
    });

    let root = commands
        .spawn((
            tf,
            Visibility::Inherited,
            FxNode,
            FxTimedMesh {
                age: 0.0,
                delay: 0.0,
                duration: m.duration,
                base_pos: tf.translation,
                // The node carries the model's scale.
                base_scale: Vec3::ONE,
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: None,
                base_rot: tf.rotation,
                fade_in: model_fade_in.clone(),
                fade_out: model_fade_out.clone(),
                fade_out_secs: m.fade_out,
                fade_out_on_fx_stop: m.fade_out_on_fx_stop,
                how_to_stop: m.how_to_stop.clone(),
                stopping: false,
                stop_age: 0.0,
                color: m.color.clone(),
                tint: m.tint,
                u_scroll: m.uv_scroll[0],
                v_scroll: m.uv_scroll[1],
                u_tile: 1.0,
                v_tile: 1.0,
                is_opaque: primary_opaque,
                additive: primary_additive,
                material: primary_mat.standard_only(),
                anim_vfx_material: primary_mat.anim_vfx_only(),
                anim_uv_material: primary_mat.anim_uv_only(),
                anim_flipbook_material: primary_mat.anim_flipbook_only(),
                decal_material: None,
            },
        ))
        .id();
    try_add_child(commands, node, root);
    if m.ignore_external_projectors {
        commands.entity(root).insert(IgnoreExternalProjectors);
    }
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
        if m.materials
            .iter()
            .any(|slot| slot.hidden && slot.material_name.eq_ignore_ascii_case(&mat_key))
        {
            // The game never draws this surface, but a projector can still
            // aim at it.
            let child = commands
                .spawn((mesh_bundle_hidden(mesh.clone()), Transform::IDENTITY))
                .id();
            try_add_child(commands, root, child);
            continue;
        }
        let chosen = slot_mats
            .iter()
            .find(|(k, _)| *k == mat_key)
            .and_then(|(_, s)| s.as_ref());
        let child_mat = chosen
            .map(|(h, _, _, _, _)| h.clone())
            .unwrap_or_else(|| primary_mat.clone());
        let mut child_cmd = match &child_mat {
            BuiltSlotMaterial::Standard(h) | BuiltSlotMaterial::World(h) => commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(h.clone()),
                Transform::IDENTITY,
            )),
            BuiltSlotMaterial::AnimVfx(h) => commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(h.clone()),
                Transform::IDENTITY,
            )),
            BuiltSlotMaterial::AnimUv(h) => commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(h.clone()),
                Transform::IDENTITY,
            )),
            BuiltSlotMaterial::AnimFlipbook(h) => commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(h.clone()),
                Transform::IDENTITY,
            )),
        };
        if matches!(
            child_mat,
            BuiltSlotMaterial::AnimVfx(_) | BuiltSlotMaterial::AnimUv(_)
        ) {
            let clock = viewer::animated_uv::instance_clock_offset(child_cmd.id());
            child_cmd.insert(clock);
        }
        let solid = chosen.map_or(primary_opaque, |(_, _, _, solid, _)| *solid);
        if !(m.cast_shadows && solid) {
            child_cmd.insert(NotShadowCaster);
        }
        if let Some((_, tint, uv_scroll, is_opaque, additive)) = chosen
            && animated_extra_slots.insert(mat_key)
        {
            child_cmd.insert(FxTimedMesh {
                age: 0.0,
                delay: 0.0,
                duration: m.duration,
                base_pos: Vec3::ZERO,
                base_scale: Vec3::ONE,
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: None,
                base_rot: Quat::IDENTITY,
                fade_in: model_fade_in.clone(),
                fade_out: model_fade_out.clone(),
                fade_out_secs: m.fade_out,
                fade_out_on_fx_stop: m.fade_out_on_fx_stop,
                how_to_stop: m.how_to_stop.clone(),
                stopping: false,
                stop_age: 0.0,
                color: m.color.clone(),
                tint: *tint,
                u_scroll: uv_scroll[0],
                v_scroll: uv_scroll[1],
                u_tile: 1.0,
                v_tile: 1.0,
                is_opaque: *is_opaque,
                additive: *additive,
                material: child_mat.standard_only(),
                anim_vfx_material: child_mat.anim_vfx_only(),
                anim_uv_material: child_mat.anim_uv_only(),
                anim_flipbook_material: child_mat.anim_flipbook_only(),
                decal_material: None,
            });
        }
        let child = child_cmd.id();
        try_add_child(commands, root, child);
    }
    inst.owned.push(root);
    inst.fx_model_nodes.push(node);
    for (controller, mat) in &inst.fx_model_projectors {
        super::projectors_lights::queue_fx_model_overlays(
            commands,
            *controller,
            mat.clone(),
            vec![node],
        );
    }
    if !m.name.is_empty()
        && let Some(std_h) = primary_mat.standard_only()
    {
        inst.node_materials
            .insert(m.name.to_ascii_lowercase(), std_h);
    }
}

fn mesh_bundle_hidden(mesh: Handle<Mesh>) -> impl Bundle {
    (Mesh3d(mesh), Visibility::Hidden, NotShadowCaster)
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
    // The entity `inst` is on.
    inst_entity: Entity,
    e: &ResolvedEmitter,
    // Whether the effect budget lets the emitter make particles. Other nodes
    // may hang from the node or start at it, so the node is placed either way.
    drawn: bool,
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
    let placed = super::place::spawn_placed_scaled(
        commands,
        inst,
        &e.name,
        &e.place,
        e.use_body_type_scale,
        (),
        bodies,
        places,
    );
    if !e.name.is_empty() {
        inst.events.push(FxEvent::Started(e.name.clone()));
    }
    let Some(tree) = &e.tree else {
        return;
    };
    if super::particle_sim::simulated_kind(tree).is_none() {
        start_spin(inst, placed.entity, tree.spec.delta_rotation_3d.as_ref());
        return;
    }
    if !drawn {
        return;
    }
    // The crystal colour of the caster's weapon picks a texture when the
    // particle file lists one per weapon colour.
    let weapon_color = bodies
        .iter()
        .find(|(_, b, _, _)| b.0 == inst.owner_caster)
        .and_then(|(_, _, skinned, _)| skinned.and_then(|s| s.weapon_color.as_deref()));
    let chase_target = if tree.spec.use_chase_target {
        super::place::end(inst, true, bodies).and_then(|end| match end {
            super::place::End::Object(ent) => Some(ent),
            super::place::End::Point(_) => None,
        })
    } else {
        None
    };
    super::particle_sim::spawn_particle_system(
        commands,
        inst,
        inst_entity,
        e,
        tree,
        placed.entity,
        &placed.world,
        chase_target,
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
