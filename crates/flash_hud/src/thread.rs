//! The HUD on a thread of its own.
//!
//! The HUD's ActionScript costs about 20 ms a movie frame, and drawing it and
//! reading it back costs 15 to 45 ms at 1920 by 1080. Neither may hold up the
//! game's frame, so the HUD runs here at its own pace. The host sends it
//! events and window sizes, and takes the newest finished frame whenever it
//! draws. A frame the host never took is simply replaced by the next one.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::backends::ClipboardBridge;
use crate::{FlashHud, GpuFrame, SharedGpu, Stage, SwfFontCache, Value, WindowHitRect};

/// One drawn HUD frame: straight RGBA rows.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Window bounds in logical stage coordinates, as drawn in this frame.
    pub rects: Arc<Vec<WindowHitRect>>,
    /// Counts up by one for each frame drawn.
    pub number: u64,
    /// When the HUD finished drawing it, so the host can report its age.
    pub drawn_at: Instant,
}

enum Command {
    Invoke(String, Vec<Value>),
    Function(String, Vec<Value>),
    ExternalCallback(String, Vec<Value>),
    Ability(u32, crate::game::Ability),
    Missions(f64, Vec<crate::panels::MissionEntry>),
    ReplayMissions(f64),
    MapInfo(crate::panels::MapInfo),
    CharSheet(crate::panels::CharacterSheetInfo),
    Item(crate::panels::ItemEntry),
    ItemSellValue(u32, u32),
    ItemArmorType(u32, String),
    ItemShieldStats(u32, f64, f64),
    BuybackItems(HashSet<u32>),
    VendorEnabled(bool),
    EquippedSlots(Vec<(u8, crate::panels::ItemEntry)>),
    Codex(
        Vec<crate::panels::CodexCategoryEntry>,
        Vec<crate::panels::CodexEntry>,
    ),
    Disciplines(Vec<crate::panels::DisciplineEntry>),
    Currencies(Vec<crate::panels::CurrencyEntry>),
    Collections(Arc<crate::collections::Collections>),
    Timer(u32, Option<crate::game::Timer>),
    Gcd(Option<crate::game::Timer>),
    Effect(u32, Option<crate::game::Effect>),
    CastTimer(u32, Option<crate::game::Timer>),
    CastInterruptible(u32, bool),
    Mouse(crate::Mouse),
    Key(crate::KeyInput),
    Profile(Option<String>),
    Scale(f64),
    LayoutOverrides(Vec<crate::game::ProfileOption>),
    Options(crate::OpenHeroOptions),
    Menubar(crate::menubar::MenubarConfig),
    Dialog(crate::dialog::DialogState),
    DialogSkip(bool),
    Resize(u32, u32, Option<f64>),
    /// The game wants a frame drawn for the frame it is about to show.
    Draw,
    Inspect(
        Option<String>,
        std::sync::mpsc::SyncSender<Vec<crate::UiElement>>,
    ),
    /// The root movie, and the count of root changes it makes.
    ChangeRoot(&'static str, u64),
    Call(String, String, Vec<Value>),
    /// Set a member of the object at a path (`as.VariablesPlayer`).
    Set(String, String, Value),
    CompanionState(crate::ext::companion::CompanionHudState),
    AllianceState(crate::ext::alliance::AllianceHudState),
    OpenCustomMenu(crate::MenuSpec),
    PatchCustomMenu(String, Vec<crate::MenuPatch>),
    SetCustomMenuVisible(String, bool),
    UnmountCustomMenu(String),
    RegisterCustomMovie(String, Arc<Vec<u8>>),
    UnregisterCustomMovie(String),
    RegisterCustomAsset(String, Arc<Vec<u8>>),
    UnregisterCustomAsset(String),
    Stop,
}

type Outbox = Arc<Mutex<Vec<(String, Vec<Value>)>>>;

/// Bounded command channel capacity for the HUD thread.
const HUD_COMMAND_BOUND: usize = 4096;
/// Bounded command channel capacity for the nameplate thread.
const NP_COMMAND_BOUND: usize = 512;
/// Maximum time `HudThread::drop` waits for worker threads to exit.
const DROP_JOIN_TIMEOUT: Duration = Duration::from_millis(250);
/// 60 Hz cadence while nameplates are active.
const NP_ACTIVE_INTERVAL: Duration = Duration::from_millis(16);

/// What the host keeps: a way to send, and the slot the newest frame lands in.
pub struct HudThread {
    commands: Option<SyncSender<Command>>,
    pending_images: Arc<Mutex<HashMap<String, crate::game::Image>>>,
    clipboard: ClipboardBridge,
    latest: Arc<Mutex<Option<Frame>>>,
    latest_gpu: Arc<Mutex<Option<GpuFrame>>>,
    /// How many times the host has asked for another root movie. The HUD
    /// thread hands over no frame until the movie it runs is that one, so a
    /// picture of the old movie is never taken for the new one's.
    root_wanted: Arc<AtomicU64>,
    latest_nameplates: Arc<Mutex<Option<Frame>>>,
    latest_nameplates_gpu: Arc<Mutex<Option<GpuFrame>>>,
    recycle: Arc<Mutex<Option<Vec<u8>>>>,
    status: Arc<Mutex<Status>>,
    cursor_over: Arc<AtomicBool>,
    hit_rects: Arc<Mutex<Arc<Vec<WindowHitRect>>>>,
    text_focus: Arc<AtomicBool>,
    /// What the movie has open (`MovieWindows::to_bits`).
    movie_windows: Arc<AtomicU64>,
    text_release: Mutex<Option<Instant>>,
    prefs_dock: Arc<Mutex<crate::PrefsDockState>>,
    /// Commands the HUD sent for the host, oldest first.
    outbox: Outbox,
    /// Unhandled `fscommand` calls (`_SF_GFx_OnFsCommand`), oldest first.
    fs_outbox: Arc<Mutex<Vec<(String, String)>>>,
    /// Custom menu events (`cmdOpenHeroCustomEvent`), oldest first (`BR-01`).
    custom_events_outbox: Arc<Mutex<Vec<crate::CustomMenuEvent>>>,
    /// Options the movie was given for the windows the host draws.
    layout_changes: crate::LayoutChanges,
    /// Whether the nameplates' picture shows any plate.
    nameplates_visible: Arc<AtomicBool>,
    /// Cached `NameplateMaximumDistance` read from SWTOR's configuration.
    nameplate_max_distance: Arc<Mutex<f32>>,
    companion_state: Arc<Mutex<crate::ext::companion::CompanionHudState>>,
    alliance_state: Arc<Mutex<crate::ext::alliance::AllianceHudState>>,
    np_commands: Option<SyncSender<NpCommand>>,
    np_handle: Option<std::thread::JoinHandle<()>>,
    /// When the last click, key or wheel turn went to the HUD, so the frame
    /// drawn in answer to it can be timed.
    input_sent: Arc<Mutex<Option<Instant>>>,
    /// The host's HUD image, published by the render world each frame once it
    /// exists, so a frame is drawn straight into it and never copied.
    draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>>,
    /// While set, frames are handed to the host to copy instead of landing in
    /// its image whenever they are done, so the host can show each one
    /// together with its own panels laid out from the same frame.
    host_presents: Arc<AtomicBool>,
    /// The number of the last frame drawn straight into the host's image.
    last_in_image: Arc<Mutex<u64>>,
    /// The host's nameplates image, published by the render world each frame
    /// once it exists, so nameplates draw straight into it and never copy.
    nameplates_draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>>,
    /// The host's live pictures on the shared GPU (the 3D previews),
    /// published by the render world each frame while they show.
    live_images: LiveSlot,
    paused: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Where the host publishes its live pictures for the HUD thread.
pub type LiveSlot = Arc<Mutex<Vec<crate::live_image::LiveImage>>>;

/// How the HUD thread is doing, for the host's log and debug text.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub ready: bool,
    pub failed: Option<String>,
    /// The mean cost of the last second of work, in milliseconds.
    pub tick_ms: f32,
    pub render_ms: f32,
    /// How long the input that the last drawn frame answered waited for it.
    pub input_to_draw_ms: f32,
}

/// The shortest gap between two drawn frames, unless an input forces one.
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// How often a resting HUD is looked at for a change. The first changed
/// picture brings the full rate back, so an animation that starts by itself
/// is late by at most this much.
const IDLE_FRAME_INTERVAL: Duration = Duration::from_millis(100);

/// How long the HUD keeps its full rate after a command or a changed picture.
const ACTIVE_HOLD: Duration = Duration::from_millis(500);

/// The shortest gap between two HUD ticks. `ui_hud` is authored at 30 fps and
/// the panel movies at 24, so ticking faster only repeats the work around the
/// movie's own frames; the host's draw requests do not need a tick at all.
const TICK_GAP_MIN: Duration = Duration::from_millis(33);
/// The longest gap, so a movie that reports no frame due cannot stall the
/// rest of the thread, such as the dock poll.
const TICK_GAP_MAX: Duration = Duration::from_millis(250);

/// How long to wait before the movie's next frame, kept between
/// [`TICK_GAP_MIN`] and [`TICK_GAP_MAX`].
fn next_tick_gap(movie: Duration) -> Duration {
    movie.clamp(TICK_GAP_MIN, TICK_GAP_MAX)
}

impl HudThread {
    /// Start the HUD. `open` runs on the new thread and opens the install
    /// there, because the HUD's player cannot move between threads.
    pub fn start(
        open: impl FnOnce() -> Result<tor_vfs::Install, String> + Send + 'static,
        width: u32,
        height: u32,
    ) -> Self {
        Self::start_with_fonts(open, width, height, None)
    }

    /// Start the HUD, reusing pre-converted `swtor_fonts` SWF bytes when
    /// available so `swtor_fonts.gfx` is only converted once at startup.
    pub fn start_with_fonts(
        open: impl FnOnce() -> Result<tor_vfs::Install, String> + Send + 'static,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
    ) -> Self {
        Self::start_with_shared_gpu(open, width, height, font_swf, None)
    }

