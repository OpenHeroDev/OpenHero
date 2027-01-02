//! SWTOR's own HUD, run in Ruffle and fed by OpenHero.
//!
//! The game's interface is a Scaleform program, `ui_hud`, written in
//! ActionScript 2. It loads 42 smaller movies (the menu bar, unit frames,
//! action bars and the rest), lays them out from a GUI profile and draws
//! whatever the game tells it. This crate plays the game's side:
//!
//! - it serves every movie straight from the install, converted to plain SWF
//!   with its texture cuts as bitmaps ([`convert`]);
//! - it answers the HUD's calls to the game (`getsGUIColorTable`,
//!   `cmdLocalizedString` and the number formats) and translates the
//!   `loc:<id>:<table>` keys in its text;
//! - once the movies are in, it replays the default GUI profile, which places
//!   every window, and then passes on the events the host sends
//!   ([`FlashHud::invoke`]), such as a unit's name, level and health.
//!
//! Ruffle draws on its own wgpu device into a texture. [`FlashHud::render`]
//! reads that texture back as RGBA for the host to show over its own frame.

pub mod avm2_host;
pub mod collections;
pub mod convert;
pub mod custom_menu;
pub mod dialog;
pub mod ext;
pub mod flytext;
pub mod front_end;
pub mod game;
pub mod gpu_blit;
pub mod hsl_enums;
pub mod invoke_table;
pub mod live_image;
pub mod manifest_swf;
pub mod menu_text;
pub mod menubar;
pub mod mod_script_api;
pub mod panels;
pub mod quad;
pub mod space_overlay;
pub mod thread;
pub mod ttf;

mod backends;
mod bridge;
mod census;
mod draw_quality;
mod editor;
mod focus_parts;
mod gpu_clock;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod live_compare_tests;
mod open_windows;
pub mod options;
mod presets;
mod redraw_cause;
#[cfg(test)]
mod redraw_tests;
mod style_presets;
#[cfg(test)]
mod tests;

pub use gpu_blit::{DrawTarget, GpuFrame, SharedGpu};
pub use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, NamedKey, PhysicalKey, TextControlCode,
};
pub use ruffle_core::external::{PrefsDockState, Value};
pub use ruffle_core::{ScaleformConfig, SwfFontCache, WindowHitRect};
/// The shape tessellator, for windows that draw SWTOR's art without Ruffle.
pub use ruffle_render;
pub use ruffle_render_wgpu::wgpu;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use avm2_host::Avm2MenuHost;
pub use custom_menu::{
    BarSkin, ButtonSkin, CustomMenuEvent, CustomMenuEventKind, CustomMenuState, DialogKind,
    DividerStyle, GridColumn, LabelStyle, ListRow, MenuAnchor, MenuPatch, MenuSpec,
    MenuValidationError, Rect, WidgetSpec, WindowChrome,
};

use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::backend::ui::FontDefinition;
use ruffle_core::font::DefaultFont;
use ruffle_core::{
    FloatDuration, Player, PlayerBuilder, StageAlign, StageScaleMode, ViewportDimensions, swf,
};
use ruffle_render_wgpu::backend::{
    WgpuRenderBackend, create_wgpu_instance, request_adapter_and_device,
};
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::TextureTarget;

pub use bridge::{
    FORWARDED, decode_hyperlink_aux, decode_hyperlink_format, decode_hyperlink_payload,
};
pub use focus_parts::{
    FlashList, FlashPart, FlashParts, PartKind, PartRect, PartView, PartsTarget,
};
pub use front_end::{
    CHARACTER_CREATE_ROOT, CHARACTER_SELECT_ROOT, FrontEnd, HUD_ROOT, Typing, clear_answerer,
    multiply_tint, set_answer, set_answerer, set_answers_batch, set_front_end, use_root,
};
pub use game::{FONT_LIBRARY, GameData, OptionValue, ProfileOption};
pub use open_windows::{MovieWindows, OpenKind, OpenWindow, is_clicked_window};
pub use options::{
    CustomOptionDef, CustomOptionPage, GraphicsOptions, OpenHeroOptions, OptionControlKind,
    OptionPageProvider, OptionPageRegistry, register_option_page_provider,
};
pub use presets::PresetNews;
pub use style_presets::StyleLayout;
pub use thread::{Frame, HudThread, Status};

pub use draw_quality::gpu_ms_per_second;

use backends::{ClipboardBridge, Log, SwtorFsCommands, SwtorUiBackend};
use bridge::{Bridge, Game};
use presets::{Preset, Step};

/// Logical (DPI-independent) stage pixels.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct LogicalPx(pub f32);

impl LogicalPx {
    pub const ZERO: Self = Self(0.0);

    pub const fn new(value: f32) -> Self {
        Self(value)
    }

    pub const fn get(self) -> f32 {
        self.0
    }

    pub fn to_physical(self, scale_factor: f64) -> PhysicalPx {
        let sf = sanitize_scale_factor(scale_factor) as f32;
        PhysicalPx(self.0 * sf)
    }
}

/// Physical (device/framebuffer) pixels.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct PhysicalPx(pub f32);

impl PhysicalPx {
    pub const ZERO: Self = Self(0.0);

    pub const fn new(value: f32) -> Self {
        Self(value)
    }

    pub const fn get(self) -> f32 {
        self.0
    }

    pub fn to_logical(self, scale_factor: f64) -> LogicalPx {
        let sf = sanitize_scale_factor(scale_factor) as f32;
        LogicalPx(self.0 / sf)
    }
}

/// Returns a shared `Arc<Descriptors>` for `gpu` so all `Player` instances on
/// the host's GPU device share one descriptor set and pipeline cache.
pub fn shared_descriptors(gpu: &SharedGpu) -> Arc<Descriptors> {
    static CACHE: Mutex<Option<(wgpu::Device, Arc<Descriptors>)>> = Mutex::new(None);
    if let Ok(mut guard) = CACHE.lock() {
        if let Some((dev, desc)) = guard.as_ref()
            && *dev == gpu.device
        {
            return desc.clone();
        }
        let desc = Arc::new(Descriptors::new(
            gpu.instance.clone(),
            gpu.adapter.clone(),
            gpu.device.clone(),
            gpu.queue.clone(),
        ));
        *guard = Some((gpu.device.clone(), desc.clone()));
        return desc;
    }
    Arc::new(Descriptors::new(
        gpu.instance.clone(),
        gpu.adapter.clone(),
        gpu.device.clone(),
        gpu.queue.clone(),
    ))
}

/// Builds a `WgpuRenderBackend<TextureTarget>` and optional `GpuBlitter` using
/// `shared_descriptors` when a `SharedGpu` is provided.
pub(crate) fn build_renderer(
    width: u32,
    height: u32,
    shared_gpu: Option<SharedGpu>,
    label: &str,
) -> Result<
    (
        WgpuRenderBackend<TextureTarget>,
        Option<gpu_blit::GpuBlitter>,
    ),
    String,
> {
    let (descriptors, target, gpu_blitter) = if let Some(gpu) = shared_gpu {
        let blitter = gpu_blit::GpuBlitter::new(gpu.device.clone(), gpu.queue.clone());
        let descriptors = shared_descriptors(&gpu);
        let target = TextureTarget::new_gpu_only(&descriptors.device, (width, height))
            .map_err(|e| e.to_string())?;
        (descriptors, target, Some(blitter))
    } else {
        let instance = create_wgpu_instance(
            wgpu::Backends::PRIMARY,
            wgpu::BackendOptions::default(),
            None,
        );
        let (adapter, device, queue) = futures::executor::block_on(request_adapter_and_device(
            wgpu::Backends::PRIMARY,
            &instance,
            None,
            wgpu::PowerPreference::HighPerformance,
        ))
        .map_err(|e| format!("no GPU device for {label}: {e}"))?;
        let descriptors = Arc::new(Descriptors::new(instance, adapter, device, queue));
        let target =
            TextureTarget::new(&descriptors.device, (width, height)).map_err(|e| e.to_string())?;
        (descriptors, target, None)
    };
    let renderer = WgpuRenderBackend::new(descriptors, target).map_err(|e| e.to_string())?;
    Ok((renderer, gpu_blitter))
}

/// Builds per-`Player` zero-copy `LOCAL_FILES`, `TEXT_TRANSLATOR`, and
/// `IMAGE_PROVIDER` hooks backed by `game`.
pub(crate) fn make_player_hooks(
    game: &Arc<GameData>,
) -> (
    ruffle_core::backend::navigator::LocalFileProvider,
    ruffle_core::external::TextTranslator,
    ruffle_core::external::ImageProvider,
) {
    let files = game.clone();
    let local_files: ruffle_core::backend::navigator::LocalFileProvider =
        Arc::new(move |path: &std::path::Path| {
            let full = path.to_string_lossy();
            if let Some(idx) = full.find("/gfx/")
                && let Some(bytes) = files.movie(&full[idx..])
            {
                return Some(bytes);
            }
            let name = path.file_name()?.to_str()?;
            files.movie(name)
        });

    let translator_game = game.clone();
    let translator: ruffle_core::external::TextTranslator =
        Arc::new(move |text: &str| translator_game.translate(text));

    let pictures = game.clone();
    let image_provider: ruffle_core::external::ImageProvider = Arc::new(move |address: &str| {
        let host_image = |image: &game::Image| ruffle_core::external::HostImage {
            width: image.width,
            height: image.height,
            rgba: Arc::from(image.rgba.as_slice()),
            detail: None,
        };
        let image = pictures.image(address)?;
        let (game, address) = (pictures.clone(), address.to_string());
        Some(ruffle_core::external::HostImage {
            // Looked up only if the picture is drawn enlarged.
            detail: Some(Arc::new(move || {
                game.image_detail(&address).as_deref().map(host_image)
            })),
            ..host_image(&image)
        })
    });

    (local_files, translator, image_provider)
}

/// Shared host wrapper for secondary Scaleform movies (`SpaceOverlayMovie`,
/// `ScaleformQuadMovie`, and custom SWFs).
pub struct MovieHost {
    pub(crate) player: Arc<Mutex<Player>>,
    pub(crate) executor: NullExecutor,
    pub(crate) gpu_blitter: Option<gpu_blit::GpuBlitter>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale_factor: f64,
}

pub struct MovieHostBuilder {
    external_interface: Option<Box<dyn ruffle_core::external::ExternalInterfaceProvider>>,
    fs_commands: Option<Box<dyn ruffle_core::external::FsCommandProvider>>,
    stage_align: StageAlign,
    scale_mode: StageScaleMode,
    scaleform_config: ScaleformConfig,
    font_cache: Option<Arc<SwfFontCache>>,
    font_swf: Option<Vec<u8>>,
    trace: bool,
}

impl Default for MovieHostBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MovieHostBuilder {
    pub fn new() -> Self {
        Self {
            external_interface: None,
            fs_commands: None,
            stage_align: StageAlign::TOP | StageAlign::LEFT,
            scale_mode: StageScaleMode::NoScale,
            scaleform_config: ScaleformConfig {
                load_order: true,
                ..ScaleformConfig::default()
            },
            font_cache: None,
            font_swf: None,
            trace: std::env::var_os("OPENHERO_FLASH_TRACE").is_some(),
        }
    }

    pub fn with_external_interface(
        mut self,
        provider: Box<dyn ruffle_core::external::ExternalInterfaceProvider>,
    ) -> Self {
        self.external_interface = Some(provider);
        self
    }

    pub fn with_fs_commands(
        mut self,
        provider: Box<dyn ruffle_core::external::FsCommandProvider>,
    ) -> Self {
        self.fs_commands = Some(provider);
        self
    }

    pub fn with_stage_align(mut self, align: StageAlign) -> Self {
        self.stage_align = align;
        self
    }

    pub fn with_scale_mode(mut self, mode: StageScaleMode) -> Self {
        self.scale_mode = mode;
        self
    }

    pub fn with_scaleform_config(mut self, config: ScaleformConfig) -> Self {
        self.scaleform_config = config;
        self
    }

    pub fn with_font_cache(mut self, cache: Option<Arc<SwfFontCache>>) -> Self {
        self.font_cache = cache;
        self
    }

    pub fn with_font_swf(mut self, swf: Option<&[u8]>) -> Self {
        self.font_swf = swf.map(|b| b.to_vec());
        self
    }

    pub fn build(
        self,
        game: &Arc<GameData>,
        movie_path: &str,
        stem: &str,
        width: u32,
        height: u32,
        scale_factor: f64,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<MovieHost, String> {
        let (width, height) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        let (renderer, gpu_blitter) = build_renderer(width, height, shared_gpu, stem)?;
        game.register_custom_movie(
            manifest_swf::WIDGET_MANIFEST_NAME,
            Arc::new(manifest_swf::build_widget_manifest_swf()),
        );
        let base = movie_folder()?;
        let executor = NullExecutor::new();
        let (local_files, translator, image_provider) = make_player_hooks(game);
        let navigator = NullNavigatorBackend::with_base_path(&base, &executor)
            .map_err(|e| e.to_string())?
            .with_local_files(local_files);
        let swf = game
            .movie(movie_path)
            .ok_or_else(|| format!("{movie_path} is not in the install"))?;
        let url = format!("file://{}/{stem}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&swf, url, None, None)
            .map_err(|e| format!("{stem} did not read: {e}"))?;

        let mut builder = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_log(Log(self.trace))
            .with_text_translator(translator)
            .with_image_provider(image_provider)
            .with_scaleform_config(self.scaleform_config)
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_scale_mode(self.scale_mode, true)
            .with_align(self.stage_align, true)
            .with_autoplay(true);
        if let Some(ei) = self.external_interface {
            builder = builder.with_external_interface(ei);
        }
        if let Some(fs) = self.fs_commands {
            builder = builder.with_fs_commands(fs);
        }
        let player = builder.build();
        {
            let mut guard = player
                .lock()
                .map_err(|_| format!("{stem} player is poisoned"))?;
            guard.set_window_mode("transparent");
            if let Some(cache) = self.font_cache.as_ref() {
                let _ = guard.register_swf_font_cache(cache);
            } else if let Some(bytes) = self.font_swf.as_deref() {
                let _ = register_font_library(&mut guard, bytes);
            } else if let Some(bytes) = game.font_library() {
                let _ = register_font_library(&mut guard, &bytes);
            }
        }
        Ok(MovieHost {
            player,
            executor,
            gpu_blitter,
            width,
            height,
            scale_factor,
        })
    }
}

pub(crate) fn mouse_to_player_event(input: Mouse) -> ruffle_core::events::PlayerEvent {
    use ruffle_core::events::{MouseButton, MouseWheelDelta, PlayerEvent};
    match input {
        Mouse::Move { x, y } => PlayerEvent::MouseMove { x, y },
        Mouse::Down { x, y, right } => PlayerEvent::MouseDown {
            x,
            y,
            button: if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            },
            index: None,
        },
        Mouse::Up { x, y, right } => PlayerEvent::MouseUp {
            x,
            y,
            button: if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            },
        },
        Mouse::MiddleDown { x, y } => PlayerEvent::MouseDown {
            x,
            y,
            button: MouseButton::Middle,
            index: None,
        },
        Mouse::MiddleUp { x, y } => PlayerEvent::MouseUp {
            x,
            y,
            button: MouseButton::Middle,
        },
        Mouse::Wheel(lines) => PlayerEvent::MouseWheel {
            delta: MouseWheelDelta::Lines(lines),
        },
        Mouse::Leave => PlayerEvent::MouseLeave,
    }
}

pub(crate) fn key_to_player_event(input: KeyInput) -> ruffle_core::events::PlayerEvent {
    use ruffle_core::events::PlayerEvent;
    match input {
        KeyInput::Down(key) => PlayerEvent::KeyDown { key },
        KeyInput::Up(key) => PlayerEvent::KeyUp { key },
        KeyInput::Text(codepoint) => PlayerEvent::TextInput { codepoint },
        KeyInput::Control(code) => PlayerEvent::TextControl { code },
        KeyInput::Focus(true) => PlayerEvent::FocusGained,
        KeyInput::Focus(false) => PlayerEvent::FocusLost,
    }
}

/// Draws `player` and puts the picture into the host's `target`. Answers
/// `None` when nothing on the stage changed and `target` already holds the
/// picture. A new target gets the last picture even when nothing changed.
pub(crate) fn draw_into_target(
    player: &mut Player,
    blitter: &mut gpu_blit::GpuBlitter,
    target: &gpu_blit::DrawTarget,
    force: bool,
) -> Option<(u32, u32)> {
    let drawn = (force || player.needs_render()) && player.render();
    if !drawn && blitter.holds_picture(target) {
        return None;
    }
    let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
        player.renderer_mut(),
    )?;
    let source = renderer.target();
    let (w, h) = (source.size.width, source.size.height);
    blitter.present(&source.texture, target, w, h);
    Some((w, h))
}

impl MovieHost {
    pub fn tick(&mut self, dt: Duration) {
        self.executor.run();
        if let Ok(mut player) = self.player.lock() {
            player.tick(FloatDuration::from_std(dt));
        }
        self.executor.run();
    }

