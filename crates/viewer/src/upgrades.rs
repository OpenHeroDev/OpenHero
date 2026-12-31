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
use bevy::render::render_resource::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor,
};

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

/// Whether a pipeline draws one of the interface's pictures: a portrait, the
/// character window or the lightsaber bench.
///
/// Those cameras have no bloom pass, and the interface lays their picture over
/// a window by its alpha. The alpha must therefore stay the plain coverage
/// there. Their cameras are the only ones that smooth edges with several
/// samples per pixel, so the sample count tells the two uses apart.
fn draws_an_interface_picture(descriptor: &RenderPipelineDescriptor) -> bool {
    descriptor.multisample.count > 1
}

/// Makes a blended pass write the frame's alpha the way the game does.
///
/// The game's blend phases never turn on separate alpha blending, so the
/// alpha channel uses the colour's factors: the new alpha is the source
/// alpha squared plus the old alpha times one minus the source alpha. Bevy's
/// standard blend adds the source alpha unsquared instead. The frame's alpha
/// is each pixel's bloom amount, so a half see-through surface would add
/// twice the game's bloom. The interface's pictures keep Bevy's blend, which
/// adds coverage up correctly.
pub fn game_alpha_channel_blend(descriptor: &mut RenderPipelineDescriptor) {
    if draws_an_interface_picture(descriptor) {
        return;
    }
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

/// Whether a mesh draws with [`AlphaMode::Add`] or [`AlphaMode::Premultiplied`].
///
/// The blend modes in a pipeline key are numbers, not flags. Alpha blending is
/// 3 and premultiplied blending is 1, so `contains` finds the second in the
/// first.
pub fn blends_premultiplied(key: bevy::pbr::MeshPipelineKey) -> bool {
    use bevy::pbr::MeshPipelineKey as Key;
    key.intersection(Key::BLEND_RESERVED_BITS) == Key::BLEND_PREMULTIPLIED_ALPHA
}

/// Keeps an effect's opacity out of the frame's alpha.
///
/// The game writes an effect's bloom to a second colour output, and its alpha
/// there is only the opacity. OpenHero's effect shaders put that bloom in the
/// colour itself, as brightness above one. The frame's alpha is each pixel's
/// bloom amount, so an opacity written there would make the effect bloom a
/// second time, and a cloud of smoke would glow.
///
/// An effect that covers what is behind it covers that much of its bloom too.
/// One that only adds or multiplies light leaves the bloom amount as it is.
/// The colour is blended as before. The interface's pictures keep the blend
/// they had, because an effect's alpha is its coverage there.
pub fn effect_alpha_channel_blend(descriptor: &mut RenderPipelineDescriptor) {
    if draws_an_interface_picture(descriptor) {
        return;
    }
    if let Some(fragment) = descriptor.fragment.as_mut() {
        for target in fragment.targets.iter_mut().flatten() {
            let color = target.blend.unwrap_or(BlendState::REPLACE).color;
            // How much of the bloom behind the effect stays: none behind a
            // solid one, the uncovered part behind a see-through one, and all
            // of it behind light that is added or multiplied.
            let kept = match (color.src_factor, color.dst_factor) {
                (BlendFactor::Dst, _) => BlendFactor::One,
                (_, kept) => kept,
            };
            target.blend = Some(BlendState {
                color,
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: kept,
                    operation: BlendOperation::Add,
                },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::render::render_resource::{
        ColorTargetState, ColorWrites, FragmentState, MultisampleState, TextureFormat,
    };

    use super::*;

    const ADDITIVE: BlendComponent = BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    };

    /// The blend state `change` leaves on a pass that starts with `blend`.
    fn after(
        change: fn(&mut RenderPipelineDescriptor),
        blend: Option<BlendState>,
        samples: u32,
    ) -> Option<BlendState> {
        let mut descriptor = RenderPipelineDescriptor {
            multisample: MultisampleState {
                count: samples,
                ..default()
            },
            fragment: Some(FragmentState {
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::Rgba16Float,
                    blend,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        };
        change(&mut descriptor);
        descriptor.fragment.unwrap().targets[0]
            .as_ref()
            .unwrap()
            .blend
    }

    /// What `part` makes of a source and a destination alpha.
    fn alpha(part: BlendComponent, src: f32, dst: f32) -> f32 {
        let factor = |factor| match factor {
            BlendFactor::Zero => 0.0,
            BlendFactor::One => 1.0,
            BlendFactor::SrcAlpha => src,
            BlendFactor::OneMinusSrcAlpha => 1.0 - src,
            other => panic!("{other:?}"),
        };
        src * factor(part.src_factor) + dst * factor(part.dst_factor)
    }

    #[test]
    fn a_see_through_surface_adds_its_opacity_squared() {
        let made = after(
            game_alpha_channel_blend,
            Some(BlendState::ALPHA_BLENDING),
            1,
        )
        .unwrap();
        assert_eq!(made.color, BlendState::ALPHA_BLENDING.color);
        assert_eq!(alpha(made.alpha, 0.5, 0.0), 0.25);
        assert_eq!(alpha(made.alpha, 0.5, 1.0), 0.75);
        // Solid and additive passes are not this function's to change.
        for blend in [None, Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING)] {
            assert_eq!(after(game_alpha_channel_blend, blend, 1), blend);
        }
    }

    #[test]
    fn an_effect_leaves_its_opacity_out_of_the_bloom() {
        let multiply = BlendComponent {
            src_factor: BlendFactor::Dst,
            dst_factor: BlendFactor::Zero,
            operation: BlendOperation::Add,
        };
        let weighted = BlendComponent {
            src_factor: BlendFactor::SrcAlpha,
            ..ADDITIVE
        };
        let with = |color| {
            Some(BlendState {
                color,
                alpha: ADDITIVE,
            })
        };
        // Each blend, and what is left of a bloom of 1 behind an opacity of
        // 0.25.
        for (blend, left) in [
            (None, 0.0),
            (Some(BlendState::ALPHA_BLENDING), 0.75),
            (Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING), 0.75),
            (with(ADDITIVE), 1.0),
            (with(weighted), 1.0),
            (with(multiply), 1.0),
        ] {
            let made = after(effect_alpha_channel_blend, blend, 1).unwrap();
            let color = blend.unwrap_or(BlendState::REPLACE).color;
            assert_eq!(made.color, color, "the colour stays");
            assert_eq!(alpha(made.alpha, 0.25, 1.0), left, "{blend:?}");
            assert_eq!(alpha(made.alpha, 1.0, 0.0), 0.0, "{blend:?}");
        }
    }

    #[test]
    fn alpha_blending_is_not_taken_for_adding() {
        use bevy::pbr::MeshPipelineKey as Key;
        for (key, added) in [
            (Key::BLEND_PREMULTIPLIED_ALPHA, true),
            (Key::BLEND_ALPHA, false),
            (Key::BLEND_MULTIPLY, false),
            (Key::BLEND_OPAQUE, false),
        ] {
            assert_eq!(blends_premultiplied(key | Key::DEPTH_PREPASS), added);
        }
    }

    #[test]
    fn an_interface_picture_keeps_its_coverage() {
        for blend in [
            None,
            Some(BlendState::ALPHA_BLENDING),
            Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        ] {
            assert_eq!(after(game_alpha_channel_blend, blend, 4), blend);
            assert_eq!(after(effect_alpha_channel_blend, blend, 4), blend);
        }
    }
}
