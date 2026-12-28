//! Crash reporting, panic hook, OS signal handler, per-run log, breadcrumbs,
//! and lost render-device handling.
//!
//! Adapted from KJK (`kjk-engine/kjk`, MIT).
//!
//! Each run gets a folder where stdout/stderr are mirrored to `log.txt`, and a
//! Rust panic, fatal OS signal (`SIGSEGV`, `SIGABRT`, `SIGBUS`, `SIGFPE`,
//! `SIGILL`), lost render device, or fatal render error (out of memory,
//! validation or internal) writes `crash.txt` with the message,
//! backtrace, build and machine facts, and gameplay breadcrumbs, and updates
//! `latest-crash.txt` in the parent `runs` directory. A clean exit writes
//! `ended`; a main thread that stops responding writes `hang.txt`; an
//! interactive player run writes `player`, so the next launch can
//! detect an unexpected crash or kill once (`seen`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use bevy::render::error_handler::{ErrorType, RenderError, RenderErrorHandler, RenderErrorPolicy};

/// The panic or signal report written inside a run's folder.
pub const CRASH: &str = "crash.txt";
/// The report written inside a run's folder when the main thread stops
/// responding.
pub const HANG: &str = "hang.txt";
/// The mirrored stdout/stderr log written inside a run's folder.
pub const LOG: &str = "log.txt";
/// File in `runs_dir()` pointing to the newest `crash.txt`.
pub const LATEST_CRASH: &str = "latest-crash.txt";
/// Marker written when a run ends cleanly through the app's exit.
pub const ENDED: &str = "ended";
/// Marker written once the player has been told about a previous crash.
pub const SEEN: &str = "seen";
/// Marker for interactive player runs (windowed and unscripted).
pub const PLAYER: &str = "player";

/// How long crashed runs are kept past normal pruning, and how many of them.
const CRASH_DAYS: u64 = 30;
const CRASHES_KEPT: usize = 10;

/// Whether the current run is an interactive player run (windowed and not
/// driven by `--cmds` or `OPENHERO_SHOT`).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerRun(pub bool);

impl PlayerRun {
    pub fn of(scripted: bool) -> Self {
        let forced = std::env::var("OPENHERO_PLAYER_RUN").is_ok_and(|value| value == "1");
        Self(forced || !scripted)
    }
}

/// Where gameplay was at the time of a crash, kept fresh by the viewer.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Breadcrumbs {
    pub tick: u64,
    pub area: String,
    pub conversation: Option<(String, u32)>,
    pub target: Option<String>,
    pub screen: Option<String>,
}

/// Formats a target for breadcrumbs with its name, id/tag, and distance.
pub fn aimed(name: &str, tag: &str, metres: f32) -> String {
    format!("{name} (tag {tag}, {metres:.1} m)")
}

impl std::fmt::Display for Breadcrumbs {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(out, "tick {}", self.tick)?;
        writeln!(out, "area {}", self.area)?;
        match &self.conversation {
            Some((cnv, node)) => writeln!(out, "conversation {cnv} node {node}")?,
            None => writeln!(out, "conversation none")?,
        }
        writeln!(out, "target {}", self.target.as_deref().unwrap_or("none"))?;
        writeln!(out, "screen {}", self.screen.as_deref().unwrap_or("none"))
    }
}

static CRUMBS: Mutex<Breadcrumbs> = Mutex::new(Breadcrumbs {
    tick: 0,
    area: String::new(),
    conversation: None,
    target: None,
    screen: None,
});

/// Run folder and machine facts used by the panic hook.
static HOOKED: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

/// Updates the shared breadcrumbs.
pub fn note(change: impl FnOnce(&mut Breadcrumbs)) {
    if let Ok(mut crumbs) = CRUMBS.lock() {
        change(&mut crumbs);
        #[cfg(unix)]
        signal_crash::set_crumbs(&crumbs.to_string());
    }
}

/// Returns a snapshot of the breadcrumbs, or `None` if currently locked.
pub fn crumbs() -> Option<Breadcrumbs> {
    CRUMBS.try_lock().ok().map(|crumbs| crumbs.clone())
}

/// Appends the render adapter name to the crash facts.
pub fn set_adapter(adapter: &str) {
    if let Ok(mut hooked) = HOOKED.lock()
        && let Some((_, facts)) = hooked.as_mut()
    {
        facts.push_str(&format!("render adapter {adapter}\n"));
        #[cfg(unix)]
        signal_crash::set_facts(facts);
    }
}

/// The short hash of the commit this program was built from, or `unknown`.
pub fn build_hash() -> &'static str {
    option_env!("OPENHERO_GIT_HASH").unwrap_or("unknown")
}

