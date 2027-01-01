use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, Extent3d,
    RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError, TextureDimension,
    TextureFormat,
};
use bevy::shader::{ShaderDefVal, ShaderRef};
use fmt_swtor::fxspec::Curve;
use swtor_combat_data::appearance_script::ScriptPlan;
use swtor_combat_data::fx::{ParticleTree, ResolvedEmitter, ResolvedFx};
use viewer::state::SharedInstall;

use super::particle_sim::simulated_kind;

/// Cached `.dds` effect textures (including hue-baked and masked variants) and `.gr2` meshes.
#[derive(Resource, Default)]
pub struct FxTextureCache {
    pub(super) by_key: HashMap<(String, u64), Option<Handle<Image>>>,
    #[allow(clippy::type_complexity)]
    pub(super) models: HashMap<String, Option<Vec<(String, Handle<Mesh>)>>>,
    /// The six faces an attached `*CUBE*` projector draws its volume with.
    pub(super) volume: Option<Handle<Mesh>>,
    pub(super) install_attached: bool,
    pub(super) billboard_materials:
        HashMap<super::particle_sim::BillboardBatchKey, Handle<SoftParticleMaterial>>,
    /// The lighting ramp of the room the camera is in, for lit particles.
    /// The image keeps its handle while its contents follow the room.
    pub(super) room_ramp: Option<Handle<Image>>,
    /// The solid world materials of effect models, such as a ship's hull,
    /// made as the area's props make theirs.
    pub(super) world: viewer::materials::Library,
    /// The same materials in the colour an effect gives its model, by the
    /// material's name and the colour's bits.
    pub(super) world_tinted: HashMap<(String, [u32; 3]), Handle<StandardMaterial>>,
    /// The names of the world materials whose files are read, in lower case.
    surfaces_read: HashSet<String>,
}

/// How many decoded texels the effects' world materials keep in system memory
/// before they are dropped. The GPU keeps its own copy.
const WORLD_TEXELS_KEPT: usize = 32 * 1024 * 1024;

/// Gives the effect cache the room ramp that lit particles sample.
pub fn follow_room_ramp(
    ramp: Option<Res<viewer::uber::SwtorRampTexture>>,
    mut cache: ResMut<FxTextureCache>,
) {
    if let Some(ramp) = ramp
        && cache.room_ramp.as_ref() != Some(&ramp.handle)
    {
        cache.room_ramp = Some(ramp.handle.clone());
    }
}

const KEY_REPEAT: u64 = 0x5245_5045_4154u64;
const KEY_CLAMP: u64 = 0x43_4c41_4d50u64;
const KEY_REPEAT_LINEAR: u64 = 0x5245_5045_4154_4c4eu64;
const KEY_CLAMP_LINEAR: u64 = 0x434c_414d_504c_4e00u64;

/// A file that an effect needs, and what is made of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PrewarmJob {
    TextureOpt {
        path: String,
        key_hash: u64,
    },
    TextureAddressed {
        path: String,
        repeat: bool,
        linear: bool,
        key_hash: u64,
    },
    TextureMasked {
        path: String,
        mask_path: String,
        key_hash: u64,
    },
    Model {
        path: String,
    },
    WorldSurface {
        name: String,
    },
}

enum PrewarmedAsset {
    Texture((String, u64), Option<Image>),
    Model(String, Option<Vec<(String, Mesh)>>),
    WorldSurface(String, Box<viewer::materials::DecodedPropMaterial>),
}

/// How many threads read the files of effects.
const READERS: usize = 3;

#[derive(Default)]
struct PrewarmInner {
    install: Option<Arc<tor_vfs::Install>>,
    seen_tex: HashSet<(String, u64)>,
    seen_models: HashSet<String>,
    seen_surfaces: HashSet<String>,
    pending: VecDeque<PrewarmJob>,
    completed: Vec<PrewarmedAsset>,
    /// How many threads were started.
    workers: usize,
}

impl PrewarmInner {
    /// Notes that somebody asked for the file. Answers whether nobody did
    /// before.
    fn first_asked(&mut self, job: &PrewarmJob) -> bool {
        match job {
            PrewarmJob::TextureOpt { path, key_hash }
            | PrewarmJob::TextureAddressed { path, key_hash, .. }
            | PrewarmJob::TextureMasked { path, key_hash, .. } => {
                self.seen_tex.insert((path.clone(), *key_hash))
            }
            PrewarmJob::Model { path } => self.seen_models.insert(path.clone()),
            PrewarmJob::WorldSurface { name } => {
                self.seen_surfaces.insert(name.to_ascii_lowercase())
            }
        }
    }

    /// Queues the file unless somebody asked for it before.
    fn push(&mut self, job: PrewarmJob) {
        if self.first_asked(&job) {
            self.pending.push_back(job);
        }
    }

    /// Has the files read before all others. One that a thread already works
    /// on, or has read, is not read again.
    fn read_first(&mut self, files: &[PrewarmJob]) {
        for job in files.iter().rev() {
            let next = if self.first_asked(job) {
                Some(job.clone())
            } else {
                let queued = self.pending.iter().position(|other| other == job);
                queued.and_then(|at| self.pending.remove(at))
            };
            if let Some(next) = next {
                self.pending.push_front(next);
            }
        }
    }
}

struct PrewarmState {
    inner: Mutex<PrewarmInner>,
    wake: Condvar,
}

static PREWARM: OnceLock<PrewarmState> = OnceLock::new();
static PREWARM_READY: AtomicBool = AtomicBool::new(false);

fn prewarm_state() -> &'static PrewarmState {
    PREWARM.get_or_init(|| PrewarmState {
        inner: Mutex::new(PrewarmInner::default()),
        wake: Condvar::new(),
    })
}

/// Starts the threads that read the files, as far as there is work for them,
/// and wakes them.
fn start_readers(state: &PrewarmState, inner: &mut PrewarmInner) {
    if inner.install.is_none() || inner.pending.is_empty() {
        return;
    }
    while inner.workers < READERS.min(inner.pending.len()) {
        inner.workers += 1;
        start_reader();
    }
    state.wake.notify_all();
}

fn start_reader() {
    let _ = std::thread::Builder::new()
        .name("fx-prewarm".into())
        .spawn(|| {
            tor_vfs::priority::background();
            let state = prewarm_state();
            loop {
                let (job, install) = {
                    let mut guard = state.inner.lock().unwrap();
                    loop {
                        if let Some(inst) = guard.install.clone()
                            && let Some(job) = guard.pending.pop_front()
                        {
                            break (job, inst);
                        }
                        guard = state.wake.wait(guard).unwrap();
                    }
                };
                let asset = match job {
                    PrewarmJob::TextureOpt { path, key_hash } => {
                        let img = install
                            .read(&path)
                            .and_then(Result::ok)
                            .and_then(|bytes| decode_dds_to_image(&bytes));
                        PrewarmedAsset::Texture((path, key_hash), img)
                    }
                    PrewarmJob::TextureAddressed {
                        path,
                        repeat,
                        linear,
                        key_hash,
                    } => {
                        let img = install
                            .read(&path)
                            .and_then(Result::ok)
                            .and_then(|bytes| build_addressed_image_fmt(&bytes, repeat, linear));
                        PrewarmedAsset::Texture((path, key_hash), img)
                    }
                    PrewarmJob::TextureMasked {
                        path,
                        mask_path,
                        key_hash,
                    } => {
                        let mask_dds = install
                            .read(&mask_path)
                            .and_then(Result::ok)
                            .and_then(|bytes| fmt_swtor::dds::read(&bytes).ok());
                        let img = install
                            .read(&path)
                            .and_then(Result::ok)
                            .and_then(|bytes| build_masked_image(&bytes, mask_dds.as_ref()));
                        PrewarmedAsset::Texture((path, key_hash), img)
                    }
                    PrewarmJob::Model { path } => {
                        let meshes = install
                            .read(&path)
                            .and_then(Result::ok)
                            .and_then(|bytes| build_model_meshes(&bytes));
                        PrewarmedAsset::Model(path, meshes)
                    }
                    PrewarmJob::WorldSurface { name } => {
                        let made =
                            viewer::materials::decode_named_maps_with_images(&install, &name);
                        PrewarmedAsset::WorldSurface(name.to_ascii_lowercase(), Box::new(made))
                    }
                };
                let mut guard = state.inner.lock().unwrap();
                guard.completed.push(asset);
                PREWARM_READY.store(true, Ordering::Release);
            }
        });
}

fn push_tex_opt(inner: &mut PrewarmInner, path: &str) {
    if path.is_empty() {
        return;
    }
    inner.push(PrewarmJob::TextureOpt {
        path: path.to_string(),
        key_hash: 0,
    });
}

fn addressed_key_hash(repeat: bool, linear: bool) -> u64 {
    match (repeat, linear) {
        (true, false) => KEY_REPEAT,
        (false, false) => KEY_CLAMP,
        (true, true) => KEY_REPEAT_LINEAR,
        (false, true) => KEY_CLAMP_LINEAR,
    }
}

fn push_tex_addressed(inner: &mut PrewarmInner, path: &str, repeat: bool, linear: bool) {
    if path.is_empty() {
        return;
    }
    inner.push(PrewarmJob::TextureAddressed {
        path: path.to_string(),
        repeat,
        linear,
        key_hash: addressed_key_hash(repeat, linear),
    });
}

/// Whether a projector layer scrolls, tiles or mirrors its picture. Such a
/// layer reads outside the picture's 0 to 1 range, so it needs a repeating
/// texture.
pub(super) fn projector_uv_moves(scroll: [f32; 2], tile: [f32; 2]) -> bool {
    scroll != [0.0; 2] || tile != [1.0; 2]
}

/// Queues a projector layer's picture under the key that
/// [`FxTextureCache::texture_projector`] looks up.
fn push_tex_projector(inner: &mut PrewarmInner, path: &str, scrolling: bool) {
    if scrolling {
        push_tex_addressed(inner, path, true, false);
    } else {
        push_tex_opt(inner, path);
    }
}

fn push_tex_masked(inner: &mut PrewarmInner, diffuse: Option<&str>, mask: Option<&str>) {
    let Some(path) = diffuse.filter(|p| !p.is_empty()) else {
        return;
    };
    let Some(mask_path) = mask.filter(|m| !m.is_empty()) else {
        push_tex_opt(inner, path);
        return;
    };
    inner.push(PrewarmJob::TextureMasked {
        path: path.to_string(),
        mask_path: mask_path.to_string(),
        key_hash: hash_str_opt(Some(mask_path)),
    });
}

fn push_model(inner: &mut PrewarmInner, path: &str) {
    if path.is_empty() {
        return;
    }
    inner.push(PrewarmJob::Model {
        path: path.to_string(),
    });
}

