//! Toroidal GPU terrain ClipMap baker replacing per-pixel 16-layer terrain
//! splatting with pre-baked concentric ClipMap rings centered on the camera.

use std::collections::{HashSet, VecDeque};

use bevy::asset::{AssetId, RenderAssetUsages, embedded_asset, load_embedded_asset};
use bevy::camera::primitives::Aabb;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d_array, texture_storage_2d_array, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId,
    ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, PipelineCache,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, StorageTextureAccess,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use super::{TerrainSplatMaterial, TerrainSplatUniform};

/// Number of concentric toroidal ClipMap rings.
pub const CLIPMAP_RINGS: usize = 4;
/// Resolution (in texels) of each ClipMap ring along X and Z.
pub const CLIPMAP_SIZE: u32 = 1024;
/// World-space extent (in metres) covered by each concentric ClipMap ring.
pub const RING_EXTENTS_M: [f32; CLIPMAP_RINGS] = [64.0, 128.0, 256.0, 512.0];
/// Quantization step (in texels) for ClipMap ring recentering so small camera
/// movements do not trigger per-frame compute bakes.
pub const CLIPMAP_SNAP_TEXELS: i32 = 16;
/// Maximum ClipMap texels baked per frame across all pending dispatches.
pub const MAX_BAKE_TEXELS_PER_FRAME: i64 = 256 * 1024;
/// Maximum compute dispatches drained per frame.
pub const MAX_BAKE_DISPATCHES_PER_FRAME: usize = 16;
/// Maximum width or height (in texels) of a single ClipMap bake dispatch so
/// large dirty regions can be spread across frames within `MAX_BAKE_TEXELS_PER_FRAME`.
pub const MAX_BAKE_TILE_SIDE: i32 = 256;

/// Subdivides `rect` into tiles of at most `MAX_BAKE_TILE_SIDE x MAX_BAKE_TILE_SIDE`
/// texels and appends them to `pending`.
fn push_subdivided_dispatches(
    pending: &mut VecDeque<BakeDispatch>,
    template: BakeDispatch,
    rect: DirtyRect,
) {
    let mut y = rect.y;
    let y_end = rect.y + rect.h;
    while y < y_end {
        let h = (y_end - y).min(MAX_BAKE_TILE_SIDE);
        let mut x = rect.x;
        let x_end = rect.x + rect.w;
        while x < x_end {
            let w = (x_end - x).min(MAX_BAKE_TILE_SIDE);
            let mut d = template.clone();
            d.rect = DirtyRect { x, y, w, h };
            pending.push_back(d);
            x += w;
        }
        y += h;
    }
}

/// Snaps a camera XZ position to `CLIPMAP_SNAP_TEXELS` increments for a ring.
pub fn snap_ring_center(cam_xz: Vec2, texel_m: f32) -> IVec2 {
    let tx = (cam_xz.x / texel_m).floor() as i32;
    let ty = (cam_xz.y / texel_m).floor() as i32;
    IVec2::new(
        tx.div_euclid(CLIPMAP_SNAP_TEXELS) * CLIPMAP_SNAP_TEXELS,
        ty.div_euclid(CLIPMAP_SNAP_TEXELS) * CLIPMAP_SNAP_TEXELS,
    )
}

/// Drains pending ClipMap bake dispatches up to `max_texels` and `max_dispatches`,
/// always emitting at least one dispatch when `pending` is non-empty.
fn drain_budgeted_dispatches(
    pending: &mut VecDeque<BakeDispatch>,
    out: &mut Vec<BakeDispatch>,
    max_texels: i64,
    max_dispatches: usize,
) {
    out.clear();
    let mut baked_texels = 0i64;
    while let Some(front) = pending.front() {
        let rect_texels = i64::from(front.rect.w.max(0)) * i64::from(front.rect.h.max(0));
        if !out.is_empty()
            && (out.len() >= max_dispatches || baked_texels + rect_texels > max_texels)
        {
            break;
        }
        let d = pending.pop_front().unwrap();
        baked_texels += rect_texels;
        out.push(d);
    }
}

