//! Holograms for holocall actors and props.
//!
//! Adding [`HologramActor`] to an actor root swaps all descendant meshes to
//! [`HologramMaterial`] (unlit, `AlphaMode::Blend`), which draws them in the
//! main pass as SWTOR's projected speakers look: the three-stop projector hue
//! ramp, moving screen-space scanlines, a glowing silhouette edge and a light
//! flicker (`hologram.wgsl`). An offscreen capture with a screen-space
//! composite (`hologram_post.wgsl`) is kept below but not scheduled: its
//! composite never reached the frame.

use bevy::asset::{RenderAssetUsages, embedded_asset, load_embedded_asset};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    AddressMode, AsBindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    BlendState, CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode,
    FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, StoreOp,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderRef};

use crate::MainCamera;
use crate::atlas_char::AtlasCharMaterial;
use crate::creature::CreatureMaterial;
use crate::eye::EyeMaterial;
use crate::garment::GarmentMaterial;
use crate::garment_scrolling::GarmentScrollingMaterial;
use crate::hair::HairMaterial;
use crate::skin::SkinMaterial;
use crate::uber_hueable::UberHueableMaterial;

/// Dedicated render layer used by the offscreen hologram capture camera.
pub const HOLOGRAM_RENDER_LAYER: usize = 12;

