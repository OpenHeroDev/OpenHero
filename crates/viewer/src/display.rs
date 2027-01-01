//! Window mode, safe fullscreen handling, frame pacing, and crash-safe display
//! trial recovery.
//!
//! Adapted from KJK (`kjk-engine/kjk`, MIT).
//!
//! - Exclusive fullscreen is enabled only on Linux (`exclusive_on`). On
//!   Windows and macOS, fullscreen uses borderless fullscreen instead, which
//!   avoids winit panics on macOS and Vulkan NVIDIA device-lost freezes on
//!   Windows.
//! - `SMALLEST_WINDOW` (320 x 240 points) keeps Bevy's SSAO and bloom
//!   textures inside GPU limits when the player resizes the window.
//! - Non-default display settings write a `display.trial` marker until the
//!   viewer runs cleanly for a few seconds. If the viewer crashes before then,
//!   the next start resets back to windowed mode (`recover`), as does
//!   `--reset-display`.
//! - Alt+Enter toggles between windowed and borderless fullscreen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
use bevy::prelude::*;
use bevy::render::pipelined_rendering::RenderExtractApp;
use bevy::window::{
    MonitorSelection, PresentMode, PrimaryWindow, VideoModeSelection, WindowMode,
    WindowResizeConstraints,
};

/// Minimum window size in points. Smaller windows can ask Bevy's SSAO or
/// bloom passes for textures outside GPU limits.
pub const SMALLEST_WINDOW: Vec2 = Vec2::new(320.0, 240.0);

/// Has the window start at the screen's own size in SteamOS's Game Mode, which
/// shows a program on the whole screen.
///
/// A Steam Deck's small screen reports a display scale of about 2. The first
/// window was therefore made twice as wide and as high as the screen, and
/// everything was drawn with four times the pixels until the first area had
/// loaded. `WINIT_X11_SCALE_FACTOR` still sets another scale.
///
/// Must be called early in `main` before spawning background threads.
pub fn use_game_mode_scale() {
    const SCALE: &str = "WINIT_X11_SCALE_FACTOR";
    let in_game_mode = std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some();
    if cfg!(target_os = "linux") && in_game_mode && std::env::var_os(SCALE).is_none() {
        // SAFETY: called once at startup before any worker threads exist.
        unsafe {
            std::env::set_var(SCALE, "1");
        }
    }
}

/// Resize constraints enforcing `SMALLEST_WINDOW`.
pub fn window_limits() -> WindowResizeConstraints {
    WindowResizeConstraints {
        min_width: SMALLEST_WINDOW.x,
        min_height: SMALLEST_WINDOW.y,
        ..default()
    }
}

/// Whether exclusive fullscreen modes are used on this OS.
pub fn exclusive_on() -> bool {
    cfg!(target_os = "linux")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Window,
    Borderless,
    Fullscreen,
}

impl DisplayMode {
    pub fn named(name: &str) -> DisplayMode {
        match name.trim() {
            "borderless" => DisplayMode::Borderless,
            "fullscreen" => DisplayMode::Fullscreen,
            _ => DisplayMode::Window,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DisplayMode::Window => "window",
            DisplayMode::Borderless => "borderless",
            DisplayMode::Fullscreen => "fullscreen",
        }
    }
}

/// Vertical synchronization mode for the primary window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VsyncMode {
    Off,
    Mailbox,
    #[default]
    On,
}

impl VsyncMode {
    pub fn named(name: &str) -> VsyncMode {
        match name.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "off" => VsyncMode::Off,
            "mailbox" => VsyncMode::Mailbox,
            _ => VsyncMode::On,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            VsyncMode::Off => "0",
            VsyncMode::Mailbox => "mailbox",
            VsyncMode::On => "1",
        }
    }
}

/// Default swapchain frame latency (`desired_maximum_frame_latency`) for smooth
/// pipelining without excessive input lag.
pub const DEFAULT_MAX_FRAME_LATENCY: u32 = 2;

/// Saved and live window settings.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub mode: DisplayMode,
    pub size: Option<UVec2>,
    pub vsync: bool,
    pub mailbox: bool,
    pub max_frame_latency: u32,
    pub frame_limit: Option<u32>,
}

impl Default for Display {
    fn default() -> Display {
        Display {
            mode: DisplayMode::Window,
            size: None,
            vsync: true,
            mailbox: true,
            max_frame_latency: DEFAULT_MAX_FRAME_LATENCY,
            frame_limit: None,
        }
    }
}

/// Parses `<width>x<height>` (such as `1920x1080`).
pub fn size_named(name: &str) -> Option<UVec2> {
    let (width, height) = name.split_once('x')?;
    let size = UVec2::new(width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.x > 0 && size.y > 0).then_some(size)
}

