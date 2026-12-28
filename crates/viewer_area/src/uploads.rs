//! The arrival's meshes and images, handed to the renderer a slice a frame.
//!
//! `show_area` makes every mesh and image of an area in one frame. Given to
//! Bevy at once, the render world copies, allocates and uploads all of them
//! in the next frame (1-2.5 s at Tython). Instead, the ones `show_area` made
//! are taken out of `Assets` as soon as it finishes ([`stage_new`]) and put
//! back a budget's worth a frame ([`drain_staged`]) while the loading screen
//! is still up. The loading screen lifts only once all of them are back and
//! the renderer has drawn them ([`StagedUploads::is_empty`] in `reveal_area`).
//!
//! Only the assets made inside `show_area` are staged, and each is put back
//! once, under the id its handles already carry: an asset changed later is
//! extracted again as usual (Bevy's own per-frame byte limiter, which drops a
//! queued asset when it changes again, is not used).

use bevy::asset::AssetId;
use bevy::prelude::*;
use std::collections::{HashSet, VecDeque};

/// The ids of the meshes and images there were before an area build.
pub struct Snapshot {
    meshes: HashSet<AssetId<Mesh>>,
    images: HashSet<AssetId<Image>>,
}

impl Snapshot {
    pub fn take(meshes: &Assets<Mesh>, images: &Assets<Image>) -> Self {
        Self {
            meshes: meshes.ids().collect(),
            images: images.ids().collect(),
        }
    }
}

/// Meshes and images waiting to be handed back to `Assets`.
#[derive(Resource, Default)]
pub struct StagedUploads {
    meshes: VecDeque<(AssetId<Mesh>, Mesh, usize)>,
    images: VecDeque<(AssetId<Image>, Image, usize)>,
    /// Totals for the report once the queue is empty.
    staged: (usize, usize, usize, usize),
    /// The meshes put back last frame: what draws them is marked changed
    /// this frame, once the renderer has them.
    touch: HashSet<AssetId<Mesh>>,
    frames: u32,
    since: Option<std::time::Instant>,
}

impl StagedUploads {
    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty() && self.images.is_empty() && self.touch.is_empty()
    }
}

/// `OPENHERO_UPLOAD_STAGING=0` hands everything to the renderer at once, as
/// before.
fn enabled() -> bool {
    static VAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        !viewer::run_env::var("OPENHERO_UPLOAD_STAGING").is_ok_and(|v| v.trim() == "0")
    })
}

/// Mesh bytes handed back a frame (`OPENHERO_UPLOAD_MB`, default 24 MB).
fn byte_budget() -> usize {
    static VAL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| megabytes("OPENHERO_UPLOAD_MB", 24))
}

/// Image bytes handed back a frame (`OPENHERO_UPLOAD_IMAGE_MB`, default
/// 8 MB): an image costs the render world more a byte than a mesh (24 MB of
/// them took 170 ms in one frame).
pub fn image_budget() -> usize {
    static VAL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| megabytes("OPENHERO_UPLOAD_IMAGE_MB", 8))
}

fn megabytes(var: &str, default: usize) -> usize {
    viewer::run_env::var(var)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(default)
        .max(1)
        * 1024
        * 1024
}

/// Meshes handed back a frame (`OPENHERO_UPLOAD_MESHES`, default 300): the
/// render world's mesh allocation costs per mesh as well as per byte.
fn mesh_budget() -> usize {
    static VAL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        viewer::run_env::var("OPENHERO_UPLOAD_MESHES")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(300)
            .max(1)
    })
}

fn mesh_bytes(mesh: &Mesh) -> usize {
    mesh.get_vertex_buffer_size() + mesh.get_index_buffer_bytes().map_or(0, <[u8]>::len)
}

pub(crate) fn image_bytes(image: &Image) -> usize {
    image.data.as_ref().map_or(0, Vec::len)
}

/// Takes the meshes and images made since `before` out of `Assets` and
/// queues them. Their handles stay valid; what draws them waits until they
/// are back.
pub fn stage_new(
    before: Snapshot,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    staged: &mut StagedUploads,
) {
    if !enabled() {
        return;
    }
    let new_meshes: Vec<AssetId<Mesh>> = meshes
        .ids()
        .filter(|id| !before.meshes.contains(id))
        .collect();
    let new_images: Vec<AssetId<Image>> = images
        .ids()
        .filter(|id| !before.images.contains(id))
        .collect();
    for id in new_meshes {
        // Not tracked: the `Added` event already queued finds no asset to
        // extract, and the one sent when it is put back does.
        if let Some(mesh) = meshes.remove_untracked(id) {
            let bytes = mesh_bytes(&mesh);
            staged.staged.0 += 1;
            staged.staged.1 += bytes;
            staged.meshes.push_back((id, mesh, bytes));
        }
    }
    for id in new_images {
        if let Some(image) = images.remove_untracked(id) {
            let bytes = image_bytes(&image);
            staged.staged.2 += 1;
            staged.staged.3 += bytes;
            staged.images.push_back((id, image, bytes));
        }
    }
    if !staged.is_empty() && staged.since.is_none() {
        staged.since = Some(std::time::Instant::now());
        staged.frames = 0;
    }
}