    pub fn mouse(&mut self, input: Mouse) {
        let event = mouse_to_player_event(input);
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(event);
        }
    }

    pub fn key(&mut self, input: KeyInput) {
        let event = key_to_player_event(input);
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(event);
        }
    }

    pub fn invoke(&mut self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.call(
            INVOKES,
            "dispatchInvokeEvent",
            vec![Value::String(name.into()), Value::List(args)],
        )
    }

    pub fn call(&mut self, path: &str, method: &str, args: Vec<Value>) -> Option<Value> {
        let mut player = self.player.lock().ok()?;
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::call_avm1_path(ctx, path, method, args)
        })
    }

    pub fn set(&mut self, path: &str, name: &str, value: Value) -> bool {
        let Ok(mut player) = self.player.lock() else {
            return false;
        };
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::set_avm1_path(ctx, path, name, value)
        })
    }

    pub fn call_external_callback(&mut self, name: &str, args: Vec<Value>) -> Option<Value> {
        let mut player = self.player.lock().ok()?;
        player.call_external_callback(name, args)
    }

    pub fn resize_with_scale(&mut self, width: u32, height: u32, scale_factor: f64) -> bool {
        let (w, h) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        if (w, h) == (self.width, self.height) && (scale_factor - self.scale_factor).abs() < 1e-4 {
            return false;
        }
        self.width = w;
        self.height = h;
        self.scale_factor = scale_factor;
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width: w,
                height: h,
                scale_factor,
            });
        }
        true
    }

    pub fn render_to_gpu(&mut self) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView)> {
        self.render_to_gpu_with_force(false)
            .map(|(w, h, tex, view, _)| (w, h, tex, view))
    }

    pub(crate) fn render_to_gpu_with_force(
        &mut self,
        force: bool,
    ) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView, Arc<()>)> {
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        if !(force || player.needs_render()) || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        let (tex, view, lease) = blitter.blit(&target.texture, w, h);
        Some((w, h, tex, view, lease))
    }

    pub fn render_to_gpu_into_target(
        &mut self,
        target: &gpu_blit::DrawTarget,
    ) -> Option<(u32, u32)> {
        self.render_to_gpu_into_target_with_force(target, false)
    }

    pub(crate) fn render_to_gpu_into_target_with_force(
        &mut self,
        target: &gpu_blit::DrawTarget,
        force: bool,
    ) -> Option<(u32, u32)> {
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        draw_into_target(&mut player, blitter, target, force)
    }

    pub fn render_into(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        self.render_into_with_force(out, false)
    }

    pub(crate) fn render_into_with_force(
        &mut self,
        out: &mut Vec<u8>,
        force: bool,
    ) -> Option<(u32, u32)> {
        let mut player = self.player.lock().ok()?;
        if !(force || player.needs_render()) || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        renderer.capture_frame_into(out, false)
    }
}

/// The open windows of SWTOR's that the player can size, for the host.
pub(crate) type SharedSizedWindows = Arc<Mutex<Arc<Vec<SizedWindow>>>>;
pub use ruffle_core::window_sizes::{SizedWindow, WindowSizes};

/// Pictures of the character sheet's 3D preview the HUD has taken in, and
/// frames the HUD has drawn, since start (for the preview's frame rate).
pub static PREVIEW_IMAGES_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HUD_FRAMES_DRAWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Where the replies that are up are on the screen, for the host.
pub(crate) type SharedReplyPlaces = Arc<Mutex<Option<ReplyPlaces>>>;
pub use ruffle_core::external::ReplyPlaces;
pub use ruffle_core::reply_wheel::SideSign;

/// The replies of a conversation that the player can choose from now.
struct Replies {
    texts: Vec<String>,
    /// The side that each of them gives points for.
    sides: Vec<dialog::ForceRewardType>,
    /// Whether the words of the one that the mouse is on are gold.
    highlight: bool,
    /// In how many ticks to look where they are.
    wait: u8,
}

/// The interface profile's names of the windows OpenHero draws itself. The
/// movie keeps them loaded, so the Interface Editor can still move them, but
/// Ruffle neither draws them nor gives them the mouse.
pub const HOST_DRAWN_WINDOWS: [&str; 5] = [
    "PlayerCastbar",
    "TargetCastbar",
    "TargetOfTargetCastbar",
    "FocusTargetCastbar",
    "CompanionCastbar",
];

/// The options the movie was given for the [`HOST_DRAWN_WINDOWS`], and its
/// global scale, in order. The host takes them once a frame.
pub(crate) type LayoutChanges = Arc<Mutex<Vec<game::ProfileOption>>>;
/// The presets as they are now, until the host takes them.
pub(crate) type SharedPresetNews = Arc<Mutex<Option<PresetNews>>>;

/// One visible element in the Flash HUD's Ruffle display tree.
#[derive(Debug, Clone, PartialEq)]
pub struct UiElement {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub text: Option<String>,
    pub clickable: bool,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// How many window pixels one of its own units covers (its horizontal
    /// scale on the stage).
    pub scale: f64,
}

/// Builds the argument vector for `CharacterDataManager.setGroupComposition`
/// (`ui_hud.swf`): `[groupType, group0Count, memberId0, memberId1, ...]`.
///
/// `groupType = 0` represents a standard party/operations group (`2` flags LFG).
pub fn build_group_composition_args(member_ids: &[f64]) -> Vec<Value> {
    if member_ids.is_empty() {
        return vec![Value::Number(0.0)];
    }
    let mut args = Vec::with_capacity(member_ids.len() + 2);
    args.push(Value::Number(0.0));
    args.push(Value::Number(member_ids.len() as f64));
    for &id in member_ids {
        args.push(Value::Number(id));
    }
    args
}

/// Read SWTOR's shared font library from `install` and encode the named face
/// (such as `"SWTOREuro"`) as TrueType (`.ttf`) bytes for Bevy's UI, returning
/// both the extracted `.ttf` bytes and the converted `swtor_fonts` SWF bytes.
pub fn load_game_ttf_and_swf(
    install: &tor_vfs::Install,
    family: &str,
    bold: bool,
    italic: bool,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let raw = install
        .read(FONT_LIBRARY)
        .ok_or_else(|| format!("{FONT_LIBRARY} is not in the install"))?
        .map_err(|e| format!("{FONT_LIBRARY} did not read: {e}"))?;
    let (swf, _) = convert::convert(&raw, |_| None)?;
    let ttf = ttf::extract_ttf(&swf, family, bold, italic)?;
    Ok((ttf, swf))
}

/// Read SWTOR's shared font library from `install` once and encode both
/// Regular and Bold TrueType (`.ttf`) bytes for `family`, returning
/// `(regular_ttf, bold_ttf, converted_swtor_fonts_swf)`.
pub fn load_game_ttf_pair_and_swf(
    install: &tor_vfs::Install,
    family: &str,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    let raw = install
        .read(FONT_LIBRARY)
        .ok_or_else(|| format!("{FONT_LIBRARY} is not in the install"))?
        .map_err(|e| format!("{FONT_LIBRARY} did not read: {e}"))?;
    let (swf, _) = convert::convert(&raw, |_| None)?;
    let (regular, bold) = ttf::extract_ttf_pair(&swf, family)?;
    Ok((regular, bold, swf))
}

/// Read SWTOR's shared font library from `install` and encode the named face
/// (such as `"SWTOREuro"`) as TrueType (`.ttf`) bytes for Bevy's UI.
pub fn load_game_ttf(
    install: &tor_vfs::Install,
    family: &str,
    bold: bool,
    italic: bool,
) -> Result<Vec<u8>, String> {
    load_game_ttf_and_swf(install, family, bold, italic).map(|(ttf, _)| ttf)
}

/// Where the HUD's code keeps the profile manager whose
/// `handleGUIOptionChange` the game calls once per saved option.
const PROFILE_MANAGER: &str = "as.UI.Managers.GUIProfileManager.GUIProfileManager";

type SavedLayout = presets::Options;

/// The profile's option for the scale of the whole HUD.
const SCALE: (&str, &str) = ("Global", "GlobalScale");

/// What the player's layout has for an option that is overridden for now, in
/// the kind of value `like` is. `None` when the layout does not say.
fn saved_value(layout: &SavedLayout, like: &game::ProfileOption) -> Option<OptionValue> {
    let saved = layout.get(&(like.bucket.clone(), like.option.clone()))?;
    Some(match like.value {
        OptionValue::Bool(_) => OptionValue::Bool(!matches!(saved.as_str(), "" | "0" | "false")),
        OptionValue::Number(_) => OptionValue::Number(saved.parse().ok()?),
        OptionValue::Text(_) => OptionValue::Text(saved.clone()),
    })
}

/// What to tell the interface as the overrides go from `old` to `new`: the
/// player's own values for those that end, then the new ones that differ from
/// what it shows.
fn override_changes(
    layout: &SavedLayout,
    old: &[game::ProfileOption],
    new: &[game::ProfileOption],
) -> Vec<game::ProfileOption> {
    let same = |a: &game::ProfileOption, b: &game::ProfileOption| {
        a.bucket == b.bucket && a.option == b.option
    };
    let ended = old
        .iter()
        .filter(|o| !new.iter().any(|n| same(n, o)))
        .filter_map(|o| {
            // A window the layout does not mention is on.
            let shown = || (o.option == "enabled").then_some(OptionValue::Bool(true));
            let value = saved_value(layout, o).or_else(shown)?;
            (value != o.value).then(|| game::ProfileOption { value, ..o.clone() })
        });
    let begun = new.iter().filter(|n| {
        let shown = match old.iter().find(|o| same(n, o)) {
            Some(o) => Some(o.value.clone()),
            None => saved_value(layout, n),
        };
        shown.as_ref() != Some(&n.value)
    });
    ended.chain(begun.cloned()).collect()
}

#[cfg(test)]
mod override_tests {
    use super::*;

    fn option(bucket: &str, option: &str, value: OptionValue) -> game::ProfileOption {
        game::ProfileOption {
            bucket: bucket.into(),
            option: option.into(),
            value,
        }
    }

    #[test]
    fn overrides_come_and_go_and_leave_the_players_values() {
        let layout: SavedLayout = [
            ("QuickBar1", "enabled", "true"),
            ("QuickBar2", "enabled", "false"),
            ("PlayerPortrait", "anchorXOffset", "-245"),
        ]
        .into_iter()
        .map(|(b, o, v)| ((b.to_string(), o.to_string()), v.to_string()))
        .collect();
        let off = OptionValue::Bool(false);
        let one = option("QuickBar1", "enabled", off.clone());
        let two = option("QuickBar2", "enabled", off);
        let x = |x| option("PlayerPortrait", "anchorXOffset", OptionValue::Number(x));
        let new = [one.clone(), two, x(16.0)];
        assert_eq!(
            override_changes(&layout, &[], &new),
            [one, x(16.0)],
            "the second bar is off already"
        );
        assert_eq!(override_changes(&layout, &new, &new), []);
        assert_eq!(
            override_changes(&layout, &new, &[x(-16.0)]),
            [
                option("QuickBar1", "enabled", OptionValue::Bool(true)),
                x(-16.0)
            ]
        );
        assert_eq!(override_changes(&layout, &[x(16.0)], &[]), [x(-245.0)]);
        let unsaid = |on| option("CombatState", "enabled", OptionValue::Bool(on));
        assert_eq!(
            override_changes(&layout, &[unsaid(false)], &[]),
            [unsaid(true)]
        );
    }
}
/// The HUD's event hub: `dispatchInvokeEvent(name, [args])`.
const INVOKES: &str = "api.invokes";
/// The HUD's `InvokeFunctions` object: the functions the game calls by name.
const INVOKE_FUNCTIONS: &str = "api.invokes.invokeFunctions";
/// The HUD mission tracker's list (`as.UI.Window.MissionTracker.MissionTracker`)
/// inside its window.
const MISSION_TRACKER: &str = "as.QuestTracker._instance.missionTracker";

/// `CharacterDataManager.STATE_NO_GROUP`: the player is in no group (the
/// HUD's group states are 0 no group, 1 party, 2 raid).
const GROUP_MODE_SOLO: f64 = 0.0;

/// Frames to wait after the last component loads before the profile is
/// replayed. The HUD builds its window layouts in the frame after the load
/// completes.
const SETTLE_FRAMES: u32 = 6;

/// The client's starting values for HUD settings (`as.UI.GUIOptions` keys).
const DEFAULT_GUI_OPTIONS: &[(&str, bool)] = &[("GUI_TrackerQuestVisible", true)];

/// How many ticks after the Interface Editor closes to look whether the parts
/// that are switched off are out of sight.
const LOOKS: [u32; 3] = [2, 15, 60];

/// See [`FlashHud::look_for_switched_off`].
#[derive(Default)]
struct SwitchedOff {
    /// The parts that were out of sight before the editor opened.
    hidden: Vec<String>,
    /// The ticks left until each look.
    look_in: Vec<u32>,
}

/// Every kind of map icon a map's filter can hide (`MapUtility.NOTE_TYPE_*`,
/// one bit each, vendor `1 << 0` to exploration missions `1 << 17`): a map
/// icon whose kind's bit is off stays hidden (`MapIcon.ShouldFilterType`).
/// SWTOR starts with every kind shown on the area map and the world map.
const MAP_FILTER_ALL: f64 = ((1u32 << 18) - 1) as f64;
const DEFAULT_MAP_FILTERS: &[&str] = &["GUI_AreaMapFilter", "GUI_WorldMapFilter"];

/// How many off-screen icons the round minimap pins to its rim as arrows
/// (`MapContainer.m_maxNumberOfIconsToGutter`, from the GUI option
/// `GUI_MiniMapGutterIconLimit`). The container starts at 0, which pins
/// none, and neither the game's interface movies, its shipped profiles nor
/// the player's saved settings give the client's own value: 10 is an
/// estimate.
const DEFAULT_MINIMAP_GUTTER_ICONS: f64 = 10.0;

/// What the HUD has done so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Its movies are still loading.
    Loading,
    /// All movies are in; waiting a few frames for the layouts.
    Settling(u32),
    /// The profile is applied and events go straight through.
    Ready,
}

/// Keyboard, text, clipboard, and focus input for the HUD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyInput {
    Down(KeyDescriptor),
    Up(KeyDescriptor),
    Text(char),
    Control(TextControlCode),
    Focus(bool),
}

/// Mouse input for the HUD, in pixels from the HUD's top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mouse {
    Move {
        x: f64,
        y: f64,
    },
    Down {
        x: f64,
        y: f64,
        right: bool,
    },
    Up {
        x: f64,
        y: f64,
        right: bool,
    },
    MiddleDown {
        x: f64,
        y: f64,
    },
    MiddleUp {
        x: f64,
        y: f64,
    },
    /// Wheel lines, up positive.
    Wheel(f64),
    /// The cursor left the HUD's window, or was hidden for mouse look.
    Leave,
}

/// How long after a panel opens or the window resizes the reveal and
/// stretched-text repairs keep running. A panel's content movie loads 240 to
/// 870 ms after it is asked for, so the four 60 Hz ticks this used to be never
/// reached it. The sweep runs every fourth HUD tick to keep the cost near what
/// those four ticks used to be.
const PANEL_FIXUP_PATIENCE: Duration = Duration::from_secs(4);

/// The repairs also run for at least this many ticks, which is 4 seconds of a
/// 30 fps movie. A long stall or a pause would otherwise use up their time, and
/// the text in the bar at the bottom right would stay squeezed.
const PANEL_FIXUP_TICKS: u32 = 120;

/// SWTOR's HUD, playing.
/// The panels that build a window of their own, and the event that opens each.
static PANEL_EVENTS: [(&str, &str); 2] = [
    ("onChangedMissionLogEnabled", "mission log"),
    ("showWorldMap", "world map"),
];

/// Log how long a panel took to reach the screen, once for each ask.
fn log_panel_drawn(open_at: &mut Option<(&'static str, Instant)>) {
    if let Some((label, at)) = open_at.take() {
        eprintln!(
            "SWTOR HUD drew the {label} window {:.0} ms after it was asked for",
            at.elapsed().as_secs_f32() * 1000.0
        );
    }
}

fn panel_label(event: &str) -> Option<&'static str> {
    PANEL_EVENTS
        .iter()
        .find(|(name, _)| *name == event)
        .map(|(_, label)| *label)
}

