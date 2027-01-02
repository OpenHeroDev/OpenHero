//! Materials that share one bind group.
//!
//! Bevy draws the meshes of one pipeline and one material bind group
//! together, and keeps a list of meshes, a buffer upload, a bind group and a
//! compute dispatch for every such set in every view, every frame. A material
//! with a bind group of its own is a set of its own: a Korriban street has
//! some 700 of them, in six views. With bindless textures the materials of a
//! type share a few bind groups, and a mesh picks its material's textures by
//! number.
//!
//! [`Bindless`] wraps a material extension whose derive says `#[bindless]`,
//! and takes the bindless way only where the graphics card and its driver can
//! do all of it. Elsewhere each material keeps its own bind group, and the
//! shaders are built without `BINDLESS`.
//!
//! An AMD chip pays for the number that picks a texture. It works on groups of
//! 64 pixels and has to expect a different number in each of them. There the
//! shaders are built with `ONE_AT_A_TIME`, and a group does its work for one
//! number at a time (`one_at_a_time` in Bevy's `utils.wgsl`).

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::ecs::system::SystemParamItem;
use bevy::pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_resource::{
    AsBindGroup, AsBindGroupError, BindGroupLayout, BindGroupLayoutEntry, BindlessDescriptor,
    BindlessSlabResourceLimit, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    TextureDimension, TextureFormat, UnpreparedBindGroup,
};
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use bevy::render::settings::WgpuFeatures;
use bevy::shader::ShaderRef;

/// Whether the wrapped materials share bind groups in this run. Set before
/// the first material is made.
static SHARED: AtomicBool = AtomicBool::new(false);

/// Whether the shaders of the wrapped materials do their work for one number at
/// a time in this run. Set together with [`SHARED`].
static ONE_AT_A_TIME: AtomicBool = AtomicBool::new(false);

/// The number of AMD as the maker of a graphics card.
const AMD: u32 = 0x1002;

/// Whether the cards of `vendor` get faster when their shaders do their work
/// for one number at a time. Only AMD's chips look up each texture in a loop of
/// its own when its number can differ from pixel to pixel.
///
/// `wish` is the variable `OPENHERO_ONE_AT_A_TIME`. A 0 turns it off, and a 1
/// turns it on for every maker.
fn gains_from_one_at_a_time(vendor: u32, wish: Option<&str>) -> bool {
    match wish {
        Some("0") => false,
        Some("1") => true,
        _ => vendor == AMD,
    }
}

/// Whether `device` can do all the shared way needs: arrays of textures
/// indexed by a number that differs from mesh to mesh, enough samplers in an
/// array for Bevy's own material, and the light list's 32-bit float texels
/// among the filtered textures. `OPENHERO_BINDLESS=0` turns it off.
fn can_share(device: &RenderDevice) -> bool {
    std::env::var("OPENHERO_BINDLESS").map_or(true, |v| v != "0")
        && device.features().contains(
            WgpuFeatures::TEXTURE_BINDING_ARRAY
                | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
                | WgpuFeatures::FLOAT32_FILTERABLE,
        )
        && StandardMaterial::bindless_supported(device)
}

/// Finds out, once the device is there, whether [`Bindless`] materials share
/// their bind groups.
pub struct BindlessPlugin;

impl Plugin for BindlessPlugin {
    fn build(&self, _: &mut App) {}

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app(RenderApp).map(|render| render.world()) else {
            return;
        };
        let Some(device) = render.get_resource::<RenderDevice>() else {
            return;
        };
        let vendor = render
            .get_resource::<RenderAdapterInfo>()
            .map_or(0, |info| info.vendor);
        let wish = std::env::var("OPENHERO_ONE_AT_A_TIME").ok();
        let shared = can_share(device);
        let one_at_a_time = shared
            && device.features().contains(WgpuFeatures::SUBGROUP)
            && gains_from_one_at_a_time(vendor, wish.as_deref());
        SHARED.store(shared, Ordering::Relaxed);
        ONE_AT_A_TIME.store(one_at_a_time, Ordering::Relaxed);
        info!(
            "materials: {}",
            if one_at_a_time {
                "share their bind groups (bindless textures), drawn one at a time"
            } else if shared {
                "share their bind groups (bindless textures)"
            } else {
                "a bind group each (no bindless textures here)"
            }
        );
    }
}