/// Build and platform facts included in `crash.txt`.
pub fn facts() -> String {
    let hash = build_hash();
    format!(
        "OpenHero {} ({hash})\nos {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// Folder holding per-run logs and crash markers.
pub fn runs_dir() -> Option<PathBuf> {
    input::settings_dir().map(|dir| dir.join("runs"))
}

/// Creates a fresh timestamped run folder under `runs_dir()`.
pub fn make_run_folder() -> Option<PathBuf> {
    let root = runs_dir()?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let folder = root.join(format!("{secs}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// Installs the panic hook so panics write `crash.txt` into `folder`.
pub fn install_hook(folder: PathBuf, facts: String) {
    #[cfg(unix)]
    signal_crash::set_facts(&facts);
    let first = {
        let mut hooked = HOOKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let first = hooked.is_none();
        *hooked = Some((folder, facts));
        first
    };
    if !first {
        return;
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let hooked = HOOKED.try_lock().ok().and_then(|hooked| hooked.clone());
        if let Some((folder, facts)) = hooked {
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no message".into());
            let location = info
                .location()
                .map_or_else(|| "unknown".into(), ToString::to_string);
            let lost = device_lost();
            let message = match &lost {
                Some(reason) => format!("{}\nthen: {message}", lost_line(reason)),
                None => message,
            };
            let thread = std::thread::current();
            let backtrace = std::backtrace::Backtrace::force_capture().to_string();
            let crumbs = crumbs();
            let written = write_crash(
                &folder,
                &message,
                &location,
                thread.name().unwrap_or("unnamed"),
                &backtrace,
                &facts,
                crumbs.as_ref(),
            );
            if let Err(error) = written {
                eprintln!("cannot write {}: {error}", folder.join(CRASH).display());
            } else {
                eprintln!("crash report written to {}", folder.join(CRASH).display());
            }
            if lost.is_some() && cfg!(not(target_os = "macos")) {
                tell_player();
            }
        }
        default(info);
    }));
}

/// Message shown when the graphics driver stops responding.
pub const DRIVER_STOPPED: &str = "The graphics driver stopped responding, so OpenHero had to close. Updating the graphics driver may fix this.";

const LOST_MARK: &str = "the graphics driver stopped responding (render device lost):";

static LOST: Mutex<Option<String>> = Mutex::new(None);
static TOLD: AtomicBool = AtomicBool::new(false);
static PLAYER_DIALOG: AtomicBool = AtomicBool::new(false);

/// Enables the error dialog on a lost render device for interactive runs.
pub fn dialog_on_lost_device(player: PlayerRun) {
    PLAYER_DIALOG.store(player.0, Ordering::Relaxed);
}

/// Records that the render device was lost and why.
pub fn lose_device(reason: String) {
    let mut lost = LOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    lost.get_or_insert(reason);
}

/// Returns the recorded device-loss reason, if any.
pub fn device_lost() -> Option<String> {
    LOST.try_lock().ok().and_then(|lost| lost.clone())
}

fn lost_line(reason: &str) -> String {
    format!("{LOST_MARK} {reason}")
}

/// Whether `crash.txt` in `folder` was caused by a lost render device.
pub fn lost_device_in(folder: &Path) -> bool {
    std::fs::read_to_string(folder.join(CRASH)).is_ok_and(|text| text.contains(LOST_MARK))
}

fn tell_player() {
    if !PLAYER_DIALOG.load(Ordering::Relaxed) || TOLD.swap(true, Ordering::Relaxed) {
        return;
    }
    // The dialog holds the main thread until the player closes it.
    stop_watchdog();
    rfd::MessageDialog::new()
        .set_title("OpenHero")
        .set_description(DRIVER_STOPPED)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

/// Replaces Bevy's lost-device callback so a GPU driver hang records the
/// reason in `crash.txt` and exits cleanly instead of panicking silently.
/// Bevy's default handler for other render errors quits without a report, so
/// it is replaced as well (`on_render_error`).
pub struct DeviceLostPlugin;

impl Plugin for DeviceLostPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(First, end_on_lost_device)
            .add_systems(Update, heartbeat)
            .add_systems(Startup, record_adapter);
    }

    fn finish(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.add_systems(bevy::render::RenderStartup, watch_device);
            app.insert_resource(RenderErrorHandler(on_render_error));
        }
    }
}

fn record_adapter(adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>) {
    if let Some(adapter) = adapter {
        set_adapter(&format!("{} ({:?})", adapter.name, adapter.backend));
    }
}

fn watch_device(device: Res<bevy::render::renderer::RenderDevice>) {
    device
        .wgpu_device()
        .set_device_lost_callback(|reason, text| {
            let text = format!("{reason:?} {text}");
            bevy::log::error!("Caught DeviceLost error: {text}");
            lose_device(text);
        });
}

fn end_on_lost_device(mut exit: MessageWriter<AppExit>, mut ended: Local<bool>) {
    let Some(reason) = device_lost().filter(|_| !*ended) else {
        return;
    };
    *ended = true;
    bevy::log::error!("the render device was lost, so OpenHero ends");
    write_render_crash(&lost_line(&reason));
    tell_player();
    exit.write(AppExit::error());
}

/// Writes `crash.txt` for a fault of the renderer, unless this run already
/// has one.
fn write_render_crash(message: &str) {
    let hooked = HOOKED.try_lock().ok().and_then(|h| h.clone());
    if let Some((folder, facts)) = hooked
        && !folder.join(CRASH).exists()
    {
        let thread = std::thread::current();
        match write_crash(
            &folder,
            message,
            "the render device",
            thread.name().unwrap_or("unnamed"),
            "",
            &facts,
            crumbs().as_ref(),
        ) {
            Ok(()) => {
                bevy::log::error!("crash report written to {}", folder.join(CRASH).display());
            }
            Err(error) => {
                bevy::log::error!("cannot write {}: {error}", folder.join(CRASH).display());
            }
        }
    }
}

/// The report's line for a render error. Bevy leaves the description of an
/// out-of-memory error empty, so its source is used instead.
fn render_error_line(ty: ErrorType, description: &str, source: Option<&str>) -> String {
    let detail = [Some(description), source]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or("(no details)");
    format!("render error ({ty:?}): {detail}")
}

/// Writes `crash.txt` for a fatal render error and ends the program. Bevy
/// calls this every frame until the program has ended.
fn on_render_error(
    error: &RenderError,
    main_world: &mut World,
    _render_world: &mut World,
) -> RenderErrorPolicy {
    if matches!(error.ty, ErrorType::DeviceLost) {
        // `end_on_lost_device` writes the report and ends the program.
        lose_device(error.description.clone());
        return RenderErrorPolicy::StopRendering;
    }
    let source = error.source.as_ref().map(|source| source.to_string());
    write_render_crash(&render_error_line(
        error.ty,
        &error.description,
        source.as_deref(),
    ));
    main_world.write_message(AppExit::error());
    RenderErrorPolicy::StopRendering
}

/// How long the main thread may go without a frame before `hang.txt` is
/// written, and how often the watchdog looks.
const HANG_AFTER: Duration = Duration::from_secs(15);
const WATCHDOG_POLL: Duration = Duration::from_secs(2);

/// When the main thread last ran a frame, in milliseconds since `clock_ms`
/// was first read. It is 0 before the first frame, so a slow start is never
/// reported as a hang.
static LAST_BEAT_MS: AtomicU64 = AtomicU64::new(0);
static WATCHDOG_STOP: AtomicBool = AtomicBool::new(false);

fn clock_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed();
    u64::try_from(elapsed.as_millis())
        .unwrap_or(u64::MAX)
        .max(1)
}