fn sanitize_scale_factor(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

enum QueuedCommand {
    Invoke(String, Vec<Value>),
    Function(String, Vec<Value>),
    Call(String, String, Vec<Value>),
    Set(String, String, Value),
    OpenCustomMenu(MenuSpec),
    PatchCustomMenu(String, Vec<MenuPatch>),
    SetCustomMenuVisible(String, bool),
    UnmountCustomMenu(String),
}

pub struct FlashHud {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    bridge: Rc<RefCell<Bridge>>,
    game: Arc<GameData>,
    stage: Stage,
    /// Game calls, direct calls, and variable sets made before the HUD was
    /// ready. They run in order once `Stage::Ready` is reached.
    queued: VecDeque<QueuedCommand>,
    /// Options that hold for now, whatever the player's layout says: those of
    /// the host, and the combat style's default preset while it is in use.
    layout_overrides: Vec<game::ProfileOption>,
    /// The ones of them that the host asked for.
    host_overrides: Vec<game::ProfileOption>,
    /// The combat style that the interface has to change to. It waits while the
    /// Interface Editor is open, so that what the player changes there stays
    /// with the preset they opened it on.
    style_next: Option<StyleLayout>,
    /// The player chose another preset for a style, so it has to be looked up
    /// which one the interface shows.
    style_due: bool,
    /// The Interface Editor is open.
    editing: bool,
    /// `OPENHERO_PROFILE` gave the interface for this run, and no combat style
    /// changes it.
    one_interface: bool,
    /// The interface preset to start with in place of the one that was written
    /// down: the one that the movie before this one had.
    starting_preset: Option<String>,
    switched_off: SwitchedOff,
    /// Follows the Interface Editor while it is open.
    editor: editor::Watch,
    /// The HUD scale as the host or the editor set it last.
    global_scale: Option<f64>,
    /// The presets, for the host. It outlives a change of root movie.
    preset_news: SharedPresetNews,
    /// Options the host has not taken yet. It outlives a change of root movie.
    layout_changes: LayoutChanges,
    /// The replies the conversation asks for.
    replies: Option<Replies>,
    /// How often they were looked for, and whether the log has the wheel's parts.
    reply_looks: (u32, bool),
    /// Where they are, for the host. It outlives a change of root movie.
    reply_places: SharedReplyPlaces,
    /// The host draws the [`HOST_DRAWN_WINDOWS`], so the movie must not.
    host_draws_windows: bool,
    /// The sizes the player wants SWTOR's windows at, such as the mission log.
    window_sizes: WindowSizes,
    /// The windows that are open and can be sized, for the host. It outlives a
    /// change of root movie.
    sized_windows: SharedSizedWindows,
    /// The ticks until they are looked for again.
    window_look: u8,
    pending_dialog: Option<(dialog::DialogState, u8)>,
    gpu_blitter: Option<gpu_blit::GpuBlitter>,
    /// Writes the host's live pictures into the movie's bitmaps on the GPU.
    live_blitter: Option<live_image::LiveBlitter>,
    width: u32,
    height: u32,
    scale_factor: f64,
    /// Until when panel-window reveal and stretched-text fixups keep running
    /// after entering `Stage::Ready`, opening a panel, or resizing.
    panel_fixup_until: Option<Instant>,
    /// Ticks left before the next fixup sweep while the fixup is armed.
    panel_fixup_cadence: u8,
    /// The least number of ticks the repairs still run for.
    panel_fixup_ticks: u32,
    /// Ticks counted to look for the holocom's buttons now and then.
    holocom_cadence: u8,
    /// Which panel was last asked to open, and when, so the wait until its
    /// content is there can be logged.
    panel_open_at: Option<(&'static str, Instant)>,
    /// The panel opened for the settle-time warm-up, closed on the next tick.
    warming: Option<&'static str>,
    /// Whether `_root.onCustomFunctionsReady()` has already been invoked.
    custom_functions_ready: bool,
    /// Character select's settings button still has the movie's own handler.
    /// Always false for the other movies.
    select_preferences_due: bool,
    /// The mission tracker was sent missions while it slept and must
    /// rebuild its list once it is awake again.
    tracker_stale: bool,
    /// Since when the dragger waits for the icon it asked the host for
    /// (`cmdDragIconBegin` -> `setDragger`), and the mouse input held back
    /// meanwhile. SWTOR's client answers within the call; here the answer
    /// comes frames later, and a release before it left the icon stuck to
    /// the cursor, so the mouse waits for it (at most [`DRAGGER_WAIT`]).
    awaiting_dragger: Option<Instant>,
    held_mouse: VecDeque<Mouse>,
    /// Where the left button went down, and whether the dragger already
    /// carried an icon then (one picked up by a click).
    left_press: Option<(f64, f64, bool)>,
    /// First `Player` mutex poison error observed on this instance, surfaced to
    /// `HudThread::status().failed`.
    poison_error: Option<String>,
    /// Lowers the quality while the picture keeps changing (RP-01).
    draw_quality: draw_quality::DrawQuality,
    /// Optional physical-pixel damage rect `[x, y, w, h]` for the next render.
    pending_damage_rect: Option<[u32; 4]>,
    /// Forces a full-stage redraw (`set_damage_rect(None)`) after resize,
    /// quality changes, or explicit `request_render`.
    force_full_redraw: bool,
    /// Whether `_root.openheroMenuHost` has preloaded `openhero_widget_manifest.swf`.
    custom_menu_host_preloaded: bool,
    /// Visible custom menu bounding rectangles for lock-free hit-testing (`IN-02`).
    custom_menu_rects: HashMap<String, WindowHitRect>,
}

/// How long held mouse input waits for the host's `setDragger`.
const DRAGGER_WAIT: Duration = Duration::from_millis(400);

static LAST_GAME: Mutex<Option<Arc<GameData>>> = Mutex::new(None);

impl FlashHud {
    /// Start the HUD on its own GPU device, `width` by `height` pixels.
    pub fn new(install: tor_vfs::Install, width: u32, height: u32) -> Result<Self, String> {
        Self::new_with_fonts(install, width, height, None)
    }

    pub fn new_with_fonts(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(GameData::new(install)),
            width,
            height,
            1.0,
            None,
            font_swf,
            None,
            front_end::chosen_root(),
            ClipboardBridge::new(),
        )
    }

    /// Start another of the game's root movies instead of the HUD: the
    /// front end's `bwaui_character_select` (see [`CHARACTER_SELECT_ROOT`]).
    /// It answers the game's calls the way the HUD does.
    pub fn new_root(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
        root: &str,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(GameData::new(install)),
            width,
            height,
            1.0,
            None,
            font_swf,
            None,
            root,
            ClipboardBridge::new(),
        )
    }

    /// [`FlashHud::new_root`] on the host's shared `wgpu` device.
    pub fn new_root_with_shared_gpu(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
        gpu: SharedGpu,
        root: &str,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(GameData::new(install)),
            width,
            height,
            1.0,
            None,
            font_swf,
            Some(gpu),
            root,
            ClipboardBridge::new(),
        )
    }

    /// Another root movie in a process that has started one already (the
    /// game's data is read once and shared): how the front end changes
    /// from character select to the creator or the HUD while it runs.
    pub fn reopen_root(
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
        gpu: Option<SharedGpu>,
        root: &str,
    ) -> Result<Self, String> {
        Self::reopen_root_with_scale(width, height, 1.0, font_swf, gpu, root)
    }

    /// [`FlashHud::reopen_root`] at physical dimensions `(width, height)` and
    /// DPI `scale_factor`.
    pub fn reopen_root_with_scale(
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        gpu: Option<SharedGpu>,
        root: &str,
    ) -> Result<Self, String> {
        Self::new_internal(
            None,
            width,
            height,
            scale_factor,
            None,
            font_swf,
            gpu,
            root,
            ClipboardBridge::new(),
        )
    }

    /// Reopen another root movie reusing an existing `Arc<GameData>`,
    /// `Arc<SwfFontCache>`, and `ClipboardBridge`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reopen_root_with_game(
        game: Arc<GameData>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_cache: Option<Arc<SwfFontCache>>,
        font_swf: Option<Vec<u8>>,
        gpu: Option<SharedGpu>,
        root: &str,
        clipboard: ClipboardBridge,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(game),
            width,
            height,
            scale_factor,
            font_cache,
            font_swf,
            gpu,
            root,
            clipboard,
        )
    }

    /// Start the HUD using an existing `Arc<GameData>`, shared font cache, and
    /// clipboard bridge.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_with_game(
        game: Arc<GameData>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_cache: Option<Arc<SwfFontCache>>,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
        clipboard: ClipboardBridge,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(game),
            width,
            height,
            scale_factor,
            font_cache,
            font_swf,
            shared_gpu,
            front_end::chosen_root(),
            clipboard,
        )
    }

    /// Start the HUD on a host-provided shared `wgpu` device so rendered
    /// frames stay on the GPU with zero CPU readback.
    pub fn new_with_shared_gpu(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
        gpu: SharedGpu,
    ) -> Result<Self, String> {
        Self::new_with_shared_gpu_and_scale(install, width, height, 1.0, font_swf, gpu)
    }

    /// Start the HUD on a host-provided shared `wgpu` device at physical
    /// dimensions `(width, height)` and DPI `scale_factor`.
    pub fn new_with_shared_gpu_and_scale(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        gpu: SharedGpu,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(GameData::new(install)),
            width,
            height,
            scale_factor,
            None,
            font_swf,
            Some(gpu),
            front_end::chosen_root(),
            ClipboardBridge::new(),
        )
    }

    /// Start the HUD on its own GPU device at physical dimensions
    /// `(width, height)` and DPI `scale_factor`.
    pub fn new_with_fonts_and_scale(
        install: tor_vfs::Install,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        Self::new_internal(
            Some(GameData::new(install)),
            width,
            height,
            scale_factor,
            None,
            font_swf,
            None,
            front_end::chosen_root(),
            ClipboardBridge::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_internal(
        game: Option<Arc<GameData>>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_cache: Option<Arc<SwfFontCache>>,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
        root_name: &str,
        clipboard: ClipboardBridge,
    ) -> Result<Self, String> {
        let game = match game {
            Some(g) => {
                if let Ok(mut last) = LAST_GAME.lock() {
                    *last = Some(g.clone());
                }
                g
            }
            None => LAST_GAME
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or("no HUD has started yet to share its game data")?,
        };
        let (width, height) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        let live_blitter = shared_gpu
            .as_ref()
            .map(|gpu| live_image::LiveBlitter::new(gpu.device.clone(), gpu.queue.clone()));
        let (renderer, gpu_blitter) = build_renderer(width, height, shared_gpu, root_name)?;
        Self::on_renderer(
            Box::new(renderer),
            gpu_blitter,
            live_blitter,
            game,
            (width, height, scale_factor),
            font_cache,
            font_swf,
            root_name,
            clipboard,
        )
    }

    /// Start the HUD on a renderer that is there already. A test gives it one
    /// that draws nothing, so it needs no GPU.
    #[allow(clippy::too_many_arguments)]
    fn on_renderer(
        renderer: Box<dyn ruffle_render::backend::RenderBackend>,
        gpu_blitter: Option<gpu_blit::GpuBlitter>,
        live_blitter: Option<live_image::LiveBlitter>,
        game: Arc<GameData>,
        (width, height, scale_factor): (u32, u32, f64),
        font_cache: Option<Arc<SwfFontCache>>,
        font_swf: Option<Vec<u8>>,
        root_name: &str,
        clipboard: ClipboardBridge,
    ) -> Result<Self, String> {
        let scaleform_config = front_end::scaleform_config(root_name);
        game.register_custom_movie(
            manifest_swf::WIDGET_MANIFEST_NAME,
            Arc::new(manifest_swf::build_widget_manifest_swf()),
        );
        let base = movie_folder()?;
        let executor = NullExecutor::new();
        let (local_files, translator, image_provider) = make_player_hooks(&game);
        let navigator = NullNavigatorBackend::with_base_path(&base, &executor)
            .map_err(|e| e.to_string())?
            .with_local_files(local_files);
        let root = game
            .movie(root_name)
            .ok_or_else(|| format!("{root_name} is not in the install"))?;
        let url = format!("file://{}/{root_name}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&root, url, None, None)
            .map_err(|e| format!("{root_name} did not read: {e}"))?;

        let mut bridge_val = Bridge::new(game.clone());
        bridge_val.set_viewport_size(width, height);
        let bridge = Rc::new(RefCell::new(bridge_val));
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let player = PlayerBuilder::new()
            .with_boxed_renderer(renderer)
            .with_navigator(navigator)
            .with_ui(SwtorUiBackend::new(clipboard))
            .with_log(Log(trace_enabled))
            .with_external_interface(Box::new(Game(bridge.clone())))
            .with_fs_commands(Box::new(SwtorFsCommands {
                bridge: bridge.clone(),
                trace: trace_enabled,
            }))
            .with_text_translator(translator)
            .with_image_provider(image_provider)
            .with_scaleform_config(scaleform_config)
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_quality(hud_quality())
            .with_scale_mode(StageScaleMode::NoScale, true)
            .with_align(StageAlign::TOP | StageAlign::LEFT, true)
            .with_autoplay(true)
            .build();
        let mut custom_functions_ready = false;
        {
            let mut guard = player.lock().map_err(|_| "the HUD player is poisoned")?;
            guard.set_window_mode("transparent");
            if let Some(cache) = font_cache.or_else(|| game.swf_font_cache()) {
                let count = guard.register_swf_font_cache(&cache);
                eprintln!("flash hud: registered {count} fonts from shared SwfFontCache");
            } else if let Some(swf_bytes) = font_swf.or_else(|| game.font_library()) {
                match SwfFontCache::from_swf_bytes(&swf_bytes) {
                    Ok(cache) => {
                        let count = guard.register_swf_font_cache(&cache);
                        eprintln!("flash hud: registered {count} fonts from swtor_fonts");
                    }
                    Err(error) => eprintln!("flash hud: swtor_fonts did not load: {error}"),
                }
            }
            guard.mutate_with_update_context(|ctx| {
                ruffle_core::external::install_localize_with_tokens(ctx);
                if ruffle_core::external::bind_root_host_functions(ctx) {
                    custom_functions_ready =
                        ruffle_core::external::invoke_custom_functions_ready(ctx);
                }
            });
        }

        let draw_quality = {
            let mut guard = player.lock().map_err(|_| "the HUD player is poisoned")?;
            draw_quality::DrawQuality::new("SWTOR HUD", &mut guard, gpu_blitter.as_ref())
        };

        Ok(Self {
            player,
            executor,
            bridge,
            game,
            stage: Stage::Loading,
            queued: VecDeque::new(),
            layout_overrides: Vec::new(),
            host_overrides: Vec::new(),
            style_next: None,
            style_due: false,
            editing: false,
            one_interface: false,
            starting_preset: None,
            switched_off: SwitchedOff::default(),
            editor: editor::Watch::default(),
            global_scale: None,
            preset_news: SharedPresetNews::default(),
            layout_changes: LayoutChanges::default(),
            replies: None,
            reply_looks: (0, false),
            reply_places: SharedReplyPlaces::default(),
            host_draws_windows: false,
            window_sizes: WindowSizes::default(),
            sized_windows: SharedSizedWindows::default(),
            window_look: 0,
            pending_dialog: None,
            gpu_blitter,
            live_blitter,
            width,
            height,
            scale_factor,
            awaiting_dragger: None,
            held_mouse: VecDeque::new(),
            left_press: None,
            panel_fixup_until: None,
            panel_fixup_cadence: 0,
            panel_fixup_ticks: 0,
            holocom_cadence: 0,
            panel_open_at: None,
            warming: None,
            custom_functions_ready,
            select_preferences_due: root_name == CHARACTER_SELECT_ROOT,
            tracker_stale: false,
            poison_error: None,
            draw_quality,
            pending_damage_rect: None,
            force_full_redraw: true,
            custom_menu_host_preloaded: false,
            custom_menu_rects: HashMap::new(),
        })
    }
}

fn clamp_damage_rect(rect: [u32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    let [x, y, w, h] = rect;
    if x >= width || y >= height {
        return None;
    }
    let w = w.min(width - x);
    let h = h.min(height - y);
    (w > 0 && h > 0).then_some([x, y, w, h])
}

fn hud_renderer(player: &mut Player) -> Option<&mut WgpuRenderBackend<TextureTarget>> {
    <dyn std::any::Any>::downcast_mut(player.renderer_mut())
}

fn lock_player_slot<'a>(
    player: &'a Arc<Mutex<Player>>,
    poison_error: &mut Option<String>,
) -> Option<std::sync::MutexGuard<'a, Player>> {
    match player.lock() {
        Ok(guard) => Some(guard),
        Err(_) => {
            if poison_error.is_none() {
                *poison_error = Some("FlashHud player mutex poisoned".to_string());
            }
            None
        }
    }
}

pub(crate) fn merge_fallback_window_rects(
    rects: &mut Vec<WindowHitRect>,
    fallback: impl IntoIterator<Item = WindowHitRect>,
) {
    for rect in fallback {
        if !rects.iter().any(|r| r.name == rect.name) {
            rects.push(rect);
        }
    }
}

impl FlashHud {
    /// Returns and clears any `Player` mutex poison error recorded on this HUD.
    pub fn take_poison_error(&mut self) -> Option<String> {
        self.poison_error.take()
    }

    /// Z-ordered (front-to-back) visible top-level window bounding rectangles
    /// in logical stage coordinates, for lock-free host hit-testing.
    pub fn visible_window_rects(&mut self) -> Vec<WindowHitRect> {
        let mut rects = lock_player_slot(&self.player, &mut self.poison_error)
            .map(|mut p| p.visible_window_rects())
            .unwrap_or_default();
        merge_fallback_window_rects(&mut rects, self.custom_menu_rects.values().cloned());
        rects
    }

    /// Mount or update a custom Flash menu. Queued before `Stage::Ready` (`FA-10`).
    pub fn open_custom_menu(&mut self, spec: MenuSpec) {
        if let Err(err) = spec.validate() {
            eprintln!("flash hud: invalid MenuSpec '{}': {err}", spec.id);
            return;
        }
        if self.stage != Stage::Ready {
            self.queued.push_back(QueuedCommand::OpenCustomMenu(spec));
            return;
        }
        self.open_custom_menu_now(spec);
    }

    fn open_custom_menu_now(&mut self, spec: MenuSpec) {
        let menu_id = spec.id.clone();
        let val = spec.to_external_value();
        if !self.custom_menu_host_preloaded {
            let mut ready = false;
            for _ in 0..16 {
                let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
                else {
                    return;
                };
                if player.ensure_custom_menu_host(manifest_swf::WIDGET_MANIFEST_NAME) {
                    ready = true;
                    break;
                }
                drop(player);
                self.executor.run();
                if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
                    player.tick(FloatDuration::from_std(Duration::from_millis(16)));
                }
                self.executor.run();
            }
            if !ready {
                eprintln!(
                    "flash hud: custom menu host manifest preload timed out after 16 ticks; skipping mount of '{menu_id}'"
                );
                return;
            }
            self.custom_menu_host_preloaded = true;
        }
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return;
        };
        match player.mount_custom_menu(val) {
            Ok([x_min, y_min, x_max, y_max]) => {
                self.custom_menu_rects.insert(
                    menu_id.clone(),
                    WindowHitRect {
                        name: menu_id,
                        x_min: f64::from(x_min),
                        y_min: f64::from(y_min),
                        x_max: f64::from(x_max),
                        y_max: f64::from(y_max),
                    },
                );
            }
            Err(err) => {
                eprintln!("flash hud: failed to mount custom menu '{menu_id}': {err}");
            }
        }
    }

    /// Apply incremental widget patches to a mounted custom menu.
    pub fn patch_custom_menu(&mut self, menu_id: &str, patches: Vec<MenuPatch>) {
        if patches.is_empty() {
            return;
        }
        if self.stage != Stage::Ready {
            self.queued
                .push_back(QueuedCommand::PatchCustomMenu(menu_id.to_string(), patches));
            return;
        }
        self.patch_custom_menu_now(menu_id, &patches);
    }

    fn patch_custom_menu_now(&mut self, menu_id: &str, patches: &[MenuPatch]) {
        let val = custom_menu::patches_to_external_value(patches);
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            let _ = player.patch_custom_menu(menu_id, val);
        }
    }

    /// Show or hide a mounted custom menu and update its hit-test rectangle.
    pub fn set_custom_menu_visible(&mut self, menu_id: &str, visible: bool) {
        if self.stage != Stage::Ready {
            self.queued.push_back(QueuedCommand::SetCustomMenuVisible(
                menu_id.to_string(),
                visible,
            ));
            return;
        }
        self.set_custom_menu_visible_now(menu_id, visible);
    }

    fn set_custom_menu_visible_now(&mut self, menu_id: &str, visible: bool) {
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return;
        };
        match (visible, player.set_custom_menu_visible(menu_id, visible)) {
            (true, Some([x_min, y_min, x_max, y_max])) => {
                self.custom_menu_rects.insert(
                    menu_id.to_string(),
                    WindowHitRect {
                        name: menu_id.to_string(),
                        x_min: f64::from(x_min),
                        y_min: f64::from(y_min),
                        x_max: f64::from(x_max),
                        y_max: f64::from(y_max),
                    },
                );
            }
            (false, _) => {
                self.custom_menu_rects.remove(menu_id);
            }
            (true, None) => {}
        }
    }

    /// Unmount and dispose a custom menu and remove its hit-test rectangle.
    pub fn unmount_custom_menu(&mut self, menu_id: &str) {
        if self.stage != Stage::Ready {
            self.queued
                .push_back(QueuedCommand::UnmountCustomMenu(menu_id.to_string()));
            return;
        }
        self.unmount_custom_menu_now(menu_id);
    }

    fn unmount_custom_menu_now(&mut self, menu_id: &str) {
        self.custom_menu_rects.remove(menu_id);
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            let _ = player.unmount_custom_menu(menu_id);
        }
    }

    /// Register a custom `.swf` or `.gfx` movie overlay (`FA-15`).
    pub fn register_custom_movie(&self, name: &str, bytes: Arc<Vec<u8>>) {
        self.game.register_custom_movie(name, bytes);
    }

    /// Unregister a custom movie overlay (`FA-15`).
    pub fn unregister_custom_movie(&self, name: &str) {
        self.game.unregister_custom_movie(name);
    }

    /// Register a custom raw asset overlay (`FA-15`).
    pub fn register_custom_asset(&self, path: &str, bytes: Arc<Vec<u8>>) {
        self.game.register_custom_asset(path, bytes);
    }

    /// Unregister a custom raw asset overlay (`FA-15`).
    pub fn unregister_custom_asset(&self, path: &str) {
        self.game.unregister_custom_asset(path);
    }

    /// Drain pending custom menu events emitted via `cmdOpenHeroCustomEvent` (`BR-01`).
    pub fn drain_custom_menu_events(&mut self) -> Vec<CustomMenuEvent> {
        let events = self.bridge.borrow_mut().drain_custom_menu_events();
        for ev in &events {
            if matches!(ev.kind, CustomMenuEventKind::Close) {
                self.custom_menu_rects.remove(&ev.menu_id);
            }
        }
        events
    }

    /// Returns the active frame's Scaleform multiply tint (`[r, g, b]`) when
    /// `multiply_to_host` is enabled on this `Player`.
    pub fn scaleform_multiply_tint(&self) -> Option<[f32; 3]> {
        self.player.lock().ok()?.scaleform_multiply_tint()
    }

    /// Invoke an `ExternalInterface.addCallback` handler registered by ActionScript.
    pub fn call_external_callback(&mut self, name: &str, args: Vec<Value>) -> Option<Value> {
        lock_player_slot(&self.player, &mut self.poison_error)?.call_external_callback(name, args)
    }

    /// Whether the current mouse position hits a visible Flash HUD element.
    pub fn mouse_hits_stage(&mut self) -> bool {
        lock_player_slot(&self.player, &mut self.poison_error)
            .map(|mut p| p.mouse_hits_stage())
            .unwrap_or(false)
    }

    /// Whether this HUD renders directly on a shared host GPU device.
    pub fn uses_shared_gpu(&self) -> bool {
        self.gpu_blitter.is_some()
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn game(&self) -> &Arc<GameData> {
        &self.game
    }

    /// Keeps the windows the host draws out of the picture.
    fn hide_host_drawn_windows(&mut self) {
        if !self.host_draws_windows {
            return;
        }
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            let changed = player.mutate_with_update_context(|ctx| {
                ruffle_core::external::hide_avm1_layout_windows(ctx, &HOST_DRAWN_WINDOWS)
            });
            if changed {
                player.ask_for_frame();
            }
        }
    }

    /// Run the HUD forward by `dt`.
    pub fn tick(&mut self, dt: Duration) {
        self.executor.run();
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            player.tick(FloatDuration::from_std(dt));
            census::log(&mut player);
        }
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            if self.draw_quality.settle(&mut player) {
                self.force_full_redraw = true;
                self.pending_damage_rect = None;
            }
            self.draw_quality.log();
        }
        self.executor.run();
        self.advance();
        self.hide_host_drawn_windows();
        self.look_for_windows();
        // The host never answered the dragger: the held input goes on.
        if self
            .awaiting_dragger
            .is_some_and(|since| since.elapsed() >= DRAGGER_WAIT)
        {
            self.release_held_mouse();
        }
        if self.tracker_stale && self.stage == Stage::Ready && self.tracker_awake() {
            self.tracker_stale = false;
            self.call(MISSION_TRACKER, "updateList", Vec::new());
        }
        self.look_for_replies();
        self.dress_replies();
    }

    /// Follows the replies on the screen, which take a moment to come up and
    /// may still move while they do.
    fn look_for_replies(&mut self) {
        const LOOK_EVERY: u8 = 5;
        let Some(replies) = &mut self.replies else {
            return;
        };
        if replies.wait > 0 {
            replies.wait -= 1;
            return;
        }
        replies.wait = LOOK_EVERY;
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return;
        };
        let texts = &replies.texts;
        let mut places = player
            .mutate_with_update_context(|ctx| ruffle_core::external::reply_places(ctx, texts));
        // The log says once what the wheel is made of when it is not found.
        self.reply_looks.0 += 1;
        let round = places.as_ref().is_some_and(|p| p.wheel.is_some());
        if self.reply_looks.0 == 8 && !round && !std::mem::replace(&mut self.reply_looks.1, true) {
            let count = texts.len();
            let parts = player
                .mutate_with_update_context(|ctx| ruffle_core::reply_wheel::describe(ctx, count));
            eprintln!(
                "SWTOR HUD replies: no wheel for {count} replies, {places:?}. It is made of:\n{}",
                parts.join("\n")
            );
        }
        drop(player);
        let Ok(mut shared) = self.reply_places.lock() else {
            return;
        };
        if let (Some(places), Some(before)) = (&mut places, &*shared) {
            places.sign = before.sign;
        }
        if *shared != places {
            // They go on moving by hundredths of a pixel for a while.
            if shared.is_none()
                && let Some(places) = &places
            {
                eprintln!("SWTOR HUD replies: {places:?}");
            }
            *shared = places;
        }
    }

    /// Colours the reply that the mouse is on and puts the sign of the light or
    /// the dark side into the middle of the wheel. It comes after everything that
    /// lets the movie change the replies, so that no picture shows them without
    /// this.
    fn dress_replies(&mut self) {
        let Some(replies) = &self.replies else {
            return;
        };
        let pieces: Vec<_> = replies
            .sides
            .iter()
            .map(|side| side.piece_color())
            .collect();
        // Gold stays readable on a dark scene, where red and blue do not.
        let gold = dialog::ForceRewardType::None.color();
        let words = replies.highlight.then_some(gold);
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return;
        };
        let dress = |player: &mut ruffle_core::Player| {
            let dressed = player.mutate_with_update_context(|ctx| {
                ruffle_core::reply_wheel::dress_replies(ctx, &pieces, words)
            });
            if dressed.changed {
                player.ask_for_frame();
            }
            dressed
        };
        let mut dressed = dress(&mut player);
        // A wheel can come up below a mouse that lies still. The gamepad puts the
        // mouse on its reply as soon as the words are there, and SWTOR's buttons
        // do not take it yet then.
        if dressed.missed && player.mouse_in_stage() {
            player.look_below_mouse();
            dressed = dress(&mut player);
        }
        drop(player);
        if let Ok(mut shared) = self.reply_places.lock()
            && let Some(places) = shared.as_mut()
        {
            places.sign = dressed.sign;
        }
    }

    /// Takes what is asked for now, and forgets where the replies before were.
    fn ask_for_replies(&mut self, next: &dialog::DialogState) {
        let choices = if next.active { &next.choices[..] } else { &[] };
        let replies = Replies {
            texts: choices.iter().map(|c| c.text.clone()).collect(),
            sides: choices.iter().map(|c| c.force_reward).collect(),
            highlight: next.reply_highlight,
            wait: 0,
        };
        if let Some(now) = &mut self.replies
            && (&now.texts, &now.sides) == (&replies.texts, &replies.sides)
        {
            now.highlight = replies.highlight;
            return;
        }
        self.replies = (!choices.is_empty()).then_some(replies);
        self.reply_looks.0 = 0;
        if let Ok(mut shared) = self.reply_places.lock() {
            *shared = None;
        }
    }

    /// Whether the mission tracker is awake (`m_loaded`). It sleeps while
    /// it is hidden, as during a conversation.
    fn tracker_awake(&mut self) -> bool {
        self.get(MISSION_TRACKER, "m_loaded").as_deref() == Some("Bool(true)")
    }

    fn advance(&mut self) {
        let pending_vars: Vec<_> = std::mem::take(&mut self.bridge.borrow_mut().pending_var_sets);
        if !pending_vars.is_empty()
            && let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
        {
            player.mutate_with_update_context(|ctx| {
                for (path, val) in pending_vars {
                    ruffle_core::external::set_avm1_variable_path(ctx, &path, val);
                }
            });
        }
        if !self.custom_functions_ready
            && let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
        {
            let mut ready_now = false;
            player.mutate_with_update_context(|ctx| {
                ruffle_core::external::install_localize_with_tokens(ctx);
                if ruffle_core::external::bind_root_host_functions(ctx) {
                    ready_now = ruffle_core::external::invoke_custom_functions_ready(ctx);
                }
            });
            if ready_now {
                self.custom_functions_ready = true;
            }
        }
        // The button opens the host's window from its first click on, as the
        // movie draws nothing before its classes are there.
        if self.select_preferences_due
            && let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
        {
            self.select_preferences_due = !player
                .mutate_with_update_context(ruffle_core::external::install_char_select_preferences);
        }
        self.stage = match self.stage {
            Stage::Loading if self.bridge.borrow().all_loaded() => Stage::Settling(0),
            // One tick is one frame of a 30 fps movie, so this waits five
            // frames for the layouts. It was counted in ticks when the HUD
            // ticked at 62.5 Hz.
            Stage::Settling(n) if n >= SETTLE_FRAMES => {
                self.tell_window_sizes();
                if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
                    let already_ready = self.custom_functions_ready;
                    let mut ready_now = already_ready;
                    player.mutate_with_update_context(|ctx| {
                        ruffle_core::external::install_localize_with_tokens(ctx);
                        ruffle_core::external::install_readable_windows(ctx);
                        if ruffle_core::external::bind_root_host_functions(ctx) && !already_ready {
                            ready_now = ruffle_core::external::invoke_custom_functions_ready(ctx);
                        }
                    });
                    self.custom_functions_ready = ready_now;
                }
                self.start_with_preset();
                self.enable_movable_windows();
                self.hide_empty_party_frames();
                self.send_default_gui_options();
                self.refresh_overrides();
                self.send_layout_overrides(&[]);
                while let Some(cmd) = self.queued.pop_front() {
                    match cmd {
                        QueuedCommand::Invoke(name, args) => self.dispatch(&name, args),
                        QueuedCommand::Function(name, args) => {
                            self.call_now(INVOKE_FUNCTIONS, &name, args);
                        }
                        QueuedCommand::Call(path, method, args) => {
                            self.call_now(&path, &method, args);
                        }
                        QueuedCommand::Set(path, name, value) => {
                            self.set_now(&path, &name, value);
                        }
                        QueuedCommand::OpenCustomMenu(spec) => {
                            self.open_custom_menu_now(spec);
                        }
                        QueuedCommand::PatchCustomMenu(menu_id, patches) => {
                            self.patch_custom_menu_now(&menu_id, &patches);
                        }
                        QueuedCommand::SetCustomMenuVisible(menu_id, visible) => {
                            self.set_custom_menu_visible_now(&menu_id, visible);
                        }
                        QueuedCommand::UnmountCustomMenu(menu_id) => {
                            self.unmount_custom_menu_now(&menu_id);
                        }
                    }
                }
                self.game.clear_startup_caches();
                self.start_panel_fixup();
                Stage::Ready
            }
            Stage::Settling(n) => {
                self.warm_panel(n);
                Stage::Settling(n + 1)
            }
            other => other,
        };
        if self.stage == Stage::Ready {
            // The holocom's buttons arrive with `bwaui_holocall` whenever the
            // game wakes it; bound to its own click handler once each.
            self.holocom_cadence = self.holocom_cadence.wrapping_add(1);
            if self.holocom_cadence.is_multiple_of(15)
                && let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
            {
                let bound =
                    player.mutate_with_update_context(ruffle_core::external::bind_holocom_buttons);
                if bound > 0 {
                    eprintln!("SWTOR HUD holocom: {bound} call button(s) ready");
                }
            }
            // For a stretch of time rather than for a number of ticks: the
            // HUD now ticks at the movie's own 30 fps, where four ticks would
            // be 133 ms instead of the 64 ms they were.
            if let Some(until) = self.panel_fixup_until {
                if Instant::now() < until || self.panel_fixup_ticks > 0 {
                    self.panel_fixup_ticks = self.panel_fixup_ticks.saturating_sub(1);
                    // One sweep every fourth HUD tick, so the longer wait costs
                    // about what four 16 ms ticks used to.
                    let sweep = if self.panel_fixup_cadence == 0 {
                        self.panel_fixup_cadence = 3;
                        true
                    } else {
                        self.panel_fixup_cadence -= 1;
                        false
                    };
                    if sweep
                        && let Some(mut player) =
                            lock_player_slot(&self.player, &mut self.poison_error)
                    {
                        // The walk reports how many windows it just filled, so
                        // the wait from asking for a panel to having its
                        // content is logged rather than guessed.
                        let filled = player.mutate_with_update_context(|context| {
                            let filled =
                                ruffle_core::external::reveal_loaded_panel_windows(context);
                            ruffle_core::external::fix_stretched_edit_texts(context);
                            filled
                        });
                        if filled > 0 {
                            // A window that just filled can start a nested panel
                            // loading, so give the sweep another stretch of time.
                            self.panel_fixup_until = Some(Instant::now() + PANEL_FIXUP_PATIENCE);
                            self.panel_fixup_ticks = PANEL_FIXUP_TICKS;
                            if let Some((label, at)) = self.panel_open_at.take() {
                                eprintln!(
                                    "SWTOR HUD filled the {label} window {:.0} ms after it was asked for",
                                    at.elapsed().as_secs_f32() * 1000.0
                                );
                            }
                        }
                    }
                } else {
                    self.panel_fixup_until = None;
                    self.panel_fixup_cadence = 0;
                }
            }
            self.echo_gui_options();
            let pending_hud_opts: Vec<_> =
                std::mem::take(&mut self.bridge.borrow_mut().pending_hud_options);
            if !pending_hud_opts.is_empty() {
                self.dispatch("onChangedGUIOptions", vec![Value::List(pending_hud_opts)]);
            }
            self.follow_editor();
            self.follow_presets();
            self.follow_style();
            self.look_for_switched_off();
        }
        if let Some((state, wait)) = self.pending_dialog.take() {
            if wait == 0 {
                let empty = dialog::DialogState {
                    active: true,
                    cnv_type: effective_conversation_type(&state),
                    ..dialog::DialogState::default()
                };
                self.apply_dialog(&empty, &state);
            } else {
                self.pending_dialog = Some((state, wait - 1));
            }
        }
    }

    /// Tells the movie of the options that it has set itself, as SWTOR does.
    fn echo_gui_options(&mut self) {
        let pending_opts: Vec<_> =
            std::mem::take(&mut self.bridge.borrow_mut().pending_gui_options);
        for (bucket, opt, val) in pending_opts {
            // Kept with the layout, and used once the override ends.
            let held = |o: &game::ProfileOption| o.bucket == bucket && o.option == opt;
            if self.layout_overrides.iter().any(held) {
                continue;
            }
            self.record_layout_change(&bucket, &opt, &val);
            if (bucket.as_str(), opt.as_str()) == SCALE
                && let Value::Number(scale) = val
            {
                self.global_scale = Some(scale);
                self.tell_presets(Some(scale));
            }
            self.call(
                PROFILE_MANAGER,
                "handleGUIOptionChange",
                vec![
                    Value::String(bucket),
                    Value::String(opt),
                    val,
                    Value::Bool(false),
                ],
            );
        }
    }

    /// Replay a shipped GUI profile (with version migrations), as the game's
    /// `loadGUIProfile` does.
    pub fn apply_profile(&mut self, name: &str) {
        self.apply_shipped(name);
        self.announce_preset(name);
    }

    fn apply_shipped(&mut self, name: &str) {
        self.bridge.borrow_mut().profile_edits.clear();
        if let Some(xml) = self.game.profile_raw(name) {
            self.apply_profile_xml(&xml);
        } else {
            self.apply_profile_options(self.game.profile(name));
        }
    }

    /// Tells the movie which preset is in use. Its editor shows the name, and
    /// its X goes back to that preset.
    fn announce_preset(&mut self, name: &str) {
        self.dispatch(
            "onChangedGUIProfileName",
            vec![Value::String(name.to_string())],
        );
        if let Ok(mut player) = self.player.lock() {
            player.mutate_with_update_context(|ctx| {
                ruffle_core::external::set_current_gui_profile_name(ctx, name);
            });
        }
    }

    /// Gives the interface everything that a preset holds. `false` when there
    /// is no such preset.
    fn apply_preset(&mut self, name: &str) -> bool {
        let found = self.bridge.borrow().presets.find(name);
        let file = match found {
            Some(Preset::Own(file) | Preset::Client(file)) => file,
            Some(Preset::Shipped(file)) => {
                self.apply_shipped(&file);
                self.keep_scale("");
                return true;
            }
            None if self.game.profile_raw(name).is_some() => {
                self.apply_shipped(name);
                self.keep_scale("");
                return true;
            }
            None => return false,
        };
        match std::fs::read_to_string(&file) {
            Ok(xml) => {
                self.apply_shipped(presets::DEFAULT);
                self.apply_profile_xml(&xml);
                self.keep_scale(&xml);
                true
            }
            Err(error) => {
                eprintln!("SWTOR HUD interface preset: {name} cannot be read: {error}");
                false
            }
        }
    }

    /// A preset has the HUD scale that was in force when it was saved. Those
    /// from before OpenHero saved it, and SWTOR's own, all say 100%, which says
    /// nothing about this screen. The scale stays as it is with them.
    fn keep_scale(&mut self, xml: &str) {
        let scale = self
            .preset_scale()
            .filter(|scale| xml.contains(presets::HAS_SCALE) || (scale - 1.0).abs() > 1e-4);
        if let Some(scale) = scale.or(self.global_scale) {
            self.set_global_scale(scale);
        }
    }

    /// The HUD scale that the options have now, within what the setting allows.
    fn preset_scale(&self) -> Option<f64> {
        let key = (SCALE.0.to_string(), SCALE.1.to_string());
        let bridge = self.bridge.borrow();
        let scale: f64 = bridge.profile_edits.get(&key)?.parse().ok()?;
        scale.is_finite().then(|| scale.clamp(0.5, 1.5))
    }

    /// Begins with the preset that was in use last, at the host's HUD scale.
    fn start_with_preset(&mut self) {
        let scale = self.global_scale;
        if let Ok(file) = std::env::var("OPENHERO_PROFILE")
            && let Ok(xml) = std::fs::read_to_string(&file)
        {
            self.apply_shipped(presets::DEFAULT);
            self.apply_profile_xml(&xml);
            self.announce_preset(presets::DEFAULT);
            self.one_interface = true;
        } else {
            let mut target = {
                let bridge = self.bridge.borrow();
                bridge.presets.bring_back();
                bridge.presets.of_style(&bridge.style.key)
            };
            if let Some(name) = self.starting_preset.take() {
                target.name = name;
            }
            self.show_preset(target);
        }
        if let Some(scale) = scale {
            self.set_global_scale(scale);
        }
        self.bridge.borrow_mut().forget_wanted_preset();
        self.tell_presets(None);
    }

    /// Loads the preset that a combat style shows, or SWTOR's default one if it
    /// cannot be read. This is no choice of the player's, so the names that are
    /// written down stay as they are.
    fn show_preset(&mut self, mut target: style_presets::Target) {
        if !self.apply_preset(&target.name) {
            self.apply_shipped(presets::DEFAULT);
            target.name = presets::DEFAULT.to_string();
        }
        let name = target.name.clone();
        eprintln!("SWTOR HUD interface preset: shows {name}");
        {
            let mut bridge = self.bridge.borrow_mut();
            if target.slot == style_presets::SHARED {
                bridge.presets.note_start(&name);
            }
            bridge.show_preset(target);
        }
        self.announce_preset(&name);
    }

    /// Loads the preset that the player chose, by the name that SWTOR or the
    /// player gave it. It is the one in use from then on, for the combat style
    /// being played if that has a preset of its own, and otherwise for all
    /// styles without one.
    pub fn load_preset(&mut self, name: &str) {
        let before = self.global_scale;
        let name = presets::tidy(name);
        if self.bridge.borrow().is_style_default(&name) {
            self.choose_style_default();
            return;
        }
        if !self.apply_preset(&name) {
            return;
        }
        eprintln!("SWTOR HUD interface preset: {name} loaded");
        // The movie knows SWTOR's own by the names of their files.
        let name = match self.bridge.borrow().presets.find(&name) {
            Some(Preset::Shipped(file)) => file,
            _ => name,
        };
        self.bridge.borrow_mut().use_preset(&name);
        self.announce_preset(&name);
        self.refresh_overrides();
        self.tell_presets(self.global_scale.filter(|now| Some(*now) != before));
    }

    /// Changes to another combat style, or to another default preset of the
    /// same style. It happens at once, or after the Interface Editor closes.
    pub fn set_style(&mut self, style: StyleLayout) {
        if self.stage != Stage::Ready {
            let mut bridge = self.bridge.borrow_mut();
            // The first style comes while the HUD loads, which then starts with
            // that style's preset.
            if bridge.style.key.is_empty() || bridge.style.key == style.key {
                bridge.style = style;
                self.style_next = None;
                return;
            }
        }
        self.style_next = Some(style);
        self.follow_style();
    }

    /// Gives a combat style this preset, or none of its own. Without a style,
    /// the preset is the one that all styles without one of their own share.
    /// The names that SWTOR or the player gave the presets are right for it.
    pub fn choose_preset(&mut self, style: Option<&str>, name: Option<&str>) {
        {
            let mut bridge = self.bridge.borrow_mut();
            let found = name.and_then(|name| bridge.presets.movie_name(name));
            if name.is_some() && found.is_none() {
                return;
            }
            match (style, found) {
                (Some(style), found) => bridge.presets.styles.choose(style, found.as_deref()),
                (None, Some(name)) => bridge.presets.choose_shared(&name),
                (None, None) => return,
            }
            bridge.presets_changed = true;
        }
        if self.stage == Stage::Ready {
            self.style_due = true;
            self.follow_style();
        } else {
            self.starting_preset = None;
        }
    }

    /// Shows the preset of the combat style being played, when the style or the
    /// player's choice has changed. Nothing happens while the player edits the
    /// interface, or while the movie waits for an answer about a preset.
    pub(crate) fn follow_style(&mut self) {
        let due = self.style_next.is_some() || self.style_due;
        if !due || self.stage != Stage::Ready || self.editing || self.bridge.borrow().step_is_due()
        {
            return;
        }
        self.style_due = false;
        // What the movie has changed until now belongs to the preset in use.
        self.echo_gui_options();
        let style = self.style_next.take();
        self.show_style(style);
    }

    /// Shows the preset of `style`, or of the style being played.
    fn show_style(&mut self, style: Option<StyleLayout>) {
        let before = self.global_scale;
        let (target, left, first, same) = {
            let mut bridge = self.bridge.borrow_mut();
            let first = bridge.style.key.is_empty();
            if let Some(style) = style {
                bridge.style = style;
            }
            let target = bridge.presets.of_style(&bridge.style.key);
            let left = (target.slot != bridge.slot).then(|| bridge.slot.clone());
            let used = bridge.presets.find(&bridge.preset.name);
            let same = bridge.presets.find(&target.name) == used;
            (target, left, first, same)
        };
        if !self.one_interface {
            let slot = target.slot.clone();
            // Each place keeps its own HUD scale. The scale that the HUD started
            // with belongs to the style that was saved with it, and that is the
            // first one the host names.
            if let (Some(left), false) = (&left, first) {
                let mut bridge = self.bridge.borrow_mut();
                bridge.presets.styles.note_scale(left, before);
            }
            if same {
                let mut bridge = self.bridge.borrow_mut();
                bridge.slot.clone_from(&slot);
            } else {
                self.show_preset(target);
            }
            let noted = self.bridge.borrow().presets.styles.scale(&slot);
            let scale = if first {
                before
            } else {
                noted.filter(|_| left.is_some())
            };
            if let Some(scale) = scale
                && self.global_scale != Some(scale)
            {
                self.set_global_scale(scale);
            }
        }
        // The style's default preset is laid over the shared one, also when the
        // editor is open and goes on with it.
        let editing = std::mem::take(&mut self.editing);
        self.refresh_overrides();
        self.editing = editing;
        if editing {
            self.edit_style_default();
        }
        self.bridge.borrow_mut().forget_wanted_preset();
        self.tell_presets(self.global_scale.filter(|now| Some(*now) != before));
    }

    /// The player chose the default preset of the style being played.
    fn choose_style_default(&mut self) {
        {
            let mut bridge = self.bridge.borrow_mut();
            let style = bridge.style.key.clone();
            bridge.presets.styles.choose(&style, None);
            // The shared preset is loaded even if it was the style's own. What
            // was changed in it and not saved is given up, as with any other.
            bridge.preset.name.clear();
        }
        self.show_style(None);
    }

    /// The Interface Editor opens on the style's default preset.
    fn edit_style_default(&mut self) {
        let name = self.bridge.borrow_mut().edit_style_default();
        self.refresh_overrides();
        if let Some(name) = name {
            self.announce_preset(&name);
            self.bridge.borrow_mut().forget_wanted_preset();
        }
    }

    /// The Interface Editor is closed, and what was changed in it is saved or
    /// given up.
    fn after_editor(&mut self) {
        if !std::mem::take(&mut self.editing) {
            return;
        }
        let back = self.bridge.borrow_mut().end_style_default();
        if let Some(name) = back {
            // The host can have changed the scale in the meantime.
            if let Some(scale) = self.global_scale {
                self.bridge
                    .borrow_mut()
                    .set_by_host(SCALE.0, SCALE.1, format!("{scale}"));
            }
            self.announce_preset(&name);
            self.bridge.borrow_mut().forget_wanted_preset();
        }
        self.refresh_overrides();
    }

    /// The preset in use, for the movie that follows this one. The combat style
    /// says which one it is if the player is editing that style's default.
    pub(crate) fn preset_in_use(&self) -> Option<String> {
        if self.stage != Stage::Ready {
            return self.starting_preset.clone();
        }
        let bridge = self.bridge.borrow();
        (!bridge.is_style_default(&bridge.preset.name)).then(|| bridge.preset.name.clone())
    }

    /// Goes back to the preset in use, as it was when it was saved or loaded.
    fn go_back_to_preset(&mut self) {
        let presets::InUse { name, options } = self.bridge.borrow().preset.clone();
        eprintln!("SWTOR HUD interface preset: back to {name} as it was saved or loaded");
        let before = self.global_scale;
        self.bridge.borrow_mut().profile_edits.clear();
        self.apply_profile_options(presets::typed(&options));
        self.global_scale = self.preset_scale().or(before);
        self.announce_preset(&name);
        self.tell_presets(self.global_scale.filter(|now| Some(*now) != before));
    }

    /// Tells the host when the player closed the Interface Editor with its X,
    /// and closes what is still open from it.
    fn follow_editor(&mut self) {
        if self.editor.is_over() {
            return;
        }
        let place = lock_player_slot(&self.player, &mut self.poison_error)
            .map(|mut player| player.mutate_with_update_context(|ctx| editor::place(ctx)));
        let there = match place {
            Some(editor::Place::OnScreen) | None => true,
            // It is still open when the whole HUD is out of sight, as in a
            // conversation.
            Some(editor::Place::Hidden) => self.shown_parts().is_empty(),
            Some(editor::Place::Gone) => false,
        };
        let said = self.bridge.borrow().was_closed_by_x();
        let mut watch = std::mem::take(&mut self.editor);
        let act = watch.tick(said, there, || self.open_windows());
        self.editor = watch;
        match act {
            None => {}
            Some(editor::Act::MovieSaidIt) => {
                eprintln!("SWTOR HUD interface editor: closed with its X");
            }
            Some(editor::Act::TellHost) => {
                eprintln!(
                    "SWTOR HUD interface editor: closed with its X, which the movie did not say"
                );
                self.bridge.borrow_mut().answer("cmdEditWindowClosed", &[]);
            }
            Some(editor::Act::Close(window)) => {
                eprintln!(
                    "SWTOR HUD interface editor: {} is still open after the X and gets closed",
                    window.id
                );
                if window.kind == OpenKind::ContextMenu {
                    self.call(open_windows::MENU_MANAGER, "clearContextMenu", Vec::new());
                } else {
                    self.invoke_function("onHandleGUICancel", Vec::new());
                }
            }
        }
    }

    /// Does what the movie's editor wants with the presets.
    fn follow_presets(&mut self) {
        let closed = self.bridge.borrow().was_closed_by_x();
        if closed {
            self.switched_off.look_in = LOOKS.to_vec();
        }
        let step = self.bridge.borrow_mut().preset_step();
        if let Some(step) = step {
            match step {
                Step::Load(name) => self.load_preset(&name),
                Step::Back => self.go_back_to_preset(),
                Step::Saved => {
                    let name = self.bridge.borrow().preset.name.clone();
                    self.announce_preset(&name);
                    self.refresh_overrides();
                }
                Step::StyleDefault => self.choose_style_default(),
                Step::OwnIsGone => {
                    // The one that stands in for it is loaded even if it has the
                    // same name.
                    self.bridge.borrow_mut().preset.name.clear();
                    self.show_style(None);
                }
            }
            self.bridge.borrow_mut().forget_wanted_preset();
        }
        if closed {
            self.after_editor();
        }
        if self.bridge.borrow().presets_changed {
            self.tell_presets(None);
        }
    }

    /// The parts of the HUD that the interface as it is now has switched off.
    fn switched_off_parts(&self) -> Vec<String> {
        let held = |part: &str| {
            self.layout_overrides
                .iter()
                .any(|o| o.bucket == part && o.option == "enabled")
        };
        // The combat style's default preset switches parts off as any other
        // preset does.
        let held_off = self
            .layout_overrides
            .iter()
            .filter(|o| o.option == "enabled" && o.value == OptionValue::Bool(false))
            .map(|o| o.bucket.clone());
        self.bridge
            .borrow()
            .profile_edits
            .iter()
            .filter(|((part, option), value)| {
                option == "enabled" && *value == "false" && !held(part)
            })
            .map(|((part, _), _)| part.clone())
            .chain(held_off)
            .collect()
    }

    fn shown_parts(&mut self) -> Vec<String> {
        lock_player_slot(&self.player, &mut self.poison_error)
            .map_or_else(Vec::new, |mut player| {
                player.mutate_with_update_context(ruffle_core::hud_parts::shown_hud_parts)
            })
    }

    /// The Interface Editor opens and shows every part. Notes those that are
    /// switched off and out of sight until then.
    fn note_switched_off(&mut self) {
        let shown = self.shown_parts();
        self.switched_off.hidden = self
            .switched_off_parts()
            .into_iter()
            .filter(|part| !shown.contains(part))
            .collect();
        self.switched_off.look_in.clear();
    }

    /// Some parts, such as the overlay map (`HudWorldMap`), stayed in sight
    /// after the editor closed, although the player's preset has them switched
    /// off. The movie is told again to switch those off.
    fn look_for_switched_off(&mut self) {
        let mut due = false;
        self.switched_off.look_in.retain_mut(|ticks| {
            *ticks -= 1;
            due |= *ticks == 0;
            *ticks > 0
        });
        if !due {
            return;
        }
        let off = self.switched_off_parts();
        let hidden = self.switched_off.hidden.clone();
        let mut back = self.shown_parts();
        back.retain(|part| off.contains(part) && hidden.contains(part));
        if back.is_empty() {
            return;
        }
        eprintln!("SWTOR HUD interface preset: {back:?} came back though switched off");
        for part in &back {
            // It may count as switched off already, and then only a change does
            // something.
            for on in [true, false] {
                self.change_gui_option(part.clone(), "enabled".to_string(), Value::Bool(on));
            }
        }
        let mut left = self.shown_parts();
        left.retain(|part| back.contains(part));
        if !left.is_empty() {
            eprintln!("SWTOR HUD interface preset: {left:?} taken out of sight");
            if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
                player.mutate_with_update_context(|context| {
                    ruffle_core::hud_parts::hide_hud_parts(context, &left);
                });
            }
        }
    }

    /// Tells the host which presets there are and which one is in use, and the
    /// HUD scale if that came from one of them or from the editor.
    fn tell_presets(&mut self, scale: Option<f64>) {
        let mut told = {
            let mut bridge = self.bridge.borrow_mut();
            bridge.presets_changed = false;
            let (names, used) = bridge.presets.choices(&bridge.preset.name);
            let (_, shared) = bridge.presets.choices(&bridge.presets.to_start_with());
            PresetNews {
                names,
                used,
                scale,
                shared,
                of_styles: bridge.presets.shown_choices(),
                own: bridge.slot != style_presets::SHARED,
                main_bars_off: bridge.is_off("QuickBar1") && bridge.is_off("QuickBar2"),
            }
        };
        if let Ok(mut news) = self.preset_news.lock() {
            // One that the host has not taken yet can still say something of the
            // scale.
            told.scale = scale.or_else(|| news.as_ref()?.scale);
            *news = Some(told);
        }
    }

    /// Push conversation state changes into SWTOR's `ConversationState`,
    /// `ConversationSubtitles`, and `ConversationResponse` movies.
    pub fn apply_dialog(&mut self, prev: &dialog::DialogState, next: &dialog::DialogState) {
        self.bridge.borrow_mut().in_conversation = next.active;
        self.ask_for_replies(next);
        if let Some(options) = dialog::sign_options(prev, next) {
            self.invoke("onChangedGUIOptions", vec![options]);
        }
        let prev_type = effective_conversation_type(prev);
        let next_type = effective_conversation_type(next);
        if next.active && (!prev.active || prev_type != next_type) {
            self.invoke(
                "onConversationStart",
                vec![Value::Number(f64::from(next_type as u8))],
            );
            // ConversationSubtitles / ConversationResponse /
            // ExpandedConversationResponses load their SWFs on state entry;
            // replay once they are awake.
            self.pending_dialog = Some((next.clone(), 4));
            return;
        } else if !next.active && prev.active {
            self.pending_dialog = None;
            if let Ok(mut player) = self.player.lock() {
                player.mutate_with_update_context(|ctx| {
                    ruffle_core::external::set_conversation_response_visible(ctx, false);
                });
            }
            self.invoke("onConversationSubtitleHide", vec![]);
            self.invoke("onConversationEnd", vec![]);
            return;
        }
        if self.pending_dialog.is_some() {
            self.pending_dialog = Some((next.clone(), 1));
            return;
        }
        if !next.active {
            return;
        }

        if prev.subtitle_color != next.subtitle_color || !prev.active {
            self.invoke_function(
                "onConversationSubtitleColorChange",
                vec![Value::String(next.subtitle_color.clone())],
            );
        }
        if prev.subtitle_bg_color != next.subtitle_bg_color || !prev.active {
            self.invoke_function(
                "onConversationSubtitleBackgroundColorChange",
                vec![Value::String(next.subtitle_bg_color.clone())],
            );
        }
        if (prev.subtitle_bg_alpha - next.subtitle_bg_alpha).abs() > 0.001 || !prev.active {
            self.invoke_function(
                "onConversationAlphaBackgroundChange",
                vec![Value::Number(next.subtitle_bg_alpha)],
            );
        }

        if !prev.active || prev.speaker != next.speaker || prev.subtitle != next.subtitle {
            if next.subtitle.is_empty() && next.speaker.is_empty() {
                self.invoke("onConversationSubtitleHide", vec![]);
            } else {
                self.invoke(
                    "onConversationSubtitleShow",
                    vec![
                        Value::String(next.speaker.clone()),
                        Value::String(next.subtitle.clone()),
                    ],
                );
            }
        }

        if !prev.active || prev.status != next.status || prev.player_id != next.player_id {
            self.invoke(
                "onConversationUpdateMemberPortraits",
                vec![
                    Value::Number(next.player_id),
                    Value::Number(f64::from(next.status as u8)),
                ],
            );
        }

        if !prev.active
            || prev.node_id != next.node_id
            || prev.choices != next.choices
            || prev.send_immediately != next.send_immediately
            // The movie puts the signs in when it writes the replies.
            || prev.reply_signs != next.reply_signs
        {
            if let Some(args) =
                dialog::build_choices_args(next.node_id, &next.choices, next.send_immediately)
            {
                let count = next.choices.len().max(2);
                let (show_wheel, wheels_to_hide) = conversation_wheel_plan(count, next.cnv_type);
                if show_wheel && let Ok(mut player) = self.player.lock() {
                    player.mutate_with_update_context(|ctx| {
                        ruffle_core::external::set_conversation_response_visible(ctx, true);
                    });
                }
                self.invoke("onConversationChoicesShow", args);
                // The movie keeps a two-reply and a three-reply wheel, and a
                // wheel only hides itself when its own button is released:
                // after a reply picked by key, or when switching to the
                // expanded response list (> 3 choices), hide unused wheels.
                // Hiding the outer ConversationResponse clip *after*
                // onConversationChoicesShow guarantees it cannot re-show over
                // ExpandedConversationResponses.
                if let Ok(mut player) = self.player.lock() {
                    player.mutate_with_update_context(|ctx| {
                        if !show_wheel {
                            ruffle_core::external::set_conversation_response_visible(ctx, false);
                        }
                        for &wheel_count in wheels_to_hide {
                            ruffle_core::external::hide_unused_conversation_wheel(ctx, wheel_count);
                        }
                    });
                }
                if next.timer_seconds > 0.0 {
                    self.invoke(
                        "onConversationChoicesStartTimer",
                        vec![
                            Value::Number(next.node_id as f64),
                            Value::Number(next.timer_seconds),
                        ],
                    );
                }
            } else if let Ok(mut player) = self.player.lock() {
                player.mutate_with_update_context(|ctx| {
                    ruffle_core::external::set_conversation_response_visible(ctx, false);
                });
            }
        }
    }

    /// Replay a saved GUI profile XML string, applying any version migrations
    /// from `/resources/gfx/profiles/gui_profile_versions.xml`.
    pub fn apply_profile_xml(&mut self, xml: &str) {
        let version = game::parse_profile_version_number(xml);
        let mut options = game::parse_profile(xml);
        let migrations = self.game.profile_versions();
        if !migrations.is_empty() {
            game::migrate_profile_options(version, &mut options, &migrations);
        }
        self.apply_profile_options(options);
    }

    /// Update the HUD's `GlobalScale` option (`1.0` = 100%). The preset in use
    /// is saved with it.
    pub fn set_global_scale(&mut self, scale: f64) {
        self.global_scale = Some(scale);
        self.bridge
            .borrow_mut()
            .set_by_host(SCALE.0, SCALE.1, format!("{scale}"));
        self.change_gui_option(
            "Global".to_string(),
            "GlobalScale".to_string(),
            Value::Number(scale),
        );
    }

    /// Sets the sizes SWTOR's windows are drawn at. None of them grows past the
    /// edge of the screen.
    pub fn set_window_sizes(&mut self, sizes: WindowSizes) {
        if self.window_sizes == sizes {
            return;
        }
        self.window_sizes = sizes;
        if self.stage != Stage::Ready {
            return;
        }
        self.tell_window_sizes();
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            player.mutate_with_update_context(ruffle_core::window_sizes::lay_out_again);
        }
        self.window_look = 0;
    }

    /// Gives the player the sizes, which it looks up as SWTOR lays a window out.
    fn tell_window_sizes(&mut self) {
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            let config = ScaleformConfig {
                window_sizes: self.window_sizes.clone(),
                ..player.scaleform_config().clone()
            };
            player.set_scaleform_config(config);
        }
    }

    /// Finds the open windows and their close buttons for the host. While one is
    /// open they are looked for at every tick, because the player can drag it.
    fn look_for_windows(&mut self) {
        const LOOK_EVERY: u8 = 5;
        if self.stage != Stage::Ready {
            return;
        }
        if self.window_look > 0 {
            self.window_look -= 1;
            return;
        }
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return;
        };
        let now = player.mutate_with_update_context(ruffle_core::window_sizes::sized_windows);
        drop(player);
        if now.is_empty() {
            self.window_look = LOOK_EVERY;
        }
        let Ok(mut shared) = self.sized_windows.lock() else {
            return;
        };
        if **shared == now {
            return;
        }
        for window in &now {
            if !shared.iter().any(|was| was.name == window.name) {
                eprintln!(
                    "SWTOR HUD window {} is open at {:.0}% and can have up to {:.0}%",
                    window.name,
                    window.now * 100.0,
                    window.most * 100.0
                );
            }
        }
        *shared = Arc::new(now);
    }

    /// Update the OpenHero option values shown in `PreferencesWindow`.
    ///
    /// Graphics options whose records changed are also pushed to the window
    /// with the `refreshOption` invoke, so an open page shows the new values
    /// at once (a quality preset changes several). The window echoes each
    /// changed value back as `cmdOptionPreChangeCallback`; the host's
    /// handlers ignore values that match what it already has.
    pub fn set_options(&mut self, options: OpenHeroOptions) {
        let old = options::graphics_records(&self.bridge.borrow().options);
        let new = options::graphics_records(&options);
        self.bridge.borrow_mut().options = options;
        let mut changed = Vec::new();
        for (i, record) in new.into_iter().enumerate() {
            if old.get(i) != Some(&record) {
                changed.extend(record);
            }
        }
        if !changed.is_empty() {
            if self.stage == Stage::Ready {
                self.dispatch("refreshOption", changed);
            } else {
                self.queued
                    .push_back(QueuedCommand::Invoke("refreshOption".to_string(), changed));
            }
        }
    }

    /// Read `PreferencesWindow` tab/page and `mc_scrollListMask` bounds.
    pub fn prefs_dock_state(&mut self) -> PrefsDockState {
        let Ok(mut player) = self.player.lock() else {
            return PrefsDockState::default();
        };
        player.mutate_with_update_context(ruffle_core::external::prefs_dock_state)
    }

    /// Walk the visible Flash display tree and return interactive buttons,
    /// text fields, and top-level window containers with their screen bounds.
    pub fn inspect_ui(&mut self, filter: Option<&str>) -> Vec<UiElement> {
        use ruffle_core::display_object::{
            BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
        };
        let Ok(mut player) = self.player.lock() else {
            return Vec::new();
        };
        let needle = filter
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let mut out = Vec::new();
        player.mutate_with_update_context(|ctx| {
            fn walk<'gc>(
                ctx: &mut ruffle_core::context::UpdateContext<'gc>,
                d: DisplayObject<'gc>,
                depth: usize,
                prefix: &str,
                needle: Option<&str>,
                out: &mut Vec<UiElement>,
            ) {
                if out.len() >= 200 || depth > 14 || !d.visible() {
                    return;
                }
                let name = d.name().map(|n| n.to_string()).unwrap_or_default();
                let path = if prefix.is_empty() {
                    name.clone()
                } else if name.is_empty() {
                    prefix.to_string()
                } else {
                    format!("{prefix}.{name}")
                };
                let b = d.world_bounds(BoundsMode::Engine);
                let x = b.x_min.to_pixels();
                let y = b.y_min.to_pixels();
                let width = (b.x_max - b.x_min).to_pixels().max(0.0);
                let height = (b.y_max - b.y_min).to_pixels().max(0.0);

                let text = d
                    .as_edit_text()
                    .map(|et| et.text().to_string())
                    .filter(|t| !t.trim().is_empty());
                let clickable = d.as_movie_clip().is_some_and(|m| {
                    m.is_button_mode(ctx) || m.has_press_handler(ctx) || m.forced_button_mode()
                }) || d.as_avm1_button().is_some();

                let keep_kind = if clickable {
                    Some("button")
                } else if text.is_some() {
                    Some("text")
                } else if depth <= 3 && !name.is_empty() && width >= 20.0 && height >= 20.0 {
                    Some("window")
                } else {
                    None
                };

                if let Some(kind) = keep_kind
                    && width > 0.0
                    && height > 0.0
                {
                    let matches = match needle {
                        None => true,
                        Some(q) => {
                            path.to_ascii_lowercase().contains(q)
                                || name.to_ascii_lowercase().contains(q)
                                || text
                                    .as_deref()
                                    .is_some_and(|t| t.to_ascii_lowercase().contains(q))
                        }
                    };
                    if matches {
                        let m = d.local_to_global_matrix();
                        let scale = f64::from(m.a).hypot(f64::from(m.b));
                        out.push(UiElement {
                            path: path.clone(),
                            name,
                            kind: kind.to_string(),
                            text,
                            clickable,
                            x,
                            y,
                            width,
                            height,
                            scale,
                        });
                    }
                }
                if let Some(c) = d.as_container() {
                    for ch in c.iter_render_list() {
                        walk(ctx, ch, depth + 1, &path, needle, out);
                        if out.len() >= 200 {
                            break;
                        }
                    }
                }
            }
            walk(ctx, ctx.stage.into(), 0, "", needle.as_deref(), &mut out);
        });
        out
    }

    /// Apply `config` to `as.Menubar` (hiding disabled icons and rebuilding
    /// dropdown entries). Returns `false` if `as.Menubar` is not loaded yet.
    pub fn apply_menubar(&mut self, config: &menubar::MenubarConfig) -> bool {
        let Ok(reg) = menubar::MenubarRegistry::global().read() else {
            return false;
        };
        let specs: Vec<ruffle_core::external::MenubarCategorySpec> = reg
            .categories()
            .iter()
            .map(|cat| {
                let entries = config
                    .category_items(&cat.key)
                    .iter()
                    .filter_map(|id| reg.find_item(id))
                    .map(|def| ruffle_core::external::MenubarEntrySpec {
                        id: def.id.clone(),
                        label: def.label.clone(),
                        is_custom: def.is_custom,
                        const_name: def.const_name.clone(),
                    })
                    .collect();
                ruffle_core::external::MenubarCategorySpec {
                    field: cat.as2_field.clone(),
                    handler: cat.as2_select_handler.clone(),
                    enabled: config.is_enabled(&cat.key),
                    entries,
                }
            })
            .collect();
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return false;
        };
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::apply_avm1_menubar(ctx, &specs)
        })
    }

    /// Whether the movie has put its own items back in the menubar's
    /// dropdowns, so that [`Self::apply_menubar`] is due again.
    pub fn menubar_was_refilled(&mut self) -> bool {
        lock_player_slot(&self.player, &mut self.poison_error).is_some_and(|mut player| {
            player.mutate_with_update_context(ruffle_core::external::avm1_menubar_was_refilled)
        })
    }

    /// Gives the movie one option of the player's layout, and keeps it for the
    /// host when the host draws that window.
    fn change_gui_option(&mut self, bucket: String, option: String, value: Value) {
        self.record_layout_change(&bucket, &option, &value);
        self.call_now(
            PROFILE_MANAGER,
            "handleGUIOptionChange",
            vec![
                Value::String(bucket),
                Value::String(option),
                value,
                Value::Bool(false),
            ],
        );
    }

    fn record_layout_change(&self, bucket: &str, option: &str, value: &Value) {
        let wanted =
            HOST_DRAWN_WINDOWS.contains(&bucket) || (bucket == "Global" && option == "GlobalScale");
        if !self.host_draws_windows || !wanted {
            return;
        }
        let value = match value {
            Value::Bool(b) => OptionValue::Bool(*b),
            Value::Number(n) => OptionValue::Number(*n),
            Value::String(s) => OptionValue::Text(s.clone()),
            _ => return,
        };
        if let Ok(mut changes) = self.layout_changes.lock() {
            changes.push(game::ProfileOption {
                bucket: bucket.to_string(),
                option: option.to_string(),
                value,
            });
        }
    }

    fn apply_profile_options(&mut self, options: Vec<game::ProfileOption>) {
        for option in options {
            let (value, serialized) = match option.value {
                OptionValue::Bool(b) => (
                    Value::Bool(b),
                    if b {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    },
                ),
                OptionValue::Number(n) => (Value::Number(n), format!("{n}")),
                OptionValue::Text(t) => (Value::String(t.clone()), t),
            };
            self.bridge
                .borrow_mut()
                .profile_edits
                .insert((option.bucket.clone(), option.option.clone()), serialized);
            self.change_gui_option(option.bucket, option.option, value);
        }
        self.enable_movable_windows();
        if self.stage == Stage::Ready {
            self.send_layout_overrides(&[]);
        }
    }

    /// Hold these options at these values, whatever the player's layout says,
    /// and give back those held before. The layout itself, and so what is
    /// saved of it, does not change.
    pub fn set_layout_overrides(&mut self, overrides: Vec<game::ProfileOption>) {
        self.host_overrides = overrides;
        self.refresh_overrides();
    }

    /// Puts the options together that hold now: the host's, and the combat
    /// style's default preset while the player has chosen no other one. The
    /// editor shows that preset as its own ([`Self::edit_style_default`]).
    fn refresh_overrides(&mut self) {
        let mut overrides = self.host_overrides.clone();
        {
            let bridge = self.bridge.borrow();
            if !self.editing && bridge.shows_style_default() {
                for option in &bridge.style.layout {
                    let same = |o: &game::ProfileOption| {
                        o.bucket == option.bucket && o.option == option.option
                    };
                    if !self.host_overrides.iter().any(same) {
                        overrides.push(option.clone());
                    }
                }
            }
        }
        let old = std::mem::replace(&mut self.layout_overrides, overrides);
        // The HUD gets those set earlier when it is ready.
        if self.stage == Stage::Ready {
            self.send_layout_overrides(&old);
        }
    }

    /// Tells the interface what the overrides change, when it was last told
    /// `old`.
    fn send_layout_overrides(&mut self, old: &[game::ProfileOption]) {
        let changes = override_changes(
            &self.bridge.borrow().profile_edits,
            old,
            &self.layout_overrides,
        );
        for option in changes {
            let value = match option.value {
                OptionValue::Bool(b) => Value::Bool(b),
                OptionValue::Number(n) => Value::Number(n),
                OptionValue::Text(t) => Value::String(t),
            };
            self.change_gui_option(option.bucket, option.option, value);
        }
    }

    /// Enable SWTOR's "Enable Movable Secondary Windows" option so secondary
    /// windows (Character Sheet, Inventory, Abilities, Mission Log, etc.) can
    /// be dragged by their title bars like PreferencesWindow.
    fn enable_movable_windows(&mut self) {
        self.bridge.borrow_mut().profile_edits.insert(
            ("Global".to_string(), "EnableMovableWindows".to_string()),
            "true".to_string(),
        );
        self.call_now(
            PROFILE_MANAGER,
            "handleGUIOptionChange",
            vec![
                Value::String("Global".into()),
                Value::String("EnableMovableWindows".into()),
                Value::Bool(true),
                Value::Bool(false),
            ],
        );
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            player.mutate_with_update_context(|ctx| {
                ruffle_core::external::set_avm1_windows_movable(ctx, true);
            });
        }
    }

    /// Hide empty party member frames (`PartyMember28..30`, `PartyTarget3`)
    /// when the player is solo so they do not stack in the top-left corner.
    /// The client's own values for the HUD's settings that no settings file
    /// has written yet, sent as `onChangedGUIOptions` fills
    /// `as.UI.GUIOptions`: the mission tracker's list shows only while
    /// `GUI_TrackerQuestVisible` is on, and SWTOR starts with it on.
    fn send_default_gui_options(&mut self) {
        let options = DEFAULT_GUI_OPTIONS
            .iter()
            .flat_map(|(key, on)| [Value::String((*key).to_string()), Value::Bool(*on)])
            .chain(DEFAULT_MAP_FILTERS.iter().flat_map(|key| {
                [
                    Value::String((*key).to_string()),
                    Value::Number(MAP_FILTER_ALL),
                ]
            }))
            .chain([
                Value::String("GUI_MiniMapGutterIconLimit".to_string()),
                Value::Number(DEFAULT_MINIMAP_GUTTER_ICONS),
                Value::String("GUI_MiniMapZoom".to_string()),
                Value::Number(1.0),
            ])
            .collect();
        // Its instance listens for the event; the HUD makes it on first use.
        self.call_now("as.UI.GUIOptions", "getGUIOptions", Vec::new());
        self.dispatch("onChangedGUIOptions", vec![Value::List(options)]);
    }

    fn hide_empty_party_frames(&mut self) {
        if let Ok(mut player) = self.player.lock() {
            player.mutate_with_update_context(ruffle_core::external::hide_avm1_empty_party_frames);
        }
        self.dispatch("onGroupCompositionChanged", vec![Value::List(Vec::new())]);
    }

    /// Put an ability on the HUD under `id`, so its icon and name can be
    /// asked for when a slot shows it.
    pub fn set_ability(&self, id: u32, ability: game::Ability) {
        self.game.set_ability(id, ability);
    }

    /// Replace the active mission list and push `onAddQuests` / `onUpdateQuests`
    /// into `MissionsDataProvider` and `MissionTracker`.
    pub fn set_missions(&mut self, owner_id: f64, missions: Vec<panels::MissionEntry>) {
        let prev = self.game.missions();
        let removed: Vec<u32> = prev
            .iter()
            .map(|old| old.id)
            .filter(|id| !missions.iter().any(|m| m.id == *id))
            .collect();
        if !removed.is_empty() {
            self.invoke(
                "onRemoveQuests",
                panels::build_quest_ids_args(owner_id, removed),
            );
        }
        let added: Vec<panels::MissionEntry> = missions
            .iter()
            .filter(|m| !prev.iter().any(|old| old.id == m.id))
            .cloned()
            .collect();
        self.game.set_missions(missions.clone());
        if !added.is_empty() {
            self.invoke(
                "onAddQuests",
                panels::build_add_quests_args(owner_id, &added),
            );
        }
        if !missions.is_empty() {
            self.invoke(
                "onUpdateQuests",
                panels::build_quest_ids_args(owner_id, missions.iter().map(|m| m.id)),
            );
        }
        // The tracker keeps its own list: what leaves it is removed, and
        // every tracked mission is sent whole again, which updates the
        // lines of one it already shows.
        let calls = panels::tracker_calls(&prev, &missions);
        let sent = !calls.is_empty();
        for (name, args) in calls {
            self.invoke(name, args);
        }
        // A sleeping tracker (hidden during a conversation) keeps what it is
        // sent but neither redraws nor rebuilds its list, and when it wakes
        // it keeps the rows it drew before. Once awake it rebuilds the list
        // from what it holds (`updateList`), as a freshly loaded tracker does.
        if sent && !self.tracker_awake() {
            self.tracker_stale = true;
        }
    }

    /// Replay all currently active missions via `onAddQuests` so a newly
    /// opened `LogWindow` receives the full list, and tell it the player's
    /// group mode as the game does with `setGroupMode`:
    /// `MissionsPanel.updateGroupMode` disables the GROUP tab for
    /// `CharacterDataManager.STATE_NO_GROUP` and enables it in a party or
    /// raid. The player is always solo here.
    pub fn replay_missions(&mut self, owner_id: f64) {
        let missions = self.game.missions();
        if !missions.is_empty() {
            self.invoke(
                "onAddQuests",
                panels::build_add_quests_args(owner_id, &missions),
            );
        }
        self.invoke("setGroupMode", vec![Value::Number(GROUP_MODE_SOLO)]);
    }

    pub fn set_map_info(&self, info: panels::MapInfo) {
        self.game.set_map_info(info);
    }

    pub fn set_char_sheet(&self, info: panels::CharacterSheetInfo) {
        self.game.set_char_sheet(info);
    }

    pub fn set_item(&self, item: panels::ItemEntry) {
        self.game.set_item(item);
    }

    pub fn set_equipped_slots(&self, slots: Vec<(u8, panels::ItemEntry)>) {
        self.game.set_equipped_slots(slots);
    }

    pub fn set_codex(
        &self,
        categories: Vec<panels::CodexCategoryEntry>,
        entries: Vec<panels::CodexEntry>,
    ) {
        self.game.set_codex(categories, entries);
    }

    pub fn set_disciplines(&self, list: Vec<panels::DisciplineEntry>) {
        self.game.set_disciplines(list);
    }

    pub fn set_currencies(&self, list: Vec<panels::CurrencyEntry>) {
        self.game.set_currencies(list);
    }

    pub fn set_collections_arc(&self, collections: Arc<collections::Collections>) {
        self.game.set_collections_arc(collections);
    }

    pub fn set_collections(&self, collections: collections::Collections) {
        self.set_collections_arc(Arc::new(collections));
    }

    /// Update a live `img://rtt_*` render target (portraits, minimap, world map)
    /// both for future `loadBitmap` calls and in-place on already-loaded bitmaps.
    pub fn set_dynamic_image(&mut self, address: &str, image: impl Into<Arc<game::Image>>) {
        let image = image.into();
        let key = game::normalize_image_key(address);
        if key.contains("rtt_csheet") {
            PREVIEW_IMAGES_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if let Ok(mut player) = self.player.lock() {
            player.mutate_with_update_context(|ctx| {
                ctx.external_interface.update_rtt_bitmap(
                    ctx.gc_context,
                    &key,
                    image.width,
                    image.height,
                    &image.rgba,
                );
            });
        }
        self.game.set_dynamic_image(&key, image);
    }

    /// Writes the host's live pictures into the movie's bitmaps for their
    /// addresses, on the GPU, and asks for the stage to be drawn with them.
    /// Answers how many bitmaps were written.
    pub fn draw_live_images(&mut self, live: &[live_image::LiveImage]) -> usize {
        if live.is_empty() || self.live_blitter.is_none() {
            return 0;
        }
        let mut resolved: Vec<(&wgpu::Texture, Vec<wgpu::Texture>)> =
            Vec::with_capacity(live.len());
        let mut written = 0usize;
        let mut csheet_updated = false;
        {
            let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
                return 0;
            };
            let mut handles = Vec::new();
            for image in live {
                let targets: Vec<wgpu::Texture> = player.mutate_with_update_context(|ctx| {
                    let list = ctx
                        .external_interface
                        .rtt_bitmap_list(ctx.gc_context, &image.address);
                    list.iter()
                        .map(|bitmap| {
                            let handle = bitmap.bitmap_handle(ctx.gc_context, &mut *ctx.renderer);
                            let texture = ruffle_render_wgpu::as_texture(&handle)
                                .wgpu_texture()
                                .clone();
                            handles.push(handle);
                            texture
                        })
                        .collect()
                });
                if !targets.is_empty() {
                    written += targets.len();
                    if image.address.contains("rtt_csheet") {
                        csheet_updated = true;
                    }
                    resolved.push((&image.texture, targets));
                }
            }
            if written > 0 {
                // Only the places that show these pictures are drawn again.
                if let Some(renderer) = hud_renderer(&mut player) {
                    for handle in &handles {
                        renderer.note_written(handle);
                    }
                    player.ask_for_frame();
                } else {
                    player.request_render();
                }
            }
        }
        if written == 0 {
            return 0;
        }
        if csheet_updated {
            PREVIEW_IMAGES_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let Some(blitter) = self.live_blitter.as_mut() else {
            return 0;
        };
        let batch: Vec<(&wgpu::Texture, &[wgpu::Texture])> = resolved
            .iter()
            .map(|(src, targets)| (*src, targets.as_slice()))
            .collect();
        blitter.draw_batch(&batch);
        written
    }

    /// Pass mouse input to the HUD, so its buttons hover, press and click.
    pub fn mouse(&mut self, input: Mouse) {
        if self.awaiting_dragger.is_some() {
            self.held_mouse.push_back(input);
            return;
        }
        self.bridge.borrow_mut().drag_begun = false;
        self.mouse_now(input);
        if std::mem::take(&mut self.bridge.borrow_mut().drag_begun) {
            self.awaiting_dragger = Some(Instant::now());
        }
    }

    /// Lets the mouse input held for the dragger go, in order.
    fn release_held_mouse(&mut self) {
        self.awaiting_dragger = None;
        while self.awaiting_dragger.is_none()
            && let Some(input) = self.held_mouse.pop_front()
        {
            self.mouse(input);
        }
    }

    /// Whether SWTOR's dragger carries an icon.
    fn dragger_carries(&mut self) -> bool {
        self.get("as.Dragger", "m_isDragging").as_deref() == Some("Bool(true)")
    }

    fn mouse_now(&mut self, input: Mouse) {
        match input {
            Mouse::Down { x, y, right: false } => {
                let carried = self.bridge.borrow().is_dragging() && self.dragger_carries();
                self.left_press = Some((x, y, carried));
            }
            Mouse::Up { right: false, .. } => self.bridge.borrow_mut().drag_ended = false,
            _ => {}
        }
        self.mouse_event(input);
        self.dress_replies();
        // A carried icon let go over the HUD where nothing takes it (a
        // window's background): the drag is cancelled, as dropping it back
        // on its own slot does. Only an icon picked up by this very click
        // (pressed and let go in place) stays on the cursor.
        if let Mouse::Up { x, y, right: false } = input
            && let Some((px, py, carried)) = self.left_press.take()
            && !self.bridge.borrow().drag_ended
            && (carried || (x - px).hypot(y - py) > 4.0)
            && self.bridge.borrow().is_dragging()
            && self.dragger_carries()
        {
            self.call("as.Dragger", "handleDroppedOntoSelf", Vec::new());
        }
    }

    fn mouse_event(&mut self, input: Mouse) {
        use ruffle_core::events::{MouseButton, MouseWheelDelta, PlayerEvent};
        let button = |right: bool| {
            if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            }
        };
        let event = match input {
            Mouse::Move { x, y } => PlayerEvent::MouseMove { x, y },
            Mouse::Down { x, y, right } => PlayerEvent::MouseDown {
                x,
                y,
                button: button(right),
                index: None,
            },
            Mouse::Up { x, y, right } => PlayerEvent::MouseUp {
                x,
                y,
                button: button(right),
            },
            Mouse::MiddleDown { x, y } => PlayerEvent::MouseDown {
                x,
                y,
                button: MouseButton::Middle,
                index: None,
            },
            Mouse::MiddleUp { x, y } => PlayerEvent::MouseUp {
                x,
                y,
                button: MouseButton::Middle,
            },
            Mouse::Wheel(lines) => PlayerEvent::MouseWheel {
                delta: MouseWheelDelta::Lines(lines),
            },
            Mouse::Leave => PlayerEvent::MouseLeave,
        };
        // Scaleform's aux events for the right button (`onPressAux`,
        // `onReleaseAux`), which SWTOR's icon buttons use for right clicks.
        let aux = match input {
            Mouse::Down { right: true, .. } => Some(false),
            Mouse::Up { right: true, .. } => Some(true),
            _ => None,
        };
        let left_release = matches!(input, Mouse::Up { right: false, .. });
        let mut world_click = false;
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(event);
            // A button let go over nothing the HUD draws lands in the game
            // world: SWTOR's `onGameClick` for the HUD's listeners (the
            // dragger lets a carried icon go on nothing).
            world_click = matches!(input, Mouse::Up { .. })
                && self.bridge.borrow().game_mouse_interest
                && !player.mouse_hits_stage();
        }
        if world_click {
            self.dispatch("onGameClick", Vec::new());
            return;
        }
        if let Ok(mut player) = self.player.lock() {
            if let Some(release) = aux {
                player.mutate_with_update_context(|ctx| {
                    ruffle_core::external::call_avm1_aux_button(ctx, release);
                });
            }
            // A drop on an Outfitter slot the movie's own lookup left
            // unplaced (IN-03: gated on Bridge's active drag flag).
            if left_release && self.bridge.borrow().is_dragging() {
                player.mutate_with_update_context(|ctx| {
                    ruffle_core::external::finish_swtor_outfit_drop(ctx);
                });
            }
        }
    }

    /// Pass keyboard, character, clipboard, or focus input to the HUD.
    /// Typing into the text field that has the focus.
    pub fn type_text(&mut self, typing: Typing) {
        self.key(typing.key());
    }

    /// Every visible display object whose bounds hold the point (`x`, `y`,
    /// in HUD pixels), in drawing order: its path, what it is, and its own
    /// alpha and blend mode. To find what is drawn over a spot.
    pub fn objects_at(&mut self, x: f64, y: f64) -> Vec<String> {
        use ruffle_core::display_object::{
            BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
        };
        let Ok(mut player) = self.player.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        player.mutate_with_update_context(|ctx| {
            fn walk<'gc>(d: DisplayObject<'gc>, prefix: &str, x: f64, y: f64, out: &mut Vec<String>) {
                if !d.visible() || out.len() >= 400 {
                    return;
                }
                let name = d.name().map(|n| n.to_string()).unwrap_or_default();
                let path = if name.is_empty() {
                    format!("{prefix}.#{}", d.depth())
                } else {
                    format!("{prefix}.{name}")
                };
                let b = d.world_bounds(BoundsMode::Engine);
                let inside = b.x_min.to_pixels() <= x
                    && x <= b.x_max.to_pixels()
                    && b.y_min.to_pixels() <= y
                    && y <= b.y_max.to_pixels();
                if inside {
                    let kind = if d.as_edit_text().is_some() {
                        "text"
                    } else if d.as_movie_clip().is_some() {
                        "clip"
                    } else if d.as_bitmap().is_some() {
                        "bitmap"
                    } else {
                        "shape"
                    };
                    let ct = d.base().color_transform();
                    out.push(format!(
                        "{path} [{kind} id {}] alpha {:.2} blend {:?} tint r{:.2} g{:.2} b{:.2} +({},{},{})",
                        d.id(),
                        d.alpha(),
                        d.blend_mode(),
                        f32::from(ct.r_multiply),
                        f32::from(ct.g_multiply),
                        f32::from(ct.b_multiply),
                        ct.r_add,
                        ct.g_add,
                        ct.b_add
                    ));
                }
                if let Some(c) = d.as_container() {
                    for ch in c.iter_render_list() {
                        walk(ch, &path, x, y, out);
                    }
                }
            }
            walk(ctx.stage.into(), "", x, y, &mut out);
        });
        out
    }

    pub fn key(&mut self, input: KeyInput) {
        use ruffle_core::events::PlayerEvent;
        let event = match input {
            KeyInput::Down(key) => PlayerEvent::KeyDown { key },
            KeyInput::Up(key) => PlayerEvent::KeyUp { key },
            KeyInput::Text(codepoint) => PlayerEvent::TextInput { codepoint },
            KeyInput::Control(code) => PlayerEvent::TextControl { code },
            KeyInput::Focus(true) => PlayerEvent::FocusGained,
            KeyInput::Focus(false) => PlayerEvent::FocusLost,
        };
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(event);
        }
    }

    /// Read a variable cached by `fscommand("setVarAndCache", ...)`.
    pub fn cached_var(&self, path: &str) -> Option<Value> {
        self.bridge.borrow().cached_vars.get(path).cloned()
    }

    /// Drain unhandled `fscommand` calls (`_SF_GFx_OnFsCommand`).
    pub fn take_fs_commands(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.bridge.borrow_mut().fs_commands)
    }

    /// Whether an editable text field (a search box, the chat line, a rename
    /// box...) holds the keyboard focus.
    pub fn text_focused(&mut self) -> bool {
        self.player
            .lock()
            .map(|mut p| {
                p.mutate_with_update_context(|ctx| {
                    ctx.focus_tracker
                        .get_as_edit_text()
                        .is_some_and(|t| t.is_editable())
                })
            })
            .unwrap_or(false)
    }

    /// Take the keyboard focus off the focused text field, so typing ends.
    pub fn blur_text(&mut self) {
        if let Ok(mut p) = self.player.lock() {
            p.mutate_with_update_context(|ctx| {
                let tracker = ctx.focus_tracker;
                tracker.reset_focus(ctx);
            });
        }
    }

    /// Whether the movie currently reports `_isDragging == true`.
    pub fn is_dragging(&mut self) -> bool {
        self.player
            .lock()
            .map(|mut p| p.mutate_with_update_context(ruffle_core::external::movie_is_dragging))
            .unwrap_or(false)
    }

    /// The commands the HUD sent since the last call that the host acts
    /// on, such as `cmdAbilityActivate` when a slot is clicked.
    pub fn take_commands(&mut self) -> Vec<(String, Vec<Value>)> {
        std::mem::take(&mut self.bridge.borrow_mut().commands)
    }

    /// Every call the HUD has made to the game so far, with how often, most
    /// frequent first. For checks and logs.
    pub fn calls(&self) -> Vec<(String, u32)> {
        let mut out: Vec<_> = self
            .bridge
            .borrow()
            .calls
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Send the HUD one game event, such as `setCharacterHealth` with a unit
    /// id and a number. Events that mutate `as.Variables*` in `ui_hud.swf`
    /// route automatically through `as.InvokeFunctions`.
    pub fn invoke(&mut self, name: &str, args: Vec<Value>) {
        if invoke_table::mutates_variables(name) {
            self.invoke_function(name, args);
            return;
        }
        if self.stage == Stage::Ready {
            self.dispatch(name, args);
        } else {
            self.queued
                .push_back(QueuedCommand::Invoke(name.to_string(), args));
        }
    }

    /// Call one of the HUD's own game functions directly, such as
    /// `updatePlayerAbilityTimers`. Most of them only pass their arguments
    /// on as an event, which [`FlashHud::invoke`] does, but a few act
    /// themselves. Calls made before the HUD is ready wait for it.
    pub fn invoke_function(&mut self, name: &str, args: Vec<Value>) {
        if self.stage == Stage::Ready {
            self.call_now(INVOKE_FUNCTIONS, name, args);
        } else {
            self.queued
                .push_back(QueuedCommand::Function(name.to_string(), args));
        }
    }

    fn dispatch(&mut self, name: &str, args: Vec<Value>) {
        static FLASH_CALLS_FILTER: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        if let Some(want) = FLASH_CALLS_FILTER
            .get_or_init(|| {
                std::env::var("OPENHERO_FLASH_CALLS")
                    .ok()
                    .map(|s| s.to_ascii_lowercase())
            })
            .as_deref()
            && name.to_ascii_lowercase().contains(want)
        {
            eprintln!("flash invoke: {name} {args:?}");
        }
        if name.ends_with("Enabled")
            || name.contains("Window")
            || name.contains("Panel")
            || name.contains("Dialog")
        {
            self.start_panel_fixup();
        }
        let dragger = name == "setDragger";
        // The host opens the Interface Editor, or closes it as with Escape.
        let editor = (name == "asInvokeOnToggleEditMode")
            .then(|| matches!(args.first(), Some(Value::Bool(true))));
        if let Some(opens) = editor {
            self.bridge.borrow_mut().host_closes_editor = !opens;
            if opens {
                // The editor is for the preset of the style being played.
                self.follow_style();
                self.editing = true;
                self.edit_style_default();
                self.note_switched_off();
                self.editor = editor::Watch::start(&self.open_windows());
            } else {
                self.bridge.borrow_mut().note_switches();
                self.editor = editor::Watch::default();
            }
        }
        self.call_now(
            INVOKES,
            "dispatchInvokeEvent",
            vec![Value::String(name.into()), Value::List(args)],
        );
        if editor == Some(false) {
            let changed = self.bridge.borrow_mut().give_back_switches();
            for part in changed {
                self.change_gui_option(part, "enabled".to_string(), Value::Bool(false));
            }
            self.bridge.borrow_mut().keep_preset_changes();
            self.after_editor();
            self.switched_off.look_in = LOOKS.to_vec();
        }
        if dragger && self.awaiting_dragger.is_some() {
            self.release_held_mouse();
        }
    }

    /// Call `method` on the ActionScript object at `path`. Queued until
    /// `Stage::Ready` when called during loading/settling.
    pub fn call(&mut self, path: &str, method: &str, args: Vec<Value>) -> Option<Value> {
        if self.stage != Stage::Ready {
            self.queued.push_back(QueuedCommand::Call(
                path.to_string(),
                method.to_string(),
                args,
            ));
            return None;
        }
        self.call_now(path, method, args)
    }

    fn call_now(&mut self, path: &str, method: &str, args: Vec<Value>) -> Option<Value> {
        if matches!(args.first(), Some(Value::Bool(true)))
            && let Some(label) = panel_label(method)
        {
            self.panel_open_at = Some((label, Instant::now()));
        }
        let mut player = lock_player_slot(&self.player, &mut self.poison_error)?;
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::call_avm1_path(ctx, path, method, args)
        })
    }

    /// Set a variable the HUD watches, such as one of `api.vars`. Queued until
    /// `Stage::Ready` when called during loading/settling.
    pub fn set(&mut self, path: &str, name: &str, value: Value) -> bool {
        if self.stage != Stage::Ready {
            self.queued.push_back(QueuedCommand::Set(
                path.to_string(),
                name.to_string(),
                value,
            ));
            return true;
        }
        self.set_now(path, name, value)
    }

    fn set_now(&mut self, path: &str, name: &str, value: Value) -> bool {
        let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) else {
            return false;
        };
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::set_avm1_path(ctx, path, name, value)
        })
    }

    /// Read `name` on the object at `path` as text, for checks. A movie
    /// clip comes back as its target path. `None` when the object is not
    /// there.
    pub fn get(&mut self, path: &str, name: &str) -> Option<String> {
        let mut player = self.player.lock().ok()?;
        player
            .mutate_with_update_context(|ctx| ruffle_core::external::get_avm1_path(ctx, path, name))
    }

    /// How long until the movie's next frame is due.
    pub fn time_til_next_frame(&self) -> Duration {
        self.player
            .lock()
            .map(|p| p.time_til_next_frame())
            .unwrap_or(Duration::from_millis(16))
    }

    /// Current DPI scale factor passed to Ruffle for vector tessellation.
    pub fn scale_factor(&self) -> f64 {
        self.scale_factor
    }

    /// Update the DPI scale factor without changing physical dimensions.
    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.resize_with_scale(self.width, self.height, scale_factor);
    }

    /// Change the size the HUD lays itself out for.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_with_scale(width, height, self.scale_factor);
    }

    /// Change the physical pixel dimensions and DPI `scale_factor` the HUD
    /// tessellates and lays itself out for.
    pub fn resize_with_scale(&mut self, width: u32, height: u32, scale_factor: f64) {
        let (width, height) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        if (width, height) == (self.width, self.height)
            && (scale_factor - self.scale_factor).abs() < 1e-4
        {
            return;
        }
        self.width = width;
        self.height = height;
        self.scale_factor = scale_factor;
        self.force_full_redraw = true;
        self.pending_damage_rect = None;
        self.bridge.borrow_mut().set_viewport_size(width, height);
        self.start_panel_fixup();
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor,
            });
        }
    }

    /// These panels build their window and load their content movie the
    /// first time they open, which leaves an empty window for about a quarter
    /// of a second. Opening each one for a frame while the movie is still
    /// settling builds it while nothing is being drawn, so the first real open
    /// has nothing to load.
    fn warm_panel(&mut self, tick: u32) {
        if let Some(event) = self.warming.take() {
            if invoke_table::mutates_variables(event) {
                self.call_now(INVOKE_FUNCTIONS, event, vec![Value::Bool(false)]);
            } else {
                self.dispatch(event, vec![Value::Bool(false)]);
            }
        }
        if !self.custom_functions_ready {
            return;
        }
        if let Some((event, _)) = PANEL_EVENTS.get(tick as usize) {
            if invoke_table::mutates_variables(event) {
                self.call_now(INVOKE_FUNCTIONS, event, vec![Value::Bool(true)]);
            } else {
                self.dispatch(event, vec![Value::Bool(true)]);
            }
            self.warming = Some(*event);
        }
    }

    /// Keep the panel reveal and stretched-text repairs running until the
    /// panel's content has had time to load, and sweep on the next tick.
    fn start_panel_fixup(&mut self) {
        self.panel_fixup_until = Some(Instant::now() + PANEL_FIXUP_PATIENCE);
        self.panel_fixup_ticks = PANEL_FIXUP_TICKS;
        self.panel_fixup_cadence = 0;
    }

    /// Draw the HUD directly onto the shared GPU device and blit it into a
    /// straight-alpha `Rgba8UnormSrgb` texture ready for the host UI.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu(&mut self) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView)> {
        let (w, h, texture, view, _) = self.render_to_gpu_leased()?;
        Some((w, h, texture, view))
    }

    /// Set an optional physical-pixel damage rect `[x, y, w, h]` for the next
    /// render, clamped to the current stage pixel bounds.
    pub fn set_damage_rect(&mut self, rect: Option<[u32; 4]>) {
        self.pending_damage_rect = rect.and_then(|r| clamp_damage_rect(r, self.width, self.height));
    }

    fn next_damage_rect(&mut self) -> Option<[u32; 4]> {
        if self.force_full_redraw {
            self.force_full_redraw = false;
            self.pending_damage_rect = None;
            None
        } else {
            self.pending_damage_rect
                .take()
                .and_then(|r| clamp_damage_rect(r, self.width, self.height))
        }
    }

    /// As [`Self::render_to_gpu`], with a lease: the texture is not drawn
    /// over while the lease is held.
    pub fn render_to_gpu_leased(
        &mut self,
    ) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView, Arc<()>)> {
        self.gpu_blitter.as_ref()?;
        let rect = self.next_damage_rect();
        let mut player = lock_player_slot(&self.player, &mut self.poison_error)?;
        self.draw_quality.start(&mut player);
        player.set_damage_rect(rect);
        if !player.needs_render() || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        let src_tex = target.texture.clone();
        drop(player);
        let blitter = self.gpu_blitter.as_mut()?;
        let (texture, view, lease) = blitter.blit(&src_tex, w, h);
        self.note_drawn();
        Some((w, h, texture, view, lease))
    }

    /// Draw the HUD straight into `target`, the host's own HUD image, and
    /// answer the size drawn. When `target.texture` is `Rgba8Unorm`, copies
    /// Ruffle's premultiplied output directly without a fullscreen render pass.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu_into_target(
        &mut self,
        target: &gpu_blit::DrawTarget,
    ) -> Option<(u32, u32)> {
        let rect = self.next_damage_rect();
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = lock_player_slot(&self.player, &mut self.poison_error)?;
        self.draw_quality.start(&mut player);
        player.set_damage_rect(rect);
        let size = draw_into_target(&mut player, blitter, target, false)?;
        drop(player);
        blitter.release_outputs();
        self.note_drawn();
        Some(size)
    }

    /// Draw the HUD straight into `target`, the host's own HUD image, and
    /// answer the size drawn. There is nothing to copy afterwards.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu_into(&mut self, target: &wgpu::TextureView) -> Option<(u32, u32)> {
        self.gpu_blitter.as_ref()?;
        let rect = self.next_damage_rect();
        let mut player = lock_player_slot(&self.player, &mut self.poison_error)?;
        self.draw_quality.start(&mut player);
        player.set_damage_rect(rect);
        if !player.needs_render() || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let source = renderer.target();
        let (w, h) = (source.size.width, source.size.height);
        let texture = source.texture.clone();
        drop(player);
        let blitter = self.gpu_blitter.as_mut()?;
        blitter.blit_into(&texture, target);
        self.note_drawn();
        Some((w, h))
    }

    /// Draw the HUD and read it back into `out`, returning `(width, height)`.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_into(&mut self, out: &mut Vec<u8>, premultiplied: bool) -> Option<(u32, u32)> {
        let rect = self.next_damage_rect();
        let mut player = lock_player_slot(&self.player, &mut self.poison_error)?;
        player.set_damage_rect(rect);
        if !player.needs_render() || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let size = renderer.capture_frame_into(out, premultiplied);
        drop(player);
        self.note_drawn();
        size
    }

    /// Draws the next frame even if nothing on the stage changed: the host
    /// lost the picture it had.
    pub fn request_render(&mut self) {
        self.force_full_redraw = true;
        self.pending_damage_rect = None;
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error) {
            player.request_render();
        }
    }

    /// Bookkeeping after a draw. A lower quality needs the whole picture again.
    fn note_drawn(&mut self) {
        log_panel_drawn(&mut self.panel_open_at);
        let ready = self.stage == Stage::Ready;
        if let Some(mut player) = lock_player_slot(&self.player, &mut self.poison_error)
            && self.draw_quality.drawn(&mut player, ready)
        {
            self.force_full_redraw = true;
            self.pending_damage_rect = None;
        }
    }

    /// Draw the HUD and read it back: width, height and straight RGBA rows.
    /// It draws even when nothing changed, so there is always a picture.
    pub fn render(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.request_render();
        let mut out = Vec::new();
        let (w, h) = self.render_into(&mut out, false)?;
        Some((w, h, out))
    }
}