fn size_name(size: UVec2) -> String {
    format!("{}x{}", size.x, size.y)
}

/// Recorded when a previous display trial crashed or `--reset-display` ran.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct DisplayReset {
    pub manual: bool,
}

impl DisplayReset {
    pub fn notice(&self) -> &'static str {
        if self.manual {
            "Display settings were reset to a window."
        } else {
            "The last display mode did not finish starting, so OpenHero opened in a window."
        }
    }
}

const SETTINGS_FILE: &str = "display.txt";
const TRIAL_FILE: &str = "display.trial";
const SETTLE_FRAMES: u32 = 120;
const SETTLE_SECONDS: u64 = 5;

fn settings_path() -> Option<PathBuf> {
    input::settings_dir().map(|dir| dir.join(SETTINGS_FILE))
}

fn trial_path() -> Option<PathBuf> {
    input::settings_dir().map(|dir| dir.join(TRIAL_FILE))
}

impl Display {
    /// Parses key=value lines from `display.txt`.
    pub fn parse(text: &str) -> Display {
        let mut display = Display::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "mode" => display.mode = DisplayMode::named(value),
                "size" => display.size = size_named(value),
                "vsync" => display.set_vsync_mode(VsyncMode::named(value)),
                "max_frame_latency" => {
                    if let Ok(v) = value.parse::<u32>() {
                        display.max_frame_latency = v.clamp(1, 4);
                    }
                }
                "frame_limit" => {
                    display.frame_limit = value.parse::<u32>().ok().filter(|&v| v > 0);
                }
                _ => {}
            }
        }
        display
    }

    /// Formats `self` as key=value lines for `display.txt`.
    pub fn format(&self) -> String {
        let mut out = format!(
            "mode={}\nvsync={}\nmax_frame_latency={}\n",
            self.mode.name(),
            self.vsync_mode().name(),
            self.max_frame_latency.clamp(1, 4),
        );
        if let Some(size) = self.size {
            out.push_str(&format!("size={}\n", size_name(size)));
        }
        if let Some(limit) = self.frame_limit {
            out.push_str(&format!("frame_limit={limit}\n"));
        }
        out
    }

    /// Loads `display.txt`, recovering to windowed mode if `reset` is true or
    /// if a previous trial marker is still on disk.
    pub fn load(reset: bool) -> (Display, Option<DisplayReset>) {
        let mut display = settings_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| Display::parse(&text))
            .unwrap_or_default();

        let crashed_trial = trial_path().is_some_and(|p| p.exists());
        if reset || crashed_trial {
            if let Some(trial) = trial_path() {
                let _ = std::fs::remove_file(trial);
            }
            display.mode = DisplayMode::Window;
            display.size = None;
            display.save();
            return (display, Some(DisplayReset { manual: reset }));
        }
        (display, None)
    }

    /// Saves `self` atomically to `display.txt`.
    pub fn save(&self) {
        if let Some(path) = settings_path() {
            let _ = store::write_atomically(&path, self.format().as_bytes());
        }
    }

    /// Converts `self.mode` into a Bevy `WindowMode`, respecting `exclusive_on`.
    pub fn window_mode(&self) -> WindowMode {
        match self.mode {
            DisplayMode::Window => WindowMode::Windowed,
            DisplayMode::Borderless => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            DisplayMode::Fullscreen if exclusive_on() => {
                WindowMode::Fullscreen(MonitorSelection::Current, VideoModeSelection::Current)
            }
            DisplayMode::Fullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
        }
    }

    /// Returns the effective [`VsyncMode`] from `self.vsync` and `self.mailbox`.
    pub fn vsync_mode(&self) -> VsyncMode {
        if !self.vsync {
            VsyncMode::Off
        } else if self.mailbox {
            VsyncMode::Mailbox
        } else {
            VsyncMode::On
        }
    }

    /// Updates `self.vsync` and `self.mailbox` together for `mode`.
    pub fn set_vsync_mode(&mut self, mode: VsyncMode) {
        match mode {
            VsyncMode::Off => {
                self.vsync = false;
                self.mailbox = false;
            }
            VsyncMode::Mailbox => {
                self.vsync = true;
                self.mailbox = true;
            }
            VsyncMode::On => {
                self.vsync = true;
                self.mailbox = false;
            }
        }
    }

    /// Converts `self.vsync` and `self.mailbox` into a Bevy `PresentMode`.
    pub fn present_mode(&self) -> PresentMode {
        match self.vsync_mode() {
            VsyncMode::Off => PresentMode::AutoNoVsync,
            VsyncMode::Mailbox => PresentMode::Mailbox,
            VsyncMode::On => PresentMode::AutoVsync,
        }
    }

    /// Returns `desired_maximum_frame_latency` clamped to `1..=4`.
    pub fn desired_maximum_frame_latency(&self) -> Option<std::num::NonZeroU32> {
        std::num::NonZeroU32::new(self.max_frame_latency.clamp(1, 4))
    }
}

