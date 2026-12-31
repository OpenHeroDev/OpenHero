//! Lightsaber blades drawn round, for the Rounded Lightsaber Blades option.
//!
//! SWTOR draws each layer of a blade as a few flat planes that cross along
//! it, which show as a star from the tip. With the option on, the planes of a
//! layer are hidden, and one box around them is drawn with a shader that finds
//! the blade in it for each pixel (`saber_blade.wgsl`). The box keeps the
//! layer's texture, animation frame, colours, blending, size and place among
//! the other layers, so a special blade keeps its look. A part of an effect
//! that is not a set of crossed planes is left as it is.
//!
//! This is also where the effect of a weapon that is not drawn is taken away
//! ([`cut_hidden_weapons`]).

use std::collections::{HashMap, HashSet};

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::light::NotShadowCaster;
use bevy::math::bounding::Aabb3d;
use bevy::mesh::{
    Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexFormat,
};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use viewer_bodies::custom_saber::DrawnApart;
use viewer_bodies::driven::WeaponFxAnchor;
use viewer_bodies::fx::FxSoundQueue;

use super::materials::blend_as_particle;
use super::particle_sim::BladeQuad;
use super::{FxInstance, FxParticleSystem, SoftParticleExt, SoftParticleMaterial};

const BASE: MeshVertexAttribute =
    MeshVertexAttribute::new("SaberBladeBase", 0x5ABE_0001, VertexFormat::Float32x4);
const TIP: MeshVertexAttribute =
    MeshVertexAttribute::new("SaberBladeTip", 0x5ABE_0002, VertexFormat::Float32x4);
const FRAME: MeshVertexAttribute =
    MeshVertexAttribute::new("SaberBladeFrame", 0x5ABE_0003, VertexFormat::Float32x4);
const TINT: MeshVertexAttribute =
    MeshVertexAttribute::new("SaberBladeTint", 0x5ABE_0004, VertexFormat::Float32x4);

/// The faces of a box whose corners are numbered by the bits x, y and z, seen
/// from outside.
const FACES: [u32; 36] = [
    0, 4, 6, 0, 6, 2, // -x
    1, 3, 7, 1, 7, 5, // +x
    0, 1, 5, 0, 5, 4, // -y
    2, 6, 7, 2, 7, 3, // +y
    0, 2, 3, 0, 3, 1, // -z
    4, 5, 7, 4, 7, 6, // +z
];

#[derive(ShaderType, Debug, Clone, Copy)]
pub struct SaberBladeUniform {
    hue0: Vec4,
    hue1: Vec4,
    hue2: Vec4,
    hue3: Vec4,
    use_hue_ramp: u32,
    is_additive: u32,
    bloom_gain: f32,
    max_depth: f32,
    sharpness: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaberBladeKey {
    source_blend: u32,
    dest_blend: u32,
}

impl From<&SaberBladeMaterial> for SaberBladeKey {
    fn from(m: &SaberBladeMaterial) -> Self {
        Self {
            source_blend: m.source_blend,
            dest_blend: m.dest_blend,
        }
    }
}

/// One layer of a round blade.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(SaberBladeKey)]
pub struct SaberBladeMaterial {
    #[uniform(0)]
    look: SaberBladeUniform,
    #[texture(1)]
    #[sampler(2)]
    texture: Handle<Image>,
    source_blend: u32,
    dest_blend: u32,
    alpha_mode: AlphaMode,
    pub depth_bias: f32,
}

impl SaberBladeMaterial {
    /// The round version of a layer's own material, when the layer uses
    /// nothing the blade's shader lacks.
    pub(super) fn of(flat: &SoftParticleMaterial) -> Option<Self> {
        let ext = &flat.extension;
        let blends = !matches!(
            (ext.source_blend, ext.dest_blend),
            (2, 1) | (9, 1) | (9, 3) | (1, 3)
        );
        (blends && plain(ext)).then_some(())?;
        Some(Self {
            look: SaberBladeUniform {
                hue0: ext.hue0,
                hue1: ext.hue1,
                hue2: ext.hue2,
                hue3: ext.hue3,
                use_hue_ramp: ext.use_hue_ramp,
                is_additive: ext.is_additive,
                bloom_gain: ext.bloom_gain,
                max_depth: ext.max_depth,
                sharpness: ext.sharpness,
            },
            texture: flat.base.base_color_texture.clone()?,
            source_blend: ext.source_blend,
            dest_blend: ext.dest_blend,
            alpha_mode: flat.base.alpha_mode,
            depth_bias: flat.base.depth_bias,
        })
    }
}

/// Whether a layer has no second texture, light or blur.
fn plain(ext: &SoftParticleExt) -> bool {
    ext.has_mask == 0
        && ext.lit_intensity <= 0.001
        && ext.normal_curvature <= 0.001
        && ext.reflect_strength <= 0.001
        && ext.blur_factor <= 0.001
}

impl Material for SaberBladeMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer_fx/saber_blade.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/saber_blade.wgsl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    fn depth_bias(&self) -> f32 {
        self.depth_bias
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            BASE.at_shader_location(1),
            TIP.at_shader_location(2),
            FRAME.at_shader_location(3),
            TINT.at_shader_location(4),
        ])?];
        blend_as_particle(
            descriptor,
            key.bind_group_data.source_blend,
            key.bind_group_data.dest_blend,
        );
        // The far sides of the box are drawn, so each pixel is drawn once, and
        // is still drawn with the camera in the box.
        descriptor.primitive.cull_mode = Some(Face::Front);
        Ok(())
    }
}

