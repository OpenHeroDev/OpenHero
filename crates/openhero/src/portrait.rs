//! The player's and the target's faces, drawn into the HUD's portrait discs.
//!
//! The game renders each character's face into its own portrait frame. This
//! does the same with one small camera a portrait: the camera sits in front of
//! the character's head joint, looking at it, and draws into a 192-texel image
//! that the HUD shows clipped to the round disc of its frame.
//!
//! The player's portrait camera sees only [`PORTRAIT_LAYER`], which the
//! player's pieces are given beside layer 0, so the main camera keeps
//! drawing them; the target's sees only [`TARGET_LAYER`], every other
//! character's (a vendor or taxi droid as much as a foe). Its far
//! plane is short, so a character standing behind the one a portrait is for
//! cannot show through, and its near plane is just short of the face, so one
//! standing between the camera and the face is clipped. Its lights are on
//! both layers, and stand where they do from whichever of these cameras
//! is drawing, so a face is lit from in front however its owner is turned.
//!
//! Nothing here reads the game's files: the face is the geometry the viewer
//! already draws, seen from in front of the head.

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::shader::ShaderRef;
use viewer::look_swap::{self, HeldLook, LookSwap, Retire};
use viewer::{AreaMaterials, Stage};
use viewer_bodies::own_body::{self, HeadParts, OwnBody};
use viewer_bodies::{
    Body, DrawnForShow, SkinnedBody, TestBodyBuilder, TestPlayers, animate_skinned_bodies,
    dress_player, head_joint,
};
use viewer_hud as hud;

use crate::Game;

/// The layer the player's portrait and the character sheet's 3D view draw:
/// the player's pieces, which are also on layer 0, so the main camera keeps
/// drawing them.
pub const PORTRAIT_LAYER: usize = 1;

/// The layers that a piece of the player is drawn on: the world's (0, and 2 for
/// its lights and decals) and the portrait's. In first person a piece that the
/// world's camera does not show leaves the world's layers and only throws its
/// shadow there. The portrait keeps it.
fn player_layers(shown: OwnBody, on_head: bool) -> RenderLayers {
    let seen = match shown {
        OwnBody::Whole => true,
        OwnBody::NoHead => !on_head,
        OwnBody::OnlyShadow => false,
    };
    if seen {
        RenderLayers::from_layers(&[0, PORTRAIT_LAYER, 2])
    } else {
        RenderLayers::from_layers(&[PORTRAIT_LAYER, viewer_lighting::SHADOW_ONLY_RENDER_LAYER])
    }
}

/// The layer the target's portrait draws: every other character's pieces.
/// Kept apart from [`PORTRAIT_LAYER`] so the player standing next to the
/// target never shows in its disc, and no one else shows in the player's
/// disc or behind them on the sheet.
pub const TARGET_LAYER: usize = 4;

/// The layer the standalone Character Sheet and Wardrobe preview rig draws
/// on, isolated from the world and from the live player body so movement and
/// combat animations never affect the preview.
pub const PREVIEW_LAYER: usize = 5;

/// The layer the summoned companion's portrait camera draws, isolated from
/// nearby NPCs and foes so only the companion appears in the companion disc.
pub const COMPANION_LAYER: usize = 6;

/// Texels a side. The disc is 72 pixels, and a large window scales the UI up.
const SIZE: u32 = 192;

/// Full-body Virtual Room render target size matching SWTOR's `SWTORVirtualRoom`
/// aspect ratio (`rtt_csheet_pc` / `rtt_legacydressingroom`).
pub const VIRTUAL_ROOM_WIDTH: u32 = 338;
pub const VIRTUAL_ROOM_HEIGHT: u32 = 480;
/// The character sheet's preview (`cntVRPlayer`) in the movie's units, as
/// it asks for it with `cmdActivateVirtualRoom`.
pub const SHEET_PREVIEW_UNITS: (f32, f32) = (1029.55, 790.4);
/// The preview's frames drawn and copied back, since start
/// (`OPENHERO_PREVIEW_STATS=1` logs them with the HUD's every 5 s).
pub static PREVIEW_RENDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static PREVIEW_READBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Logs the preview's rates while it shows: frames drawn, copied back,
/// taken in by the HUD, and the HUD's own frames, per second over 5 s.
fn log_preview_rates(active: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    static LAST: std::sync::Mutex<Option<(std::time::Instant, [u64; 4])>> =
        std::sync::Mutex::new(None);
    if !active || std::env::var_os("OPENHERO_PREVIEW_STATS").is_none() {
        return;
    }
    #[cfg(feature = "flash_hud")]
    let (images_in, frames_drawn) = (
        flash_hud::PREVIEW_IMAGES_IN.load(Relaxed),
        flash_hud::HUD_FRAMES_DRAWN.load(Relaxed),
    );
    #[cfg(not(feature = "flash_hud"))]
    let (images_in, frames_drawn) = (0, 0);
    let now = [
        PREVIEW_RENDERS.load(Relaxed),
        PREVIEW_READBACKS.load(Relaxed),
        images_in,
        frames_drawn,
    ];
    let Ok(mut last) = LAST.lock() else { return };
    match *last {
        Some((at, before)) if at.elapsed().as_secs_f64() >= 5.0 => {
            let s = at.elapsed().as_secs_f64();
            let rate = |i: usize| (now[i] - before[i]) as f64 / s;
            info!(
                "preview: {:.1} drawn/s, {:.1} copied back/s, {:.1} taken by the HUD/s, HUD {:.1} frames/s",
                rate(0),
                rate(1),
                rate(2),
                rate(3)
            );
            *last = Some((std::time::Instant::now(), now));
        }
        None => *last = Some((std::time::Instant::now(), now)),
        _ => {}
    }
}

/// The shadow depth bias that marks a preview's key light for the character
/// shaders (`SWTOR_PREVIEW_LIGHT_MARK` is the threshold there).
pub const PREVIEW_LIGHT_MARK: f32 = 7777.0;
/// The preview key light's strength: the character shaders take
/// `lux * 0.00025` as its colour, so a little above white.
pub const PREVIEW_KEY_LUX: f32 = 3_200.0;

