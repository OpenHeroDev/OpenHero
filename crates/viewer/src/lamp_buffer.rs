//! The list of lamps in a buffer of the graphics card.
//!
//! `swtor_lights.rs` packs the lamps into an image, because materials that
//! share a bind group cannot bring a storage buffer of their own. A shader that
//! looks a lamp up in an image gets its numbers for each pixel by itself. An
//! AMD chip works on 64 pixels at once, and it then keeps the 36 numbers of one
//! lamp 64 times. That leaves room for fewer pixels at the same time.
//!
//! Numbers that all 64 pixels read from the same place in a buffer are read and
//! kept once. So the graphics card copies the image into a buffer, which the
//! materials of every view can read ([`SurfaceLamps`]). It does that before the
//! first camera draws, and only in frames in which the image has changed.
//!
//! A card with few storage buffers has no such buffer. Its shaders read the
//! image (`swtor_light_numbers` in `swtor_char_lighting.wgsl`).

use bevy::pbr::SurfaceLamps;
use bevy::prelude::*;
use bevy::render::render_asset::{ExtractedAssets, RenderAssets};
use bevy::render::render_resource::{
    BufferDescriptor, BufferUsages, CommandEncoderDescriptor, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TextureId,
};
use bevy::render::renderer::{
    PendingCommandBuffers, RenderDevice, RenderGraph, RenderGraphSystems,
};
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};

use crate::swtor_lights::SwtorLocalLightsResource;

/// The size of one texel of the image, which holds four 32-bit floats.
const TEXEL_BYTES: u32 = 16;

/// Copies the lamps into the buffer of every view. It must be added after
/// Bevy's `PbrPlugin`.
pub struct LampBufferPlugin;

impl Plugin for LampBufferPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<LampImage>()
            .add_systems(ExtractSchedule, extract_lamp_image)
            .add_systems(
                Render,
                prepare_lamp_buffer.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(RenderGraph, copy_lamps.in_set(RenderGraphSystems::Begin));
    }
}

/// The image with the lamps in the render world.
#[derive(Resource, Default)]
pub struct LampImage {
    id: Option<AssetId<Image>>,
    /// The texture that the buffer got its numbers from.
    copied: Option<TextureId>,
    /// Whether the texture holds numbers that the buffer does not have yet.
    changed: bool,
}

impl LampImage {
    /// Has the image copied again in this frame. Whoever writes into its
    /// texture after Bevy must call this before the render graph runs.
    pub fn set_changed(&mut self) {
        self.changed = true;
    }
}

fn extract_lamp_image(
    lamps: Extract<Option<Res<SwtorLocalLightsResource>>>,
    mut image: ResMut<LampImage>,
) {
    image.id = lamps.as_ref().map(|lamps| lamps.lights.id());
}

/// Makes the buffer as large as the image, and finds out whether the image is
/// to be copied in this frame.
fn prepare_lamp_buffer(
    device: Res<RenderDevice>,
    extracted: Res<ExtractedAssets<GpuImage>>,
    images: Res<RenderAssets<GpuImage>>,
    mut image: ResMut<LampImage>,
    mut lamps: ResMut<SurfaceLamps>,
) {
    let Some(id) = image.id else {
        return;
    };
    let (Some(from), Some(to)) = (images.get(id), lamps.buffer.as_mut()) else {
        return;
    };
    let size = from.texture_descriptor.size;
    let bytes = u64::from(size.width) * u64::from(size.height) * u64::from(TEXEL_BYTES);
    if to.size() != bytes {
        *to = device.create_buffer(&BufferDescriptor {
            label: Some("lamps"),
            size: bytes,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        image.changed = true;
    }
    image.changed |= image.copied != Some(from.texture.id())
        || extracted.added.contains(&id)
        || extracted.modified.contains(&id);
}

fn copy_lamps(
    device: Res<RenderDevice>,
    images: Res<RenderAssets<GpuImage>>,
    lamps: Res<SurfaceLamps>,
    mut image: ResMut<LampImage>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    if !image.changed {
        return;
    }
    let from = image.id.and_then(|id| images.get(id));
    let (Some(from), Some(to)) = (from, lamps.buffer.as_ref()) else {
        return;
    };
    let size = from.texture_descriptor.size;
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("copy the lamps"),
    });
    encoder.copy_texture_to_buffer(
        from.texture.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: to,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * TEXEL_BYTES),
                rows_per_image: None,
            },
        },
        size,
    );
    pending.push([encoder.finish()]);
    image.copied = Some(from.texture.id());
    image.changed = false;
}