fn heartbeat() {
    LAST_BEAT_MS.store(clock_ms(), Ordering::Relaxed);
}

/// What the watchdog has to report after a look at the main thread.
#[derive(Debug, PartialEq, Eq)]
enum Hang {
    Began(Duration),
    Ended(Duration),
}

/// The last beat before the hang being watched, if there is one.
#[derive(Default)]
struct HangWatch(Option<u64>);

impl HangWatch {
    /// Compares the last beat with the clock, both in milliseconds. Each hang
    /// is reported once when it begins and once when it ends.
    fn look(&mut self, beat: u64, now: u64) -> Option<Hang> {
        if beat == 0 {
            return None;
        }
        if let Some(stuck) = self.0 {
            if beat == stuck {
                return None;
            }
            self.0 = None;
            return Some(Hang::Ended(Duration::from_millis(
                beat.saturating_sub(stuck),
            )));
        }
        let stalled = Duration::from_millis(now.saturating_sub(beat));
        if stalled < HANG_AFTER {
            return None;
        }
        self.0 = Some(beat);
        Some(Hang::Began(stalled))
    }
}

/// Starts the thread that writes `hang.txt` into `folder` when the main
/// thread runs no frame for `HANG_AFTER`. A long load can do the same, so the
/// report also says when the main thread came back. Call once per process.
pub fn start_watchdog(folder: PathBuf) {
    let spawned = std::thread::Builder::new()
        .name("hang watchdog".into())
        .spawn(move || {
            let mut watch = HangWatch::default();
            loop {
                std::thread::sleep(WATCHDOG_POLL);
                if WATCHDOG_STOP.load(Ordering::Relaxed) {
                    return;
                }
                // The beat is read first, so it is never newer than the clock.
                let beat = LAST_BEAT_MS.load(Ordering::Relaxed);
                if let Some(hang) = watch.look(beat, clock_ms()) {
                    report_hang(&folder, &hang);
                }
            }
        });
    if let Err(error) = spawned {
        eprintln!("cannot start the hang watchdog: {error}");
    }
}

/// Stops the watchdog when the program ends.
pub fn stop_watchdog() {
    WATCHDOG_STOP.store(true, Ordering::Relaxed);
}

/// How long the program may take to close after it was told to end.
const CLOSING_LIMIT: Duration = Duration::from_secs(5);

/// Makes the program end even when closing it gets stuck.
///
/// Bevy drops its render thread's channels on the main thread while that
/// thread may still wait for work only the main thread can do. Neither then
/// goes on, and the game stays in memory without a window. This starts a
/// clock when the program is told to end, and ends the process when the clock
/// runs out. The last frame, which writes the saves, has finished by then.
/// Only the program itself calls this, never a test.
pub fn end_even_if_stuck(app: &mut App, folder: Option<PathBuf>) {
    app.add_systems(
        Last,
        move |mut exits: MessageReader<AppExit>, mut told: Local<bool>| {
            let Some(exit) = exits.read().last() else {
                return;
            };
            if std::mem::replace(&mut *told, true) {
                return;
            }
            let code = match exit {
                AppExit::Success => 0,
                AppExit::Error(code) => i32::from(code.get()),
            };
            let folder = folder.clone();
            let clock = std::thread::Builder::new()
                .name("closing clock".into())
                .spawn(move || {
                    std::thread::sleep(CLOSING_LIMIT);
                    eprintln!("closing took too long, so the program ends here");
                    if let Some(folder) = &folder {
                        mark(folder, ENDED);
                    }
                    // Exit handlers could wait for the stuck threads.
                    #[cfg(unix)]
                    // SAFETY: `_exit` only ends the process.
                    unsafe {
                        libc::_exit(code)
                    }
                    #[cfg(not(unix))]
                    std::process::exit(code);
                });
            if let Err(error) = clock {
                eprintln!("cannot start the closing clock: {error}");
            }
        },
    );
}

fn report_hang(folder: &Path, hang: &Hang) {
    let path = folder.join(HANG);
    let text = match hang {
        Hang::Began(stalled) => {
            let facts = HOOKED
                .try_lock()
                .ok()
                .and_then(|hooked| hooked.as_ref().map(|(_, facts)| facts.clone()))
                .unwrap_or_else(facts);
            let crumbs =
                crumbs().map_or_else(|| "breadcrumbs: unavailable\n".into(), |c| c.to_string());
            format!(
                "the main thread has not responded for {:.1} s\n\n{facts}\n{crumbs}\n",
                stalled.as_secs_f64()
            )
        }
        Hang::Ended(stalled) => format!(
            "the main thread responded again after {:.1} s\n\n",
            stalled.as_secs_f64()
        ),
    };
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| {
            std::io::Write::write_all(&mut file, text.as_bytes())?;
            file.sync_all()
        });
    let first = text.lines().next().unwrap_or_default();
    match written {
        Ok(()) => bevy::log::warn!("{first}; see {}", path.display()),
        Err(error) => bevy::log::warn!("{first}; cannot write {}: {error}", path.display()),
    }
}

