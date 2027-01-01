//! Screen-space post-composite Force Ghost and Stealth overlay system.
//!
//! Adding [`ForceGhostActor`] to an actor root swaps all descendant meshes to
//! [`ForceGhostMaterial`] (binding each character material's raw `gloss_map`
//! for `glossMap.a` masking) on [`FORCE_GHOST_RENDER_LAYER`] so an offscreen
//! capture camera renders them into an RGBA16F overlay texture. A `Core3d`
//! 3-pass fullscreen post-composite pipeline (`force_ghost_post.wgsl`) then
//! executes a separable horizontal + vertical Gaussian blur driven by
//! `gaussian_sigma` and `gaussian_kernel_sample_count`, and alpha-blends the
//! result over the scene.

use std::collections::HashMap;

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
    AddressMode, AsBindGroup, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor,
    BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, BufferId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, DynamicUniformBuffer, Extent3d,
    FilterMode, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, StoreOp,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{GpuImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, ShaderRef};

use crate::MainCamera;
use crate::atlas_char::AtlasCharMaterial;
use crate::bindless::Bindless;
use crate::creature::CreatureMaterial;
use crate::eye::EyeMaterial;
use crate::garment::GarmentMaterial;
use crate::garment_scrolling::GarmentScrollingMaterial;
use crate::hair::HairMaterial;
use crate::skin::SkinMaterial;
use crate::uber_hueable::UberHueableMaterial;

/// Dedicated render layer used by the offscreen Force Ghost capture camera.
pub const FORCE_GHOST_RENDER_LAYER: usize = 13;

/// A `StandardMaterial` extended with the Force Ghost / Stealth shader.
pub type ForceGhostMaterial = ExtendedMaterial<StandardMaterial, Bindless<ForceGhostMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct ForceGhostUniform {
    pub hue: Vec4,
    pub blend_control: f32,
    pub transparency: f32,
    pub gaussian_sigma: f32,
    pub sample_count: u32,
    pub has_gloss_map: u32,
    /// `0` = Force Ghost offscreen capture (`glossMap.a` mask), `1` = direct Stealth translucency.
    pub render_mode: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

/// Whether a body is drawn straight into the main picture, as the stealth look
/// is. The ghost look is drawn into a picture of its own first.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ForceGhostKey {
    pub direct: bool,
}

