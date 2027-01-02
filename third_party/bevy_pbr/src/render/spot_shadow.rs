// OpenHero change: this whole file is new. Upstream keeps spot light shadow
// maps in layers of the directional shadow texture. Here they have their own
// texture, and the application can supply the projection of each light.

use bevy_camera::primitives::Frustum;
use bevy_ecs::prelude::*;
use bevy_light::{spot_light_clip_from_view, spot_light_world_from_view};
use bevy_math::{
    primitives::{HalfSpace, ViewFrustum},
    Mat4, UVec4, Vec4,
};
use bevy_render::{
    extract_resource::ExtractResource,
    render_resource::{
        BindingResource, BufferBindingType, BufferUsages, RawBufferVec, Texture, TextureAspect,
        TextureId, TextureViewDescriptor, TextureViewDimension,
    },
    renderer::{RenderDevice, RenderQueue},
    texture::DepthAttachment,
};
use bevy_transform::components::GlobalTransform;
use bytemuck::{Pod, Zeroable};
use core::num::NonZero;

use crate::ExtractedPointLight;

/// Slope scaled depth bias of the casters drawn for a spot light that has a
/// [`SpotLightShadowProjection`].
///
/// It is negative because depth is reversed, so it pushes casters away from
/// the light.
pub const SPOT_SHADOW_SLOPE_BIAS: f32 = -3.5;

/// How many shadow casting spot lights fit in the uniform buffer that is used
/// when too few storage buffers are available.
///
/// This must match the array size in `mesh_view_bindings.wgsl`.
pub(crate) const MAX_UNIFORM_SPOT_SHADOWS: usize = 128;
// Make sure that the uniform buffer doesn't overflow the maximum size of a UBO on WebGL 2.
const _: () = assert!(size_of::<GpuSpotShadowView>() * MAX_UNIFORM_SPOT_SHADOWS <= 16384);

/// How many storage buffers per shader stage must be available before the spot
/// shadow data goes in one.
///
/// The fragment stage already uses three for clustered lighting and one for
/// the meshes. This must match the check in `mesh_view_bindings.wgsl`.
pub(crate) const SPOT_SHADOW_STORAGE_BUFFER_COUNT: u32 = 6;

/// Controls the resolution of the [`SpotLight`](bevy_light::SpotLight) shadow
/// maps.
///
/// Changing it rebuilds the texture and every spot light shadow view.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpotLightShadowMap {
    /// The width and height, in texels, of one layer of the spot shadow
    /// texture. It is clamped to the largest 2D texture of the device.
    ///
    /// Defaults to `2048`.
    pub size: usize,
}

impl Default for SpotLightShadowMap {
    fn default() -> Self {
        Self { size: 2048 }
    }
}

/// How many layers the texture of the [`SpotLight`](bevy_light::SpotLight)
/// shadow maps has at least.
///
/// The texture is made again for every new number of layers, and all maps are
/// drawn again into the new one. An application that knows that shadows are
/// coming can ask for all layers at a time when nobody sees a long frame.
#[derive(Resource, ExtractResource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpotLightShadowLayers(pub usize);

/// The projection of the shadow map of a [`SpotLight`](bevy_light::SpotLight),
/// as an optional component beside it.
///
/// A spot light without this component gets a square map as wide as its cone,
/// in a whole layer, with the biases of the `SpotLight`. A spot light with this
/// component ignores those biases.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SpotLightShadowProjection {
    /// Rigid light-view transform. The view looks along its own -Z, and +Y is
    /// the top of the map.
    pub world_from_view: Mat4,
    /// Reverse Z projection (near = 1, far = 0) with a finite far plane, either
    /// perspective or orthographic.
    pub clip_from_view: Mat4,
    /// Whether `clip_from_view` is orthographic.
    pub orthographic: bool,
    /// Added to the reference depth, in the 0 to 1 depth of the map. A positive
    /// value moves the receiver toward the light, which gives less shadow.
    pub constant_bias: f32,
    /// If true, the map takes a whole layer of the texture. Otherwise it takes
    /// a quarter of a layer, which is half the width and half the height.
    pub large: bool,
}

/// The place of one spot light shadow map in the spot shadow texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpotShadowTile {
    /// The layer of the texture.
    pub(crate) layer: u32,
    /// The quarter of the layer, in reading order, or `None` for a whole layer.
    pub(crate) quarter: Option<u32>,
}