/// Message shown when only a CPU software renderer is available.
pub const SOFTWARE_ONLY: &str = "OpenHero could not find a graphics card that supports Vulkan or DirectX 12, so it has to close. Set OPENHERO_SOFTWARE_RENDERER=1 to run on a software renderer anyway.";

const ALLOW_SOFTWARE: &str = "OPENHERO_SOFTWARE_RENDERER";

/// Returns whether a windowed player run should refuse a CPU software renderer.
pub fn refuses_adapter(is_cpu: bool, scripted: bool, allowed: bool) -> bool {
    is_cpu && !scripted && !allowed
}

/// Refuses a CPU software renderer on interactive player runs unless
/// `OPENHERO_SOFTWARE_RENDERER=1` is set.
pub fn refuse_software_adapter(
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    player: Option<Res<PlayerRun>>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(adapter) = adapter else { return };
    let is_cpu = format!("{:?}", adapter.device_type) == "Cpu";
    let is_player = player.is_some_and(|p| p.0);
    let allowed = std::env::var(ALLOW_SOFTWARE).is_ok_and(|value| value == "1");
    if !refuses_adapter(is_cpu, !is_player, allowed) {
        return;
    }
    bevy::log::error!(
        adapter = %adapter.name,
        backend = ?adapter.backend,
        "only a software renderer was found ({ALLOW_SOFTWARE}=1 overrides)"
    );
    rfd::MessageDialog::new()
        .set_title("OpenHero")
        .set_description(SOFTWARE_ONLY)
        .set_level(rfd::MessageLevel::Error)
        .show();
    exit.write(AppExit::error());
}

/// Writes (or appends) `crash.txt` inside `folder` and updates
/// `latest-crash.txt` in the parent `runs` directory.
pub fn write_crash(
    folder: &Path,
    message: &str,
    location: &str,
    thread: &str,
    backtrace: &str,
    facts: &str,
    crumbs: Option<&Breadcrumbs>,
) -> std::io::Result<()> {
    use std::io::Write;
    let crumbs = crumbs.map_or_else(|| "breadcrumbs: unavailable\n".into(), ToString::to_string);
    let text = format!(
        "panic: {message}\nat {location}\nthread {thread}\n\n{facts}\n{crumbs}\nbacktrace:\n{backtrace}\n"
    );
    let crash_path = folder.join(CRASH);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&crash_path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    if let Some(parent) = folder.parent() {
        let _ = std::fs::write(
            parent.join(LATEST_CRASH),
            format!("{}\n", crash_path.display()),
        );
    }
    Ok(())
}

/// Mirrors stdout and stderr (on Unix) or Bevy's log stream (on non-Unix) into
/// `log.txt` inside `folder`, syncing to disk so a hard freeze keeps recent lines.
/// Safe to call once per process.
pub fn start_run_log(folder: &Path) {
    run_log::start(folder);
}

/// Returns a Bevy `LogPlugin` layer that writes log events to `log.txt` on
/// platforms without `tee_fd` stdout/stderr mirroring (such as Windows).
pub fn log_layer(_app: &mut App) -> Option<bevy::log::BoxedLayer> {
    #[cfg(unix)]
    {
        None
    }
    #[cfg(not(unix))]
    {
        run_log::shared().map(build_file_log_layer)
    }
}

/// Installs async-signal-safe handlers for fatal OS signals (`SIGSEGV`,
/// `SIGABRT`, `SIGBUS`, `SIGFPE`, `SIGILL`) that write `crash.txt` and update
/// `latest-crash.txt` before re-raising the signal. No-op on non-Unix.
pub fn install_signal_handlers(folder: &Path) {
    #[cfg(unix)]
    signal_crash::install(folder);
    #[cfg(not(unix))]
    let _ = folder;
}

/// The most a run's log may hold. A driver that has lost its device can
/// report the same errors every frame, and such a log once reached 12 GB.
const LOG_LIMIT: u64 = 256 * 1024 * 1024;

struct SyncedLog {
    file: std::fs::File,
    last_sync: std::time::Instant,
    /// How many more bytes the log takes.
    room: u64,
}

impl SyncedLog {
    fn new(file: std::fs::File) -> Self {
        Self {
            file,
            last_sync: std::time::Instant::now(),
            room: LOG_LIMIT,
        }
    }

    fn write_and_sync(&mut self, bytes: &[u8], force_sync: bool) {
        use std::io::Write;
        if self.room == 0 {
            return;
        }
        let _ = self.file.write_all(bytes);
        self.room = self.room.saturating_sub(bytes.len() as u64);
        if self.room == 0 {
            let _ = self
                .file
                .write_all(b"\nThis log is full. Nothing after this line is kept.\n");
        }
        let _ = self.file.flush();
        if force_sync || self.last_sync.elapsed() >= Duration::from_millis(200) {
            let _ = self.file.sync_data();
            self.last_sync = std::time::Instant::now();
        }
    }
}

struct RunLogMakeWriter(std::sync::Arc<Mutex<SyncedLog>>);

struct RunLogWriter(std::sync::Arc<Mutex<SyncedLog>>);

impl<'a> bevy::log::tracing_subscriber::fmt::MakeWriter<'a> for RunLogMakeWriter {
    type Writer = RunLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RunLogWriter(std::sync::Arc::clone(&self.0))
    }
}