/// Hands a budget's worth of staged images, then meshes, back to `Assets`
/// each frame. When the last is back, the loading screen counts its drawn
/// frames from then on, so it lifts only once they have all been drawn.
pub fn drain_staged(
    mut staged: ResMut<StagedUploads>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    reveal: Option<ResMut<crate::area_stream::RevealArea>>,
    drawn: Res<viewer::drawn::DrawnFrames>,
    mut drawers: Query<&mut Mesh3d>,
) {
    if staged.is_empty() {
        return;
    }
    // Bevy prepares an entity's draw when the entity or its mesh handle
    // changes; one spawned while its mesh was staged was skipped then, so
    // each is marked changed the frame after its mesh is back.
    if !staged.touch.is_empty() {
        let touch = std::mem::take(&mut staged.touch);
        for mut mesh in &mut drawers {
            if touch.contains(&mesh.id()) {
                mesh.set_changed();
            }
        }
    }
    staged.frames += 1;
    let budget = byte_budget();
    let mesh_budget = mesh_budget();
    let image_budget = image_budget();
    let mut bytes = 0usize;
    // Images first: the materials that use them wait for every texture. An
    // image that would take the frame past its budget waits for the next
    // one, so a large one (a terrain layer array, ~40 MB) goes on its own.
    while bytes < image_budget {
        let fits = staged
            .images
            .front()
            .is_some_and(|(_, _, size)| bytes == 0 || bytes + size <= image_budget);
        if !fits {
            break;
        }
        let Some((id, image, size)) = staged.images.pop_front() else {
            break;
        };
        bytes += size;
        // A handle dropped meanwhile leaves the id stale: the image goes.
        let _ = images.insert(id, image);
    }
    let mut count = 0usize;
    while bytes < budget && count < mesh_budget {
        let Some((id, mesh, size)) = staged.meshes.pop_front() else {
            break;
        };
        bytes += size;
        count += 1;
        if meshes.insert(id, mesh).is_ok() {
            staged.touch.insert(id);
        }
    }
    if staged.is_empty() {
        let (m, mb, i, ib) = staged.staged;
        info!(
            "perf: arrival uploads: {m} meshes ({:.0} MB) and {i} images ({:.0} MB) handed to the renderer over {} frames, {:.2} s",
            mb as f64 / 1048576.0,
            ib as f64 / 1048576.0,
            staged.frames,
            staged.since.map_or(0.0, |t| t.elapsed().as_secs_f32())
        );
        staged.staged = (0, 0, 0, 0);
        staged.since = None;
        if let Some(mut reveal) = reveal {
            reveal.drawn = drawn.count();
            reveal.since = std::time::Instant::now();
        }
    }
}

/// Camera distance within which low-mip base tails promote to full mips.
pub const PROMOTE_DIST_M: f32 = 45.0;

/// Camera distance beyond which promoted high-mip textures become eligible for
/// eviction back to their low-mip tail (30 m hysteresis band).
pub const DEMOTE_DIST_M: f32 = 75.0;

/// Default soft VRAM budget for promoted high-resolution textures (1 GiB).
pub const DEFAULT_VRAM_BUDGET_MB: usize = 1024;

/// Live VRAM residency buckets across base mip tails, promoted high mips, and
/// render targets.
#[derive(Resource, Debug, Clone)]
pub struct TextureVramTracker {
    pub base_texture_mem: usize,
    pub loaded_texture_mem: usize,
    pub render_target_texture_mem: usize,
    pub soft_budget_bytes: usize,
}

impl Default for TextureVramTracker {
    fn default() -> Self {
        Self::from_env()
    }
}