/// The previews' own ambient light: the game's default cinematic fill
/// (`cssAmbientColor` 0.19, 0.19, 0.22 in display colour; the shaders take
/// `brightness * 0.0012` of the linear colour).
pub(crate) fn preview_ambient() -> bevy::light::AmbientLight {
    bevy::light::AmbientLight {
        color: Color::srgb(0.864, 0.864, 1.0),
        brightness: 35.0,
        ..default()
    }
}

/// Where the preview key light shines from, as `(right, up, back towards
/// the camera)`: the game's default character light for the cinematic rig,
/// 30 degrees across and 40 up from the camera (`lightDirModifier` -30/40,
/// the angles `viewer_lighting::cinematic_light_direction` reads), on the
/// camera's left as the game's own sheet preview is lit.
fn preview_key_from() -> Vec3 {
    let (h, v) = (30.0f32.to_radians(), 40.0f32.to_radians());
    Vec3::new(-h.sin() * v.cos(), v.sin(), h.cos() * v.cos())
}

/// The longest side the preview is drawn at, in pixels.
pub const VIRTUAL_ROOM_MAX_SIDE: f32 = 2048.0;

/// The preview's picture size: its on-screen size in pixels (`w` × `h` movie
/// units at `screen_scale`), shrunk to [`VIRTUAL_ROOM_MAX_SIDE`] on its long
/// side, at least 64.
pub fn virtual_room_size(w: f32, h: f32, screen_scale: f32) -> (u32, u32) {
    let (w, h) = (w * screen_scale.max(0.1), h * screen_scale.max(0.1));
    let fit = (VIRTUAL_ROOM_MAX_SIDE / w.max(h).max(1.0)).min(1.0);
    (
        (w * fit).round().max(64.0) as u32,
        (h * fit).round().max(64.0) as u32,
    )
}
const VIRTUAL_ROOM_DEFAULT_ZOOM: f32 = 3.5;
/// How far above the body's middle the Virtual Room camera looks, metres:
/// the sheet's header sits over the top of the picture, so the character
/// stands a little low in it, head below the name and feet above the
/// camera buttons.
const VIRTUAL_ROOM_LOOK_UP: f32 = 0.12;

/// Metres from the face to the camera: far enough back to hold the whole
/// head and the top of the shoulders, which is the framing the game uses.
const REACH: f32 = 0.7;

/// How far above the head joint (at the base of the skull) a portrait is
/// aimed, metres: the crown stays inside the disc.
const LIFT: f32 = 0.05;

/// How far round from straight in front a portrait camera stands, radians.
const THREE_QUARTER: f32 = 0.5;

/// How far a portrait camera sees. A character behind this one is further
/// from the camera than this, so it cannot appear in the frame.
const SIGHT: f32 = 1.15;

/// The faces the program has rendered, for the HUD's discs to draw.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Portraits {
    pub player: Option<Handle<Image>>,
    pub target: Option<Handle<Image>>,
    pub companion: Option<Handle<Image>>,
    /// Incremented each time the player portrait camera finishes a 12-frame capture.
    pub player_capture_gen: u64,
    /// Incremented each time the target portrait camera finishes a 12-frame capture.
    pub target_capture_gen: u64,
    /// Incremented each time the companion portrait camera finishes a 12-frame capture.
    pub companion_capture_gen: u64,
}

/// Shows the preview's picture on Bevy UI. A plain image node cannot: glows
/// add light without adding to the picture's alpha, so they would be lost.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct PreviewPicture {
    #[texture(0)]
    #[sampler(1)]
    picture: Handle<Image>,
}

impl PreviewPicture {
    pub(crate) fn new(picture: Handle<Image>) -> Self {
        Self { picture }
    }
}

pub(crate) fn embed_picture_shader(app: &mut App) {
    bevy::asset::embedded_asset!(app, "preview_picture.wgsl");
}

impl UiMaterial for PreviewPicture {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/preview_picture.wgsl".into()
    }
}

/// Live full-body 3D Virtual Room camera state backing `SWTORVirtualRoom`
/// (`img://rtt_csheet_pc` and `img://rtt_legacydressingroom`).
#[derive(Resource, Debug, Clone)]
pub struct VirtualRoomState {
    pub image: Option<Handle<Image>>,
    /// The picture as Bevy UI shows it: a new material whenever the picture
    /// is made again at another size, since a material keeps the texture it
    /// was made with.
    pub picture: Option<Handle<PreviewPicture>>,
    /// The size `picture` was made for.
    picture_size: (u32, u32),
    pub width: u32,
    pub height: u32,
    pub active: bool,
    pub rtt_name: String,
    /// How far the player has turned the character from facing them, in
    /// radians. A positive turn takes the side that faces the player to the
    /// right ([`room_camera_side`]).
    pub yaw: f32,
    /// Camera distance from the player in meters.
    pub zoom: f32,
    /// Vertical look offset in meters.
    pub pan_y: f32,
    /// Incremented whenever a new frame is rendered for GPU readback.
    pub capture_gen: u64,
    /// The preview's weapon toggle (`cmdPreviewerToggleWeapon`): the
    /// character holds their weapon drawn while the preview shows.
    pub weapon_drawn: bool,
    desired_size: (u32, u32),
}

impl Default for VirtualRoomState {
    fn default() -> Self {
        Self {
            image: None,
            picture: None,
            picture_size: (0, 0),
            width: VIRTUAL_ROOM_WIDTH,
            height: VIRTUAL_ROOM_HEIGHT,
            active: false,
            rtt_name: "rtt_csheet_pc".to_string(),
            yaw: 0.0,
            zoom: VIRTUAL_ROOM_DEFAULT_ZOOM,
            pan_y: 0.0,
            capture_gen: 0,
            weapon_drawn: false,
            desired_size: (VIRTUAL_ROOM_WIDTH, VIRTUAL_ROOM_HEIGHT),
        }
    }
}