    /// Start the HUD, optionally sharing the host's `wgpu` device so rendered
    /// frames stay on the GPU with zero CPU readback.
    pub fn start_with_shared_gpu(
        open: impl FnOnce() -> Result<tor_vfs::Install, String> + Send + 'static,
        width: u32,
        height: u32,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
    ) -> Self {
        Self::start_with_shared_gpu_and_scale(open, width, height, 1.0, font_swf, shared_gpu)
    }

    /// Start the HUD reusing an already-opened `Arc<tor_vfs::Install>`
    /// (avoids opening a second archive install on the HUD thread).
    pub fn start_with_install(
        install: Arc<tor_vfs::Install>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
    ) -> Self {
        Self::start_with_game_open(
            move || Ok(crate::GameData::from_install(install)),
            width,
            height,
            scale_factor,
            font_swf,
            shared_gpu,
        )
    }

    /// Start the HUD at physical dimensions `(width, height)` and DPI
    /// `scale_factor`, optionally sharing the host's `wgpu` device.
    pub fn start_with_shared_gpu_and_scale(
        open: impl FnOnce() -> Result<tor_vfs::Install, String> + Send + 'static,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
    ) -> Self {
        Self::start_with_game_open(
            move || open().map(crate::GameData::new),
            width,
            height,
            scale_factor,
            font_swf,
            shared_gpu,
        )
    }

    fn start_with_game_open(
        open_game: impl FnOnce() -> Result<Arc<crate::GameData>, String> + Send + 'static,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<Vec<u8>>,
        shared_gpu: Option<SharedGpu>,
    ) -> Self {
        let scale_factor = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let (commands, receiver) = sync_channel(HUD_COMMAND_BOUND);
        let pending_images: Arc<Mutex<HashMap<String, crate::game::Image>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let clipboard = ClipboardBridge::with_wayland_worker();
        let latest = Arc::new(Mutex::new(None));
        let latest_gpu = Arc::new(Mutex::new(None));
        let root_wanted = Arc::new(AtomicU64::new(0));
        let latest_nameplates = Arc::new(Mutex::new(None));
        let latest_nameplates_gpu = Arc::new(Mutex::new(None));
        let recycle = Arc::new(Mutex::new(None));
        let status = Arc::new(Mutex::new(Status::default()));
        let cursor_over = Arc::new(AtomicBool::new(false));
        let hit_rects = Arc::new(Mutex::new(Arc::new(Vec::new())));
        let text_focus = Arc::new(AtomicBool::new(false));
        let movie_windows = Arc::new(AtomicU64::new(0));
        let hud_movie_windows = movie_windows.clone();
        let prefs_dock = Arc::new(Mutex::new(crate::PrefsDockState::default()));
        let outbox = Arc::new(Mutex::new(Vec::new()));
        let layout_changes = crate::LayoutChanges::default();
        let hud_layout_changes = layout_changes.clone();
        let fs_outbox = Arc::new(Mutex::new(Vec::new()));
        let custom_events_outbox = Arc::new(Mutex::new(Vec::new()));
        let nameplates_visible = Arc::new(AtomicBool::new(false));
        let nameplate_max_distance = Arc::new(Mutex::new(
            crate::nameplates::NameplateConfig::default().maximum_distance,
        ));
        let companion_state = Arc::new(Mutex::new(
            crate::ext::companion::CompanionHudState::default(),
        ));
        let alliance_state =
            Arc::new(Mutex::new(crate::ext::alliance::AllianceHudState::default()));
        let font_cache: Option<Arc<SwfFontCache>> = font_swf
            .as_deref()
            .and_then(|bytes| SwfFontCache::from_swf_bytes(bytes).ok())
            .map(Arc::new);
        // The nameplates' own thread: a camera's turn reaches the screen
        // in the same frame, whatever the rest of the HUD is busy with.
        let (np_commands, np_receiver) = sync_channel(NP_COMMAND_BOUND);
        let nameplates_draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>> =
            Arc::new(Mutex::new(None));
        let shutdown = Arc::new(AtomicBool::new(false));
        let paused = Arc::new((Mutex::new(false), Condvar::new()));
        // The Bevy nameplates need neither this thread nor its movie. The
        // receiver is dropped then, and whatever is sent to it is lost.
        let np_handle = if crate::flash_unit_frames() {
            let (np_slot, np_gpu_slot, np_target, np_visible, np_paused, np_shutdown) = (
                latest_nameplates.clone(),
                latest_nameplates_gpu.clone(),
                nameplates_draw_target.clone(),
                nameplates_visible.clone(),
                paused.clone(),
                shutdown.clone(),
            );
            let (fonts, cache, gpu) = (font_swf.clone(), font_cache.clone(), shared_gpu.clone());
            std::thread::Builder::new()
                .name("flash nameplates".into())
                .spawn(move || {
                    run_nameplates(
                        np_receiver,
                        width,
                        height,
                        scale_factor,
                        cache,
                        fonts,
                        gpu,
                        np_slot,
                        np_gpu_slot,
                        np_target,
                        np_visible,
                        np_paused,
                        np_shutdown,
                    )
                })
                .ok()
        } else {
            drop(np_receiver);
            None
        };
        let np_tx = np_commands.clone();
        let input_sent: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>> =
            Arc::new(Mutex::new(None));
        let host_presents = Arc::new(AtomicBool::new(false));
        let last_in_image = Arc::new(Mutex::new(0));
        let (presents_flag, in_image_slot) = (host_presents.clone(), last_in_image.clone());
        let live_images: LiveSlot = Arc::new(Mutex::new(Vec::new()));
        let live_slot = live_images.clone();
        let (
            slot,
            gpu_slot,
            pool,
            report,
            over_flag,
            rects_slot,
            focus_flag,
            dock_slot,
            mail,
            fs_mail,
            custom_events_mail,
            np_dist_slot,
            in_mail,
            target_slot,
            images_slot,
            hud_clipboard,
            companion_slot,
            alliance_slot,
        ) = (
            latest.clone(),
            latest_gpu.clone(),
            recycle.clone(),
            status.clone(),
            cursor_over.clone(),
            hit_rects.clone(),
            text_focus.clone(),
            prefs_dock.clone(),
            outbox.clone(),
            fs_outbox.clone(),
            custom_events_outbox.clone(),
            nameplate_max_distance.clone(),
            input_sent.clone(),
            draw_target.clone(),
            pending_images.clone(),
            clipboard.clone(),
            companion_state.clone(),
            alliance_state.clone(),
        );
        let hud_paused = paused.clone();
        let hud_shutdown = shutdown.clone();
        let hud_root_wanted = root_wanted.clone();
        let handle = std::thread::Builder::new()
            .name("flash hud".into())
            .spawn(move || {
                let np_fonts = font_swf.clone();
                let np_cache = font_cache.clone();
                let np_gpu = shared_gpu.clone();
                let hud = open_game().and_then(|game| {
                    FlashHud::new_with_game(
                        game,
                        width,
                        height,
                        scale_factor,
                        font_cache,
                        font_swf,
                        shared_gpu,
                        hud_clipboard.clone(),
                    )
                });
                match hud {
                    Ok(mut hud) => {
                        hud.layout_changes = hud_layout_changes;
                        hud.host_draws_windows = !crate::flash_unit_frames();
                        if let Ok(mut d) = np_dist_slot.lock() {
                            *d = hud.game().nameplate_config().maximum_distance;
                        }
                        run(
                            hud,
                            width,
                            height,
                            scale_factor,
                            np_cache,
                            np_fonts,
                            np_gpu,
                            hud_clipboard,
                            receiver,
                            images_slot,
                            slot,
                            gpu_slot,
                            np_tx,
                            pool,
                            report,
                            over_flag,
                            rects_slot,
                            focus_flag,
                            hud_movie_windows,
                            dock_slot,
                            mail,
                            fs_mail,
                            custom_events_mail,
                            in_mail,
                            target_slot,
                            presents_flag,
                            in_image_slot,
                            live_slot,
                            companion_slot,
                            alliance_slot,
                            hud_paused,
                            hud_shutdown,
                            hud_root_wanted,
                        )
                    }
                    Err(error) => {
                        eprintln!("flash hud: {error}");
                        if let Ok(mut s) = report.lock() {
                            s.failed = Some(error);
                        }
                    }
                }
            })
            .ok();
        Self {
            commands: Some(commands),
            pending_images,
            clipboard,
            latest,
            latest_gpu,
            root_wanted,
            latest_nameplates,
            latest_nameplates_gpu,
            recycle,
            status,
            cursor_over,
            hit_rects,
            text_focus,
            movie_windows,
            text_release: Mutex::new(None),
            prefs_dock,
            outbox,
            fs_outbox,
            custom_events_outbox,
            layout_changes,
            nameplates_visible,
            nameplate_max_distance,
            companion_state,
            alliance_state,
            np_commands: Some(np_commands),
            np_handle,
            input_sent,
            draw_target,
            host_presents,
            last_in_image,
            nameplates_draw_target,
            live_images,
            paused,
            shutdown,
            handle,
        }
    }

    /// Pauses or resumes Ruffle ticking and GPU rendering on the HUD and
    /// nameplate worker threads (e.g. while a pure Bevy screen owns the view).
    pub fn set_paused(&self, paused: bool) {
        let (lock, cvar) = &*self.paused;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if *guard != paused {
            *guard = paused;
            cvar.notify_all();
        }
    }

    /// Non-blocking command send so a stalled HUD thread never freezes the host.
    fn try_send_command(&self, cmd: Command) {
        if let Some(tx) = &self.commands {
            let _ = tx.try_send(cmd);
        }
    }