/// A rectangular region of world texels to bake for a given ClipMap ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Computes the toroidal dirty texel rectangles when a ClipMap ring's snapped
/// center moves from `prev_center` to `new_center`. Returns `None` if nothing
/// moved, or up to 2 non-overlapping rectangles covering the newly exposed
/// border strips (or the full ring on first frame / teleport).
pub fn compute_dirty_rects(
    prev_center: Option<IVec2>,
    new_center: IVec2,
    clip_size: i32,
) -> Vec<DirtyRect> {
    let half = clip_size / 2;
    let min_x = new_center.x - half;
    let min_y = new_center.y - half;

    let Some(prev) = prev_center else {
        return vec![DirtyRect {
            x: min_x,
            y: min_y,
            w: clip_size,
            h: clip_size,
        }];
    };

    let dx = new_center.x - prev.x;
    let dy = new_center.y - prev.y;
    if dx == 0 && dy == 0 {
        return Vec::new();
    }
    if dx.abs() >= clip_size || dy.abs() >= clip_size {
        return vec![DirtyRect {
            x: min_x,
            y: min_y,
            w: clip_size,
            h: clip_size,
        }];
    }

    let mut rects = Vec::with_capacity(2);
    if dx != 0 {
        let w = dx.abs();
        let x = if dx > 0 {
            min_x + clip_size - w
        } else {
            min_x
        };
        rects.push(DirtyRect {
            x,
            y: min_y,
            w,
            h: clip_size,
        });
    }
    if dy != 0 {
        let h = dy.abs();
        let y = if dy > 0 {
            min_y + clip_size - h
        } else {
            min_y
        };
        // Exclude the corner already covered by the X strip.
        let x_skip = dx.abs();
        let w = clip_size - x_skip;
        if w > 0 {
            let x = if dx > 0 { min_x } else { min_x + x_skip };
            rects.push(DirtyRect { x, y, w, h });
        }
    }
    rects
}

/// World-space XZ bounds `(min_x, min_z, inv_size_x, inv_size_z)` of a terrain tile.
#[derive(Clone, Copy, Debug)]
pub struct TileWorldBounds {
    pub min_xz: Vec2,
    pub max_xz: Vec2,
    pub inv_size_xz: Vec2,
}