/// The round blades that are drawn, and the planes they stand for.
#[derive(Resource, Default)]
pub struct RoundBlades {
    drawn: Vec<Drawn>,
    /// The materials by the flat layer's.
    materials: HashMap<AssetId<SoftParticleMaterial>, Option<Handle<SaberBladeMaterial>>>,
    /// The emitters whose planes are hidden.
    hidden: HashSet<Entity>,
    /// Whether blades are round in a program that has no Graphics page.
    pub without_game: bool,
    /// How many layers the last frame drew.
    pub layers: usize,
}

/// An entity that draws one layer. The next frame uses it for any blade that
/// is lit then.
struct Drawn {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: AssetId<SaberBladeMaterial>,
    /// The layers of a blade that is drawn apart from the world.
    layers: Option<RenderLayers>,
}

/// The planes of one layer of one blade.
struct Layer {
    weapon: Entity,
    flat: AssetId<SoftParticleMaterial>,
    quad: BladeQuad,
    planes: Vec<Entity>,
    /// Half the width of all its planes together.
    width: f32,
    /// Whether any two of the planes cross.
    crossed: bool,
}

impl Layer {
    /// Whether a plane stands where this layer's first one does, turned
    /// around the blade or not. Many blades give each plane a width of its
    /// own, by chance, so those need not match.
    fn holds(&self, weapon: Entity, flat: AssetId<SoftParticleMaterial>, quad: &BladeQuad) -> bool {
        let long = self.quad.base.distance(self.quad.tip);
        let near = long * 0.01;
        let wide = self.quad.side.length();
        self.weapon == weapon
            && self.flat == flat
            && self.quad.base.distance(quad.base) < near
            && self.quad.tip.distance(quad.tip) < near
            && (wide * 0.5..wide * 2.0).contains(&quad.side.length())
    }
}

fn layers(
    quads: impl Iterator<Item = (Entity, Entity, AssetId<SoftParticleMaterial>, BladeQuad)>,
) -> Vec<Layer> {
    let mut out: Vec<Layer> = Vec::new();
    for (emitter, weapon, flat, quad) in quads {
        if let Some(layer) = out.iter_mut().find(|l| l.holds(weapon, flat, &quad)) {
            let turn = layer
                .quad
                .side
                .normalize_or_zero()
                .cross(quad.side.normalize_or_zero());
            layer.crossed |= turn.length() > 0.2;
            layer.planes.push(emitter);
            layer.width += quad.side.length();
        } else {
            out.push(Layer {
                weapon,
                flat,
                width: quad.side.length(),
                quad,
                planes: vec![emitter],
                crossed: false,
            });
        }
    }
    out.retain(|l| l.crossed);
    // The round blade is as wide as its planes are on average.
    for layer in &mut out {
        let wide = layer.width / layer.planes.len() as f32;
        layer.quad.side = layer.quad.side.normalize_or(Vec3::X) * wide;
    }
    out
}