impl VirtualRoomState {
    /// Shows the preview in `rtt`. `size` is the preview's size in the
    /// movie's units and `screen_scale` the HUD's scale from those units to
    /// window pixels: the picture is drawn at its size on screen, at most
    /// [`VIRTUAL_ROOM_MAX_SIDE`] on its long side.
    pub fn activate(&mut self, rtt: &str, size: Option<(f32, f32)>, screen_scale: f32) {
        self.active = true;
        if !rtt.is_empty() {
            self.rtt_name = rtt.to_ascii_lowercase();
        }
        if let Some((w, h)) = size {
            self.desired_size = virtual_room_size(w, h, screen_scale);
        }
    }

    pub fn deactivate(&mut self) {
        self.active = false;
    }

    pub fn rotate(&mut self, delta_rad: f32) {
        self.yaw = (self.yaw + delta_rad).rem_euclid(std::f32::consts::TAU);
    }

    pub fn drag(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw + dx * 0.015).rem_euclid(std::f32::consts::TAU);
        self.pan_y = (self.pan_y + dy * 0.004).clamp(-0.6, 0.6);
    }

    pub fn scroll_zoom(&mut self, delta: f32) {
        self.zoom = (self.zoom - delta * 0.25).clamp(0.95, 4.2);
    }

    pub fn reset(&mut self) {
        self.yaw = 0.0;
        self.zoom = VIRTUAL_ROOM_DEFAULT_ZOOM;
        self.pan_y = 0.0;
    }

    /// Asks for a new picture: every frame is drawn while it shows, so
    /// there is nothing to do.
    pub fn request_refresh(&mut self) {}
}

#[derive(Component)]
struct VirtualRoomCamera;

/// Marker on the standalone Character Sheet / Wardrobe preview rig. It has
/// no [`Body`] component so movement, combat animation, and redressing never
/// affect it, while `animate_skinned_bodies` poses it in a clean idle stance.
#[derive(Component)]
struct PreviewRig;

/// Tracks the standalone preview rig and which live player body it mirrors.
#[derive(Resource, Default)]
struct PreviewRigState {
    entity: Option<Entity>,
    source_player: Option<Entity>,
    source_record: Option<String>,
    weapon_drawn: bool,
}

/// One of the portraits' lights, by the direction it shines from as the
/// drawing camera sees it: right, up, and back towards the camera.
#[derive(Component)]
struct PortraitLight(Vec3);

/// A portrait that came back empty: drawn before the shaders its pieces need
/// were ready, which a first run with a cold shader cache does. Answered by
/// drawing it again, a few times at most.
static PLAYER_EMPTY: AtomicBool = AtomicBool::new(false);
static TARGET_EMPTY: AtomicBool = AtomicBool::new(false);
static COMPANION_EMPTY: AtomicBool = AtomicBool::new(false);
/// How many times a portrait is drawn again after coming back empty.
const RETRIES: u8 = 4;

/// The HUD found the player's portrait empty: draw it again.
pub fn player_came_back_empty() {
    PLAYER_EMPTY.store(true, Ordering::Relaxed);
}

/// The HUD found the target's portrait empty: draw it again.
pub fn target_came_back_empty() {
    TARGET_EMPTY.store(true, Ordering::Relaxed);
}

/// The HUD found the companion's portrait empty: draw it again.
pub fn companion_came_back_empty() {
    COMPANION_EMPTY.store(true, Ordering::Relaxed);
}

/// Which character a portrait camera draws.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Portrait {
    Player,
    Target,
    Companion,
}

pub struct PortraitPlugin;

/// Snapshot state so each portrait renders a motionless bust once per body
/// (matching SWTOR) rather than a live moving camera.
#[derive(Resource, Default)]
struct SnapshotState {
    player_entity: Option<Entity>,
    player_frames_left: u8,
    player_settle_after: Option<f32>,
    target_entity: Option<Entity>,
    target_frames_left: u8,
    companion_entity: Option<Entity>,
    companion_frames_left: u8,
    player_retries: u8,
    target_retries: u8,
    companion_retries: u8,
    /// Seconds until each portrait is drawn again: a face whose skin came
    /// in after the first snapshot (or a new helmet) shows up then.
    player_refresh: f32,
    target_refresh: f32,
    companion_refresh: f32,
}

/// The direction a face looks in its head joint's space. The head joint's own
/// axes are not the face's, but at rest every model faces +Z, and the joint's
/// inverse bind matrix is what carries the model at rest into its space.
///
/// So it does not matter how the character stands when the picture is taken. A
/// new character comes into the world with the camera turned another way, and
/// in Action mode the chest and the head follow the camera; a head can be
/// turned to a target, and a swing turns the whole figure.
fn face_axis(inverse_bind: &Mat4) -> Vec3 {
    inverse_bind
        .transform_vector3(Vec3::Z)
        .try_normalize()
        .unwrap_or(Vec3::Z)
}

/// Seconds between a portrait's snapshots.
const REFRESH: f32 = 3.0;

impl Plugin for PortraitPlugin {
    fn build(&self, app: &mut App) {
        embed_picture_shader(app);
        app.add_plugins(UiMaterialPlugin::<PreviewPicture>::default())
            .init_resource::<Portraits>()
            .init_resource::<VirtualRoomState>()
            .init_resource::<PreviewRigState>()
            .init_resource::<SnapshotState>()
            .add_systems(Startup, start)
            .add_systems(
                Update,
                sync_preview_rig
                    .in_set(Stage::Animation)
                    .before(animate_skinned_bodies),
            )
            .add_systems(
                Update,
                (mark_pieces, follow_first_person)
                    .chain()
                    .in_set(Stage::Animation)
                    .after(animate_skinned_bodies),
            )
            .add_systems(
                PostUpdate,
                (aim, aim_virtual_room, light_portraits)
                    .chain()
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::camera::visibility::VisibilitySystems::UpdateFrusta),
            );
    }
}