impl TileWorldBounds {
    /// Intersects a world-texel `DirtyRect` with this tile's world XZ bounds,
    /// returning the sub-rect of world texels that overlap the tile.
    pub fn intersect_rect(&self, rect: DirtyRect, texel_m: f32) -> Option<DirtyRect> {
        let t_min_x = (self.min_xz.x / texel_m).floor() as i32;
        let t_min_y = (self.min_xz.y / texel_m).floor() as i32;
        let t_max_x = (self.max_xz.x / texel_m).ceil() as i32;
        let t_max_y = (self.max_xz.y / texel_m).ceil() as i32;

        let x0 = rect.x.max(t_min_x);
        let y0 = rect.y.max(t_min_y);
        let x1 = (rect.x + rect.w).min(t_max_x);
        let y1 = (rect.y + rect.h).min(t_max_y);
        if x1 <= x0 || y1 <= y0 {
            None
        } else {
            Some(DirtyRect {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        }
    }
}

#[derive(Clone)]
struct BakeDispatch {
    ring: usize,
    texel_m: f32,
    rect: DirtyRect,
    tile_bounds: TileWorldBounds,
    uniform: TerrainSplatUniform,
    layers: AssetId<Image>,
    weights: AssetId<Image>,
    gloss_layers: AssetId<Image>,
    normal_layers: AssetId<Image>,
}

/// Shared toroidal ClipMap textures and dirty-region state.
#[derive(Resource, Clone)]
pub struct TerrainClipMap {
    pub clip_diffuse: Handle<Image>,
    pub clip_normal: Handle<Image>,
    pub clip_gloss: Handle<Image>,
    pub clip_params: Handle<Image>,
    pub enabled: bool,
    ring_centers: [Option<IVec2>; CLIPMAP_RINGS],
    known_tile_entities: HashSet<Entity>,
    pending_dispatches: VecDeque<BakeDispatch>,
    dispatches: Vec<BakeDispatch>,
}

#[derive(Resource, Clone, Default)]
struct ExtractedClipMap {
    clip_diffuse: Handle<Image>,
    clip_normal: Handle<Image>,
    clip_gloss: Handle<Image>,
    dispatches: Vec<BakeDispatch>,
}

impl ExtractResource for ExtractedClipMap {
    type Source = TerrainClipMap;

    fn extract_resource(source: &Self::Source) -> Self {
        Self {
            clip_diffuse: source.clip_diffuse.clone(),
            clip_normal: source.clip_normal.clone(),
            clip_gloss: source.clip_gloss.clone(),
            dispatches: source.dispatches.clone(),
        }
    }
}

impl FromWorld for TerrainClipMap {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let clip_diffuse = images.add(make_clipmap_array(TextureFormat::Rgba16Float));
        let clip_normal = images.add(make_clipmap_array(TextureFormat::Rgba8Unorm));
        let clip_gloss = images.add(make_clipmap_array(TextureFormat::Rgba8Unorm));
        let clip_params = images.add(make_params_image());
        Self {
            clip_diffuse,
            clip_normal,
            clip_gloss,
            clip_params,
            enabled: false,
            ring_centers: [None; CLIPMAP_RINGS],
            known_tile_entities: HashSet::new(),
            pending_dispatches: VecDeque::new(),
            dispatches: Vec::new(),
        }
    }
}

fn make_clipmap_array(format: TextureFormat) -> Image {
    let mut img = Image::new_fill(
        Extent3d {
            width: CLIPMAP_SIZE,
            height: CLIPMAP_SIZE,
            depth_or_array_layers: CLIPMAP_RINGS as u32,
        },
        TextureDimension::D2,
        &[0u8; 8],
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_DST;
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    img
}

fn make_params_image() -> Image {
    let mut data = vec![0u8; 2 * 16];
    for (i, &ext) in RING_EXTENTS_M.iter().enumerate() {
        let off = 16 + i * 4;
        data[off..off + 4].copy_from_slice(&ext.to_le_bytes());
    }
    Image::new(
        Extent3d {
            width: 2,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba32Float,
        RenderAssetUsages::default(),
    )
}

fn aabb_xz_bounds(aabb: &Aabb, world_xf: &GlobalTransform) -> TileWorldBounds {
    let min = world_xf.transform_point(Vec3::from(aabb.min()));
    let max = world_xf.transform_point(Vec3::from(aabb.max()));
    let min_xz = Vec2::new(min.x.min(max.x), min.z.min(max.z));
    let max_xz = Vec2::new(min.x.max(max.x), min.z.max(max.z));
    let size = (max_xz - min_xz).max(Vec2::splat(0.01));
    TileWorldBounds {
        min_xz,
        max_xz,
        inv_size_xz: Vec2::new(1.0 / size.x, 1.0 / size.y),
    }
}

/// Tracks camera movement and active terrain tiles, scheduling toroidal
/// ClipMap compute dispatches for newly exposed regions.
#[allow(clippy::too_many_arguments)]
fn update_terrain_clipmap(
    mut clipmap: ResMut<TerrainClipMap>,
    cameras: Query<(&GlobalTransform, Has<crate::MainCamera>), With<Camera3d>>,
    tiles: Query<(Entity, &Aabb, &MeshMaterial3d<TerrainSplatMaterial>, &GlobalTransform)>,
    splat_mats: Res<Assets<TerrainSplatMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    clipmap.dispatches.clear();
    let cam_pos = cameras
        .iter()
        .find(|(_, main)| *main)
        .or_else(|| cameras.iter().next())
        .map(|(xf, _)| xf.translation());
    let Some(cam_pos) = cam_pos else {
        return;
    };
    let cam_xz = Vec2::new(cam_pos.x, cam_pos.z);

    let tile_count = tiles.iter().len();
    if tile_count == 0 {
        clipmap.enabled = false;
        clipmap.ring_centers = [None; CLIPMAP_RINGS];
        clipmap.known_tile_entities.clear();
        clipmap.pending_dispatches.clear();
        return;
    }
    clipmap.enabled = true;

    if let Some(mut params_img) = images.get_mut(&clipmap.clip_params) {
        let data = params_img.data.get_or_insert_with(|| vec![0u8; 32]);
        if data.len() < 32 {
            data.resize(32, 0);
        }
        let header = [cam_xz.x, cam_xz.y, 1.0f32, CLIPMAP_SIZE as f32];
        for (i, &f) in header.iter().enumerate() {
            data[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
    }

    let mut tile_list = Vec::with_capacity(tile_count);
    let mut new_tile_list = Vec::new();
    let mut live_entities = HashSet::with_capacity(tile_count);
    for (tile_entity, aabb, mat_h, gt) in &tiles {
        let Some(mat) = splat_mats.get(&mat_h.0) else {
            continue;
        };
        live_entities.insert(tile_entity);
        let bounds = aabb_xz_bounds(aabb, gt);
        if !clipmap.known_tile_entities.contains(&tile_entity) {
            new_tile_list.push((bounds, mat));
        }
        tile_list.push((bounds, mat));
    }
    clipmap.known_tile_entities = live_entities;

    let half = CLIPMAP_SIZE as i32 / 2;
    for ring in 0..CLIPMAP_RINGS {
        let texel_m = RING_EXTENTS_M[ring] / CLIPMAP_SIZE as f32;
        let new_center = snap_ring_center(cam_xz, texel_m);
        let prev_center = clipmap.ring_centers[ring];
        let rects = compute_dirty_rects(prev_center, new_center, CLIPMAP_SIZE as i32);
        clipmap.ring_centers[ring] = Some(new_center);

        for rect in rects {
            for &(bounds, mat) in &tile_list {
                if let Some(sub_rect) = bounds.intersect_rect(rect, texel_m) {
                    let ext = &mat.extension.0;
                    push_subdivided_dispatches(
                        &mut clipmap.pending_dispatches,
                        BakeDispatch {
                            ring,
                            texel_m,
                            rect: sub_rect,
                            tile_bounds: bounds,
                            uniform: ext.uniform,
                            layers: ext.layers.id(),
                            weights: ext.weights.id(),
                            gloss_layers: ext.gloss_layers.id(),
                            normal_layers: ext.normal_layers.id(),
                        },
                        sub_rect,
                    );
                }
            }
        }

        // Only bake newly streamed tiles across already-initialized rings instead
        // of invalidating all 4 full ClipMap rings for existing tiles.
        if prev_center.is_some() && !new_tile_list.is_empty() {
            let full_ring = DirtyRect {
                x: new_center.x - half,
                y: new_center.y - half,
                w: CLIPMAP_SIZE as i32,
                h: CLIPMAP_SIZE as i32,
            };
            for &(bounds, mat) in &new_tile_list {
                if let Some(sub_rect) = bounds.intersect_rect(full_ring, texel_m) {
                    let ext = &mat.extension.0;
                    push_subdivided_dispatches(
                        &mut clipmap.pending_dispatches,
                        BakeDispatch {
                            ring,
                            texel_m,
                            rect: sub_rect,
                            tile_bounds: bounds,
                            uniform: ext.uniform,
                            layers: ext.layers.id(),
                            weights: ext.weights.id(),
                            gloss_layers: ext.gloss_layers.id(),
                            normal_layers: ext.normal_layers.id(),
                        },
                        sub_rect,
                    );
                }
            }
        }
    }

    let TerrainClipMap {
        pending_dispatches,
        dispatches,
        ..
    } = &mut *clipmap;
    drain_budgeted_dispatches(
        pending_dispatches,
        dispatches,
        MAX_BAKE_TEXELS_PER_FRAME,
        MAX_BAKE_DISPATCHES_PER_FRAME,
    );
}

#[derive(ShaderType, Clone, Copy)]
struct ClipMapBakeUniform {
    layer: [IVec4; 4],
    scale: [Vec4; 4],
    weights_size: Vec4,
    tile_bounds: Vec4,
    dirty_rect: IVec4,
    ring_info: Vec4,
}

#[derive(Resource)]
struct TerrainClipMapPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    sampler: Sampler,
    weight_sampler: Sampler,
}

fn init_clipmap_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    asset_server: Res<AssetServer>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "terrain_clipmap_bake_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<ClipMapBakeUniform>(false),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                texture_storage_2d_array(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly),
                texture_storage_2d_array(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let shader = load_embedded_asset!(asset_server.as_ref(), "terrain_clipmap_bake.wgsl");
    let pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("terrain_clipmap_bake_pipeline".into()),
        layout: vec![layout.clone()],
        shader,
        entry_point: Some("main".into()),
        ..default()
    });
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("terrain_clipmap_bake_sampler"),
        address_mode_u: bevy::render::render_resource::AddressMode::Repeat,
        address_mode_v: bevy::render::render_resource::AddressMode::Repeat,
        mag_filter: bevy::render::render_resource::FilterMode::Linear,
        min_filter: bevy::render::render_resource::FilterMode::Linear,
        mipmap_filter: bevy::render::render_resource::MipmapFilterMode::Linear,
        ..default()
    });
    let weight_sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("terrain_clipmap_weight_sampler"),
        address_mode_u: bevy::render::render_resource::AddressMode::ClampToEdge,
        address_mode_v: bevy::render::render_resource::AddressMode::ClampToEdge,
        mag_filter: bevy::render::render_resource::FilterMode::Linear,
        min_filter: bevy::render::render_resource::FilterMode::Linear,
        ..default()
    });
    commands.insert_resource(TerrainClipMapPipeline {
        layout,
        pipeline,
        sampler,
        weight_sampler,
    });
}