/// A `StandardMaterial` extended with the hologram offscreen capture shader.
pub type HologramMaterial = ExtendedMaterial<StandardMaterial, HologramMaterialExt>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct HologramMaterialUniform {
    pub tint: Vec4,
    /// The `Holo` material's four projector hue stops, bright (`hue0`) to
    /// dark (`hue3`), as gamma-space colours.
    pub projector_hue0: Vec4,
    pub projector_hue1: Vec4,
    pub projector_hue2: Vec4,
    pub projector_hue3: Vec4,
    /// The scanline colour the bands add (`SetHologramScanlineColor`).
    pub scanline_color: Vec4,
    pub scanline_density: f32,
    pub scanline_speed: f32,
    pub rim_power: f32,
    pub intensity: f32,
    pub core_intensity: f32,
    pub flicker_amount: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[uniform(100, HologramMaterialUniform)]
pub struct HologramMaterialExt {
    pub tint: Vec4,
    pub projector_hue0: Vec4,
    pub projector_hue1: Vec4,
    pub projector_hue2: Vec4,
    pub projector_hue3: Vec4,
    pub scanline_color: Vec4,
    pub scanline_density: f32,
    pub scanline_speed: f32,
    pub rim_power: f32,
    pub intensity: f32,
    pub core_intensity: f32,
    pub flicker_amount: f32,
}

impl Default for HologramMaterialExt {
    fn default() -> Self {
        // SWTOR's default hologram colours (the renderer's
        // `SetDefaultHologramColors`): four projector hue stops, `hue0` the
        // bright end of the ramp and `hue3` the dark end, and a grey
        // scanline colour. Gamma-space values, converted once in the shader.
        // `tint` is the `Holo` material's `projectorColor`, white by default.
        Self {
            tint: Vec4::new(1.0, 1.0, 1.0, 1.0),
            projector_hue0: Vec4::new(0.129412, 0.937255, 0.976471, 1.0),
            projector_hue1: Vec4::new(0.203922, 0.627451, 0.792157, 1.0),
            projector_hue2: Vec4::new(0.168627, 0.27451, 0.486275, 1.0),
            projector_hue3: Vec4::new(0.011765, 0.023529, 0.047059, 1.0),
            scanline_color: Vec4::new(0.129412, 0.129412, 0.129412, 1.0),
            scanline_density: 110.0,
            scanline_speed: 6.0,
            rim_power: 2.2,
            intensity: 2.4,
            core_intensity: 0.55,
            flicker_amount: 0.08,
        }
    }
}

impl From<&HologramMaterialExt> for HologramMaterialUniform {
    fn from(ext: &HologramMaterialExt) -> Self {
        Self {
            tint: ext.tint,
            projector_hue0: ext.projector_hue0,
            projector_hue1: ext.projector_hue1,
            projector_hue2: ext.projector_hue2,
            projector_hue3: ext.projector_hue3,
            scanline_color: ext.scanline_color,
            scanline_density: ext.scanline_density,
            scanline_speed: ext.scanline_speed,
            rim_power: ext.rim_power,
            intensity: ext.intensity,
            core_intensity: ext.core_intensity,
            flicker_amount: ext.flicker_amount,
            _pad0: 0.0,
            _pad1: 0.0,
        }
    }
}

/// Global hologram settings synced to all active [`HologramMaterial`] assets
/// and the screen-space [`HologramPostComposite`] pass.
#[derive(Resource, Debug, Clone)]
pub struct HologramSettings {
    pub tint: Vec4,
    pub projector_hue0: Vec4,
    pub projector_hue1: Vec4,
    pub projector_hue2: Vec4,
    pub projector_hue3: Vec4,
    pub scanline_color: Vec4,
    pub scanline_density: f32,
    pub scanline_speed: f32,
    pub rim_power: f32,
    pub intensity: f32,
    pub core_intensity: f32,
    pub flicker_amount: f32,
}

impl Default for HologramSettings {
    fn default() -> Self {
        let d = HologramMaterialExt::default();
        Self {
            tint: d.tint,
            projector_hue0: d.projector_hue0,
            projector_hue1: d.projector_hue1,
            projector_hue2: d.projector_hue2,
            projector_hue3: d.projector_hue3,
            scanline_color: d.scanline_color,
            scanline_density: d.scanline_density,
            scanline_speed: d.scanline_speed,
            rim_power: d.rim_power,
            intensity: d.intensity,
            core_intensity: d.core_intensity,
            flicker_amount: d.flicker_amount,
        }
    }
}

impl HologramSettings {
    /// Sets a single hologram color and derives the three projector hue stops.
    pub fn set_color(&mut self, color: Color) {
        // Gamma-space stops like the default palette: `hue0` bright,
        // `hue1` the colour itself, `hue3` nearly black.
        let c = color.to_srgba();
        self.tint = Vec4::new(c.red, c.green, c.blue, 1.0);
        self.projector_hue0 = Vec4::new(
            (c.red + 0.35).min(1.0),
            (c.green + 0.35).min(1.0),
            (c.blue + 0.35).min(1.0),
            1.0,
        );
        self.projector_hue1 = Vec4::new(c.red, c.green, c.blue, 1.0);
        self.projector_hue2 = Vec4::new(c.red * 0.5, c.green * 0.5, c.blue * 0.6, 1.0);
        self.projector_hue3 = Vec4::new(c.red * 0.06, c.green * 0.06, c.blue * 0.06, 1.0);
    }

    /// Sets explicit three-stop `projectorHue0`, `projectorHue1`, and `projectorHue3`.
    pub fn set_projector_hues(&mut self, hue0: Vec4, hue1: Vec4, hue3: Vec4) {
        self.projector_hue0 = hue0;
        self.projector_hue1 = hue1;
        self.projector_hue3 = hue3;
    }

    /// Sets core luminance fill and overall glow intensity.
    pub fn set_core_intensity(&mut self, core_intensity: f32, intensity: f32) {
        self.core_intensity = core_intensity.max(0.0);
        self.intensity = intensity.max(0.0);
    }

    /// Sets scanline density, vertical drift speed, and signal flicker amount.
    pub fn set_scanlines(&mut self, density: f32, speed: f32, flicker_amount: f32) {
        self.scanline_density = density.max(1.0);
        self.scanline_speed = speed;
        self.flicker_amount = flicker_amount.clamp(0.0, 0.5);
    }
}

impl MaterialExtension for HologramMaterialExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/hologram.wgsl".into()
    }
}

/// Marker placed on an actor root entity while hologram mode is active.
#[derive(Component, Default, Clone, Copy)]
pub struct HologramActor;

/// Original material handle and render layer saved on a descendant mesh while
/// its actor is in hologram mode.
#[derive(Component)]
struct SavedFromHologram {
    material: SavedHoloMat,
    layers: Option<RenderLayers>,
}

enum SavedHoloMat {
    Standard(Handle<StandardMaterial>),
    Skin(Handle<SkinMaterial>),
    Hair(Handle<HairMaterial>),
    Eye(Handle<EyeMaterial>),
    Garment(Handle<GarmentMaterial>),
    GarmentScrolling(Handle<GarmentScrollingMaterial>),
    Creature(Handle<CreatureMaterial>),
    UberHueable(Handle<UberHueableMaterial>),
    AtlasChar(Handle<AtlasCharMaterial>),
}