impl std::io::Write for RunLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let force_sync = buf
            .windows(5)
            .any(|w| w == b"ERROR" || w == b"WARN " || w == b"perf:");
        if let Ok(mut log) = self.0.lock() {
            log.write_and_sync(buf, force_sync);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Ok(mut log) = self.0.lock() {
            let _ = std::io::Write::flush(&mut log.file);
        }
        Ok(())
    }
}

#[cfg_attr(unix, allow(dead_code))]
fn build_file_log_layer(log: std::sync::Arc<Mutex<SyncedLog>>) -> bevy::log::BoxedLayer {
    Box::new(
        bevy::log::tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(RunLogMakeWriter(log)),
    )
}

#[cfg(unix)]
mod run_log {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{LOG, SyncedLog, facts};

    static STARTED: AtomicBool = AtomicBool::new(false);

    pub fn start(folder: &Path) {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let log_path = folder.join(LOG);
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) else {
            return;
        };
        let _ = write!(file, "=== OpenHero run log ===\n{}\n", facts());
        let _ = file.flush();
        let _ = file.sync_data();
        let shared = Arc::new(Mutex::new(SyncedLog::new(file)));
        tee_fd(
            libc::STDOUT_FILENO,
            Arc::clone(&shared),
            "openhero-stdout-log",
        );
        tee_fd(libc::STDERR_FILENO, shared, "openhero-stderr-log");
    }

    fn tee_fd(target_fd: libc::c_int, log_file: Arc<Mutex<SyncedLog>>, thread_name: &str) {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element array for `pipe`.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return;
        }
        let read_fd = fds[0];
        let write_fd = fds[1];
        // SAFETY: duplicate the original terminal fd before replacing it.
        let orig_fd = unsafe { libc::dup(target_fd) };
        if orig_fd < 0 {
            unsafe {
                libc::close(read_fd);
                libc::close(write_fd);
            }
            return;
        }
        // Keep the pipe's read end and the saved terminal fd out of child
        // processes (such as a story restart): if a child inherits `read_fd`,
        // the pipe never returns EPIPE after the parent exits and the child
        // deadlocks once the 64 KiB pipe buffer fills.
        unsafe {
            libc::fcntl(read_fd, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(write_fd, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(orig_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        // SAFETY: redirect `target_fd` (stdout or stderr) into the pipe.
        if unsafe { libc::dup2(write_fd, target_fd) } < 0 {
            unsafe {
                libc::close(orig_fd);
                libc::close(read_fd);
                libc::close(write_fd);
            }
            return;
        }
        unsafe {
            libc::close(write_fd);
        }

        let _ = std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                let mut orig_alive = true;
                loop {
                    // SAFETY: `read_fd` is owned exclusively by this thread.
                    let n = unsafe {
                        libc::read(read_fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len())
                    };
                    if n < 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        break;
                    }
                    if n == 0 {
                        break;
                    }
                    let chunk = &buf[..n as usize];
                    if orig_alive {
                        let mut written = 0;
                        while written < chunk.len() {
                            // SAFETY: `orig_fd` is owned exclusively by this thread.
                            let w = unsafe {
                                libc::write(
                                    orig_fd,
                                    chunk[written..].as_ptr().cast::<libc::c_void>(),
                                    chunk.len() - written,
                                )
                            };
                            if w < 0 {
                                let err = std::io::Error::last_os_error();
                                if err.kind() == std::io::ErrorKind::Interrupted {
                                    continue;
                                }
                                // Stop mirroring to the original fd on EPIPE/EBADF,
                                // but keep writing to `log.txt`.
                                orig_alive = false;
                                break;
                            }
                            written += w as usize;
                        }
                    }
                    if let Ok(mut f) = log_file.lock() {
                        f.write_and_sync(chunk, false);
                    }
                }
                unsafe {
                    libc::close(read_fd);
                    libc::close(orig_fd);
                }
            });
    }
}

#[cfg(not(unix))]
mod run_log {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{LOG, SyncedLog, facts};

    static STARTED: AtomicBool = AtomicBool::new(false);
    static LOG_STATE: Mutex<Option<Arc<Mutex<SyncedLog>>>> = Mutex::new(None);

    pub fn start(folder: &Path) {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let log_path = folder.join(LOG);
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) else {
            return;
        };
        let _ = write!(file, "=== OpenHero run log ===\n{}\n", facts());
        let _ = file.flush();
        let _ = file.sync_all();
        if let Ok(mut state) = LOG_STATE.lock() {
            *state = Some(Arc::new(Mutex::new(SyncedLog::new(file))));
        }
    }

    pub fn shared() -> Option<Arc<Mutex<SyncedLog>>> {
        LOG_STATE.lock().ok().and_then(|s| s.clone())
    }
}

#[cfg(unix)]
mod signal_crash {
    use std::cell::UnsafeCell;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::{CRASH, LATEST_CRASH};

    struct StaticBuf<const N: usize> {
        writing: AtomicBool,
        len: AtomicUsize,
        data: UnsafeCell<[u8; N]>,
    }

    // SAFETY: writers serialize via `writing` (swap true/false), and the signal
    // handler only reads when `writing` is false.
    unsafe impl<const N: usize> Sync for StaticBuf<N> {}

    impl<const N: usize> StaticBuf<N> {
        const fn new() -> Self {
            Self {
                writing: AtomicBool::new(false),
                len: AtomicUsize::new(0),
                data: UnsafeCell::new([0u8; N]),
            }
        }