impl TextureVramTracker {
    /// Creates a tracker configured from `OPENHERO_VRAM_BUDGET_MB` (default 1024 MB).
    pub fn from_env() -> Self {
        let mb = viewer::run_env::var("OPENHERO_VRAM_BUDGET_MB")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&mb| mb > 0)
            .unwrap_or(DEFAULT_VRAM_BUDGET_MB);
        Self::with_budget_mb(mb)
    }

    pub fn with_budget_mb(mb: usize) -> Self {
        Self {
            base_texture_mem: 0,
            loaded_texture_mem: 0,
            render_target_texture_mem: 0,
            soft_budget_bytes: mb.saturating_mul(1024 * 1024),
        }
    }

    pub fn with_budget_bytes(bytes: usize) -> Self {
        Self {
            base_texture_mem: 0,
            loaded_texture_mem: 0,
            render_target_texture_mem: 0,
            soft_budget_bytes: bytes,
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.base_texture_mem
            .saturating_add(self.loaded_texture_mem)
            .saturating_add(self.render_target_texture_mem)
    }

    pub fn over_budget(&self) -> bool {
        self.loaded_texture_mem > self.soft_budget_bytes
    }

    pub fn record_base(&mut self, bytes: usize) {
        self.base_texture_mem = self.base_texture_mem.saturating_add(bytes);
    }

    pub fn record_promote(&mut self, base_bytes: usize, full_bytes: usize) {
        self.loaded_texture_mem = self
            .loaded_texture_mem
            .saturating_add(full_bytes.saturating_sub(base_bytes));
    }

    pub fn record_demote(&mut self, base_bytes: usize, full_bytes: usize) {
        self.loaded_texture_mem = self
            .loaded_texture_mem
            .saturating_sub(full_bytes.saturating_sub(base_bytes));
    }

    pub fn record_render_target(&mut self, bytes: usize) {
        self.render_target_texture_mem = self.render_target_texture_mem.saturating_add(bytes);
    }

    pub fn release_render_target(&mut self, bytes: usize) {
        self.render_target_texture_mem = self.render_target_texture_mem.saturating_sub(bytes);
    }

    /// Recomputes `render_target_texture_mem` from all [`Image`] assets
    /// carrying `TextureUsages::RENDER_ATTACHMENT`.
    pub fn sync_render_targets(&mut self, images: &Assets<Image>) {
        use bevy::render::render_resource::TextureUsages;
        let next: usize = images
            .iter()
            .filter(|(_, img)| {
                img.texture_descriptor
                    .usage
                    .contains(TextureUsages::RENDER_ATTACHMENT)
            })
            .map(|(_, img)| render_target_bytes(img))
            .sum();
        let prev = self.render_target_texture_mem;
        if next != prev {
            self.release_render_target(prev);
            self.record_render_target(next);
        }
    }

    pub fn summary_line(&self) -> String {
        format!(
            "vram: base {:.1} MB, loaded {:.1} MB / {:.1} MB budget, rt {:.1} MB",
            self.base_texture_mem as f64 / 1_048_576.0,
            self.loaded_texture_mem as f64 / 1_048_576.0,
            self.soft_budget_bytes as f64 / 1_048_576.0,
            self.render_target_texture_mem as f64 / 1_048_576.0,
        )
    }
}

/// Backing source used to promote a demoted texture back to full resolution.
#[derive(Clone)]
pub enum MipSourceKind {
    Dds {
        path: String,
        linear: bool,
        full_max_side: Option<u32>,
    },
    InMemory {
        full_image: Image,
    },
}

/// Maximum number of materials marked changed per frame after mip resizes to
/// avoid material-extraction hitches.
pub const MAX_MATERIAL_REBINDS_PER_FRAME: usize = 16;

/// Cooldown frames after demotion before an entry can promote again.
pub const REPROMOTE_COOLDOWN_FRAMES: u64 = 60;

/// Per-texture staged mip streaming state.
pub struct MipStreamEntry {
    pub source: MipSourceKind,
    pub base_bytes: usize,
    pub full_bytes: usize,
    pub promoted: bool,
    pub last_used_frame: u64,
    pub demoted_frame: Option<u64>,
    pub min_dist_sq: f32,
    pub base_image: Image,
    pub in_flight: Option<bevy::tasks::Task<Option<Image>>>,
}

/// Manages asynchronous high-mip promotion and distance/LRU demotion back to
/// low-mip base tails under [`TextureVramTracker`] budgets.
#[derive(Resource, Default)]
pub struct MipStreamState {
    pub entries: std::collections::HashMap<AssetId<Image>, MipStreamEntry>,
    pub entity_images: std::collections::HashMap<Entity, Vec<AssetId<Image>>>,
    pub mat_diffuse_paths: std::collections::HashMap<String, String>,
    pub pre_sliced_tails: std::collections::HashMap<String, (usize, Image)>,
    pub image_materials:
        std::collections::HashMap<AssetId<Image>, Vec<viewer::materials::MaterialAssetRef>>,
    pub pending_rebinds: VecDeque<viewer::materials::MaterialAssetRef>,
    pub pending_rebind_set: HashSet<viewer::materials::MaterialAssetRef>,
    pub resized_images: Vec<AssetId<Image>>,
    pub rebind_index_dirty: bool,
    pub frame: u64,
}

