//! Forgetting upgraded materials whose source is gone.
//!
//! Each material extension (eyes, skin, hair, garments, sabers, terrain,
//! vegetation, holograms, layered effects) keeps the materials it made by
//! the `StandardMaterial` it made them from, so a material many meshes share
//! is upgraded once. Those caches hold their materials, and with them every
//! texture, for as long as the run lasts. When an area is left (or a body
//! re-dressed) the source materials are freed, and their upgrades must go
//! too, or every area visited stays in memory.

use std::collections::HashSet;

use bevy::prelude::*;

/// The `StandardMaterial` a mesh was upgraded from. When a character walks
/// into another room, putting this material back on the mesh makes the
/// upgrade systems build the material again with the new room's lighting.
#[derive(Component, Clone)]
pub struct SourceMaterial(pub Handle<StandardMaterial>);

/// Asks the material upgrades to build a mesh's material again. The NPC room
/// tracker removes and re-adds this marker, together with the mesh's
/// [`SourceMaterial`], when a character walks into a room with other lighting.
#[derive(Component, Clone, Copy, Default)]
pub struct RebuildMaterial;

/// The filter each upgrade system runs on: a mesh that just got its marker,
/// or one that was asked to rebuild.
pub type Rebuild<T> = Or<(Added<T>, Added<RebuildMaterial>)>;

/// A cache of upgraded materials keyed by the material they came from.
pub trait ForgetMaterials: Resource {
    /// Lets go of every upgrade made from one of `gone`.
    fn forget(&mut self, gone: &HashSet<AssetId<StandardMaterial>>);
}

/// Prunes `C` of upgrades whose source material was freed this frame.
pub fn prune<C: ForgetMaterials + Component<Mutability = bevy::ecs::component::Mutable>>(
    mut events: MessageReader<AssetEvent<StandardMaterial>>,
    mut cache: ResMut<C>,
) {
    let gone: HashSet<AssetId<StandardMaterial>> = events
        .read()
        .filter_map(|e| match e {
            AssetEvent::Removed { id } => Some(*id),
            _ => None,
        })
        .collect();
    if !gone.is_empty() {
        cache.forget(&gone);
    }
}

/// Makes a blended pass write the frame's alpha the way the game does.
///
/// The game's blend phases never turn on separate alpha blending, so the
/// alpha channel uses the colour's factors: the new alpha is the source
/// alpha squared plus the old alpha times one minus the source alpha. Bevy's
/// standard blend adds the source alpha unsquared instead. The frame's alpha
/// is each pixel's bloom amount, so a half see-through surface would add
/// twice the game's bloom.
pub fn game_alpha_channel_blend(
    descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
) {
    use bevy::render::render_resource::{BlendComponent, BlendFactor, BlendOperation, BlendState};
    if let Some(fragment) = descriptor.fragment.as_mut() {
        for target in fragment.targets.iter_mut().flatten() {
            if let Some(blend) = target.blend.as_mut()
                && *blend == BlendState::ALPHA_BLENDING
            {
                blend.alpha = BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
                    operation: BlendOperation::Add,
                };
            }
        }
    }
}