/// Register every `DefineFont2`/`DefineFont3` tag in a converted font library
/// SWF as a Ruffle device font. SWTOR's interface movies hold empty 0-glyph
/// font stubs and expect Scaleform's `FontLib` (`swtor_fonts.gfx`) to supply
/// the outlines; Ruffle resolves those stubs through its device-font table.
pub(crate) fn register_font_library(
    player: &mut Player,
    swf_bytes: &[u8],
) -> Result<usize, String> {
    let buf = swf::decompress_swf(swf_bytes).map_err(|e| e.to_string())?;
    let parsed = swf::parse_swf(&buf).map_err(|e| e.to_string())?;
    let encoding = swf::SwfStr::encoding_for_version(parsed.header.version());
    let mut count = 0usize;
    let mut has_euro = false;
    for tag in parsed.tags {
        let swf::Tag::DefineFont2(font) = tag else {
            continue;
        };
        if font.glyphs.is_empty() {
            continue;
        }
        if font
            .name
            .to_string_lossy(encoding)
            .eq_ignore_ascii_case("SWTOREuro")
        {
            has_euro = true;
        }
        player.register_device_font(FontDefinition::SwfTag(*font, encoding));
        count += 1;
    }
    if has_euro {
        player.set_default_font(
            DefaultFont::Sans,
            vec!["SWTOREuro".to_string(), "Noto Sans".to_string()],
        );
        player.set_default_font(DefaultFont::Serif, vec!["SWTOREuro".to_string()]);
        player.set_default_font(DefaultFont::Typewriter, vec!["SWTOREuro".to_string()]);
    }
    Ok(count)
}