/// Makes `mesh` the box around a layer.
fn write(mesh: &mut Mesh, quad: &BladeQuad, planes: usize) {
    let way = (quad.tip - quad.base).normalize_or(Vec3::Y);
    let wide = quad.side.length();
    let x = quad.side.normalize_or(Vec3::X);
    let z = x.cross(way);
    // The round ends reach past the planes by at most half their width.
    let at: Vec<[f32; 3]> = (0..8)
        .map(|i: u32| {
            let sign = |bit: u32| if i & bit == 0 { -1.0 } else { 1.0 };
            let end = if i & 2 == 0 { quad.base } else { quad.tip };
            (end + way * wide * sign(2) + (x * sign(1) + z * sign(4)) * wide).to_array()
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, at);
    mesh.insert_attribute(BASE, vec![quad.base.extend(wide).to_array(); 8]);
    mesh.insert_attribute(TIP, vec![quad.tip.extend(planes as f32).to_array(); 8]);
    mesh.insert_attribute(FRAME, vec![quad.uv; 8]);
    mesh.insert_attribute(TINT, vec![quad.colour; 8]);
    // It sorts from the point its planes sort from.
    mesh.final_aabb = Some(Aabb3d::new(
        (quad.base + quad.tip) * 0.5,
        Vec3::splat(quad.base.distance(quad.tip)),
    ));
}

/// A round blade without a size.
pub(super) fn blank_blade() -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 8])
    .with_inserted_attribute(BASE, vec![[0.0f32; 4]; 8])
    .with_inserted_attribute(TIP, vec![[0.0f32; 4]; 8])
    .with_inserted_attribute(FRAME, vec![[0.0f32; 4]; 8])
    .with_inserted_attribute(TINT, vec![[0.0f32; 4]; 8])
    .with_inserted_indices(Indices::U32(FACES.to_vec()))
}

/// Removes the effects of every weapon that is not drawn, and answers those
/// weapons.
///
/// The parts of an effect are entities of their own in the world, so hiding a
/// body does not hide its blade. The effect is removed instead of stopped,
/// because a stopped blade still draws in for a moment, and would do so in the
/// air. This looks at the visibility of this very frame, so it also catches a
/// body that was hidden after the body systems ran. The mark it leaves on the
/// anchor makes those systems light the blade again when the body is shown.
fn cut_hidden_weapons(
    commands: &mut Commands,
    effects: &mut Query<(Entity, &mut FxInstance)>,
    weapons: &mut Query<(&mut WeaponFxAnchor, &InheritedVisibility)>,
    sounds: &mut FxSoundQueue,
) -> HashSet<Entity> {
    let mut cut = HashSet::new();
    for (entity, mut effect) in effects.iter_mut() {
        let Some(weapon) = effect.target_entity else {
            continue;
        };
        let Ok((mut anchor, seen)) = weapons.get_mut(weapon) else {
            continue;
        };
        if !anchor.hidden && seen.get() {
            continue;
        }
        anchor.hidden = true;
        anchor.active_fx = None;
        anchor.tuning_fx = None;
        cut.insert(weapon);
        super::appearance::remove_instance(commands, entity, &mut effect, sounds);
    }
    cut
}