impl MipStreamState {
    /// Registers a texture that was uploaded as a low-mip base tail (`<= 128 px`)
    /// so it can promote asynchronously when near the camera and demote under
    /// VRAM pressure.
    pub fn register(
        &mut self,
        id: AssetId<Image>,
        path: String,
        linear: bool,
        full_max_side: Option<u32>,
        base_image: Image,
        tracker: &mut TextureVramTracker,
    ) {
        if self.entries.contains_key(&id) {
            return;
        }
        let base_bytes = image_bytes(&base_image);
        tracker.record_base(base_bytes);
        self.rebind_index_dirty = true;
        self.entries.insert(
            id,
            MipStreamEntry {
                source: MipSourceKind::Dds {
                    path,
                    linear,
                    full_max_side,
                },
                base_bytes,
                full_bytes: base_bytes,
                promoted: false,
                last_used_frame: self.frame,
                demoted_frame: None,
                min_dist_sq: f32::INFINITY,
                base_image,
                in_flight: None,
            },
        );
    }

    /// Registers a derived or CPU-composited texture (e.g. normal, roughness,
    /// or character texture) that starts at `base_image` or `full_image` and
    /// can demote/promote in memory without a single DDS path.
    pub fn register_in_memory(
        &mut self,
        id: AssetId<Image>,
        full_image: Image,
        promoted: bool,
        tracker: &mut TextureVramTracker,
    ) {
        if self.entries.contains_key(&id) {
            return;
        }
        let Some(tail_image) =
            slice_in_memory_mip_tail(&full_image, fmt_swtor::dds::BASE_MIP_MAX_SIDE)
        else {
            return;
        };
        let base_bytes = image_bytes(&tail_image);
        let full_bytes = image_bytes(&full_image);
        tracker.record_base(base_bytes);
        if promoted {
            tracker.record_promote(base_bytes, full_bytes);
        }
        self.rebind_index_dirty = true;
        self.entries.insert(
            id,
            MipStreamEntry {
                source: MipSourceKind::InMemory { full_image },
                base_bytes,
                full_bytes,
                promoted,
                last_used_frame: self.frame,
                demoted_frame: None,
                min_dist_sq: f32::INFINITY,
                base_image: tail_image,
                in_flight: None,
            },
        );
    }

    /// Records `img_id` as bound by `entity` so visibility distance passes
    /// update all of the entity's tracked textures.
    pub fn link_entity_image(&mut self, entity: Entity, img_id: AssetId<Image>) {
        let list = self.entity_images.entry(entity).or_default();
        if !list.contains(&img_id) {
            list.push(img_id);
        }
    }

    /// Resets per-entry nearest distances to infinity before a fresh visibility
    /// distance pass so textures that move far away can demote.
    pub fn reset_distances(&mut self) {
        for entry in self.entries.values_mut() {
            entry.min_dist_sq = f32::INFINITY;
        }
    }