impl SpotShadowTile {
    /// The position (xy) and size (zw) of the tile in texels of its layer.
    pub(crate) fn rect(&self, layer_size: u32) -> UVec4 {
        match self.quarter {
            None => UVec4::new(0, 0, layer_size, layer_size),
            Some(quarter) => {
                let half = layer_size / 2;
                UVec4::new((quarter & 1) * half, (quarter >> 1) * half, half, half)
            }
        }
    }
}

/// Gives each shadow map a place, and returns the places and the number of
/// layers they use.
///
/// `large` says for each light, in order, whether it needs a whole layer. The
/// result depends on nothing else, so the same lights always get the same
/// places. The result is shorter than the input if the last lights don't fit.
pub(crate) fn pack_spot_shadow_tiles(
    large: impl Iterator<Item = bool>,
    max_layers: usize,
    max_tiles: usize,
) -> (Vec<SpotShadowTile>, usize) {
    let mut tiles = Vec::new();
    let mut layers = 0usize;
    // The layer that still has free quarters, and its next free quarter.
    let mut open_layer: Option<(u32, u32)> = None;

    for large in large.take(max_tiles) {
        if !large && let Some((layer, quarter)) = open_layer {
            tiles.push(SpotShadowTile {
                layer,
                quarter: Some(quarter),
            });
            open_layer = (quarter < 3).then_some((layer, quarter + 1));
            continue;
        }

        if layers >= max_layers {
            break;
        }
        let layer = layers as u32;
        layers += 1;
        if large {
            tiles.push(SpotShadowTile {
                layer,
                quarter: None,
            });
        } else {
            tiles.push(SpotShadowTile {
                layer,
                quarter: Some(0),
            });
            open_layer = Some((layer, 1));
        }
    }

    (tiles, layers)
}

/// Everything besides the light itself that a spot light shadow view was built
/// from.
///
/// This is placed on the view. The view is rebuilt when any of it changes.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SpotShadowSlot {
    pub(crate) texture: TextureId,
    pub(crate) layer_size: u32,
    pub(crate) tile: SpotShadowTile,
    pub(crate) projection: Option<SpotLightShadowProjection>,
}

/// The matrices with which one spot light shadow map is drawn and sampled.
pub(crate) struct SpotShadowCamera {
    pub(crate) world_from_view: GlobalTransform,
    pub(crate) clip_from_view: Mat4,
    pub(crate) clip_from_world: Mat4,
}

impl SpotShadowCamera {
    pub(crate) fn new(
        light: &ExtractedPointLight,
        projection: Option<&SpotLightShadowProjection>,
    ) -> Self {
        let (world_from_view, clip_from_view) = match projection {
            Some(projection) => (
                GlobalTransform::from(projection.world_from_view),
                projection.clip_from_view,
            ),
            None => {
                let angle = light
                    .spot_light_angles
                    .expect("only spot lights have a spot shadow map")
                    .1;
                (
                    spot_light_world_from_view(&light.transform).into(),
                    spot_light_clip_from_view(angle, light.shadow_map_near_z),
                )
            }
        };
        Self {
            world_from_view,
            clip_from_view,
            clip_from_world: clip_from_view * world_from_view.to_matrix().inverse(),
        }
    }

    /// The frustum of a supplied projection.
    ///
    /// The near plane of `ViewFrustum::from_clip_from_world` is made for a clip
    /// space that starts at -1. The exact one is set here, because an
    /// orthographic light would otherwise keep many casters behind it.
    pub(crate) fn frustum(&self) -> Frustum {
        let mut frustum = ViewFrustum::from_clip_from_world(&self.clip_from_world);
        frustum.half_spaces[ViewFrustum::NEAR_PLANE_IDX] =
            HalfSpace::new(self.clip_from_world.row(3) - self.clip_from_world.row(2));
        Frustum(frustum)
    }
}

/// The GPU data of one spot light shadow map.
///
/// NOTE: This must match `SpotShadowViewData` in `mesh_view_types.wgsl`.
#[derive(Copy, Clone, Default, Pod, Zeroable, Debug)]
#[repr(C)]
pub struct GpuSpotShadowView {
    pub(crate) clip_from_world: Mat4,
    /// Offset (xy) and scale (zw) from tile uv to layer uv.
    pub(crate) atlas: Vec4,
    /// 1 / tile width in texels, constant bias, layer, and 1 when the light has
    /// a [`SpotLightShadowProjection`].
    pub(crate) params: Vec4,
}