/// Schedule that works out when the next frame is due, at the end of a frame,
/// when `Display::frame_limit` is set.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Pace;

/// Schedule of `RenderExtractApp`. It runs after a frame has gone to the
/// render thread and before the next frame's window events are read.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct BeforeInput;

/// When the next frame may start. The main world and `RenderExtractApp` hold
/// the same value.
#[derive(Resource, Clone, Default)]
struct NextFrame(Arc<Mutex<Option<Instant>>>);

impl NextFrame {
    fn set(&self, due: Option<Instant>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = due;
    }

    fn take(&self) -> Option<Instant> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Present when `BeforeInput` does the frame limit's wait. Without a render
/// thread there is no such schedule, and `pace` waits itself.
#[derive(Resource)]
struct WaitsBeforeInput;

#[derive(Resource)]
struct Trial {
    path: Option<PathBuf>,
    started: Instant,
    frames: u32,
    active: bool,
}

/// Applies `Display` changes, toggles borderless with Alt+Enter, paces the
/// frame rate, and clears `display.trial` once the window has settled.
pub struct DisplayPlugin;

impl Plugin for DisplayPlugin {
    fn build(&self, app: &mut App) {
        let trial = trial_path();
        let active = app
            .world()
            .get_resource::<Display>()
            .is_some_and(|d| d.mode != DisplayMode::Window);
        if active && let Some(path) = &trial {
            let _ = store::write_atomically(path, b"trial");
        }
        app.insert_resource(Trial {
            path: trial,
            started: Instant::now(),
            frames: 0,
            active,
        })
        .init_resource::<NextFrame>()
        .add_systems(
            Update,
            (alt_enter, apply_display, settle_trial)
                .chain()
                .in_set(crate::Stage::Window),
        )
        .add_systems(Pace, pace);

        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_after(Last, Pace);
    }

    fn finish(&self, app: &mut App) {
        let next = app.world().resource::<NextFrame>().clone();
        let Some(extract) = app.get_sub_app_mut(RenderExtractApp) else {
            return;
        };
        extract.update_schedule = Some(BeforeInput.intern());
        extract
            .insert_resource(next)
            .add_systems(BeforeInput, wait_before_input);
        // The wait has to happen on the main thread. The multithreaded
        // executor would run it as a pool task, which the render thread can
        // pick up and sleep in, and that holds back the frame it is drawing.
        extract.edit_schedule(BeforeInput, |schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        });
        app.insert_resource(WaitsBeforeInput);
    }
}

fn alt_enter(keys: Res<ButtonInput<KeyCode>>, mut display: ResMut<Display>) {
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if alt && keys.just_pressed(KeyCode::Enter) {
        display.mode = match display.mode {
            DisplayMode::Window => DisplayMode::Borderless,
            DisplayMode::Borderless | DisplayMode::Fullscreen => DisplayMode::Window,
        };
        display.save();
    }
}

fn apply_display(display: Res<Display>, mut windows: Query<&mut Window, With<PrimaryWindow>>) {
    if !display.is_changed() {
        return;
    }
    for mut window in &mut windows {
        window.mode = display.window_mode();
        window.present_mode = display.present_mode();
        window.desired_maximum_frame_latency = display.desired_maximum_frame_latency();
        if display.mode == DisplayMode::Window
            && let Some(size) = display.size
        {
            window.resolution.set_physical_resolution(size.x, size.y);
        }
    }
}

fn settle_trial(mut trial: ResMut<Trial>) {
    if !trial.active {
        return;
    }
    trial.frames += 1;
    if trial.frames >= SETTLE_FRAMES
        && trial.started.elapsed() >= Duration::from_secs(SETTLE_SECONDS)
    {
        if let Some(path) = &trial.path {
            remove_trial(path);
        }
        trial.active = false;
    }
}