/// The pictures' other view: the HUD thread reads the sRGB target's bytes
/// as they are (`flash_hud::live_image`).
const PREVIEW_VIEW_FORMATS: &[TextureFormat] = &[TextureFormat::Rgba8Unorm];

pub(crate) fn blank_sized(images: &mut Assets<Image>, width: u32, height: u32) -> Handle<Image> {
    let mut image = Image::new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // An image a camera draws into needs to be usable as a target as well,
    // and readable back for the Flash HUD's `img://rtt_*` portraits.
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT
        | TextureUsages::COPY_DST
        | TextureUsages::COPY_SRC
        | TextureUsages::TEXTURE_BINDING;
    // The HUD reads the preview's encoded bytes through a plain view.
    image.texture_descriptor.view_formats = PREVIEW_VIEW_FORMATS;
    images.add(image)
}

fn blank(images: &mut Assets<Image>) -> Handle<Image> {
    blank_sized(images, SIZE, SIZE)
}

fn camera(commands: &mut Commands, image: Handle<Image>, order: isize, kind: Portrait) {
    commands.spawn((
        Camera3d::default(),
        Camera {
            order,
            // Off until a character is found, so an empty disc costs nothing.
            is_active: false,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: image,
            scale_factor: 1.0,
        }),
        Projection::Perspective(PerspectiveProjection {
            fov: 26f32.to_radians(),
            // Just short of the face (it sits REACH away): a body standing
            // between the camera and the face, a foe in melee, is clipped
            // rather than drawn over it.
            near: REACH - 0.2,
            far: SIGHT,
            ..default()
        }),
        Transform::default(),
        RenderLayers::layer(match kind {
            Portrait::Player => PORTRAIT_LAYER,
            Portrait::Target => TARGET_LAYER,
            Portrait::Companion => COMPANION_LAYER,
        }),
        Msaa::Sample4,
        Tonemapping::KhronosPbrNeutral,
        bevy::render::view::ColorGrading::default(),
        preview_ambient(),
        kind,
    ));
}

fn start(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut portraits: ResMut<Portraits>,
    mut vr: ResMut<VirtualRoomState>,
) {
    let player = blank(&mut images);
    let target = blank(&mut images);
    let companion = blank(&mut images);
    let vr_image = blank_sized(&mut images, VIRTUAL_ROOM_WIDTH, VIRTUAL_ROOM_HEIGHT);
    portraits.player = Some(player.clone());
    portraits.target = Some(target.clone());
    portraits.companion = Some(companion.clone());
    vr.image = Some(vr_image.clone());
    camera(&mut commands, companion, -4, Portrait::Companion);
    camera(&mut commands, player, -2, Portrait::Player);
    camera(&mut commands, target, -1, Portrait::Target);
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: -3,
            is_active: false,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: vr_image,
            scale_factor: 1.0,
        }),
        Projection::Perspective(PerspectiveProjection {
            fov: 38f32.to_radians(),
            near: 0.1,
            far: 6.0,
            ..default()
        }),
        Transform::default(),
        RenderLayers::layer(PREVIEW_LAYER),
        Msaa::Sample4,
        Tonemapping::KhronosPbrNeutral,
        bevy::render::view::ColorGrading::default(),
        preview_ambient(),
        VirtualRoomCamera,
    ));
    // The scene's own lights are on layer 0 and do not reach these cameras, so
    // without their own lights the faces would come out black.
    // The key from the camera's side, up and to the right; a weaker one
    // from behind on the left for the edge. The key carries the preview
    // mark: the character shaders light by it alone, with a studio ramp, and
    // leave the area's ramps, light direction, clouds and shadows out
    // (`swtor_char_lighting.wgsl` `swtor_preview_view`).
    for (illuminance, from, mark) in [
        (PREVIEW_KEY_LUX, preview_key_from(), PREVIEW_LIGHT_MARK),
        (3_000.0, Vec3::new(-1.6, 0.6, -1.0), 0.0),
    ] {
        commands.spawn((
            DirectionalLight {
                illuminance,
                shadow_maps_enabled: false,
                shadow_depth_bias: if mark > 0.0 {
                    mark
                } else {
                    DirectionalLight::DEFAULT_SHADOW_DEPTH_BIAS
                },
                ..default()
            },
            Transform::from_translation(from).looking_at(Vec3::ZERO, Vec3::Y),
            RenderLayers::from_layers(&[
                PORTRAIT_LAYER,
                TARGET_LAYER,
                COMPANION_LAYER,
                PREVIEW_LAYER,
            ]),
            PortraitLight(from),
        ));
    }
}