    /// Non-blocking command send to the nameplate thread.
    fn try_send_np_command(&self, cmd: NpCommand) {
        if let Some(tx) = &self.np_commands {
            let _ = tx.try_send(cmd);
        }
    }

    /// Ask the HUD to draw one frame for the frame the game is about to show.
    /// The send wakes the HUD thread from its wait, so a request is answered
    /// at once instead of at the next cadence tick.
    pub fn request_frame(&self) {
        self.try_send_command(Command::Draw);
    }

    /// Lock-free (5 ns `Arc::clone`) Z-ordered (front-to-back) visible window
    /// bounding rectangles in logical stage coordinates, published after each
    /// HUD frame.
    pub fn window_hit_rects(&self) -> Arc<Vec<WindowHitRect>> {
        self.hit_rects.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Hit-test a logical stage coordinate against the latest published window
    /// bounding rectangles without blocking on the HUD thread.
    pub fn hit_test_rects(&self, x: crate::LogicalPx, y: crate::LogicalPx) -> bool {
        let x = f64::from(x.get());
        let y = f64::from(y.get());
        self.window_hit_rects()
            .iter()
            .any(|r| x >= r.x_min && x <= r.x_max && y >= r.y_min && y <= r.y_max)
    }

    /// Feed clipboard text from the host into the non-blocking clipboard bridge.
    pub fn set_clipboard(&self, text: String) {
        self.clipboard.set_text(text);
    }

    /// Drain any clipboard text written by ActionScript (`System.setClipboard`).
    pub fn take_clipboard_copy(&self) -> Option<String> {
        self.clipboard.take_pending_write()
    }

    /// Invoke an `ExternalInterface.addCallback` handler registered by ActionScript.
    pub fn call_external_callback(&self, name: &str, args: Vec<Value>) {
        self.try_send_command(Command::ExternalCallback(name.to_string(), args));
    }

    /// Whether the host copies each frame into its image itself, so the HUD's
    /// windows never move on screen before the host's panels docked in them.
    /// Otherwise a frame lands in the image as soon as it is drawn.
    pub fn set_host_presents(&self, on: bool) {
        self.host_presents.store(on, Ordering::Relaxed);
    }

    /// The number of the last frame drawn straight into the host's image. The
    /// host holds the lock while it copies a frame there, and leaves out a
    /// frame older than this one.
    pub fn last_in_image_slot(&self) -> Arc<Mutex<u64>> {
        self.last_in_image.clone()
    }

    /// The slot the host publishes its HUD image in, so frames are drawn
    /// straight into that image instead of into a texture it then copies.
    pub fn draw_target_slot(&self) -> Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>> {
        self.draw_target.clone()
    }

    /// The slot the host publishes its nameplates image in, so nameplates draw
    /// straight into that image instead of into a texture it then copies.
    pub fn nameplates_draw_target_slot(&self) -> Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>> {
        self.nameplates_draw_target.clone()
    }

    /// The slot the host publishes its live GPU pictures in (the 3D
    /// previews): each HUD frame writes them into the movie's bitmaps on the
    /// GPU, and the HUD draws every frame the game asks for while any shows.
    pub fn live_image_slot(&self) -> LiveSlot {
        self.live_images.clone()
    }

    /// The slot the newest GPU-resident nameplate frame lands in. The render
    /// world takes a frame from it in `Prepare`, so a frame finished after
    /// `show_nameplates` ran is still copied into the frame being drawn.
    pub fn nameplate_gpu_frame_slot(&self) -> Arc<Mutex<Option<GpuFrame>>> {
        self.latest_nameplates_gpu.clone()
    }

    /// Remember when a click, key or wheel turn went to the HUD.
    fn note_input(&self) {
        if let Ok(mut slot) = self.input_sent.lock() {
            *slot = Some(Instant::now());
        }
    }

    /// Whether a HUD text field has the keyboard (typing, not keybinds), as
    /// of the last frame the HUD thread ran. Also true for a moment after
    /// Enter or Escape ended the typing.
    pub fn text_focused(&self) -> bool {
        if self.text_focus.load(Ordering::Relaxed) {
            return true;
        }
        self.text_release
            .lock()
            .map(|r| r.is_some_and(|t| t > Instant::now()))
            .unwrap_or(false)
    }

    /// What the movie itself has open, as of the last time the HUD thread
    /// asked it. Nothing is open while a movie loads.
    pub fn movie_windows(&self) -> crate::MovieWindows {
        crate::MovieWindows::from_bits(self.movie_windows.load(Ordering::Acquire))
    }

    /// Whether the last mouse position hit a visible Flash HUD element.
    pub fn cursor_over(&self) -> bool {
        self.cursor_over.load(Ordering::Relaxed)
    }

    /// Non-blocking hit-test against the cached stage hover state.
    pub fn hits_stage(&self) -> bool {
        self.cursor_over()
    }

    /// Take the newest GPU-resident frame drawn by Ruffle, if any.
    pub fn take_gpu_frame(&self) -> Option<GpuFrame> {
        self.latest_gpu.lock().ok()?.take()
    }

    /// Update projected 3D-to-2D actor nameplates hosted by `bwaui_nameplates.gfx`.
    pub fn set_nameplates(&self, entries: Vec<crate::nameplates::NameplateEntry>) {
        if let Some(tx) = &self.np_commands {
            let _ = tx.try_send(NpCommand::Entries(entries));
        }
    }

    /// Whether the nameplates' picture shows any plate. Without one the host
    /// need not lay it over the window.
    pub fn nameplates_visible(&self) -> bool {
        self.nameplates_visible.load(Ordering::Relaxed)
    }

    /// Take the newest GPU-resident nameplate frame, if any.
    pub fn take_nameplates_gpu_frame(&self) -> Option<GpuFrame> {
        self.latest_nameplates_gpu.lock().ok()?.take()
    }

    /// Take the newest CPU-readback nameplate frame, if any.
    pub fn take_nameplates_frame(&self) -> Option<Frame> {
        self.latest_nameplates.lock().ok()?.take()
    }

    /// Send one game event, such as `setCharacterHealth`.
    pub fn invoke(&self, name: &str, args: Vec<Value>) {
        self.try_send_command(Command::Invoke(name.to_string(), args));
    }

    /// Put an ability on the HUD under `id`, before the event that shows it.
    pub fn set_ability(&self, id: u32, ability: crate::game::Ability) {
        self.try_send_command(Command::Ability(id, ability));
    }

    /// Update a live `img://rtt_*` bitmap (portraits, minimap, world map).
    pub fn set_dynamic_image(&self, address: &str, image: crate::game::Image) {
        if let Ok(mut pending) = self.pending_images.lock() {
            pending.insert(address.to_string(), image);
        }
        self.try_send_command(Command::Draw);
    }

    /// Push the active mission list to `MissionTracker` and `LogWindow`.
    pub fn set_missions(&self, owner_id: f64, missions: Vec<crate::panels::MissionEntry>) {
        self.try_send_command(Command::Missions(owner_id, missions));
    }

    /// Replay all currently active missions to a newly opened `LogWindow`.
    pub fn replay_missions(&self, owner_id: f64) {
        self.try_send_command(Command::ReplayMissions(owner_id));
    }

    /// Update current area name/id/map metadata for `HudWorldMap`.
    pub fn set_map_info(&self, info: crate::panels::MapInfo) {
        self.try_send_command(Command::MapInfo(info));
    }

    /// Update player summary tooltips for `CharacterSheet`.
    pub fn set_char_sheet(&self, info: crate::panels::CharacterSheetInfo) {
        self.try_send_command(Command::CharSheet(info));
    }

    /// Register an item for `as.GetsItem` queries.
    pub fn set_item(&self, item: crate::panels::ItemEntry) {
        self.try_send_command(Command::Item(item));
    }

    /// Record the sell value in credits for `getsItemCost`.
    pub fn set_item_sell_value(&self, id: u32, sell_value: u32) {
        self.try_send_command(Command::ItemSellValue(id, sell_value));
    }

    /// Record the armor weight label for `getsItemArmorType`.
    pub fn set_item_armor_type(&self, id: u32, armor_type: String) {
        self.try_send_command(Command::ItemArmorType(id, armor_type));
    }

    /// Record the shield chance and absorption percentages for `getsItemStats`.
    pub fn set_item_shield_stats(&self, id: u32, chance_percent: f64, absorb_percent: f64) {
        self.try_send_command(Command::ItemShieldStats(id, chance_percent, absorb_percent));
    }

    /// Replace the active buyback item ID set for `getsItemIsBuyBack`.
    pub fn set_buyback_items(&self, ids: HashSet<u32>) {
        self.try_send_command(Command::BuybackItems(ids));
    }

    /// Update the cached vendor window open state answered by `guiIsVendorEnabled`.
    pub fn set_vendor_open(&self, open: bool) {
        self.try_send_command(Command::VendorEnabled(open));
    }

    /// Update the live equipped player gear snapshot answered by `getsPlayerEquipmentSlots`.
    pub fn set_equipped_slots(&self, slots: Vec<(u8, crate::panels::ItemEntry)>) {
        self.try_send_command(Command::EquippedSlots(slots));
    }

    /// Update Codex categories and entries for the Codex panel.
    pub fn set_codex(
        &self,
        categories: Vec<crate::panels::CodexCategoryEntry>,
        entries: Vec<crate::panels::CodexEntry>,
    ) {
        self.try_send_command(Command::Codex(categories, entries));
    }

    /// Update available Discipline choices for the player's current class.
    pub fn set_disciplines(&self, list: Vec<crate::panels::DisciplineEntry>) {
        self.try_send_command(Command::Disciplines(list));
    }

    /// Update Currency tab entries for `getsGuiCurrency`.
    pub fn set_currencies(&self, list: Vec<crate::panels::CurrencyEntry>) {
        self.try_send_command(Command::Currencies(list));
    }

    /// Put the install's collection categories and items on the Collections
    /// window without cloning the shared `Arc`.
    pub fn set_collections_arc(&self, collections: Arc<crate::collections::Collections>) {
        self.try_send_command(Command::Collections(collections));
    }

    /// Put the install's collection categories and items on the Collections window.
    pub fn set_collections(&self, collections: crate::collections::Collections) {
        self.set_collections_arc(Arc::new(collections));
    }

    /// Start, restart or end (`None`) cooldown timer `id`.
    pub fn set_timer(&self, id: u32, timer: Option<crate::game::Timer>) {
        self.try_send_command(Command::Timer(id, timer));
    }

    /// Start or end the player's global cooldown, as the HUD's timers see
    /// it. The `setGlobalCooldownTime` event that starts the sweep is sent
    /// separately.
    pub fn set_gcd(&self, timer: Option<crate::game::Timer>) {
        self.try_send_command(Command::Gcd(timer));
    }

    /// Record or clear (`None`) an active buff or debuff for `as.GetsEffect`.
    pub fn set_effect(&self, id: u32, effect: Option<crate::game::Effect>) {
        self.try_send_command(Command::Effect(id, effect));
    }

    /// Record or clear (`None`) an active cast bar timer so idle frame skipping
    /// stays at 60 fps while any unit cast bar is animating.
    pub fn set_cast_timer(&self, unit_id: u32, timer: Option<crate::game::Timer>) {
        self.try_send_command(Command::CastTimer(unit_id, timer));
    }

    /// Tint unit `unit_id`'s Flash castbar to reflect whether its active cast
    /// can be interrupted.
    pub fn set_cast_interruptible(&self, unit_id: u32, interruptible: bool) {
        self.try_send_command(Command::CastInterruptible(unit_id, interruptible));
    }

    /// Call one of the HUD's own game functions directly (see
    /// [`FlashHud::invoke_function`]).
    pub fn invoke_function(&self, name: &str, args: Vec<Value>) {
        self.try_send_command(Command::Function(name.to_string(), args));
    }

    /// Pass mouse input to the HUD.
    pub fn mouse(&self, input: crate::Mouse) {
        if matches!(input, crate::Mouse::Move { .. }) {
            self.try_send_command(Command::Mouse(input));
            return;
        }
        self.note_input();
        self.try_send_command(Command::Mouse(input));
    }

    /// Pass keyboard, character, clipboard, or focus input to the HUD.
    pub fn key(&self, input: crate::KeyInput) {
        self.note_input();
        // Enter and Escape end the typing; the movie drops the focus a moment
        // later, so the same press must not also reach the keybinds.
        if self.text_focus.load(Ordering::Relaxed)
            && let crate::KeyInput::Down(d) = &input
            && matches!(
                d.logical_key,
                crate::LogicalKey::Named(crate::NamedKey::Enter | crate::NamedKey::Escape)
            )
            && let Ok(mut r) = self.text_release.lock()
        {
            *r = Some(Instant::now() + Duration::from_millis(250));
        }
        self.try_send_command(Command::Key(input));
    }

    /// Active `NameplateMaximumDistance` configured for floating nameplates.
    pub fn nameplate_max_distance(&self) -> f32 {
        self.nameplate_max_distance
            .lock()
            .map(|d| *d)
            .unwrap_or(crate::nameplates::NameplateConfig::default().maximum_distance)
    }

    /// Snapshot of the companion HUD state mirrored from `GameData`.
    pub fn companion_state(&self) -> crate::ext::companion::CompanionHudState {
        self.companion_state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Update the companion HUD state on `GameData` and in the non-blocking mirror.
    pub fn set_companion_state(&self, next: crate::ext::companion::CompanionHudState) {
        if let Ok(mut s) = self.companion_state.lock() {
            *s = next.clone();
        }
        self.try_send_command(Command::CompanionState(next));
    }

    /// Snapshot of the alliance HUD state mirrored from `GameData`.
    pub fn alliance_state(&self) -> crate::ext::alliance::AllianceHudState {
        self.alliance_state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Update the alliance HUD state on `GameData` and in the non-blocking mirror.
    pub fn set_alliance_state(&self, next: crate::ext::alliance::AllianceHudState) {
        if let Ok(mut s) = self.alliance_state.lock() {
            *s = next.clone();
        }
        self.try_send_command(Command::AllianceState(next));
    }

    /// Drain unhandled `fscommand` calls (`_SF_GFx_OnFsCommand`).
    pub fn take_fs_commands(&self) -> Vec<(String, String)> {
        self.fs_outbox
            .lock()
            .map(|mut o| std::mem::take(&mut *o))
            .unwrap_or_default()
    }

    /// Switch the HUD to `"default"` (`None`) or a saved profile XML (`Some`).
    pub fn set_profile(&self, xml: Option<String>) {
        self.try_send_command(Command::Profile(xml));
    }

    /// Hold some of the layout's options at other values for now (none: the
    /// player's own layout).
    pub fn set_layout_overrides(&self, overrides: Vec<crate::game::ProfileOption>) {
        self.try_send_command(Command::LayoutOverrides(overrides));
    }

    /// Change the HUD's `GlobalScale` (`1.0` = 100%).
    pub fn set_scale(&self, scale: f64) {
        self.try_send_command(Command::Scale(scale));
    }

    /// Update the OpenHero option values shown in `PreferencesWindow`.
    pub fn set_options(&self, options: crate::OpenHeroOptions) {
        self.try_send_command(Command::Options(options));
    }

    /// Apply `config` to `as.Menubar`.
    pub fn set_menubar(&self, config: crate::menubar::MenubarConfig) {
        self.try_send_command(Command::Menubar(config));
    }

    /// Push conversation dialog state (subtitles, choices, timer, status).
    pub fn set_dialog(&self, state: crate::dialog::DialogState) {
        self.try_send_command(Command::Dialog(state));
    }

    /// Forward a conversation skip key press/release (`onConvoSkip`).
    pub fn skip_dialog(&self, down: bool) {
        self.try_send_command(Command::DialogSkip(down));
    }

    /// Latest `PreferencesWindow` dock state (`OpenHero -> Menubar` page + rect).
    pub fn prefs_dock(&self) -> crate::PrefsDockState {
        self.prefs_dock.lock().map(|d| *d).unwrap_or_default()
    }

    /// The commands the HUD sent for the host since the last call, oldest
    /// first, such as `cmdAbilityActivate` when a slot is clicked.
    pub fn take_commands(&self) -> Vec<(String, Vec<Value>)> {
        self.outbox
            .lock()
            .map(|mut o| std::mem::take(&mut *o))
            .unwrap_or_default()
    }

    /// The options the interface movie was given for the windows the host
    /// draws, since the last call, oldest first.
    pub fn take_layout_changes(&self) -> Vec<crate::ProfileOption> {
        self.layout_changes
            .lock()
            .map(|mut c| std::mem::take(&mut *c))
            .unwrap_or_default()
    }

    /// Lay the HUD out for a new window size.
    /// Call `method` on the movie's object at `path` (such as `_global`'s
    /// `setShardName`).
    pub fn call(&self, path: &str, method: &str, args: Vec<Value>) {
        self.try_send_command(Command::Call(path.to_string(), method.to_string(), args));
    }

    /// Set `name` on the movie's object at `path`, as the game sets the
    /// HUD's variables (`as.VariablesPlayer`'s fields) before it announces
    /// them with an invoke.
    pub fn set_variable(&self, path: &str, name: &str, value: Value) {
        self.try_send_command(Command::Set(path.to_string(), name.to_string(), value));
    }

    /// Open or update a custom Flash menu (`MenuSpec`).
    pub fn open_custom_menu(&self, spec: crate::MenuSpec) {
        self.try_send_command(Command::OpenCustomMenu(spec));
    }

    /// Apply incremental widget patches to a mounted custom menu.
    pub fn patch_custom_menu(&self, menu_id: impl Into<String>, patches: Vec<crate::MenuPatch>) {
        self.try_send_command(Command::PatchCustomMenu(menu_id.into(), patches));
    }

    /// Show or hide a mounted custom menu.
    pub fn set_custom_menu_visible(&self, menu_id: impl Into<String>, visible: bool) {
        self.try_send_command(Command::SetCustomMenuVisible(menu_id.into(), visible));
    }

    /// Unmount and dispose a custom menu.
    pub fn unmount_custom_menu(&self, menu_id: impl Into<String>) {
        self.try_send_command(Command::UnmountCustomMenu(menu_id.into()));
    }

    /// Register a custom `.swf` or `.gfx` movie overlay (`FA-15`).
    pub fn register_custom_movie(&self, name: impl Into<String>, bytes: Arc<Vec<u8>>) {
        self.try_send_command(Command::RegisterCustomMovie(name.into(), bytes));
    }

    /// Unregister a custom movie overlay (`FA-15`).
    pub fn unregister_custom_movie(&self, name: impl Into<String>) {
        self.try_send_command(Command::UnregisterCustomMovie(name.into()));
    }

    /// Register a custom raw asset overlay (`FA-15`).
    pub fn register_custom_asset(&self, path: impl Into<String>, bytes: Arc<Vec<u8>>) {
        self.try_send_command(Command::RegisterCustomAsset(path.into(), bytes));
    }

    /// Unregister a custom raw asset overlay (`FA-15`).
    pub fn unregister_custom_asset(&self, path: impl Into<String>) {
        self.try_send_command(Command::UnregisterCustomAsset(path.into()));
    }

    /// Drain pending custom menu events emitted via `cmdOpenHeroCustomEvent` (`BR-01`).
    pub fn drain_custom_menu_events(&self) -> Vec<crate::CustomMenuEvent> {
        self.custom_events_outbox
            .lock()
            .map(|mut o| std::mem::take(&mut *o))
            .unwrap_or_default()
    }

    /// Typing into the HUD's focused text field (the creator's name).
    pub fn type_text(&self, typing: crate::Typing) {
        self.key(typing.key());
    }

    /// Replaces the movie with another of the game's root movies (the
    /// HUD, character select, the creator), at the same size and scale.
    /// What the host sent the old movie is not carried over.
    pub fn change_root(&self, root: &'static str) {
        let count = self.root_wanted.fetch_add(1, Ordering::AcqRel) + 1;
        // The HUD thread checks the count under these locks, so once each
        // slot is emptied no frame of the old movie can land in it.
        if let Ok(mut slot) = self.latest_gpu.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = self.latest.lock() {
            *slot = None;
        }
        let sent = self
            .commands
            .as_ref()
            .is_some_and(|tx| tx.try_send(Command::ChangeRoot(root, count)).is_ok());
        if !sent {
            eprintln!("flash hud: could not ask for {root}, the HUD thread is not answering");
            if let Ok(mut s) = self.status.lock() {
                s.failed = Some(format!("{root} could not be asked for"));
            }
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.try_send_np_command(NpCommand::Resize(width, height, None));
        self.try_send_command(Command::Resize(width, height, None));
    }

    pub fn resize_with_scale(&self, width: u32, height: u32, scale_factor: f64) {
        self.try_send_np_command(NpCommand::Resize(width, height, Some(scale_factor)));
        self.try_send_command(Command::Resize(width, height, Some(scale_factor)));
    }

    /// The newest frame, if one was drawn since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.latest.lock().ok()?.take()
    }

    /// Return a consumed frame's pixel buffer so the HUD thread can reuse it
    /// without reallocating on the next render.
    pub fn recycle_buffer(&self, buf: Vec<u8>) {
        if let Ok(mut pool) = self.recycle.lock() {
            *pool = Some(buf);
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Snapshot visible buttons, text fields, and windows in the Flash HUD.
    pub fn inspect_ui(&self, filter: Option<String>) -> Vec<crate::UiElement> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let Some(commands) = &self.commands else {
            return Vec::new();
        };
        if commands.try_send(Command::Inspect(filter, tx)).is_err() {
            return Vec::new();
        }
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
    }
}

fn join_with_timeout(handle: std::thread::JoinHandle<()>, timeout: Duration) {
    let start = Instant::now();
    while !handle.is_finished() {
        if start.elapsed() >= timeout {
            eprintln!("flash hud: worker thread did not exit within {timeout:?}; detaching");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = handle.join();
}

impl Drop for HudThread {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*self.paused;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            *guard = false;
            cvar.notify_all();
        }
        self.clipboard.shutdown();
        if let Some(tx) = self.commands.take() {
            let _ = tx.try_send(Command::Stop);
            drop(tx);
        }
        if let Some(tx) = self.np_commands.take() {
            let _ = tx.try_send(NpCommand::Stop);
            drop(tx);
        }
        if let Some(handle) = self.handle.take() {
            join_with_timeout(handle, DROP_JOIN_TIMEOUT);
        }
        if let Some(handle) = self.np_handle.take() {
            join_with_timeout(handle, DROP_JOIN_TIMEOUT);
        }
    }
}

/// What the nameplates' thread is told.
enum NpCommand {
    /// The HUD's game data, once it is ready: the nameplate movie is made
    /// with it (and made again after a change of root movie).
    Game(Arc<crate::game::GameData>),
    Entries(Vec<crate::nameplates::NameplateEntry>),
    Resize(u32, u32, Option<f64>),
    Stop,
}

enum PauseState {
    Active,
    Resumed,
    Shutdown,
}

/// Blocks on `paused`'s condvar while paused and not shutting down, without
/// consuming from the worker's command channel so queued commands stay in FIFO
/// order across pause/resume cycles.
fn wait_while_paused(paused: &(Mutex<bool>, Condvar), shutdown: &AtomicBool) -> PauseState {
    if shutdown.load(Ordering::Acquire) {
        return PauseState::Shutdown;
    }
    let (lock, cvar) = paused;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !*guard {
        return PauseState::Active;
    }
    while *guard && !shutdown.load(Ordering::Acquire) {
        guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
    if shutdown.load(Ordering::Acquire) {
        PauseState::Shutdown
    } else {
        PauseState::Resumed
    }
}

/// The nameplates' thread: each set of places is laid out, stepped and
/// drawn the moment it arrives, then counted in `handled`.
#[allow(clippy::too_many_arguments)]
fn run_nameplates(
    commands: Receiver<NpCommand>,
    mut width: u32,
    mut height: u32,
    mut scale_factor: f64,
    font_cache: Option<Arc<SwfFontCache>>,
    fonts: Option<Vec<u8>>,
    gpu: Option<SharedGpu>,
    latest: Arc<Mutex<Option<Frame>>>,
    latest_gpu: Arc<Mutex<Option<GpuFrame>>>,
    draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>>,
    visible: Arc<AtomicBool>,
    paused: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
) {
    let mut game: Option<Arc<crate::game::GameData>> = None;
    let mut movie: Option<crate::nameplates::NameplateMovie> = None;
    let mut failed = false;
    let mut received = 0u64;
    let mut last_tick = Instant::now();
    loop {
        match wait_while_paused(&paused, &shutdown) {
            PauseState::Shutdown => return,
            PauseState::Resumed => last_tick = Instant::now(),
            PauseState::Active => {}
        }
        let is_active = movie
            .as_ref()
            .is_some_and(|np| np.has_active() || np.is_dirty());
        let first = if is_active {
            match commands.recv_timeout(NP_ACTIVE_INTERVAL) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match commands.recv_timeout(Duration::from_millis(50)) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        let mut entries = None;
        for cmd in first
            .into_iter()
            .chain(std::iter::from_fn(|| commands.try_recv().ok()))
        {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            match cmd {
                NpCommand::Game(g) => {
                    game = Some(g);
                    movie = None;
                    failed = false;
                    visible.store(false, Ordering::Relaxed);
                    if let Ok(mut slot) = latest_gpu.lock() {
                        *slot = None;
                    }
                    if let Ok(mut slot) = latest.lock() {
                        *slot = None;
                    }
                }
                NpCommand::Entries(e) => {
                    entries = Some(e);
                    received += 1;
                }
                NpCommand::Resize(w, h, sf) => {
                    (width, height) = (w, h);
                    if let Some(sf) = sf
                        && sf.is_finite()
                        && sf > 0.0
                    {
                        scale_factor = sf;
                    }
                    if let Some(np) = movie.as_mut() {
                        np.resize_with_scale(w, h, scale_factor);
                    }
                }
                NpCommand::Stop => return,
            }
        }
        if let (Some(entries), Some(g)) = (entries.as_ref(), game.as_ref())
            && movie.is_none()
            && !failed
            && !entries.is_empty()
        {
            match crate::nameplates::NameplateMovie::new_with_font_cache(
                g.clone(),
                width,
                height,
                scale_factor,
                font_cache.clone(),
                fonts.as_deref(),
                gpu.clone(),
            ) {
                Ok(mut np) => {
                    np.tick(Duration::from_millis(16));
                    movie = Some(np);
                }
                Err(err) => {
                    eprintln!("flash hud: bwaui_nameplates did not start: {err}");
                    failed = true;
                }
            }
        }
        if let Some(np) = movie.as_mut() {
            let had_sync = entries.is_some();
            if let Some(entries) = entries.as_ref() {
                np.sync(entries);
            }
            if had_sync || np.has_active() || np.is_dirty() {
                let dt = if had_sync {
                    last_tick
                        .elapsed()
                        .clamp(Duration::from_millis(1), Duration::from_millis(250))
                } else {
                    last_tick.elapsed().min(Duration::from_millis(250))
                };
                np.tick(dt);
            }
            last_tick = Instant::now();
            let target = draw_target
                .lock()
                .ok()
                .and_then(|t| t.clone())
                .filter(|t| t.width == width && t.height == height);
            if np.is_dirty() || target.as_ref().is_some_and(|t| np.needs_present(t)) {
                if gpu.is_some() {
                    let drawn = match &target {
                        Some(target) => np.render_to_gpu_into_target(target).map(|(w, h)| {
                            (
                                w,
                                h,
                                target.texture.clone(),
                                target.view.clone(),
                                true,
                                target.generation,
                                None,
                            )
                        }),
                        None => np.render_to_gpu().map(|(w, h, texture, view, lease)| {
                            (w, h, texture, view, false, 0, Some(lease))
                        }),
                    };
                    if let Some((w, h, texture, view, in_image, target_generation, lease)) = drawn
                        && let Ok(mut slot) = latest_gpu.lock()
                    {
                        *slot = Some(GpuFrame {
                            width: w,
                            height: h,
                            texture,
                            view,
                            dock: crate::PrefsDockState::default(),
                            rects: Arc::default(),
                            lease,
                            drawn_at: Instant::now(),
                            number: received,
                            in_image,
                            target_generation,
                        });
                    }
                } else {
                    let mut rgba = Vec::new();
                    if let Some((w, h)) = np.render_into(&mut rgba)
                        && let Ok(mut slot) = latest.lock()
                    {
                        *slot = Some(Frame {
                            width: w,
                            height: h,
                            rgba,
                            rects: Arc::default(),
                            number: received,
                            drawn_at: Instant::now(),
                        });
                    }
                }
            }
            // Told after the draw, so the host never lays an old picture over
            // the window.
            visible.store(np.has_visible(), Ordering::Relaxed);
        }
    }
}

/// How long the input this frame answers waited for it. The previous reading
/// stands while no input is waiting.
fn note_drawn(
    input_sent: &Mutex<Option<Instant>>,
    drawn_at: Instant,
    previous: Duration,
) -> Duration {
    let Ok(mut slot) = input_sent.lock() else {
        return previous;
    };
    match slot.take() {
        Some(sent) => drawn_at.saturating_duration_since(sent),
        None => previous,
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut hud: FlashHud,
    mut width: u32,
    mut height: u32,
    mut scale_factor: f64,
    np_font_cache: Option<Arc<SwfFontCache>>,
    np_fonts: Option<Vec<u8>>,
    np_gpu: Option<SharedGpu>,
    clipboard: ClipboardBridge,
    commands: Receiver<Command>,
    pending_images: Arc<Mutex<HashMap<String, crate::game::Image>>>,
    latest: Arc<Mutex<Option<Frame>>>,
    latest_gpu: Arc<Mutex<Option<GpuFrame>>>,
    np_commands: SyncSender<NpCommand>,
    recycle: Arc<Mutex<Option<Vec<u8>>>>,
    status: Arc<Mutex<Status>>,
    cursor_over: Arc<AtomicBool>,
    hit_rects: Arc<Mutex<Arc<Vec<WindowHitRect>>>>,
    text_focus: Arc<AtomicBool>,
    movie_windows: Arc<AtomicU64>,
    prefs_dock: Arc<Mutex<crate::PrefsDockState>>,
    outbox: Outbox,
    fs_outbox: Arc<Mutex<Vec<(String, String)>>>,
    custom_events_outbox: Arc<Mutex<Vec<crate::CustomMenuEvent>>>,
    input_sent: Arc<Mutex<Option<Instant>>>,
    draw_target: Arc<Mutex<Option<crate::gpu_blit::DrawTarget>>>,
    host_presents: Arc<AtomicBool>,
    last_in_image: Arc<Mutex<u64>>,
    live_slot: LiveSlot,
    companion_slot: Arc<Mutex<crate::ext::companion::CompanionHudState>>,
    alliance_slot: Arc<Mutex<crate::ext::alliance::AllianceHudState>>,
    paused: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    root_wanted: Arc<AtomicU64>,
) {
    // The root change the running movie came from (see `HudThread::root_wanted`).
    let mut root_count = 0u64;
    let mut last_tick = Instant::now();
    let mut last_frame = Instant::now() - FRAME_INTERVAL;
    // The last command, or the last frame whose picture had changed.
    let mut last_activity = Instant::now();
    let mut number = 0u64;
    let mut nameplates_told = false;
    let (mut tick_total, mut render_total, mut ticks, mut renders) =
        (Duration::ZERO, Duration::ZERO, 0u32, 0u32);
    let mut window_start = Instant::now();
    let mut last_dock_poll = Instant::now() - Duration::from_secs(1);
    let mut last_windows_poll = last_dock_poll;
    let mut pending_menubar: Option<crate::menubar::MenubarConfig> = None;
    // The last menubar layout the game sent. A new root movie starts with
    // the default menubar, so this is applied again after a root change.
    let mut last_menubar: Option<crate::menubar::MenubarConfig> = None;
    // When the menubar was last checked for the movie's own items.
    let mut menubar_checked = Instant::now();
    let mut dialog_state = crate::dialog::DialogState::default();
    let mut queued_cmd: Option<Command> = None;
    let mut global_scale: Option<f64> = None;
    let mut dock_state = crate::PrefsDockState::default();
    let mut input_to_draw = Duration::ZERO;
    let mut probe_at = Instant::now();
    let mut left_down = false;
    let mut right_down = false;
    let mut middle_down = false;
    let mut cursor_present = false;
    loop {
        match wait_while_paused(&paused, &shutdown) {
            PauseState::Shutdown => return,
            PauseState::Resumed => last_tick = Instant::now(),
            PauseState::Active => {}
        }
        let mut discrete_event = false;
        let mut any_command = false;
        let mut draw_requested = false;
        let mut pointer_moved = false;
        let mut pending_move: Option<crate::Mouse> = None;
        let mut pending_resize: Option<(u32, u32, Option<f64>)> = None;
        let mut first = queued_cmd.take();
        loop {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            let cmd = match first.take() {
                Some(c) => Ok(c),
                None => commands.try_recv(),
            };
            // A draw request only wakes the loop; it is not activity.
            if cmd.is_ok() && !matches!(&cmd, Ok(Command::Draw)) {
                any_command = true;
            }
            match cmd {
                Ok(Command::Invoke(name, args)) => {
                    hud.invoke(&name, args);
                    discrete_event = true;
                }
                Ok(Command::Function(name, args)) => {
                    hud.invoke_function(&name, args);
                    discrete_event = true;
                }
                Ok(Command::ExternalCallback(name, args)) => {
                    hud.call_external_callback(&name, args);
                    discrete_event = true;
                }
                Ok(Command::Ability(id, ability)) => hud.set_ability(id, ability),
                Ok(Command::Missions(owner, missions)) => {
                    hud.set_missions(owner, missions);
                    discrete_event = true;
                }
                Ok(Command::ReplayMissions(owner)) => {
                    hud.replay_missions(owner);
                    discrete_event = true;
                }
                Ok(Command::MapInfo(info)) => {
                    hud.set_map_info(info);
                }
                Ok(Command::CharSheet(info)) => {
                    hud.set_char_sheet(info);
                }
                Ok(Command::Item(item)) => {
                    hud.set_item(item);
                }
                Ok(Command::ItemSellValue(id, sell_value)) => {
                    hud.game().set_item_sell_value(id, sell_value);
                }
                Ok(Command::ItemArmorType(id, armor_type)) => {
                    hud.game().set_item_armor_type(id, armor_type);
                }
                Ok(Command::ItemShieldStats(id, chance, absorb)) => {
                    hud.game().set_item_shield_stats(id, chance, absorb);
                }
                Ok(Command::BuybackItems(ids)) => {
                    hud.game().set_buyback_items(ids);
                }
                Ok(Command::VendorEnabled(open)) => {
                    hud.game().set_vendor_open(open);
                }
                Ok(Command::EquippedSlots(slots)) => {
                    hud.set_equipped_slots(slots);
                }
                Ok(Command::Codex(categories, entries)) => {
                    hud.set_codex(categories, entries);
                }
                Ok(Command::Disciplines(list)) => {
                    hud.set_disciplines(list);
                }
                Ok(Command::Currencies(list)) => {
                    hud.set_currencies(list);
                }
                Ok(Command::Collections(collections)) => {
                    hud.set_collections_arc(collections);
                }
                Ok(Command::Timer(id, timer)) => {
                    hud.game().set_timer(id, timer);
                    discrete_event = true;
                }
                Ok(Command::Gcd(timer)) => {
                    hud.game().set_gcd(timer);
                    discrete_event = true;
                }
                Ok(Command::Effect(id, effect)) => {
                    hud.game().set_effect(id, effect);
                    discrete_event = true;
                }
                Ok(Command::CastTimer(unit_id, timer)) => {
                    hud.game().set_cast_timer(unit_id, timer);
                    discrete_event = true;
                }
                Ok(Command::CastInterruptible(unit_id, interruptible)) => {
                    hud.set_cast_interruptible(unit_id, interruptible);
                    discrete_event = true;
                }
                Ok(Command::Mouse(input)) => {
                    match input {
                        crate::Mouse::Down { right: false, .. } => {
                            left_down = true;
                            cursor_present = true;
                        }
                        crate::Mouse::Down { right: true, .. } => {
                            right_down = true;
                            cursor_present = true;
                        }
                        crate::Mouse::Up { right: false, .. } => {
                            left_down = false;
                            cursor_present = true;
                        }
                        crate::Mouse::Up { right: true, .. } => {
                            right_down = false;
                            cursor_present = true;
                        }
                        crate::Mouse::MiddleDown { .. } => {
                            middle_down = true;
                            cursor_present = true;
                        }
                        crate::Mouse::MiddleUp { .. } => {
                            middle_down = false;
                            cursor_present = true;
                        }
                        crate::Mouse::Leave => {
                            left_down = false;
                            right_down = false;
                            middle_down = false;
                            cursor_present = false;
                        }
                        crate::Mouse::Move { .. } => {
                            cursor_present = true;
                        }
                        crate::Mouse::Wheel(_) => {}
                    }
                    if matches!(input, crate::Mouse::Move { .. }) {
                        // Coalesce consecutive Mouse::Move events in this batch (IN-01).
                        pending_move = Some(input);
                        pointer_moved = true;
                    } else {
                        if let Some(mv) = pending_move.take() {
                            hud.mouse(mv);
                        }
                        let is_leave = matches!(input, crate::Mouse::Leave);
                        discrete_event = true;
                        hud.mouse(input);
                        let over = if is_leave {
                            false
                        } else {
                            hud.mouse_hits_stage()
                        };
                        cursor_over.store(over, Ordering::Relaxed);
                    }
                }
                Ok(Command::Key(input)) => {
                    let ends = matches!(
                        &input,
                        crate::KeyInput::Up(d) if matches!(
                            d.logical_key,
                            crate::LogicalKey::Named(
                                crate::NamedKey::Enter | crate::NamedKey::Escape
                            )
                        )
                    );
                    let was_typing = ends && hud.text_focused();
                    hud.key(input);
                    if was_typing {
                        hud.blur_text();
                    }
                    discrete_event = true;
                }
                Ok(Command::Profile(xml)) => {
                    hud.apply_profile("default");
                    if let Some(xml) = xml {
                        hud.apply_profile_xml(&xml);
                    }
                    discrete_event = true;
                }
                Ok(Command::Scale(scale)) => {
                    global_scale = Some(scale);
                    hud.set_global_scale(scale);
                    discrete_event = true;
                }
                Ok(Command::LayoutOverrides(overrides)) => {
                    hud.set_layout_overrides(overrides);
                    discrete_event = true;
                }
                Ok(Command::Options(opts)) => {
                    hud.set_options(opts);
                    discrete_event = true;
                }
                Ok(Command::Menubar(cfg)) => {
                    last_menubar = Some(cfg.clone());
                    if !hud.apply_menubar(&cfg) {
                        pending_menubar = Some(cfg);
                    } else {
                        pending_menubar = None;
                    }
                    discrete_event = true;
                }
                Ok(Command::Dialog(next)) => {
                    hud.apply_dialog(&dialog_state, &next);
                    dialog_state = next;
                    discrete_event = true;
                }
                Ok(Command::DialogSkip(down)) => {
                    hud.invoke("onConvoSkip", vec![Value::Bool(down)]);
                    discrete_event = true;
                }
                Ok(Command::Resize(w, h, sf)) => {
                    // Coalesce rapid resize bursts so we only reallocate render
                    // targets once for the final dimensions.
                    pending_resize = Some((w, h, sf));
                }
                Ok(Command::Inspect(filter, tx)) => {
                    let items = hud.inspect_ui(filter.as_deref());
                    let _ = tx.send(items);
                }
                Ok(Command::Call(path, method, args)) => {
                    hud.call(&path, &method, args);
                    discrete_event = true;
                }
                Ok(Command::Set(path, name, value)) => {
                    hud.set(&path, &name, value);
                }
                Ok(Command::CompanionState(next)) => {
                    hud.game().set_companion_state(next);
                    discrete_event = true;
                }
                Ok(Command::AllianceState(next)) => {
                    hud.game().set_alliance_state(next);
                    discrete_event = true;
                }
                Ok(Command::OpenCustomMenu(spec)) => {
                    hud.open_custom_menu(spec);
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                    discrete_event = true;
                }
                Ok(Command::PatchCustomMenu(menu_id, patches)) => {
                    hud.patch_custom_menu(&menu_id, patches);
                    discrete_event = true;
                }
                Ok(Command::SetCustomMenuVisible(menu_id, visible)) => {
                    hud.set_custom_menu_visible(&menu_id, visible);
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                    discrete_event = true;
                }
                Ok(Command::UnmountCustomMenu(menu_id)) => {
                    hud.unmount_custom_menu(&menu_id);
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                    discrete_event = true;
                }
                Ok(Command::RegisterCustomMovie(name, bytes)) => {
                    hud.register_custom_movie(&name, bytes);
                }
                Ok(Command::UnregisterCustomMovie(name)) => {
                    hud.unregister_custom_movie(&name);
                }
                Ok(Command::RegisterCustomAsset(path, bytes)) => {
                    hud.register_custom_asset(&path, bytes);
                }
                Ok(Command::UnregisterCustomAsset(path)) => {
                    hud.unregister_custom_asset(&path);
                }
                Ok(Command::ChangeRoot(root, count)) => {
                    crate::use_root(root);
                    if root == crate::HUD_ROOT {
                        crate::front_end::clear_front_end_overrides();
                    }
                    match FlashHud::reopen_root_with_game(
                        hud.game().clone(),
                        width,
                        height,
                        scale_factor,
                        np_font_cache.clone(),
                        np_fonts.clone(),
                        np_gpu.clone(),
                        root,
                        clipboard.clone(),
                    ) {
                        Ok(next) => {
                            let overrides = std::mem::take(&mut hud.layout_overrides);
                            let changes = hud.layout_changes.clone();
                            let host_draws = hud.host_draws_windows;
                            hud = next;
                            hud.layout_changes = changes;
                            hud.host_draws_windows = host_draws;
                            hud.set_layout_overrides(overrides);
                            root_count = count;
                            // Neither the old movie's readiness nor an
                            // earlier failure says anything of this one.
                            if let Ok(mut s) = status.lock() {
                                s.ready = false;
                                s.failed = None;
                            }
                            if let Some(scale) = global_scale {
                                hud.set_global_scale(scale);
                            }
                            nameplates_told = false;
                            pending_menubar = last_menubar.clone();
                            dialog_state = crate::dialog::DialogState::default();
                            if let Ok(mut d) = prefs_dock.lock() {
                                *d = crate::PrefsDockState::default();
                            }
                            if let Ok(mut g) = latest_gpu.lock() {
                                *g = None;
                            }
                            if let Ok(mut f) = latest.lock() {
                                *f = None;
                            }
                            cursor_present = false;
                            movie_windows.store(0, Ordering::Release);
                            if let Ok(mut o) = outbox.lock() {
                                o.clear();
                            }
                            if let Ok(mut fo) = fs_outbox.lock() {
                                fo.clear();
                            }
                            if let Ok(mut ce) = custom_events_outbox.lock() {
                                ce.clear();
                            }
                            if let Ok(mut r) = hit_rects.lock() {
                                *r = Arc::new(Vec::new());
                            }
                            cursor_over.store(false, Ordering::Relaxed);
                        }
                        Err(error) => {
                            eprintln!("flash hud: {root} did not start: {error}");
                            if let Ok(mut s) = status.lock() {
                                s.failed = Some(format!("{root} did not start: {error}"));
                            }
                        }
                    }
                    discrete_event = true;
                }
                Ok(Command::Draw) => draw_requested = true,
                Ok(Command::Stop) | Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => break,
            }
        }
        if let Some(mv) = pending_move.take() {
            hud.mouse(mv);
            cursor_over.store(hud.mouse_hits_stage(), Ordering::Relaxed);
        }
        if let Some((w, h, sf)) = pending_resize {
            let next_sf = sf
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(scale_factor);
            if w != width || h != height || (next_sf - scale_factor).abs() >= 1e-4 {
                width = w;
                height = h;
                scale_factor = next_sf;
                hud.resize_with_scale(w, h, scale_factor);
                discrete_event = true;
            }
            // The host starts a resize with an empty image, so it needs a
            // picture even when the size ends up where it was.
            hud.request_render();
        }
        let images: HashMap<String, crate::game::Image> = pending_images
            .lock()
            .map(|mut map| std::mem::take(&mut *map))
            .unwrap_or_default();
        for (addr, img) in images {
            hud.set_dynamic_image(&addr, img);
            draw_requested = true;
        }
        if any_command {
            last_activity = Instant::now();
            text_focus.store(hud.text_focused(), Ordering::Relaxed);
        }

        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        // The nameplates' own thread draws with this HUD's game data once
        // the HUD is ready (and again after a change of root movie).
        if !nameplates_told && hud.stage() == Stage::Ready {
            let _ = np_commands.try_send(NpCommand::Game(hud.game().clone()));
            nameplates_told = true;
        }

        let mouse_down = left_down || right_down || middle_down;
        let now = Instant::now();
        let elapsed = now - last_tick;
        // Ruffle already paces the movie's frames against the rate in its
        // header, so ticking faster than that only repeats the harness around
        // them. The thread ticks when the movie's next frame is due, at most
        // 30 times a second, in every stage including loading, and at once
        // for a discrete event (or at 60 Hz while dragging with a button held)
        // so high-frequency Mouse::Move events do not saturate ActionScript.
        let tick_gap = if mouse_down {
            FRAME_INTERVAL
        } else {
            next_tick_gap(hud.time_til_next_frame())
        };
        if discrete_event || (mouse_down && elapsed >= FRAME_INTERVAL) || elapsed >= tick_gap {
            // A long stall, such as a debugger pause, is not replayed in full.
            let dt = elapsed.min(Duration::from_millis(250));
            last_tick = now;
            hud.tick(dt);
            // `OPENHERO_HUD_PROBE=path|name;…`: each named ActionScript
            // value, logged once a second (debugging the movie's state).
            static HUD_PROBE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
            if let Some(spec) = HUD_PROBE
                .get_or_init(|| std::env::var("OPENHERO_HUD_PROBE").ok())
                .as_deref()
                && probe_at.elapsed() >= Duration::from_secs(1)
            {
                probe_at = Instant::now();
                for item in spec.split(';') {
                    if let Some((path, name)) = item.split_once('|') {
                        eprintln!("hud probe: {path}.{name} = {:?}", hud.get(path, name));
                    }
                }
            }
            if hud.stage() == Stage::Ready {
                if cursor_present {
                    cursor_over.store(hud.mouse_hits_stage(), Ordering::Relaxed);
                }
                if discrete_event {
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                }
                if pending_menubar.is_none()
                    && last_menubar.is_some()
                    && menubar_checked.elapsed() >= Duration::from_millis(100)
                {
                    menubar_checked = Instant::now();
                    if hud.menubar_was_refilled() {
                        pending_menubar = last_menubar.clone();
                    }
                }
                if let Some(cfg) = pending_menubar.take()
                    && !hud.apply_menubar(&cfg)
                {
                    pending_menubar = Some(cfg);
                }
                // Only a window opening, closing, resizing or being dragged
                // can change the dock, so the stage is walked for those and
                // for a 150 ms safety net, not after every drawn frame.
                if discrete_event
                    || (pointer_moved
                        && (dock_state.open || dock_state.char_select_play_rect.is_some()))
                    || last_dock_poll.elapsed() >= Duration::from_millis(150)
                {
                    dock_state = hud.prefs_dock_state();
                    last_dock_poll = now;
                    if let Ok(mut d) = prefs_dock.lock() {
                        *d = dock_state;
                    }
                }
            }
            // This runs before the movie's commands are handed over, so the
            // host never sees a dialog's answer while it still counts as open.
            if discrete_event || last_windows_poll.elapsed() >= Duration::from_millis(100) {
                last_windows_poll = now;
                movie_windows.store(hud.movie_windows().to_bits(), Ordering::Release);
            }
            if let Some(err) = hud.take_poison_error()
                && let Ok(mut s) = status.lock()
            {
                s.failed = Some(err);
            }
            if let Ok(mut c) = companion_slot.lock() {
                c.quickbar_expanded = hud.game().companion_state().quickbar_expanded;
            }
            let _ = &alliance_slot;
            let sent = hud.take_commands();
            if !sent.is_empty()
                && let Ok(mut o) = outbox.lock()
            {
                o.extend(sent);
            }
            let fs_sent = hud.take_fs_commands();
            if !fs_sent.is_empty()
                && let Ok(mut fo) = fs_outbox.lock()
            {
                fo.extend(fs_sent);
            }
            let custom_events = hud.drain_custom_menu_events();
            if !custom_events.is_empty()
                && let Ok(mut ce) = custom_events_outbox.lock()
            {
                push_custom_events_bounded(&mut ce, custom_events);
            }
            tick_total += now.elapsed();
            ticks += 1;
        }

        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        // A live picture (the 3D preview) is published by the render world on
        // each frame it draws. Consume the slot only when drawing so
        // `LiveBlitter` does not redraw an unchanged preview frame.
        let has_live = hud.uses_shared_gpu() && live_slot.lock().is_ok_and(|l| !l.is_empty());
        let active_render = has_live
            || mouse_down
            || last_activity.elapsed() < ACTIVE_HOLD
            || hud.game().has_active_timers()
            || dialog_state.active
            || number < 4;
        // The game asks for a frame for each frame it shows. Drawing on that
        // request keeps the picture at most one game frame old, and a click
        // draws at once instead of waiting for the cadence below.
        // A frame whose picture did not change costs only the walk over the
        // stage: nothing is drawn, copied or handed over for it.
        let render_due = if active_render {
            discrete_event || last_frame.elapsed() >= FRAME_INTERVAL
        } else {
            last_frame.elapsed() >= IDLE_FRAME_INTERVAL
                || (draw_requested && last_frame.elapsed() >= FRAME_INTERVAL)
        };
        let root_current = root_count == root_wanted.load(Ordering::Acquire);
        if hud.stage() == Stage::Ready && render_due && root_current {
            let started = Instant::now();
            if hud.uses_shared_gpu() {
                let live = live_slot
                    .lock()
                    .map(|mut l| std::mem::take(&mut *l))
                    .unwrap_or_default();
                if !live.is_empty() {
                    hud.draw_live_images(&live);
                }
            }
            if hud.uses_shared_gpu() {
                // The host publishes its HUD image once it exists; a frame is
                // then drawn straight into it and the host has nothing to
                // copy. Until then, and while the host keeps its own panels in
                // step with the HUD's windows, the host copies.
                let target = if host_presents.load(Ordering::Relaxed) {
                    None
                } else {
                    draw_target.lock().ok().and_then(|t| t.clone())
                };
                let drawn = match &target {
                    Some(target) => {
                        let mut last = last_in_image.lock().unwrap_or_else(|e| e.into_inner());
                        hud.render_to_gpu_into_target(target)
                            .map(|(width, height)| {
                                *last = number + 1;
                                let texture = target.texture.clone();
                                (width, height, texture, target.view.clone(), None)
                            })
                    }
                    None => {
                        hud.render_to_gpu_leased()
                            .map(|(width, height, texture, view, lease)| {
                                (width, height, texture, view, Some(lease))
                            })
                    }
                };
                if let Some((width, height, texture, view, lease)) = drawn {
                    let drawn_at = Instant::now();
                    number += 1;
                    last_activity = drawn_at;
                    // A docked panel has to sit where this frame drew its
                    // window. While none is open only an event opens one, and
                    // the step that ran it has read the dock already.
                    if last_dock_poll != now
                        && (dock_state.open
                            || dock_state.char_select_play_rect.is_some()
                            || crate::front_end::chosen_root() != crate::HUD_ROOT)
                    {
                        dock_state = hud.prefs_dock_state();
                        last_dock_poll = now;
                        if let Ok(mut d) = prefs_dock.lock() {
                            *d = dock_state;
                        }
                    }
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut slot) = latest_gpu.lock()
                        && root_count == root_wanted.load(Ordering::Acquire)
                    {
                        *slot = Some(GpuFrame {
                            width,
                            height,
                            texture,
                            view,
                            dock: dock_state,
                            rects: rects.clone(),
                            lease,
                            drawn_at,
                            number,
                            in_image: target.is_some(),
                            target_generation: target.as_ref().map_or(0, |t| t.generation),
                        });
                    }
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                    input_to_draw = note_drawn(&input_sent, drawn_at, input_to_draw);
                    crate::HUD_FRAMES_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    render_total += started.elapsed();
                    renders += 1;
                }
            } else {
                let mut rgba = recycle
                    .lock()
                    .ok()
                    .and_then(|mut p| p.take())
                    .unwrap_or_default();
                if let Some((width, height)) = hud.render_into(&mut rgba, false) {
                    let drawn_at = Instant::now();
                    number += 1;
                    last_activity = drawn_at;
                    let rects = Arc::new(hud.visible_window_rects());
                    if let Ok(mut slot) = latest.lock()
                        && root_count == root_wanted.load(Ordering::Acquire)
                        && let Some(prev) = slot.replace(Frame {
                            width,
                            height,
                            rgba,
                            rects: rects.clone(),
                            number,
                            drawn_at,
                        })
                        && let Ok(mut pool) = recycle.lock()
                    {
                        *pool = Some(prev.rgba);
                    }
                    if let Ok(mut r) = hit_rects.lock() {
                        *r = rects;
                    }
                    input_to_draw = note_drawn(&input_sent, drawn_at, input_to_draw);
                    crate::HUD_FRAMES_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    render_total += started.elapsed();
                    renders += 1;
                } else if let Ok(mut pool) = recycle.lock()
                    && pool.is_none()
                {
                    *pool = Some(rgba);
                }
            }
            last_frame = Instant::now();
        } else if !root_current {
            // Nothing is drawn, so the wait below keeps its length.
            last_frame = Instant::now();
        }

        if window_start.elapsed() >= Duration::from_secs(1) {
            if let Ok(mut s) = status.lock() {
                s.ready = hud.stage() == Stage::Ready;
                s.tick_ms = tick_total.as_secs_f32() * 1000.0 / ticks.max(1) as f32;
                s.render_ms = render_total.as_secs_f32() * 1000.0 / renders.max(1) as f32;
                s.input_to_draw_ms = input_to_draw.as_secs_f32() * 1000.0;
            }
            (tick_total, render_total, ticks, renders) = (Duration::ZERO, Duration::ZERO, 0, 0);
            window_start = Instant::now();
        }

        // Wait for the next tick in every stage, waking early on any command.
        // A loading movie used to spin here with no sleep at all, competing
        // for a core with the area loaders; it advances on its own frames now.
        // While active (e.g. dragging a window), cap the wait to FRAME_INTERVAL
        // so coalesced Mouse::Move updates render smoothly at 60 Hz.
        let tick_wait = tick_gap.saturating_sub(last_tick.elapsed());
        let wait = if active_render {
            tick_wait.min(FRAME_INTERVAL.saturating_sub(last_frame.elapsed()))
        } else {
            tick_wait
        };
        if wait > Duration::from_millis(1) {
            match commands.recv_timeout(wait) {
                Ok(cmd) => queued_cmd = Some(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

const MAX_CUSTOM_EVENTS_OUTBOX: usize = 1024;

fn push_custom_events_bounded(
    outbox: &mut Vec<crate::CustomMenuEvent>,
    events: Vec<crate::CustomMenuEvent>,
) {
    outbox.extend(events);
    if outbox.len() > MAX_CUSTOM_EVENTS_OUTBOX {
        let excess = outbox.len() - MAX_CUSTOM_EVENTS_OUTBOX;
        outbox.drain(..excess);
    }
}

#[cfg(test)]
mod vendor_tests {
    use super::*;

    #[test]
    fn custom_events_outbox_drops_oldest_beyond_cap() {
        let mut outbox = Vec::new();
        let batch: Vec<_> = (0..(MAX_CUSTOM_EVENTS_OUTBOX + 12))
            .map(|i| crate::CustomMenuEvent {
                menu_id: "m".to_string(),
                widget_id: format!("w_{i}"),
                kind: crate::CustomMenuEventKind::Click,
                payload: Value::Null,
            })
            .collect();
        push_custom_events_bounded(&mut outbox, batch);
        assert_eq!(outbox.len(), MAX_CUSTOM_EVENTS_OUTBOX);
        assert_eq!(outbox.first().unwrap().widget_id, "w_12");
        assert_eq!(
            outbox.last().unwrap().widget_id,
            format!("w_{}", MAX_CUSTOM_EVENTS_OUTBOX + 11)
        );
    }
}

#[cfg(test)]
mod root_change_tests {
    use super::*;

    fn wait_for_frame(hud: &HudThread, seconds: u64) -> Option<Frame> {
        let until = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < until {
            if let Some(frame) = hud.take_frame() {
                return Some(frame);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    /// Character select's last picture waits in the slot while the creator
    /// has the HUD paused. It must not be handed over as the in-game HUD's.
    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_a_new_root_never_shows_the_old_ones_picture() {
        crate::use_root(crate::CHARACTER_SELECT_ROOT);
        let hud = HudThread::start(
            || {
                let root = tor_vfs::Install::find().ok_or("no SWTOR install found")?;
                tor_vfs::Install::open(&root).map_err(|e| e.to_string())
            },
            1280,
            800,
        );
        let old = wait_for_frame(&hud, 40).expect("character select draws");
        // Leave a picture in the slot, as a click on Create does.
        hud.resize(1280, 798);
        let until = Instant::now() + Duration::from_secs(10);
        while hud.latest.lock().unwrap().is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        hud.set_paused(true);
        std::thread::sleep(Duration::from_millis(300));
        assert!(hud.latest.lock().unwrap().is_some(), "a picture is waiting");

        hud.change_root(crate::HUD_ROOT);
        assert!(hud.take_frame().is_none(), "the old picture was handed over");
        hud.set_paused(false);
        let new = wait_for_frame(&hud, 40).expect("the in-game HUD draws");
        assert_eq!(crate::front_end::chosen_root(), crate::HUD_ROOT);
        assert!(new.number > old.number);
        assert!(hud.status().failed.is_none());
    }
}