fn run_clipmap_bake(
    extracted: Res<ExtractedClipMap>,
    pipeline_res: Option<Res<TerrainClipMapPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    if extracted.dispatches.is_empty() {
        return;
    }
    let Some(pipeline_res) = pipeline_res else {
        return;
    };
    let Some(compute_pipeline) = pipeline_cache.get_compute_pipeline(pipeline_res.pipeline) else {
        return;
    };
    let (Some(clip_diff), Some(clip_norm), Some(clip_gloss)) = (
        gpu_images.get(&extracted.clip_diffuse),
        gpu_images.get(&extracted.clip_normal),
        gpu_images.get(&extracted.clip_gloss),
    ) else {
        return;
    };

    let bgl = pipeline_cache.get_bind_group_layout(&pipeline_res.layout);
    let mut encoder = render_device.create_command_encoder(&Default::default());
    for d in &extracted.dispatches {
        let (Some(layers), Some(weights), Some(gloss), Some(normals)) = (
            gpu_images.get(d.layers),
            gpu_images.get(d.weights),
            gpu_images.get(d.gloss_layers),
            gpu_images.get(d.normal_layers),
        ) else {
            continue;
        };
        let uniform = ClipMapBakeUniform {
            layer: d.uniform.layer,
            scale: d.uniform.scale,
            weights_size: d.uniform.weights_size,
            tile_bounds: Vec4::new(
                d.tile_bounds.min_xz.x,
                d.tile_bounds.min_xz.y,
                d.tile_bounds.inv_size_xz.x,
                d.tile_bounds.inv_size_xz.y,
            ),
            dirty_rect: IVec4::new(d.rect.x, d.rect.y, d.rect.w, d.rect.h),
            ring_info: Vec4::new(d.ring as f32, d.texel_m, CLIPMAP_SIZE as f32, 0.0),
        };
        let mut uniform_buf = bevy::render::render_resource::UniformBuffer::from(uniform);
        uniform_buf.write_buffer(&render_device, &render_queue);
        let Some(uniform_binding) = uniform_buf.binding() else {
            continue;
        };
        let bind_group = render_device.create_bind_group(
            "terrain_clipmap_bake_bg",
            &bgl,
            &BindGroupEntries::sequential((
                uniform_binding,
                &layers.texture_view,
                &pipeline_res.sampler,
                &weights.texture_view,
                &pipeline_res.weight_sampler,
                &gloss.texture_view,
                &pipeline_res.sampler,
                &normals.texture_view,
                &pipeline_res.sampler,
                &clip_diff.texture_view,
                &clip_norm.texture_view,
                &clip_gloss.texture_view,
            )),
        );
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
            label: Some("terrain_clipmap_bake"),
            ..default()
        });
        pass.set_pipeline(compute_pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups((d.rect.w as u32).div_ceil(8), (d.rect.h as u32).div_ceil(8), 1);
    }
    render_queue.submit([encoder.finish()]);
}