impl GpuSpotShadowView {
    pub(crate) fn new(camera: &SpotShadowCamera, slot: &SpotShadowSlot) -> Self {
        let rect = slot.tile.rect(slot.layer_size).as_vec4();
        Self {
            clip_from_world: camera.clip_from_world,
            atlas: rect / slot.layer_size as f32,
            params: Vec4::new(
                1.0 / rect.z,
                slot.projection
                    .map_or(0.0, |projection| projection.constant_bias),
                slot.tile.layer as f32,
                if slot.projection.is_some() { 1.0 } else { 0.0 },
            ),
        }
    }
}

/// The GPU buffer with one [`GpuSpotShadowView`] for each spot light shadow map.
#[derive(Resource)]
pub struct SpotShadowMeta {
    views: RawBufferVec<GpuSpotShadowView>,
    is_storage_buffer: bool,
}

pub fn init_spot_shadow_meta(mut commands: Commands, render_device: Res<RenderDevice>) {
    let is_storage_buffer = matches!(
        render_device.get_supported_read_only_binding_type(SPOT_SHADOW_STORAGE_BUFFER_COUNT),
        BufferBindingType::Storage { .. }
    );
    commands.insert_resource(SpotShadowMeta {
        views: RawBufferVec::new(if is_storage_buffer {
            BufferUsages::STORAGE
        } else {
            BufferUsages::UNIFORM
        }),
        is_storage_buffer,
    });
}

impl SpotShadowMeta {
    /// The largest number of shadow maps that the buffer can describe.
    pub(crate) fn max_views(&self) -> usize {
        if self.is_storage_buffer {
            usize::MAX
        } else {
            MAX_UNIFORM_SPOT_SHADOWS
        }
    }

    pub(crate) fn clear(&mut self) {
        self.views.clear();
    }

    pub(crate) fn push(&mut self, view: GpuSpotShadowView) {
        self.views.push(view);
    }

    pub(crate) fn write_buffer(
        &mut self,
        render_device: &RenderDevice,
        render_queue: &RenderQueue,
    ) {
        // The binding must be valid even without any spot light shadow map.
        let min_len = if self.is_storage_buffer {
            1
        } else {
            MAX_UNIFORM_SPOT_SHADOWS
        };
        while self.views.len() < min_len {
            self.views.push(GpuSpotShadowView::default());
        }
        self.views.write_buffer(render_device, render_queue);
    }

    pub fn binding(&self) -> Option<BindingResource<'_>> {
        self.views.binding()
    }

    pub(crate) fn min_size_binding(buffer_binding_type: BufferBindingType) -> NonZero<u64> {
        let len = match buffer_binding_type {
            BufferBindingType::Storage { .. } => 1,
            BufferBindingType::Uniform => MAX_UNIFORM_SPOT_SHADOWS,
        };
        NonZero::<u64>::new((size_of::<GpuSpotShadowView>() * len) as u64).unwrap()
    }
}

/// The depth attachment of each layer of the spot shadow texture.
///
/// All tiles of a layer share one attachment, so that only the first pass that
/// draws into the layer clears it. The attachments are kept between frames,
/// because views that didn't change keep their clone of the attachment.
#[derive(Default)]
pub struct SpotShadowAttachments {
    texture: Option<TextureId>,
    layers: Vec<DepthAttachment>,
    kept: KeptLayers,
}

/// How many frames the shadow texture keeps layers that no light uses.
const SPARE_LAYER_FRAMES: u32 = 300;

/// The number of layers that the shadow texture has. A new number means a new
/// texture, so the number grows at once and falls only after a while. A turn of
/// the camera would otherwise make a new texture again and again.
#[derive(Default)]
struct KeptLayers {
    count: usize,
    /// The most layers used since the spare time began.
    peak: usize,
    spare_frames: u32,
}

impl KeptLayers {
    fn update(&mut self, needed: usize) -> usize {
        if needed >= self.count {
            *self = Self {
                count: needed,
                ..Default::default()
            };
            return needed;
        }
        self.peak = self.peak.max(needed);
        self.spare_frames += 1;
        if self.spare_frames >= SPARE_LAYER_FRAMES {
            *self = Self {
                count: self.peak,
                ..Default::default()
            };
        }
        self.count
    }
}

impl SpotShadowAttachments {
    /// How many layers the texture of this frame has when the lights need
    /// `needed` of them.
    pub(crate) fn layers_to_keep(&mut self, needed: usize) -> usize {
        self.kept.update(needed)
    }

