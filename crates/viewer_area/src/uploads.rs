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
pub(crate) struct Snapshot {
    meshes: HashSet<AssetId<Mesh>>,
    images: HashSet<AssetId<Image>>,
}

impl Snapshot {
    pub(crate) fn take(meshes: &Assets<Mesh>, images: &Assets<Image>) -> Self {
        Self {
            meshes: meshes.ids().collect(),
            images: images.ids().collect(),
        }
    }
}

/// Meshes and images waiting to be handed back to `Assets`.
#[derive(Resource, Default)]
pub(crate) struct StagedUploads {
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
    pub(crate) fn is_empty(&self) -> bool {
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
fn image_budget() -> usize {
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

fn image_bytes(image: &Image) -> usize {
    image.data.as_ref().map_or(0, Vec::len)
}

/// Takes the meshes and images made since `before` out of `Assets` and
/// queues them. Their handles stay valid; what draws them waits until they
/// are back.
pub(crate) fn stage_new(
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
pub(crate) fn drain_staged(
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
