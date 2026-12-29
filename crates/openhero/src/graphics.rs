//! Applies the Graphics page's renderer settings every frame: bloom, gamma,
//! the colour-blind filter, ambient occlusion, depth of field, anti-aliasing,
//! the upscaler, the texture anisotropy cap, the prop view distance, and
//! turning every shadow off.
//!
//! The shadow map size, cascades and distance are applied by
//! `scene_setup::sync_shadow_settings`, grass by `grass::stream`, and the
//! window settings by `viewer::display`.

use bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening;
#[cfg(target_os = "linux")]
use bevy::anti_alias::dlss::{Dlss, DlssPerfQualityMode};
use bevy::anti_alias::smaa::{Smaa, SmaaPreset};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::camera::MipBias;
use input::options::{Graphics, UPSCALER_DLSS, UPSCALER_FSR};
use viewer::MainCamera;
use viewer::colorcube::{ColorblindMode, ColorblindSettings};
use viewer::fsr::Fsr1Upscale;
use viewer::swtor_bloom::PostProcessSettings;
use viewer::swtor_dof::SwtorDepthOfField;
use viewer::swtor_ssao::SwtorSsao;

use crate::Game;
use crate::dynamic_resolution::DynamicScale;

/// The upscaler the main camera actually uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Upscaler {
    Off,
    /// FSR 1.0, drawing the 3D world at this share of the window's width
    /// and height. At 1.0 it only sharpens.
    Fsr(f32),
    /// DLSS, drawing the 3D world at this share of the window's width and
    /// height. At 1.0 it only anti-aliases (NVIDIA's DLAA).
    Dlss(f32),
}

/// The upscaler the settings ask for. DLSS falls back to FSR 1.0 at the
/// same quality when this computer cannot run it.
pub(crate) fn effective_upscaler(g: Graphics, dlss_available: bool) -> Upscaler {
    match g.upscaler() {
        UPSCALER_DLSS if dlss_available => Upscaler::Dlss(g.render_scale()),
        UPSCALER_DLSS | UPSCALER_FSR => Upscaler::Fsr(g.render_scale()),
        _ => Upscaler::Off,
    }
}

/// The upscaler for the main camera, with the scale dynamic resolution chose
/// in place of the Upscale Quality one. Dynamic resolution counts only while
/// the setting itself is FSR 1.0, so DLSS and its fallback stay as they are.
fn scaled_upscaler(g: Graphics, dlss_available: bool, dynamic: DynamicScale) -> Upscaler {
    match dynamic.0 {
        Some(scale) if g.dynamic_resolution_active() => Upscaler::Fsr(scale),
        _ => effective_upscaler(g, dlss_available),
    }
}

/// True when the main camera draws through DLSS. DLSS needs the depth
/// prepass, so `scene_setup::sync_shadow_settings` keeps it on meanwhile.
pub(crate) fn dlss_active(g: Graphics) -> bool {
    matches!(
        effective_upscaler(g, viewer::fsr::dlss_available()),
        Upscaler::Dlss(_)
    )
}

/// Records at start-up whether this computer can run DLSS. Bevy decides it
/// while the renderer starts, before the first frame.
#[cfg(target_os = "linux")]
pub(crate) fn note_dlss_support(
    supported: Option<Res<bevy::anti_alias::dlss::DlssSuperResolutionSupported>>,
) {
    let available = supported.is_some();
    viewer::fsr::set_dlss_available(available);
    if available {
        info!("upscaler: DLSS is available");
    } else {
        info!("upscaler: DLSS is not available on this computer; the DLSS choice uses FSR 1.0");
    }
}

/// The DLSS mode for a render scale from `input::options::UPSCALE_QUALITY`.
#[cfg(target_os = "linux")]
fn dlss_mode(scale: f32) -> DlssPerfQualityMode {
    if scale >= 0.99 {
        DlssPerfQualityMode::Dlaa
    } else if scale >= 0.65 {
        DlssPerfQualityMode::Quality
    } else if scale >= 0.55 {
        DlssPerfQualityMode::Balanced
    } else if scale >= 0.45 {
        DlssPerfQualityMode::Performance
    } else {
        DlssPerfQualityMode::UltraPerformance
    }
}

/// The texture mip bias for a render scale. FSR 1.0 uses `log2(scale)`, as
/// AMD advises, and DLSS one step sharper, as NVIDIA advises.
fn mip_bias(upscaler: Upscaler) -> Option<f32> {
    match upscaler {
        Upscaler::Fsr(scale) if scale < 1.0 => Some(scale.log2()),
        Upscaler::Dlss(scale) => Some(scale.log2() - 1.0),
        _ => None,
    }
}