    /// Makes the attachments match the texture of this frame, and marks every
    /// layer to be cleared at its first use.
    pub(crate) fn prepare_for_new_frame(&mut self, texture: &Texture, layer_count: usize) {
        if self.texture != Some(texture.id()) || self.layers.len() != layer_count {
            self.texture = Some(texture.id());
            self.layers.clear();
            self.layers.extend((0..layer_count as u32).map(|layer| {
                DepthAttachment::new(
                    texture.create_view(&TextureViewDescriptor {
                        label: Some("spot_light_shadow_map_texture_view"),
                        format: None,
                        dimension: Some(TextureViewDimension::D2),
                        usage: None,
                        aspect: TextureAspect::All,
                        base_mip_level: 0,
                        mip_level_count: None,
                        base_array_layer: layer,
                        array_layer_count: Some(1u32),
                    }),
                    Some(0.0),
                )
            }));
        }
        for attachment in &self.layers {
            attachment.prepare_for_new_frame();
        }
    }

    pub(crate) fn layer(&self, layer: u32) -> DepthAttachment {
        self.layers[layer as usize].clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(layer: u32, quarter: Option<u32>) -> SpotShadowTile {
        SpotShadowTile { layer, quarter }
    }

    #[test]
    fn spare_layers_stay_for_a_while() {
        let mut kept = KeptLayers::default();
        assert_eq!(kept.update(0), 0);
        assert_eq!(kept.update(5), 5);
        assert_eq!(kept.update(7), 7);
        for frame in 1..SPARE_LAYER_FRAMES {
            // A short need for 6 layers counts as well.
            let needed = if frame == 10 { 6 } else { 3 };
            assert_eq!(kept.update(needed), 7);
        }
        assert_eq!(kept.update(3), 6);
        for _ in 1..SPARE_LAYER_FRAMES {
            assert_eq!(kept.update(0), 6);
        }
        assert_eq!(kept.update(0), 0);
    }

    #[test]
    fn small_maps_share_layers_around_large_ones() {
        let large = [false, true, false, false, false, false];
        let (tiles, layers) = pack_spot_shadow_tiles(large.into_iter(), 16, usize::MAX);
        assert_eq!(layers, 3);
        assert_eq!(
            tiles,
            vec![
                tile(0, Some(0)),
                tile(1, None),
                tile(0, Some(1)),
                tile(0, Some(2)),
                tile(0, Some(3)),
                tile(2, Some(0)),
            ]
        );
    }

    #[test]
    fn the_last_maps_are_dropped_when_the_layers_run_out() {
        let large = [true, false, true, false];
        let (tiles, layers) = pack_spot_shadow_tiles(large.into_iter(), 2, usize::MAX);
        assert_eq!(layers, 2);
        assert_eq!(tiles, vec![tile(0, None), tile(1, Some(0))]);

        let (tiles, layers) = pack_spot_shadow_tiles([false; 9].into_iter(), 16, 5);
        assert_eq!((tiles.len(), layers), (5, 2));
    }

    #[test]
    fn quarters_cover_the_layer_without_overlap() {
        let rects = [0, 1, 2, 3].map(|quarter| tile(0, Some(quarter)).rect(4096));
        assert_eq!(
            rects,
            [
                UVec4::new(0, 0, 2048, 2048),
                UVec4::new(2048, 0, 2048, 2048),
                UVec4::new(0, 2048, 2048, 2048),
                UVec4::new(2048, 2048, 2048, 2048),
            ]
        );
        assert_eq!(tile(3, None).rect(4096), UVec4::new(0, 0, 4096, 4096));
    }

    #[test]
    fn frustum_keeps_only_the_supplied_depth_range() {
        // An orthographic reverse Z projection from 1 to 11 metres.
        let camera = SpotShadowCamera {
            world_from_view: GlobalTransform::IDENTITY,
            clip_from_view: Mat4::IDENTITY,
            clip_from_world: Mat4::orthographic_rh(-2.0, 2.0, -3.0, 3.0, 11.0, 1.0),
        };
        let frustum = camera.frustum();
        let inside = |x: f32, y: f32, z: f32| {
            frustum
                .half_spaces
                .iter()
                .all(|plane| plane.normal_d().dot(Vec4::new(x, y, z, 1.0)) >= 0.0)
        };
        assert!(inside(0.0, 0.0, -5.0));
        assert!(inside(1.9, -2.9, -10.9));
        assert!(!inside(0.0, 0.0, -0.5));
        assert!(!inside(0.0, 0.0, 5.0));
        assert!(!inside(0.0, 0.0, -11.5));
        assert!(!inside(2.5, 0.0, -5.0));
    }
}