    /// Updates the nearest observed camera distance squared for `id` on the
    /// current frame.
    pub fn touch_distance(&mut self, id: AssetId<Image>, dist_sq: f32) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.min_dist_sq = entry.min_dist_sq.min(dist_sq);
            entry.last_used_frame = self.frame;
        }
    }

    /// Registers a texture whose full-resolution mip chain (`full_image`) is
    /// already uploaded in `Assets<Image>`, using a worker-sliced `<= 128 px`
    /// mip tail so the main thread performs zero mip-tail slicing.
    #[allow(clippy::too_many_arguments)]
    pub fn register_resident_with_tail(
        &mut self,
        id: AssetId<Image>,
        path: String,
        linear: bool,
        full_max_side: Option<u32>,
        full_bytes: usize,
        tail_image: Image,
        tracker: &mut TextureVramTracker,
    ) {
        if self.entries.contains_key(&id) {
            return;
        }
        let base_bytes = image_bytes(&tail_image);
        tracker.record_base(base_bytes);
        tracker.record_promote(base_bytes, full_bytes);
        self.rebind_index_dirty = true;
        self.entries.insert(
            id,
            MipStreamEntry {
                source: MipSourceKind::Dds {
                    path,
                    linear,
                    full_max_side,
                },
                base_bytes,
                full_bytes,
                promoted: true,
                last_used_frame: self.frame,
                demoted_frame: None,
                min_dist_sq: f32::INFINITY,
                base_image: tail_image,
                in_flight: None,
            },
        );
    }

    /// Registers a texture whose full-resolution mip chain (`full_image`) is
    /// already uploaded in `Assets<Image>`, slicing its `<= 128 px` mip tail
    /// in memory with zero disk I/O so `MipStreamState::step` can demote it
    /// under VRAM pressure.
    pub fn register_resident_full(
        &mut self,
        id: AssetId<Image>,
        path: String,
        linear: bool,
        full_max_side: Option<u32>,
        full_image: &Image,
        tracker: &mut TextureVramTracker,
    ) {
        if self.entries.contains_key(&id) {
            return;
        }
        let Some(tail_image) =
            slice_in_memory_mip_tail(full_image, fmt_swtor::dds::BASE_MIP_MAX_SIDE)
        else {
            return;
        };
        let full_bytes = image_bytes(full_image);
        self.register_resident_with_tail(
            id,
            path,
            linear,
            full_max_side,
            full_bytes,
            tail_image,
            tracker,
        );
    }

    /// Clears all tracked entries (e.g. on area unload) and resets base/loaded
    /// VRAM counters.
    pub fn clear(&mut self, tracker: &mut TextureVramTracker) {
        self.entries.clear();
        self.entity_images.clear();
        self.mat_diffuse_paths.clear();
        self.pre_sliced_tails.clear();
        self.image_materials.clear();
        self.pending_rebinds.clear();
        self.pending_rebind_set.clear();
        self.resized_images.clear();
        self.rebind_index_dirty = false;
        tracker.base_texture_mem = 0;
        tracker.loaded_texture_mem = 0;
    }

    /// Returns `true` when any promotion task is in flight, any nearby entry is
    /// eligible to promote, any material rebind is queued, or `tracker` is over
    /// its soft VRAM budget.
    pub fn has_pending_work(&self, tracker: Option<&TextureVramTracker>) -> bool {
        if !self.pending_rebinds.is_empty() || !self.resized_images.is_empty() {
            return true;
        }
        if tracker.is_some_and(TextureVramTracker::over_budget)
            && self.entries.values().any(|e| e.promoted)
        {
            return true;
        }
        let promote_sq = PROMOTE_DIST_M * PROMOTE_DIST_M;
        self.entries.values().any(|e| {
            let cooled_down = e
                .demoted_frame
                .is_none_or(|f| self.frame.saturating_sub(f) >= REPROMOTE_COOLDOWN_FRAMES);
            e.in_flight.is_some() || (!e.promoted && cooled_down && e.min_dist_sq <= promote_sq)
        })
    }

    /// Polls finished promotion tasks within `byte_budget`, demotes distant/LRU
    /// textures when `tracker.over_budget()`, and dispatches new async
    /// promotions for nearby textures. Returns `(promoted, demoted)`.
    pub fn step(
        &mut self,
        install: Option<&std::sync::Arc<tor_vfs::Install>>,
        tracker: &mut TextureVramTracker,
        images: &mut Assets<Image>,
        byte_budget: usize,
    ) -> (usize, usize) {
        self.frame += 1;
        let mut promoted = 0usize;
        let mut demoted = 0usize;
        let mut bytes_this_frame = 0usize;

        // 1. Poll completed promotion tasks within frame byte budget.
        for (&id, entry) in &mut self.entries {
            if bytes_this_frame >= byte_budget {
                break;
            }
            let Some(task) = entry.in_flight.as_mut() else {
                continue;
            };
            if let Some(result) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) {
                entry.in_flight = None;
                if let Some(full_img) = result {
                    let full_bytes = image_bytes(&full_img);
                    let _ = images.insert(id, full_img);
                    entry.full_bytes = full_bytes;
                    entry.demoted_frame = None;
                    if !entry.promoted {
                        entry.promoted = true;
                        tracker.record_promote(entry.base_bytes, full_bytes);
                        promoted += 1;
                        self.resized_images.push(id);
                    }
                    bytes_this_frame += full_bytes;
                }
            }
        }

        // 2. Evict distant or least-recently-used high mips back to base tails
        // when over the soft VRAM budget.
        if tracker.over_budget() {
            let demote_sq = DEMOTE_DIST_M * DEMOTE_DIST_M;
            let mut candidates: Vec<(AssetId<Image>, bool, u64, f32)> = self
                .entries
                .iter()
                .filter(|(_, e)| e.promoted)
                .map(|(&id, e)| {
                    let beyond_hysteresis = e.min_dist_sq > demote_sq;
                    (id, beyond_hysteresis, e.last_used_frame, e.min_dist_sq)
                })
                .collect();
            candidates.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| b.3.total_cmp(&a.3))
            });
            for (id, _, _, _) in candidates.into_iter().take(8) {
                if !tracker.over_budget() {
                    break;
                }
                if let Some(entry) = self.entries.get_mut(&id)
                    && entry.promoted
                {
                    let _ = images.insert(id, entry.base_image.clone());
                    entry.promoted = false;
                    entry.demoted_frame = Some(self.frame);
                    tracker.record_demote(entry.base_bytes, entry.full_bytes);
                    demoted += 1;
                    self.resized_images.push(id);
                }
            }
        }

        // 3. Queue new promotions for nearby textures when under budget.
        if !tracker.over_budget() {
            let promote_sq = PROMOTE_DIST_M * PROMOTE_DIST_M;
            let current_frame = self.frame;
            let mut to_promote: Vec<(AssetId<Image>, f32)> = self
                .entries
                .iter()
                .filter(|(_, e)| {
                    let cooled_down = e.demoted_frame.is_none_or(|f| {
                        current_frame.saturating_sub(f) >= REPROMOTE_COOLDOWN_FRAMES
                    });
                    !e.promoted
                        && cooled_down
                        && e.in_flight.is_none()
                        && e.min_dist_sq <= promote_sq
                })
                .map(|(&id, e)| (id, e.min_dist_sq))
                .collect();
            to_promote.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (id, _) in to_promote.into_iter().take(4) {
                let Some(entry) = self.entries.get_mut(&id) else {
                    continue;
                };
                match &entry.source {
                    MipSourceKind::Dds {
                        path,
                        linear,
                        full_max_side,
                    } => {
                        let Some(install) = install else {
                            continue;
                        };
                        let install = install.clone();
                        let path = path.clone();
                        let linear = *linear;
                        let max_side = *full_max_side;
                        let sampler = entry.base_image.sampler.clone();
                        entry.in_flight =
                            Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                                let bytes = install.read(&path)?.ok()?;
                                if let Ok(gpu) = fmt_swtor::dds::read_gpu(&bytes, max_side) {
                                    let mut img = viewer::dds::compressed_image(&gpu, linear);
                                    img.sampler = sampler;
                                    return Some(img);
                                }
                                let decoded = fmt_swtor::dds::read_capped(
                                    &bytes,
                                    max_side.unwrap_or(fmt_swtor::dds::MAX_SIDE),
                                )
                                .ok()?;
                                let policy = if linear {
                                    viewer::materials::MipPolicy::LinearData
                                } else {
                                    viewer::materials::MipPolicy::WorldColor
                                };
                                let mut img = viewer::materials::build_image_with_usages(
                                    &decoded,
                                    linear,
                                    policy,
                                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                                );
                                img.sampler = sampler;
                                Some(img)
                            }));
                    }
                    MipSourceKind::InMemory { full_image } => {
                        if bytes_this_frame < byte_budget {
                            let full_bytes = image_bytes(full_image);
                            let _ = images.insert(id, full_image.clone());
                            entry.full_bytes = full_bytes;
                            entry.demoted_frame = None;
                            entry.promoted = true;
                            tracker.record_promote(entry.base_bytes, full_bytes);
                            promoted += 1;
                            bytes_this_frame += full_bytes;
                            self.resized_images.push(id);
                        }
                    }
                }
            }
        }

        (promoted, demoted)
    }

    /// Marks up to [`MAX_MATERIAL_REBINDS_PER_FRAME`] materials referencing
    /// recently resized images as changed so Bevy rebinds their [`GpuImage`]s.
    pub fn flush_material_rebinds(
        &mut self,
        rebind: &mut viewer::materials::RebindMaterials,
    ) -> usize {
        if !self.resized_images.is_empty() {
            let needs_scan = self.rebind_index_dirty
                || self
                    .resized_images
                    .iter()
                    .any(|id| !self.image_materials.contains_key(id));
            if needs_scan {
                rebind.collect_image_materials(&mut self.image_materials);
                self.rebind_index_dirty = false;
            }
            for id in self.resized_images.drain(..) {
                if let Some(mats) = self.image_materials.get(&id) {
                    for &mat_ref in mats {
                        if self.pending_rebind_set.insert(mat_ref) {
                            self.pending_rebinds.push_back(mat_ref);
                        }
                    }
                }
            }
        }

        let mut marked = 0usize;
        while marked < MAX_MATERIAL_REBINDS_PER_FRAME {
            let Some(mat_ref) = self.pending_rebinds.pop_front() else {
                break;
            };
            self.pending_rebind_set.remove(&mat_ref);
            if rebind.mark_changed(mat_ref) {
                marked += 1;
            }
        }
        marked
    }
}

