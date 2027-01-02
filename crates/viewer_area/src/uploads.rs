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
//!
//! The textures of someone who is dressed while the player plays take the
//! same way in smaller slices ([`stage_worn`]).

use crate::prop_pace::Pace;
use bevy::asset::{AssetId, RenderAssetUsages};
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
    /// The textures of people who were dressed while the player plays.
    worn: VecDeque<(AssetId<Image>, Image, usize)>,
    worn_bytes: usize,
}

impl StagedUploads {
    /// Whether the arrival's meshes and images are all back. The textures of
    /// people dressed in play do not count, because no loading screen waits
    /// for them.
    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty() && self.images.is_empty() && self.touch.is_empty()
    }

    /// Whether so many textures of dressed people wait that the next person
    /// has to wait as well. People then become complete one after another,
    /// nearest first, and not all of them at the end.
    pub fn worn_queue_is_full(&self) -> bool {
        self.worn_bytes >= WORN_QUEUE_BYTES
    }
}

/// How many bytes of textures of dressed people may wait before the streamer
/// stops dressing more. One person can wear more than this.
const WORN_QUEUE_BYTES: usize = 16 * 1024 * 1024;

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

/// Image bytes handed back a frame while the player plays
/// (`OPENHERO_UPLOAD_PLAY_MB`, default 2 MB). No loading screen hides a long
/// frame then.
fn play_budget() -> usize {
    static VAL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| megabytes("OPENHERO_UPLOAD_PLAY_MB", 2))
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

/// The most that one frame hands back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    image_bytes: usize,
    /// Images and meshes together.
    bytes: usize,
    meshes: usize,
}