impl From<&ForceGhostMaterialExt> for ForceGhostKey {
    fn from(ext: &ForceGhostMaterialExt) -> Self {
        Self {
            direct: ext.render_mode == 1,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(ForceGhostKey)]
#[data(100, ForceGhostUniform, binding_array(104))]
#[bindless(index_table(range(100..103), binding(103)))]
pub struct ForceGhostMaterialExt {
    pub hue: Vec4,
    pub blend_control: f32,
    pub transparency: f32,
    pub gaussian_sigma: f32,
    pub sample_count: u32,
    pub has_gloss_map: u32,
    pub render_mode: u32,
    #[texture(101)]
    #[sampler(102)]
    pub gloss_map: Option<Handle<Image>>,
}

impl Default for ForceGhostMaterialExt {
    fn default() -> Self {
        Self {
            hue: Vec4::new(0.42, 0.78, 1.0, 1.35),
            blend_control: 0.85,
            transparency: 0.65,
            gaussian_sigma: 2.0,
            sample_count: 8,
            has_gloss_map: 0,
            render_mode: 0,
            gloss_map: None,
        }
    }
}

impl From<&ForceGhostMaterialExt> for ForceGhostUniform {
    fn from(ext: &ForceGhostMaterialExt) -> Self {
        Self {
            hue: ext.hue,
            blend_control: ext.blend_control,
            transparency: ext.transparency,
            gaussian_sigma: ext.gaussian_sigma,
            sample_count: ext.sample_count,
            has_gloss_map: ext.has_gloss_map,
            render_mode: ext.render_mode,
            _pad1: 0,
            _pad2: 0,
        }
    }
}

impl MaterialExtension for ForceGhostMaterialExt {
    /// The ghost's own picture needs its coverage in the alpha. In the main
    /// picture the alpha is the bloom amount of what lies behind the body.
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        if key.bind_group_data.direct {
            crate::upgrades::game_alpha_channel_blend(descriptor);
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/force_ghost.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Global Force Ghost overlay parameters applied to active [`ForceGhostActor`]s
/// and the screen-space separable Gaussian blur + composite pass.
#[derive(Resource, Debug, Clone)]
pub struct ForceGhostSettings {
    pub hue: Vec4,
    pub blend_control: f32,
    pub transparency: f32,
    pub gaussian_sigma: f32,
    pub gaussian_kernel_sample_count: u32,
}

impl Default for ForceGhostSettings {
    fn default() -> Self {
        let d = ForceGhostMaterialExt::default();
        Self {
            hue: d.hue,
            blend_control: d.blend_control,
            transparency: d.transparency,
            gaussian_sigma: d.gaussian_sigma,
            gaussian_kernel_sample_count: d.sample_count,
        }
    }
}

/// Marker placed on an actor root entity while Force Ghost rendering is active.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ForceGhostActor;

/// Marker placed on an actor root entity while combat stealth translucency is active.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct StealthActor;

#[derive(Component, Clone)]
struct SavedFromForceGhost {
    material: SavedGhostMat,
    layers: Option<RenderLayers>,
}

#[derive(Clone)]
enum SavedGhostMat {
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

#[derive(Resource, Default)]
pub struct ForceGhostCache(HashMap<bevy::asset::UntypedAssetId, Handle<ForceGhostMaterial>>);

impl crate::upgrades::ForgetMaterials for ForceGhostCache {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        let big_unload = gone.len() >= 32 || self.0.len() > 256;
        self.0.retain(|id, _| {
            id.try_typed::<StandardMaterial>()
                .map_or(!big_unload, |id| !gone.contains(&id))
        });
    }
}

#[derive(Resource, Default)]
pub struct StealthCache(HashMap<bevy::asset::UntypedAssetId, Handle<ForceGhostMaterial>>);

impl crate::upgrades::ForgetMaterials for StealthCache {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        let big_unload = gone.len() >= 32 || self.0.len() > 256;
        self.0.retain(|id, _| {
            id.try_typed::<StandardMaterial>()
                .map_or(!big_unload, |id| !gone.contains(&id))
        });
    }
}

#[derive(Component)]
struct ForceGhostCaptureCamera;

#[derive(Resource)]
struct ForceGhostOverlayTarget {
    image: Handle<Image>,
    size: UVec2,
}

/// Component attached to [`MainCamera`] and extracted to the render world to
/// drive the 3-pass separable Gaussian blur + alpha-blended Force Ghost overlay.
#[derive(Component, Clone, ExtractComponent)]
pub struct ForceGhostPostComposite {
    pub overlay: Handle<Image>,
    pub active: bool,
    pub hue: Vec4,
    pub blend_control: f32,
    pub transparency: f32,
    pub gaussian_sigma: f32,
    pub sample_count: u32,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct ForceGhostBlurUniform {
    step_and_center: Vec4,
    weights: [Vec4; 4],
}

#[derive(Clone, Copy, Default, ShaderType)]
struct ForceGhostCompositeUniform {
    hue: Vec4,
    controls: Vec4,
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

/// The pass that lays Force ghosts over the frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ForceGhostPass;

/// Registers the Force Ghost and Stealth shaders, material plugin, actor swap
/// systems, offscreen capture camera, and `Core3d` separable blur + composite pass.
pub struct ForceGhostPlugin;

impl Plugin for ForceGhostPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "force_ghost.wgsl");
        embedded_asset!(app, "force_ghost_post.wgsl");
        let overlay = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(make_overlay_image(UVec2::new(64, 64)));
        app.init_resource::<ForceGhostSettings>()
            .init_resource::<ForceGhostCache>()
            .init_resource::<StealthCache>()
            .insert_resource(ForceGhostOverlayTarget {
                image: overlay,
                size: UVec2::new(64, 64),
            })
            .add_plugins((
                MaterialPlugin::<ForceGhostMaterial>::default(),
                ExtractComponentPlugin::<ForceGhostPostComposite>::default(),
            ))
            .add_systems(
                PostUpdate,
                (
                    // A hologram that becomes a ghost first gets its layers
                    // back, which the ghost then keeps for later.
                    apply_force_ghost.after(crate::hologram::restore_hologram_meshes),
                    apply_stealth,
                    remove_force_ghost,
                    remove_stealth,
                    sync_force_ghost_settings,
                    sync_force_ghost_capture_camera,
                ),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<ForceGhostCache>)
            .add_systems(PostUpdate, crate::upgrades::prune::<StealthCache>);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SpecializedRenderPipelines<ForceGhostPostPipeline>>()
            .add_systems(RenderStartup, init_force_ghost_post_pipeline)
            .add_systems(
                Render,
                prepare_force_ghost_post_pipelines.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                apply_force_ghost_composite
                    .in_set(ForceGhostPass)
                    .after(Core3dSystems::PostProcess)
                    .before(crate::colorcube::ColorCubePass),
            );
    }
}

/// Extracts the base diffuse texture and raw `gloss_map` from a character
/// material (falling back to `metallic_roughness_texture` only when no raw
/// `gloss_map` is bound).
#[allow(clippy::too_many_arguments)]
fn extract_character_maps(
    std_m: Option<&MeshMaterial3d<StandardMaterial>>,
    skin_m: Option<&MeshMaterial3d<SkinMaterial>>,
    hair_m: Option<&MeshMaterial3d<HairMaterial>>,
    eye_m: Option<&MeshMaterial3d<EyeMaterial>>,
    gar_m: Option<&MeshMaterial3d<GarmentMaterial>>,
    gs_m: Option<&MeshMaterial3d<GarmentScrollingMaterial>>,
    creature_m: Option<&MeshMaterial3d<CreatureMaterial>>,
    uh_m: Option<&MeshMaterial3d<UberHueableMaterial>>,
    atlas_m: Option<&MeshMaterial3d<AtlasCharMaterial>>,
    std_mats: &Assets<StandardMaterial>,
    skin_mats: &Assets<SkinMaterial>,
    hair_mats: &Assets<HairMaterial>,
    eye_mats: &Assets<EyeMaterial>,
    garment_mats: &Assets<GarmentMaterial>,
    gs_mats: &Assets<GarmentScrollingMaterial>,
    creature_mats: &Assets<CreatureMaterial>,
    uh_mats: &Assets<UberHueableMaterial>,
    atlas_mats: &Assets<AtlasCharMaterial>,
    images: &mut Assets<Image>,
) -> Option<(
    SavedGhostMat,
    bevy::asset::UntypedAssetId,
    Option<Handle<Image>>,
    Option<Handle<Image>>,
)> {
    if let Some(m) = std_m {
        let s = std_mats.get(&m.0);
        let tex = s.and_then(|s| s.base_color_texture.clone());
        let gloss = crate::uber::world_gloss(m.0.id(), images)
            .or_else(|| s.and_then(|s| s.metallic_roughness_texture.clone()));
        Some((
            SavedGhostMat::Standard(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = skin_m {
        let s = skin_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::Skin(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = hair_m {
        let s = hair_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::Hair(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = eye_m {
        let s = eye_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::Eye(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = gar_m {
        let s = garment_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::Garment(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = gs_m {
        let s = gs_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::GarmentScrolling(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = creature_m {
        let s = creature_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::Creature(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = uh_m {
        let s = uh_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::UberHueable(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else if let Some(m) = atlas_m {
        let s = atlas_mats.get(&m.0);
        let tex = s.and_then(|s| s.base.base_color_texture.clone());
        let gloss = s.and_then(|s| {
            s.extension
                .gloss_map
                .clone()
                .or_else(|| s.base.metallic_roughness_texture.clone())
        });
        Some((
            SavedGhostMat::AtlasChar(m.0.clone()),
            m.0.id().untyped(),
            tex,
            gloss,
        ))
    } else {
        None
    }
}

fn remove_saved_source_material(ec: &mut EntityCommands, saved: &SavedGhostMat) {
    match saved {
        SavedGhostMat::Standard(_) => {
            ec.remove::<MeshMaterial3d<StandardMaterial>>();
        }
        SavedGhostMat::Skin(_) => {
            ec.remove::<MeshMaterial3d<SkinMaterial>>();
        }
        SavedGhostMat::Hair(_) => {
            ec.remove::<MeshMaterial3d<HairMaterial>>();
        }
        SavedGhostMat::Eye(_) => {
            ec.remove::<MeshMaterial3d<EyeMaterial>>();
        }
        SavedGhostMat::Garment(_) => {
            ec.remove::<MeshMaterial3d<GarmentMaterial>>();
        }
        SavedGhostMat::GarmentScrolling(_) => {
            ec.remove::<MeshMaterial3d<GarmentScrollingMaterial>>();
        }
        SavedGhostMat::Creature(_) => {
            ec.remove::<MeshMaterial3d<CreatureMaterial>>();
        }
        SavedGhostMat::UberHueable(_) => {
            ec.remove::<MeshMaterial3d<UberHueableMaterial>>();
        }
        SavedGhostMat::AtlasChar(_) => {
            ec.remove::<MeshMaterial3d<AtlasCharMaterial>>();
        }
    }
}

fn restore_saved_source_material(ec: &mut EntityCommands, saved: &SavedFromForceGhost) {
    ec.remove::<(MeshMaterial3d<ForceGhostMaterial>, SavedFromForceGhost)>();
    if let Some(orig_layers) = &saved.layers {
        ec.insert(orig_layers.clone());
    } else {
        ec.remove::<RenderLayers>();
    }
    match &saved.material {
        SavedGhostMat::Standard(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::Skin(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::Hair(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::Eye(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::Garment(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::GarmentScrolling(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::Creature(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::UberHueable(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
        SavedGhostMat::AtlasChar(h) => {
            ec.insert(MeshMaterial3d(h.clone()));
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_force_ghost(
    mut commands: Commands,
    added: Query<Entity, Added<ForceGhostActor>>,
    children_q: Query<&Children>,
    meshes_q: Query<
        (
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
        ),
        Without<SavedFromForceGhost>,
    >,
    std_mats: Res<Assets<StandardMaterial>>,
    skin_mats: Res<Assets<SkinMaterial>>,
    hair_mats: Res<Assets<HairMaterial>>,
    eye_mats: Res<Assets<EyeMaterial>>,
    garment_mats: Res<Assets<GarmentMaterial>>,
    gs_mats: Res<Assets<GarmentScrollingMaterial>>,
    creature_mats: Res<Assets<CreatureMaterial>>,
    uh_mats: Res<Assets<UberHueableMaterial>>,
    atlas_mats: Res<Assets<AtlasCharMaterial>>,
    settings: Res<ForceGhostSettings>,
    (mut ghosts, mut images): (ResMut<Assets<ForceGhostMaterial>>, ResMut<Assets<Image>>),
    mut cache: ResMut<ForceGhostCache>,
) {
    for root in &added {
        for ent in std::iter::once(root).chain(children_q.iter_descendants(root)) {
            let Ok((std_m, skin_m, hair_m, eye_m, gar_m, gs_m, cr_m, uh_m, at_m, layers)) =
                meshes_q.get(ent)
            else {
                continue;
            };
            let Some((saved_mat, src_id, base_tex, gloss_tex)) = extract_character_maps(
                std_m,
                skin_m,
                hair_m,
                eye_m,
                gar_m,
                gs_m,
                cr_m,
                uh_m,
                at_m,
                &std_mats,
                &skin_mats,
                &hair_mats,
                &eye_mats,
                &garment_mats,
                &gs_mats,
                &creature_mats,
                &uh_mats,
                &atlas_mats,
                &mut images,
            ) else {
                continue;
            };

            let ghost_handle = cache
                .0
                .entry(src_id)
                .or_insert_with(|| {
                    let has_gloss = u32::from(gloss_tex.is_some());
                    ghosts.add(ForceGhostMaterial {
                        base: StandardMaterial {
                            base_color: Color::WHITE,
                            base_color_texture: base_tex,
                            unlit: true,
                            alpha_mode: AlphaMode::Blend,
                            cull_mode: None,
                            ..default()
                        },
                        extension: Bindless(ForceGhostMaterialExt {
                            hue: settings.hue,
                            blend_control: settings.blend_control,
                            transparency: settings.transparency,
                            gaussian_sigma: settings.gaussian_sigma,
                            sample_count: settings.gaussian_kernel_sample_count,
                            has_gloss_map: has_gloss,
                            render_mode: 0,
                            gloss_map: gloss_tex,
                        }),
                    })
                })
                .clone();

            let mut ec = commands.entity(ent);
            remove_saved_source_material(&mut ec, &saved_mat);
            ec.insert((
                MeshMaterial3d(ghost_handle),
                SavedFromForceGhost {
                    material: saved_mat,
                    layers: layers.cloned(),
                },
                RenderLayers::layer(FORCE_GHOST_RENDER_LAYER),
            ));
        }
    }
}

fn sync_force_ghost_settings(
    settings: Res<ForceGhostSettings>,
    cache: Res<ForceGhostCache>,
    mut ghosts: ResMut<Assets<ForceGhostMaterial>>,
) {
    if !settings.is_changed() {
        return;
    }
    for handle in cache.0.values() {
        if let Some(mut mat) = ghosts.get_mut(handle) {
            mat.extension.hue = settings.hue;
            mat.extension.blend_control = settings.blend_control;
            mat.extension.transparency = settings.transparency;
            mat.extension.gaussian_sigma = settings.gaussian_sigma;
            mat.extension.sample_count = settings.gaussian_kernel_sample_count;
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_stealth(
    mut commands: Commands,
    added: Query<Entity, (Added<StealthActor>, Without<ForceGhostActor>)>,
    children_q: Query<&Children>,
    meshes_q: Query<
        (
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
        ),
        Without<SavedFromForceGhost>,
    >,
    std_mats: Res<Assets<StandardMaterial>>,
    skin_mats: Res<Assets<SkinMaterial>>,
    hair_mats: Res<Assets<HairMaterial>>,
    eye_mats: Res<Assets<EyeMaterial>>,
    garment_mats: Res<Assets<GarmentMaterial>>,
    gs_mats: Res<Assets<GarmentScrollingMaterial>>,
    creature_mats: Res<Assets<CreatureMaterial>>,
    uh_mats: Res<Assets<UberHueableMaterial>>,
    atlas_mats: Res<Assets<AtlasCharMaterial>>,
    (mut ghosts, mut images): (ResMut<Assets<ForceGhostMaterial>>, ResMut<Assets<Image>>),
    mut cache: ResMut<StealthCache>,
) {
    for root in &added {
        for ent in std::iter::once(root).chain(children_q.iter_descendants(root)) {
            let Ok((std_m, skin_m, hair_m, eye_m, gar_m, gs_m, cr_m, uh_m, at_m, layers)) =
                meshes_q.get(ent)
            else {
                continue;
            };
            let Some((saved_mat, src_id, base_tex, gloss_tex)) = extract_character_maps(
                std_m,
                skin_m,
                hair_m,
                eye_m,
                gar_m,
                gs_m,
                cr_m,
                uh_m,
                at_m,
                &std_mats,
                &skin_mats,
                &hair_mats,
                &eye_mats,
                &garment_mats,
                &gs_mats,
                &creature_mats,
                &uh_mats,
                &atlas_mats,
                &mut images,
            ) else {
                continue;
            };

            let stealth_handle = cache
                .0
                .entry(src_id)
                .or_insert_with(|| {
                    let has_gloss = u32::from(gloss_tex.is_some());
                    ghosts.add(ForceGhostMaterial {
                        base: StandardMaterial {
                            base_color: Color::WHITE,
                            base_color_texture: base_tex,
                            unlit: true,
                            alpha_mode: AlphaMode::Blend,
                            cull_mode: None,
                            ..default()
                        },
                        extension: Bindless(ForceGhostMaterialExt {
                            hue: Vec4::new(0.68, 0.78, 0.94, 0.55),
                            blend_control: 0.45,
                            transparency: 0.26,
                            gaussian_sigma: 1.5,
                            sample_count: 6,
                            has_gloss_map: has_gloss,
                            render_mode: 1,
                            gloss_map: gloss_tex,
                        }),
                    })
                })
                .clone();

            let mut ec = commands.entity(ent);
            remove_saved_source_material(&mut ec, &saved_mat);
            ec.insert((
                MeshMaterial3d(stealth_handle),
                SavedFromForceGhost {
                    material: saved_mat,
                    layers: layers.cloned(),
                },
            ));
        }
    }
}

fn remove_stealth(
    mut commands: Commands,
    mut removed: RemovedComponents<StealthActor>,
    ghost_actors: Query<(), With<ForceGhostActor>>,
    children_q: Query<&Children>,
    saved_q: Query<&SavedFromForceGhost>,
) {
    for root in removed.read() {
        if ghost_actors.contains(root) {
            continue;
        }
        for ent in std::iter::once(root).chain(children_q.iter_descendants(root)) {
            let Ok(saved) = saved_q.get(ent) else {
                continue;
            };
            let mut ec = commands.entity(ent);
            restore_saved_source_material(&mut ec, saved);
        }
    }
}

fn remove_force_ghost(
    mut commands: Commands,
    mut removed: RemovedComponents<ForceGhostActor>,
    children_q: Query<&Children>,
    saved_q: Query<&SavedFromForceGhost>,
) {
    for root in removed.read() {
        for ent in std::iter::once(root).chain(children_q.iter_descendants(root)) {
            let Ok(saved) = saved_q.get(ent) else {
                continue;
            };
            let mut ec = commands.entity(ent);
            restore_saved_source_material(&mut ec, saved);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_force_ghost_capture_camera(
    mut commands: Commands,
    settings: Res<ForceGhostSettings>,
    ghost_actors: Query<(), With<ForceGhostActor>>,
    main_cam: Query<
        (
            Entity,
            &Camera,
            &Transform,
            &Projection,
            Has<ForceGhostPostComposite>,
        ),
        With<MainCamera>,
    >,
    mut capture_cam: Query<
        (&mut Camera, &mut Transform, &mut Projection),
        (With<ForceGhostCaptureCamera>, Without<MainCamera>),
    >,
    mut target: ResMut<ForceGhostOverlayTarget>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok((main_ent, main_camera, main_tf, main_proj, has_comp)) = main_cam.single() else {
        return;
    };
    let active = !ghost_actors.is_empty();

    if active
        && let Some(vp) = main_camera.physical_viewport_size()
        && vp.x > 0
        && vp.y > 0
        && vp != target.size
        && let Some(mut img) = images.get_mut(&target.image)
    {
        img.resize(Extent3d {
            width: vp.x,
            height: vp.y,
            depth_or_array_layers: 1,
        });
        target.size = vp;
    }

    if let Ok((mut cam, mut tf, mut proj)) = capture_cam.single_mut() {
        cam.is_active = active;
        if active {
            *tf = *main_tf;
            *proj = main_proj.clone();
        }
    } else if active {
        commands.spawn((
            ForceGhostCaptureCamera,
            Camera3d::default(),
            Camera {
                order: -9,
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
            RenderLayers::layer(FORCE_GHOST_RENDER_LAYER),
            Msaa::Off,
            Tonemapping::None,
        ));
    }

    if active {
        if !has_comp || settings.is_changed() {
            commands.entity(main_ent).insert(ForceGhostPostComposite {
                overlay: target.image.clone(),
                active: true,
                hue: settings.hue,
                blend_control: settings.blend_control,
                transparency: settings.transparency,
                gaussian_sigma: settings.gaussian_sigma,
                sample_count: settings.gaussian_kernel_sample_count,
            });
        }
    } else if has_comp {
        commands
            .entity(main_ent)
            .remove::<ForceGhostPostComposite>();
    }
}

#[derive(Resource)]
struct ForceGhostPostPipeline {
    blur_layout: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    shader: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ForceGhostPassKind {
    BlurH,
    BlurV,
    Composite,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ForceGhostPostPipelineKey {
    kind: ForceGhostPassKind,
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for ForceGhostPostPipeline {
    type Key = ForceGhostPostPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let (label, entry_point, layout, blend) = match key.kind {
            ForceGhostPassKind::BlurH => (
                "openhero_force_ghost_blur_h_pipeline",
                "fs_blur_h",
                self.blur_layout.clone(),
                None,
            ),
            ForceGhostPassKind::BlurV => (
                "openhero_force_ghost_blur_v_pipeline",
                "fs_blur_v",
                self.blur_layout.clone(),
                None,
            ),
            ForceGhostPassKind::Composite => (
                "openhero_force_ghost_composite_pipeline",
                "fs_composite",
                self.composite_layout.clone(),
                // The frame's alpha is the bloom amount, and it stays.
                Some(BlendState {
                    color: BlendState::ALPHA_BLENDING.color,
                    alpha: BlendComponent {
                        src_factor: BlendFactor::Zero,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                }),
            ),
        };
        RenderPipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(entry_point.into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct ViewForceGhostPostPipelines {
    blur_h: CachedRenderPipelineId,
    blur_v: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
}

fn init_force_ghost_post_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let blur_layout = BindGroupLayoutDescriptor::new(
        "openhero_force_ghost_blur_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_2d(TextureSampleType::Float { filterable: true })),
                (1, sampler(SamplerBindingType::Filtering)),
                (2, uniform_buffer::<ForceGhostBlurUniform>(true)),
            ),
        ),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "openhero_force_ghost_composite_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_2d(TextureSampleType::Float { filterable: true })),
                (1, sampler(SamplerBindingType::Filtering)),
                (3, texture_2d(TextureSampleType::Float { filterable: true })),
                (4, uniform_buffer::<ForceGhostCompositeUniform>(true)),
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
    commands.insert_resource(ForceGhostPostPipeline {
        blur_layout,
        composite_layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "force_ghost_post.wgsl"),
    });
}

fn prepare_force_ghost_post_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<ForceGhostPostPipeline>>,
    fg_pipeline: Res<ForceGhostPostPipeline>,
    views: Query<(Entity, &ExtractedView, Option<&ForceGhostPostComposite>), With<ViewTarget>>,
) {
    for (entity, view, comp) in &views {
        if comp.is_none() {
            commands
                .entity(entity)
                .remove::<ViewForceGhostPostPipelines>();
            continue;
        }
        let blur_h = pipelines.specialize(
            &pipeline_cache,
            &fg_pipeline,
            ForceGhostPostPipelineKey {
                kind: ForceGhostPassKind::BlurH,
                target_format: TextureFormat::Rgba16Float,
            },
        );
        let blur_v = pipelines.specialize(
            &pipeline_cache,
            &fg_pipeline,
            ForceGhostPostPipelineKey {
                kind: ForceGhostPassKind::BlurV,
                target_format: TextureFormat::Rgba16Float,
            },
        );
        let composite = pipelines.specialize(
            &pipeline_cache,
            &fg_pipeline,
            ForceGhostPostPipelineKey {
                kind: ForceGhostPassKind::Composite,
                target_format: view.target_format,
            },
        );
        commands.entity(entity).insert(ViewForceGhostPostPipelines {
            blur_h,
            blur_v,
            composite,
        });
    }
}

#[derive(Default)]
struct ForceGhostPostCache {
    blur_uniforms: DynamicUniformBuffer<ForceGhostBlurUniform>,
    comp_uniforms: DynamicUniformBuffer<ForceGhostCompositeUniform>,
    blur_bgs: HashMap<(TextureViewId, Option<BufferId>), BindGroup>,
    last_blur_buf: Option<BufferId>,
    last_size: (u32, u32),
    comp_bgs: [(
        Option<(TextureViewId, TextureViewId, Option<BufferId>)>,
        Option<BindGroup>,
    ); 2],
    comp_next: usize,
}

/// Precomputes normalized Gaussian center weight and bilinear-paired
/// `(weight, offset)` taps packed two pairs per `Vec4` (`x = w_a, y = off_a,
/// z = w_b, w = off_b`), halving texture fetches per pass with identical output.
fn precompute_gaussian_weights(sigma: f32, radius: usize) -> (f32, usize, [Vec4; 4]) {
    let inv_two_sigma_sq = 1.0 / (2.0 * sigma * sigma);
    let mut raw = [0.0f32; 17];
    raw[0] = 1.0;
    let mut w_sum = 1.0f32;
    for i in 1..=radius {
        let fi = i as f32;
        let w = (-(fi * fi) * inv_two_sigma_sq).exp();
        raw[i] = w;
        w_sum += 2.0 * w;
    }
    let inv_sum = 1.0 / w_sum.max(0.0001);
    let w0 = raw[0] * inv_sum;
    let mut pairs = [Vec4::ZERO; 4];
    let mut pair_count = 0usize;
    let mut i = 1usize;
    while i <= radius {
        let wa = raw[i] * inv_sum;
        let (w_pair, off_pair) = if i < radius {
            let wb = raw[i + 1] * inv_sum;
            let wt = wa + wb;
            let off = if wt > 1e-7 {
                (i as f32 * wa + (i + 1) as f32 * wb) / wt
            } else {
                i as f32
            };
            (wt, off)
        } else {
            (wa, i as f32)
        };
        let slot = pair_count / 2;
        if pair_count.is_multiple_of(2) {
            pairs[slot].x = w_pair;
            pairs[slot].y = off_pair;
        } else {
            pairs[slot].z = w_pair;
            pairs[slot].w = off_pair;
        }
        pair_count += 1;
        i += 2;
    }
    (w0, pair_count, pairs)
}

#[allow(clippy::too_many_arguments)]
fn apply_force_ghost_composite(
    view: ViewQuery<(
        Entity,
        &ViewTarget,
        &ViewForceGhostPostPipelines,
        &ForceGhostPostComposite,
    )>,
    pipeline_cache: Res<PipelineCache>,
    fg_pipeline: Res<ForceGhostPostPipeline>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    mut texture_cache: ResMut<TextureCache>,
    render_queue: Res<RenderQueue>,
    mut caches: Local<HashMap<Entity, ForceGhostPostCache>>,
    mut ctx: RenderContext,
) {
    let (entity, target, view_pipelines, comp) = view.into_inner();
    if !comp.active {
        return;
    }
    let (Some(p_blur_h), Some(p_blur_v), Some(p_comp)) = (
        pipeline_cache.get_render_pipeline(view_pipelines.blur_h),
        pipeline_cache.get_render_pipeline(view_pipelines.blur_v),
        pipeline_cache.get_render_pipeline(view_pipelines.composite),
    ) else {
        return;
    };
    let Some(overlay_gpu) = gpu_images.get(&comp.overlay) else {
        return;
    };

    let full_w = overlay_gpu.texture_descriptor.size.width.max(1);
    let full_h = overlay_gpu.texture_descriptor.size.height.max(1);
    let inv_full_w = 1.0 / full_w as f32;
    let inv_full_h = 1.0 / full_h as f32;

    let blur_w = (full_w / 2).max(1);
    let blur_h = (full_h / 2).max(1);

    let desc = TextureDescriptor {
        label: Some("openhero_force_ghost_blur_tex"),
        size: Extent3d {
            width: blur_w,
            height: blur_h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    let blur_temp = texture_cache.get(ctx.render_device(), desc.clone());
    let blur_final = texture_cache.get(ctx.render_device(), desc);

    let sigma = comp.gaussian_sigma.max(0.25);
    let radius = comp.sample_count.clamp(1, 16) as usize;
    let (w0, pair_count, weights) = precompute_gaussian_weights(sigma, radius);
    // The blur draws at half resolution, but each tap still steps one
    // full-resolution pixel. `gaussian_sigma` and the tap count are authored
    // in screen pixels, so this keeps the blur the same size on screen as a
    // full-resolution blur. The vertical pass reads the half-resolution
    // target between its pixels, which the linear sampler filters.

    let cache = caches.entry(entity).or_default();
    cache.blur_uniforms.clear();
    cache.comp_uniforms.clear();

    let off_h = cache.blur_uniforms.push(&ForceGhostBlurUniform {
        step_and_center: Vec4::new(inv_full_w, 0.0, pair_count as f32, w0),
        weights,
    });
    let off_v = cache.blur_uniforms.push(&ForceGhostBlurUniform {
        step_and_center: Vec4::new(0.0, inv_full_h, pair_count as f32, w0),
        weights,
    });
    let off_c = cache.comp_uniforms.push(&ForceGhostCompositeUniform {
        hue: comp.hue,
        controls: Vec4::new(
            comp.blend_control,
            comp.transparency,
            inv_full_w,
            inv_full_h,
        ),
    });

    let device = ctx.render_device().clone();
    cache.blur_uniforms.write_buffer(&device, &render_queue);
    cache.comp_uniforms.write_buffer(&device, &render_queue);

    let (Some(blur_binding), Some(comp_binding)) =
        (cache.blur_uniforms.binding(), cache.comp_uniforms.binding())
    else {
        return;
    };
    let blur_buf_id = cache.blur_uniforms.buffer().map(|b| b.id());
    let comp_buf_id = cache.comp_uniforms.buffer().map(|b| b.id());

    if cache.last_blur_buf != blur_buf_id || cache.last_size != (full_w, full_h) {
        cache.blur_bgs.clear();
        cache.last_blur_buf = blur_buf_id;
        cache.last_size = (full_w, full_h);
    }

    // Pass 1: horizontal 1D separable Gaussian blur at half resolution.
    {
        let key_h = (overlay_gpu.texture_view.id(), blur_buf_id);
        let bg_h = cache.blur_bgs.entry(key_h).or_insert_with(|| {
            device.create_bind_group(
                "openhero_force_ghost_blur_h_bg",
                &pipeline_cache.get_bind_group_layout(&fg_pipeline.blur_layout),
                &BindGroupEntries::with_indices((
                    (0, &overlay_gpu.texture_view),
                    (1, &fg_pipeline.sampler),
                    (2, blur_binding.clone()),
                )),
            )
        });
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("openhero_force_ghost_blur_h_pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &blur_temp.default_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        // Bevy 0.19.1 does not re-export `wgpu::LoadOpDontCare`;
                        // `LoadOp::Clear` still avoids reading prior tile memory.
                        load: LoadOp::Clear(Default::default()),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(p_blur_h);
        pass.set_bind_group(0, bg_h, &[off_h]);
        pass.draw(0..3, 0..1);
    }

    // Pass 2: vertical 1D separable Gaussian blur at half resolution.
    {
        let key_v = (blur_temp.default_view.id(), blur_buf_id);
        let bg_v = cache.blur_bgs.entry(key_v).or_insert_with(|| {
            device.create_bind_group(
                "openhero_force_ghost_blur_v_bg",
                &pipeline_cache.get_bind_group_layout(&fg_pipeline.blur_layout),
                &BindGroupEntries::with_indices((
                    (0, &blur_temp.default_view),
                    (1, &fg_pipeline.sampler),
                    (2, blur_binding),
                )),
            )
        });
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("openhero_force_ghost_blur_v_pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &blur_final.default_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        // Bevy 0.19.1 does not re-export `wgpu::LoadOpDontCare`;
                        // `LoadOp::Clear` still avoids reading prior tile memory.
                        load: LoadOp::Clear(Default::default()),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(p_blur_v);
        pass.set_bind_group(0, bg_v, &[off_v]);
        pass.draw(0..3, 0..1);
    }

    // Pass 3: alpha-blended screen-space composite onto ViewTarget.
    {
        let key_c = (
            overlay_gpu.texture_view.id(),
            blur_final.default_view.id(),
            comp_buf_id,
        );
        let slot = if let Some(idx) = cache.comp_bgs.iter().position(|(k, _)| *k == Some(key_c)) {
            idx
        } else {
            let idx = cache.comp_next;
            cache.comp_next = (idx + 1) & 1;
            let bg = device.create_bind_group(
                "openhero_force_ghost_composite_bg",
                &pipeline_cache.get_bind_group_layout(&fg_pipeline.composite_layout),
                &BindGroupEntries::with_indices((
                    (0, &overlay_gpu.texture_view),
                    (1, &fg_pipeline.sampler),
                    (3, &blur_final.default_view),
                    (4, comp_binding),
                )),
            );
            cache.comp_bgs[idx] = (Some(key_c), Some(bg));
            idx
        };
        let bg_c = cache.comp_bgs[slot].1.as_ref().unwrap();
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("openhero_force_ghost_composite_pass"),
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
        pass.set_pipeline(p_comp);
        pass.set_bind_group(0, bg_c, &[off_c]);
        pass.draw(0..3, 0..1);
    }
}
