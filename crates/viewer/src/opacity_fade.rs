//! SWTOR `OpacityFade` material plugin.
//!
//! A card whose opacity follows its distance from the camera: the dark
//! cards over interior entrances are clear up close and settle at their
//! far opacity (`OpacityFadeMaxOpacity`) from `OpacityFadeMaxDistance` on.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;

pub type OpacityFadeMaterial = ExtendedMaterial<StandardMaterial, Bindless<OpacityFadeMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct OpacityFadeUniform {
    /// Min distance, max distance, opacity at the min, opacity at the max.
    pub fade: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, OpacityFadeUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
pub struct OpacityFadeMaterialExt {
    pub fade: Vec4,
}

impl From<&OpacityFadeMaterialExt> for OpacityFadeUniform {
    fn from(ext: &OpacityFadeMaterialExt) -> Self {
        Self { fade: ext.fade }
    }
}

impl MaterialExtension for OpacityFadeMaterialExt {
    /// Leaves the frame's alpha, which is the bloom amount of what lies behind;
    /// see [`crate::uber::keep_bloom_amount`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::uber::keep_bloom_amount(descriptor);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/opacity_fade.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// On a mesh whose material is `OpacityFade`, with its four numbers.
#[derive(Component, Clone, Copy)]
pub struct OpacityFadeMesh(pub [f32; 4]);

/// The opacity a fade card has at `distance` metres from the camera.
pub fn fade_opacity(fade: [f32; 4], distance: f32) -> f32 {
    let [min_d, max_d, min_o, max_o] = fade;
    let t = if max_d > min_d {
        ((distance - min_d) / (max_d - min_d)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    min_o + (max_o - min_o) * t
}

#[derive(Resource, Default)]
struct UpgradedFades(HashMap<(AssetId<StandardMaterial>, [u32; 4]), Handle<OpacityFadeMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedFades {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

pub struct OpacityFadePlugin;

impl Plugin for OpacityFadePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "opacity_fade.wgsl");
        app.add_plugins(MaterialPlugin::<OpacityFadeMaterial>::default())
            .init_resource::<UpgradedFades>()
            .add_systems(PostUpdate, upgrade_fade_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedFades>);
    }
}

fn upgrade_fade_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &OpacityFadeMesh),
        Added<OpacityFadeMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut fades: ResMut<Assets<OpacityFadeMaterial>>,
    mut cache: ResMut<UpgradedFades>,
) {
    for (entity, mat, fade) in &query {
        let id = mat.0.id();
        let key = (id, fade.0.map(f32::to_bits));
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut b = base.clone();
            b.alpha_mode = AlphaMode::Blend;
            b.unlit = true;
            b.fog_enabled = false;
            let h = fades.add(OpacityFadeMaterial {
                base: b,
                extension: Bindless(OpacityFadeMaterialExt {
                    fade: Vec4::from_array(fade.0),
                }),
            });
            cache.0.insert(key, h.clone());
            h
        } else {
            continue;
        };
        // A translucent card laid over a doorway would darken the room
        // behind it through its shadow too.
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(handle), NotShadowCaster));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_follows_distance_between_the_two_ends() {
        let fade = [0.0, 25.0, 0.0, 0.75];
        assert_eq!(fade_opacity(fade, 0.0), 0.0);
        assert!((fade_opacity(fade, 12.5) - 0.375).abs() < 1e-6);
        assert_eq!(fade_opacity(fade, 25.0), 0.75);
        assert_eq!(fade_opacity(fade, 80.0), 0.75);
    }

    #[test]
    fn forget_materials_prunes_despawned_fade_entries() {
        use std::collections::HashSet;

        use crate::upgrades::ForgetMaterials;

        let mut mats = Assets::<StandardMaterial>::default();
        let gone_mat = mats.add(StandardMaterial::default()).id();
        let live_mat = mats.add(StandardMaterial::default()).id();
        let bits = [0.0f32, 25.0, 0.0, 0.75].map(f32::to_bits);

        let mut cache = UpgradedFades::default();
        cache.0.insert((gone_mat, bits), Handle::default());
        cache.0.insert((live_mat, bits), Handle::default());

        let mut gone = HashSet::new();
        gone.insert(gone_mat);
        cache.forget(&gone);

        assert!(!cache.0.contains_key(&(gone_mat, bits)));
        assert!(cache.0.contains_key(&(live_mat, bits)));
    }
}