/// The folder local movie URLs resolve in. Nothing is read from it: the
/// file hook serves every movie from the install by its file name. It must
/// exist, because Ruffle resolves the base path on disk.
pub(crate) fn movie_folder() -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join("openhero-flash-hud");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    dir.canonicalize().map_err(|e| e.to_string())
}

/// The HUD's Flash quality: how smoothly its text and shapes are drawn.
/// High anti-aliases glyph edges as Scaleform's glyph cache does (at Low,
/// "Sith" reads as "6ith" at 12 px) for about the same drawn-frame cost on
/// the HUD's own thread. A GPU slow at it gets Medium, or Low if it has no
/// Medium, while the picture moves (see [`draw_quality::MotionQuality`]).
/// `OPENHERO_HUD_QUALITY` (low, medium, high, best) overrides both.
fn hud_quality() -> ruffle_render::quality::StageQuality {
    use ruffle_render::quality::StageQuality;
    match std::env::var("OPENHERO_HUD_QUALITY")
        .map(|q| q.to_ascii_lowercase())
        .as_deref()
    {
        Ok("low") => StageQuality::Low,
        Ok("medium") => StageQuality::Medium,
        Ok("high") => StageQuality::High,
        Ok("best") => StageQuality::Best,
        _ => StageQuality::High,
    }
}

