//! Holograms for holocall actors and props.
//!
//! Adding [`HologramActor`] to an actor root swaps all descendant meshes to
//! [`HologramMaterial`] (unlit, `AlphaMode::Blend`), which draws them in the
//! main pass as SWTOR's projected speakers look: the three-stop projector hue
//! ramp, moving screen-space scanlines, a glowing silhouette edge and a light
//! flicker (`hologram.wgsl`). An offscreen capture with a screen-space
//! composite (`hologram_post.wgsl`) is kept below but not scheduled: its
//! composite never reached the frame.

use crate::atlas_char::AtlasCharMaterial;
use crate::bindless::Bindless;
use crate::creature::CreatureMaterial;
use crate::eye::EyeMaterial;
use crate::garment::GarmentMaterial;
use crate::garment_scrolling::GarmentScrollingMaterial;
use crate::hair::HairMaterial;
use crate::skin::SkinMaterial;
use crate::uber_hueable::UberHueableMaterial;
use bevy::asset::embedded_asset;
use bevy::camera::visibility::RenderLayers;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

/// Dedicated render layer used by the offscreen hologram capture camera.
pub const HOLOGRAM_RENDER_LAYER: usize = 12;

/// A `StandardMaterial` extended with the hologram offscreen capture shader.
pub type HologramMaterial = ExtendedMaterial<StandardMaterial, Bindless<HologramMaterialExt>>;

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
#[data(100, HologramMaterialUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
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
    /// Leaves the frame's alpha, which is the bloom amount of what lies behind;
    /// see [`crate::upgrades::game_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::upgrades::game_alpha_channel_blend(descriptor);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/hologram.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Marker placed on an actor root entity while hologram mode is active.
#[derive(Component, Default, Clone, Copy)]
pub struct HologramActor;

/// Marker placed on a [`HologramActor`] once all of its descendant meshes have
/// been swapped to [`HologramMaterial`] and no character-shader upgrades are
/// still pending. Skips per-frame descendant traversal unless a new `Mesh3d`
/// is added.
#[derive(Component)]
struct HologramApplied;

/// Original material handle, render layer, and shadow-caster state saved on a
/// descendant mesh while its actor is in hologram mode.
#[derive(Component)]
struct SavedFromHologram {
    material: SavedHoloMat,
    layers: Option<RenderLayers>,
    had_not_shadow_caster: bool,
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
        let big_unload = gone.len() >= 32 || self.0.len() > 256;
        self.0.retain(|id, _| {
            id.try_typed::<StandardMaterial>()
                .map_or(!big_unload, |id| !gone.contains(&id))
        });
    }
}

/// Registers the hologram material, actor swap systems, and cache pruning.
pub struct HologramPlugin;

impl Plugin for HologramPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hologram.wgsl");
        app.init_resource::<HologramSettings>()
            .init_resource::<HologramCache>()
            .add_plugins(MaterialPlugin::<HologramMaterial>::default())
            .add_systems(
                PostUpdate,
                (
                    apply_hologram_mode,
                    restore_hologram_mode,
                    sync_hologram_settings,
                ),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<HologramCache>);
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_hologram_mode(
    mut commands: Commands,
    // Every frame, not only when the marker arrives: a character's skin,
    // hair and eye materials are put on its meshes after it is dressed, and
    // each one that lands on a hologram is swapped as it comes. Settled
    // actors carry `HologramApplied` and are skipped unless a new `Mesh3d`
    // appears.
    (added, added_meshes): (
        Query<(Entity, Has<HologramApplied>), With<HologramActor>>,
        Query<(), Added<Mesh3d>>,
    ),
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
        Has<bevy::light::NotShadowCaster>,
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
    let any_new_mesh = !added_meshes.is_empty();
    for (root, applied) in &added {
        if applied && !any_new_mesh {
            continue;
        }
        // How many frames this hologram has waited for its upgrades; after
        // about a second a plain material is taken as it is.
        let frames = waited.entry(root).or_insert(0);
        *frames += 1;
        let patient = *frames < 60;
        let mut any_pending = false;
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            if patient && pending.contains(entity) {
                any_pending = true;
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
                had_not_shadow_caster,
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
                        extension: Bindless(HologramMaterialExt {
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
                        }),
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
                    had_not_shadow_caster,
                },
                MeshMaterial3d(holo_handle),
            ));
            if !had_not_shadow_caster {
                ec.insert(bevy::light::NotShadowCaster);
            }
        }
        if !any_pending && !applied {
            commands.entity(root).insert(HologramApplied);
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
        commands.entity(root).try_remove::<HologramApplied>();
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            let Ok(saved) = saved_q.get(entity) else {
                continue;
            };
            let mut ec = commands.entity(entity);
            ec.remove::<(MeshMaterial3d<HologramMaterial>, SavedFromHologram)>();
            if !saved.had_not_shadow_caster {
                ec.remove::<bevy::light::NotShadowCaster>();
            }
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