/// The components `Dlss` requires and adds by itself: high dynamic range,
/// the motion vector prepass and the jitter. The depth prepass is not one of
/// them here, because `scene_setup::sync_shadow_settings` manages it.
#[cfg(target_os = "linux")]
type DlssNeeds = (
    bevy::camera::Hdr,
    bevy::core_pipeline::prepass::MotionVectorPrepass,
    bevy::render::camera::TemporalJitter,
);

/// Puts the chosen upscaler's components on the main camera: FSR 1.0's
/// [`Fsr1Upscale`], or DLSS, plus Bevy's contrast-adaptive sharpening and
/// the texture mip bias for either. Each component is written only when it
/// differs, so change detection stays quiet. While dynamic resolution is in
/// use, the scale and the mip bias follow [`DynamicScale`].
#[allow(clippy::type_complexity)]
pub(crate) fn sync_upscaler(
    mut commands: Commands,
    game: Res<Game>,
    dynamic: Res<DynamicScale>,
    added_cameras: Query<(), Added<MainCamera>>,
    cameras: Query<
        (
            Entity,
            Option<&Fsr1Upscale>,
            Option<&ContrastAdaptiveSharpening>,
            Option<&MipBias>,
            UpscalerDlssQuery,
        ),
        With<MainCamera>,
    >,
    mut last: Local<Option<(Graphics, bool, DynamicScale)>>,
) {
    if !game.is_changed() && !dynamic.is_changed() && added_cameras.is_empty() {
        return;
    }
    let g = game.menu.gameplay.graphics;
    let dlss_ok = viewer::fsr::dlss_available();
    let wanted = Some((g, dlss_ok, *dynamic));
    if added_cameras.is_empty() && *last == wanted {
        return;
    }
    *last = wanted;
    let upscaler = scaled_upscaler(g, dlss_ok, *dynamic);
    let sharpness = g.upscale_sharpness();
    for (camera, fsr, cas, bias, dlss) in &cameras {
        let mut entity = commands.entity(camera);

        let wanted_fsr = match upscaler {
            Upscaler::Fsr(scale) if scale < 1.0 => Some(Fsr1Upscale { scale }),
            _ => None,
        };
        match (wanted_fsr, fsr) {
            (Some(w), Some(f)) if w == *f => {}
            (Some(w), _) => {
                entity.insert(w);
            }
            (None, Some(_)) => {
                entity.remove::<Fsr1Upscale>();
            }
            (None, None) => {}
        }

        sync_dlss(&mut entity, upscaler, dlss);

        let wants_cas = upscaler != Upscaler::Off && sharpness > 0.0;
        match cas {
            Some(c) if wants_cas && c.enabled && c.sharpening_strength == sharpness => {}
            _ if wants_cas => {
                entity.insert(ContrastAdaptiveSharpening {
                    enabled: true,
                    sharpening_strength: sharpness,
                    denoise: false,
                });
            }
            Some(_) => {
                entity.remove::<ContrastAdaptiveSharpening>();
            }
            None => {}
        }

        match (mip_bias(upscaler), bias) {
            (Some(w), Some(b)) if b.0 == w => {}
            (Some(w), _) => {
                entity.insert(MipBias(w));
            }
            (None, Some(_)) => {
                entity.remove::<MipBias>();
            }
            (None, None) => {}
        }
    }
}

#[cfg(target_os = "linux")]
type UpscalerDlssQuery = Option<&'static Dlss>;
#[cfg(not(target_os = "linux"))]
type UpscalerDlssQuery = ();

/// Marks a camera that lost `Dlss` a frame ago and still has
/// [`DlssNeeds`].
#[cfg(target_os = "linux")]
#[derive(Component)]
pub(crate) struct DlssEnding;

/// Takes [`DlssNeeds`] off a camera one frame after `Dlss`. It runs before
/// [`sync_upscaler`].
///
/// Bevy removes its own DLSS state, and the smaller size DLSS drew at, only
/// from cameras with high dynamic range. If everything came off together,
/// the 3D world would stay small in the top left corner of the window.
#[cfg(target_os = "linux")]
pub(crate) fn finish_dlss_shutdown(
    mut commands: Commands,
    cameras: Query<(Entity, Has<Dlss>), With<DlssEnding>>,
) {
    for (camera, dlss) in &cameras {
        let mut camera = commands.entity(camera);
        camera.remove::<DlssEnding>();
        // The player may have turned DLSS on again since.
        if !dlss {
            camera.remove::<DlssNeeds>();
        }
    }
}