/// Queues a world material that an effect's model wears.
fn push_world_surface(inner: &mut PrewarmInner, name: &str) {
    inner.push(PrewarmJob::WorldSurface {
        name: name.to_string(),
    });
}

fn push_anim_vfx_textures(inner: &mut PrewarmInner, vfx: Option<&fmt_swtor::mat::AnimVfx>) {
    let Some(vfx) = vfx else {
        return;
    };
    for p in [
        vfx.rotation_map1.as_deref(),
        vfx.animated_texture1.as_deref(),
        vfx.animated_texture2.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let norm = fmt_swtor::fxspec::normalize_fx_path(p, "/resources")
            .unwrap_or_else(|| format!("/{p}"));
        push_tex_addressed(inner, &norm, true, true);
    }
}

fn push_anim_layers_textures(
    inner: &mut PrewarmInner,
    layers: Option<&fmt_swtor::mat::AnimLayers>,
) {
    let Some(layers) = layers else {
        return;
    };
    for p in [
        Some(layers.layer1.as_str()),
        layers.layer2.as_deref(),
        layers.fresnel.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let norm = fmt_swtor::fxspec::normalize_fx_path(p, "/resources")
            .unwrap_or_else(|| format!("/{p}"));
        push_tex_addressed(inner, &norm, true, true);
    }
}

/// Queues the files of the particles that `tree` emits. Particles can emit
/// others while they live.
fn push_particle_files(inner: &mut PrewarmInner, e: &ResolvedEmitter, tree: &ParticleTree) {
    if simulated_kind(tree).is_none() {
        return;
    }
    let picture =
        |path: &str| fmt_swtor::fxspec::normalize_fx_path(path, "/resources/art/fx/texture");
    let mut next = tree.child.as_deref();
    while let Some(child) = next {
        next = child.child.as_deref();
        let p = &child.spec;
        if let Some(norm) = p.texture.as_deref().and_then(picture) {
            push_tex_addressed(inner, &norm, false, false);
        }
        // The second picture masks the first one.
        if let Some(norm) = p.texture2.as_deref().and_then(picture) {
            push_tex_addressed(inner, &norm, false, true);
        }
        if p.do_trail {
            if let Some(norm) = p.trail_texture.as_deref().and_then(picture) {
                push_tex_addressed(inner, &norm, false, false);
            }
            for (_, tex) in &e.weapon_color_trail_textures {
                push_tex_addressed(inner, tex, false, false);
            }
        }
        if let Some(gr2) = p.granny_file.as_deref()
            && let Some(norm) = fmt_swtor::fxspec::normalize_fx_path(gr2, "/resources")
        {
            push_model(inner, &norm);
        }
    }
}

/// Queues every file that `fx` asks for when its nodes start. An effect that is
/// started waits for these, so one that is missing here is read on the main
/// thread.
fn collect_fx_prewarm_jobs(inner: &mut PrewarmInner, fx: &ResolvedFx, depth: usize) {
    if depth > 4 {
        return;
    }
    for e in &fx.emitters {
        if let Some(tree) = e.tree.as_ref().filter(|t| simulated_kind(t).is_some()) {
            push_particle_files(inner, e, tree);
            if let Some(at_death) = &e.emit_at_death_tree {
                push_particle_files(inner, e, at_death);
            }
            for (_, tex) in &e.weapon_color_textures {
                push_tex_addressed(inner, tex, false, false);
            }
            for slot in &e.particle_model_materials {
                push_tex_masked(
                    inner,
                    slot.diffuse_texture.as_deref(),
                    slot.mask_texture.as_deref(),
                );
                push_anim_vfx_textures(inner, slot.anim_vfx.as_ref());
                push_anim_layers_textures(inner, slot.anim_layers.as_ref());
            }
        }
        if let Some(sub_fx) = &e.particle_fx {
            collect_fx_prewarm_jobs(inner, sub_fx, depth + 1);
        }
    }
    for m in &fx.models {
        push_model(inner, &m.resource);
        let as_surface =
            |slot: &swtor_combat_data::fx::ResolvedModelMaterial| drawn_as_surface(m, slot);
        // A model whose main material is a world surface never draws the
        // colour map by itself.
        if !main_material(m).is_some_and(as_surface) {
            push_tex_masked(
                inner,
                m.diffuse_texture.as_deref(),
                m.mask_texture.as_deref(),
            );
        }
        if distorts(m) {
            // It asks for both of its pictures on their own as well.
            push_tex_opt(inner, m.diffuse_texture.as_deref().unwrap_or(""));
            push_tex_opt(inner, m.mask_texture.as_deref().unwrap_or(""));
        }
        // The model itself moves as its first material does, even when that
        // one is hidden.
        if let Some(slot) = m.materials.first().filter(|slot| !slot.world_surface) {
            push_anim_vfx_textures(inner, slot.anim_vfx.as_ref());
            push_anim_layers_textures(inner, slot.anim_layers.as_ref());
        }
        for slot in &m.materials {
            if slot.hidden {
                continue;
            }
            if as_surface(slot) {
                push_world_surface(inner, &slot.material_name);
                continue;
            }
            push_tex_masked(
                inner,
                slot.diffuse_texture.as_deref(),
                slot.mask_texture.as_deref(),
            );
            push_anim_vfx_textures(inner, slot.anim_vfx.as_ref());
            push_anim_layers_textures(inner, slot.anim_layers.as_ref());
        }
    }
    for p in &fx.projectors {
        if let Some(tex) = p.texture.as_deref() {
            let scrolling = projector_uv_moves([p.u_scroll, p.v_scroll], [p.u_tile, p.v_tile]);
            push_tex_projector(inner, tex, scrolling);
        }
        if let Some(l1) = &p.layer1
            && let Some(tex) = l1.texture.as_deref()
        {
            let scrolling = projector_uv_moves([l1.u_scroll, l1.v_scroll], [l1.u_tile, l1.v_tile]);
            push_tex_projector(inner, tex, scrolling);
        }
    }
    for z in &fx.lightning {
        if let Some(tex) = z.texture.as_deref() {
            push_tex_addressed(inner, tex, z.spec.tile_texture, false);
        }
    }
}

/// Queues textures and models referenced by resolved ability script plans for
/// non-blocking background pre-warming.
pub(super) fn enqueue_prewarm_plans(plans: &[Arc<ScriptPlan>]) {
    let state = prewarm_state();
    let mut guard = state.inner.lock().unwrap();
    let before = guard.pending.len();
    for plan in plans {
        for fx in plan
            .effects
            .iter()
            .chain(plan.voices.iter())
            .chain(plan.weapons.iter())
            .flatten()
        {
            collect_fx_prewarm_jobs(&mut guard, fx, 0);
        }
    }
    if guard.pending.len() > before {
        start_readers(state, &mut guard);
    }
}

/// Has the files read before those of every other effect.
pub(super) fn read_first(files: &[PrewarmJob]) {
    let state = prewarm_state();
    let mut guard = state.inner.lock().unwrap();
    guard.read_first(files);
    start_readers(state, &mut guard);
}

/// Decodes a `.dds` texture, routing unmodified `BC1`/`BC3` images through
/// [`fmt_swtor::dds::read_gpu`] + [`viewer::dds::compressed_image`] with
/// `RenderAssetUsages::RENDER_WORLD`, while keeping `Bc5` and uncompressed
/// textures on the RGBA8 CPU decode path.
pub(super) fn decode_dds_to_image(bytes: &[u8]) -> Option<Image> {
    decode_dds_to_image_linear(bytes, false)
}

/// Decodes a `.dds` texture with explicit sRGB (`linear = false`) or linear
/// (`linear = true`) format selection.
pub(super) fn decode_dds_to_image_linear(bytes: &[u8], linear: bool) -> Option<Image> {
    if let Ok(gpu) = fmt_swtor::dds::read_gpu(bytes, None)
        && matches!(
            gpu.format,
            fmt_swtor::dds::GpuFormat::Bc1 | fmt_swtor::dds::GpuFormat::Bc3
        )
    {
        return Some(viewer::dds::compressed_image(&gpu, linear));
    }
    let dds = fmt_swtor::dds::read(bytes).ok()?;
    Some(Image::new(
        Extent3d {
            width: dds.width,
            height: dds.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        dds.rgba,
        if linear {
            TextureFormat::Rgba8Unorm
        } else {
            TextureFormat::Rgba8UnormSrgb
        },
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    ))
}

fn build_addressed_image_fmt(bytes: &[u8], repeat: bool, linear: bool) -> Option<Image> {
    let mode = if repeat {
        bevy::image::ImageAddressMode::Repeat
    } else {
        bevy::image::ImageAddressMode::ClampToEdge
    };
    let mut image = decode_dds_to_image_linear(bytes, linear)?;
    image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        address_mode_u: mode,
        address_mode_v: mode,
        mag_filter: bevy::image::ImageFilterMode::Linear,
        min_filter: bevy::image::ImageFilterMode::Linear,
        mipmap_filter: bevy::image::ImageFilterMode::Linear,
        ..default()
    });
    Some(image)
}

fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r5 = (u16::from(r) >> 3) & 0x1f;
    let g6 = (u16::from(g) >> 2) & 0x3f;
    let b5 = (u16::from(b) >> 3) & 0x1f;
    (r5 << 11) | (g6 << 5) | b5
}