        fn store(&self, bytes: &[u8]) {
            if self.writing.swap(true, Ordering::Acquire) {
                return;
            }
            let copy_len = bytes.len().min(N.saturating_sub(1));
            // SAFETY: exclusive write access while `writing` is true.
            unsafe {
                let dst = &mut *self.data.get();
                dst[..copy_len].copy_from_slice(&bytes[..copy_len]);
                dst[copy_len] = 0;
            }
            self.len.store(copy_len, Ordering::Release);
            self.writing.store(false, Ordering::Release);
        }

        /// Reads the buffer without blocking. Returns `None` if a writer is
        /// mid-update.
        unsafe fn try_slice(&self) -> Option<&[u8]> {
            if self.writing.load(Ordering::Acquire) {
                return None;
            }
            let len = self.len.load(Ordering::Acquire).min(N.saturating_sub(1));
            if len == 0 {
                return None;
            }
            // SAFETY: caller ensures no concurrent writer is active (`writing` is false).
            Some(unsafe { &(&*self.data.get())[..len] })
        }

        /// Returns a NUL-terminated C string pointer if non-empty and unlocked.
        unsafe fn try_cstr(&self) -> Option<*const libc::c_char> {
            if self.writing.load(Ordering::Acquire) {
                return None;
            }
            if self.len.load(Ordering::Acquire) == 0 {
                return None;
            }
            // SAFETY: caller ensures no concurrent writer is active (`writing` is false).
            Some(unsafe { (*self.data.get()).as_ptr().cast::<libc::c_char>() })
        }
    }

    static CRASH_PATH: StaticBuf<1024> = StaticBuf::new();
    static LATEST_PATH: StaticBuf<1024> = StaticBuf::new();
    static FACTS_BUF: StaticBuf<1024> = StaticBuf::new();
    static CRUMBS_BUF: StaticBuf<1024> = StaticBuf::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static IN_HANDLER: AtomicBool = AtomicBool::new(false);

    const ALT_STACK_SIZE: usize = 65536;
    static mut ALT_STACK: [u8; ALT_STACK_SIZE] = [0u8; ALT_STACK_SIZE];

    #[cfg(target_env = "gnu")]
    unsafe extern "C" {
        fn backtrace(buffer: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
        fn backtrace_symbols_fd(
            buffer: *const *mut libc::c_void,
            size: libc::c_int,
            fd: libc::c_int,
        );
    }

    pub fn set_facts(text: &str) {
        FACTS_BUF.store(text.as_bytes());
    }

    pub fn set_crumbs(text: &str) {
        CRUMBS_BUF.store(text.as_bytes());
    }

    pub fn install(folder: &Path) {
        let crash_path = folder.join(CRASH);
        CRASH_PATH.store(crash_path.as_os_str().as_bytes());
        if let Some(parent) = folder.parent() {
            LATEST_PATH.store(parent.join(LATEST_CRASH).as_os_str().as_bytes());
        }
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return;
        }
        unsafe {
            let stack = libc::stack_t {
                ss_sp: std::ptr::addr_of_mut!(ALT_STACK).cast::<libc::c_void>(),
                ss_flags: 0,
                ss_size: ALT_STACK_SIZE,
            };
            libc::sigaltstack(&stack, std::ptr::null_mut());

            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_signal as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESETHAND | libc::SA_ONSTACK;
            libc::sigemptyset(&mut action.sa_mask);

            for sig in [
                libc::SIGSEGV,
                libc::SIGABRT,
                libc::SIGBUS,
                libc::SIGFPE,
                libc::SIGILL,
            ] {
                libc::sigaction(sig, &action, std::ptr::null_mut());
            }
        }
    }