fn render_target_bytes(image: &Image) -> usize {
    use bevy::render::render_resource::TextureFormat;
    let desc = &image.texture_descriptor;
    let texels = desc.size.width as usize
        * desc.size.height as usize
        * desc.size.depth_or_array_layers as usize;
    let bpp = match desc.format {
        TextureFormat::R8Unorm | TextureFormat::R8Snorm | TextureFormat::R8Uint => 1,
        TextureFormat::R16Float | TextureFormat::Rg8Unorm | TextureFormat::Depth16Unorm => 2,
        TextureFormat::Rgba8Unorm
        | TextureFormat::Rgba8UnormSrgb
        | TextureFormat::Bgra8Unorm
        | TextureFormat::Bgra8UnormSrgb
        | TextureFormat::Rg16Float
        | TextureFormat::R32Float
        | TextureFormat::Depth32Float
        | TextureFormat::Depth24Plus
        | TextureFormat::Depth24PlusStencil8
        | TextureFormat::Rgb10a2Unorm
        | TextureFormat::Rg11b10Ufloat => 4,
        TextureFormat::Rgba16Float
        | TextureFormat::Rg32Float
        | TextureFormat::Depth32FloatStencil8 => 8,
        TextureFormat::Rgba32Float => 16,
        _ => 4,
    };
    texels * bpp
}