#[cfg(target_os = "linux")]
fn sync_dlss(entity: &mut EntityCommands, upscaler: Upscaler, dlss: Option<&Dlss>) {
    match (upscaler, dlss) {
        (Upscaler::Dlss(scale), current) => {
            let mode = dlss_mode(scale);
            if current.is_none_or(|d| d.perf_quality_mode != mode) {
                entity.insert(Dlss {
                    perf_quality_mode: mode,
                    ..default()
                });
            }
        }
        (_, Some(_)) => {
            entity.remove::<Dlss>().insert(DlssEnding);
        }
        (_, None) => {}
    }
}

#[cfg(not(target_os = "linux"))]
fn sync_dlss(_: &mut EntityCommands, _: Upscaler, _: ()) {}

/// The main camera components the Graphics settings own: anti-aliasing,
/// the upscalers and their sharpening and mip bias, ambient occlusion, and
/// the prepasses. An
/// area switch keeps them on the camera (`area_switch::unload_area`), so the
/// renderer never loses one of them in the middle of a frame.
pub(crate) fn settings_camera_components(world: &World) -> Vec<bevy::ecs::component::ComponentId> {
    let components = world.components();
    #[allow(unused_mut)]
    let mut ids = vec![
        components.component_id::<Smaa>(),
        components.component_id::<ContrastAdaptiveSharpening>(),
        components.component_id::<MipBias>(),
        components.component_id::<Fsr1Upscale>(),
        components.component_id::<SwtorSsao>(),
        components.component_id::<bevy::core_pipeline::prepass::DepthPrepass>(),
        components.component_id::<bevy::core_pipeline::prepass::MotionVectorPrepass>(),
        components.component_id::<bevy::camera::Hdr>(),
        components.component_id::<bevy::render::camera::TemporalJitter>(),
    ];
    #[cfg(target_os = "linux")]
    ids.extend([
        components.component_id::<Dlss>(),
        components.component_id::<DlssEnding>(),
    ]);
    ids.into_iter().flatten().collect()
}

/// Every material whose shader has a reduced `MINSPEC` variant.
#[derive(SystemParam)]
pub(crate) struct TieredMaterials<'w> {
    uber: Option<ResMut<'w, Assets<viewer::uber::UberMaterial>>>,
    atlas: Option<ResMut<'w, Assets<viewer::atlas_char::AtlasCharMaterial>>>,
    skin: Option<ResMut<'w, Assets<viewer::skin::SkinMaterial>>>,
    hair: Option<ResMut<'w, Assets<viewer::hair::HairMaterial>>>,
    eye: Option<ResMut<'w, Assets<viewer::eye::EyeMaterial>>>,
    creature: Option<ResMut<'w, Assets<viewer::creature::CreatureMaterial>>>,
    garment: Option<ResMut<'w, Assets<viewer::garment::GarmentMaterial>>>,
    garment_scrolling:
        Option<ResMut<'w, Assets<viewer::garment_scrolling::GarmentScrollingMaterial>>>,
}

impl TieredMaterials<'_> {
    /// Has Bevy prepare every live material again, so that each one picks up
    /// the shader tier now in force.
    fn refresh(&mut self) {
        refresh_all(self.uber.as_deref_mut());
        refresh_all(self.atlas.as_deref_mut());
        refresh_all(self.skin.as_deref_mut());
        refresh_all(self.hair.as_deref_mut());
        refresh_all(self.eye.as_deref_mut());
        refresh_all(self.creature.as_deref_mut());
        refresh_all(self.garment.as_deref_mut());
        refresh_all(self.garment_scrolling.as_deref_mut());
    }
}

/// Marks every asset as modified. Bevy sends `AssetEvent::Modified` only when
/// the guard `get_mut` returns is written through, so fetching it is not
/// enough.
fn refresh_all<A: Asset>(assets: Option<&mut Assets<A>>) {
    let Some(assets) = assets else {
        return;
    };
    let ids: Vec<_> = assets.ids().collect();
    for id in ids {
        if let Some(asset) = assets.get_mut(id) {
            let _ = asset.into_inner();
        }
    }
}