/// Draws the crossed planes of every lightsaber as round blades. Runs after
/// the particle systems have drawn the planes. The effects of weapons that are
/// not drawn go first, whether or not the option is on.
#[allow(clippy::too_many_arguments)]
pub fn round_blades(
    mut commands: Commands,
    game: Option<Res<viewer::Game>>,
    mut state: ResMut<RoundBlades>,
    systems: Query<(Entity, &FxParticleSystem)>,
    mut shown: Query<&mut Visibility, With<FxParticleSystem>>,
    flat: Res<Assets<SoftParticleMaterial>>,
    mut round: ResMut<Assets<SaberBladeMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    alive: Query<(), With<Mesh3d>>,
    mut effects: Query<(Entity, &mut FxInstance)>,
    mut weapons: Query<(&mut WeaponFxAnchor, &InheritedVisibility)>,
    apart: Query<&DrawnApart>,
    mut sounds: ResMut<FxSoundQueue>,
) {
    let cut = cut_hidden_weapons(&mut commands, &mut effects, &mut weapons, &mut sounds);
    let state = &mut *state;
    let on = game.map_or(state.without_game, |g| {
        g.menu.gameplay.graphics.round_sabers
    });
    state.layers = 0;
    if !on && state.hidden.is_empty() && state.drawn.is_empty() {
        return;
    }
    // Leaving an area takes the drawn entities away.
    state.drawn.retain(|d| alive.contains(d.entity));
    state.materials.retain(|id, _| flat.contains(*id));

    let mut found = if on {
        layers(systems.iter().filter_map(|(entity, sys)| {
            let (quad, _) = sys.blade_quad()?;
            let weapon = sys.weapon.filter(|w| !cut.contains(w))?;
            Some((entity, weapon, sys.material()?.id(), quad))
        }))
    } else {
        Vec::new()
    };
    // Those in the world come first, so that the entities that draw them stay
    // the same ones when another blade is lit.
    found.sort_by_key(|layer| apart.contains(layer.weapon));
    let mut hidden = HashSet::new();
    for layer in &found {
        let layers = apart.get(layer.weapon).ok().map(|a| a.layers.clone());
        let material = state
            .materials
            .entry(layer.flat)
            .or_insert_with(|| Some(round.add(SaberBladeMaterial::of(flat.get(layer.flat)?)?)));
        let Some(material) = material.clone() else {
            continue;
        };
        hidden.extend(&layer.planes);
        let planes = layer.planes.len();
        if let Some(old) = state.drawn.get_mut(state.layers) {
            if let Some(mut mesh) = meshes.get_mut(&old.mesh) {
                write(&mut mesh, &layer.quad, planes);
            }
            if std::mem::replace(&mut old.material, material.id()) != material.id() {
                commands
                    .entity(old.entity)
                    .try_insert(MeshMaterial3d(material));
            }
            if old.layers != layers {
                // An entity without any is on the world's own layer.
                commands
                    .entity(old.entity)
                    .try_insert(layers.clone().unwrap_or_default());
                old.layers = layers;
            }
        } else {
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_indices(Indices::U32(FACES.to_vec()));
            write(&mut mesh, &layer.quad, planes);
            let mesh = meshes.add(mesh);
            state.drawn.push(Drawn {
                mesh: mesh.clone(),
                material: material.id(),
                entity: commands
                    .spawn((
                        Name::new("round lightsaber blade"),
                        Mesh3d(mesh),
                        MeshMaterial3d(material),
                        Transform::IDENTITY,
                        Visibility::Visible,
                        NotShadowCaster,
                        NoFrustumCulling,
                        layers.clone().unwrap_or_default(),
                    ))
                    .id(),
                layers,
            });
        }
        state.layers += 1;
    }
    // What this frame shows is already settled here, so an entity that is only
    // hidden would still be drawn once, where its blade was. One that is
    // despawned is not.
    for spare in state.drawn.drain(state.layers..) {
        commands.entity(spare.entity).try_despawn();
    }

    // The planes go, and come back when nothing stands for them.
    for entity in &hidden {
        if let Ok(mut vis) = shown.get_mut(*entity) {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
    for entity in state.hidden.difference(&hidden) {
        if let Ok(mut vis) = shown.get_mut(*entity)
            && systems.get(*entity).is_ok_and(|(_, s)| s.shown())
        {
            vis.set_if_neq(Visibility::Visible);
        }
    }
    state.hidden = hidden;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(turn: f32, at: Vec3) -> BladeQuad {
        BladeQuad {
            base: at,
            tip: at + Vec3::Y,
            side: Quat::from_rotation_y(turn) * Vec3::X * 0.2,
            local_base: Vec3::ZERO,
            local_tip: Vec3::Y,
            uv: [0.0, 1.0, 1.0, 0.0],
            colour: [1.0; 4],
        }
    }

    #[test]
    fn only_planes_that_cross_make_a_round_blade() {
        let mut world = World::new();
        let e: Vec<Entity> = (0..8).map(|_| world.spawn_empty().id()).collect();
        let (glow, core) = (
            AssetId::Uuid {
                uuid: bevy::asset::uuid::Uuid::from_u128(1),
            },
            AssetId::Uuid {
                uuid: bevy::asset::uuid::Uuid::from_u128(2),
            },
        );
        let (one, two) = (e[6], e[7]);
        let found = layers(
            [
                (e[0], one, glow, quad(0.0, Vec3::ZERO)),
                (e[1], one, core, quad(0.0, Vec3::ZERO)),
                (e[2], one, glow, quad(1.5, Vec3::ZERO)),
                // Two that lie in each other, on another weapon.
                (e[3], two, glow, quad(0.0, Vec3::ZERO)),
                (e[4], two, glow, quad(0.0, Vec3::ZERO)),
                // One that stands elsewhere.
                (e[5], one, glow, quad(0.7, Vec3::X)),
            ]
            .into_iter(),
        );
        assert_eq!(found.len(), 1);
        assert!((found[0].quad.side.length() - 0.2).abs() < 1e-5);
        assert_eq!(found[0].planes, [e[0], e[2]]);
    }

    #[test]
    fn the_box_holds_the_planes_and_faces_outward() {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        let quad = quad(0.6, Vec3::new(4.0, -2.0, 7.0));
        write(&mut mesh, &quad, 4);
        let at: Vec<Vec3> = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) => {
                p.iter().map(|p| Vec3::from(*p)).collect()
            }
            _ => panic!("positions"),
        };
        let middle = (quad.base + quad.tip) * 0.5;
        let corners = [quad.base, quad.tip].map(|end| [end + quad.side, end - quad.side]);
        for face in FACES.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| at[face[i] as usize]);
            let out = (b - a).cross(c - a).normalize();
            assert!(out.dot(a - middle) > 0.0, "{face:?} faces inward");
            for p in corners.as_flattened() {
                assert!(out.dot(*p - a) < 1e-4, "{p} is outside {face:?}");
            }
        }
    }

    /// A world in which [`round_blades`] runs, and the systems it needs first.
    fn blade_world() -> (World, Schedule) {
        let mut world = World::new();
        world.init_resource::<RoundBlades>();
        world.init_resource::<FxSoundQueue>();
        world.init_resource::<Assets<SoftParticleMaterial>>();
        world.init_resource::<Assets<SaberBladeMaterial>>();
        world.init_resource::<Assets<Mesh>>();
        let mut schedule = Schedule::default();
        schedule.add_systems((super::super::materialize_pending_fx_spawns, round_blades).chain());
        (world, schedule)
    }

    /// A lit weapon with the effect that plays on it.
    fn lit_weapon(world: &mut World, seen: InheritedVisibility) -> (Entity, Entity) {
        let weapon = world
            .spawn((
                WeaponFxAnchor::new("saber".into(), None, "red".into(), "RIGHT"),
                seen,
            ))
            .id();
        let who = play::EntityId(7);
        let effect = world
            .spawn(viewer_bodies::fx::PendingFxSpawn {
                spec: std::sync::Arc::new(swtor_combat_data::fx::ResolvedFx::default()),
                caster: who,
                target: Some(who),
                ability: play::AbilityId(0),
                ground_pos: None,
                anchor_override: None,
                target_entity: Some(weapon),
                takes_caster_scale: false,
                is_weapon: true,
            })
            .id();
        let mut anchor = world.get_mut::<WeaponFxAnchor>(weapon).unwrap();
        anchor.lit = true;
        anchor.active_fx = Some(effect);
        (weapon, effect)
    }

    #[test]
    fn a_hidden_weapon_loses_its_effects_at_once() {
        let (mut world, mut schedule) = blade_world();
        let (shown, kept) = lit_weapon(&mut world, InheritedVisibility::VISIBLE);
        let (marked, marked_fx) = lit_weapon(&mut world, InheritedVisibility::VISIBLE);
        let (weapon, effect) = lit_weapon(&mut world, InheritedVisibility::VISIBLE);
        schedule.run(&mut world);
        for fx in [kept, marked_fx, effect] {
            assert!(world.get::<FxInstance>(fx).is_some());
        }

        // The parts of an effect do not hang from the weapon.
        let part = world.spawn_empty().id();
        world
            .get_mut::<FxInstance>(effect)
            .unwrap()
            .owned
            .push(part);
        // The body systems mark one weapon. The other was hidden after them.
        world.get_mut::<WeaponFxAnchor>(marked).unwrap().hidden = true;
        world.entity_mut(weapon).insert(InheritedVisibility::HIDDEN);
        schedule.run(&mut world);
        for gone in [marked_fx, effect, part] {
            assert!(world.get_entity(gone).is_err(), "{gone} is left behind");
        }
        for weapon in [marked, weapon] {
            let anchor = world.get::<WeaponFxAnchor>(weapon).unwrap();
            assert!(anchor.hidden && anchor.active_fx.is_none());
        }
        assert!(world.get::<FxInstance>(kept).is_some());
        assert!(!world.get::<WeaponFxAnchor>(shown).unwrap().hidden);
    }

    #[test]
    fn a_round_blade_goes_in_the_frame_its_planes_go() {
        let (mut world, mut schedule) = blade_world();
        let entity = world
            .spawn((Mesh3d(Handle::default()), Visibility::Visible))
            .id();
        world.resource_mut::<RoundBlades>().drawn.push(Drawn {
            entity,
            mesh: Handle::default(),
            material: AssetId::default(),
            layers: None,
        });
        // A hidden entity would still be drawn in this frame.
        schedule.run(&mut world);
        assert!(world.get_entity(entity).is_err());
        assert!(world.resource::<RoundBlades>().drawn.is_empty());
    }
}
