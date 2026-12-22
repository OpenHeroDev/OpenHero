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

pub mod collections;
pub mod convert;
pub mod dialog;
pub mod ext;
pub mod flytext;
pub mod front_end;
pub mod game;
pub mod gpu_blit;
pub mod hsl_enums;
pub mod invoke_table;
pub mod live_image;
pub mod menubar;
pub mod nameplates;
pub mod panels;
pub mod quad;
pub mod space_overlay;
pub mod thread;
pub mod ttf;

mod backends;
mod bridge;
mod options;
#[cfg(test)]
mod tests;

pub use gpu_blit::{GpuFrame, SharedGpu};
pub use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, NamedKey, PhysicalKey, TextControlCode,
};
pub use ruffle_core::external::{PrefsDockState, Value};
pub use ruffle_render_wgpu::wgpu;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
pub use front_end::{
    CHARACTER_CREATE_ROOT, CHARACTER_SELECT_ROOT, FrontEnd, HUD_ROOT, Typing, clear_answerer,
    multiply_tint, set_answer, set_answerer, set_answers_batch, set_front_end, use_root,
};
pub use game::{FONT_LIBRARY, GameData, OptionValue, ProfileOption};
pub use options::{GraphicsOptions, OpenHeroOptions};
pub use thread::{Frame, HudThread, Status};

use backends::{Log, SwtorFsCommands, SwtorUiBackend};
use bridge::{Bridge, Game};
use options::{find_user_profile_path, initial_profile_xml};

/// Pictures of the character sheet's 3D preview the HUD has taken in, and
/// frames the HUD has drawn, since start (for the preview's frame rate).
pub static PREVIEW_IMAGES_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HUD_FRAMES_DRAWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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
const SETTLE_FRAMES: u32 = 5;

/// The client's starting values for HUD settings (`as.UI.GUIOptions` keys).
const DEFAULT_GUI_OPTIONS: &[(&str, bool)] = &[("GUI_TrackerQuestVisible", true)];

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