/// Copies the settings into the resources, components and globals the
/// renderer reads. Each value is written only when it differs, so Bevy's
/// change detection stays quiet while nothing changes.
pub(crate) fn sync_graphics(
    mut commands: Commands,
    game: Res<Game>,
    mut post: ResMut<PostProcessSettings>,
    mut colorblind: ResMut<ColorblindSettings>,
    added_cameras: Query<(), Added<MainCamera>>,
    cameras: Query<(Entity, Option<&Smaa>, Has<SwtorSsao>), With<MainCamera>>,
    mut tiered: TieredMaterials,
    mut last: Local<Option<(Graphics, bool)>>,
) {
    if !game.is_changed() && added_cameras.is_empty() {
        return;
    }
    let g = game.menu.gameplay.graphics;
    let dlss_ok = viewer::fsr::dlss_available();
    if added_cameras.is_empty() && *last == Some((g, dlss_ok)) {
        return;
    }
    *last = Some((g, dlss_ok));

    viewer::set_draw_distance_setting(g.view_distance_metres());
    viewer::set_anisotropy_cap(g.max_anisotropy());
    viewer_bodies::set_npc_cloth_simulation(g.npc_cloth_simulation);
    viewer_bodies::set_conversation_cloth_simulation(g.conversation_cloth_simulation);

    let want_minspec = g.minspec_shaders || g.preset == 0;
    if viewer::uber::is_minspec_shader_tier() != want_minspec {
        viewer::uber::set_minspec_shader_tier(want_minspec);
        tiered.refresh();
    }

    let wanted_post = PostProcessSettings {
        bloom: g.bloom,
        gamma: g.gamma(),
    };
    if *post != wanted_post {
        *post = wanted_post;
    }

    let mode = match g.colorblind {
        1 => ColorblindMode::Protanopia,
        2 => ColorblindMode::Deuteranopia,
        3 => ColorblindMode::Tritanopia,
        _ => ColorblindMode::Off,
    };
    if colorblind.mode != mode {
        colorblind.mode = mode;
    }

    // DLSS anti-aliases by itself, so SMAA comes off while it runs.
    let dlss = dlss_active(g);
    let preset = match g.anti_aliasing {
        _ if dlss => None,
        0 => None,
        1 => Some(SmaaPreset::Low),
        2 => Some(SmaaPreset::Medium),
        3 => Some(SmaaPreset::High),
        _ => Some(SmaaPreset::Ultra),
    };
    // `scene_setup::sync_shadow_settings` keeps the depth prepass on for it.
    let occlusion = g.ambient_occlusion_active();
    for (camera, smaa, has_occlusion) in &cameras {
        if occlusion && !has_occlusion {
            commands.entity(camera).insert(SwtorSsao);
        } else if !occlusion && has_occlusion {
            commands.entity(camera).remove::<SwtorSsao>();
        }
        match (preset, smaa) {
            (None, Some(_)) => {
                commands.entity(camera).remove::<Smaa>();
            }
            (Some(p), None) => {
                commands.entity(camera).insert(Smaa { preset: p });
            }
            (Some(p), Some(s)) if s.preset != p => {
                commands.entity(camera).insert(Smaa { preset: p });
            }
            _ => {}
        }
    }
}

/// Gives the main camera the depth of field of the screen that films now:
/// the character creator, character select or a conversation. The player's own
/// camera has none. `scene_setup::sync_shadow_settings` keeps the depth
/// prepass on for it.
pub(crate) fn sync_depth_of_field(
    mut commands: Commands,
    game: Res<Game>,
    mut cameras: Query<(Entity, Option<&mut SwtorDepthOfField>), With<MainCamera>>,
) {
    let wanted = game
        .menu
        .gameplay
        .graphics
        .conversation_depth_of_field
        .then(|| filmed_focus(&game))
        .flatten()
        .map(SwtorDepthOfField);
    for (camera, current) in &mut cameras {
        match (wanted, current) {
            (Some(wanted), Some(mut current)) => {
                current.set_if_neq(wanted);
            }
            (Some(wanted), None) => {
                commands.entity(camera).insert(wanted);
            }
            (None, Some(_)) => {
                commands.entity(camera).remove::<SwtorDepthOfField>();
            }
            (None, None) => {}
        }
    }
}

/// What the screen that films now has in focus.
fn filmed_focus(game: &Game) -> Option<swtor_prep::camera::Focus> {
    #[cfg(feature = "flash_hud")]
    {
        if crate::ccs::active() {
            return crate::ccs::focus();
        }
        if let Some(focus) = crate::charselect::focus() {
            return Some(focus);
        }
    }
    conversation_focus(game.talk.as_ref()?.director.as_ref()?)
}