    pub(super) fn signal_name(sig: libc::c_int) -> &'static [u8] {
        match sig {
            libc::SIGSEGV => b"SIGSEGV",
            libc::SIGABRT => b"SIGABRT",
            libc::SIGBUS => b"SIGBUS",
            libc::SIGFPE => b"SIGFPE",
            libc::SIGILL => b"SIGILL",
            _ => b"UNKNOWN",
        }
    }

    pub(super) fn format_u64_dec(mut n: u64, out: &mut [u8; 24]) -> &[u8] {
        let mut i = out.len();
        if n == 0 {
            i -= 1;
            out[i] = b'0';
            return &out[i..];
        }
        while n > 0 && i > 0 {
            i -= 1;
            out[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        &out[i..]
    }

    pub(super) fn format_usize_hex(mut n: usize, out: &mut [u8; 20]) -> &[u8] {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut i = out.len();
        if n == 0 {
            i -= 1;
            out[i] = b'0';
        } else {
            while n > 0 && i > 2 {
                i -= 1;
                out[i] = HEX[n & 0xf];
                n >>= 4;
            }
        }
        i -= 1;
        out[i] = b'x';
        i -= 1;
        out[i] = b'0';
        &out[i..]
    }

    unsafe fn write_all(fd: libc::c_int, bytes: &[u8]) {
        let mut written = 0;
        while written < bytes.len() {
            // SAFETY: `fd` is a valid open file descriptor and `bytes` is valid memory.
            let w = unsafe {
                libc::write(
                    fd,
                    bytes[written..].as_ptr().cast::<libc::c_void>(),
                    bytes.len() - written,
                )
            };
            if w <= 0 {
                break;
            }
            written += w as usize;
        }
    }

    extern "C" fn handle_signal(
        sig: libc::c_int,
        info: *mut libc::siginfo_t,
        _context: *mut libc::c_void,
    ) {
        if IN_HANDLER.swap(true, Ordering::SeqCst) {
            unsafe {
                libc::_exit(128 + sig);
            }
        }
        unsafe {
            let mut dec_buf = [0u8; 24];
            let mut hex_buf = [0u8; 20];
            let sig_num = format_u64_dec(sig.max(0) as u64, &mut dec_buf);
            let fault_addr = if info.is_null() {
                0usize
            } else {
                (*info).si_addr() as usize
            };
            let addr_hex = format_usize_hex(fault_addr, &mut hex_buf);

            if let Some(cpath) = CRASH_PATH.try_cstr() {
                let fd = libc::open(
                    cpath,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                    0o644,
                );
                if fd >= 0 {
                    write_all(fd, b"signal: ");
                    write_all(fd, signal_name(sig));
                    write_all(fd, b" (");
                    write_all(fd, sig_num);
                    write_all(fd, b") at address ");
                    write_all(fd, addr_hex);
                    write_all(fd, b"\n\n");
                    if let Some(facts) = FACTS_BUF.try_slice() {
                        write_all(fd, facts);
                        write_all(fd, b"\n");
                    }
                    if let Some(crumbs) = CRUMBS_BUF.try_slice() {
                        write_all(fd, crumbs);
                        write_all(fd, b"\n");
                    } else {
                        write_all(fd, b"breadcrumbs: unavailable\n\n");
                    }
                    write_all(fd, b"backtrace:\n");
                    #[cfg(target_env = "gnu")]
                    {
                        let mut frames = [std::ptr::null_mut::<libc::c_void>(); 64];
                        let count = backtrace(frames.as_mut_ptr(), frames.len() as libc::c_int);
                        if count > 0 {
                            backtrace_symbols_fd(frames.as_ptr(), count, fd);
                        }
                    }
                    #[cfg(not(target_env = "gnu"))]
                    {
                        write_all(fd, b"(native signal backtrace unavailable on this libc)\n");
                    }
                    write_all(fd, b"\n");
                    libc::fsync(fd);
                    libc::close(fd);
                }
                if let Some(lpath) = LATEST_PATH.try_cstr() {
                    let lfd =
                        libc::open(lpath, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o644);
                    if lfd >= 0 {
                        if let Some(path_bytes) = CRASH_PATH.try_slice() {
                            write_all(lfd, path_bytes);
                            write_all(lfd, b"\n");
                        }
                        libc::fsync(lfd);
                        libc::close(lfd);
                    }
                }
            }
            // Also write a brief notice to stderr.
            write_all(libc::STDERR_FILENO, b"OpenHero fatal signal: ");
            write_all(libc::STDERR_FILENO, signal_name(sig));
            if let Some(path_bytes) = CRASH_PATH.try_slice() {
                write_all(libc::STDERR_FILENO, b" (crash report: ");
                write_all(libc::STDERR_FILENO, path_bytes);
                write_all(libc::STDERR_FILENO, b")");
            }
            write_all(libc::STDERR_FILENO, b"\n");

            // SA_RESETHAND reset this signal to SIG_DFL; re-raise so the exit
            // code and core dump reflect the original signal.
            libc::raise(sig);
            libc::_exit(128 + sig);
        }
    }
}

/// Writes an empty marker file (`ENDED`, `SEEN`, `PLAYER`) into `folder`.
pub fn mark(folder: &Path, name: &str) {
    if let Err(error) = std::fs::write(folder.join(name), b"") {
        eprintln!("cannot write {}: {error}", folder.join(name).display());
    }
}

/// Returns the newest interactive run in `runs` (other than `current`) that
/// crashed or never wrote `ENDED` and has not yet been marked `SEEN`.
pub fn unexpected_end(runs: &Path, current: &Path) -> Option<PathBuf> {
    let mut folders = run_folders(runs);
    folders.sort();
    folders.into_iter().rev().find(|folder| {
        folder != current
            && folder.join(PLAYER).exists()
            && !folder.join(SEEN).exists()
            && (folder.join(CRASH).exists() || !folder.join(ENDED).exists())
    })
}

pub fn run_folders(runs: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(runs).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        },
    )
}

/// Keeps the newest `keep` run folders plus up to `CRASHES_KEPT` recent crashes.
pub fn kept(mut folders: Vec<PathBuf>, keep: usize, now: SystemTime) -> Vec<PathBuf> {
    folders.sort();
    let old = folders.len().saturating_sub(keep);
    let recent = |folder: &PathBuf| {
        std::fs::metadata(folder.join(CRASH))
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| {
                now.duration_since(at)
                    .map_or(true, |age| age < Duration::from_secs(CRASH_DAYS * 86_400))
            })
    };
    let mut crashed: Vec<PathBuf> = folders[..old]
        .iter()
        .filter(|folder| recent(folder))
        .cloned()
        .collect();
    crashed.drain(..crashed.len().saturating_sub(CRASHES_KEPT));
    crashed.extend(folders.drain(old..));
    crashed
}