fn unpack_rgb565(c: u16) -> [i32; 3] {
    let r = ((c >> 11) & 0x1f) as i32;
    let g = ((c >> 5) & 0x3f) as i32;
    let b = (c & 0x1f) as i32;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

fn encode_rgba_to_bc3(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let bw = (width / 4) as usize;
    let bh = (height / 4) as usize;
    let w = width as usize;
    let mut out = Vec::with_capacity(bw * bh * 16);
    for by in 0..bh {
        for bx in 0..bw {
            let mut a_min = 255u8;
            let mut a_max = 0u8;
            let mut l_min = i32::MAX;
            let mut l_max = i32::MIN;
            let mut c_min = [0u8; 3];
            let mut c_max = [0u8; 3];
            let mut block = [[0u8; 4]; 16];
            for py in 0..4 {
                for px in 0..4 {
                    let idx = ((by * 4 + py) * w + (bx * 4 + px)) * 4;
                    let p = [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]];
                    block[py * 4 + px] = p;
                    a_min = a_min.min(p[3]);
                    a_max = a_max.max(p[3]);
                    let lum = 77 * i32::from(p[0]) + 150 * i32::from(p[1]) + 29 * i32::from(p[2]);
                    if lum < l_min {
                        l_min = lum;
                        c_min = [p[0], p[1], p[2]];
                    }
                    if lum > l_max {
                        l_max = lum;
                        c_max = [p[0], p[1], p[2]];
                    }
                }
            }
            // BC3 alpha block (8 bytes): 8-alpha interpolation (a0 >= a1).
            out.push(a_max);
            out.push(a_min);
            if a_max == a_min {
                out.extend_from_slice(&[0u8; 6]);
            } else {
                let span = u32::from(a_max - a_min);
                let mut abits = 0u64;
                for (i, p) in block.iter().enumerate() {
                    let t = (u32::from(p[3] - a_min) * 7 + span / 2) / span;
                    let code = match t {
                        7 => 0u64,
                        0 => 1u64,
                        _ => u64::from(8 - t),
                    };
                    abits |= code << (i * 3);
                }
                out.extend_from_slice(&abits.to_le_bytes()[..6]);
            }
            // BC3 color block (8 bytes): 4-color mode (c0 >= c1).
            let mut c0 = pack_rgb565(c_max[0], c_max[1], c_max[2]);
            let mut c1 = pack_rgb565(c_min[0], c_min[1], c_min[2]);
            if c0 < c1 {
                std::mem::swap(&mut c0, &mut c1);
            }
            out.extend_from_slice(&c0.to_le_bytes());
            out.extend_from_slice(&c1.to_le_bytes());
            if c0 == c1 {
                out.extend_from_slice(&[0u8; 4]);
            } else {
                let p0 = unpack_rgb565(c0);
                let p1 = unpack_rgb565(c1);
                let palette = [
                    p0,
                    p1,
                    [
                        (2 * p0[0] + p1[0]) / 3,
                        (2 * p0[1] + p1[1]) / 3,
                        (2 * p0[2] + p1[2]) / 3,
                    ],
                    [
                        (p0[0] + 2 * p1[0]) / 3,
                        (p0[1] + 2 * p1[1]) / 3,
                        (p0[2] + 2 * p1[2]) / 3,
                    ],
                ];
                let mut cbits = 0u32;
                for (i, p) in block.iter().enumerate() {
                    let mut best = 0u32;
                    let mut best_err = i32::MAX;
                    for (ci, pal) in palette.iter().enumerate() {
                        let dr = i32::from(p[0]) - pal[0];
                        let dg = i32::from(p[1]) - pal[1];
                        let db = i32::from(p[2]) - pal[2];
                        let err = dr * dr + dg * dg + db * db;
                        if err < best_err {
                            best_err = err;
                            best = ci as u32;
                        }
                    }
                    cbits |= best << (i * 2);
                }
                out.extend_from_slice(&cbits.to_le_bytes());
            }
        }
    }
    out
}

fn rgba_to_compressed_image(width: u32, height: u32, rgba: Vec<u8>) -> Image {
    if width >= 4 && height >= 4 && width.is_multiple_of(4) && height.is_multiple_of(4) {
        let bc3 = encode_rgba_to_bc3(width, height, &rgba);
        return Image::new(
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            bc3,
            TextureFormat::Bc3RgbaUnormSrgb,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
    }
    Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    )
}