/// What a conversation has in focus. Until it has a shot, the player's own
/// camera films.
fn conversation_focus(
    director: &swtor_world::cutscene::Director,
) -> Option<swtor_prep::camera::Focus> {
    director.shot?;
    director.focus.map(|focus| focus.now())
}

/// Marks a light whose shadow map [`force_shadows_off`] turned off, so it
/// can be turned back on when shadows return.
#[derive(Component)]
pub(crate) struct ShadowsForcedOff;

/// With Shadow Quality set to Off, turns off the shadow map of every sun,
/// spot light and point light. It runs after the lighting systems each
/// frame, so it wins over them.
///
/// When shadows come back on, every light it turned off gets its shadow map
/// back. The lighting systems then turn off again the ones they do not want
/// on their next pass, and lights no system manages (such as the character
/// select sun) keep theirs.
pub(crate) fn force_shadows_off(
    mut commands: Commands,
    game: Res<Game>,
    forced_off: Query<(), With<ShadowsForcedOff>>,
    mut directional: Query<(Entity, &mut DirectionalLight, Has<ShadowsForcedOff>)>,
    mut spots: Query<(Entity, &mut SpotLight, Has<ShadowsForcedOff>)>,
    mut points: Query<(Entity, &mut PointLight, Has<ShadowsForcedOff>)>,
) {
    let off = !game.menu.gameplay.graphics.shadows;
    if !off && forced_off.is_empty() {
        return;
    }
    let handle = |commands: &mut Commands, e: Entity, enabled: &mut bool, marked: bool| {
        if off && *enabled {
            *enabled = false;
            if !marked {
                commands.entity(e).try_insert(ShadowsForcedOff);
            }
        } else if !off && marked {
            *enabled = true;
            commands.entity(e).try_remove::<ShadowsForcedOff>();
        }
    };
    for (e, mut light, marked) in &mut directional {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
    for (e, mut light, marked) in &mut spots {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
    for (e, mut light, marked) in &mut points {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_prep::camera::{Focus, FocusPull};
    use swtor_world::cutscene::{ActorPose, CameraShot, Director};

    #[test]
    fn a_conversation_has_depth_of_field_once_it_films() {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let mut director = Director::new(Default::default(), vec![], pose, pose, None);
        let focus = Focus::new(0.1, 1.0, 0.2, 0.5);
        director.focus = Some(FocusPull::at(focus));
        assert_eq!(conversation_focus(&director), None);
        director.shot = Some(CameraShot {
            eye: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
            fov_degrees: 25.0,
        });
        assert_eq!(conversation_focus(&director), Some(focus));
        director.focus = None;
        assert_eq!(conversation_focus(&director), None);
    }

    #[test]
    fn a_line_without_a_camera_of_its_own_still_has_depth_of_field() {
        use fmt_swtor::cnv::{Conversation, Node};
        let at = |z: f32, facing: f32| ActorPose {
            position: [0.0, 0.0, z],
            facing: [0.0, 0.0, facing],
        };
        let mut director = Director::new(
            Default::default(),
            vec![],
            at(0.0, 1.0),
            at(2.0, -1.0),
            None,
        );
        let node = Node {
            id: 1,
            speaker: Some(9),
            line: Some(("str.cnv.test".into(), 1)),
            ..Default::default()
        };
        director.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        let focus = conversation_focus(&director).expect("the first shot has a focus");
        assert!(focus.blur > Focus::BLUR_MIN);
    }

    #[test]
    fn turning_the_option_off_takes_depth_of_field_off_the_camera() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let mut game = crate::config::new_game(false);
        assert!(game.menu.gameplay.graphics.conversation_depth_of_field);
        game.menu.gameplay.graphics.conversation_depth_of_field = false;
        app.insert_resource(game);
        app.add_systems(Update, sync_depth_of_field);
        let focus = Focus::new(0.1, 1.0, 0.2, 0.5);
        let camera = app
            .world_mut()
            .spawn((MainCamera, SwtorDepthOfField(focus)))
            .id();
        app.update();
        assert!(app.world().get::<SwtorDepthOfField>(camera).is_none());
    }

    #[test]
    fn dynamic_resolution_replaces_the_scale_only_for_fsr() {
        let dynamic = DynamicScale(Some(0.75));
        let mut g = Graphics {
            dynamic_resolution: true,
            upscaler: UPSCALER_FSR,
            ..Graphics::default()
        };
        for dlss in [false, true] {
            assert_eq!(scaled_upscaler(g, dlss, dynamic), Upscaler::Fsr(0.75));
            assert_eq!(
                scaled_upscaler(g, dlss, DynamicScale(None)),
                Upscaler::Fsr(g.render_scale())
            );
        }
        g.upscaler = UPSCALER_DLSS;
        for dlss in [false, true] {
            assert_eq!(
                scaled_upscaler(g, dlss, dynamic),
                effective_upscaler(g, dlss)
            );
        }
        g.upscaler = 0;
        assert_eq!(scaled_upscaler(g, true, dynamic), Upscaler::Off);
        g.upscaler = UPSCALER_FSR;
        g.dynamic_resolution = false;
        assert_eq!(
            scaled_upscaler(g, true, dynamic),
            Upscaler::Fsr(g.render_scale())
        );
    }

    #[test]
    fn the_camera_follows_the_dynamic_scale() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let mut game = crate::config::new_game(false);
        game.menu.gameplay.graphics.dynamic_resolution = true;
        game.menu.gameplay.graphics.upscaler = UPSCALER_FSR;
        game.menu.gameplay.graphics.upscale_sharpness = 0.4;
        app.insert_resource(game)
            .insert_resource(DynamicScale(Some(1.0)))
            .add_systems(Update, sync_upscaler);
        let camera = app.world_mut().spawn(MainCamera).id();
        // Only the scale changes between the frames, never the settings.
        for scale in [1.0, 0.5, 0.75, 1.0] {
            app.world_mut().resource_mut::<DynamicScale>().0 = Some(scale);
            app.update();
            let camera = app.world().entity(camera);
            let smaller = (scale < 1.0).then_some(scale);
            assert_eq!(camera.get::<Fsr1Upscale>().map(|f| f.scale), smaller);
            assert_eq!(camera.get::<MipBias>().map(|b| b.0), smaller.map(f32::log2));
            let sharpening = camera.get::<ContrastAdaptiveSharpening>();
            assert_eq!(sharpening.map(|c| c.sharpening_strength), Some(0.4));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dlss_ends_one_frame_before_the_components_it_needs() {
        use bevy::camera::Hdr;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, finish_dlss_shutdown);
        let camera = app.world_mut().spawn((Hdr, DlssEnding)).id();
        app.update();
        assert!(!app.world().entity(camera).contains::<Hdr>());
        assert!(!app.world().entity(camera).contains::<DlssEnding>());

        // DLSS that was turned on again keeps what it needs.
        app.world_mut()
            .entity_mut(camera)
            .insert((Dlss::default(), DlssEnding));
        app.update();
        assert!(app.world().entity(camera).contains::<Hdr>());
        assert!(!app.world().entity(camera).contains::<DlssEnding>());

        app.world_mut().commands().queue(move |world: &mut World| {
            let current = world.get::<Dlss>(camera).cloned();
            let mut commands = world.commands();
            sync_dlss(
                &mut commands.entity(camera),
                Upscaler::Off,
                current.as_ref(),
            );
        });
        app.world_mut().flush();
        let entity = app.world().entity(camera);
        assert!(!entity.contains::<Dlss>());
        assert!(entity.contains::<Hdr>() && entity.contains::<DlssEnding>());
    }

    #[test]
    fn refreshing_materials_sends_a_modified_event_for_each() {
        let mut app = App::new();
        app.add_plugins((
            bevy::app::TaskPoolPlugin::default(),
            bevy::asset::AssetPlugin::default(),
        ));
        app.init_asset::<Image>();
        let handles: Vec<Handle<Image>> = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            (0..2).map(|_| images.add(Image::default())).collect()
        };
        app.update();
        app.world_mut()
            .resource_mut::<Messages<AssetEvent<Image>>>()
            .clear();

        refresh_all(Some(&mut *app.world_mut().resource_mut::<Assets<Image>>()));
        app.update();

        let events = app.world().resource::<Messages<AssetEvent<Image>>>();
        let mut cursor = events.get_cursor();
        let modified: Vec<_> = cursor
            .read(events)
            .filter_map(|event| match event {
                AssetEvent::Modified { id } => Some(*id),
                _ => None,
            })
            .collect();
        for handle in &handles {
            assert!(modified.contains(&handle.id()));
        }
    }
}