/// Registers [`TerrainClipMap`] and the toroidal GPU ClipMap bake pass.
pub struct TerrainClipMapPlugin;

impl Plugin for TerrainClipMapPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain_clipmap_bake.wgsl");
        app.init_resource::<TerrainClipMap>()
            .add_plugins(ExtractResourcePlugin::<ExtractedClipMap>::default())
            .add_systems(PostUpdate, update_terrain_clipmap);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_clipmap_pipeline)
            .add_systems(
                Render,
                run_clipmap_bake
                    .after(RenderSystems::PrepareAssets)
                    .before(RenderSystems::Render),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_rects_cover_full_ring_on_first_frame_and_teleport() {
        let full = compute_dirty_rects(None, IVec2::new(10, -20), 1024);
        assert_eq!(
            full,
            vec![DirtyRect {
                x: 10 - 512,
                y: -20 - 512,
                w: 1024,
                h: 1024
            }]
        );
        let tele = compute_dirty_rects(Some(IVec2::ZERO), IVec2::new(2000, 0), 1024);
        assert_eq!(tele.len(), 1);
        assert_eq!(tele[0].w, 1024);
        assert_eq!(tele[0].h, 1024);
    }

    #[test]
    fn dirty_rects_produce_non_overlapping_l_strips_on_diagonal_move() {
        let rects = compute_dirty_rects(Some(IVec2::new(0, 0)), IVec2::new(4, -3), 1024);
        assert_eq!(rects.len(), 2);
        let area: i32 = rects.iter().map(|r| r.w * r.h).sum();
        assert_eq!(area, 4 * 1024 + 3 * (1024 - 4));
    }

    #[test]
    fn tile_intersection_clips_dirty_rect_to_tile_bounds() {
        let bounds = TileWorldBounds {
            min_xz: Vec2::new(0.0, 0.0),
            max_xz: Vec2::new(64.0, 64.0),
            inv_size_xz: Vec2::splat(1.0 / 64.0),
        };
        let rect = DirtyRect {
            x: -50,
            y: 10,
            w: 100,
            h: 40,
        };
        let clipped = bounds.intersect_rect(rect, 1.0).expect("overlaps");
        assert_eq!(
            clipped,
            DirtyRect {
                x: 0,
                y: 10,
                w: 50,
                h: 40
            }
        );
        let outside = DirtyRect {
            x: -100,
            y: -100,
            w: 50,
            h: 50,
        };
        assert!(bounds.intersect_rect(outside, 1.0).is_none());
    }

    #[test]
    fn snap_ring_center_quantizes_and_drain_budget_caps_per_frame() {
        let texel_m = 64.0 / 1024.0;
        let a = snap_ring_center(Vec2::new(0.1, 0.2), texel_m);
        let b = snap_ring_center(Vec2::new(0.9, 0.8), texel_m);
        assert_eq!(a, b, "sub-1m movement must not recenter Ring 0");
        let neg = snap_ring_center(Vec2::new(-0.1, -0.1), texel_m);
        assert_eq!(neg, IVec2::splat(-CLIPMAP_SNAP_TEXELS));

        let dummy = |ring: usize, w: i32, h: i32| BakeDispatch {
            ring,
            texel_m: 1.0,
            rect: DirtyRect { x: 0, y: 0, w, h },
            tile_bounds: TileWorldBounds {
                min_xz: Vec2::ZERO,
                max_xz: Vec2::ONE,
                inv_size_xz: Vec2::ONE,
            },
            uniform: TerrainSplatUniform::default(),
            layers: AssetId::default(),
            weights: AssetId::default(),
            gloss_layers: AssetId::default(),
            normal_layers: AssetId::default(),
        };
        let mut pending = VecDeque::from([
            dummy(0, 512, 512),
            dummy(1, 512, 512),
            dummy(2, 512, 512),
        ]);
        let mut out = Vec::new();
        drain_budgeted_dispatches(&mut pending, &mut out, MAX_BAKE_TEXELS_PER_FRAME, 16);
        assert_eq!(out.len(), 1, "first 512x512 dispatch fills 256k texel budget");
        assert_eq!(pending.len(), 2, "remaining rings defer to subsequent frames");

        drain_budgeted_dispatches(&mut pending, &mut out, MAX_BAKE_TEXELS_PER_FRAME, 16);
        assert_eq!(out.len(), 1);
        assert_eq!(pending.len(), 1);

        let mut tiled = VecDeque::new();
        push_subdivided_dispatches(
            &mut tiled,
            dummy(0, 1024, 1024),
            DirtyRect {
                x: -512,
                y: -512,
                w: 1024,
                h: 1024,
            },
        );
        assert_eq!(tiled.len(), 16, "1024x1024 must subdivide into 16 256x256 tiles");
        assert!(tiled.iter().all(|d| d.rect.w == 256 && d.rect.h == 256));
        for frame in 0..4 {
            drain_budgeted_dispatches(
                &mut tiled,
                &mut out,
                MAX_BAKE_TEXELS_PER_FRAME,
                MAX_BAKE_DISPATCHES_PER_FRAME,
            );
            assert_eq!(out.len(), 4, "frame {frame} drains 4 256x256 tiles (256k texels)");
        }
        assert!(tiled.is_empty());
    }
}
