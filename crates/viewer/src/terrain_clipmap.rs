//! Toroidal GPU terrain ClipMap baker replacing per-pixel 16-layer terrain
//! splatting with pre-baked concentric ClipMap rings centered on the camera.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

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
    ComputePassDescriptor, ComputePipelineDescriptor, Extent3d, PipelineCache, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, StorageTextureAccess,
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
/// Number of mip levels generated per ClipMap ring to prevent grazing shimmer.
pub const CLIPMAP_MIPS: u32 = 4;
/// Minimum camera distance (in metres) at which the ClipMap is sampled;
/// closer terrain uses direct splatting for full native texel sharpness.
pub const CLIPMAP_NEAR_DIST_M: f32 = 16.0;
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

impl DirtyRect {
    /// Returns the intersection of `self` and `other`, or `None` if disjoint.
    pub fn intersect(self, other: DirtyRect) -> Option<DirtyRect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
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

    /// Returns `self` with `cut` removed, split into up to 4 disjoint rectangles.
    pub fn subtract(self, cut: DirtyRect) -> Vec<DirtyRect> {
        let Some(c) = self.intersect(cut) else {
            return vec![self];
        };
        let mut out = Vec::with_capacity(4);
        if self.y < c.y {
            out.push(DirtyRect {
                x: self.x,
                y: self.y,
                w: self.w,
                h: c.y - self.y,
            });
        }
        let self_y1 = self.y + self.h;
        let c_y1 = c.y + c.h;
        if self_y1 > c_y1 {
            out.push(DirtyRect {
                x: self.x,
                y: c_y1,
                w: self.w,
                h: self_y1 - c_y1,
            });
        }
        if self.x < c.x {
            out.push(DirtyRect {
                x: self.x,
                y: c.y,
                w: c.x - self.x,
                h: c.h,
            });
        }
        let self_x1 = self.x + self.w;
        let c_x1 = c.x + c.w;
        if self_x1 > c_x1 {
            out.push(DirtyRect {
                x: c_x1,
                y: c.y,
                w: self_x1 - c_x1,
                h: c.h,
            });
        }
        out
    }

    fn try_merge(self, other: DirtyRect) -> Option<DirtyRect> {
        if self.x == other.x && self.w == other.w {
            let y0 = self.y.min(other.y);
            let y1 = (self.y + self.h).max(other.y + other.h);
            if self.y + self.h >= other.y && other.y + other.h >= self.y {
                return Some(DirtyRect {
                    x: self.x,
                    y: y0,
                    w: self.w,
                    h: y1 - y0,
                });
            }
        }
        if self.y == other.y && self.h == other.h {
            let x0 = self.x.min(other.x);
            let x1 = (self.x + self.w).max(other.x + other.w);
            if self.x + self.w >= other.x && other.x + other.w >= self.x {
                return Some(DirtyRect {
                    x: x0,
                    y: self.y,
                    w: x1 - x0,
                    h: self.h,
                });
            }
        }
        None
    }
}