fn build_hue_image(bytes: &[u8], hue_ramp: Option<&Curve<[f32; 4]>>) -> Option<Image> {
    let Some(ramp) = hue_ramp else {
        return decode_dds_to_image(bytes);
    };
    let mut dds = fmt_swtor::dds::read(bytes).ok()?;
    let has_alpha = dds.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 250);
    for px in dds.rgba.as_chunks_mut::<4>().0 {
        let lum = crate::fx_eval::eval_hue_luminance(
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        );
        let c = ramp.sample(lum);
        px[0] = (c[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        px[1] = (c[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        px[2] = (c[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        let dark_fade = (lum * 4.0).clamp(0.0, 1.0);
        let src_a = if has_alpha {
            (px[3] as f32 / 255.0) * dark_fade
        } else {
            lum
        };
        px[3] = (src_a * c[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(rgba_to_compressed_image(dds.width, dds.height, dds.rgba))
}

fn build_masked_image(bytes: &[u8], mask_dds: Option<&fmt_swtor::dds::Decoded>) -> Option<Image> {
    let mut dds = fmt_swtor::dds::read(bytes).ok()?;
    if let Some(mask) = mask_dds
        && mask.width > 0
        && mask.height > 0
        && dds.width > 0
        && dds.height > 0
    {
        let dw = dds.width as usize;
        let dh = dds.height as usize;
        let mw = mask.width as usize;
        let mh = mask.height as usize;
        for y in 0..dh {
            let my = (y * mh) / dh;
            for x in 0..dw {
                let mx = (x * mw) / dw;
                let mi = (my * mw + mx) * 4;
                let m_lum = (0.299 * mask.rgba[mi] as f32
                    + 0.587 * mask.rgba[mi + 1] as f32
                    + 0.114 * mask.rgba[mi + 2] as f32)
                    / 255.0;
                let m_alpha = mask.rgba[mi + 3] as f32 / 255.0;
                let m_factor = m_lum * m_alpha;
                let di = (y * dw + x) * 4;
                dds.rgba[di] = (dds.rgba[di] as f32 * m_factor).round() as u8;
                dds.rgba[di + 1] = (dds.rgba[di + 1] as f32 * m_factor).round() as u8;
                dds.rgba[di + 2] = (dds.rgba[di + 2] as f32 * m_factor).round() as u8;
                dds.rgba[di + 3] = (dds.rgba[di + 3] as f32 * m_factor).round() as u8;
            }
        }
    }
    Some(rgba_to_compressed_image(dds.width, dds.height, dds.rgba))
}

/// The material an effect model is drawn with where a mesh names none of the
/// model's own: the first one with a colour map.
pub(super) fn main_material(
    m: &swtor_combat_data::fx::ResolvedModel,
) -> Option<&swtor_combat_data::fx::ResolvedModelMaterial> {
    m.materials
        .iter()
        .find(|slot| slot.diffuse_texture.is_some())
}

/// Whether the model bends what is behind it instead of drawing its picture.
pub(super) fn distorts(m: &swtor_combat_data::fx::ResolvedModel) -> bool {
    let file = m.resource.to_ascii_lowercase();
    ["distort", "refract", "heatwave", "shockwave"]
        .iter()
        .any(|kind| file.contains(kind))
        || m.materials
            .iter()
            .any(|s| s.material_name.to_ascii_lowercase().contains("distort"))
}

/// Whether the model wears the material as a world surface. Models share
/// these, so one whose colour changes as it plays has a material of its own,
/// which draws the colour map alone.
pub(super) fn drawn_as_surface(
    m: &swtor_combat_data::fx::ResolvedModel,
    slot: &swtor_combat_data::fx::ResolvedModelMaterial,
) -> bool {
    let changes_colour = m.color.as_ref().is_some_and(|c| {
        c.keys
            .windows(2)
            .any(|k| k[0].value[..3] != k[1].value[..3])
    });
    slot.world_surface && !changes_colour
}

/// The meshes of an effect's model, each with the name of its material.
fn build_model_meshes(bytes: &[u8]) -> Option<Vec<(String, Mesh)>> {
    let model = fmt_swtor::gr2::read(bytes).ok()?;
    let list = meshes_by_material(viewer::model::submeshes(&model));
    if list.is_empty() { None } else { Some(list) }
}

/// Pairs each mesh with its material's name, which is what a model's
/// materials are looked up by. Only the finest level of detail is kept,
/// because an effect draws every mesh it is given.
fn meshes_by_material(parts: Vec<viewer::model::ModelMesh>) -> Vec<(String, Mesh)> {
    let finest = parts
        .iter()
        .filter_map(|part| part.lod.map(|(level, _)| level))
        .min();
    parts
        .into_iter()
        .filter(|part| part.lod.is_none_or(|(level, _)| Some(level) == finest))
        .map(|mut part| {
            keep_readable(&mut part.mesh);
            let material = part.material.unwrap_or_default();
            (material.trim().to_string(), part.mesh)
        })
        .collect()
}

/// Keeps a copy of the mesh in the main world after it goes to the GPU. Model
/// particle emitters read the vertices of these meshes every frame to build
/// their batches, and a mesh that only the render world holds is empty by then.
fn keep_readable(mesh: &mut Mesh) {
    mesh.asset_usage =
        bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD;
}

/// How far inside the projection volume's boundary the box's faces sit.
///
/// The client feathers the last quarter of the volume to nothing, so a face
/// drawn on the boundary would fade out along its whole width. The inset puts
/// the faces inside that band, which leaves a visible face with a soft rim.
const PROJECTOR_VOLUME_INSET: f32 = 0.92;

pub(super) fn hash_ramp(ramp: Option<&Curve<[f32; 4]>>) -> u64 {
    let Some(ramp) = ramp else {
        return 0;
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for k in &ramp.keys {
        k.t.to_bits().hash(&mut h);
        for c in k.value {
            c.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

pub(super) fn hash_str_opt(s: Option<&str>) -> u64 {
    let Some(s) = s else {
        return 0;
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    0x4d41_534bu64.hash(&mut h);
    s.hash(&mut h);
    h.finish()
}

impl FxTextureCache {
    /// Drops cached FX textures, models, billboard materials, and pending
    /// background prewarm state so toggled FX addons take effect live.
    pub fn clear_for_reload(&mut self) {
        self.by_key.clear();
        self.models.clear();
        self.billboard_materials.clear();
        self.world = viewer::materials::Library::default();
        self.world_tinted.clear();
        self.surfaces_read.clear();
        let state = prewarm_state();
        if let Ok(mut guard) = state.inner.lock() {
            guard.seen_tex.clear();
            guard.seen_models.clear();
            guard.seen_surfaces.clear();
            guard.pending.clear();
            guard.completed.clear();
        }
        PREWARM_READY.store(false, Ordering::Release);
    }

    /// Registers the active install for background FX pre-warming and absorbs
    /// any completed textures/meshes without blocking the frame thread.
    pub(super) fn drain_prewarm(
        &mut self,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) {
        for plans in viewer_bodies::fx::take_prewarm_plans() {
            enqueue_prewarm_plans(&plans);
        }
        if let Some(shared) = install
            && !self.install_attached
        {
            let state = prewarm_state();
            let mut guard = state.inner.lock().unwrap();
            let same = guard
                .install
                .as_ref()
                .is_some_and(|existing| Arc::ptr_eq(existing, &shared.0));
            if !same {
                guard.install = Some(shared.0.clone());
            }
            start_readers(state, &mut guard);
            self.install_attached = true;
        }
        if !PREWARM_READY.swap(false, Ordering::AcqRel) {
            return;
        }
        let completed = {
            let state = prewarm_state();
            let mut guard = state.inner.lock().unwrap();
            std::mem::take(&mut guard.completed)
        };
        for item in completed {
            match item {
                PrewarmedAsset::Texture(key, img) => {
                    self.by_key
                        .entry(key)
                        .or_insert_with(|| img.map(|i| images.add(i)));
                }
                PrewarmedAsset::Model(path, list) => {
                    self.models.entry(path).or_insert_with(|| {
                        list.map(|v| {
                            v.into_iter()
                                .map(|(mat_name, m)| (mat_name, meshes.add(m)))
                                .collect()
                        })
                    });
                }
                PrewarmedAsset::WorldSurface(name, made) => {
                    let made = *made;
                    self.surfaces_read.insert(name);
                    self.world
                        .absorb_with_images(vec![made.library], made.images);
                    self.world.absorb_gpu_images(made.gpu_images);
                }
            }
        }
    }

    /// Whether the file is read and made into what effects draw.
    pub(super) fn holds(&self, job: &PrewarmJob) -> bool {
        match job {
            PrewarmJob::TextureOpt { path, key_hash }
            | PrewarmJob::TextureAddressed { path, key_hash, .. }
            | PrewarmJob::TextureMasked { path, key_hash, .. } => {
                self.by_key.contains_key(&(path.clone(), *key_hash))
            }
            PrewarmJob::Model { path } => self.models.contains_key(path),
            PrewarmJob::WorldSurface { name } => {
                self.surfaces_read.contains(&name.to_ascii_lowercase())
            }
        }
    }

    /// The files of `fx` that are still to be read.
    pub(super) fn missing_files(&self, fx: &ResolvedFx) -> Vec<PrewarmJob> {
        let mut files = PrewarmInner::default();
        collect_fx_prewarm_jobs(&mut files, fx, 0);
        files.pending.retain(|job| !self.holds(job));
        files.pending.into()
    }

    /// How many files are read.
    #[cfg(test)]
    pub(super) fn files_held(&self) -> usize {
        self.by_key.len() + self.models.len() + self.surfaces_read.len()
    }

    /// Puts something in the place of what is made of `file`.
    #[cfg(test)]
    pub(super) fn put(
        &mut self,
        file: &PrewarmJob,
        picture: Handle<Image>,
        mesh: Handle<Mesh>,
        look: Handle<StandardMaterial>,
    ) {
        match file {
            PrewarmJob::TextureOpt { path, key_hash }
            | PrewarmJob::TextureAddressed { path, key_hash, .. }
            | PrewarmJob::TextureMasked { path, key_hash, .. } => {
                self.by_key.insert((path.clone(), *key_hash), Some(picture));
            }
            PrewarmJob::Model { path } => {
                let parts = vec![(String::new(), mesh)];
                self.models.insert(path.clone(), Some(parts));
            }
            PrewarmJob::WorldSurface { name } => {
                let name = name.to_ascii_lowercase();
                let white = [1.0f32; 3].map(f32::to_bits);
                self.world_tinted.insert((name.clone(), white), look);
                self.surfaces_read.insert(name);
            }
        }
    }

    /// A unit box for an attached `*CUBE*` projector's volume, with half
    /// extents of `PROJECTOR_VOLUME_INSET` and one texture repeat per face.
    /// The box carries its own normals and winding, so the near faces survive
    /// back-face culling and the shader's angle term sees the face normal the
    /// client would see on a surface lying in the same plane.
    pub(super) fn volume_mesh(&mut self, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        self.volume
            .get_or_insert_with(|| {
                let side = 2.0 * PROJECTOR_VOLUME_INSET;
                meshes.add(Mesh::from(Cuboid::new(side, side, side)))
            })
            .clone()
    }

    pub(super) fn texture_opt(
        &mut self,
        path: Option<&str>,
        hue_ramp: Option<&Curve<[f32; 4]>>,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let path = path?;
        let key = (path.to_string(), hash_ramp(hue_ramp));
        if let Some(cached) = self.by_key.get(&key) {
            return cached.clone();
        }
        // Synchronous fallback on cache miss so un-warmed VFX never vanish.
        let decoded = install
            .and_then(|s| s.0.read(path))
            .and_then(Result::ok)
            .and_then(|bytes| build_hue_image(&bytes, hue_ramp))
            .map(|img| images.add(img));
        self.by_key.insert(key, decoded.clone());
        decoded
    }

    /// Loads an effect texture with no baked hue, the given address mode, and
    /// sRGB color space.
    pub(super) fn texture_addressed(
        &mut self,
        path: Option<&str>,
        repeat: bool,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        self.texture_addressed_linear(path, repeat, false, install, images)
    }

    /// Loads an effect texture with no baked hue, the given address mode, and
    /// explicit linear (`linear = true`) or sRGB (`linear = false`) sampling.
    pub(super) fn texture_addressed_linear(
        &mut self,
        path: Option<&str>,
        repeat: bool,
        linear: bool,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let path = path?;
        let key = (path.to_string(), addressed_key_hash(repeat, linear));
        if let Some(cached) = self.by_key.get(&key) {
            return cached.clone();
        }
        // Synchronous fallback on cache miss so un-warmed VFX never vanish.
        let decoded = install
            .and_then(|s| s.0.read(path))
            .and_then(Result::ok)
            .and_then(|bytes| build_addressed_image_fmt(&bytes, repeat, linear))
            .map(|img| images.add(img));
        self.by_key.insert(key, decoded.clone());
        decoded
    }

    /// Loads a projector texture. A layer that scrolls or tiles (see
    /// [`projector_uv_moves`]) gets a repeating copy, and any other layer gets
    /// one that clamps at its edges. Hue ramps and edge falloff are executed in
    /// `projector_decal.wgsl` rather than baked on the CPU.
    pub(super) fn texture_projector(
        &mut self,
        path: Option<&str>,
        scrolling: bool,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if scrolling {
            self.texture_addressed(path, true, install, images)
        } else {
            self.texture_opt(path, None, install, images)
        }
    }

    pub(super) fn texture_masked(
        &mut self,
        path: Option<&str>,
        mask_path: Option<&str>,
        install: Option<&SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let Some(mask_path) = mask_path else {
            return self.texture_opt(path, None, install, images);
        };
        let path = path?;
        let key = (path.to_string(), hash_str_opt(Some(mask_path)));
        if let Some(cached) = self.by_key.get(&key) {
            return cached.clone();
        }
        // Synchronous fallback on cache miss so un-warmed VFX never vanish.
        let mask_dds = install
            .and_then(|s| s.0.read(mask_path))
            .and_then(Result::ok)
            .and_then(|bytes| fmt_swtor::dds::read(&bytes).ok());
        let decoded = install
            .and_then(|s| s.0.read(path))
            .and_then(Result::ok)
            .and_then(|bytes| build_masked_image(&bytes, mask_dds.as_ref()))
            .map(|img| images.add(img));
        self.by_key.insert(key, decoded.clone());
        decoded
    }

    /// The world material `name` in the colour an effect gives its model. It
    /// carries every map of the `.mat`, and the world shader takes it from
    /// there as it takes a prop's. Every model that wears it in one colour
    /// shares it.
    pub(super) fn world_surface(
        &mut self,
        name: &str,
        tint: [f32; 3],
        install: Option<&SharedInstall>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        let key = (name.to_ascii_lowercase(), tint.map(f32::to_bits));
        if let Some(made) = self.world_tinted.get(&key) {
            return Some(made.clone());
        }
        self.surfaces_read.insert(key.0.clone());
        let shared = self.world.named(&install?.0, name, materials, images)?;
        if self.world.texels() > WORLD_TEXELS_KEPT {
            self.world.release_decoded();
        }
        let made = tinted_surface(&shared, tint, materials)?;
        self.world_tinted.insert(key, made.clone());
        Some(made)
    }

    pub(super) fn model_meshes(
        &mut self,
        path: &str,
        install: Option<&SharedInstall>,
        meshes: &mut Assets<Mesh>,
    ) -> Option<Vec<(String, Handle<Mesh>)>> {
        if let Some(cached) = self.models.get(path) {
            return cached.clone();
        }
        // Synchronous fallback on cache miss so un-warmed VFX never vanish.
        let loaded = install
            .and_then(|s| s.0.read(path))
            .and_then(Result::ok)
            .and_then(|bytes| build_model_meshes(&bytes))
            .map(|list| {
                list.into_iter()
                    .map(|(mat_name, m)| (mat_name, meshes.add(m)))
                    .collect::<Vec<_>>()
            });
        self.models.insert(path.to_string(), loaded.clone());
        loaded
    }
}

/// `shared` in another colour, with the maps the world shader reads recorded
/// for the copy too. White gives `shared` itself.
fn tinted_surface(
    shared: &Handle<StandardMaterial>,
    tint: [f32; 3],
    materials: &mut Assets<StandardMaterial>,
) -> Option<Handle<StandardMaterial>> {
    if tint == [1.0; 3] {
        return Some(shared.clone());
    }
    let mut copy = materials.get(shared)?.clone();
    let base = copy.base_color.to_srgba();
    copy.base_color = Color::srgba(
        base.red * tint[0],
        base.green * tint[1],
        base.blue * tint[2],
        base.alpha,
    );
    let made = materials.add(copy);
    if let Some(surface) = viewer::world_surface::surface(shared.id()) {
        viewer::world_surface::register(made.id(), surface);
    }
    Some(made)
}

/// Packs HeroEngine's `bloomMaterialParams` (`GetBloomMaterialParams`) for all
/// six `BloomMode` values (`0=NONE, 1=LOW, 2=MEDIUM, 3=HIGH, 4=GLOWONLY, 5=FULLBASE_MEDIUM`).
/// When `bloom_enabled` is false, folds `0.25 * out.y` into `out.x` and zeroes `out.y`.
#[inline]
pub fn pack_bloom_material_params(bloom_mode: u8, bloom_enabled: bool) -> (f32, f32) {
    let (base, bloom) = match bloom_mode {
        0 => (1.0, 0.0),
        1 => (0.8, 0.2),
        2 => (0.65, 0.5),
        3 => (0.5, 1.0),
        4 => (0.1, 1.5),
        5 => (1.0, 1.0),
        _ => (0.65, 0.5),
    };
    if bloom_enabled {
        (base, bloom)
    } else {
        (base + 0.25 * bloom, 0.0)
    }
}

/// Converts `bloomMaterialParams` `(base, bloom)` into a calibrated HDR emissive
/// weight for Bevy's single-target HDR bloom pipeline.
#[inline]
pub fn bloom_hdr_weight(bloom_mode: u8, bloom_enabled: bool) -> f32 {
    let (base, bloom) = pack_bloom_material_params(bloom_mode, bloom_enabled);
    (base + bloom * 1.25).max(0.05)
}

/// Packs a hue ramp into the four `ParticleHue` shader stops using
/// `swtor_combat_data::fx_hue::gradient_to_particle_hues`.
pub(super) fn client_hue_stops(ramp: Option<&fmt_swtor::fxparam::ColorParam>) -> [Vec4; 4] {
    let Some(fmt_swtor::fxparam::ColorParam::Tv(tv)) = ramp else {
        return [
            Vec4::ZERO,
            Vec4::splat(0.25),
            Vec4::splat(0.5),
            Vec4::splat(0.75),
        ];
    };
    let curve = Curve {
        keys: tv.keys.clone(),
        loop_mode: tv.mode,
        cycle_duration: (tv.cycle > 0.0).then_some(tv.cycle),
    };
    swtor_combat_data::fx_hue::gradient_to_particle_hues(&curve).map(Vec4::from_array)
}

/// Packs a four-component colour curve into four GPU hue-ramp stops
/// (`xyz` = RGB colour, `w` = authored luminance stop position).
pub(super) fn curve_to_four_hue_stops(ramp: &Curve<[f32; 4]>) -> [Vec4; 4] {
    swtor_combat_data::fx_hue::gradient_to_particle_hues(ramp).map(Vec4::from_array)
}

use viewer::bindless::Bindless;

/// A `StandardMaterial` extended with per-pixel depth-buffer soft particle fading,
/// optional GPU three-stop hue ramp, bloom gain, and second-texture masking/erosion.
pub type SoftParticleMaterial = ExtendedMaterial<StandardMaterial, Bindless<SoftParticleExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct SoftParticleUniform {
    pub max_depth: f32,
    pub is_additive: u32,
    pub sharpness: f32,
    pub blur_factor: f32,
    pub normal_curvature: f32,
    pub reflect_strength: f32,
    pub has_mask: u32,
    pub tex2_atlassed: u32,
    pub mask_uv_scale: Vec2,
    pub mask_uv_offset: Vec2,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
    pub use_hue_ramp: u32,
    pub bloom_gain: f32,
    pub erode_threshold: f32,
    pub lit_intensity: f32,
    pub instance_count: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SoftParticleKey {
    pub source_blend: u32,
    pub dest_blend: u32,
    pub use_hue_ramp: bool,
    pub has_mask: bool,
    pub is_lit: bool,
}

impl From<&SoftParticleExt> for SoftParticleKey {
    fn from(ext: &SoftParticleExt) -> Self {
        Self {
            source_blend: ext.source_blend,
            dest_blend: ext.dest_blend,
            use_hue_ramp: ext.use_hue_ramp != 0,
            has_mask: ext.has_mask != 0,
            is_lit: ext.room_ramp.is_some(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(SoftParticleKey)]
#[data(100, SoftParticleUniform, binding_array(107))]
#[bindless(index_table(range(100..106), binding(106)))]
pub struct SoftParticleExt {
    pub max_depth: f32,
    /// `0` = alpha blend / opaque / multiply, `1` = `(One, One)` additive,
    /// `2` = `(SrcAlpha, One)` additive.
    pub is_additive: u32,
    pub source_blend: u32,
    pub dest_blend: u32,
    pub sharpness: f32,
    pub blur_factor: f32,
    pub normal_curvature: f32,
    pub reflect_strength: f32,
    pub has_mask: u32,
    pub tex2_atlassed: u32,
    pub mask_uv_scale: Vec2,
    pub mask_uv_offset: Vec2,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
    pub use_hue_ramp: u32,
    pub bloom_gain: f32,
    /// The cut level of an eroding trail. Billboards carry their own level in
    /// the instance data.
    pub erode_threshold: f32,
    pub lit_intensity: f32,
    pub instance_count: u32,
    #[texture(101)]
    #[sampler(102)]
    pub mask_texture: Option<Handle<Image>>,
    #[texture(103, filterable = false)]
    pub instance_data: Option<Handle<Image>>,
    /// The room's lighting ramp and light values. Only lit particles have it.
    #[texture(104)]
    #[sampler(105)]
    pub room_ramp: Option<Handle<Image>>,
}

impl From<&SoftParticleExt> for SoftParticleUniform {
    fn from(ext: &SoftParticleExt) -> Self {
        Self {
            max_depth: ext.max_depth,
            is_additive: ext.is_additive,
            sharpness: ext.sharpness,
            blur_factor: ext.blur_factor,
            normal_curvature: ext.normal_curvature,
            reflect_strength: ext.reflect_strength,
            has_mask: ext.has_mask,
            tex2_atlassed: ext.tex2_atlassed,
            mask_uv_scale: ext.mask_uv_scale,
            mask_uv_offset: ext.mask_uv_offset,
            hue0: ext.hue0,
            hue1: ext.hue1,
            hue2: ext.hue2,
            hue3: ext.hue3,
            use_hue_ramp: ext.use_hue_ramp,
            bloom_gain: ext.bloom_gain,
            erode_threshold: ext.erode_threshold,
            lit_intensity: ext.lit_intensity,
            instance_count: ext.instance_count,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        }
    }
}

impl MaterialExtension for SoftParticleExt {
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn vertex_shader() -> ShaderRef {
        "embedded://viewer_fx/soft_particle.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/soft_particle.wgsl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        blend_as_particle(
            descriptor,
            key.bind_group_data.source_blend,
            key.bind_group_data.dest_blend,
        );
        if let Some(fragment) = descriptor.fragment.as_mut() {
            if key.bind_group_data.use_hue_ramp {
                fragment.shader_defs.push("PARTICLE_HUE".into());
            }
            if key.bind_group_data.has_mask {
                fragment.shader_defs.push("PARTICLE_MASK".into());
            }
            if key.bind_group_data.is_lit {
                fragment.shader_defs.push("PARTICLE_LIT".into());
            }
        }
        Ok(())
    }
}

/// Gives a pipeline the blending of a particle with this source and
/// destination blend.
pub(super) fn blend_as_particle(descriptor: &mut RenderPipelineDescriptor, src: u32, dst: u32) {
    let (blend_state, depth_write, strip_premul) = match (src, dst) {
        // (ONE, ZERO): opaque particle / beam.
        (2, 1) => (None, true, false),
        // (ONE, ONE): un-premultiplied additive.
        (2, 2) => {
            let add = BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            };
            (
                Some(BlendState {
                    color: add,
                    alpha: add,
                }),
                false,
                true,
            )
        }
        // (SRCALPHA, ONE): alpha-weighted additive.
        (5, 2) => (
            Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            }),
            false,
            true,
        ),
        // (DESTCOLOR, ZERO) / multiplicative modes.
        (9, 1) | (9, 3) | (1, 3) => (
            Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::Dst,
                    dst_factor: BlendFactor::Zero,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            }),
            false,
            true,
        ),
        // (SRCALPHA, INVSRCALPHA) and fallback standard alpha blend.
        _ => (Some(BlendState::ALPHA_BLENDING), false, false),
    };
    if strip_premul {
        descriptor
            .vertex
            .shader_defs
            .retain(|def| !is_premultiply_def(def));
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.retain(|def| !is_premultiply_def(def));
        }
    }
    if let Some(ds) = descriptor.depth_stencil.as_mut() {
        ds.depth_write_enabled = Some(depth_write);
    }
    if let Some(fragment) = descriptor.fragment.as_mut()
        && let Some(Some(target)) = fragment.targets.first_mut()
    {
        target.blend = blend_state;
    }
    // The shaders put the bloom in the colour itself.
    viewer::upgrades::effect_alpha_channel_blend(descriptor);
}

/// Fresnel-modulated character/UVSPACE, planar, and 3D volume projector decal material.
pub type ProjectorDecalMaterial = ExtendedMaterial<StandardMaterial, Bindless<ProjectorDecalExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct ProjectorDecalUniform {
    pub fresnel_edge: f32,
    pub fresnel_facing: f32,
    pub is_additive: u32,
    pub intensity: f32,
    pub project_two_sided: u32,
    pub box_falloff: u32,
    pub use_hue_ramp: u32,
    pub has_layer1: u32,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
    pub world_to_proj: Mat4,
    pub layer1_blend_mode: u32,
    pub layer1_use_hue_ramp: u32,
    pub layer1_intensity: f32,
    pub _pad1: u32,
    pub layer1_uv_scale_offset: Vec4,
    pub layer1_color: Vec4,
    pub layer1_hue0: Vec4,
    pub layer1_hue1: Vec4,
    pub layer1_hue2: Vec4,
    pub layer1_hue3: Vec4,
    /// Layer 1 `(fresnel_edge, fresnel_facing, cos(start angle), cos(stop angle))`.
    pub fresnel1: Vec4,
    /// Layer 0 `(angle term on, cos(start), cos(stop), 0)`.
    pub angle0: Vec4,
    /// Layer 1 `(angle term on, cos(start), cos(stop), 0)`.
    pub angle1: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(101, ProjectorDecalUniform, binding_array(105))]
#[bindless(index_table(range(101..104), binding(104)))]
pub struct ProjectorDecalExt {
    pub fresnel_edge: f32,
    pub fresnel_facing: f32,
    pub is_additive: u32,
    pub intensity: f32,
    pub project_two_sided: u32,
    pub box_falloff: u32,
    pub use_hue_ramp: u32,
    pub has_layer1: u32,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
    pub world_to_proj: Mat4,
    pub layer1_blend_mode: u32,
    pub layer1_use_hue_ramp: u32,
    pub layer1_intensity: f32,
    pub layer1_uv_scale_offset: Vec4,
    pub layer1_color: Vec4,
    pub layer1_hue0: Vec4,
    pub layer1_hue1: Vec4,
    pub layer1_hue2: Vec4,
    pub layer1_hue3: Vec4,
    pub fresnel1: Vec4,
    pub angle0: Vec4,
    pub angle1: Vec4,
    #[texture(102)]
    #[sampler(103)]
    pub layer1_texture: Option<Handle<Image>>,
}

impl From<&ProjectorDecalExt> for ProjectorDecalUniform {
    fn from(ext: &ProjectorDecalExt) -> Self {
        Self {
            fresnel_edge: ext.fresnel_edge,
            fresnel_facing: ext.fresnel_facing,
            is_additive: ext.is_additive,
            intensity: ext.intensity,
            project_two_sided: ext.project_two_sided,
            box_falloff: ext.box_falloff,
            use_hue_ramp: ext.use_hue_ramp,
            has_layer1: ext.has_layer1,
            hue0: ext.hue0,
            hue1: ext.hue1,
            hue2: ext.hue2,
            hue3: ext.hue3,
            world_to_proj: ext.world_to_proj,
            layer1_blend_mode: ext.layer1_blend_mode,
            layer1_use_hue_ramp: ext.layer1_use_hue_ramp,
            layer1_intensity: ext.layer1_intensity,
            _pad1: 0,
            layer1_uv_scale_offset: ext.layer1_uv_scale_offset,
            layer1_color: ext.layer1_color,
            layer1_hue0: ext.layer1_hue0,
            layer1_hue1: ext.layer1_hue1,
            layer1_hue2: ext.layer1_hue2,
            layer1_hue3: ext.layer1_hue3,
            fresnel1: ext.fresnel1,
            angle0: ext.angle0,
            angle1: ext.angle1,
        }
    }
}

impl ProjectorDecalExt {
    /// Gives the pipeline of a material with `key` the client's blend state.
    pub fn specialize_blend(descriptor: &mut RenderPipelineDescriptor, key: MeshPipelineKey) {
        if !viewer::upgrades::blends_premultiplied(key) {
            viewer::upgrades::effect_alpha_channel_blend(descriptor);
            return;
        }
        let add = BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        };
        descriptor
            .vertex
            .shader_defs
            .retain(|def| !is_premultiply_def(def));
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.retain(|def| !is_premultiply_def(def));
            if let Some(Some(target)) = fragment.targets.first_mut() {
                target.blend = Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::SrcAlpha,
                        ..add
                    },
                    alpha: add,
                });
            }
        }
        viewer::upgrades::effect_alpha_channel_blend(descriptor);
    }
}

impl MaterialExtension for ProjectorDecalExt {
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/projector_decal.wgsl".into()
    }

    /// Replaces Bevy's additive blend state with the one the client uses.
    ///
    /// The client draws an additive projector with a source factor of source
    /// alpha and a destination factor of one, so the projection adds its
    /// colour to the scene as far as its alpha allows. The material asks for
    /// `AlphaMode::Add` so that Bevy sorts and draws it in the transparent
    /// pass. Bevy would multiply the colour by the alpha in the shader, which
    /// is dropped here because the blend state does it.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Self::specialize_blend(descriptor, key.mesh_key);
        Ok(())
    }
}

/// Whether a shader definition belongs to Bevy's premultiplied-alpha path.
///
/// `BLEND_PREMULTIPLIED_ALPHA` makes the post-lighting step multiply the
/// colour by the alpha and then write an alpha of zero. The projector's blend
/// state needs that alpha, so both definitions are dropped for it.
fn is_premultiply_def(def: &ShaderDefVal) -> bool {
    matches!(
        def,
        ShaderDefVal::Bool(name, true)
            if name == "PREMULTIPLY_ALPHA" || name == "BLEND_PREMULTIPLIED_ALPHA"
    )
}

/// Active Fresnel character-decal shell controller from a `UVSPACE` or character-only projector.
#[derive(Component)]
pub struct FxDecalShell {
    pub(super) age: f32,
    pub(super) duration: f32,
    pub(super) u_scroll: f32,
    pub(super) v_scroll: f32,
    pub(super) u_tile: f32,
    pub(super) v_tile: f32,
    pub(super) l1_u_scroll: f32,
    pub(super) l1_v_scroll: f32,
    pub(super) l1_u_tile: f32,
    pub(super) l1_v_tile: f32,
    pub(super) has_layer1: bool,
    pub(super) color0: Curve<[f32; 4]>,
    pub(super) fade_in: Option<Curve<f32>>,
    pub(super) fade_out: Option<Curve<f32>>,
    pub(super) fade_out_secs: f32,
    pub(super) how_to_stop: String,
    pub(super) stopping: bool,
    pub(super) stop_age: f32,
    pub(super) material: Handle<ProjectorDecalMaterial>,
    pub(super) overlays: Vec<Entity>,
}

/// Tag placed on skinned decal overlay entities pointing back to their [`FxDecalShell`] controller.
#[derive(Component)]
pub struct FxDecalOverlay(pub(super) Entity);

/// Marker component for FX models that opt out of external surface projectors.
#[derive(Component)]
pub struct IgnoreExternalProjectors;

/// Surface inclusion flags for an active world projector.
#[derive(Component)]
pub struct ProjectorSurfaceMask {
    pub speed_tree: bool,
    pub water: bool,
}

/// Per-frame UV scroll/tile parameters for a single-pass projector `_layer1`.
#[derive(Component, Clone, Copy)]
pub struct FxProjectorLayer1Scroll {
    pub u_scroll: f32,
    pub v_scroll: f32,
    pub u_tile: f32,
    pub v_tile: f32,
}

/// Advances active Fresnel character-decal shells (`UVSPACE` / character projectors).
pub fn step_decal_shells(
    mut commands: Commands,
    time: Res<Time>,
    mut decal_materials: ResMut<Assets<ProjectorDecalMaterial>>,
    mut decal_shells: Query<(Entity, &mut FxDecalShell)>,
    decal_overlays: Query<(Entity, &FxDecalOverlay)>,
) {
    let dt = time.delta_secs();
    for (ov_ent, ov) in &decal_overlays {
        if decal_shells.get(ov.0).is_err() {
            commands.entity(ov_ent).try_despawn();
        }
    }
    for (entity, mut shell) in &mut decal_shells {
        shell.age += dt;
        if shell.stopping {
            shell.stop_age += dt;
            if shell.stop_age >= shell.fade_out_secs.max(0.01) {
                for ov in shell.overlays.drain(..) {
                    commands.entity(ov).try_despawn();
                }
                commands.entity(entity).try_despawn();
                continue;
            }
        } else if shell.duration.is_finite() && shell.age >= shell.duration {
            for ov in shell.overlays.drain(..) {
                commands.entity(ov).try_despawn();
            }
            commands.entity(entity).try_despawn();
            continue;
        }
        let mut fade = 1.0f32;
        if let Some(fi) = &shell.fade_in {
            let period = fi.cycle_duration.unwrap_or(shell.duration).max(0.01);
            fade *= fi.sample_at(shell.age, period).clamp(0.0, 2.0);
        }
        if shell.stopping {
            let fo_dur = shell.fade_out_secs.max(0.01);
            let fo_val = shell
                .fade_out
                .as_ref()
                .map(|fo| fo.sample_at(shell.stop_age, fo_dur).clamp(0.0, 2.0))
                .unwrap_or_else(|| (1.0 - shell.stop_age / fo_dur).clamp(0.0, 1.0));
            fade *= fo_val;
        } else if shell.duration.is_finite()
            && let Some(fo) = &shell.fade_out
        {
            fade *= fo.sample_at(shell.age, shell.duration).clamp(0.0, 2.0);
        }
        let c = shell.color0.sample_at(shell.age, shell.duration);
        let next_uv = (shell.u_scroll != 0.0
            || shell.v_scroll != 0.0
            || shell.u_tile != 1.0
            || shell.v_tile != 1.0)
            .then(|| {
                bevy::math::Affine2::from_scale_angle_translation(
                    Vec2::new(shell.u_tile, shell.v_tile),
                    0.0,
                    Vec2::new(shell.u_scroll * shell.age, shell.v_scroll * shell.age),
                )
            });
        let next_l1_uv = (shell.has_layer1
            && (shell.l1_u_scroll != 0.0
                || shell.l1_v_scroll != 0.0
                || shell.l1_u_tile != 1.0
                || shell.l1_v_tile != 1.0))
            .then(|| {
                Vec4::new(
                    shell.l1_u_tile,
                    shell.l1_v_tile,
                    shell.l1_u_scroll * shell.age,
                    shell.l1_v_scroll * shell.age,
                )
            });
        let next_color = Color::srgba(c[0], c[1], c[2], (c[3] * fade).clamp(0.0, 1.0));
        let needs_update = decal_materials.get(&shell.material).is_some_and(|mat| {
            mat.base.base_color != next_color
                || next_uv.is_some_and(|uv| mat.base.uv_transform != uv)
                || next_l1_uv.is_some_and(|uv| mat.extension.layer1_uv_scale_offset != uv)
        });
        if needs_update && let Some(mut mat) = decal_materials.get_mut(&shell.material) {
            mat.base.base_color = next_color;
            if let Some(uv) = next_uv {
                mat.base.uv_transform = uv;
            }
            if let Some(uv) = next_l1_uv {
                mat.extension.layer1_uv_scale_offset = uv;
            }
        }
    }
}

/// The fresnel, angle-falloff, and intensity curves of a live projector, sampled every frame at its age.
///
/// The client evaluates `_fxFresnelFacing`, `_fxFresnelEdge`, `_fxFalloffAngleStart`,
/// `_fxFalloffAngleStop`, and `_fxColorIntensity` per frame with the same clock as every
/// other curve, so shields and decals update smoothly over their life instead of keeping
/// initial values.
#[derive(Component)]
pub struct FxProjectorFresnel {
    pub(super) age: f32,
    pub(super) duration: f32,
    pub(super) edge0: Option<Curve<f32>>,
    pub(super) facing0: Option<Curve<f32>>,
    pub(super) intensity0: Option<Curve<f32>>,
    pub(super) angle_start0: Curve<f32>,
    pub(super) angle_stop0: Curve<f32>,
    pub(super) edge1: Option<Curve<f32>>,
    pub(super) facing1: Option<Curve<f32>>,
    pub(super) intensity1: Option<Curve<f32>>,
    pub(super) angle_start1: Curve<f32>,
    pub(super) angle_stop1: Curve<f32>,
    pub(super) color1: Option<Curve<[f32; 4]>>,
    pub(super) world_matrix: Option<(Entity, Vec3)>,
    pub(super) material: Handle<ProjectorDecalMaterial>,
}

/// Converts an sRGB `[r, g, b, a]` curve sample into Bevy's linear RGBA space,
/// matching the conversion `StandardMaterial::base_color` receives on extraction.
pub(super) fn srgba_to_linear_vec4(c: [f32; 4]) -> Vec4 {
    let lin = Color::srgba(c[0], c[1], c[2], c[3]).to_linear();
    Vec4::new(lin.red, lin.green, lin.blue, lin.alpha)
}

/// The angle falloff as `(on, cos(start), cos(stop), 0)`.
///
/// The client takes the cosine of both authored angles and ramps between them
/// on the surface normal in projector space. A surface facing the projector
/// inside the start angle keeps full strength, and one past the stop angle
/// gets nothing. Equal angles mean no falloff.
pub(super) fn angle_vec(start: f32, stop: f32) -> Vec4 {
    if (stop - start).abs() < 0.5 {
        return Vec4::new(0.0, 0.0, 0.0, 0.0);
    }
    Vec4::new(
        1.0,
        start.clamp(0.0, 180.0).to_radians().cos(),
        stop.clamp(0.0, 180.0).to_radians().cos(),
        0.0,
    )
}

fn fresnel_at(c: Option<&Curve<f32>>, age: f32, duration: f32) -> f32 {
    c.map(|c| c.sample_at(age, duration)).unwrap_or(1.0)
}

/// Sends the pictures a sky's projectors paint (its cloud layers) behind the
/// world's see-through draws. Each projector has a material of its own, and
/// this writes it once, when the picture is made.
pub fn sort_sky_projectors(
    painted: Query<(Entity, &MeshMaterial3d<ProjectorDecalMaterial>), Added<FxDecalOverlay>>,
    parents: Query<&ChildOf>,
    skies: Query<(), With<viewer::skydome::SkysceneFxRoot>>,
    mut materials: ResMut<Assets<ProjectorDecalMaterial>>,
) {
    for (entity, material) in &painted {
        if !parents.iter_ancestors(entity).any(|e| skies.contains(e)) {
            continue;
        }
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.base.depth_bias = viewer::skydome::SKY_FX_SORT_BIAS;
        }
    }
}

/// Present in the game: effect materials nobody can see are not updated.
///
/// A changed material costs the render thread its whole bind group, so a
/// pulsing projector on the far side of the area must not change one every
/// frame. Its clock keeps running, and it takes its present values in the
/// frame it comes into view. A test without the visibility systems leaves this
/// resource out, because every entity counts as unseen there.
#[derive(Resource)]
pub struct SkipUnseenFx;

/// Advances every projector's fresnel, angle-falloff, and intensity curves
/// and keeps attached volume/fx-model projector matrices synced to their live node transforms.
pub fn step_projector_fresnel(
    time: Res<Time>,
    places: Query<&GlobalTransform>,
    mut decal_materials: ResMut<Assets<ProjectorDecalMaterial>>,
    // A shell draws its material on other entities, so its own visibility
    // says nothing.
    mut fresnels: Query<(
        &mut FxProjectorFresnel,
        Option<&ViewVisibility>,
        Has<FxDecalShell>,
    )>,
    skip_unseen: Option<Res<SkipUnseenFx>>,
) {
    let dt = time.delta_secs();
    for (mut f, seen, shell) in &mut fresnels {
        let prev_age = f.age;
        f.age += dt;
        if skip_unseen.is_some() && !shell && seen.is_some_and(|seen| !seen.get()) {
            continue;
        }
        let edge0 = fresnel_at(f.edge0.as_ref(), f.age, f.duration);
        let face0 = fresnel_at(f.facing0.as_ref(), f.age, f.duration);
        let int0 = fresnel_at(f.intensity0.as_ref(), f.age, f.duration);
        let a0 = angle_vec(
            f.angle_start0.sample_at(f.age, f.duration),
            f.angle_stop0.sample_at(f.age, f.duration),
        );
        let edge1 = fresnel_at(f.edge1.as_ref(), f.age, f.duration);
        let face1 = fresnel_at(f.facing1.as_ref(), f.age, f.duration);
        let int1 = fresnel_at(f.intensity1.as_ref(), f.age, f.duration);
        let a1 = angle_vec(
            f.angle_start1.sample_at(f.age, f.duration),
            f.angle_stop1.sample_at(f.age, f.duration),
        );
        let col1 = f
            .color1
            .as_ref()
            .map(|c| srgba_to_linear_vec4(c.sample_at(f.age, f.duration)));
        let live_world_to_proj = (prev_age > 0.0)
            .then_some(f.world_matrix)
            .flatten()
            .and_then(|(node_ent, half_mult)| {
                let gtf = places.get(node_ent).ok()?;
                let (world_scale, rot, pos) = gtf.to_scale_rotation_translation();
                let half_scale = Vec3::new(
                    (world_scale.x.abs() * half_mult.x).max(0.01),
                    (world_scale.y.abs() * half_mult.y).max(0.01),
                    (world_scale.z.abs() * half_mult.z).max(0.01),
                );
                Some(
                    Transform::from_translation(pos)
                        .with_rotation(rot)
                        .with_scale(half_scale)
                        .to_matrix()
                        .inverse(),
                )
            });
        let needs_update = decal_materials.get(&f.material).is_some_and(|mat| {
            let ext = &mat.extension;
            (ext.fresnel_edge - edge0).abs() > 1e-4
                || (ext.fresnel_facing - face0).abs() > 1e-4
                || (ext.intensity - int0).abs() > 1e-4
                || ext.angle0 != a0
                || (ext.fresnel1.x - edge1).abs() > 1e-4
                || (ext.fresnel1.y - face1).abs() > 1e-4
                || (ext.layer1_intensity - int1).abs() > 1e-4
                || ext.angle1 != a1
                || col1.is_some_and(|c1| ext.layer1_color != c1)
                || live_world_to_proj.is_some_and(|w2p| ext.world_to_proj != w2p)
        });
        if needs_update && let Some(mut mat) = decal_materials.get_mut(&f.material) {
            mat.extension.fresnel_edge = edge0;
            mat.extension.fresnel_facing = face0;
            mat.extension.intensity = int0;
            mat.extension.angle0 = a0;
            mat.extension.fresnel1.x = edge1;
            mat.extension.fresnel1.y = face1;
            mat.extension.layer1_intensity = int1;
            mat.extension.angle1 = a1;
            if let Some(c1) = col1 {
                mat.extension.layer1_color = c1;
            }
            if let Some(w2p) = live_world_to_proj {
                mat.extension.world_to_proj = w2p;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds_header(width: u32, height: u32, fourcc: &[u8; 4], mips: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&height.to_le_bytes());
        bytes[16..20].copy_from_slice(&width.to_le_bytes());
        bytes[28..32].copy_from_slice(&mips.to_le_bytes());
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[84..88].copy_from_slice(fourcc);
        bytes
    }

    #[test]
    fn effect_model_meshes_stay_readable_after_extraction() {
        // The model reader hands over its static meshes for the GPU only.
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        keep_readable(&mut mesh);
        assert!(
            mesh.asset_usage
                .contains(bevy::asset::RenderAssetUsages::MAIN_WORLD),
            "model particle emitters read these vertices every frame"
        );
        assert!(
            mesh.asset_usage
                .contains(bevy::asset::RenderAssetUsages::RENDER_WORLD)
        );
    }

    #[test]
    fn effect_model_meshes_are_named_by_their_material() {
        let part = |name: &str, material: Option<&str>, lod| viewer::model::ModelMesh {
            name: name.into(),
            material: material.map(str::to_string),
            bounds: swtor_world::occlusion::Box3::new([0.0; 3], [1.0; 3]),
            mesh: Mesh::from(Cuboid::new(1.0, 1.0, 1.0)),
            lod,
            source: 0,
        };
        let names: Vec<String> = meshes_by_material(vec![
            part("hull", Some("ship_hull "), Some((0, 1))),
            part("hull.1", Some("ship_engine"), None),
            part("hull_lod1", Some("ship_far"), Some((1, 1))),
            part("bare", None, None),
        ])
        .into_iter()
        .map(|(name, _)| name)
        .collect();
        assert_eq!(names, ["ship_hull", "ship_engine", ""]);
    }

    #[test]
    fn a_coloured_world_surface_keeps_the_maps_of_its_material() {
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let gloss = images.add(Image::default());
        let shared = materials.add(StandardMaterial {
            normal_map_texture: Some(images.add(Image::default())),
            alpha_mode: AlphaMode::Mask(0.5),
            ..default()
        });
        viewer::world_surface::register(
            shared.id(),
            viewer::world_surface::WorldSurface {
                gloss: Some(gloss.clone()),
                reflection: Vec4::new(1.5, 1.0, 0.0, 1.0),
                ..default()
            },
        );
        // White needs no copy.
        assert_eq!(
            tinted_surface(&shared, [1.0; 3], &mut materials).as_ref(),
            Some(&shared)
        );
        let red = tinted_surface(&shared, [1.0, 0.5, 0.25], &mut materials).unwrap();
        assert_ne!(red, shared);
        let copy = materials.get(&red).unwrap();
        assert_eq!(copy.alpha_mode, AlphaMode::Mask(0.5));
        assert!(copy.normal_map_texture.is_some());
        assert!((copy.base_color.to_srgba().green - 0.5).abs() < 1e-6);
        let surface = viewer::world_surface::surface(red.id()).unwrap();
        assert_eq!(surface.gloss, Some(gloss));
        assert_eq!(surface.reflection.x, 1.5);
        // The shared material is another model's too.
        assert_eq!(materials.get(&shared).unwrap().base_color, Color::WHITE);
    }

    #[test]
    fn decode_dds_fast_paths_bc1_and_bc3_and_keeps_bc5_off_srgb() {
        let mut bc1 = dds_header(8, 8, b"DXT1", 2);
        bc1.extend_from_slice(&[0x11u8; 4 * 8 + 8]);
        let img1 = decode_dds_to_image(&bc1).expect("BC1 loads");
        assert_eq!(
            img1.texture_descriptor.format,
            TextureFormat::Bc1RgbaUnormSrgb
        );
        assert_eq!(img1.texture_descriptor.mip_level_count, 2);
        assert_eq!(
            img1.asset_usage,
            bevy::asset::RenderAssetUsages::RENDER_WORLD
        );

        let mut bc3 = dds_header(4, 4, b"DXT5", 1);
        bc3.extend_from_slice(&[0x22u8; 16]);
        let img3 = decode_dds_to_image(&bc3).expect("BC3 loads");
        assert_eq!(
            img3.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnormSrgb
        );
        assert_eq!(
            img3.asset_usage,
            bevy::asset::RenderAssetUsages::RENDER_WORLD
        );

        let mut bc5 = dds_header(4, 4, b"ATI2", 1);
        bc5.extend_from_slice(&[0u8; 16]);
        let img5 = decode_dds_to_image(&bc5).expect("BC5 falls back to RGBA8");
        assert_eq!(
            img5.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(
            img5.asset_usage,
            bevy::asset::RenderAssetUsages::RENDER_WORLD
        );
    }

    #[test]
    fn cache_miss_fallback_and_prewarm_dedup() {
        let mut cache = FxTextureCache::default();
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();

        // Sync fallback on miss populates the cache cleanly even without pre-warming.
        assert!(
            cache
                .texture_opt(
                    Some("/resources/art/fx/missing.dds"),
                    None,
                    None,
                    &mut images
                )
                .is_none()
        );
        assert!(
            cache
                .by_key
                .contains_key(&("/resources/art/fx/missing.dds".to_string(), 0))
        );
        assert!(
            cache
                .texture_addressed(
                    Some("/resources/art/fx/missing.dds"),
                    true,
                    None,
                    &mut images
                )
                .is_none()
        );
        assert!(
            cache
                .by_key
                .contains_key(&("/resources/art/fx/missing.dds".to_string(), KEY_REPEAT))
        );
        assert!(
            cache
                .model_meshes("/resources/art/fx/missing.gr2", None, &mut meshes)
                .is_none()
        );
        assert!(cache.models.contains_key("/resources/art/fx/missing.gr2"));

        // Prewarm queue deduplicates repeated texture/model keys across specs.
        let mut fx = ResolvedFx::default();
        fx.projectors
            .push(swtor_combat_data::fx::ResolvedProjector {
                place: swtor_combat_data::fx::Placement::default(),
                name: "p".into(),
                gate: fmt_swtor::fxspec::StartGate::default(),
                owner_name: String::new(),
                texture: Some("/resources/art/fx/prewarm_test_unique.dds".into()),
                hue_ramp: None,
                hue_stops: None,
                use_hue: false,
                use_hueing: false,
                use_external_hue: false,
                fresnel_edge: None,
                fresnel_facing: None,
                falloff_angle_start: Curve::constant(180.0),
                falloff_angle_stop: Curve::constant(180.0),
                project_on_models_in_fx_only: false,
                project_on_characters: false,
                project_on_caster: false,
                project_on_objects: false,
                project_on_heightmaps: false,
                attach_target: swtor_combat_data::fx::AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: None,
                when_to_start: swtor_combat_data::fx::FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                when_to_stop: swtor_combat_data::fx::FxTrigger::Never,
                stop_fx_name: String::new(),
                start_delay: 0.0,
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                duration: f32::INFINITY,
                offset: [0.0; 3],
                local_offset: [0.0; 3],
                rotation: [0.0; 3],
                local_rotation: [0.0; 3],
                scale: [1.0; 3],
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: None,
                fade_in: None,
                fade_out: None,
                color: Curve::constant([1.0; 4]),
                color_intensity: Curve::constant(1.0),
                additive: false,
                projection_shape: String::new(),
                projection_type: String::new(),
                how_to_start: String::new(),
                how_to_stop: String::new(),
                u_scroll: 0.0,
                v_scroll: 0.0,
                u_tile: 1.0,
                v_tile: 1.0,
                project_on_world: true,
                project_two_sided: false,
                project_on_speed_tree: false,
                project_on_water: false,
                transformer: None,
                layer1: None,
            });
        let fx_arc = Arc::new(fx);
        let plan = Arc::new(ScriptPlan {
            name: "test_plan".into(),
            start: swtor_combat_data::appearance_script::Start::Use,
            script: fmt_swtor::gom::epp::Script::default(),
            effects: vec![Some(fx_arc.clone()), Some(fx_arc)],
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: Vec::new(),
            gate: None,
            action_clips: Vec::new(),
        });
        enqueue_prewarm_plans(&[plan]);
        let guard = prewarm_state().inner.lock().unwrap();
        let count = guard
            .pending
            .iter()
            .filter(|j| matches!(j, PrewarmJob::TextureOpt { path, .. } if path == "/resources/art/fx/prewarm_test_unique.dds"))
            .count();
        assert!(count <= 1, "expected deduplicated prewarm job, got {count}");
    }

    #[test]
    fn the_files_of_an_effect_that_has_started_are_read_first() {
        let file = |name: &str| PrewarmJob::Model { path: name.into() };
        let mut inner = PrewarmInner::default();
        for name in ["read", "a", "b", "c"] {
            inner.push(file(name));
        }
        assert_eq!(inner.pending.pop_front(), Some(file("read")));
        // `c` waits already, `d` is new, and a thread has `read`.
        inner.read_first(&[file("c"), file("read"), file("d")]);
        assert_eq!(inner.pending, ["c", "d", "a", "b"].map(file));
        inner.push(file("d"));
        assert_eq!(inner.pending.len(), 4);
    }

    /// Scrolled, tiled and mirrored layers repeat their picture, and the
    /// prewarmed copy is the one the projector then finds.
    #[test]
    fn moving_projector_textures_repeat_and_prewarm_under_their_own_key() {
        assert!(!projector_uv_moves([0.0, 0.0], [1.0, 1.0]));
        assert!(projector_uv_moves([0.0, 0.1], [1.0, 1.0]));
        assert!(projector_uv_moves([0.0, 0.0], [-1.0, 1.0]));

        // One picture on a still and on a scrolled projector, and a second
        // layer that mirrors another.
        let xml =
            br"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxProjectorList'>
                <e><f name='_fxName'>still</f><f name='_fxProjectionTexture'>sky.dds</f></e>
                <e>
                    <f name='_fxName'>moving</f>
                    <f name='_fxProjectionTexture'>sky.dds</f>
                    <f name='_fxUScrollRate'>0.1</f>
                    <f name='_fxProjectionTexture_layer1'>layer.dds</f>
                    <f name='_fxVTileRate_layer1'>-1.0</f>
                </e>
            </f>
        </node></marshalData></nodeWClasses>";
        let fx = swtor_combat_data::fx::resolve_with("test/sky", |path| {
            path.ends_with("sky.fxspec").then(|| xml.to_vec())
        })
        .expect("the effect resolves");
        assert_eq!(fx.projectors.len(), 2);

        let mut inner = PrewarmInner::default();
        collect_fx_prewarm_jobs(&mut inner, &fx, 0);
        assert_eq!(inner.pending.len(), 3, "one job for each key in use");

        // Decode the jobs as the worker does.
        let mut dds = dds_header(4, 4, b"DXT1", 1);
        dds.extend_from_slice(&[0x11u8; 8]);
        let mut cache = FxTextureCache::default();
        let mut images = Assets::<Image>::default();
        for job in inner.pending {
            let (key, image) = match job {
                PrewarmJob::TextureOpt { path, key_hash } => {
                    ((path, key_hash), decode_dds_to_image(&dds))
                }
                PrewarmJob::TextureAddressed {
                    path,
                    repeat,
                    linear,
                    key_hash,
                } => (
                    (path, key_hash),
                    build_addressed_image_fmt(&dds, repeat, linear),
                ),
                _ => panic!("projectors queue plain textures only"),
            };
            let handle = images.add(image.expect("the picture decodes"));
            cache.by_key.insert(key, Some(handle));
        }

        // Without an install a miss gives nothing, so each hit is prewarmed.
        let sky = fx.projectors[0].texture.as_deref();
        let layer = fx.projectors[1].layer1.as_ref().expect("a second layer");
        let mut load = |path: Option<&str>, scrolling: bool| {
            cache
                .texture_projector(path, scrolling, None, &mut images)
                .expect("the prewarmed picture")
        };
        let still = load(sky, false);
        let moving = load(sky, true);
        let mirrored = load(layer.texture.as_deref(), true);
        assert_ne!(still, moving);
        let repeats = |handle: &Handle<Image>| {
            matches!(
                &images.get(handle).expect("the image").sampler,
                bevy::image::ImageSampler::Descriptor(d)
                    if d.address_mode_u == bevy::image::ImageAddressMode::Repeat
                        && d.address_mode_v == bevy::image::ImageAddressMode::Repeat
            )
        };
        assert!(repeats(&moving) && repeats(&mirrored));
        assert!(!repeats(&still));
    }

    #[test]
    fn bc3_compression_encodes_4x4_rgba_to_render_world() {
        let rgba = vec![200u8; 8 * 8 * 4];
        let img = rgba_to_compressed_image(8, 8, rgba);
        assert_eq!(
            img.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnormSrgb
        );
        assert_eq!(
            img.asset_usage,
            bevy::asset::RenderAssetUsages::RENDER_WORLD
        );
        assert_eq!(img.data.as_ref().map(Vec::len), Some(4 * 16));
    }

    /// A projector out of view keeps its clock and leaves its material alone,
    /// and takes its present values once it is in view.
    #[test]
    fn an_unseen_projector_does_not_write_its_material() {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(SkipUnseenFx);
        let material =
            world
                .resource_mut::<Assets<ProjectorDecalMaterial>>()
                .add(ProjectorDecalMaterial {
                    base: StandardMaterial::default(),
                    extension: viewer::bindless::Bindless(ProjectorDecalExt {
                        is_additive: 0,
                        project_two_sided: 0,
                        box_falloff: 0,
                        use_hue_ramp: 0,
                        has_layer1: 0,
                        layer1_blend_mode: 0,
                        layer1_use_hue_ramp: 0,
                        fresnel_edge: 1.0,
                        fresnel_facing: 1.0,
                        intensity: 1.0,
                        layer1_intensity: 1.0,
                        hue0: Vec4::ZERO,
                        hue1: Vec4::ZERO,
                        hue2: Vec4::ZERO,
                        hue3: Vec4::ZERO,
                        layer1_uv_scale_offset: Vec4::ZERO,
                        layer1_color: Vec4::ZERO,
                        layer1_hue0: Vec4::ZERO,
                        layer1_hue1: Vec4::ZERO,
                        layer1_hue2: Vec4::ZERO,
                        layer1_hue3: Vec4::ZERO,
                        fresnel1: Vec4::ZERO,
                        angle0: Vec4::ZERO,
                        angle1: Vec4::ZERO,
                        world_to_proj: Mat4::IDENTITY,
                        layer1_texture: None,
                    }),
                });
        let fresnel = |material: &Handle<ProjectorDecalMaterial>| FxProjectorFresnel {
            age: 0.0,
            duration: 10.0,
            edge0: None,
            facing0: None,
            intensity0: Some(Curve::constant(0.25)),
            angle_start0: Curve::constant(180.0),
            angle_stop0: Curve::constant(180.0),
            edge1: None,
            facing1: None,
            intensity1: None,
            angle_start1: Curve::constant(180.0),
            angle_stop1: Curve::constant(180.0),
            color1: None,
            world_matrix: None,
            material: material.clone(),
        };
        let unseen = world
            .spawn((fresnel(&material), ViewVisibility::HIDDEN))
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(step_projector_fresnel);
        let intensity = |world: &World| {
            let materials = world.resource::<Assets<ProjectorDecalMaterial>>();
            materials.get(&material).unwrap().extension.intensity
        };
        let before = intensity(&world);
        assert!((before - 0.25).abs() > 0.1);
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(500));
        schedule.run(&mut world);
        assert_eq!(intensity(&world), before);
        let age = world.get::<FxProjectorFresnel>(unseen).unwrap().age;
        assert!((age - 0.5).abs() < 1e-4);

        // Without a visibility of its own it counts as seen.
        world.entity_mut(unseen).remove::<ViewVisibility>();
        schedule.run(&mut world);
        assert_eq!(intensity(&world), 0.25);

        // A picture is sorted behind the world only when a sky paints it.
        let bias = |world: &World| {
            let materials = world.resource::<Assets<ProjectorDecalMaterial>>();
            materials.get(&material).unwrap().base.depth_bias
        };
        let authored = bias(&world);
        let mut sort = Schedule::default();
        sort.add_systems(sort_sky_projectors);
        let picture = || (MeshMaterial3d(material.clone()), FxDecalOverlay(unseen));
        world.spawn(picture());
        sort.run(&mut world);
        assert_eq!(bias(&world), authored);
        let sky = world.spawn(viewer::skydome::SkysceneFxRoot::default()).id();
        let node = world.spawn(ChildOf(sky)).id();
        world.spawn((picture(), ChildOf(node)));
        sort.run(&mut world);
        assert_eq!(bias(&world), viewer::skydome::SKY_FX_SORT_BIAS);
    }
}