/// SWTOR's HUD, playing.
/// The panels that build a window of their own, and the event that opens each.
static PANEL_EVENTS: [(&str, &str); 4] = [
    ("onChangedCharacterSheetEnabled", "character sheet"),
    ("onChangedGuiInventoryEnabled", "inventory"),
    ("onChangedMissionLogEnabled", "mission log"),
    ("onChangedAbilityPageEnabled", "abilities"),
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

pub struct FlashHud {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    bridge: Rc<RefCell<Bridge>>,
    game: Arc<GameData>,
    stage: Stage,
    /// Game calls made before the HUD was ready: (is a direct function
    /// call, name, arguments). They run in order once it is.
    queued: VecDeque<(bool, String, Vec<Value>)>,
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
    /// Ticks counted to look for the holocom's buttons now and then.
    holocom_cadence: u8,
    /// Which panel was last asked to open, and when, so the wait until its
    /// content is there can be logged.
    panel_open_at: Option<(&'static str, Instant)>,
    /// The panel opened for the settle-time warm-up, closed on the next tick.
    warming: Option<&'static str>,
    /// Draws left before the stretched-text repair walks the tree again.
    fixup_draws: u8,
    /// Whether `_root.onCustomFunctionsReady()` has already been invoked.
    custom_functions_ready: bool,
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
}

/// How long held mouse input waits for the host's `setDragger`.
const DRAGGER_WAIT: Duration = Duration::from_millis(400);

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
            Some(install),
            width,
            height,
            1.0,
            font_swf,
            None,
            front_end::chosen_root(),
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
        Self::new_internal(Some(install), width, height, 1.0, font_swf, None, root)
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
        Self::new_internal(Some(install), width, height, 1.0, font_swf, Some(gpu), root)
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
        Self::new_internal(None, width, height, scale_factor, font_swf, gpu, root)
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
            Some(install),
            width,
            height,
            scale_factor,
            font_swf,
            Some(gpu),
            front_end::chosen_root(),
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
            Some(install),
            width,
            height,
            scale_factor,
            font_swf,
            None,
            front_end::chosen_root(),
        )
    }

    fn new_internal(
        install: Option<tor_vfs::Install>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
        root_name: &str,
    ) -> Result<Self, String> {
        // The player's file, text and picture hooks are process-wide, so a
        // second root (character select, then the HUD) shares the first
        // one's game data rather than failing.
        static HOOKED: std::sync::OnceLock<Arc<GameData>> = std::sync::OnceLock::new();
        let game = match HOOKED.get() {
            Some(game) => game.clone(),
            None => {
                let install = install.ok_or("no HUD has started yet to share its game data")?;
                let game = GameData::new(install);
                install_hooks(&game)?;
                let _ = HOOKED.set(game.clone());
                game
            }
        };
        front_end::scaleform_switches(root_name);

        let (width, height) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        let (descriptors, target, gpu_blitter, live_blitter) = if let Some(gpu) = shared_gpu {
            let blitter = gpu_blit::GpuBlitter::new(gpu.device.clone(), gpu.queue.clone());
            let live = live_image::LiveBlitter::new(gpu.device.clone(), gpu.queue.clone());
            let descriptors = Arc::new(Descriptors::new(
                gpu.instance,
                gpu.adapter,
                gpu.device,
                gpu.queue,
            ));
            let target = TextureTarget::new_gpu_only(&descriptors.device, (width, height))
                .map_err(|e| e.to_string())?;
            (descriptors, target, Some(blitter), Some(live))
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
            .map_err(|e| format!("no GPU device for the HUD: {e}"))?;
            let descriptors = Arc::new(Descriptors::new(instance, adapter, device, queue));
            let target = TextureTarget::new(&descriptors.device, (width, height))
                .map_err(|e| e.to_string())?;
            (descriptors, target, None, None)
        };
        let renderer = WgpuRenderBackend::new(descriptors, target).map_err(|e| e.to_string())?;

        let base = movie_folder()?;
        let executor = NullExecutor::new();
        let navigator =
            NullNavigatorBackend::with_base_path(&base, &executor).map_err(|e| e.to_string())?;
        let root = game
            .movie(root_name)
            .ok_or_else(|| format!("{root_name} is not in the install"))?;
        let url = format!("file://{}/{root_name}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&root, url, None, None)
            .map_err(|e| format!("{root_name} did not read: {e}"))?;

        let bridge = Rc::new(RefCell::new(Bridge {
            game: game.clone(),
            options: OpenHeroOptions::default(),
            colours: None,
            in_conversation: false,
            profile_edits: std::collections::BTreeMap::new(),
            pending_gui_options: Vec::new(),
            pending_profile_saved: None,
            pending_profile_load: None,
            language: "en-us".to_string(),
            nameplates_screen_scale: 1.0,
            cached_vars: HashMap::new(),
            pending_var_sets: Vec::new(),
            fs_commands: Vec::new(),
            to_load: None,
            loaded: 0,
            calls: HashMap::new(),
            commands: Vec::new(),
            drag_begun: false,
            game_mouse_interest: false,
            drag_ended: false,
        }));
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_ui(SwtorUiBackend::new())
            .with_log(Log(trace_enabled))
            .with_external_interface(Box::new(Game(bridge.clone())))
            .with_fs_commands(Box::new(SwtorFsCommands {
                bridge: bridge.clone(),
                trace: trace_enabled,
            }))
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
            if let Some(swf_bytes) = font_swf.or_else(|| game.font_library()) {
                match register_font_library(&mut guard, &swf_bytes) {
                    Ok(count) => eprintln!("flash hud: registered {count} fonts from swtor_fonts"),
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

        Ok(Self {
            player,
            executor,
            bridge,
            game,
            stage: Stage::Loading,
            queued: VecDeque::new(),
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
            holocom_cadence: 0,
            panel_open_at: None,
            warming: None,
            fixup_draws: 0,
            custom_functions_ready,
            tracker_stale: false,
        })
    }

    /// Whether the current mouse position hits a visible Flash HUD element.
    pub fn mouse_hits_stage(&mut self) -> bool {
        self.player
            .lock()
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

    /// Run the HUD forward by `dt`.
    pub fn tick(&mut self, dt: Duration) {
        self.executor.run();
        if let Ok(mut player) = self.player.lock() {
            player.tick(FloatDuration::from_std(dt));
        }
        self.executor.run();
        self.advance();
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
    }

    /// Whether the mission tracker is awake (`m_loaded`). It sleeps while
    /// it is hidden, as during a conversation.
    fn tracker_awake(&mut self) -> bool {
        self.get(MISSION_TRACKER, "m_loaded").as_deref() == Some("Bool(true)")
    }

    fn advance(&mut self) {
        let pending_vars: Vec<_> = std::mem::take(&mut self.bridge.borrow_mut().pending_var_sets);
        if !pending_vars.is_empty()
            && let Ok(mut player) = self.player.lock()
        {
            player.mutate_with_update_context(|ctx| {
                for (path, val) in pending_vars {
                    ruffle_core::external::set_avm1_variable_path(ctx, &path, val);
                }
            });
        }
        if !self.custom_functions_ready
            && let Ok(mut player) = self.player.lock()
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
        self.stage = match self.stage {
            Stage::Loading if self.bridge.borrow().all_loaded() => Stage::Settling(0),
            // One tick is one frame of a 30 fps movie, so this waits five
            // frames for the layouts. It was counted in ticks when the HUD
            // ticked at 62.5 Hz.
            Stage::Settling(n) if n >= SETTLE_FRAMES => {
                if let Ok(mut player) = self.player.lock() {
                    let already_ready = self.custom_functions_ready;
                    let mut ready_now = already_ready;
                    player.mutate_with_update_context(|ctx| {
                        ruffle_core::external::install_localize_with_tokens(ctx);
                        if ruffle_core::external::bind_root_host_functions(ctx) && !already_ready {
                            ready_now = ruffle_core::external::invoke_custom_functions_ready(ctx);
                        }
                    });
                    self.custom_functions_ready = ready_now;
                }
                self.apply_profile("default");
                if let Some(xml) = initial_profile_xml(&self.game) {
                    self.apply_profile_xml(&xml);
                }
                self.enable_movable_windows();
                self.hide_empty_party_frames();
                self.send_default_gui_options();
                while let Some((direct, name, args)) = self.queued.pop_front() {
                    if direct {
                        self.call(INVOKE_FUNCTIONS, &name, args);
                    } else {
                        self.dispatch(&name, args);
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
            if self.holocom_cadence % 15 == 0
                && let Ok(mut player) = self.player.lock()
            {
                let bound =
                    player.mutate_with_update_context(ruffle_core::external::bind_holocom_buttons);
                if bound > 0 {
                    eprintln!("SWTOR HUD holocom: {bound} call button(s) ready");
                }
            }
            if let Ok(mut player) = self.player.lock() {
                player.mutate_with_update_context(
                    ruffle_core::external::inject_game_options_save_buttons,
                );
            }
            // For a stretch of time rather than for a number of ticks: the
            // HUD now ticks at the movie's own 30 fps, where four ticks would
            // be 133 ms instead of the 64 ms they were.
            if let Some(until) = self.panel_fixup_until {
                if Instant::now() < until {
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
                        && let Ok(mut player) = self.player.lock()
                    {
                        // The walk reports how many windows it just filled, so
                        // the wait from asking for a panel to having its
                        // content is logged rather than guessed.
                        let filled = player.mutate_with_update_context(|context| {
                            let filled = ruffle_core::external::reveal_loaded_panel_windows(context);
                            ruffle_core::external::fix_stretched_edit_texts(context);
                            filled
                        });
                        if filled > 0 {
                            // A window that just filled can start a nested panel
                            // loading, so give the sweep another stretch of time.
                            self.panel_fixup_until = Some(Instant::now() + PANEL_FIXUP_PATIENCE);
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
            let pending_opts: Vec<_> =
                std::mem::take(&mut self.bridge.borrow_mut().pending_gui_options);
            for (bucket, opt, val) in pending_opts {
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
            let pending_saved = self.bridge.borrow_mut().pending_profile_saved.take();
            if let Some(name) = pending_saved {
                self.invoke("onChangedGUIProfileName", vec![Value::String(name)]);
            }
            let pending_load = self.bridge.borrow_mut().pending_profile_load.take();
            if let Some(name) = pending_load {
                let builtin_stem = self
                    .game
                    .default_profiles()
                    .into_iter()
                    .find(|(d, f)| f.eq_ignore_ascii_case(&name) || d.eq_ignore_ascii_case(&name))
                    .map(|(_, f)| f);
                if let Some(stem) = builtin_stem {
                    self.apply_profile(&stem);
                } else if let Some(xml) = self.game.profile_raw(&name) {
                    self.apply_profile("default");
                    self.apply_profile_xml(&xml);
                    self.invoke("onChangedGUIProfileName", vec![Value::String(name)]);
                } else if let Some(path) = find_user_profile_path(&self.game, &name)
                    && let Ok(xml) = std::fs::read_to_string(path)
                {
                    self.apply_profile("default");
                    self.apply_profile_xml(&xml);
                    self.invoke("onChangedGUIProfileName", vec![Value::String(name)]);
                }
            }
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

    /// Replay a shipped GUI profile (with version migrations), as the game's
    /// `loadGUIProfile` does.
    pub fn apply_profile(&mut self, name: &str) {
        self.bridge.borrow_mut().profile_edits.clear();
        if let Some(xml) = self.game.profile_raw(name) {
            self.apply_profile_xml(&xml);
        } else {
            self.apply_profile_options(self.game.profile(name));
        }
        if let Ok(mut player) = self.player.lock() {
            player.mutate_with_update_context(|ctx| {
                ruffle_core::external::set_current_gui_profile_name(ctx, name);
            });
        }
        self.invoke(
            "onChangedGUIProfileName",
            vec![Value::String(name.to_string())],
        );
    }

    /// Push conversation state changes into SWTOR's `ConversationState`,
    /// `ConversationSubtitles`, and `ConversationResponse` movies.
    pub fn apply_dialog(&mut self, prev: &dialog::DialogState, next: &dialog::DialogState) {
        self.bridge.borrow_mut().in_conversation = next.active;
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

    /// Update the HUD's `GlobalScale` option (`1.0` = 100%).
    pub fn set_global_scale(&mut self, scale: f64) {
        self.call(
            PROFILE_MANAGER,
            "handleGUIOptionChange",
            vec![
                Value::String("Global".to_string()),
                Value::String("GlobalScale".to_string()),
                Value::Number(scale),
                Value::Bool(false),
            ],
        );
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
        // Before the HUD is ready the window has not read its options yet,
        // and it reads the new ones when it does.
        if !changed.is_empty() && self.stage == Stage::Ready {
            self.dispatch("refreshOption", changed);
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
        let specs: Vec<ruffle_core::external::MenubarCategorySpec> = menubar::MenubarCategory::ALL
            .iter()
            .map(|cat| {
                let i = *cat as usize;
                let entries = config.items[i]
                    .iter()
                    .filter_map(|id| menubar::find_item(id))
                    .map(|def| ruffle_core::external::MenubarEntrySpec {
                        id: def.id.to_string(),
                        label: def.label.to_string(),
                        is_custom: def.is_custom,
                        const_name: def.const_name.map(str::to_string),
                    })
                    .collect();
                ruffle_core::external::MenubarCategorySpec {
                    field: cat.as2_field().to_string(),
                    handler: cat.as2_select_handler().to_string(),
                    enabled: config.enabled[i],
                    entries,
                }
            })
            .collect();
        let Ok(mut player) = self.player.lock() else {
            return false;
        };
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::apply_avm1_menubar(ctx, &specs)
        })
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
            self.call(
                PROFILE_MANAGER,
                "handleGUIOptionChange",
                vec![
                    Value::String(option.bucket),
                    Value::String(option.option),
                    value,
                    Value::Bool(false),
                ],
            );
        }
        self.enable_movable_windows();
    }

    /// Enable SWTOR's "Enable Movable Secondary Windows" option so secondary
    /// windows (Character Sheet, Inventory, Abilities, Mission Log, etc.) can
    /// be dragged by their title bars like PreferencesWindow.
    fn enable_movable_windows(&mut self) {
        self.bridge.borrow_mut().profile_edits.insert(
            ("Global".to_string(), "EnableMovableWindows".to_string()),
            "true".to_string(),
        );
        self.call(
            PROFILE_MANAGER,
            "handleGUIOptionChange",
            vec![
                Value::String("Global".into()),
                Value::String("EnableMovableWindows".into()),
                Value::Bool(true),
                Value::Bool(false),
            ],
        );
        if let Ok(mut player) = self.player.lock() {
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
            ])
            .collect();
        // Its instance listens for the event; the HUD makes it on first use.
        self.call("as.UI.GUIOptions", "getGUIOptions", Vec::new());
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
        let removed: Vec<Value> = prev
            .iter()
            .filter(|old| !missions.iter().any(|m| m.id == old.id))
            .flat_map(|old| [Value::Number(f64::from(old.id)), Value::Number(owner_id)])
            .collect();
        if !removed.is_empty() {
            self.invoke("onRemoveQuests", removed);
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
        let updated: Vec<Value> = missions
            .iter()
            .flat_map(|m| [Value::Number(f64::from(m.id)), Value::Number(owner_id)])
            .collect();
        if !updated.is_empty() {
            self.invoke("onUpdateQuests", updated);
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

    pub fn set_ability_tabs(&self, tabs: Vec<panels::AbilityTabEntry>) {
        self.game.set_ability_tabs(tabs);
    }

    pub fn set_collections_arc(&self, collections: Arc<collections::Collections>) {
        self.game.set_collections_arc(collections);
    }

    pub fn set_collections(&self, collections: collections::Collections) {
        self.set_collections_arc(Arc::new(collections));
    }

    /// Update a live `img://rtt_*` render target (portraits, minimap, world map)
    /// both for future `loadBitmap` calls and in-place on already-loaded bitmaps.
    pub fn set_dynamic_image(&mut self, address: &str, image: game::Image) {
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
        let Some(blitter) = self.live_blitter.as_mut() else {
            return 0;
        };
        let Ok(mut player) = self.player.lock() else {
            return 0;
        };
        let mut written = 0;
        for image in live {
            let targets: Vec<wgpu::Texture> = player.mutate_with_update_context(|ctx| {
                let list = ctx.external_interface.rtt_bitmap_list(&image.address);
                list.iter()
                    .map(|bitmap| {
                        let handle = bitmap.bitmap_handle(ctx.gc_context, &mut *ctx.renderer);
                        ruffle_render_wgpu::as_texture(&handle)
                            .wgpu_texture()
                            .clone()
                    })
                    .collect()
            });
            blitter.draw(&image.texture, &targets);
            written += targets.len();
            if !targets.is_empty() && image.address.contains("rtt_csheet") {
                PREVIEW_IMAGES_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if written > 0 {
            player.request_render();
        }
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
                let carried = self.dragger_carries();
                self.left_press = Some((x, y, carried));
            }
            Mouse::Up { right: false, .. } => self.bridge.borrow_mut().drag_ended = false,
            _ => {}
        }
        self.mouse_event(input);
        // A carried icon let go over the HUD where nothing takes it (a
        // window's background): the drag is cancelled, as dropping it back
        // on its own slot does. Only an icon picked up by this very click
        // (pressed and let go in place) stays on the cursor.
        if let Mouse::Up { x, y, right: false } = input
            && let Some((px, py, carried)) = self.left_press.take()
            && !self.bridge.borrow().drag_ended
            && (carried || (x - px).hypot(y - py) > 4.0)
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
            // unplaced.
            if left_release {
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
            self.queued.push_back((false, name.to_string(), args));
        }
    }

    /// Call one of the HUD's own game functions directly, such as
    /// `updatePlayerAbilityTimers`. Most of them only pass their arguments
    /// on as an event, which [`FlashHud::invoke`] does, but a few act
    /// themselves. Calls made before the HUD is ready wait for it.
    pub fn invoke_function(&mut self, name: &str, args: Vec<Value>) {
        if self.stage == Stage::Ready {
            self.call(INVOKE_FUNCTIONS, name, args);
        } else {
            self.queued.push_back((true, name.to_string(), args));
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
        self.call(
            INVOKES,
            "dispatchInvokeEvent",
            vec![Value::String(name.into()), Value::List(args)],
        );
        if dragger && self.awaiting_dragger.is_some() {
            self.release_held_mouse();
        }
    }

    /// Call `method` on the ActionScript object at `path`.
    pub fn call(&mut self, path: &str, method: &str, args: Vec<Value>) -> Option<Value> {
        if matches!(args.first(), Some(Value::Bool(true)))
            && let Some(label) = panel_label(method)
        {
            self.panel_open_at = Some((label, Instant::now()));
        }
        let mut player = self.player.lock().ok()?;
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::call_avm1_path(ctx, path, method, args)
        })
    }

    /// Tints a unit's Flash castbar (`BarWithTail.setColor`) to distinguish
    /// uninterruptible casts (`0x788898`) from interruptible casts (`0xffffff`).
    pub fn set_cast_interruptible(&mut self, unit_id: u32, interruptible: bool) {
        let color = cast_bar_color(interruptible);
        let args = vec![Value::Number(f64::from(color))];
        for path in cast_bar_paths(unit_id) {
            if self.call(&path, "setColor", args.clone()).is_some() {
                break;
            }
        }
    }

    /// Set a variable the HUD watches, such as one of `api.vars`.
    pub fn set(&mut self, path: &str, name: &str, value: Value) -> bool {
        let Ok(mut player) = self.player.lock() else {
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
        self.start_panel_fixup();
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor,
            });
        }
    }

    /// The four panels build their window and load their content movie the
    /// first time they open, which leaves an empty window for about a quarter
    /// of a second. Opening each one for a frame while the movie is still
    /// settling builds it while nothing is being drawn, so the first real open
    /// has nothing to load.
    fn warm_panel(&mut self, tick: u32) {
        if let Some(event) = self.warming.take() {
            self.call(INVOKE_FUNCTIONS, event, vec![Value::Bool(false)]);
        }
        if !self.custom_functions_ready {
            return;
        }
        if let Some((event, _)) = PANEL_EVENTS.get(tick as usize) {
            self.call(INVOKE_FUNCTIONS, event, vec![Value::Bool(true)]);
            self.warming = Some(*event);
        }
    }

    /// Keep the panel reveal and stretched-text repairs running until the
    /// panel's content has had time to load, and sweep on the next tick.
    fn start_panel_fixup(&mut self) {
        self.panel_fixup_until = Some(Instant::now() + PANEL_FIXUP_PATIENCE);
        self.panel_fixup_cadence = 0;
    }

    /// Whether this draw also repairs stretched panel text. The repair walks
    /// the whole display tree, so it runs every fourth draw only while a
    /// panel fixup window is active (`self.panel_fixup_until.is_some()`).
    fn take_fixup_slot(&mut self) -> bool {
        if self.panel_fixup_until.is_none() {
            return false;
        }
        if self.fixup_draws == 0 {
            self.fixup_draws = 3;
            true
        } else {
            self.fixup_draws -= 1;
            false
        }
    }

    /// Draw the HUD directly onto the shared GPU device and blit it into a
    /// straight-alpha `Rgba8UnormSrgb` texture ready for the host UI.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu(&mut self) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView)> {
        let fix_up = self.take_fixup_slot();
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        if !player.needs_render() {
            return None;
        }
        if fix_up {
            player.mutate_with_update_context(ruffle_core::external::fix_stretched_edit_texts);
        }
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        let (texture, view) = blitter.blit(&target.texture, w, h);
        log_panel_drawn(&mut self.panel_open_at);
        Some((w, h, texture, view))
    }

    /// Draw the HUD straight into `target`, the host's own HUD image, and
    /// answer the size drawn. When `target.texture` is `Rgba8Unorm`, copies
    /// Ruffle's premultiplied output directly without a fullscreen render pass.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu_into_target(&mut self, target: &gpu_blit::DrawTarget) -> Option<(u32, u32)> {
        let fix_up = self.take_fixup_slot();
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        if !player.needs_render() {
            return None;
        }
        if fix_up {
            player.mutate_with_update_context(ruffle_core::external::fix_stretched_edit_texts);
        }
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let source = renderer.target();
        let (w, h) = (source.size.width, source.size.height);
        let texture = source.texture.clone();
        if target.texture.format() == wgpu::TextureFormat::Rgba8Unorm
            && target.width == w
            && target.height == h
        {
            blitter.copy_into(&texture, &target.texture, w, h);
        } else {
            blitter.blit_into(&texture, &target.view);
        }
        log_panel_drawn(&mut self.panel_open_at);
        Some((w, h))
    }

    /// Draw the HUD straight into `target`, the host's own HUD image, and
    /// answer the size drawn. There is nothing to copy afterwards.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_to_gpu_into(&mut self, target: &wgpu::TextureView) -> Option<(u32, u32)> {
        let fix_up = self.take_fixup_slot();
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        if !player.needs_render() {
            return None;
        }
        if fix_up {
            player.mutate_with_update_context(ruffle_core::external::fix_stretched_edit_texts);
        }
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let source = renderer.target();
        let (w, h) = (source.size.width, source.size.height);
        let texture = source.texture.clone();
        blitter.blit_into(&texture, target);
        log_panel_drawn(&mut self.panel_open_at);
        Some((w, h))
    }

    /// Draw the HUD and read it back into `out`, returning `(width, height)`.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render_into(&mut self, out: &mut Vec<u8>, premultiplied: bool) -> Option<(u32, u32)> {
        let fix_up = self.take_fixup_slot();
        let mut player = self.player.lock().ok()?;
        if !player.needs_render() {
            return None;
        }
        if fix_up {
            player.mutate_with_update_context(ruffle_core::external::fix_stretched_edit_texts);
        }
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        renderer.capture_frame_into(out, premultiplied)
    }

    /// Draw the HUD and read it back: width, height and straight RGBA rows.
    /// Returns `None` when Ruffle's stage has not changed since the last draw.
    pub fn render(&mut self) -> Option<(u32, u32, Vec<u8>)> {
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

/// Ruffle's process-wide hooks: movies served from the install, the `loc:`
/// text translator, and `img://` pictures. They can be set once per process.
fn install_hooks(game: &Arc<GameData>) -> Result<(), String> {
    ruffle_core::loader::SCALEFORM_LOAD_ORDER.store(true, std::sync::atomic::Ordering::Relaxed);
    let files = game.clone();
    let translator = game.clone();
    let served = ruffle_core::backend::navigator::LOCAL_FILES.set(Box::new(move |path| {
        let full = path.to_string_lossy();
        if let Some(idx) = full.find("/gfx/")
            && let Some(bytes) = files.movie(&full[idx..])
        {
            return Some(bytes.as_ref().clone());
        }
        let name = path.file_name()?.to_str()?;
        files.movie(name).map(|bytes| bytes.as_ref().clone())
    }));
    let translated = ruffle_core::external::TEXT_TRANSLATOR
        .set(Box::new(move |text| translator.translate(text)));
    let pictures = game.clone();
    let pictured = ruffle_core::external::IMAGE_PROVIDER.set(Box::new(move |address| {
        pictures
            .image(address)
            .map(|image| ruffle_core::external::HostImage {
                width: image.width,
                height: image.height,
                rgba: image.rgba.clone(),
            })
    }));
    if served.is_err() || translated.is_err() || pictured.is_err() {
        return Err("a flash HUD already runs in this process".into());
    }
    Ok(())
}

/// The HUD's Flash quality: how smoothly its text and shapes are drawn.
/// High anti-aliases glyph edges as Scaleform's glyph cache does (at Low,
/// "Sith" reads as "6ith" at 12 px) for about the same drawn-frame cost on
/// the HUD's own thread. `OPENHERO_HUD_QUALITY` (low, medium, high, best)
/// overrides it.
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

/// Identity white tint for interruptible castbars (`BarWithTail.setColor`).
pub const CAST_BAR_INTERRUPTIBLE_COLOR: u32 = 0xff_ff_ff;

/// Steel-blue/grey tint for uninterruptible castbars (`BarWithTail.setColor`).
pub const CAST_BAR_UNINTERRUPTIBLE_COLOR: u32 = 0x78_88_98;

/// Returns the 24-bit RGB `BarWithTail.setColor` tint for an interruptible
/// (`0xffffff`) or uninterruptible (`0x788898`) castbar.
pub fn cast_bar_color(interruptible: bool) -> u32 {
    if interruptible {
        CAST_BAR_INTERRUPTIBLE_COLOR
    } else {
        CAST_BAR_UNINTERRUPTIBLE_COLOR
    }
}

/// Returns candidate AVM1 dot paths to `BarWithTail` for `unit_id`'s castbar.
pub fn cast_bar_paths(unit_id: u32) -> Vec<String> {
    let mut paths = vec![format!(
        "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_castBarsMap.{unit_id}.m_castBar.m_castBar"
    )];
    match unit_id {
        1 => paths.push(
            "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar.m_castBar.m_castBar".to_string(),
        ),
        2 => paths.push(
            "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_targetCastBar.m_castBar.m_castBar".to_string(),
        ),
        _ => {}
    }
    paths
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

    #[test]
    fn cast_bar_color_and_paths_distinguish_uninterruptible_casts() {
        assert_eq!(cast_bar_color(true), CAST_BAR_INTERRUPTIBLE_COLOR);
        assert_eq!(cast_bar_color(false), CAST_BAR_UNINTERRUPTIBLE_COLOR);
        assert_eq!(
            cast_bar_paths(1),
            vec![
                "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_castBarsMap.1.m_castBar.m_castBar",
                "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar.m_castBar.m_castBar",
            ]
        );
        assert_eq!(
            cast_bar_paths(2),
            vec![
                "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_castBarsMap.2.m_castBar.m_castBar",
                "as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_targetCastBar.m_castBar.m_castBar",
            ]
        );
    }
}
