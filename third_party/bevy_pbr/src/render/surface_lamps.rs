// OpenHero change: this whole file is new. Upstream has no place for a list of lamps that the
// application makes itself. A material cannot bring one in a storage buffer either when it shares
// its bind group with others.

use bevy_ecs::prelude::*;
use bevy_render::{
    render_resource::{Buffer, BufferDescriptor, BufferUsages},
    renderer::RenderDevice,
};
use core::num::NonZero;

/// How many storage buffers per shader stage must be available before the
/// views have [`SurfaceLamps`].
///
/// The fragment stage already uses three for clustered lighting, one for the
/// spot light shadow maps and one for the meshes.
pub const SURFACE_LAMPS_STORAGE_BUFFER_COUNT: u32 = 8;

/// The size of one `vec4<f32>`, the smallest buffer that the views can bind.
pub(crate) const SURFACE_LAMPS_MIN_SIZE: NonZero<u64> = NonZero::new(16).unwrap();

/// The application's own list of lamps in a storage buffer.
///
/// The materials of every view can read it as `surface_lamps` in
/// `bevy_pbr::mesh_view_bindings`, if their shaders are built with
/// `SURFACE_LAMPS_ARE_USABLE`. There it is an array of `vec4<f32>`, and only
/// the application knows what the numbers mean.
///
/// At first the buffer has the size of one `vec4<f32>` and holds zeros. The
/// application puts its own buffer here, which needs
/// [`BufferUsages::STORAGE`]. The views use it from the same frame on, if that
/// happens before `RenderSystems::PrepareBindGroups`.
#[derive(Resource)]
pub struct SurfaceLamps {
    /// This is `None` when the device has fewer than
    /// [`SURFACE_LAMPS_STORAGE_BUFFER_COUNT`] storage buffers for each shader
    /// stage. The views then have no such binding.
    pub buffer: Option<Buffer>,
}

pub(crate) fn surface_lamps_are_usable(render_device: &RenderDevice) -> bool {
    render_device.limits().max_storage_buffers_per_shader_stage
        >= SURFACE_LAMPS_STORAGE_BUFFER_COUNT
}

pub fn init_surface_lamps(mut commands: Commands, render_device: Res<RenderDevice>) {
    let buffer = surface_lamps_are_usable(&render_device).then(|| {
        render_device.create_buffer(&BufferDescriptor {
            label: Some("surface_lamps_buffer"),
            size: SURFACE_LAMPS_MIN_SIZE.get(),
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        })
    });
    commands.insert_resource(SurfaceLamps { buffer });
}