impl Piece {
    /// Nobody sees a long frame behind a loading screen. Every frame also takes
    /// its time for everything else in it, so the same work is done sooner in
    /// a few large pieces than in many small ones.
    fn at(pace: Pace) -> Self {
        let (bytes, meshes) = match pace {
            Pace::Play | Pace::Hurry => (byte_budget(), mesh_budget()),
            Pace::Loading => (3 * byte_budget(), 4 * mesh_budget()),
        };
        Self {
            image_bytes: pace.frame_bytes(),
            bytes,
            meshes,
        }
    }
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

/// The ids of the images there were before somebody was dressed.
pub struct ImagesBefore(bevy::platform::collections::HashSet<AssetId<Image>>);

impl ImagesBefore {
    pub fn take(images: &Assets<Image>) -> Self {
        Self(images.ids().collect())
    }
}

/// Takes the textures made since `before` out of `Assets` and queues them.
/// [`drain_staged`] hands them back a little each frame, because all textures
/// of a newly dressed person in one frame made that frame late.
///
/// What uses a texture waits until it is back. Bevy asks for it again every
/// frame, so nothing has to be marked changed here. The person's meshes stay
/// in `Assets`, where `merge_compatible_pieces` reads them. An image that the
/// main world keeps a copy of stays as well, because some code may read it.
pub fn stage_worn(before: &ImagesBefore, images: &mut Assets<Image>, staged: &mut StagedUploads) {
    if !enabled() {
        return;
    }
    let mut new: Vec<(AssetId<Image>, usize)> = images
        .iter()
        .filter(|(id, image)| {
            image.asset_usage == RenderAssetUsages::RENDER_WORLD && !before.0.contains(id)
        })
        .map(|(id, image)| (id, image_bytes(image)))
        .collect();
    // The largest first. Each piece needs several textures, and its small
    // ones come last, so the pieces appear at about the same time.
    new.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    for (id, bytes) in new {
        if let Some(image) = images.remove_untracked(id) {
            staged.worn_bytes += bytes;
            staged.worn.push_back((id, image, bytes));
        }
    }
}

/// Hands back `budget` bytes of the textures of dressed people. An image that
/// would pass the budget waits for the next frame. One that is larger than
/// the whole budget goes on its own.
fn hand_back_worn(staged: &mut StagedUploads, images: &mut Assets<Image>, budget: usize) {
    let mut bytes = 0usize;
    while let Some((_, _, size)) = staged.worn.front() {
        if bytes > 0 && bytes + size > budget {
            break;
        }
        let Some((id, image, size)) = staged.worn.pop_front() else {
            break;
        };
        bytes += size;
        staged.worn_bytes -= size;
        // A handle dropped meanwhile leaves the id stale: the image goes.
        let _ = images.insert(id, image);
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
    loading: Query<(), With<openhero_state::LoadingScreen>>,
) {
    if !staged.worn.is_empty() {
        hand_back_worn(&mut staged, &mut images, play_budget());
    }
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
    let most = Piece::at(if loading.is_empty() {
        Pace::Play
    } else {
        Pace::Loading
    });
    let mut bytes = 0usize;
    // Images first: the materials that use them wait for every texture. An
    // image that would take the frame past its budget waits for the next
    // one, so a large one (a terrain layer array, ~40 MB) goes on its own.
    while bytes < most.image_bytes {
        let fits = staged
            .images
            .front()
            .is_some_and(|(_, _, size)| bytes == 0 || bytes + size <= most.image_bytes);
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
    while bytes < most.bytes && count < most.meshes {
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

/// A texture is promoted to its full mips once its shorter side holds fewer
/// than this many texels for each pixel its prop covers on the screen. The
/// retail client promotes at the same figure.
pub const PROMOTE_TEXELS_PER_PIXEL: f32 = 2.0;

/// With the budget full, a texture may take the memory of another only when
/// the other has more than this many times its texels per pixel. The retail
/// client uses the same ratio, which keeps two textures from trading places
/// every frame.
pub const SWAP_RATIO: f32 = 2.0;

/// Promoted textures sent back to their tails in one frame, at most.
const MAX_DEMOTIONS_PER_FRAME: usize = 8;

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

/// A GPU-compressed diffuse whose low-mip tail a decode worker cut off and
/// put in place of the full image.
pub struct StreamedTail {
    /// The DDS file, which holds exactly the pixels the material draws.
    pub path: String,
    /// Whether the image is read as linear numbers and not as sRGB colour.
    pub linear: bool,
    pub full_max_side: Option<u32>,
    pub full_bytes: usize,
    /// The shorter side of the full image in texels.
    pub full_side: u32,
    pub image: Image,
}

/// Cooldown frames after demotion before an entry can promote again.
pub const REPROMOTE_COOLDOWN_FRAMES: u64 = 60;

/// Per-texture staged mip streaming state.
pub struct MipStreamEntry {
    pub path: String,
    pub linear: bool,
    pub full_max_side: Option<u32>,
    pub base_bytes: usize,
    pub full_bytes: usize,
    pub full_side: u32,
    pub promoted: bool,
    pub demoted_frame: Option<u64>,
    /// Texels of the full image's shorter side for each pixel the largest
    /// visible prop that wears it covers. Lower is needed more, and infinity
    /// means that no visible prop wears it.
    pub texels_per_pixel: f32,
    /// The file could not be read again, so the tail stays.
    pub failed: bool,
    pub base_image: Image,
    pub in_flight: Option<bevy::tasks::Task<Option<Image>>>,
}

impl MipStreamEntry {
    fn extra_bytes(&self) -> usize {
        self.full_bytes.saturating_sub(self.base_bytes)
    }

    fn wants_promotion(&self) -> bool {
        !self.promoted
            && !self.failed
            && self.in_flight.is_none()
            && self.texels_per_pixel < PROMOTE_TEXELS_PER_PIXEL
    }
}

/// Manages asynchronous high-mip promotion by on-screen size and demotion back
/// to low-mip base tails under [`TextureVramTracker`] budgets.
#[derive(Resource, Default)]
pub struct MipStreamState {
    pub entries: std::collections::HashMap<AssetId<Image>, MipStreamEntry>,
    pub entity_images: std::collections::HashMap<Entity, Vec<AssetId<Image>>>,
    /// Tails uploaded in place of a full image and not registered yet, by the
    /// name of their material. Two materials decoded side by side can read one
    /// file into two images, so the file's path would not tell them apart.
    pub tails: std::collections::HashMap<String, StreamedTail>,
    /// Images that are not streamed and are already counted as base memory.
    pub counted: HashSet<AssetId<Image>>,
    pub image_materials:
        std::collections::HashMap<AssetId<Image>, Vec<viewer::materials::MaterialAssetRef>>,
    pub pending_rebinds: VecDeque<viewer::materials::MaterialAssetRef>,
    pub pending_rebind_set: HashSet<viewer::materials::MaterialAssetRef>,
    pub resized_images: Vec<AssetId<Image>>,
    /// A prop was linked to a texture since the last pass over the visible
    /// props, so the next pass measures them even if the camera is still.
    pub needs_measure: bool,
    /// How often [`MipStreamState::begin_measure`] was called.
    pub passes: u64,
    pub frame: u64,
}

impl MipStreamState {
    /// Keeps the tail a worker cut for the material `name` until the first
    /// prop that wears it is drawn.
    pub fn add_tail(&mut self, name: &str, tail: StreamedTail) {
        self.tails.insert(name.to_string(), tail);
    }

    /// Registers a texture that was uploaded as a low-mip base tail so it can
    /// promote when its prop is large on the screen and demote under VRAM
    /// pressure. `live` is the image in use now. It carries the sampler the
    /// material gave it, and it may already be the full image.
    pub fn register(
        &mut self,
        id: AssetId<Image>,
        tail: StreamedTail,
        live: Option<&Image>,
        tracker: &mut TextureVramTracker,
    ) {
        if self.entries.contains_key(&id) {
            return;
        }
        let mut base_image = tail.image;
        let mut promoted = false;
        if let Some(live) = live {
            base_image.sampler = live.sampler.clone();
            promoted =
                live.texture_descriptor.size.width > base_image.texture_descriptor.size.width;
        }
        let base_bytes = image_bytes(&base_image);
        tracker.record_base(base_bytes);
        if promoted {
            tracker.record_promote(base_bytes, tail.full_bytes);
        }
        self.entries.insert(
            id,
            MipStreamEntry {
                path: tail.path,
                linear: tail.linear,
                full_max_side: tail.full_max_side,
                base_bytes,
                full_bytes: tail.full_bytes,
                full_side: tail.full_side,
                promoted,
                demoted_frame: None,
                texels_per_pixel: f32::INFINITY,
                failed: false,
                base_image,
                in_flight: None,
            },
        );
    }

    /// Counts an image that stays at full size as base memory, once.
    pub fn count_fixed(
        &mut self,
        id: AssetId<Image>,
        image: &Image,
        tracker: &mut TextureVramTracker,
    ) {
        if !self.entries.contains_key(&id) && self.counted.insert(id) {
            tracker.record_base(image_bytes(image));
        }
    }

    /// Records `img_id` as bound by `entity`, so a pass over the visible props
    /// measures all of the entity's tracked textures.
    pub fn link_entity_image(&mut self, entity: Entity, img_id: AssetId<Image>) {
        let list = self.entity_images.entry(entity).or_default();
        if !list.contains(&img_id) {
            list.push(img_id);
            self.needs_measure = true;
        }
    }

    /// Forgets a despawned prop.
    pub fn unlink_entity(&mut self, entity: Entity) {
        self.entity_images.remove(&entity);
    }

    /// Starts a fresh pass over the visible props, so textures whose props
    /// left the view can demote.
    pub fn begin_measure(&mut self) {
        self.needs_measure = false;
        self.passes += 1;
        for entry in self.entries.values_mut() {
            entry.texels_per_pixel = f32::INFINITY;
        }
    }

    /// Takes the size on the screen, in pixels, of a visible prop into account
    /// for every tracked texture it wears.
    pub fn measure_entity(&mut self, entity: Entity, pixels: f32) {
        let Some(ids) = self.entity_images.get(&entity) else {
            return;
        };
        for id in ids {
            if let Some(entry) = self.entries.get_mut(id) {
                let texels = entry.full_side as f32 / pixels.max(1e-5);
                entry.texels_per_pixel = entry.texels_per_pixel.min(texels);
            }
        }
    }

    /// Clears all tracked entries (e.g. on area unload) and resets base/loaded
    /// VRAM counters.
    pub fn clear(&mut self, tracker: &mut TextureVramTracker) {
        self.entries.clear();
        self.entity_images.clear();
        self.tails.clear();
        self.counted.clear();
        self.image_materials.clear();
        self.pending_rebinds.clear();
        self.pending_rebind_set.clear();
        self.resized_images.clear();
        self.needs_measure = false;
        tracker.base_texture_mem = 0;
        tracker.loaded_texture_mem = 0;
    }

    /// The promoted texture that is needed least, with its texels per pixel.
    fn least_needed(&self) -> Option<(AssetId<Image>, f32)> {
        self.entries
            .iter()
            .filter(|(_, e)| e.promoted)
            .map(|(&id, e)| (id, e.texels_per_pixel))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Bytes the promoted textures hold past their tails, with the ones on
    /// their way counted as well.
    fn committed_bytes(&self, tracker: &TextureVramTracker) -> usize {
        self.entries
            .values()
            .filter(|e| e.in_flight.is_some())
            .fold(tracker.loaded_texture_mem, |sum, e| {
                sum.saturating_add(e.extra_bytes())
            })
    }

    /// Returns `true` when any promotion task is in flight, any texture can be
    /// promoted now or after its cooldown, any material rebind is queued, or
    /// `tracker` is over its soft VRAM budget.
    pub fn has_pending_work(&self, tracker: Option<&TextureVramTracker>) -> bool {
        if !self.pending_rebinds.is_empty()
            || !self.resized_images.is_empty()
            || self.entries.values().any(|e| e.in_flight.is_some())
        {
            return true;
        }
        let least_needed = self.least_needed();
        if tracker.is_some_and(TextureVramTracker::over_budget) && least_needed.is_some() {
            return true;
        }
        let room = tracker.map_or(usize::MAX, |t| {
            t.soft_budget_bytes.saturating_sub(t.loaded_texture_mem)
        });
        // An entry that cools down counts too, because the frames it waits
        // for are counted only while this answers `true`.
        self.entries.values().any(|e| {
            e.wants_promotion()
                && (e.extra_bytes() <= room
                    || least_needed.is_some_and(|(_, t)| t > e.texels_per_pixel * SWAP_RATIO))
        })
    }

    /// Whether a texture that something in view needs at full size is on its
    /// way, or the next frame finds out which ones are needed.
    pub fn on_its_way(&self) -> bool {
        self.needs_measure
            || !self.resized_images.is_empty()
            || !self.pending_rebinds.is_empty()
            || self.entries.values().any(|e| e.in_flight.is_some())
    }

    /// Puts the tail of `id` back in place of its full image.
    fn demote(
        &mut self,
        id: AssetId<Image>,
        tracker: &mut TextureVramTracker,
        images: &mut Assets<Image>,
    ) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        let _ = images.insert(id, entry.base_image.clone());
        entry.promoted = false;
        entry.demoted_frame = Some(self.frame);
        tracker.record_demote(entry.base_bytes, entry.full_bytes);
        self.resized_images.push(id);
    }

    /// Polls finished promotion tasks within `byte_budget`, demotes the least
    /// needed textures when `tracker.over_budget()`, and starts promotions for
    /// the most needed ones while the budget has room or a much less needed
    /// texture can give its memory up. Returns `(promoted, demoted)`.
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

        // 1. Poll completed promotion tasks within the frame's byte budget.
        for (&id, entry) in &mut self.entries {
            if bytes_this_frame >= byte_budget {
                break;
            }
            let Some(task) = entry.in_flight.as_mut() else {
                continue;
            };
            let Some(result) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) else {
                continue;
            };
            entry.in_flight = None;
            let Some(full_img) = result else {
                entry.failed = true;
                continue;
            };
            let full_bytes = image_bytes(&full_img);
            let _ = images.insert(id, full_img);
            entry.full_bytes = full_bytes;
            entry.demoted_frame = None;
            entry.promoted = true;
            tracker.record_promote(entry.base_bytes, full_bytes);
            promoted += 1;
            self.resized_images.push(id);
            bytes_this_frame += full_bytes;
        }

        // 2. Send the least needed textures back to their tails while the soft
        // VRAM budget is exceeded.
        while demoted < MAX_DEMOTIONS_PER_FRAME && tracker.over_budget() {
            let Some((id, _)) = self.least_needed() else {
                break;
            };
            self.demote(id, tracker, images);
            demoted += 1;
        }

        // 3. Start promotions, most needed first.
        let Some(install) = install else {
            return (promoted, demoted);
        };
        let mut wanted: Vec<(AssetId<Image>, f32)> = self
            .entries
            .iter()
            .filter(|(_, e)| {
                e.wants_promotion()
                    && e.demoted_frame
                        .is_none_or(|f| self.frame.saturating_sub(f) >= REPROMOTE_COOLDOWN_FRAMES)
            })
            .map(|(&id, e)| (id, e.texels_per_pixel))
            .collect();
        wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
        let pace = Pace::now(wanted.len());
        for (id, texels) in wanted.into_iter().take(pace.promotions()) {
            let extra = self.entries.get(&id).map_or(0, MipStreamEntry::extra_bytes);
            let mut fits = false;
            loop {
                if self.committed_bytes(tracker).saturating_add(extra) <= tracker.soft_budget_bytes
                {
                    fits = true;
                    break;
                }
                let Some((other, other_texels)) = self.least_needed() else {
                    break;
                };
                if demoted >= MAX_DEMOTIONS_PER_FRAME || other_texels <= texels * SWAP_RATIO {
                    break;
                }
                self.demote(other, tracker, images);
                demoted += 1;
            }
            if !fits {
                // A smaller texture may still have room.
                continue;
            }
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            let install = install.clone();
            let path = entry.path.clone();
            let linear = entry.linear;
            let max_side = entry.full_max_side;
            let sampler = entry.base_image.sampler.clone();
            entry.in_flight = Some(pace.spawn(async move {
                let bytes = install.read(&path)?.ok()?;
                let gpu = fmt_swtor::dds::read_gpu(&bytes, max_side).ok()?;
                let mut img = viewer::dds::compressed_image(&gpu, linear);
                img.sampler = sampler;
                Some(img)
            }));
        }

        (promoted, demoted)
    }

    /// Marks up to [`Pace::rebinds`] materials referencing recently resized
    /// images as changed so Bevy rebinds their [`GpuImage`]s. More of them in
    /// one frame would make it long.
    pub fn flush_material_rebinds(
        &mut self,
        rebind: &mut viewer::materials::RebindMaterials,
    ) -> usize {
        if !self.resized_images.is_empty() {
            // Scanned anew each time: a drawn material is made from its
            // standard one a frame or more after the texture is registered,
            // and an index kept from before would miss it.
            rebind.collect_image_materials(&mut self.image_materials);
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
        let most = Pace::now(self.pending_rebinds.len()).rebinds();
        while marked < most {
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

    /// A texture of exactly `bytes` bytes that only the renderer keeps.
    fn worn_texture(bytes: usize) -> Image {
        Image::new(
            Extent3d {
                width: 1,
                height: (bytes / 4) as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0u8; bytes],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        )
    }

    impl StagedUploads {
        /// Fills the queue with one texture of a dressed person.
        pub fn fill_worn_queue(&mut self, images: &mut Assets<Image>) {
            let id = images.reserve_handle().id();
            self.worn
                .push_back((id, worn_texture(64), WORN_QUEUE_BYTES));
            self.worn_bytes = WORN_QUEUE_BYTES;
        }
    }

    #[test]
    fn a_frame_behind_a_loading_screen_hands_back_more() {
        const MB: usize = 1024 * 1024;
        // What the first frame hands back of 100 images with one MB each and of
        // 2,000 meshes, whose sizes are only written beside them.
        let first_frame = |loading: bool, mesh_bytes: usize| {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, AssetPlugin::default()))
                .init_asset::<Image>()
                .init_asset::<Mesh>()
                .init_resource::<viewer::drawn::DrawnFrames>()
                .add_systems(Update, drain_staged);
            if loading {
                app.world_mut().spawn(openhero_state::LoadingScreen);
            }
            let images = app.world().resource::<Assets<Image>>();
            let images: Vec<Handle<Image>> = (0..100).map(|_| images.reserve_handle()).collect();
            let meshes = app.world().resource::<Assets<Mesh>>();
            let meshes: Vec<Handle<Mesh>> = (0..2_000).map(|_| meshes.reserve_handle()).collect();
            app.insert_resource(StagedUploads {
                images: images
                    .iter()
                    .map(|image| (image.id(), worn_texture(4), MB))
                    .collect(),
                meshes: meshes
                    .iter()
                    .map(|mesh| (mesh.id(), Mesh::from(Cuboid::default()), mesh_bytes))
                    .collect(),
                ..default()
            });
            app.update();
            (
                app.world().resource::<Assets<Image>>().len(),
                app.world().resource::<Assets<Mesh>>().len(),
            )
        };
        // Small meshes are counted, and large ones fill what the images leave
        // of the bytes.
        assert_eq!(first_frame(false, 1), (8, 300));
        assert_eq!(first_frame(false, MB), (8, 24 - 8));
        assert_eq!(first_frame(true, 1), (32, 1_200));
        assert_eq!(first_frame(true, MB), (32, 72 - 32));
    }

    #[test]
    fn textures_of_a_dressed_person_come_back_a_little_each_frame() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>();
        let mut staged = StagedUploads::default();
        let (old, kept, small, large, middle, dropped) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let old = images.add(worn_texture(64));
            let before = ImagesBefore::take(&images);
            // The main world keeps this one's pixels, so code may read it.
            let mut readable = worn_texture(80);
            readable.asset_usage = RenderAssetUsages::default();
            let kept = images.add(readable);
            let small = images.add(worn_texture(100));
            let large = images.add(worn_texture(400));
            let middle = images.add(worn_texture(200));
            let dropped = images.add(worn_texture(300));
            stage_worn(&before, &mut images, &mut staged);
            (old, kept, small, large, middle, dropped)
        };
        let there = |app: &App, image: AssetId<Image>| {
            app.world()
                .resource::<Assets<Image>>()
                .get(image)
                .map(image_bytes)
        };
        assert_eq!(there(&app, old.id()), Some(64));
        assert_eq!(there(&app, kept.id()), Some(80));
        for image in [&small, &large, &middle, &dropped] {
            assert_eq!(there(&app, image.id()), None);
        }
        assert_eq!(staged.worn_bytes, 1000);
        assert!(staged.is_empty(), "no loading screen waits for them");

        // The person has gone again before this one was back.
        let gone = dropped.id();
        drop(dropped);
        app.update();

        let mut frame = |app: &mut App| {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            hand_back_worn(&mut staged, &mut images, 350);
            staged.worn_bytes
        };
        // The largest first, even though it is over the budget by itself.
        assert_eq!(frame(&mut app), 600);
        assert_eq!(there(&app, large.id()), Some(400));
        // The next has 300 bytes, and 200 more would pass the budget.
        assert_eq!(frame(&mut app), 300);
        assert_eq!(there(&app, gone), None);
        assert_eq!(there(&app, middle.id()), None);
        // 200 and 100 bytes together.
        assert_eq!(frame(&mut app), 0);
        assert_eq!(there(&app, middle.id()), Some(200));
        assert_eq!(there(&app, small.id()), Some(100));
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 5);
    }

    fn test_tail(path: &str, bytes: usize, full_bytes: usize) -> StreamedTail {
        StreamedTail {
            path: path.into(),
            linear: false,
            full_max_side: Some(512),
            full_bytes,
            full_side: 512,
            image: test_image(bytes),
        }
    }

    #[test]
    fn vram_tracker_and_mip_stream_enforce_budget_and_demote_with_hysteresis() {
        let mut tracker = TextureVramTracker::with_budget_bytes(1024);
        let mut state = MipStreamState::default();
        let mut images = Assets::<Image>::default();

        // Both are live at 800 bytes, 736 past their tails: 1472 > 1024.
        let h_near = images.add(test_image(800));
        let h_far = images.add(test_image(800));
        for (h, path) in [(&h_near, "near.dds"), (&h_far, "far.dds")] {
            let mut live = test_image(800);
            live.texture_descriptor.size.width = 8;
            state.register(h.id(), test_tail(path, 64, 800), Some(&live), &mut tracker);
            assert!(state.entries[&h.id()].promoted);
        }
        assert_eq!(tracker.base_texture_mem, 128);
        assert!(tracker.over_budget());

        let (near, far) = (
            Entity::from_raw_u32(1).unwrap(),
            Entity::from_raw_u32(2).unwrap(),
        );
        state.link_entity_image(near, h_near.id());
        state.link_entity_image(far, h_far.id());
        state.measure_entity(near, 900.0);
        state.measure_entity(far, 20.0);

        let (_, demoted) = state.step(None, &mut tracker, &mut images, 8 * 1024 * 1024);
        assert_eq!(demoted, 1);
        assert!(!tracker.over_budget());
        assert!(!state.entries[&h_far.id()].promoted);
        assert!(state.entries[&h_near.id()].promoted);
    }

    #[test]
    fn promotion_follows_size_on_screen_and_respects_the_budget() {
        let mut tracker = TextureVramTracker::with_budget_bytes(800);
        let mut state = MipStreamState::default();
        let mut images = Assets::<Image>::default();
        let small = images.add(test_image(64));
        let large = images.add(test_image(64));
        state.register(small.id(), test_tail("s.dds", 64, 800), None, &mut tracker);
        state.register(large.id(), test_tail("l.dds", 64, 800), None, &mut tracker);
        let (a, b) = (
            Entity::from_raw_u32(1).unwrap(),
            Entity::from_raw_u32(2).unwrap(),
        );
        state.link_entity_image(a, small.id());
        state.link_entity_image(b, large.id());
        assert!(state.needs_measure);
        state.begin_measure();
        assert!(!state.needs_measure);

        // A 512 texel side needs more than 256 pixels, at any distance.
        state.measure_entity(a, 255.0);
        assert!(!state.has_pending_work(Some(&tracker)));
        state.measure_entity(a, 257.0);
        assert!(state.has_pending_work(Some(&tracker)));

        // With the budget full, only a texture with less than half the texels
        // per pixel takes the place of the promoted one.
        let entry = state.entries.get_mut(&small.id()).unwrap();
        entry.promoted = true;
        tracker.record_promote(64, 800);
        state.measure_entity(b, 400.0);
        assert!(!state.has_pending_work(Some(&tracker)));
        state.measure_entity(b, 600.0);
        assert!(state.has_pending_work(Some(&tracker)));

        // A demoted texture still counts as work while it cools down, because
        // its cooldown is counted in steps.
        state.demote(small.id(), &mut tracker, &mut images);
        state.resized_images.clear();
        state.entries.get_mut(&large.id()).unwrap().failed = true;
        assert!(state.has_pending_work(Some(&tracker)));
    }

    #[test]
    fn a_full_size_texture_is_on_its_way_until_it_is_there_or_known_to_be_missing() {
        let dir = std::env::temp_dir().join(format!("openhero-on-its-way-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = std::sync::Arc::new(tor_vfs::Install::open(&dir).unwrap());
        let mut tracker = TextureVramTracker::with_budget_bytes(100_000);
        let mut state = MipStreamState::default();
        let mut images = Assets::<Image>::default();
        let image = images.add(worn_texture(64));
        assert!(!state.on_its_way());

        let tail = StreamedTail {
            path: "missing.dds".into(),
            linear: false,
            full_max_side: Some(512),
            full_bytes: 800,
            full_side: 512,
            image: worn_texture(64),
        };
        state.register(image.id(), tail, None, &mut tracker);
        let prop = Entity::from_raw_u32(1).unwrap();
        state.link_entity_image(prop, image.id());
        assert!(state.on_its_way(), "nobody knows yet how large the prop is");
        state.begin_measure();
        state.measure_entity(prop, 100.0);
        assert!(!state.on_its_way(), "the small texture is enough for it");

        state.measure_entity(prop, 600.0);
        state.step(Some(&install), &mut tracker, &mut images, 1 << 20);
        assert!(state.on_its_way(), "a worker reads the large one");
        let asked = std::time::Instant::now();
        while state.on_its_way() {
            assert!(asked.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(1));
            state.step(Some(&install), &mut tracker, &mut images, 1 << 20);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn registered_tail_takes_the_live_sampler() {
        let mut tracker = TextureVramTracker::with_budget_bytes(1024);
        let mut state = MipStreamState::default();
        let mut images = Assets::<Image>::default();
        let mut live = test_image(64);
        live.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            anisotropy_clamp: 16,
            ..default()
        });
        let h = images.add(live);
        state.register(
            h.id(),
            test_tail("a.dds", 64, 800),
            images.get(&h),
            &mut tracker,
        );
        let entry = &state.entries[&h.id()];
        assert!(!entry.promoted);
        assert!(matches!(
            &entry.base_image.sampler,
            bevy::image::ImageSampler::Descriptor(d) if d.anisotropy_clamp == 16
        ));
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
                extension: viewer::bindless::Bindless(viewer::uber::UberMaterialExt::default()),
            });
            (tex_h, rt_h, std_h, uber_h)
        };

        let mut tracker = TextureVramTracker::with_budget_bytes(500);
        tracker.sync_render_targets(app.world().resource::<Assets<Image>>());
        assert_eq!(tracker.render_target_texture_mem, 16 * 16 * 4);

        let mut state = MipStreamState::default();
        let mut live = full_img;
        live.texture_descriptor.size.width = 8;
        state.register(
            tex_h.id(),
            test_tail("prop_d.dds", 64, 800),
            Some(&live),
            &mut tracker,
        );
        // New entries must start at infinity, not 0.0.
        assert!(state.entries[&tex_h.id()].texels_per_pixel.is_infinite());

        // Measure a near prop, then start a new pass as if it left the view.
        let prop = Entity::from_raw_u32(1).unwrap();
        state.link_entity_image(prop, tex_h.id());
        state.measure_entity(prop, 512.0);
        assert_eq!(state.entries[&tex_h.id()].texels_per_pixel, 1.0);
        state.begin_measure();
        assert!(state.entries[&tex_h.id()].texels_per_pixel.is_infinite());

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

    #[test]
    fn rebind_reaches_a_material_made_after_an_earlier_scan() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>();
        let tex = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(test_image(64));
        let add_material = |app: &mut App| {
            app.world_mut()
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial {
                    base_color_texture: Some(tex.clone()),
                    ..default()
                })
        };
        fn flush_sys(
            mut state: ResMut<MipStreamState>,
            mut rebind: viewer::materials::RebindMaterials,
        ) {
            state.flush_material_rebinds(&mut rebind);
        }
        app.insert_resource(MipStreamState::default());
        app.add_systems(Update, flush_sys);
        let _first = add_material(&mut app);
        app.world_mut()
            .resource_mut::<MipStreamState>()
            .resized_images
            .push(tex.id());
        app.update();

        let later = add_material(&mut app);
        app.update();
        app.world_mut()
            .resource_mut::<MipStreamState>()
            .resized_images
            .push(tex.id());
        app.update();
        let events = app
            .world()
            .resource::<Messages<AssetEvent<StandardMaterial>>>();
        let mut cursor = events.get_cursor();
        assert!(
            cursor
                .read(events)
                .any(|e| matches!(e, AssetEvent::Modified { id } if *id == later.id())),
            "a material made after the first scan must be rebound"
        );
    }
}