/// Spawns, updates, hides, or rebuilds the standalone preview rig that
/// `VirtualRoomCamera` frames for the Character Sheet and Wardrobe.
///
/// The rig is built through [`dress_player`] so it inherits the player's
/// active appearance, gear, outfit, dyes, helmet toggle, and weapons, then
/// stripped of [`Body`] so gameplay movement and combat animations never
/// drive it. It stays hidden while the preview is closed and rebuilds
/// whenever the live player body is replaced (gear/outfit/character change).
#[allow(clippy::too_many_arguments)]
fn sync_preview_rig(
    mut commands: Commands,
    vr: Res<VirtualRoomState>,
    mut rig_state: ResMut<PreviewRigState>,
    players: Option<Res<TestPlayers>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<AreaMaterials>>,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    live_bodies: Query<(Entity, &Body, &Transform), Without<PreviewRig>>,
    mut rig_query: Query<(&mut Visibility, &mut Transform, &mut SkinnedBody), With<PreviewRig>>,
    held: Query<(), With<HeldLook>>,
    room_camera: Query<Entity, With<VirtualRoomCamera>>,
) {
    if crate::ccs::active() || crate::charselect::active() {
        if let Some(rig) = rig_state.entity.take() {
            look_swap::discard(&mut commands, rig);
        }
        rig_state.source_player = None;
        rig_state.source_record = None;
        rig_state.weapon_drawn = false;
        return;
    }

    if !vr.active {
        // While a new look waits, the body in view is still the old one.
        for (mut vis, _, _) in &mut rig_query {
            vis.set_if_neq(Visibility::Hidden);
        }
        if let Some(rig) = rig_state.entity {
            if rig_state.weapon_drawn {
                commands.entity(rig).remove::<DrawnForShow>();
                rig_state.weapon_drawn = false;
            }
        }
        return;
    }

    let Some((live_entity, _, live_transform)) = live_bodies
        .iter()
        .find(|(_, body, _)| body.0 == viewer::PLAYER)
    else {
        return;
    };
    let (Some(players), Some(builder), Some(area)) =
        (players.as_deref(), builder.as_deref_mut(), area.as_deref())
    else {
        return;
    };
    let Some(index) = players.active else {
        return;
    };
    let Some(slot) = players.slots.get(index) else {
        return;
    };
    let record = slot.record.clone();

    // A rig that waits until it can be drawn is not marked as the rig yet.
    let rig_alive = rig_state
        .entity
        .is_some_and(|e| rig_query.contains(e) || held.contains(e));
    let source_changed = rig_state.source_player != Some(live_entity)
        || rig_state.source_record.as_deref() != Some(record.as_str());

    if source_changed || (rig_state.entity.is_some() && !rig_alive) {
        let old = rig_state.entity.take();
        let anchor = live_transform.translation + Vec3::new(0.0, -8.0, 0.0);
        let TestBodyBuilder {
            catalog,
            sets,
            clip_names,
            library,
        } = builder;
        let spawned = dress_player(
            &mut commands,
            &mut game,
            &area.install,
            catalog,
            sets,
            clip_names,
            library,
            &mut meshes,
            &mut materials,
            &mut images,
            &record,
        );
        rig_state.source_player = Some(live_entity);
        rig_state.source_record = Some(record);
        rig_state.weapon_drawn = false;
        if let Some(entity) = spawned {
            let mut ec = commands.entity(entity);
            ec.remove::<Body>().insert((
                PreviewRig,
                Transform::from_translation(anchor),
                Visibility::Visible,
            ));
            if vr.weapon_drawn {
                ec.insert(DrawnForShow);
                rig_state.weapon_drawn = true;
            }
            rig_state.entity = Some(entity);
            if let Some(old) = old {
                LookSwap::new(entity, old, Retire::Despawn)
                    .seen_by(room_camera.iter().next())
                    .start::<PreviewRig>(&mut commands);
            }
        } else if let Some(old) = old {
            look_swap::discard(&mut commands, old);
        }
        return;
    }

    let Some(rig) = rig_state.entity else {
        return;
    };
    let Ok((mut vis, mut rig_transform, mut body)) = rig_query.get_mut(rig) else {
        return;
    };
    *vis = Visibility::Visible;
    if body.look_at_target != Some(None) {
        body.look_at_target = Some(None);
    }
    // Keep the rig within 20 m of the player so `animate_skinned_bodies`
    // never distance-culls or throttles it, while keeping it stationary
    // during normal movement so cloth does not blow in the wind.
    let desired_anchor = live_transform.translation + Vec3::new(0.0, -8.0, 0.0);
    if rig_transform.translation.distance_squared(desired_anchor) > 20.0 * 20.0 {
        rig_transform.translation = desired_anchor;
        body.snap_cloth_only = true;
    } else if body.snap_cloth_only {
        body.snap_cloth_only = false;
    }
    if rig_state.weapon_drawn != vr.weapon_drawn {
        if vr.weapon_drawn {
            commands.entity(rig).insert(DrawnForShow);
        } else {
            commands.entity(rig).remove::<DrawnForShow>();
        }
        rig_state.weapon_drawn = vr.weapon_drawn;
    }
}

/// Puts every mesh under a character (head, hair, eyes, horns, armor,
/// weapons) on the portrait layer as well as layer 0, and re-arms the
/// portrait snapshot whenever new meshes finish attaching to the player,
/// companion, or target body. Characters without a unit (a vendor, a taxi
/// droid) count too: one of them can be the target.
fn mark_pieces(
    mut commands: Commands,
    game: Res<Game>,
    mut snap: ResMut<SnapshotState>,
    mut vr: ResMut<VirtualRoomState>,
    bodies: Query<
        (Entity, Option<&Body>, Has<PreviewRig>),
        (
            Or<(With<Body>, With<SkinnedBody>, With<PreviewRig>)>,
            // Whose body it is, and so its layers, is known once it is shown.
            Without<HeldLook>,
        ),
    >,
    children: Query<&Children>,
    head_parts: Query<&HeadParts>,
    meshes: Query<(Entity, Has<viewer_bodies::fx::FxNode>), (With<Mesh3d>, Without<RenderLayers>)>,
) {
    if meshes.is_empty() {
        return;
    }
    let shown = own_body::shown();
    let player_head_layers = player_layers(shown, true);
    let player_layers = player_layers(shown, false);
    let preview_layers = RenderLayers::layer(PREVIEW_LAYER);
    let companion_id = game.world.unit(viewer::PLAYER).and_then(|me| me.companion);
    let companion_layers = RenderLayers::from_layers(&[0, 2, TARGET_LAYER, COMPANION_LAYER]);
    let other_layers = RenderLayers::from_layers(&[0, 2, TARGET_LAYER]);
    let mut stack = Vec::new();
    for (root, body, is_preview) in &bodies {
        let is_player = !is_preview && body.is_some_and(|b| b.0 == viewer::PLAYER);
        let is_companion =
            !is_preview && companion_id.is_some_and(|cid| body.is_some_and(|b| b.0 == cid));
        let layers = if is_preview {
            &preview_layers
        } else if is_player {
            &player_layers
        } else if is_companion {
            &companion_layers
        } else {
            &other_layers
        };
        let head = head_parts.get(root).ok().filter(|_| is_player);
        let mut added = false;
        stack.clear();
        stack.push(root);
        while let Some(e) = stack.pop() {
            if let Ok((_, is_fx)) = meshes.get(e)
                && (is_preview || !is_fx)
            {
                let on_head = head.is_some_and(|head| head.0.contains(&e));
                let layers = if on_head { &player_head_layers } else { layers };
                commands.entity(e).insert(layers.clone());
                added = true;
            }
            if let Ok(ch) = children.get(e) {
                for child in ch.iter() {
                    stack.push(child);
                }
            }
        }
        if added {
            if is_preview {
                vr.request_refresh();
            } else if is_player {
                snap.player_frames_left = snap.player_frames_left.max(12);
                snap.player_settle_after = Some(1.5);
                vr.request_refresh();
            } else if is_companion {
                snap.companion_frames_left = snap.companion_frames_left.max(12);
                if snap.target_entity == Some(root) {
                    snap.target_frames_left = snap.target_frames_left.max(12);
                }
            } else if snap.target_entity == Some(root) {
                snap.target_frames_left = snap.target_frames_left.max(12);
            }
        }
    }
}

