use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_combat_data::fx::{ResolvedLight, ResolvedProjector};
use viewer::state::{SharedInstall, Walk};

use super::materials::projector_uv_moves;
use super::projector_follow::{BoxSetup, FxProjectorBox};
use super::projector_mesh::{Motion, Reach, Surfaces, cut_mesh};
use super::*;
use viewer_bodies::SkinnedBody;
use viewer_bodies::custom_saber::DrawnApart;

/// The feather's shape in the decal shader: 2 is a box and 3 is a cylinder.
/// Adding [`PLACED_BY_BOX`] places the picture from the surface's position in
/// the box instead of the mesh's own texture coordinates.
fn box_falloff(p: &ResolvedProjector, on_surfaces: bool) -> u32 {
    let shape = if p.projection_shape.eq_ignore_ascii_case("CYLINDER") {
        3
    } else {
        2
    };
    if on_surfaces {
        shape | PLACED_BY_BOX
    } else {
        shape
    }
}

const PLACED_BY_BOX: u32 = 4;

/// The feather and picture placement of a projector that paints only its own
/// effect's models. A planar projector throws its picture along its own axis,
/// so the picture comes from the surface's place in the projector's box. The
/// clouds of a sky are painted onto a clear dome this way. The other shapes
/// keep the model's texture coordinates. On a weapon, their box only picks the
/// part that is painted, as the picture is often a sheet for several parts.
fn fx_model_falloff(projection_shape: &str) -> u32 {
    let is = |shape: &str| projection_shape.eq_ignore_ascii_case(shape);
    if is("CYLINDER") {
        3
    } else if is("PLANAR") || is("DUAL_PLANAR") {
        2 | PLACED_BY_BOX
    } else {
        2
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_projector_node(
    commands: &mut Commands,
    inst: &mut FxInstance,
    p: &ResolvedProjector,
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
            Painted::Effect,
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
    let on_meshes = p.projection_shape.eq_ignore_ascii_case("UVSPACE") || character_only;
    // Only a weapon's effect has an entity of its own as its target. Its
    // projectors paint the weapon, whichever point or node they hang from. One
    // on the character that holds the weapon paints the character.
    if on_meshes
        && let Some(weapon) = inst.target_entity
        && p.place.attach != swtor_combat_data::fx::NodeRef::Caster
    {
        spawn_fx_model_projector(
            commands,
            inst,
            p,
            Painted::Weapon(weapon),
            install,
            cache,
            decal_materials,
            images,
            bodies,
            places,
        );
        return;
    }
    // The light of a hologram or of a Force ghost paints only the character the
    // effect belongs to. It can hang from a helper node, so the character comes
    // from the effect.
    if p.project_on_caster
        && !on_meshes
        && !p.project_on_objects
        && !p.project_on_heightmaps
        && !p.project_on_characters
        && inst.target_entity.is_none()
    {
        if let Some(super::place::End::Object(body)) = super::place::end(inst, false, bodies) {
            spawn_fx_model_projector(
                commands,
                inst,
                p,
                Painted::Caster(body),
                install,
                cache,
                decal_materials,
                images,
                bodies,
                places,
            );
        }
        return;
    }
    if on_meshes {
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
            let base_color = Color::srgba(
                c0[0].max(0.0),
                c0[1].max(0.0),
                c0[2].max(0.0),
                (c0[3] * fade0).clamp(0.0, 1.0),
            );
            let p_scrolling = projector_uv_moves([p.u_scroll, p.v_scroll], [p.u_tile, p.v_tile]);
            let (proj_use_hue, [proj_hue0, proj_hue1, proj_hue2, proj_hue3]) = projector_hue_stops(
                p.hue_stops.as_ref(),
                p.hue_ramp.as_ref(),
                p.use_hueing
                    || (p.use_hue && p.hue_stops.is_some())
                    || (p.use_external_hue && p.hue_stops.is_some()),
            );
            if let Some(tex) =
                cache.texture_projector(p.texture.as_deref(), p_scrolling, install, images)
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
    let p_scrolling = projector_uv_moves([p.u_scroll, p.v_scroll], [p.u_tile, p.v_tile]);
    let Some(tex) = cache.texture_projector(p.texture.as_deref(), p_scrolling, install, images)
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
    // The picture is thrown along the node's own Z axis. An effect that paints
    // the floor turns its node by -90 degrees around X, which points Z up.
    let (base_pos, base_rot) = (pos, body_rot);
    let base_scale = Vec3::from_array(p.scale).abs().max(Vec3::splat(0.01));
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
    // The box's half extents.
    let proj_volume_scale = base_scale * 0.5;
    let base_box = Transform::from_translation(base_pos)
        .with_rotation(base_rot)
        .with_scale(proj_volume_scale * parent_node_scale);
    let motion = Motion {
        position: p.animated_position.as_ref(),
        scale: p.animated_scale.as_ref(),
        rotation: p.animated_rotation.as_ref(),
        full_rotation_deg: p.animated_full_rotation_deg.as_ref(),
    };
    // A layer takes the projector's own motion where it names none.
    let motion1 = p.layer1.as_ref().map(|l| Motion {
        position: l.animated_position.as_ref().or(motion.position),
        scale: l.animated_scale.as_ref().or(motion.scale),
        rotation: l.animated_rotation.as_ref().or(motion.rotation),
        full_rotation_deg: l
            .animated_full_rotation_deg
            .as_ref()
            .or(motion.full_rotation_deg),
    });
    // A cylinder paints the surfaces around its axis.
    let every_side = p.projection_shape.eq_ignore_ascii_case("CYLINDER");
    let surfaces = Surfaces {
        terrain: p.project_on_heightmaps,
        objects: p.project_on_objects,
        both_sides: p.project_two_sided,
    };
    let mut covered = None;
    let shown_mesh = if is_attached_volume {
        volume.clone()
    } else {
        let mut reach = Reach::new(base_box, motion);
        if let Some(motion1) = motion1 {
            reach = reach.with(Reach::new(base_box, motion1));
        }
        if every_side {
            reach = reach.from_every_side();
        }
        covered = Some(reach);
        match cut_mesh(base_pos, reach, surfaces, walk) {
            Some(cut) => meshes.add(cut),
            // An attached projector can be carried to a surface later, such as
            // one on a character who starts it in the middle of a jump.
            None if placed.attached && (surfaces.terrain || surfaces.objects) => Handle::default(),
            // With no surface in reach the projector has nothing to paint.
            None => return,
        }
    };
    // The box of a picture on the area's surfaces goes where the projector's
    // node goes, and the surfaces under it are cut again when it leaves them.
    // A node that nothing moves keeps its box and its surfaces.
    let nothing_yet = shown_mesh == Handle::default();
    let node_box =
        |motion: Motion, material: &Handle<ProjectorDecalMaterial>, layers: RenderLayers| {
            covered.map(|covered| {
                let shown_on = if nothing_yet {
                    RenderLayers::none()
                } else {
                    layers.clone()
                };
                let node_box = FxProjectorBox::new(BoxSetup {
                    node: placed.entity,
                    node_at: placed.world,
                    half: base_box.scale,
                    motion,
                    duration: p.duration,
                    surfaces,
                    every_side,
                    covered,
                    layers,
                    material: material.clone(),
                });
                (node_box, shown_on)
            })
        };
    let world_to_proj = if is_attached_volume {
        base_box
    } else {
        motion.at(base_box, 0.0, p.duration)
    }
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
            cull_mode: if !is_attached_volume {
                // The area's triangles do not all have the same corner order.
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
            box_falloff: box_falloff(p, !is_attached_volume),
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
    let attached_parent = is_attached_volume.then_some(placed.entity);
    // The area's surfaces stand in the world at their own size. An attached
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
        Vec3::ONE
    };
    let tm_base_pos = if attached_parent.is_some() {
        Vec3::ZERO
    } else {
        base_pos
    };
    let spawn_tf = Transform::from_translation(tm_base_pos).with_scale(mesh_scale);
    // The surfaces stay where they are, and `FxProjectorBox` moves the box.
    let on_mesh = if is_attached_volume {
        motion
    } else {
        Motion::default()
    };
    let mut surface_layers = vec![0usize];
    if p.project_on_water {
        surface_layers.push(3);
    }
    if p.project_on_speed_tree {
        surface_layers.push(4);
    }
    let surface_layers = RenderLayers::from_layers(&surface_layers);
    let ent = commands
        .spawn((
            Mesh3d(shown_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            spawn_tf,
            Visibility::Visible,
            NotShadowCaster,
            FxNode,
            surface_layers.clone(),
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
                animated_position: on_mesh.position.cloned(),
                animated_scale: on_mesh.scale.cloned(),
                animated_rotation: on_mesh.rotation.cloned(),
                animated_full_rotation_deg: on_mesh.full_rotation_deg.cloned(),
                base_rot: Quat::IDENTITY,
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
                // The blend state adds by the alpha, so the fade stays in it.
                additive: false,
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
    }
    inst.owned.push(ent);
    if let Some(node_box) = node_box(motion, &mat, surface_layers) {
        commands.entity(ent).insert(node_box);
    }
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
            if projector_uv_moves(
                [l1_res.u_scroll, l1_res.v_scroll],
                [l1_res.u_tile, l1_res.v_tile],
            ) {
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
                box_falloff: box_falloff(p, !is_attached_volume),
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
        // The second layer is drawn on the same surfaces, or on the same box
        // under the projector node, and has a motion of its own.
        let motion1 = motion1.unwrap_or(motion);
        let on_mesh1 = if is_attached_volume {
            motion1
        } else {
            Motion::default()
        };
        if !is_attached_volume
            && motion1.moves()
            && let Some(mut m) = decal_materials.get_mut(&mat1)
        {
            m.extension.world_to_proj = motion1.at(base_box, 0.0, p.duration).to_matrix().inverse();
        }
        let ent1 = commands
            .spawn((
                Mesh3d(shown_mesh),
                MeshMaterial3d(mat1.clone()),
                spawn_tf,
                Visibility::Inherited,
                NotShadowCaster,
                FxNode,
                FxTimedMesh {
                    age: 0.0,
                    delay: 0.0,
                    duration: p.duration,
                    base_pos: tm_base_pos,
                    base_scale: mesh_scale,
                    animated_position: on_mesh1.position.cloned(),
                    animated_scale: on_mesh1.scale.cloned(),
                    animated_rotation: on_mesh1.rotation.cloned(),
                    animated_full_rotation_deg: on_mesh1.full_rotation_deg.cloned(),
                    base_rot: Quat::IDENTITY,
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
                    // The blend state adds by the alpha, so the fade stays in it.
                    additive: false,
                    material: None,
                    anim_vfx_material: None,
                    anim_uv_material: None,
                    anim_flipbook_material: None,
                    decal_material: Some(mat1.clone()),
                },
            ))
            .id();
        if let Some(node_box) = node_box(motion1, &mat1, RenderLayers::layer(0)) {
            commands.entity(ent1).insert(node_box);
        }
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
    let scrolling = projector_uv_moves([l1.u_scroll, l1.v_scroll], [l1.u_tile, l1.v_tile]);
    let tex = cache.texture_projector(l1.texture.as_deref(), scrolling, install, images)?;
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
                    FxDecalOverlay(controller),
                ))
                .id();
            if let Some(layers) = overlay_layers(world, e) {
                world.entity_mut(overlay).insert(layers);
            }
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

/// The render layers of a picture that is painted on `painted`. A weapon in a
/// preview is only on the preview's layer, and its glow must be too. A mesh
/// without layers of its own gives none, and the preview then marks the picture
/// as it marks the mesh.
fn overlay_layers(world: &World, painted: Entity) -> Option<RenderLayers> {
    let layers = world.get::<RenderLayers>(painted)?;
    Some(if layers.intersects(&RenderLayers::layer(0)) {
        RenderLayers::from_layers(&[0, 2])
    } else {
        layers.clone()
    })
}

/// The meshes of the weapon that `anchor` is a point of. A character can hold
/// a weapon in each hand and carry a gun as well, so only the pieces of the
/// same kind that hang from the same joint belong to it. A saber on the
/// workbench has no body, and the pieces of its hilt are marked instead.
fn weapon_meshes(world: &World, anchor: Entity) -> Vec<Entity> {
    let parent = |e: Entity| world.get::<ChildOf>(e).map(ChildOf::parent);
    let Some(joint) = parent(anchor) else {
        return Vec::new();
    };
    if world.get::<DrawnApart>(anchor).is_some() {
        let on_holder = world.get::<Children>(joint).into_iter().flatten().copied();
        return on_holder
            .filter(|e| {
                world.get::<Mesh3d>(*e).is_some()
                    && world.get::<DrawnApart>(*e).is_some()
                    && world.get::<FxNode>(*e).is_none()
            })
            .collect();
    }
    let Some(body) = std::iter::successors(Some(joint), |e| parent(*e))
        .find_map(|e| world.get::<SkinnedBody>(e))
    else {
        return Vec::new();
    };
    [&body.melee_pieces, &body.ranged_pieces]
        .into_iter()
        .find(|pieces| pieces.contains(&anchor))
        .into_iter()
        .flatten()
        .copied()
        .filter(|e| world.get::<Mesh3d>(*e).is_some() && parent(*e) == Some(joint))
        .collect()
}

/// Lays a projector's picture on the meshes of the weapon that `anchor` is a
/// point of. The pictures hang from the pieces themselves, so they go to the
/// holster and are hidden with them. A projector that is on no part of the
/// weapon paints nothing.
fn queue_weapon_overlays(
    commands: &mut Commands,
    controller: Entity,
    mat: Handle<ProjectorDecalMaterial>,
    anchor: Entity,
) {
    commands.queue(move |world: &mut World| {
        if world.get_entity(controller).is_err() {
            return;
        }
        let parent = |e: Entity| world.get::<ChildOf>(e).map(ChildOf::parent);
        let joint = parent(anchor);
        if joint.is_none()
            || !std::iter::successors(Some(controller), |e| parent(*e)).any(|e| parent(e) == joint)
        {
            return;
        }
        let mut spawned = Vec::new();
        for piece in weapon_meshes(world, anchor) {
            let Some(mesh) = world.get::<Mesh3d>(piece).cloned() else {
                continue;
            };
            let layers = overlay_layers(world, piece);
            let mut overlay = world.spawn((
                mesh,
                MeshMaterial3d(mat.clone()),
                Transform::IDENTITY,
                Visibility::Inherited,
                NotShadowCaster,
                FxNode,
                FxDecalOverlay(controller),
                ChildOf(piece),
            ));
            if let Some(layers) = layers {
                overlay.insert(layers);
            }
            spawned.push(overlay.id());
        }
        if let Some(mut shell) = world.get_mut::<FxDecalShell>(controller) {
            shell.overlays.extend(spawned);
        }
    });
}

/// Lays a projector's picture on every piece of a character's body. The
/// pictures hang from the pieces, so the ones of a level of detail that is not
/// drawn are hidden with it.
fn queue_caster_overlays(
    commands: &mut Commands,
    controller: Entity,
    mat: Handle<ProjectorDecalMaterial>,
    body: Entity,
) {
    commands.queue(move |world: &mut World| {
        let refuses = |world: &World, e| world.get::<IgnoreExternalProjectors>(e).is_some();
        if world.get_entity(controller).is_err() || refuses(world, body) {
            return;
        }
        let pieces = world
            .get::<SkinnedBody>(body)
            .map(|body| body.pieces.clone())
            .unwrap_or_default();
        let mut spawned = Vec::new();
        for piece in pieces {
            if refuses(world, piece) {
                continue;
            }
            let Some(mesh) = world.get::<Mesh3d>(piece).cloned() else {
                continue;
            };
            let skin = world
                .get::<bevy::mesh::skinning::SkinnedMesh>(piece)
                .cloned();
            let layers = overlay_layers(world, piece);
            let mut overlay = world.spawn((
                mesh,
                MeshMaterial3d(mat.clone()),
                Transform::IDENTITY,
                Visibility::Inherited,
                NotShadowCaster,
                FxNode,
                FxDecalOverlay(controller),
                layers.unwrap_or_else(|| RenderLayers::from_layers(&[0, 2])),
                ChildOf(piece),
            ));
            if let Some(skin) = skin {
                overlay.insert(skin);
            }
            spawned.push(overlay.id());
        }
        if let Some(mut shell) = world.get_mut::<FxDecalShell>(controller) {
            shell.overlays.extend(spawned);
        }
    });
}

/// What a projector with a box of its own paints.
#[derive(Clone, Copy)]
enum Painted {
    /// The models of its effect.
    Effect,
    /// The weapon that this entity is a point of.
    Weapon(Entity),
    /// The body of the character the effect belongs to.
    Caster(Entity),
}

/// Paints a projector onto the models of its own effect, clipped by the
/// projector's box. A `_fxProjectOnModelsInFxOnly` projector paints nothing
/// else. One on a weapon paints that weapon too, and the effect's models only
/// when it paints objects. One for the caster paints the caster's body alone.
#[allow(clippy::too_many_arguments)]
fn spawn_fx_model_projector(
    commands: &mut Commands,
    inst: &mut FxInstance,
    p: &ResolvedProjector,
    painted: Painted,
    install: Option<&SharedInstall>,
    cache: &mut FxTextureCache,
    decal_materials: &mut Assets<ProjectorDecalMaterial>,
    images: &mut Assets<Image>,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) {
    let placed = super::place::spawn_placed(commands, inst, &p.name, &p.place, (), bodies, places);
    let controller = placed.entity;
    let scrolling = projector_uv_moves([p.u_scroll, p.v_scroll], [p.u_tile, p.v_tile]);
    let Some(tex) = cache.texture_projector(p.texture.as_deref(), scrolling, install, images)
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
    let base_color = Color::srgba(
        c0[0].max(0.0),
        c0[1].max(0.0),
        c0[2].max(0.0),
        (c0[3] * fade0).clamp(0.0, 1.0),
    );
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
    // The surface's angle does not weaken a picture that a weapon's own
    // texture coordinates place.
    let any_angle =
        matches!(painted, Painted::Weapon(_)) && p.projection_shape.eq_ignore_ascii_case("UVSPACE");
    let angle = |curve: Option<&Curve<f32>>| match curve {
        Some(curve) if !any_angle => curve.clone(),
        _ => Curve::constant(180.0),
    };
    let angles0 = [&p.falloff_angle_start, &p.falloff_angle_stop].map(|c| angle(Some(c)));
    let angles1 = [
        angle(p.layer1.as_ref().map(|l| &l.falloff_angle_start)),
        angle(p.layer1.as_ref().map(|l| &l.falloff_angle_stop)),
    ];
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
            box_falloff: fx_model_falloff(&p.projection_shape),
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
                angles0[0].sample_at(0.0, p.duration),
                angles0[1].sample_at(0.0, p.duration),
            ),
            angle1: super::materials::angle_vec(
                angles1[0].sample_at(0.0, p.duration),
                angles1[1].sample_at(0.0, p.duration),
            ),
            layer1_texture: l1_opt.as_ref().map(|l| l.tex.clone()),
        }),
    });
    let [angle_start0, angle_stop0] = angles0;
    let [angle_start1, angle_stop1] = angles1;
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
            angle_start0,
            angle_stop0,
            edge1: p.layer1.as_ref().and_then(|l| l.fresnel_edge.clone()),
            facing1: p.layer1.as_ref().and_then(|l| l.fresnel_facing.clone()),
            intensity1: p.layer1.as_ref().map(|l| l.color_intensity.clone()),
            angle_start1,
            angle_stop1,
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
            // The blend state adds by the alpha, so the fade stays in it.
            additive: false,
            material: None,
            anim_vfx_material: None,
            anim_uv_material: None,
            anim_flipbook_material: None,
            decal_material: None,
        },
    ));
    // An effect that was made for another hilt has nothing to paint on this one.
    let own_hilt = inst.weapon_points.as_ref().is_none_or(|w| !w.other_hilt);
    let on_models = match painted {
        Painted::Effect => true,
        Painted::Weapon(weapon) => {
            if own_hilt {
                queue_weapon_overlays(commands, controller, mat.clone(), weapon);
            }
            p.project_on_objects
        }
        Painted::Caster(body) => {
            queue_caster_overlays(commands, controller, mat.clone(), body);
            false
        }
    };
    if on_models {
        inst.fx_model_projectors.push((controller, mat.clone()));
        queue_fx_model_overlays(commands, controller, mat, inst.fx_model_nodes.clone());
    }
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
    } else if inst.overrides.takes_caster_scale {
        // An effect that stands in a room gives way to those of a fight.
        2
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
        shadow_depth_bias: 0.0,
        range_factor: 1.0,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planar_projector_lays_its_picture_across_the_models_of_its_effect() {
        for shape in ["PLANAR", "DUAL_PLANAR", "dual_planar"] {
            assert_eq!(fx_model_falloff(shape), 2 | PLACED_BY_BOX, "{shape}");
        }
        assert_eq!(fx_model_falloff("CYLINDER"), 3);
        for shape in ["CUBE", "STATICCUBE", "STATICCUBE_PLANAR", "UVSPACE"] {
            assert_eq!(fx_model_falloff(shape), 2, "{shape}");
        }
    }

    /// The layer of a preview's own camera.
    const PREVIEW: usize = 5;

    /// A character with a sword in each hand and a gun, and an effect on the
    /// right sword with one projector.
    struct Armed {
        world: World,
        schedule: Schedule,
        effect: Entity,
        torso: Entity,
        right: Entity,
    }

    impl Armed {
        fn new(change: impl FnOnce(&mut ResolvedProjector), other_hilt: bool) -> Armed {
            use play::{AbilityId, EntityId};
            use swtor_combat_data::fx::{FxTrigger, NodeRef, Placement, ResolvedFx};
            use viewer_bodies::fx::{PendingFxSpawn, WeaponPoints};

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
            let picture = world.resource_mut::<Assets<Image>>().add(Image::default());
            world.resource_mut::<FxTextureCache>().by_key.insert(
                ("/resources/art/fx/test_ground.dds".to_string(), 0),
                Some(picture),
            );

            let who = EntityId(30);
            let root = world.spawn((FxId(who), Transform::IDENTITY)).id();
            let [right_hand, left_hand] = [1.0, -1.0].map(|x| {
                let at = Transform::from_xyz(x, 0.0, 0.0);
                world.spawn((at, ChildOf(root))).id()
            });
            let mut piece = |parent: Entity| {
                let mesh = world
                    .resource_mut::<Assets<Mesh>>()
                    .add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
                let layers = RenderLayers::layer(PREVIEW);
                world
                    .spawn((Mesh3d(mesh), Transform::IDENTITY, layers, ChildOf(parent)))
                    .id()
            };
            let torso = piece(root);
            let right = piece(right_hand);
            let left = piece(left_hand);
            let gun = piece(right_hand);
            let [anchor, other] = [right_hand, left_hand]
                .map(|hand| world.spawn((Transform::IDENTITY, ChildOf(hand))).id());
            let set = super::super::place::tests::test_animation_set(&["Root", "Right", "Left"]);
            let mut body = super::super::place::tests::test_skinned_body(
                set,
                vec![root, right_hand, left_hand],
                None,
            );
            body.pieces = vec![torso];
            body.melee_pieces = vec![right, anchor, left, other];
            body.ranged_pieces = vec![gun];
            world.entity_mut(root).insert(body);

            let mut painter = super::super::projector_follow::tests::projector(Placement {
                attach: NodeRef::Target,
                attach_bones: vec!["fx_saber".into()],
                ..default()
            });
            painter.projection_shape = "UVSPACE".into();
            painter.falloff_angle_start = Curve::constant(20.0);
            painter.falloff_angle_stop = Curve::constant(60.0);
            painter.when_to_stop = FxTrigger::OnFxStop;
            painter.stop_fx_name = "grp".into();
            change(&mut painter);
            let effect = world
                .spawn((
                    PendingFxSpawn {
                        spec: std::sync::Arc::new(ResolvedFx {
                            name: "test_glow".into(),
                            master_name: "grp".into(),
                            master_critical: true,
                            projectors: vec![painter],
                            ..default()
                        }),
                        caster: who,
                        target: Some(who),
                        ability: AbilityId(0),
                        ground_pos: None,
                        anchor_override: None,
                        target_entity: Some(anchor),
                        takes_caster_scale: false,
                        is_weapon: true,
                    },
                    WeaponPoints {
                        own: "fx_saber".into(),
                        blades: vec!["fx_saber".to_string()].into(),
                        points: Vec::new().into(),
                        other_hilt,
                    },
                ))
                .id();
            let mut schedule = Schedule::default();
            schedule.add_systems(
                (
                    bevy::transform::systems::mark_dirty_trees,
                    bevy::transform::systems::sync_simple_transforms,
                    bevy::transform::systems::propagate_parent_transforms,
                    materialize_pending_fx_spawns,
                    step_fx_instances,
                    step_decal_shells,
                    step_projector_fresnel,
                )
                    .chain(),
            );
            Armed {
                world,
                schedule,
                effect,
                torso,
                right,
            }
        }

        fn run(&mut self, frames: usize) {
            for _ in 0..frames {
                self.world
                    .resource_mut::<Time>()
                    .advance_by(std::time::Duration::from_secs_f32(0.02));
                self.schedule.run(&mut self.world);
            }
        }

        /// The mesh and the parent of every picture.
        fn painted(&mut self) -> Vec<(Handle<Mesh>, Entity)> {
            self.world
                .query_filtered::<(&Mesh3d, &ChildOf), With<FxDecalOverlay>>()
                .iter(&self.world)
                .map(|(mesh, parent)| (mesh.0.clone(), parent.parent()))
                .collect()
        }

        fn mesh(&self, of: Entity) -> Handle<Mesh> {
            self.world.get::<Mesh3d>(of).unwrap().0.clone()
        }
    }

    #[test]
    fn a_projector_on_a_weapon_paints_that_weapon_alone() {
        let mut armed = Armed::new(|_| (), false);
        armed.run(3);
        let right = armed.right;
        assert_eq!(armed.painted(), [(armed.mesh(right), right)]);
        let world = &mut armed.world;
        let mut pictures = world.query_filtered::<(
            &RenderLayers,
            &MeshMaterial3d<ProjectorDecalMaterial>,
        ), With<FxDecalOverlay>>();
        let (layers, material) = pictures.single(world).unwrap();
        // A preview's weapon glows in the preview.
        assert_eq!(*layers, RenderLayers::layer(PREVIEW));
        let materials = world.resource::<Assets<ProjectorDecalMaterial>>();
        let look = &materials.get(&material.0).unwrap().extension;
        assert_eq!(look.box_falloff, 2);
        assert_eq!(look.angle0, Vec4::ZERO);
        // The box is in the right hand.
        let hand = look.world_to_proj.transform_point3(Vec3::X);
        assert!(hand.length() < 1e-3, "{hand}");

        let effect = armed.effect;
        let world = &mut armed.world;
        world
            .entity_mut(effect)
            .insert(viewer_bodies::fx::FxStopNow);
        armed.run(5);
        assert!(armed.painted().is_empty());
    }

    #[test]
    fn the_hilt_on_the_workbench_is_painted_without_a_body() {
        let mut world = World::new();
        let holder = world.spawn_empty().id();
        let apart = DrawnApart {
            layers: RenderLayers::layer(PREVIEW),
            camera: holder,
        };
        let anchor = world.spawn((apart.clone(), ChildOf(holder))).id();
        let mesh = || Mesh3d(Handle::default());
        let hilt = world.spawn((mesh(), apart.clone(), ChildOf(holder))).id();
        // What an effect draws there is not part of the hilt.
        world.spawn((mesh(), apart, FxNode, ChildOf(holder)));
        world.spawn((mesh(), ChildOf(holder)));
        assert_eq!(weapon_meshes(&world, anchor), [hilt]);
    }

    #[test]
    fn a_projector_on_the_holder_of_a_weapon_paints_the_holder() {
        let caster = swtor_combat_data::fx::NodeRef::Caster;
        let mut armed = Armed::new(|p| p.place.attach = caster, false);
        armed.run(3);
        let meshes: Vec<_> = armed.painted().into_iter().map(|(mesh, _)| mesh).collect();
        assert_eq!(meshes, [armed.mesh(armed.torso)]);
    }

    /// The light of a hologram hangs from a helper node and names only the
    /// caster. Its picture comes from its box, not from the texture coordinates.
    #[test]
    fn a_projector_for_the_caster_alone_paints_the_body_from_any_node() {
        let node = swtor_combat_data::fx::NodeRef::Node("dummy_caster".into());
        let mut armed = Armed::new(
            |p| {
                p.place.attach = node;
                p.place.attach_bones.clear();
                p.projection_shape = "DUAL_PLANAR".into();
                p.project_on_objects = false;
                p.project_on_heightmaps = false;
                p.project_on_caster = true;
            },
            false,
        );
        let effect = armed.effect;
        let world = &mut armed.world;
        world
            .get_mut::<viewer_bodies::fx::PendingFxSpawn>(effect)
            .unwrap()
            .target_entity = None;
        armed.run(6);
        let torso = armed.torso;
        assert_eq!(armed.painted(), [(armed.mesh(torso), torso)]);
        let world = &mut armed.world;
        let mut pictures =
            world.query_filtered::<&MeshMaterial3d<ProjectorDecalMaterial>, With<FxDecalOverlay>>();
        let material = pictures.single(world).unwrap().0.clone();
        let materials = world.resource::<Assets<ProjectorDecalMaterial>>();
        let look = &materials.get(&material).unwrap().extension;
        assert_eq!(look.box_falloff, 2 | PLACED_BY_BOX);

        world
            .entity_mut(effect)
            .insert(viewer_bodies::fx::FxStopNow);
        armed.run(20);
        assert!(armed.painted().is_empty());
    }

    #[test]
    fn a_projector_made_for_another_hilt_paints_nothing_on_this_one() {
        let mut armed = Armed::new(|_| (), true);
        armed.run(3);
        assert!(armed.painted().is_empty());
    }

    #[test]
    fn a_projector_on_a_weapon_paints_the_moving_parts_of_the_effect() {
        for objects in [true, false] {
            let mut armed = Armed::new(|p| p.project_on_objects = objects, false);
            let world = &mut armed.world;
            let mesh = world
                .resource_mut::<Assets<Mesh>>()
                .add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
            let part = world.spawn((Transform::IDENTITY, FxNode)).id();
            world.spawn((Mesh3d(mesh.clone()), Transform::IDENTITY, ChildOf(part)));
            // The effect starts, and has the part before its projector starts.
            let mut start = Schedule::default();
            start.add_systems(materialize_pending_fx_spawns);
            start.run(world);
            let mut live = world.get_mut::<FxInstance>(armed.effect).unwrap();
            live.fx_model_nodes.push(part);
            armed.run(3);
            let on_part = armed.painted().iter().any(|(m, _)| *m == mesh);
            assert_eq!(on_part, objects);
            let right = armed.right;
            assert!(armed.painted().contains(&(armed.mesh(right), right)));
        }
    }
}