/// Removes old run folders in `runs`, keeping the newest `keep` plus recent crashes.
pub fn prune(runs: &Path, keep: usize) {
    let all = run_folders(runs);
    let keep_set: std::collections::HashSet<PathBuf> = kept(all.clone(), keep, SystemTime::now())
        .into_iter()
        .collect();
    for folder in all {
        if !keep_set.contains(&folder) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unexpected_end_finds_unseen_crashed_player_run() {
        let root = std::env::temp_dir().join(format!("openhero-crash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let clean = root.join("0001");
        let crashed = root.join("0002");
        let current = root.join("0003");
        for dir in [&clean, &crashed, &current] {
            std::fs::create_dir_all(dir).unwrap();
            mark(dir, PLAYER);
        }
        mark(&clean, ENDED);
        assert_eq!(unexpected_end(&root, &current), Some(crashed.clone()));
        mark(&crashed, SEEN);
        assert_eq!(unexpected_end(&root, &current), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_cpu_adapter_for_windowed_player_only() {
        assert!(refuses_adapter(true, false, false));
        assert!(!refuses_adapter(true, true, false));
        assert!(!refuses_adapter(true, false, true));
        assert!(!refuses_adapter(false, false, false));
    }

    #[test]
    fn write_crash_creates_report_and_updates_latest_pointer() {
        let root =
            std::env::temp_dir().join(format!("openhero-crash-write-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = root.join("0001-123");
        std::fs::create_dir_all(&run).unwrap();
        let crumbs = Breadcrumbs {
            tick: 42,
            area: "Tython".into(),
            conversation: None,
            target: None,
            screen: Some("world".into()),
        };
        write_crash(
            &run,
            "test panic",
            "src/test.rs:10",
            "main",
            "frame 0",
            "OpenHero 0.1.1\n",
            Some(&crumbs),
        )
        .unwrap();
        let crash_text = std::fs::read_to_string(run.join(CRASH)).unwrap();
        assert!(crash_text.contains("panic: test panic"));
        assert!(crash_text.contains("area Tython"));
        let latest = std::fs::read_to_string(root.join(LATEST_CRASH)).unwrap();
        assert_eq!(latest.trim(), run.join(CRASH).display().to_string());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn signal_formatters_format_numbers_and_addresses() {
        let mut dec = [0u8; 24];
        assert_eq!(signal_crash::format_u64_dec(0, &mut dec), b"0");
        assert_eq!(signal_crash::format_u64_dec(11, &mut dec), b"11");
        let mut hex = [0u8; 20];
        assert_eq!(signal_crash::format_usize_hex(0, &mut hex), b"0x0");
        assert_eq!(
            signal_crash::format_usize_hex(0xdeadbeef, &mut hex),
            b"0xdeadbeef"
        );
        assert_eq!(signal_crash::signal_name(libc::SIGSEGV), b"SIGSEGV");
    }

    #[test]
    fn a_full_log_says_so_once_and_takes_no_more() {
        let folder = std::env::temp_dir().join(format!("openhero-full-log-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(LOG);
        let mut log = SyncedLog::new(std::fs::File::create(&path).unwrap());
        log.room = 8;
        for _ in 0..3 {
            log.write_and_sync(b"12345", true);
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("1234512345\n"), "{text}");
        assert_eq!(text.matches("This log is full").count(), 1);
        assert!(!text.contains("123451234512345"));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn synced_log_and_make_writer_flush_lines_to_disk() {
        use bevy::log::tracing_subscriber::fmt::MakeWriter;
        use std::io::Write;

        let root =
            std::env::temp_dir().join(format!("openhero-runlog-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(LOG);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let make = RunLogMakeWriter(std::sync::Arc::new(Mutex::new(SyncedLog::new(file))));
        let mut writer = make.make_writer();
        writer.write_all(b"INFO test line\n").unwrap();
        writer.write_all(b"ERROR urgent line\n").unwrap();
        writer.flush().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("INFO test line"));
        assert!(text.contains("ERROR urgent line"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn render_error_line_falls_back_to_the_source() {
        assert_eq!(
            render_error_line(ErrorType::Validation, " bad bind group ", Some("source")),
            "render error (Validation): bad bind group"
        );
        assert_eq!(
            render_error_line(ErrorType::OutOfMemory, "", Some("Out of Memory")),
            "render error (OutOfMemory): Out of Memory"
        );
        assert_eq!(
            render_error_line(ErrorType::Internal, "", None),
            "render error (Internal): (no details)"
        );
    }

    #[test]
    fn hang_watch_reports_each_hang_once_and_its_end() {
        let mut watch = HangWatch::default();
        assert_eq!(watch.look(0, 60_000), None, "still starting");
        assert_eq!(watch.look(60_000, 74_999), None);
        assert_eq!(
            watch.look(60_000, 75_000),
            Some(Hang::Began(Duration::from_secs(15)))
        );
        assert_eq!(watch.look(60_000, 77_000), None, "already reported");
        assert_eq!(
            watch.look(80_000, 80_010),
            Some(Hang::Ended(Duration::from_secs(20)))
        );
        assert_eq!(watch.look(80_000, 82_000), None);
    }

    #[test]
    fn hang_report_records_the_hang_and_the_recovery() {
        let root = std::env::temp_dir().join(format!("openhero-hang-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        report_hang(&root, &Hang::Began(Duration::from_secs(16)));
        report_hang(&root, &Hang::Ended(Duration::from_secs(20)));
        let text = std::fs::read_to_string(root.join(HANG)).unwrap();
        assert!(text.contains("has not responded for 16.0 s"));
        assert!(text.contains("responded again after 20.0 s"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn render_error_writes_one_report_and_ends_the_program() {
        let root =
            std::env::temp_dir().join(format!("openhero-render-error-test-{}", std::process::id()));
        let run = root.join("0001-1");
        std::fs::create_dir_all(&run).unwrap();
        *HOOKED.lock().unwrap() = Some((run.clone(), "test facts\n".into()));
        let mut main_world = World::new();
        main_world.init_resource::<Messages<AppExit>>();
        let error = RenderError {
            ty: ErrorType::Validation,
            description: "bad bind group".into(),
            source: None,
        };
        for _ in 0..2 {
            let policy = on_render_error(&error, &mut main_world, &mut World::new());
            assert!(matches!(policy, RenderErrorPolicy::StopRendering));
        }
        *HOOKED.lock().unwrap() = None;
        let text = std::fs::read_to_string(run.join(CRASH)).unwrap();
        assert_eq!(
            text.matches("render error (Validation): bad bind group")
                .count(),
            1
        );
        assert!(text.contains("test facts"));
        assert!(!main_world.resource::<Messages<AppExit>>().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