/// Moves the player's pieces off the world's layers when the camera goes
/// into first person, and back when it leaves. An effect on the player keeps
/// the layers that it has.
fn follow_first_person(
    mut commands: Commands,
    mut was: Local<OwnBody>,
    bodies: Query<(Entity, &Body, Option<&HeadParts>)>,
    children: Query<&Children>,
    meshes: Query<
        (),
        (
            With<Mesh3d>,
            With<RenderLayers>,
            Without<viewer_bodies::fx::FxNode>,
        ),
    >,
) {
    let now = own_body::shown();
    if now == *was {
        return;
    }
    *was = now;
    for (root, body, head) in &bodies {
        if body.0 != viewer::PLAYER {
            continue;
        }
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if meshes.get(e).is_ok() {
                let on_head = head.is_some_and(|head| head.0.contains(&e));
                commands.entity(e).insert(player_layers(now, on_head));
            }
            if let Ok(ch) = children.get(e) {
                stack.extend(ch.iter());
            }
        }
    }
}

/// Aims each portrait camera at its character's face for a few frames when
/// that body first appears, then freezes it so the portrait stays motionless.
fn aim(
    game: Res<Game>,
    time: Res<Time>,
    mut snap: ResMut<SnapshotState>,
    mut portraits: ResMut<Portraits>,
    mut views: Query<(&Portrait, &mut Transform, &mut GlobalTransform, &mut Camera)>,
    bodies: Query<
        (Entity, Option<&Body>, &SkinnedBody, &GlobalTransform),
        (Without<Portrait>, Without<PreviewRig>, Without<HeldLook>),
    >,
    joints: Query<&GlobalTransform, Without<Portrait>>,
) {
    let target = game.world.unit(viewer::PLAYER).and_then(|me| me.target);
    let companion = game.world.unit(viewer::PLAYER).and_then(|me| me.companion);
    let picked_npc_pos = target
        .is_none()
        .then(|| {
            game.picked_npc
                .and_then(|i| game.npcs.get(i))
                .map(|n| viewer::to_bevy(n.stands_at()))
        })
        .flatten();
    for (kind, mut transform, mut global, mut camera) in &mut views {
        let found = match kind {
            Portrait::Player => bodies
                .iter()
                .find(|(_, body, _, _)| body.is_some_and(|b| b.0 == viewer::PLAYER)),
            Portrait::Companion => companion.and_then(|who| {
                bodies
                    .iter()
                    .find(|(_, body, _, _)| body.is_some_and(|b| b.0 == who))
            }),
            Portrait::Target => match target {
                Some(who) => bodies
                    .iter()
                    .find(|(_, body, _, _)| body.is_some_and(|b| b.0 == who)),
                None => picked_npc_pos.and_then(|pos| {
                    bodies
                        .iter()
                        .filter(|(_, body, _, _)| body.is_none())
                        .filter_map(|item| {
                            let d = item.3.translation().distance(pos);
                            (d <= 2.0).then_some((d, item))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, item)| item)
                }),
            },
        };
        let Some((entity, _, body, root)) = found else {
            camera.is_active = false;
            match kind {
                Portrait::Player => {
                    snap.player_entity = None;
                    snap.player_frames_left = 0;
                }
                Portrait::Target => {
                    snap.target_entity = None;
                    snap.target_frames_left = 0;
                }
                Portrait::Companion => {
                    snap.companion_entity = None;
                    snap.companion_frames_left = 0;
                }
            }
            continue;
        };
        // A fallen character keeps the face it had: re-shooting a body lying
        // on the ground frames whoever stands over it.
        let unit = match kind {
            Portrait::Player => Some(viewer::PLAYER),
            Portrait::Target => target,
            Portrait::Companion => companion,
        };
        if unit.is_some_and(|id| !game.world.unit(id).is_some_and(|u| u.alive())) {
            camera.is_active = false;
            continue;
        }
        let snap = &mut *snap;
        let (tracked, frames_left) = match kind {
            Portrait::Player => (&mut snap.player_entity, &mut snap.player_frames_left),
            Portrait::Target => (&mut snap.target_entity, &mut snap.target_frames_left),
            Portrait::Companion => (&mut snap.companion_entity, &mut snap.companion_frames_left),
        };
        let (empty, retries, refresh) = match kind {
            Portrait::Player => (
                &PLAYER_EMPTY,
                &mut snap.player_retries,
                &mut snap.player_refresh,
            ),
            Portrait::Target => (
                &TARGET_EMPTY,
                &mut snap.target_retries,
                &mut snap.target_refresh,
            ),
            Portrait::Companion => (
                &COMPANION_EMPTY,
                &mut snap.companion_retries,
                &mut snap.companion_refresh,
            ),
        };
        // Keep the player and companion portraits as frozen snapshots once
        // captured (only re-shooting on entity change, gear/mesh attachment,
        // or empty retry, plus one 1.5 s settle pass for async SkinB/HairC
        // shader compilation).
        if *kind == Portrait::Player
            && let Some(left) = snap.player_settle_after.as_mut()
        {
            *left -= time.delta_secs();
            if *left <= 0.0 {
                snap.player_settle_after = None;
                *frames_left = (*frames_left).max(12);
            }
        }
        if *kind == Portrait::Target {
            *refresh -= time.delta_secs();
            if *frames_left == 0 && *refresh <= 0.0 {
                *frames_left = 2;
            }
            if *frames_left > 0 {
                *refresh = REFRESH;
            }
        }
        if *tracked != Some(entity) {
            *tracked = Some(entity);
            // Render several frames after spawn so skinning, textures, and RenderLayers settle.
            *frames_left = 12;
            *retries = 0;
            empty.store(false, Ordering::Relaxed);
            if *kind == Portrait::Player {
                snap.player_settle_after = Some(1.5);
            }
        } else if empty.swap(false, Ordering::Relaxed) && *retries < RETRIES {
            *retries += 1;
            *frames_left = 30;
        }
        let head = head_joint(body).and_then(|joint| joints.get(joint).ok());
        // In a conversation the figures act, and the HUD is away. The picture
        // is taken when it is over. In the first person view a hood that is part
        // of the clothes is gone with the head, so it waits for that too.
        let no_hood = *kind == Portrait::Player && own_body::shown() == OwnBody::NoHead;
        if *frames_left == 0 || (game.talk.is_some() && *kind != Portrait::Target) || no_hood {
            camera.is_active = false;
            continue;
        }
        let Some(head) = head else {
            camera.is_active = false;
            continue;
        };
        // The face looks along its axis through the head as it is posed now,
        // however the character turns or fights. Seen three-quarters on, as
        // SWTOR's portraits are.
        let level = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or_zero();
        let mut flat = body
            .set
            .compiled
            .head
            .and_then(|joint| body.inverse_bind.get(joint))
            .map_or(Vec3::ZERO, |rest| level(head.rotation() * face_axis(rest)));
        if flat.length_squared() == 0.0 {
            flat = level(root.rotation() * Vec3::Z);
        }
        let facing = if flat.length_squared() > 0.0 {
            Quat::from_rotation_y(THREE_QUARTER) * flat
        } else {
            Quat::from_rotation_y(THREE_QUARTER) * Vec3::Z
        };
        let at = head.translation();
        // The face is in front of the head joint: aimed a little ahead of
        // it and [`LIFT`] above it, the head sits in the middle of the
        // disc with its crown in.
        let look = at + flat * 0.05 + Vec3::Y * LIFT;
        transform.translation = look + facing * (REACH + 0.04);
        transform.look_at(look, Vec3::Y);
        *global = GlobalTransform::from(*transform);
        camera.is_active = true;
        *frames_left -= 1;
        if *frames_left == 0 {
            match kind {
                Portrait::Player => {
                    portraits.player_capture_gen = portraits.player_capture_gen.wrapping_add(1);
                }
                Portrait::Target => {
                    portraits.target_capture_gen = portraits.target_capture_gen.wrapping_add(1);
                }
                Portrait::Companion => {
                    portraits.companion_capture_gen =
                        portraits.companion_capture_gen.wrapping_add(1);
                }
            }
        }
    }
}