/// Switches conversations with more than three choices to SWTOR's expanded
/// scrolling response list (`CNVTYPE_SWTORSTYLE`) so choices beyond three are
/// shown instead of clamped to the three-slice wheel.
fn effective_conversation_type(state: &dialog::DialogState) -> dialog::ConversationType {
    if state.choices.len() > 3 && state.cnv_type == dialog::ConversationType::Standard {
        dialog::ConversationType::Expanded
    } else {
        state.cnv_type
    }
}

/// Returns `(show_wheel, wheel_counts_to_hide)` for `ConversationResponse`.
///
/// When a dialog uses the expanded response list or has more than three
/// choices, both the two-choice and three-choice wheels are hidden so neither
/// lingers over `ExpandedConversationResponses`.
fn conversation_wheel_plan(
    choice_count: usize,
    cnv_type: dialog::ConversationType,
) -> (bool, &'static [usize]) {
    if choice_count > 3 || cnv_type == dialog::ConversationType::Expanded {
        (false, &[2, 3])
    } else if choice_count >= 3 {
        (true, &[3])
    } else {
        (true, &[2])
    }
}

#[cfg(test)]
mod dialog_routing_tests {
    use super::*;

    fn make_choices(n: usize) -> Vec<dialog::DialogChoice> {
        (1..=n as i32)
            .map(|i| dialog::DialogChoice {
                node_id: i64::from(i),
                text: format!("Choice {i}"),
                index: i,
                force_reward: dialog::ForceRewardType::None,
                disabled: false,
                transaction: false,
            })
            .collect()
    }

    #[test]
    fn four_or_more_choices_use_expanded_state_and_hide_both_wheels() {
        for n in [4usize, 5, 6] {
            let state = dialog::DialogState {
                active: true,
                cnv_type: dialog::ConversationType::Standard,
                choices: make_choices(n),
                ..Default::default()
            };
            assert_eq!(
                effective_conversation_type(&state),
                dialog::ConversationType::Expanded
            );
            assert_eq!(
                conversation_wheel_plan(n, dialog::ConversationType::Standard),
                (false, &[2, 3][..])
            );
            assert_eq!(
                conversation_wheel_plan(n, dialog::ConversationType::Expanded),
                (false, &[2, 3][..])
            );
        }
        assert_eq!(
            conversation_wheel_plan(2, dialog::ConversationType::Standard),
            (true, &[2][..])
        );
        assert_eq!(
            conversation_wheel_plan(3, dialog::ConversationType::Standard),
            (true, &[3][..])
        );
    }
}
