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
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::WgpuFeatures;
use bevy::shader::ShaderRef;

/// Whether the wrapped materials share bind groups in this run. Set before
/// the first material is made.
static SHARED: AtomicBool = AtomicBool::new(false);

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
        let Some(device) = app
            .get_sub_app(RenderApp)
            .and_then(|render| render.world().get_resource::<RenderDevice>())
        else {
            return;
        };
        let shared = can_share(device);
        SHARED.store(shared, Ordering::Relaxed);
        info!(
            "materials: {}",
            if shared {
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