fn remove_trial(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Works out when the next frame is due under the frame limit. The wait
/// itself happens in `wait_before_input`, so the finished frame goes to the
/// render thread at once and the next frame reads fresh input.
fn pace(
    display: Res<Display>,
    next: Res<NextFrame>,
    waits_before_input: Option<Res<WaitsBeforeInput>>,
    mut last_due: Local<Option<Instant>>,
) {
    let Some(limit) = display.frame_limit.filter(|&v| v > 0) else {
        *last_due = None;
        next.set(None);
        return;
    };
    let period = Duration::from_secs_f64(1.0 / f64::from(limit));
    let due = next_due(*last_due, Instant::now(), period);
    *last_due = Some(due);
    if waits_before_input.is_some() {
        next.set(Some(due));
    } else {
        sleep_until(due);
    }
}

/// When the next frame is due, one `period` after the last one was. A frame
/// that is more than a whole period late starts the count again from `now`,
/// so a long stall is not followed by a burst of unlimited frames.
fn next_due(last: Option<Instant>, now: Instant, period: Duration) -> Instant {
    let due = last.map_or(now, |last| last + period);
    if due + period <= now { now } else { due }
}

fn wait_before_input(next: Res<NextFrame>) {
    if let Some(due) = next.take() {
        sleep_until(due);
    }
}

fn sleep_until(due: Instant) {
    // Sleep coarsely until 500 us before `due`, then spin briefly so OS timer
    // wake overshoot does not introduce frame-to-frame cadence jitter.
    const SPIN_GUARD: Duration = Duration::from_micros(500);
    let now = Instant::now();
    if let Some(sleep_dur) = due
        .checked_duration_since(now)
        .and_then(|w| w.checked_sub(SPIN_GUARD))
        && !sleep_dur.is_zero()
    {
        std::thread::sleep(sleep_dur);
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_format_and_parse_round_trip() {
        let original = Display {
            mode: DisplayMode::Borderless,
            size: Some(UVec2::new(1920, 1080)),
            vsync: false,
            mailbox: false,
            max_frame_latency: 2,
            frame_limit: Some(120),
        };
        let parsed = Display::parse(&original.format());
        assert_eq!(parsed, original);

        let mailbox = Display {
            mode: DisplayMode::Window,
            size: None,
            vsync: true,
            mailbox: true,
            max_frame_latency: 3,
            frame_limit: Some(144),
        };
        let parsed_mailbox = Display::parse(&mailbox.format());
        assert_eq!(parsed_mailbox, mailbox);
        assert_eq!(parsed_mailbox.vsync_mode(), VsyncMode::Mailbox);
        assert_eq!(parsed_mailbox.present_mode(), PresentMode::Mailbox);
        assert_eq!(
            parsed_mailbox.desired_maximum_frame_latency(),
            std::num::NonZeroU32::new(3)
        );
    }

    #[test]
    fn display_parse_clamps_frame_latency_and_maps_vsync_modes() {
        assert_eq!(Display::default().vsync_mode(), VsyncMode::Mailbox);
        assert_eq!(Display::default().present_mode(), PresentMode::Mailbox);

        let off = Display::parse("vsync=0\nmax_frame_latency=0\n");
        assert_eq!(off.vsync_mode(), VsyncMode::Off);
        assert_eq!(off.present_mode(), PresentMode::AutoNoVsync);
        assert_eq!(
            off.desired_maximum_frame_latency(),
            std::num::NonZeroU32::new(1)
        );

        let on = Display::parse("vsync=1\nmax_frame_latency=9\n");
        assert_eq!(on.vsync_mode(), VsyncMode::On);
        assert_eq!(on.present_mode(), PresentMode::AutoVsync);
        assert_eq!(
            on.desired_maximum_frame_latency(),
            std::num::NonZeroU32::new(4)
        );
    }

    #[test]
    fn size_named_rejects_zero_or_invalid() {
        assert_eq!(size_named("1280x720"), Some(UVec2::new(1280, 720)));
        assert_eq!(size_named("0x720"), None);
        assert_eq!(size_named("wide"), None);
    }

    #[test]
    fn next_due_keeps_the_rate_and_restarts_after_a_stall() {
        let period = Duration::from_millis(10);
        let start = Instant::now();
        assert_eq!(next_due(None, start, period), start);
        let early = start + Duration::from_millis(4);
        assert_eq!(next_due(Some(start), early, period), start + period);
        // A slightly late frame keeps the schedule, so the rate holds.
        let late = start + Duration::from_millis(13);
        assert_eq!(next_due(Some(start), late, period), start + period);
        let stalled = start + Duration::from_millis(500);
        assert_eq!(next_due(Some(start), stalled, period), stalled);
    }

    #[test]
    fn limit_waits_in_the_extract_app_not_in_the_frame() {
        let mut app = App::new();
        app.insert_resource(Display {
            frame_limit: Some(20),
            ..Default::default()
        })
        .add_plugins(DisplayPlugin)
        .init_resource::<ButtonInput<KeyCode>>();
        app.insert_sub_app(RenderExtractApp, SubApp::new());
        app.finish();
        app.update();
        // The second frame is due 50 ms after the first.
        let started = Instant::now();
        app.world_mut().run_schedule(Main);
        assert!(started.elapsed() < Duration::from_millis(40));
        assert!(app.world().resource::<NextFrame>().take().is_some());
        app.update();
        let started = Instant::now();
        app.update();
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(app.world().resource::<NextFrame>().take().is_none());
    }
}