fn mip_level_bytes(
    format: bevy::render::render_resource::TextureFormat,
    w: u32,
    h: u32,
) -> Option<usize> {
    use bevy::render::render_resource::TextureFormat;
    let bw = w.div_ceil(4) as usize;
    let bh = h.div_ceil(4) as usize;
    match format {
        TextureFormat::Bc1RgbaUnorm
        | TextureFormat::Bc1RgbaUnormSrgb
        | TextureFormat::Bc4RUnorm => Some(bw * bh * 8),
        TextureFormat::Bc2RgbaUnorm
        | TextureFormat::Bc2RgbaUnormSrgb
        | TextureFormat::Bc3RgbaUnorm
        | TextureFormat::Bc3RgbaUnormSrgb
        | TextureFormat::Bc5RgUnorm
        | TextureFormat::Bc7RgbaUnorm
        | TextureFormat::Bc7RgbaUnormSrgb => Some(bw * bh * 16),
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => {
            Some(w as usize * h as usize * 4)
        }
        _ => None,
    }
}

pub(crate) fn slice_in_memory_mip_tail(image: &Image, tail_max_side: u32) -> Option<Image> {
    let data = image.data.as_ref()?;
    let desc = &image.texture_descriptor;
    if desc.mip_level_count <= 1 {
        return None;
    }
    let mut w = desc.size.width;
    let mut h = desc.size.height;
    if w.max(h) <= tail_max_side {
        return None;
    }
    let mut skip = 0u32;
    let mut offset = 0usize;
    while skip + 1 < desc.mip_level_count && (w > tail_max_side || h > tail_max_side) {
        let next_w = (w / 2).max(1);
        let next_h = (h / 2).max(1);
        if next_w < 4 || next_h < 4 || !next_w.is_multiple_of(4) || !next_h.is_multiple_of(4) {
            break;
        }
        let lvl = mip_level_bytes(desc.format, w, h)?;
        if offset + lvl >= data.len() {
            break;
        }
        offset += lvl;
        w = next_w;
        h = next_h;
        skip += 1;
    }
    if skip == 0 {
        return None;
    }
    let mut tail = image.clone();
    tail.texture_descriptor.size.width = w;
    tail.texture_descriptor.size.height = h;
    tail.texture_descriptor.mip_level_count = desc.mip_level_count - skip;
    tail.data = Some(data[offset..].to_vec());
    Some(tail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    fn test_image(bytes: usize) -> Image {
        Image::new(
            Extent3d {
                width: 4,
                height: (bytes / 4).max(1) as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0u8; bytes],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        )
    }

    #[test]
    fn vram_tracker_and_mip_stream_enforce_budget_and_demote_with_hysteresis() {
        let mut tracker = TextureVramTracker::with_budget_bytes(1024);
        let mut state = MipStreamState::default();
        let mut images = Assets::<Image>::default();

        let h_near = images.add(test_image(64));
        let h_far = images.add(test_image(64));
        state.register(
            h_near.id(),
            "near.dds".into(),
            false,
            Some(512),
            test_image(64),
            &mut tracker,
        );
        state.register(
            h_far.id(),
            "far.dds".into(),
            false,
            Some(512),
            test_image(64),
            &mut tracker,
        );
        assert_eq!(tracker.base_texture_mem, 128);
        assert!(!tracker.over_budget());

        // Simulate both promoted to 800 bytes each (736 loaded delta each = 1472 > 1024 budget).
        if let Some(e) = state.entries.get_mut(&h_near.id()) {
            e.promoted = true;
            e.full_bytes = 800;
            e.min_dist_sq = 10.0 * 10.0;
            e.last_used_frame = 5;
            tracker.record_promote(e.base_bytes, e.full_bytes);
        }
        if let Some(e) = state.entries.get_mut(&h_far.id()) {
            e.promoted = true;
            e.full_bytes = 800;
            e.min_dist_sq = 90.0 * 90.0; // > DEMOTE_DIST_M (75 m)
            e.last_used_frame = 2;
            tracker.record_promote(e.base_bytes, e.full_bytes);
        }
        assert!(tracker.over_budget());

        let (_, demoted) = state.step(None, &mut tracker, &mut images, 8 * 1024 * 1024);
        assert_eq!(demoted, 1);
        assert!(!tracker.over_budget());
        assert!(!state.entries[&h_far.id()].promoted);
        assert!(state.entries[&h_near.id()].promoted);
    }

    #[test]
    fn mip_stream_rebinds_standard_and_bindless_materials_and_resets_distances() {
        use bevy::render::render_resource::TextureUsages;

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_asset::<viewer::uber::UberMaterial>();

        let full_img = test_image(800);
        let tail_img = test_image(64);
        let rt_img = Image::new(
            Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0u8; 16 * 16 * 4],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        let mut rt_img = rt_img;
        rt_img.texture_descriptor.usage =
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;

        let (tex_h, _rt_h, std_h, uber_h) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let tex_h = images.add(full_img.clone());
            let rt_h = images.add(rt_img);

            let mut std_mats = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
            let std_mat = StandardMaterial {
                base_color_texture: Some(tex_h.clone()),
                ..default()
            };
            let std_h = std_mats.add(std_mat.clone());

            let mut uber_mats = app
                .world_mut()
                .resource_mut::<Assets<viewer::uber::UberMaterial>>();
            let uber_h = uber_mats.add(viewer::uber::UberMaterial {
                base: std_mat,
                extension: viewer::bindless::Bindless(viewer::uber::UberMaterialExt {
                    spec_power_scale: 1.0,
                    apply_contrast_gamma: 0,
                    ramp_texture: Handle::default(),
                    env_diffuse: Handle::default(),
                    env_normal: Handle::default(),
                    local_lights: Handle::default(),
                    gobo_atlas_texture: Handle::default(),
                    falloff_ramp_texture: Handle::default(),
                    env_params1: Vec4::ZERO,
                    env_params2: Vec4::ZERO,
                    env_extra: Vec4::ZERO,
                }),
            });
            (tex_h, rt_h, std_h, uber_h)
        };

        let mut tracker = TextureVramTracker::with_budget_bytes(500);
        tracker.sync_render_targets(app.world().resource::<Assets<Image>>());
        assert_eq!(tracker.render_target_texture_mem, 16 * 16 * 4);

        let mut state = MipStreamState::default();
        state.register_resident_with_tail(
            tex_h.id(),
            "prop_d.dds".into(),
            false,
            Some(512),
            800,
            tail_img,
            &mut tracker,
        );
        // New entries must start at infinity, not 0.0.
        assert!(state.entries[&tex_h.id()].min_dist_sq.is_infinite());

        // Touch near, then reset distances to simulate camera moving away.
        state.touch_distance(tex_h.id(), 100.0);
        assert_eq!(state.entries[&tex_h.id()].min_dist_sq, 100.0);
        state.reset_distances();
        assert!(state.entries[&tex_h.id()].min_dist_sq.is_infinite());
        state.touch_distance(tex_h.id(), 100.0 * 100.0);

        // Flush initial AssetEvent::Added before demoting.
        app.update();

        // Over budget -> demote to tail_img (height 16 vs 200).
        {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let (_, demoted) = state.step(None, &mut tracker, &mut images, 8 * 1024 * 1024);
            assert_eq!(demoted, 1);
            assert_eq!(
                images
                    .get(tex_h.id())
                    .unwrap()
                    .texture_descriptor
                    .size
                    .height,
                16
            );
        }

        // Flush material rebinds and verify both StandardMaterial and Bindless UberMaterial
        // received AssetEvent::Modified.
        fn flush_sys(
            mut state: ResMut<MipStreamState>,
            mut rebind: viewer::materials::RebindMaterials,
        ) {
            if !state.resized_images.is_empty() || !state.pending_rebinds.is_empty() {
                let marked = state.flush_material_rebinds(&mut rebind);
                assert_eq!(marked, 2);
            }
        }
        app.insert_resource(state);
        app.add_systems(Update, flush_sys);
        app.update();

        let std_events = app
            .world()
            .resource::<Messages<AssetEvent<StandardMaterial>>>();
        let mut std_cursor = std_events.get_cursor();
        assert!(
            std_cursor.read(std_events).any(|e| matches!(
                e,
                AssetEvent::Modified { id } if *id == std_h.id()
            )),
            "StandardMaterial must be marked Modified when its texture is demoted"
        );

        let uber_events = app
            .world()
            .resource::<Messages<AssetEvent<viewer::uber::UberMaterial>>>();
        let mut uber_cursor = uber_events.get_cursor();
        assert!(
            uber_cursor.read(uber_events).any(|e| matches!(
                e,
                AssetEvent::Modified { id } if *id == uber_h.id()
            )),
            "Bindless UberMaterial must be marked Modified when its texture is demoted"
        );
    }
}