/// Cache of `HologramMaterial` handles keyed by source material `UntypedAssetId`.
#[derive(Resource, Default)]
pub struct HologramCache(
    std::collections::HashMap<bevy::asset::UntypedAssetId, Handle<HologramMaterial>>,
);

impl crate::upgrades::ForgetMaterials for HologramCache {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|id, _| {
            id.try_typed::<StandardMaterial>()
                .map_or(true, |id| !gone.contains(&id))
        });
    }
}

/// Offscreen hologram capture camera marker.
#[derive(Component)]
struct HologramCaptureCamera;

/// Resource holding the offscreen RGBA16F overlay image used for screen-space
/// hologram compositing.
#[derive(Resource)]
struct HologramOverlayTarget {
    image: Handle<Image>,
    size: UVec2,
}

/// Component attached to [`MainCamera`] and extracted to the render world so
/// `apply_hologram_composite` knows when and what to composite.
#[derive(Component, Clone, ExtractComponent)]
pub struct HologramPostComposite {
    pub overlay: Handle<Image>,
    pub active: bool,
    pub projector_hue0: Vec4,
    pub projector_hue1: Vec4,
    pub projector_hue3: Vec4,
    pub clock: f32,
    pub scanline_sharpness: f32,
    pub intensity: f32,
    pub flicker_amount: f32,
    pub core_intensity: f32,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct HologramPostUniform {
    projector_hue0: Vec4,
    projector_hue1: Vec4,
    projector_hue3: Vec4,
    timing_and_inv_size: Vec4,
    visual_params: Vec4,
}

fn make_overlay_image(size: UVec2) -> Image {
    let w = size.x.max(1);
    let h = size.y.max(1);
    let mut img = Image::new_fill(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0u8; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_DST;
    img
}

/// Registers the hologram capture material, offscreen capture camera, actor
/// swap systems, and `Core3d` screen-space post-composite pass.
pub struct HologramPlugin;

impl Plugin for HologramPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hologram.wgsl");
        embedded_asset!(app, "hologram_post.wgsl");
        let overlay = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(make_overlay_image(UVec2::new(64, 64)));
        app.init_resource::<HologramSettings>()
            .init_resource::<HologramCache>()
            .insert_resource(HologramOverlayTarget {
                image: overlay,
                size: UVec2::new(64, 64),
            })
            .add_plugins((
                MaterialPlugin::<HologramMaterial>::default(),
                ExtractComponentPlugin::<HologramPostComposite>::default(),
            ))
            .add_systems(
                PostUpdate,
                (
                    apply_hologram_mode,
                    restore_hologram_mode,
                    sync_hologram_settings,
                ),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<HologramCache>);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SpecializedRenderPipelines<HologramPostPipeline>>()
            .add_systems(RenderStartup, init_hologram_post_pipeline)
            .add_systems(
                Render,
                prepare_hologram_post_pipelines.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                apply_hologram_composite
                    .after(Core3dSystems::PostProcess)
                    .before(crate::colorcube::ColorCubePass),
            );
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_hologram_mode(
    mut commands: Commands,
    // Every frame, not only when the marker arrives: a character's skin,
    // hair and eye materials are put on its meshes after it is dressed, and
    // each one that lands on a hologram is swapped as it comes.
    added: Query<Entity, With<HologramActor>>,
    children: Query<&Children>,
    meshes: Query<(
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<SkinMaterial>>,
        Option<&MeshMaterial3d<HairMaterial>>,
        Option<&MeshMaterial3d<EyeMaterial>>,
        Option<&MeshMaterial3d<GarmentMaterial>>,
        Option<&MeshMaterial3d<GarmentScrollingMaterial>>,
        Option<&MeshMaterial3d<CreatureMaterial>>,
        Option<&MeshMaterial3d<UberHueableMaterial>>,
        Option<&MeshMaterial3d<AtlasCharMaterial>>,
        Option<&RenderLayers>,
    )>,
    standard: Res<Assets<StandardMaterial>>,
    skins: Res<Assets<SkinMaterial>>,
    hairs: Res<Assets<HairMaterial>>,
    eyes: Res<Assets<EyeMaterial>>,
    garments: Res<Assets<GarmentMaterial>>,
    gs_mats: Res<Assets<GarmentScrollingMaterial>>,
    creatures: Res<Assets<CreatureMaterial>>,
    hueables: Res<Assets<UberHueableMaterial>>,
    atlas_mats: Res<Assets<AtlasCharMaterial>>,
    mut holograms: ResMut<Assets<HologramMaterial>>,
    (mut cache, settings): (ResMut<HologramCache>, Res<HologramSettings>),
    // A mesh whose character material (skin, hair, eyes, garment, ...) has
    // not replaced its plain one yet: swapping it now would keep the undyed
    // textures (dark hair, pale skin, red eyes), so it waits for the upgrade.
    (pending, mut waited): (
        Query<
            (),
            (
                With<MeshMaterial3d<StandardMaterial>>,
                Or<(
                    With<crate::skin::SkinMesh>,
                    With<crate::hair::HairMesh>,
                    With<crate::eye::EyeMesh>,
                    With<crate::garment::GarmentMesh>,
                    With<crate::garment_scrolling::GarmentScrollingMesh>,
                    With<crate::creature::CreatureMesh>,
                    With<crate::uber_hueable::UberHueableMesh>,
                    With<crate::atlas_char::AtlasCharMesh>,
                )>,
            ),
        >,
        Local<std::collections::HashMap<Entity, u32>>,
    ),
) {
    waited.retain(|root, _| added.contains(*root));
    for root in &added {
        // How many frames this hologram has waited for its upgrades; after
        // about a second a plain material is taken as it is.
        let frames = waited.entry(root).or_insert(0);
        *frames += 1;
        let patient = *frames < 60;
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            if patient && pending.contains(entity) {
                continue;
            }
            let Ok((
                std_m,
                skin_m,
                hair_m,
                eye_m,
                garment_m,
                gs_m,
                creature_m,
                uh_m,
                atlas_m,
                layers,
            )) = meshes.get(entity)
            else {
                continue;
            };
            let (source_id, saved_mat, base_mat) = if let Some(m) = std_m
                && let Some(base) = standard.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Standard(m.0.clone()),
                    base.clone(),
                )
            } else if let Some(m) = skin_m
                && let Some(mat) = skins.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Skin(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = hair_m
                && let Some(mat) = hairs.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Hair(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = eye_m
                && let Some(mat) = eyes.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Eye(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = garment_m
                && let Some(mat) = garments.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Garment(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = gs_m
                && let Some(mat) = gs_mats.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::GarmentScrolling(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = creature_m
                && let Some(mat) = creatures.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::Creature(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = uh_m
                && let Some(mat) = hueables.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::UberHueable(m.0.clone()),
                    mat.base.clone(),
                )
            } else if let Some(m) = atlas_m
                && let Some(mat) = atlas_mats.get(&m.0)
            {
                (
                    m.0.id().untyped(),
                    SavedHoloMat::AtlasChar(m.0.clone()),
                    mat.base.clone(),
                )
            } else {
                continue;
            };

            let holo_handle = cache
                .0
                .entry(source_id)
                .or_insert_with(|| {
                    let mut base = base_mat;
                    base.unlit = true;
                    base.alpha_mode = AlphaMode::Blend;
                    crate::materials::sync_double_sided_cull_mode(&mut base);
                    holograms.add(HologramMaterial {
                        base,
                        extension: HologramMaterialExt {
                            tint: settings.tint,
                            projector_hue0: settings.projector_hue0,
                            projector_hue1: settings.projector_hue1,
                            projector_hue2: settings.projector_hue2,
                            projector_hue3: settings.projector_hue3,
                            scanline_color: settings.scanline_color,
                            scanline_density: settings.scanline_density,
                            scanline_speed: settings.scanline_speed,
                            rim_power: settings.rim_power,
                            intensity: settings.intensity,
                            core_intensity: settings.core_intensity,
                            flicker_amount: settings.flicker_amount,
                        },
                    })
                })
                .clone();

            let mut ec = commands.entity(entity);
            match &saved_mat {
                SavedHoloMat::Standard(_) => {
                    ec.remove::<MeshMaterial3d<StandardMaterial>>();
                }
                SavedHoloMat::Skin(_) => {
                    ec.remove::<MeshMaterial3d<SkinMaterial>>();
                }
                SavedHoloMat::Hair(_) => {
                    ec.remove::<MeshMaterial3d<HairMaterial>>();
                }
                SavedHoloMat::Eye(_) => {
                    ec.remove::<MeshMaterial3d<EyeMaterial>>();
                }
                SavedHoloMat::Garment(_) => {
                    ec.remove::<MeshMaterial3d<GarmentMaterial>>();
                }
                SavedHoloMat::GarmentScrolling(_) => {
                    ec.remove::<MeshMaterial3d<GarmentScrollingMaterial>>();
                }
                SavedHoloMat::Creature(_) => {
                    ec.remove::<MeshMaterial3d<CreatureMaterial>>();
                }
                SavedHoloMat::UberHueable(_) => {
                    ec.remove::<MeshMaterial3d<UberHueableMaterial>>();
                }
                SavedHoloMat::AtlasChar(_) => {
                    ec.remove::<MeshMaterial3d<AtlasCharMaterial>>();
                }
            }
            ec.insert((
                SavedFromHologram {
                    material: saved_mat,
                    layers: layers.cloned(),
                },
                MeshMaterial3d(holo_handle),
            ));
        }
    }
}

fn restore_hologram_mode(
    mut commands: Commands,
    mut removed: RemovedComponents<HologramActor>,
    children: Query<&Children>,
    saved_q: Query<&SavedFromHologram>,
) {
    for root in removed.read() {
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            let Ok(saved) = saved_q.get(entity) else {
                continue;
            };
            let mut ec = commands.entity(entity);
            ec.remove::<(MeshMaterial3d<HologramMaterial>, SavedFromHologram)>();
            if let Some(orig_layers) = &saved.layers {
                ec.insert(orig_layers.clone());
            } else {
                ec.remove::<RenderLayers>();
            }
            match &saved.material {
                SavedHoloMat::Standard(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::Skin(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::Hair(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::Eye(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::Garment(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::GarmentScrolling(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::Creature(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::UberHueable(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
                SavedHoloMat::AtlasChar(h) => {
                    ec.insert(MeshMaterial3d(h.clone()));
                }
            }
        }
    }
}

fn sync_hologram_settings(
    settings: Res<HologramSettings>,
    cache: Res<HologramCache>,
    mut holograms: ResMut<Assets<HologramMaterial>>,
) {
    if !settings.is_changed() {
        return;
    }
    for handle in cache.0.values() {
        if let Some(mut mat) = holograms.get_mut(handle) {
            mat.extension.tint = settings.tint;
            mat.extension.projector_hue0 = settings.projector_hue0;
            mat.extension.projector_hue1 = settings.projector_hue1;
            mat.extension.projector_hue2 = settings.projector_hue2;
            mat.extension.projector_hue3 = settings.projector_hue3;
            mat.extension.scanline_color = settings.scanline_color;
            mat.extension.scanline_density = settings.scanline_density;
            mat.extension.scanline_speed = settings.scanline_speed;
            mat.extension.rim_power = settings.rim_power;
            mat.extension.intensity = settings.intensity;
            mat.extension.core_intensity = settings.core_intensity;
            mat.extension.flicker_amount = settings.flicker_amount;
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
// The offscreen capture and its screen-space composite are kept for a later
// look, but holograms now draw in the main pass (`hologram.wgsl`).
#[allow(dead_code)]
fn sync_hologram_capture_camera(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<HologramSettings>,
    holo_actors: Query<(), With<HologramActor>>,
    main_cam: Query<(Entity, &Camera, &Transform, &Projection), With<MainCamera>>,
    mut capture_cam: Query<
        (&mut Camera, &mut Transform, &mut Projection),
        (With<HologramCaptureCamera>, Without<MainCamera>),
    >,
    mut target: ResMut<HologramOverlayTarget>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok((main_ent, main_camera, main_tf, main_proj)) = main_cam.single() else {
        return;
    };
    let active = !holo_actors.is_empty();

    if active
        && let Some(vp) = main_camera.physical_viewport_size()
        && vp.x > 0
        && vp.y > 0
        && vp != target.size
    {
        if let Some(mut img) = images.get_mut(&target.image) {
            img.resize(Extent3d {
                width: vp.x,
                height: vp.y,
                depth_or_array_layers: 1,
            });
            target.size = vp;
        }
    }

    if let Ok((mut cam, mut tf, mut proj)) = capture_cam.single_mut() {
        cam.is_active = active;
        if active {
            *tf = *main_tf;
            *proj = main_proj.clone();
        }
    } else if active {
        commands.spawn((
            HologramCaptureCamera,
            Camera3d::default(),
            Camera {
                order: -10,
                is_active: true,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            RenderTarget::Image(ImageRenderTarget {
                handle: target.image.clone(),
                scale_factor: 1.0,
            }),
            *main_tf,
            main_proj.clone(),
            RenderLayers::layer(HOLOGRAM_RENDER_LAYER),
            Msaa::Off,
            Tonemapping::None,
        ));
    }

    commands.entity(main_ent).insert(HologramPostComposite {
        overlay: target.image.clone(),
        active,
        projector_hue0: settings.projector_hue0,
        projector_hue1: settings.projector_hue1,
        projector_hue3: settings.projector_hue3,
        clock: time.elapsed_secs(),
        scanline_sharpness: (settings.scanline_density * 0.02).clamp(1.0, 6.0),
        intensity: settings.intensity,
        flicker_amount: settings.flicker_amount,
        core_intensity: settings.core_intensity,
    });
}

#[derive(Resource)]
struct HologramPostPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    fragment_shader: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct HologramPostPipelineKey {
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for HologramPostPipeline {
    type Key = HologramPostPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("openhero_hologram_post_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.fragment_shader.clone(),
                entry_point: Some("fs_main".into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct ViewHologramPostPipeline(CachedRenderPipelineId);

fn init_hologram_post_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "openhero_hologram_post_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<HologramPostUniform>(false),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    commands.insert_resource(HologramPostPipeline {
        layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        fragment_shader: load_embedded_asset!(asset_server.as_ref(), "hologram_post.wgsl"),
    });
}

fn prepare_hologram_post_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<HologramPostPipeline>>,
    holo_pipeline: Res<HologramPostPipeline>,
    views: Query<(Entity, &ExtractedView, Option<&HologramPostComposite>), With<ViewTarget>>,
) {
    for (entity, view, comp) in &views {
        if comp.is_none() {
            commands.entity(entity).remove::<ViewHologramPostPipeline>();
            continue;
        }
        let id = pipelines.specialize(
            &pipeline_cache,
            &holo_pipeline,
            HologramPostPipelineKey {
                target_format: view.target_format,
            },
        );
        commands.entity(entity).insert(ViewHologramPostPipeline(id));
    }
}

fn apply_hologram_composite(
    view: ViewQuery<(
        &ViewTarget,
        &ViewHologramPostPipeline,
        &HologramPostComposite,
    )>,
    pipeline_cache: Res<PipelineCache>,
    holo_pipeline: Res<HologramPostPipeline>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let (target, view_pipeline, comp) = view.into_inner();
    if !comp.active {
        return;
    }
    let Some(pipeline) = pipeline_cache.get_render_pipeline(view_pipeline.0) else {
        return;
    };
    let Some(overlay_gpu) = gpu_images.get(&comp.overlay) else {
        return;
    };

    let size = overlay_gpu.texture_descriptor.size;
    let inv_w = 1.0 / size.width.max(1) as f32;
    let inv_h = 1.0 / size.height.max(1) as f32;

    let mut uniform = UniformBuffer::from(HologramPostUniform {
        projector_hue0: comp.projector_hue0,
        projector_hue1: comp.projector_hue1,
        projector_hue3: comp.projector_hue3,
        timing_and_inv_size: Vec4::new(comp.clock, inv_w, inv_h, comp.scanline_sharpness),
        visual_params: Vec4::new(
            comp.intensity,
            comp.flicker_amount,
            comp.core_intensity,
            1.0,
        ),
    });
    uniform.write_buffer(ctx.render_device(), &render_queue);
    let Some(uniform_binding) = uniform.binding() else {
        return;
    };

    let bind_group = ctx.render_device().create_bind_group(
        "openhero_hologram_post_bind_group",
        &pipeline_cache.get_bind_group_layout(&holo_pipeline.layout),
        &BindGroupEntries::sequential((
            &overlay_gpu.texture_view,
            &holo_pipeline.sampler,
            uniform_binding,
        )),
    );

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("openhero_hologram_post_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target.main_texture_view(),
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
}