fn merge_valid_rect(rects: &mut Vec<DirtyRect>, new_rect: DirtyRect) {
    if new_rect.w <= 0 || new_rect.h <= 0 {
        return;
    }
    rects.push(new_rect);
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                if let Some(combined) = rects[i].try_merge(rects[j]) {
                    rects[i] = combined;
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
}

fn subtract_valid_rect(rects: &mut Vec<DirtyRect>, cut: DirtyRect) {
    let mut next = Vec::with_capacity(rects.len());
    for r in rects.drain(..) {
        next.extend(r.subtract(cut));
    }
    *rects = next;
}

fn clip_valid_rects(rects: &mut Vec<DirtyRect>, bounds: DirtyRect) {
    let mut next = Vec::with_capacity(rects.len());
    for r in rects.drain(..) {
        if let Some(clipped) = r.intersect(bounds) {
            next.push(clipped);
        }
    }
    *rects = next;
}

fn largest_valid_rect(rects: &[DirtyRect]) -> Option<DirtyRect> {
    rects
        .iter()
        .copied()
        .max_by_key(|r| i64::from(r.w.max(0)) * i64::from(r.h.max(0)))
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
        let x = if dx > 0 { min_x + clip_size - w } else { min_x };
        rects.push(DirtyRect {
            x,
            y: min_y,
            w,
            h: clip_size,
        });
    }
    if dy != 0 {
        let h = dy.abs();
        let y = if dy > 0 { min_y + clip_size - h } else { min_y };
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
    id: u64,
    /// The terrain tile this bake reads from.
    tile: Entity,
    generation: u64,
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

#[derive(Clone, Copy, Debug)]
struct CompletedBake {
    id: u64,
    generation: u64,
    ring: usize,
    rect: DirtyRect,
}

#[derive(Default)]
struct BakeFeedback {
    completed: Vec<CompletedBake>,
    requeue: Vec<u64>,
}

/// Shared toroidal ClipMap textures and dirty-region state.
#[derive(Resource, Clone)]
pub struct TerrainClipMap {
    pub clip_diffuse: Handle<Image>,
    pub clip_normal: Handle<Image>,
    pub clip_gloss: Handle<Image>,
    pub clip_params: Handle<Image>,
    pub enabled: bool,
    generation: u64,
    next_dispatch_id: u64,
    prev_cam_xz: Option<Vec2>,
    ring_centers: [Option<IVec2>; CLIPMAP_RINGS],
    valid_rects: [Vec<DirtyRect>; CLIPMAP_RINGS],
    known_tile_entities: HashSet<Entity>,
    pending_dispatches: VecDeque<BakeDispatch>,
    in_flight: Vec<BakeDispatch>,
    dispatches: Vec<BakeDispatch>,
    feedback: Arc<Mutex<BakeFeedback>>,
}

#[derive(Resource, Clone, Default)]
struct ExtractedClipMap {
    clip_diffuse: Handle<Image>,
    clip_normal: Handle<Image>,
    clip_gloss: Handle<Image>,
    dispatches: Vec<BakeDispatch>,
    feedback: Arc<Mutex<BakeFeedback>>,
}

impl ExtractResource for ExtractedClipMap {
    type Source = TerrainClipMap;

    fn extract_resource(source: &Self::Source) -> Self {
        Self {
            clip_diffuse: source.clip_diffuse.clone(),
            clip_normal: source.clip_normal.clone(),
            clip_gloss: source.clip_gloss.clone(),
            dispatches: source.dispatches.clone(),
            feedback: Arc::clone(&source.feedback),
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
            generation: 0,
            next_dispatch_id: 1,
            prev_cam_xz: None,
            ring_centers: [None; CLIPMAP_RINGS],
            valid_rects: Default::default(),
            known_tile_entities: HashSet::new(),
            pending_dispatches: VecDeque::new(),
            in_flight: Vec::new(),
            dispatches: Vec::new(),
            feedback: Arc::new(Mutex::new(BakeFeedback::default())),
        }
    }
}

fn make_clipmap_array(format: TextureFormat) -> Image {
    let pixel_bytes = match format {
        TextureFormat::Rgba16Float => 8usize,
        _ => 4usize,
    };
    let mut total_bytes = 0usize;
    for mip in 0..CLIPMAP_MIPS {
        let side = (CLIPMAP_SIZE >> mip) as usize;
        total_bytes += side * side * CLIPMAP_RINGS * pixel_bytes;
    }
    let mut img = Image::new(
        Extent3d {
            width: CLIPMAP_SIZE,
            height: CLIPMAP_SIZE,
            depth_or_array_layers: CLIPMAP_RINGS as u32,
        },
        TextureDimension::D2,
        vec![0u8; total_bytes],
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.mip_level_count = CLIPMAP_MIPS;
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
        anisotropy_clamp: 8,
        ..default()
    });
    img
}

const PARAMS_PIXELS: usize = 2 + CLIPMAP_RINGS;

fn make_params_image() -> Image {
    let mut data = vec![0u8; PARAMS_PIXELS * 16];
    for (i, &ext) in RING_EXTENTS_M.iter().enumerate() {
        let off = 16 + i * 4;
        data[off..off + 4].copy_from_slice(&ext.to_le_bytes());
    }
    for r in 0..CLIPMAP_RINGS {
        let off = (2 + r) * 16;
        for (i, &v) in [1.0f32, 1.0, -1.0, -1.0].iter().enumerate() {
            data[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    Image::new(
        Extent3d {
            width: PARAMS_PIXELS as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba32Float,
        RenderAssetUsages::default(),
    )
}

impl TerrainClipMap {
    /// Clears all queued, in-flight, and valid-region state on teleport or area change.
    fn reset_state(&mut self) {
        self.generation += 1;
        self.ring_centers = [None; CLIPMAP_RINGS];
        for rects in &mut self.valid_rects {
            rects.clear();
        }
        self.pending_dispatches.clear();
        self.in_flight.clear();
        self.dispatches.clear();
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_dispatch_id;
        self.next_dispatch_id += 1;
        id
    }

    /// Checks whether a teleport or area change occurred and resets clipmap state if so.
    fn check_reset(&mut self, cam_xz: Vec2, live_entities: &HashSet<Entity>) -> bool {
        let area_changed = !self.known_tile_entities.is_empty()
            && live_entities.is_disjoint(&self.known_tile_entities);
        let teleported = self
            .prev_cam_xz
            .is_some_and(|prev| prev.distance(cam_xz) >= RING_EXTENTS_M[0]);
        if area_changed || teleported {
            self.reset_state();
            true
        } else {
            false
        }
    }

    /// Drops the bakes of tiles that have despawned. A late bake would paint
    /// the old tile over the ground that replaced it. A bake already sent to
    /// the render world is dropped too, so it is not queued again.
    fn drop_dead_tile_bakes(&mut self, live_entities: &HashSet<Entity>) {
        self.pending_dispatches
            .retain(|d| live_entities.contains(&d.tile));
        self.in_flight.retain(|d| live_entities.contains(&d.tile));
    }

    /// Applies completed and requeued bake reports from the render world.
    fn process_feedback(&mut self) {
        let (completed, requeue) = {
            let Ok(mut fb) = self.feedback.lock() else {
                return;
            };
            (
                std::mem::take(&mut fb.completed),
                std::mem::take(&mut fb.requeue),
            )
        };

        let half = CLIPMAP_SIZE as i32 / 2;
        for c in completed {
            let Some(pos) = self.in_flight.iter().position(|d| d.id == c.id) else {
                // The tile despawned after the bake was sent, so the texels
                // belong to ground that is gone.
                continue;
            };
            self.in_flight.remove(pos);
            if c.generation != self.generation || c.ring >= CLIPMAP_RINGS {
                continue;
            }
            if let Some(center) = self.ring_centers[c.ring] {
                let ring_bounds = DirtyRect {
                    x: center.x - half,
                    y: center.y - half,
                    w: CLIPMAP_SIZE as i32,
                    h: CLIPMAP_SIZE as i32,
                };
                if let Some(clipped) = c.rect.intersect(ring_bounds) {
                    merge_valid_rect(&mut self.valid_rects[c.ring], clipped);
                }
            }
        }

        for id in requeue {
            if let Some(pos) = self.in_flight.iter().position(|d| d.id == id) {
                let mut d = self.in_flight.remove(pos);
                if d.generation != self.generation || d.ring >= CLIPMAP_RINGS {
                    continue;
                }
                if let Some(center) = self.ring_centers[d.ring] {
                    let ring_bounds = DirtyRect {
                        x: center.x - half,
                        y: center.y - half,
                        w: CLIPMAP_SIZE as i32,
                        h: CLIPMAP_SIZE as i32,
                    };
                    if let Some(clipped) = d.rect.intersect(ring_bounds) {
                        d.rect = clipped;
                        self.pending_dispatches.push_back(d);
                    }
                }
            }
        }
    }

    fn write_params_data(&self, data: &mut Vec<u8>, cam_xz: Vec2) {
        let needed = PARAMS_PIXELS * 16;
        if data.len() < needed {
            data.resize(needed, 0);
        }
        let header = [
            cam_xz.x,
            cam_xz.y,
            if self.enabled { 1.0f32 } else { 0.0f32 },
            CLIPMAP_SIZE as f32,
        ];
        for (i, &f) in header.iter().enumerate() {
            data[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
        for (i, &ext) in RING_EXTENTS_M.iter().enumerate() {
            let off = 16 + i * 4;
            data[off..off + 4].copy_from_slice(&ext.to_le_bytes());
        }
        for r in 0..CLIPMAP_RINGS {
            let off = (2 + r) * 16;
            let texel_m = RING_EXTENTS_M[r] / CLIPMAP_SIZE as f32;
            let bounds = match largest_valid_rect(&self.valid_rects[r]) {
                Some(rect) if rect.w > 2 && rect.h > 2 => [
                    (rect.x as f32 + 1.0) * texel_m,
                    (rect.y as f32 + 1.0) * texel_m,
                    ((rect.x + rect.w) as f32 - 1.0) * texel_m,
                    ((rect.y + rect.h) as f32 - 1.0) * texel_m,
                ],
                _ => [1.0f32, 1.0, -1.0, -1.0],
            };
            for (i, &f) in bounds.iter().enumerate() {
                data[off + i * 4..off + i * 4 + 4].copy_from_slice(&f.to_le_bytes());
            }
        }
    }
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
    tiles: Query<(
        Entity,
        &Aabb,
        &MeshMaterial3d<TerrainSplatMaterial>,
        &GlobalTransform,
    )>,
    splat_mats: Res<Assets<TerrainSplatMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    clipmap.dispatches.clear();
    clipmap.process_feedback();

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
        clipmap.prev_cam_xz = None;
        clipmap.known_tile_entities.clear();
        clipmap.reset_state();
        if let Some(mut params_img) = images.get_mut(&clipmap.clip_params) {
            let data = params_img
                .data
                .get_or_insert_with(|| vec![0u8; PARAMS_PIXELS * 16]);
            clipmap.write_params_data(data, cam_xz);
        }
        return;
    }
    clipmap.enabled = true;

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
            new_tile_list.push((tile_entity, bounds, mat));
        }
        tile_list.push((tile_entity, bounds, mat));
    }

    clipmap.check_reset(cam_xz, &live_entities);
    clipmap.drop_dead_tile_bakes(&live_entities);
    clipmap.prev_cam_xz = Some(cam_xz);
    clipmap.known_tile_entities = live_entities;

    let half = CLIPMAP_SIZE as i32 / 2;
    let generation = clipmap.generation;
    for ring in 0..CLIPMAP_RINGS {
        let texel_m = RING_EXTENTS_M[ring] / CLIPMAP_SIZE as f32;
        let new_center = snap_ring_center(cam_xz, texel_m);
        let prev_center = clipmap.ring_centers[ring];
        let ring_bounds = DirtyRect {
            x: new_center.x - half,
            y: new_center.y - half,
            w: CLIPMAP_SIZE as i32,
            h: CLIPMAP_SIZE as i32,
        };
        if prev_center.is_some_and(|prev| prev != new_center) {
            clip_valid_rects(&mut clipmap.valid_rects[ring], ring_bounds);
            let mut filtered = VecDeque::with_capacity(clipmap.pending_dispatches.len());
            for mut d in clipmap.pending_dispatches.drain(..) {
                if d.ring == ring {
                    if let Some(clipped) = d.rect.intersect(ring_bounds) {
                        d.rect = clipped;
                        filtered.push_back(d);
                    }
                } else {
                    filtered.push_back(d);
                }
            }
            clipmap.pending_dispatches = filtered;
        }
        let rects = compute_dirty_rects(prev_center, new_center, CLIPMAP_SIZE as i32);
        clipmap.ring_centers[ring] = Some(new_center);

        for rect in rects {
            for &(tile, bounds, mat) in &tile_list {
                if let Some(sub_rect) = bounds.intersect_rect(rect, texel_m) {
                    let ext = &mat.extension.0;
                    let mut staged = VecDeque::new();
                    push_subdivided_dispatches(
                        &mut staged,
                        BakeDispatch {
                            id: 0,
                            tile,
                            generation,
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
                    for mut d in staged {
                        d.id = clipmap.next_id();
                        clipmap.pending_dispatches.push_back(d);
                    }
                }
            }
        }

        // Only bake newly streamed tiles across already-initialized rings instead
        // of invalidating all 4 full ClipMap rings for existing tiles.
        if prev_center.is_some() && !new_tile_list.is_empty() {
            for &(tile, bounds, mat) in &new_tile_list {
                if let Some(sub_rect) = bounds.intersect_rect(ring_bounds, texel_m) {
                    subtract_valid_rect(&mut clipmap.valid_rects[ring], sub_rect);
                    let ext = &mat.extension.0;
                    let mut staged = VecDeque::new();
                    push_subdivided_dispatches(
                        &mut staged,
                        BakeDispatch {
                            id: 0,
                            tile,
                            generation,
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
                    for mut d in staged {
                        d.id = clipmap.next_id();
                        clipmap.pending_dispatches.push_back(d);
                    }
                }
            }
        }
    }

    if let Some(mut params_img) = images.get_mut(&clipmap.clip_params) {
        let data = params_img
            .data
            .get_or_insert_with(|| vec![0u8; PARAMS_PIXELS * 16]);
        clipmap.write_params_data(data, cam_xz);
    }

    let TerrainClipMap {
        pending_dispatches,
        in_flight,
        dispatches,
        ..
    } = &mut *clipmap;
    drain_budgeted_dispatches(
        pending_dispatches,
        dispatches,
        MAX_BAKE_TEXELS_PER_FRAME,
        MAX_BAKE_DISPATCHES_PER_FRAME,
    );
    in_flight.extend(dispatches.iter().cloned());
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

#[derive(ShaderType, Clone, Copy)]
struct DownsampleUniform {
    dst_info: IVec4,
    size_info: IVec4,
}

#[derive(Resource)]
struct TerrainClipMapPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    downsample_layout: BindGroupLayoutDescriptor,
    downsample_pipeline: CachedComputePipelineId,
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
                texture_storage_2d_array(
                    TextureFormat::Rgba16Float,
                    StorageTextureAccess::WriteOnly,
                ),
                texture_storage_2d_array(
                    TextureFormat::Rgba8Unorm,
                    StorageTextureAccess::WriteOnly,
                ),
                texture_storage_2d_array(
                    TextureFormat::Rgba8Unorm,
                    StorageTextureAccess::WriteOnly,
                ),
            ),
        ),
    );
    let downsample_layout = BindGroupLayoutDescriptor::new(
        "terrain_clipmap_downsample_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (12, uniform_buffer::<DownsampleUniform>(false)),
                (
                    13,
                    texture_2d_array(TextureSampleType::Float { filterable: false }),
                ),
                (
                    14,
                    texture_2d_array(TextureSampleType::Float { filterable: false }),
                ),
                (
                    15,
                    texture_2d_array(TextureSampleType::Float { filterable: false }),
                ),
                (
                    16,
                    texture_storage_2d_array(
                        TextureFormat::Rgba16Float,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
                (
                    17,
                    texture_storage_2d_array(
                        TextureFormat::Rgba8Unorm,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
                (
                    18,
                    texture_storage_2d_array(
                        TextureFormat::Rgba8Unorm,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
            ),
        ),
    );
    let shader = load_embedded_asset!(asset_server.as_ref(), "terrain_clipmap_bake.wgsl");
    let pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("terrain_clipmap_bake_pipeline".into()),
        layout: vec![layout.clone()],
        shader: shader.clone(),
        entry_point: Some("main".into()),
        ..default()
    });
    let downsample_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("terrain_clipmap_downsample_pipeline".into()),
        layout: vec![downsample_layout.clone()],
        shader,
        entry_point: Some("downsample_mip".into()),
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
        downsample_layout,
        downsample_pipeline,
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
    let requeue_all = || {
        if let Ok(mut fb) = extracted.feedback.lock() {
            fb.requeue.extend(extracted.dispatches.iter().map(|d| d.id));
        }
    };
    let Some(pipeline_res) = pipeline_res else {
        requeue_all();
        return;
    };
    let (Some(compute_pipeline), Some(downsample_pipeline)) = (
        pipeline_cache.get_compute_pipeline(pipeline_res.pipeline),
        pipeline_cache.get_compute_pipeline(pipeline_res.downsample_pipeline),
    ) else {
        requeue_all();
        return;
    };
    let (Some(clip_diff), Some(clip_norm), Some(clip_gloss)) = (
        gpu_images.get(&extracted.clip_diffuse),
        gpu_images.get(&extracted.clip_normal),
        gpu_images.get(&extracted.clip_gloss),
    ) else {
        requeue_all();
        return;
    };

    let make_mip_view = |gpu_img: &GpuImage, mip: u32| {
        gpu_img.texture.create_view(&TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            base_mip_level: mip,
            mip_level_count: Some(1),
            ..Default::default()
        })
    };
    let diff_mips: Vec<_> = (0..CLIPMAP_MIPS)
        .map(|m| make_mip_view(clip_diff, m))
        .collect();
    let norm_mips: Vec<_> = (0..CLIPMAP_MIPS)
        .map(|m| make_mip_view(clip_norm, m))
        .collect();
    let gloss_mips: Vec<_> = (0..CLIPMAP_MIPS)
        .map(|m| make_mip_view(clip_gloss, m))
        .collect();

    let bgl = pipeline_cache.get_bind_group_layout(&pipeline_res.layout);
    let ds_bgl = pipeline_cache.get_bind_group_layout(&pipeline_res.downsample_layout);
    let mut encoder = render_device.create_command_encoder(&Default::default());
    let mut submitted = Vec::new();
    let mut requeued = Vec::new();
    for d in &extracted.dispatches {
        let (Some(layers), Some(weights), Some(gloss), Some(normals)) = (
            gpu_images.get(d.layers),
            gpu_images.get(d.weights),
            gpu_images.get(d.gloss_layers),
            gpu_images.get(d.normal_layers),
        ) else {
            requeued.push(d.id);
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
            requeued.push(d.id);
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
                &diff_mips[0],
                &norm_mips[0],
                &gloss_mips[0],
            )),
        );
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("terrain_clipmap_bake"),
                ..default()
            });
            pass.set_pipeline(compute_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(
                (d.rect.w as u32).div_ceil(8),
                (d.rect.h as u32).div_ceil(8),
                1,
            );
        }

        for mip in 1..CLIPMAP_MIPS {
            let dst_sz = (CLIPMAP_SIZE >> mip) as i32;
            let src_sz = (CLIPMAP_SIZE >> (mip - 1)) as i32;
            let mx0 = d.rect.x.div_euclid(1 << mip);
            let my0 = d.rect.y.div_euclid(1 << mip);
            let mx1 = (d.rect.x + d.rect.w - 1).div_euclid(1 << mip) + 1;
            let my1 = (d.rect.y + d.rect.h - 1).div_euclid(1 << mip) + 1;
            let mw = (mx1 - mx0).min(dst_sz).max(1);
            let mh = (my1 - my0).min(dst_sz).max(1);

            let ds_uni = DownsampleUniform {
                dst_info: IVec4::new(d.ring as i32, mx0, my0, mw),
                size_info: IVec4::new(mh, dst_sz, src_sz, 0),
            };
            let mut ds_buf = bevy::render::render_resource::UniformBuffer::from(ds_uni);
            ds_buf.write_buffer(&render_device, &render_queue);
            let Some(ds_binding) = ds_buf.binding() else {
                continue;
            };
            let ds_bg = render_device.create_bind_group(
                "terrain_clipmap_downsample_bg",
                &ds_bgl,
                &BindGroupEntries::with_indices((
                    (12, ds_binding),
                    (13, &diff_mips[mip as usize - 1]),
                    (14, &norm_mips[mip as usize - 1]),
                    (15, &gloss_mips[mip as usize - 1]),
                    (16, &diff_mips[mip as usize]),
                    (17, &norm_mips[mip as usize]),
                    (18, &gloss_mips[mip as usize]),
                )),
            );
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("terrain_clipmap_downsample"),
                ..default()
            });
            pass.set_pipeline(downsample_pipeline);
            pass.set_bind_group(0, &ds_bg, &[]);
            pass.dispatch_workgroups((mw as u32).div_ceil(8), (mh as u32).div_ceil(8), 1);
        }

        submitted.push(CompletedBake {
            id: d.id,
            generation: d.generation,
            ring: d.ring,
            rect: d.rect,
        });
    }
    if !submitted.is_empty() {
        render_queue.submit([encoder.finish()]);
    }
    if let Ok(mut fb) = extracted.feedback.lock() {
        fb.completed.extend(submitted);
        fb.requeue.extend(requeued);
    }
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
            id: 1,
            tile: Entity::PLACEHOLDER,
            generation: 0,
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
        let mut pending =
            VecDeque::from([dummy(0, 512, 512), dummy(1, 512, 512), dummy(2, 512, 512)]);
        let mut out = Vec::new();
        drain_budgeted_dispatches(&mut pending, &mut out, MAX_BAKE_TEXELS_PER_FRAME, 16);
        assert_eq!(
            out.len(),
            1,
            "first 512x512 dispatch fills 256k texel budget"
        );
        assert_eq!(
            pending.len(),
            2,
            "remaining rings defer to subsequent frames"
        );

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
        assert_eq!(
            tiled.len(),
            16,
            "1024x1024 must subdivide into 16 256x256 tiles"
        );
        assert!(tiled.iter().all(|d| d.rect.w == 256 && d.rect.h == 256));
        for frame in 0..4 {
            drain_budgeted_dispatches(
                &mut tiled,
                &mut out,
                MAX_BAKE_TEXELS_PER_FRAME,
                MAX_BAKE_DISPATCHES_PER_FRAME,
            );
            assert_eq!(
                out.len(),
                4,
                "frame {frame} drains 4 256x256 tiles (256k texels)"
            );
        }
        assert!(tiled.is_empty());
    }

    fn test_clipmap() -> TerrainClipMap {
        TerrainClipMap {
            clip_diffuse: Handle::default(),
            clip_normal: Handle::default(),
            clip_gloss: Handle::default(),
            clip_params: Handle::default(),
            enabled: true,
            generation: 0,
            next_dispatch_id: 1,
            prev_cam_xz: None,
            ring_centers: [None; CLIPMAP_RINGS],
            valid_rects: Default::default(),
            known_tile_entities: HashSet::new(),
            pending_dispatches: VecDeque::new(),
            in_flight: Vec::new(),
            dispatches: Vec::new(),
            feedback: Arc::new(Mutex::new(BakeFeedback::default())),
        }
    }

    fn test_dispatch(id: u64, generation: u64, ring: usize, rect: DirtyRect) -> BakeDispatch {
        BakeDispatch {
            id,
            tile: Entity::PLACEHOLDER,
            generation,
            ring,
            texel_m: RING_EXTENTS_M[ring] / CLIPMAP_SIZE as f32,
            rect,
            tile_bounds: TileWorldBounds {
                min_xz: Vec2::splat(-512.0),
                max_xz: Vec2::splat(512.0),
                inv_size_xz: Vec2::splat(1.0 / 1024.0),
            },
            uniform: TerrainSplatUniform::default(),
            layers: AssetId::default(),
            weights: AssetId::default(),
            gloss_layers: AssetId::default(),
            normal_layers: AssetId::default(),
        }
    }

    #[test]
    fn late_pipeline_requeues_dispatches_and_keeps_ring_invalid() {
        let mut cm = test_clipmap();
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let rect = DirtyRect {
            x: -512,
            y: -512,
            w: 256,
            h: 256,
        };
        let id = cm.next_id();
        cm.pending_dispatches
            .push_back(test_dispatch(id, cm.generation, 0, rect));
        drain_budgeted_dispatches(
            &mut cm.pending_dispatches,
            &mut cm.dispatches,
            MAX_BAKE_TEXELS_PER_FRAME,
            MAX_BAKE_DISPATCHES_PER_FRAME,
        );
        cm.in_flight.extend(cm.dispatches.iter().cloned());
        assert!(cm.pending_dispatches.is_empty());

        // Simulate render world skipping because pipeline is not ready yet.
        cm.feedback.lock().unwrap().requeue.push(id);
        cm.process_feedback();
        assert_eq!(cm.pending_dispatches.len(), 1);
        assert!(cm.in_flight.is_empty());
        assert!(cm.valid_rects[0].is_empty());

        // Next frame: pipeline is ready and submits the bake.
        drain_budgeted_dispatches(
            &mut cm.pending_dispatches,
            &mut cm.dispatches,
            MAX_BAKE_TEXELS_PER_FRAME,
            MAX_BAKE_DISPATCHES_PER_FRAME,
        );
        cm.in_flight.extend(cm.dispatches.iter().cloned());
        cm.feedback.lock().unwrap().completed.push(CompletedBake {
            id,
            generation: cm.generation,
            ring: 0,
            rect,
        });
        cm.process_feedback();
        assert!(cm.pending_dispatches.is_empty());
        assert!(cm.in_flight.is_empty());
        assert_eq!(cm.valid_rects[0], vec![rect]);
    }

    #[test]
    fn late_texture_requeues_only_missing_tile_and_marks_ready_tile_valid() {
        let mut cm = test_clipmap();
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let rect_a = DirtyRect {
            x: -512,
            y: -512,
            w: 256,
            h: 256,
        };
        let rect_b = DirtyRect {
            x: -256,
            y: -512,
            w: 256,
            h: 256,
        };
        let id_a = cm.next_id();
        let id_b = cm.next_id();
        cm.pending_dispatches
            .push_back(test_dispatch(id_a, cm.generation, 0, rect_a));
        cm.pending_dispatches
            .push_back(test_dispatch(id_b, cm.generation, 0, rect_b));
        drain_budgeted_dispatches(
            &mut cm.pending_dispatches,
            &mut cm.dispatches,
            MAX_BAKE_TEXELS_PER_FRAME,
            MAX_BAKE_DISPATCHES_PER_FRAME,
        );
        cm.in_flight.extend(cm.dispatches.iter().cloned());

        {
            let mut fb = cm.feedback.lock().unwrap();
            fb.completed.push(CompletedBake {
                id: id_a,
                generation: cm.generation,
                ring: 0,
                rect: rect_a,
            });
            fb.requeue.push(id_b);
        }
        cm.process_feedback();
        assert_eq!(cm.valid_rects[0], vec![rect_a]);
        assert!(cm.in_flight.is_empty());
        assert_eq!(cm.pending_dispatches.len(), 1);
        assert_eq!(cm.pending_dispatches.front().unwrap().id, id_b);
    }

    #[test]
    fn teleport_resets_queue_valid_regions_and_ignores_stale_feedback() {
        let mut world = World::new();
        let tile = world.spawn_empty().id();
        let live = HashSet::from([tile]);

        let mut cm = test_clipmap();
        cm.prev_cam_xz = Some(Vec2::ZERO);
        cm.known_tile_entities = live.clone();
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let old_rect = DirtyRect {
            x: -512,
            y: -512,
            w: 1024,
            h: 1024,
        };
        cm.valid_rects[0].push(old_rect);
        let stale_id = cm.next_id();
        cm.in_flight
            .push(test_dispatch(stale_id, cm.generation, 0, old_rect));
        let queued_id = cm.next_id();
        cm.pending_dispatches
            .push_back(test_dispatch(queued_id, cm.generation, 1, old_rect));

        assert!(cm.check_reset(Vec2::new(RING_EXTENTS_M[0] + 5.0, 0.0), &live));
        assert_eq!(cm.generation, 1);
        assert!(cm.pending_dispatches.is_empty());
        assert!(cm.in_flight.is_empty());
        assert!(cm.valid_rects.iter().all(|v| v.is_empty()));
        assert!(cm.ring_centers.iter().all(|c| c.is_none()));

        // Stale completion from generation 0 must be ignored even after recentering.
        cm.ring_centers[0] = Some(IVec2::new(2048, 0));
        cm.feedback.lock().unwrap().completed.push(CompletedBake {
            id: stale_id,
            generation: 0,
            ring: 0,
            rect: DirtyRect {
                x: 1536,
                y: -512,
                w: 1024,
                h: 1024,
            },
        });
        cm.process_feedback();
        assert!(cm.valid_rects[0].is_empty());
    }

    #[test]
    fn area_change_resets_queue_valid_regions_and_ignores_stale_feedback() {
        let mut world = World::new();
        let old_tile = world.spawn_empty().id();
        let new_tile = world.spawn_empty().id();

        let mut cm = test_clipmap();
        cm.prev_cam_xz = Some(Vec2::ZERO);
        cm.known_tile_entities = HashSet::from([old_tile]);
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let old_rect = DirtyRect {
            x: -512,
            y: -512,
            w: 1024,
            h: 1024,
        };
        cm.valid_rects[0].push(old_rect);
        let stale_id = cm.next_id();
        cm.in_flight
            .push(test_dispatch(stale_id, cm.generation, 0, old_rect));
        let queued_id = cm.next_id();
        cm.pending_dispatches
            .push_back(test_dispatch(queued_id, cm.generation, 0, old_rect));

        assert!(cm.check_reset(Vec2::ZERO, &HashSet::from([new_tile])));
        assert!(cm.generation == 1);
        assert!(cm.pending_dispatches.is_empty());
        assert!(cm.in_flight.is_empty());
        assert!(cm.valid_rects.iter().all(|v| v.is_empty()));
        assert!(cm.ring_centers.iter().all(|c| c.is_none()));
    }

    #[test]
    fn requeued_dispatch_is_clipped_to_current_ring_bounds_after_recenter() {
        let mut cm = test_clipmap();
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let old_rect = DirtyRect {
            x: -512,
            y: -512,
            w: 256,
            h: 256,
        };
        let id = cm.next_id();
        cm.in_flight
            .push(test_dispatch(id, cm.generation, 0, old_rect));

        // Ring recenters right by 64 texels while the dispatch is in flight.
        cm.ring_centers[0] = Some(IVec2::new(64, 0));
        cm.feedback.lock().unwrap().requeue.push(id);
        cm.process_feedback();

        assert!(cm.in_flight.is_empty());
        assert_eq!(cm.pending_dispatches.len(), 1);
        assert_eq!(
            cm.pending_dispatches.front().unwrap().rect,
            DirtyRect {
                x: -448,
                y: -512,
                w: 192,
                h: 256,
            }
        );
    }

    #[test]
    fn a_despawned_tile_loses_its_queued_and_requeued_bakes() {
        let mut world = World::new();
        let dead = world.spawn_empty().id();
        let alive = world.spawn_empty().id();
        let mut cm = test_clipmap();
        cm.ring_centers[0] = Some(IVec2::ZERO);
        let rect = DirtyRect {
            x: 0,
            y: 0,
            w: 256,
            h: 256,
        };
        let bake = |cm: &mut TerrainClipMap, tile: Entity| {
            let id = cm.next_id();
            BakeDispatch {
                tile,
                ..test_dispatch(id, cm.generation, 0, rect)
            }
        };
        let queued_dead = bake(&mut cm, dead);
        let queued_alive = bake(&mut cm, alive);
        let sent_dead = bake(&mut cm, dead);
        let requeued_dead = bake(&mut cm, dead);
        let (alive_id, sent_id, requeued_id) = (queued_alive.id, sent_dead.id, requeued_dead.id);
        cm.pending_dispatches.extend([queued_dead, queued_alive]);
        cm.in_flight.extend([sent_dead, requeued_dead]);

        // One bake comes back before the tile's removal is noticed.
        cm.feedback.lock().unwrap().requeue.push(requeued_id);
        cm.process_feedback();
        assert_eq!(cm.pending_dispatches.len(), 3);
        cm.drop_dead_tile_bakes(&HashSet::from([alive]));
        let left: Vec<u64> = cm.pending_dispatches.iter().map(|d| d.id).collect();
        assert_eq!(left, vec![alive_id]);

        // The other comes back a frame later and must not be queued again.
        cm.feedback.lock().unwrap().requeue.push(sent_id);
        cm.feedback.lock().unwrap().completed.push(CompletedBake {
            id: sent_id,
            generation: cm.generation,
            ring: 0,
            rect,
        });
        cm.process_feedback();
        assert_eq!(cm.pending_dispatches.len(), 1);
        assert!(cm.valid_rects[0].is_empty());
    }

    #[test]
    fn a_texel_without_layers_is_cleared_in_every_clipmap_texture() {
        let src = include_str!("terrain_clipmap_bake.wgsl");
        let empty = src
            .split_once("if total <= 0.001 {")
            .and_then(|(_, rest)| rest.split_once("return;"))
            .map(|(body, _)| body)
            .expect("the bake has a branch for texels without layers");
        assert!(empty.contains("textureStore(clip_diffuse, coord, ring, vec4<f32>(0.0));"));
        assert!(empty.contains("textureStore(clip_normal, coord, ring,"));
        assert!(empty.contains("textureStore(clip_gloss, coord, ring,"));
    }
}