/// Which way the preview's camera lies from a character who faces `facing`,
/// once the player has turned them by `yaw`. The character stands still and
/// the camera goes round them the other way. So a turn to the right takes the
/// side that faces the player to the right, as the hand does that drags it.
fn room_camera_side(facing: Vec3, yaw: f32) -> Vec3 {
    Quat::from_rotation_y(-yaw) * facing
}

/// Aims the full-body Virtual Room camera at the standalone preview rig
/// while the Character Sheet or Dressing Room preview is open.
fn aim_virtual_room(
    mut vr: ResMut<VirtualRoomState>,
    mut images: ResMut<Assets<Image>>,
    mut pictures: ResMut<Assets<PreviewPicture>>,
    mut cameras: Query<
        (
            &mut Transform,
            &mut GlobalTransform,
            &mut Camera,
            &mut Projection,
        ),
        With<VirtualRoomCamera>,
    >,
    preview_bodies: Query<
        (&SkinnedBody, &GlobalTransform),
        (With<PreviewRig>, Without<VirtualRoomCamera>),
    >,
    joints: Query<&GlobalTransform, Without<VirtualRoomCamera>>,
) {
    let Ok((mut transform, mut global, mut camera, mut projection)) = cameras.single_mut() else {
        return;
    };
    if !vr.active {
        camera.is_active = false;
        return;
    }
    let (dw, dh) = vr.desired_size;
    if (vr.width, vr.height) != (dw, dh)
        && let Some(ref handle) = vr.image
    {
        let mut resized = Image::new_fill(
            Extent3d {
                width: dw,
                height: dh,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0, 0, 0, 0],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        resized.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::COPY_DST
            | TextureUsages::COPY_SRC
            | TextureUsages::TEXTURE_BINDING;
        resized.texture_descriptor.view_formats = PREVIEW_VIEW_FORMATS;
        let _ = images.insert(handle, resized);
        vr.width = dw;
        vr.height = dh;
    } else if vr.picture_size != (dw, dh)
        && let Some(picture) = vr.image.clone()
    {
        // The frame after the picture was made, once the renderer has it.
        vr.picture = Some(pictures.add(PreviewPicture { picture }));
        vr.picture_size = (dw, dh);
    }
    let Some((body, root)) = preview_bodies.iter().next() else {
        camera.is_active = false;
        return;
    };
    // Drawn every frame while it shows, so the body moves smoothly; the HUD
    // side copies a frame back only when the last copy has arrived.
    PREVIEW_RENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    log_preview_rates(true);

    let turn = root.rotation() * Vec3::Z;
    let flat = Vec3::new(turn.x, 0.0, turn.z).normalize_or_zero();
    let base_facing = if flat.length_squared() > 0.0 {
        flat
    } else {
        Vec3::Z
    };
    let orbit = room_camera_side(base_facing, vr.yaw);

    let foot_y = root.translation().y;
    let head_y = head_joint(body)
        .and_then(|j| joints.get(j).ok())
        .map(|gt| gt.translation().y + 0.16)
        .unwrap_or(foot_y + 1.85);
    let center_y = (foot_y + head_y) * 0.5 + VIRTUAL_ROOM_LOOK_UP + vr.pan_y;
    let look = Vec3::new(root.translation().x, center_y, root.translation().z);

    transform.translation = look + orbit * vr.zoom + Vec3::Y * 0.05;
    transform.look_at(look, Vec3::Y);
    *global = GlobalTransform::from(*transform);
    if let Projection::Perspective(ref mut persp) = *projection {
        persp.far = (vr.zoom + 1.5).max(3.0);
    }
    camera.is_active = true;
    vr.capture_gen = vr.capture_gen.wrapping_add(1);
}

/// Turns the portraits' lights to stand where they do from the camera that
/// is drawing this frame. The cameras seldom draw together (each portrait
/// draws a few frames when its character changes); when they do, the
/// player's face comes first, then the target's, then the companion's, then
/// the dressing room.
fn light_portraits(
    views: Query<
        (&Transform, &Camera, Option<&Portrait>),
        Or<(With<Portrait>, With<VirtualRoomCamera>)>,
    >,
    mut lights: Query<(&PortraitLight, &mut Transform, &mut GlobalTransform), Without<Camera>>,
) {
    let rank = |portrait: Option<&Portrait>| match portrait {
        Some(Portrait::Player) => 0,
        Some(Portrait::Target) => 1,
        Some(Portrait::Companion) => 2,
        None => 3,
    };
    let Some((view, _, _)) = views
        .iter()
        .filter(|(_, camera, _)| camera.is_active)
        .min_by_key(|(_, _, portrait)| rank(*portrait))
    else {
        return;
    };
    for (light, mut transform, mut global) in &mut lights {
        let from = view.rotation * light.0.normalize_or(Vec3::Z);
        *transform = Transform::IDENTITY.looking_to(-from, Vec3::Y);
        // Turned after the frame's transforms were worked out, so the light
        // is set whole here for this frame's drawing.
        *global = GlobalTransform::from(*transform);
    }
}

/// The HUD's discs draw whatever the portraits have drawn so far.
pub fn faces(portraits: &Portraits, model: &mut hud::Model) {
    model.player_portrait = portraits.player.clone();
    model.target_portrait = portraits.target.clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_turns_the_way_the_player_pushes() {
        // Where the character's front is in the picture, to the right of its
        // middle, whichever way they stand.
        for facing in [Vec3::Z, Vec3::NEG_X, Vec3::new(0.6, 0.0, -0.8)] {
            let front = |room: &VirtualRoomState| {
                let eye = room_camera_side(facing, room.yaw) * room.zoom;
                let view = Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
                (view.rotation.inverse() * facing).x
            };
            let mut room = VirtualRoomState::default();
            assert!(front(&room).abs() < 1e-5);
            room.rotate(0.3);
            assert!(front(&room) > 0.2, "the stick or button to the right");
            room.rotate(-0.6);
            assert!(front(&room) < -0.2, "the stick or button to the left");
            room.reset();
            room.drag(20.0, 0.0);
            assert!(front(&room) > 0.2, "a drag to the right");
            room.drag(-40.0, 0.0);
            assert!(front(&room) < -0.2, "a drag to the left");
        }
    }

    #[test]
    fn in_first_person_the_player_leaves_the_worlds_layers_only() {
        let world = RenderLayers::from_layers(&[0, 2]);
        let portrait = RenderLayers::layer(PORTRAIT_LAYER);
        let shadows = RenderLayers::layer(viewer_lighting::SHADOW_ONLY_RENDER_LAYER);
        for (shown, on_head, seen) in [
            (OwnBody::Whole, false, true),
            (OwnBody::Whole, true, true),
            (OwnBody::NoHead, false, true),
            (OwnBody::NoHead, true, false),
            (OwnBody::OnlyShadow, false, false),
            (OwnBody::OnlyShadow, true, false),
        ] {
            let layers = player_layers(shown, on_head);
            assert_eq!(layers.intersects(&world), seen, "{shown:?} {on_head}");
            // A piece that the world's camera does not show keeps its shadow.
            assert_eq!(layers.intersects(&shadows), !seen, "{shown:?} {on_head}");
            // The portrait still draws the body.
            assert!(layers.intersects(&portrait), "{shown:?} {on_head}");
        }
    }

    #[test]
    fn the_preview_is_drawn_at_its_size_on_screen() {
        // The sheet's preview, 1029.55 x 790.4 units, at 100% and 150%.
        assert_eq!(virtual_room_size(1029.55, 790.4, 1.0), (1030, 790));
        assert_eq!(virtual_room_size(1029.55, 790.4, 1.5), (1544, 1186));
        assert_eq!(virtual_room_size(1029.55, 790.4, 2.5), (2048, 1572));
        // Never below 64 pixels.
        assert_eq!(virtual_room_size(10.0, 10.0, 1.0), (64, 64));
    }

    #[test]
    fn the_face_is_found_however_the_head_is_turned() {
        // A head joint whose own axes point anywhere, on a body that faces
        // some way.
        let rest = Quat::from_euler(EulerRot::XYZ, 1.1, -0.4, 2.3);
        let place = Transform::from_xyz(0.02, 1.7, -0.05).with_rotation(rest);
        let axis = face_axis(&place.to_matrix().inverse());
        let root = Quat::from_rotation_y(1.2);
        let facing = root * Vec3::Z;
        assert!((root * rest * axis - facing).length() < 1e-4);
        // The chest and the head follow the camera 90 degrees to the left,
        // while the body keeps its facing: the face turns with the head.
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        assert!((turn * root * rest * axis - turn * facing).length() < 1e-4);
    }
}