/// `rows` of numbers as the bytes of an image of [`number_image`]'s format.
pub fn number_bytes(rows: &[Vec4]) -> Vec<u8> {
    rows.iter()
        .flat_map(|t| t.to_array())
        .flat_map(f32::to_le_bytes)
        .collect()
}

/// An image that carries numbers to the shaders, four to a texel, read with
/// `textureLoad`. A bind group of many materials has no room for a buffer one
/// of them brings, but it has for any image. While its size stays the same
/// Bevy writes new numbers into the same GPU texture, so every material that
/// holds it sees them.
pub fn number_image(width: usize, texels: &[Vec4]) -> Image {
    Image::new(
        Extent3d {
            width: width as u32,
            height: (texels.len() / width) as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        number_bytes(texels),
        TextureFormat::Rgba32Float,
        bevy::asset::RenderAssetUsages::default(),
    )
}

/// A material extension that shares bind groups where it can.
#[derive(Asset, TypePath, Clone, Debug, Deref, DerefMut)]
pub struct Bindless<E: MaterialExtension>(pub E);

impl<E: MaterialExtension> AsBindGroup for Bindless<E> {
    type Data = E::Data;
    type Param = E::Param;

    fn bindless_slot_count() -> Option<BindlessSlabResourceLimit> {
        // Asked on its own, not per device, so `None` here is what keeps the
        // base material and the extension to the same way.
        SHARED
            .load(Ordering::Relaxed)
            .then(E::bindless_slot_count)
            .flatten()
    }

    fn bindless_supported(device: &RenderDevice) -> bool {
        E::bindless_supported(device)
    }

    fn label() -> &'static str {
        E::label()
    }

    fn bind_group_data(&self) -> Self::Data {
        self.0.bind_group_data()
    }

    fn unprepared_bind_group(
        &self,
        layout: &BindGroupLayout,
        device: &RenderDevice,
        param: &mut SystemParamItem<'_, '_, Self::Param>,
        force_no_bindless: bool,
    ) -> Result<UnpreparedBindGroup, AsBindGroupError> {
        self.0
            .unprepared_bind_group(layout, device, param, force_no_bindless)
    }

    fn bind_group_layout_entries(
        device: &RenderDevice,
        force_no_bindless: bool,
    ) -> Vec<BindGroupLayoutEntry> {
        E::bind_group_layout_entries(device, force_no_bindless)
    }

    fn bindless_descriptor() -> Option<BindlessDescriptor> {
        E::bindless_descriptor()
    }
}

impl<E: MaterialExtension> MaterialExtension for Bindless<E> {
    fn vertex_shader() -> ShaderRef {
        E::vertex_shader()
    }

    fn fragment_shader() -> ShaderRef {
        E::fragment_shader()
    }

    fn alpha_mode() -> Option<AlphaMode> {
        E::alpha_mode()
    }

    fn enable_prepass() -> bool {
        E::enable_prepass()
    }

    fn enable_shadows() -> bool {
        E::enable_shadows()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        E::prepass_vertex_shader()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        E::prepass_fragment_shader()
    }

    fn deferred_vertex_shader() -> ShaderRef {
        E::deferred_vertex_shader()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        E::deferred_fragment_shader()
    }

    fn specialize(
        pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if ONE_AT_A_TIME.load(Ordering::Relaxed)
            && let Some(fragment) = &mut descriptor.fragment
        {
            fragment.shader_defs.push("ONE_AT_A_TIME".into());
        }
        E::specialize(
            pipeline,
            descriptor,
            layout,
            MaterialExtensionKey {
                mesh_key: key.mesh_key,
                bind_group_data: key.bind_group_data,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_amd_chips_work_on_one_number_at_a_time_unless_asked() {
        const NVIDIA: u32 = 0x10DE;
        assert!(gains_from_one_at_a_time(AMD, None));
        assert!(!gains_from_one_at_a_time(NVIDIA, None));
        assert!(!gains_from_one_at_a_time(AMD, Some("0")));
        assert!(gains_from_one_at_a_time(NVIDIA, Some("1")));
        assert!(gains_from_one_at_a_time(AMD, Some("")));
        assert!(!gains_from_one_at_a_time(NVIDIA, Some("")));
    }
}
