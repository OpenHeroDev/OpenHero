//! Dynamic resolution: lowers the size the 3D world is drawn at when the
//! graphics card cannot hold the target frame rate, and raises it again when
//! the card has room. FSR 1.0 stretches the smaller picture to the window.
//!
//! The work is split in three. [`Controller`] holds the rules and sees one
//! [`WindowSummary`] for each second of play. [`Driver`] collects the frames
//! of each second and leaves out the ones that say nothing about play.
//! [`choose_scale`] reads the game's state, and writes the answer to
//! [`DynamicScale`]. `graphics::sync_upscaler` puts that on the camera.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::{Monitor, OnMonitor, PrimaryWindow, WindowOccluded};
use viewer::Stage;
use viewer::display::Display;
use viewer::drawn::DrawnFrames;
use viewer::gpu_time::{GpuFrameTime, MeasureGpuTime};

use crate::Game;

/// The share of the window's width and height the 3D world is drawn at.
/// `None` means that dynamic resolution is not in use.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct DynamicScale(pub Option<f32>);

/// Adds [`DynamicScale`] and the system that chooses it. The program also
/// needs `viewer::gpu_time::GpuTimePlugin`, which measures the GPU time.
pub(crate) struct DynamicResolutionPlugin;

impl Plugin for DynamicResolutionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DynamicScale>()
            .init_resource::<MeasureGpuTime>()
            .init_resource::<GpuFrameTime>()
            .add_systems(
                Update,
                // `sync_upscaler` runs later in the same frame, so a new
                // scale is drawn in the frame it is chosen in.
                choose_scale
                    .after(Stage::Input)
                    .before(crate::graphics::sync_upscaler),
            );
    }
}

/// How many sizes there are: 12/12, 11/12 and so on down to 6/12 of the
/// window's width and height.
const STOPS: usize = 7;
/// The stop with the smallest picture, 6/12 of each side.
const LOWEST_STOP: usize = STOPS - 1;

/// The share of the width and height that `stop` draws. Stop 0 is the full
/// size.
fn stop_scale(stop: usize) -> f32 {
    (12 - stop.min(LOWEST_STOP)) as f32 / 12.0
}

/// The scale of a stop as a whole percentage, for the log.
fn stop_percent(stop: usize) -> u32 {
    (stop_scale(stop) * 100.0).round() as u32
}

/// The share of the GPU time at full size that does not depend on the size
/// of the picture, such as shadow maps and the HUD. This is an estimate. The
/// other 65% is taken to follow the number of pixels.
const FIXED_SHARE: f32 = 0.35;

/// The GPU time expected at stop `to`, from the time measured at stop
/// `from`.
fn projected_ms(gpu_ms: f32, from: usize, to: usize) -> f32 {
    let cost = |stop| FIXED_SHARE + (1.0 - FIXED_SHARE) * stop_scale(stop).powi(2);
    gpu_ms * cost(to) / cost(from)
}

/// A window misses the target below this share of the target frame rate. The
/// frame limiter holds the rate at or a hair below the limit, and that must
/// not count as a miss.
const FPS_MET: f32 = 0.985;
/// The GPU is the bottleneck above this share of the budget.
const OVERLOADED: f32 = 0.92;
/// How many overloaded windows in a row lower the scale by one stop.
const OVERLOADED_WINDOWS: u32 = 3;
/// The GPU is severely overloaded from this share of the budget up.
const SEVERE: f32 = 1.25;
/// How many severely overloaded windows in a row lower the scale at once.
const SEVERE_WINDOWS: u32 = 2;
/// The GPU has room below this share of the budget.
const CALM: f32 = 0.68;
/// How many windows with room in a row raise the scale by one stop.
const CALM_WINDOWS: u32 = 10;
/// The time projected for the next stop up must stay below this share of the
/// budget.
const ROOM_AFTER_STEP_UP: f32 = 0.85;
/// Each bounce takes this much more off [`ROOM_AFTER_STEP_UP`] for the stop
/// that bounced.
const ROOM_PER_BOUNCE: f32 = 0.15;
/// How many windows must pass after a step down before a step up. Each
/// bounce doubles it.
const COOLDOWN_WINDOWS: u32 = 10;
/// The most bounces that count, which makes the longest cooldown 40 windows.
const MAX_BOUNCES: u32 = 2;
/// A step down this many windows or fewer after a step up is a bounce.
const BOUNCE_WINDOWS: u32 = 15;
/// One bounce is forgotten after this many windows without a step down.
const FORGET_WINDOWS: u32 = 120;

/// What about one second of play measured.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowSummary {
    /// The average GPU time of a frame, in milliseconds.
    gpu_ms: f32,
    /// The frame rate over the whole window.
    fps: f32,
    /// The time one frame may take at the target frame rate, in
    /// milliseconds.
    budget_ms: f32,
}

/// A change from one stop to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    from: usize,
    to: usize,
}

/// The rules that choose the stop. It knows nothing about Bevy or the clock,
/// and counts time in windows.
#[derive(Clone, Debug, Default)]
struct Controller {
    stop: usize,
    /// How many windows in a row were overloaded.
    overloaded: u32,
    /// How many windows in a row were severely overloaded.
    severe: u32,
    /// The lowest GPU time of the severely overloaded windows in a row.
    severe_low_ms: f32,
    /// How many windows in a row had room for a step up.
    calm: u32,
    /// How many windows ago the last step down was.
    since_down: Option<u32>,
    /// How many windows ago the last step up was. A step down clears it.
    since_up: Option<u32>,
    /// How many bounces still count.
    bounces: u32,
    /// The stop that the last bounce stepped down from.
    bounced_stop: usize,
    /// How many windows have passed since the last step down or the last
    /// time a bounce was forgotten.
    quiet: u32,
}

impl Controller {
    /// Judges one window. Returns the step it causes, if any.
    fn judge(&mut self, window: WindowSummary) -> Option<Step> {
        let WindowSummary {
            gpu_ms,
            fps,
            budget_ms,
        } = window;
        self.pass_window();

        // The GPU lowers its clock under a light load, and its time per
        // frame then grows although it could go faster. A long GPU time
        // therefore counts only while the frame rate falls short.
        let short = fps < FPS_MET * 1000.0 / budget_ms;
        if short && gpu_ms > OVERLOADED * budget_ms {
            self.overloaded += 1;
        } else {
            self.overloaded = 0;
        }
        if short && gpu_ms >= SEVERE * budget_ms {
            self.severe_low_ms = if self.severe == 0 {
                gpu_ms
            } else {
                self.severe_low_ms.min(gpu_ms)
            };
            self.severe += 1;
        } else {
            self.severe = 0;
        }
        if gpu_ms < CALM * budget_ms && self.fits_above(gpu_ms, budget_ms) {
            self.calm += 1;
        } else {
            self.calm = 0;
        }

        if self.stop < LOWEST_STOP {
            if self.severe >= SEVERE_WINDOWS {
                let to = (self.stop + 1..STOPS)
                    .find(|&to| projected_ms(self.severe_low_ms, self.stop, to) <= budget_ms)
                    .unwrap_or(LOWEST_STOP);
                return Some(self.step_down(to));
            }
            if self.overloaded >= OVERLOADED_WINDOWS {
                return Some(self.step_down(self.stop + 1));
            }
        }
        let cooled = self
            .since_down
            .is_none_or(|windows| windows >= self.cooldown());
        if self.calm >= CALM_WINDOWS && cooled {
            return Some(self.step_up());
        }
        None
    }

    /// Counts one more window, and forgets a bounce after a long time
    /// without a step down.
    fn pass_window(&mut self) {
        for count in [&mut self.since_down, &mut self.since_up]
            .into_iter()
            .flatten()
        {
            *count = count.saturating_add(1);
        }
        if self.bounces > 0 {
            self.quiet += 1;
            if self.quiet >= FORGET_WINDOWS {
                self.quiet = 0;
                self.bounces -= 1;
            }
        }
    }

    /// How many windows must pass after a step down before a step up.
    fn cooldown(&self) -> u32 {
        COOLDOWN_WINDOWS << self.bounces
    }

    /// Whether the next stop up is expected to leave enough room. There is
    /// no stop above the full size. A stop that bounced needs more room, and
    /// so do the larger ones behind it.
    fn fits_above(&self, gpu_ms: f32, budget_ms: f32) -> bool {
        let Some(next) = self.stop.checked_sub(1) else {
            return false;
        };
        let mut room = ROOM_AFTER_STEP_UP;
        if next <= self.bounced_stop {
            room -= ROOM_PER_BOUNCE * self.bounces as f32;
        }
        projected_ms(gpu_ms, self.stop, next) < room * budget_ms
    }

    fn step_down(&mut self, to: usize) -> Step {
        let from = self.stop;
        if self
            .since_up
            .is_some_and(|windows| windows <= BOUNCE_WINDOWS)
        {
            self.bounces = (self.bounces + 1).min(MAX_BOUNCES);
            self.bounced_stop = from;
        }
        self.stop = to;
        self.since_down = Some(0);
        self.since_up = None;
        self.quiet = 0;
        self.break_streaks();
        Step { from, to }
    }

    fn step_up(&mut self) -> Step {
        let from = self.stop;
        self.stop = from - 1;
        self.since_up = Some(0);
        self.break_streaks();
        Step {
            from,
            to: self.stop,
        }
    }

    /// Forgets the windows in a row, so that windows from before a pause or
    /// a loading screen do not add up with the ones after it.
    fn break_streaks(&mut self) {
        self.overloaded = 0;
        self.severe = 0;
        self.calm = 0;
    }

    /// Forgets everything except the stop. The old windows say nothing about
    /// a new target or a new window size.
    fn forget_history(&mut self) {
        *self = Controller {
            stop: self.stop,
            ..Controller::default()
        };
    }
}

/// How long one window of play is, in seconds.
const WINDOW_SECS: f32 = 1.0;
/// How long to wait after a step, in seconds. The frames already on their
/// way to the GPU still have the old size.
const SETTLE_AFTER_STEP: f32 = 0.5;
/// How long to wait after a pause, after the window was away or changed its
/// size, and after dynamic resolution is turned on, in seconds.
const SETTLE_AFTER_INTERRUPTION: f32 = 1.0;
/// How long to wait after a loading screen, in seconds. The new area still
/// streams in people and compiles shaders.
const SETTLE_AFTER_LOADING: f32 = 3.0;
/// After this many windows in a row without a single GPU time, the GPU time
/// counts as unavailable.
const BLIND_WINDOWS: u32 = 3;
/// At most this many windows in a row are left out because shaders were
/// still compiling. A shader that never becomes ready must not hold the
/// scale for good.
const COMPILING_WINDOWS: u32 = 10;

/// Why a frame says nothing about how fast the game plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// The loading screen or the area picker is up.
    Loading,
    /// The game is paused, or the window is not in front of the player.
    Interrupted,
}

/// What [`Driver`] sees of one frame.
#[derive(Clone, Copy)]
struct FrameInput {
    /// How long the frame took, in real seconds.
    seconds: f32,
    gpu: GpuFrameTime,
    /// The renderer's count of frames drawn with every shader ready.
    drawn: Option<u32>,
    hold: Option<Hold>,
    target_fps: f32,
    window_size: UVec2,
}

/// What a frame led to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Stepped { step: Step, window: WindowSummary },
    NoGpuTime,
}

/// The frames of the current window so far.
#[derive(Clone, Copy, Default)]
struct Partial {
    seconds: f32,
    frames: u32,
    gpu_ms: f32,
    gpu_samples: u32,
    /// The renderer's count of complete frames when the window started.
    drawn: Option<u32>,
}

/// Groups frames into windows for the [`Controller`].
struct Driver {
    controller: Controller,
    partial: Partial,
    /// How many seconds of play are still left out.
    settle: f32,
    target_fps: f32,
    window_size: UVec2,
    last_serial: u64,
    blind_windows: u32,
    blind_reported: bool,
    compiling_windows: u32,
}

impl Driver {
    fn new(target_fps: f32, window_size: UVec2, gpu_serial: u64) -> Driver {
        Driver {
            controller: Controller::default(),
            partial: Partial::default(),
            settle: SETTLE_AFTER_INTERRUPTION,
            target_fps,
            window_size,
            last_serial: gpu_serial,
            blind_windows: 0,
            blind_reported: false,
            compiling_windows: 0,
        }
    }

    fn scale(&self) -> f32 {
        stop_scale(self.controller.stop)
    }

    /// Drops the current window and leaves out the next `seconds` of play.
    fn settle_for(&mut self, seconds: f32) {
        self.partial = Partial::default();
        self.settle = self.settle.max(seconds);
    }

    /// Takes in one frame.
    fn frame(&mut self, input: FrameInput) -> Option<Outcome> {
        // A GPU time measured while nothing is judged is used up as well.
        let new_sample = input.gpu.serial != self.last_serial;
        self.last_serial = input.gpu.serial;

        if input.target_fps != self.target_fps || input.window_size != self.window_size {
            self.target_fps = input.target_fps;
            self.window_size = input.window_size;
            self.controller.forget_history();
            self.settle_for(SETTLE_AFTER_INTERRUPTION);
        }
        if let Some(hold) = input.hold {
            self.controller.break_streaks();
            self.settle_for(match hold {
                Hold::Loading => SETTLE_AFTER_LOADING,
                Hold::Interrupted => SETTLE_AFTER_INTERRUPTION,
            });
            return None;
        }
        if self.settle > 0.0 {
            self.settle -= input.seconds;
            return None;
        }

        if self.partial.frames == 0 {
            self.partial.drawn = input.drawn;
        }
        self.partial.seconds += input.seconds;
        self.partial.frames += 1;
        if new_sample && let Some(ms) = input.gpu.ms.filter(|ms| ms.is_finite() && *ms > 0.0) {
            self.partial.gpu_ms += ms;
            self.partial.gpu_samples += 1;
        }
        if self.partial.seconds < WINDOW_SECS {
            return None;
        }
        let window = std::mem::take(&mut self.partial);
        self.close(window, input.drawn)
    }

    /// Judges a full window, unless it has no GPU time or was drawn while
    /// shaders were compiling.
    fn close(&mut self, window: Partial, drawn: Option<u32>) -> Option<Outcome> {
        if window.gpu_samples == 0 {
            return self.blind_window();
        }
        self.blind_windows = 0;
        if compiling(window, drawn) && self.compiling_windows < COMPILING_WINDOWS {
            self.compiling_windows += 1;
            return None;
        }
        self.compiling_windows = 0;

        let summary = WindowSummary {
            gpu_ms: window.gpu_ms / window.gpu_samples as f32,
            fps: window.frames as f32 / window.seconds,
            budget_ms: 1000.0 / self.target_fps,
        };
        let step = self.controller.judge(summary)?;
        self.settle_for(SETTLE_AFTER_STEP);
        Some(Outcome::Stepped {
            step,
            window: summary,
        })
    }

    /// Counts a window without any GPU time. After a few in a row the scale
    /// goes back to the full size, because nothing can be judged.
    fn blind_window(&mut self) -> Option<Outcome> {
        self.blind_windows = self.blind_windows.saturating_add(1);
        if self.blind_windows < BLIND_WINDOWS {
            return None;
        }
        self.controller = Controller::default();
        if self.blind_reported {
            return None;
        }
        self.blind_reported = true;
        Some(Outcome::NoGpuTime)
    }
}

/// True when shaders were still compiling in more than half of the window's
/// frames. Those frames leave out whatever waits for its shader, so their
/// GPU time is too short.
fn compiling(window: Partial, drawn: Option<u32>) -> bool {
    let (Some(start), Some(end)) = (window.drawn, drawn) else {
        return false;
    };
    end.wrapping_sub(start).saturating_mul(2) < window.frames.saturating_sub(1)
}

/// The refresh rate assumed when the monitor does not report one, in hertz.
const UNKNOWN_REFRESH: f32 = 60.0;

/// The frame rate to hold. `setting` is the player's choice, and `None` is
/// Auto.
///
/// Auto takes the frame limit, but no more than the monitor's refresh rate.
/// Without a frame limit it takes the refresh rate. A chosen rate is lowered
/// to the frame limit, and to the refresh rate while vsync is on. The game
/// could never reach a higher target, and the scale would sink for nothing.
fn target_fps(
    setting: Option<u32>,
    frame_limit: Option<u32>,
    refresh_hz: Option<f32>,
    vsync: bool,
) -> f32 {
    let refresh = refresh_hz.filter(|hz| hz.is_finite() && *hz >= 1.0);
    let limit = frame_limit.filter(|&fps| fps > 0).map(|fps| fps as f32);
    let (wanted, refresh_cap) = match setting {
        Some(fps) => (fps as f32, refresh.filter(|_| vsync)),
        None => (limit.or(refresh).unwrap_or(UNKNOWN_REFRESH), refresh),
    };
    [limit, refresh_cap]
        .into_iter()
        .flatten()
        .fold(wanted, f32::min)
        .max(1.0)
}

/// The state that tells play apart from loading and pauses.
#[derive(SystemParam)]
struct PlaySignals<'w, 's> {
    loading_screens: Query<'w, 's, (), With<crate::LoadingScreen>>,
    area_load: Option<Res<'w, crate::AreaLoad>>,
    area_build: Option<Res<'w, crate::PendingAreaBuild>>,
    picking: Option<Res<'w, crate::Picking>>,
    /// `viewer_combat::tactical::run_clock` stops this clock while the
    /// player has the game paused.
    clock: Res<'w, Time<Virtual>>,
}

impl PlaySignals<'_, '_> {
    fn hold(&self, window: &Window, occluded: bool) -> Option<Hold> {
        if !self.loading_screens.is_empty()
            || self.area_load.is_some()
            || self.area_build.is_some()
            || self.picking.is_some()
        {
            return Some(Hold::Loading);
        }
        // Windows gives a minimised window a size of zero.
        let size = window.physical_size();
        let away = !window.focused || occluded || size.x == 0 || size.y == 0;
        (away || self.clock.is_paused()).then_some(Hold::Interrupted)
    }
}

/// Watches the frame rate and the GPU time, and writes the scale to
/// [`DynamicScale`]. It turns the GPU measurement on only while dynamic
/// resolution is in use.
fn choose_scale(
    time: Res<Time<Real>>,
    game: Res<Game>,
    display: Res<Display>,
    gpu: Res<GpuFrameTime>,
    drawn: Option<Res<DrawnFrames>>,
    signals: PlaySignals,
    windows: Query<(Entity, &Window, Option<&OnMonitor>), With<PrimaryWindow>>,
    monitors: Query<&Monitor>,
    mut occlusion: MessageReader<WindowOccluded>,
    mut measure: ResMut<MeasureGpuTime>,
    mut scale: ResMut<DynamicScale>,
    mut driver: Local<Option<Driver>>,
    mut occluded: Local<bool>,
) {
    let window = windows.single().ok();
    // The messages are read even while dynamic resolution is off, because
    // each one is sent only once.
    for message in occlusion.read() {
        if window.is_some_and(|(entity, ..)| entity == message.window) {
            *occluded = message.occluded;
        }
    }

    let graphics = game.menu.gameplay.graphics;
    let active = graphics.dynamic_resolution_active();
    if measure.0 != active {
        measure.0 = active;
    }
    if !active {
        *driver = None;
        scale.set_if_neq(DynamicScale(None));
        return;
    }
    let Some((_, window, on_monitor)) = window else {
        return;
    };

    // The window has no `OnMonitor` until Bevy has found its monitor. A
    // computer with a single monitor leaves no doubt.
    let monitor = on_monitor
        .and_then(|on| monitors.get(on.0).ok())
        .or_else(|| monitors.single().ok());
    let target_fps = target_fps(
        graphics.dynamic_resolution_fps(),
        display.frame_limit,
        monitor
            .and_then(|monitor| monitor.refresh_rate_millihertz)
            .map(|millihertz| millihertz as f32 / 1000.0),
        display.vsync,
    );
    let window_size = window.physical_size();
    let driver = driver.get_or_insert_with(|| Driver::new(target_fps, window_size, gpu.serial));
    let outcome = driver.frame(FrameInput {
        seconds: time.delta_secs(),
        gpu: *gpu,
        drawn: drawn.as_deref().map(DrawnFrames::count),
        hold: signals.hold(window, *occluded),
        target_fps,
        window_size,
    });
    match outcome {
        Some(Outcome::Stepped { step, window }) => info!(
            "dynamic resolution: the 3D world goes from {}% to {}% of each side (GPU time {:.1} ms, budget {:.1} ms)",
            stop_percent(step.from),
            stop_percent(step.to),
            window.gpu_ms,
            window.budget_ms
        ),
        Some(Outcome::NoGpuTime) => info!(
            "dynamic resolution: the GPU time is not available, so the 3D world stays at 100% of each side"
        ),
        None => {}
    }
    scale.set_if_neq(DynamicScale(Some(driver.scale())));
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: f32 = 1000.0 / 60.0;
    const SIZE: UVec2 = UVec2::new(1920, 1080);

    /// A window with the GPU time as a share of a 60 fps budget, and the
    /// frame rate as a share of 60 fps.
    fn window(gpu: f32, fps: f32) -> WindowSummary {
        WindowSummary {
            gpu_ms: gpu * BUDGET,
            fps: fps * 60.0,
            budget_ms: BUDGET,
        }
    }

    fn at(stop: usize) -> Controller {
        Controller {
            stop,
            ..Controller::default()
        }
    }

    /// Judges the same window `count` times. Returns each step with the
    /// number of the window that caused it, counted from 1.
    fn repeat(c: &mut Controller, w: WindowSummary, count: u32) -> Vec<(u32, Step)> {
        (1..=count)
            .filter_map(|n| c.judge(w).map(|step| (n, step)))
            .collect()
    }

    fn step(from: usize, to: usize) -> Step {
        Step { from, to }
    }

    #[test]
    fn the_stops_go_from_full_size_to_half() {
        assert_eq!(stop_scale(0), 1.0);
        assert_eq!(stop_scale(1), 11.0 / 12.0);
        assert_eq!(stop_scale(LOWEST_STOP), 0.5);
        assert_eq!(Controller::default().stop, 0);
        let percents: Vec<u32> = (0..STOPS).map(stop_percent).collect();
        assert_eq!(percents, [100, 92, 83, 75, 67, 58, 50]);
    }

    #[test]
    fn a_smaller_picture_is_projected_to_cost_less() {
        assert!((projected_ms(10.0, 2, 2) - 10.0).abs() < 1e-4);
        assert!((projected_ms(10.0, 0, LOWEST_STOP) - 5.125).abs() < 1e-4);
        let there = projected_ms(10.0, 1, 4);
        assert!((projected_ms(there, 4, 1) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn three_overloaded_windows_lower_the_scale_by_one_stop() {
        let mut c = Controller::default();
        assert_eq!(repeat(&mut c, window(1.05, 0.95), 3), [(3, step(0, 1))]);
    }

    #[test]
    fn overloaded_windows_must_come_in_a_row() {
        let mut c = Controller::default();
        for _ in 0..20 {
            assert_eq!(c.judge(window(1.05, 0.95)), None);
            assert_eq!(c.judge(window(1.05, 0.95)), None);
            assert_eq!(c.judge(window(0.90, 0.95)), None);
        }
        assert_eq!(c.stop, 0);
    }

    #[test]
    fn a_rate_at_the_frame_limit_does_not_lower_the_scale() {
        let mut c = Controller::default();
        // The limiter holds the rate a hair below the limit.
        assert!(repeat(&mut c, window(0.97, 0.99), 100).is_empty());
    }

    #[test]
    fn a_lowered_gpu_clock_does_not_lower_the_scale() {
        // The GPU takes long because it saves power, and the frame rate is
        // still on target.
        for gpu in [0.93, 1.10, 1.40] {
            let mut c = Controller::default();
            assert!(repeat(&mut c, window(gpu, 1.0), 100).is_empty());
        }
    }

    #[test]
    fn a_slow_processor_does_not_lower_the_scale() {
        for gpu in [0.10, 0.50, 0.74, 0.90] {
            let mut c = Controller::default();
            assert!(repeat(&mut c, window(gpu, 0.5), 100).is_empty());
        }
    }

    #[test]
    fn severe_overload_goes_straight_to_a_stop_that_fits() {
        let mut c = Controller::default();
        // 1.4 times the budget needs a cost of 0.714 or less. Stop 3 costs
        // 0.716 and stop 4 costs 0.639.
        assert_eq!(repeat(&mut c, window(1.4, 0.7), 2), [(2, step(0, 4))]);
        let mut c = Controller::default();
        assert_eq!(repeat(&mut c, window(1.3, 0.75), 2), [(2, step(0, 3))]);
    }

    #[test]
    fn severe_overload_that_nothing_fits_goes_to_the_lowest_stop() {
        let mut c = Controller::default();
        assert_eq!(
            repeat(&mut c, window(4.0, 0.25), 50),
            [(2, step(0, LOWEST_STOP))]
        );
    }

    #[test]
    fn severe_overload_is_judged_by_the_lowest_time() {
        for (first, second) in [(3.0, 1.3), (1.3, 3.0)] {
            let mut c = Controller::default();
            assert_eq!(c.judge(window(first, 0.4)), None);
            assert_eq!(c.judge(window(second, 0.4)), Some(step(0, 3)));
        }
    }

    #[test]
    fn an_old_severe_window_does_not_count_for_a_new_streak() {
        let mut c = Controller::default();
        assert_eq!(c.judge(window(1.26, 0.7)), None);
        assert_eq!(c.judge(window(0.80, 1.0)), None);
        assert_eq!(c.judge(window(2.5, 0.4)), None);
        assert_eq!(c.judge(window(2.5, 0.4)), Some(step(0, LOWEST_STOP)));
    }

    #[test]
    fn one_bad_window_does_nothing() {
        let mut c = Controller::default();
        for _ in 0..20 {
            assert_eq!(c.judge(window(8.0, 0.1)), None);
            assert!(repeat(&mut c, window(0.8, 1.0), 4).is_empty());
        }
    }

    #[test]
    fn ten_windows_with_room_raise_the_scale_by_one_stop() {
        let mut c = at(3);
        assert_eq!(
            repeat(&mut c, window(0.5, 1.0), 35),
            [(10, step(3, 2)), (20, step(2, 1)), (30, step(1, 0))]
        );
    }

    #[test]
    fn windows_with_room_must_come_in_a_row() {
        let mut c = at(3);
        for _ in 0..10 {
            assert!(repeat(&mut c, window(0.5, 1.0), 9).is_empty());
            assert_eq!(c.judge(window(0.7, 1.0)), None);
        }
    }

    #[test]
    fn a_step_up_does_not_need_the_target_rate() {
        let mut c = at(3);
        assert_eq!(repeat(&mut c, window(0.5, 0.5), 10), [(10, step(3, 2))]);
    }

    #[test]
    fn the_full_size_is_the_highest_stop() {
        let mut c = Controller::default();
        assert!(repeat(&mut c, window(0.1, 1.0), 100).is_empty());
    }

    #[test]
    fn a_step_up_waits_for_the_cooldown() {
        let mut c = at(3);
        c.bounces = 1;
        c.bounced_stop = 0;
        // The step down happens in the third window.
        assert_eq!(repeat(&mut c, window(1.1, 0.9), 3), [(3, step(3, 4))]);
        assert_eq!(repeat(&mut c, window(0.4, 1.0), 20), [(20, step(4, 3))]);
    }

    #[test]
    fn a_bounce_doubles_the_cooldown_up_to_forty_windows() {
        let mut c = at(3);
        for (cooldown, bounces) in [(10, 0), (20, 1), (40, 2), (40, 2)] {
            assert_eq!(c.cooldown(), cooldown);
            assert_eq!(c.bounces, bounces);
            assert_eq!(
                repeat(&mut c, window(0.3, 1.0), cooldown),
                [(cooldown, step(3, 2))]
            );
            assert_eq!(repeat(&mut c, window(1.1, 0.9), 3), [(3, step(2, 3))]);
            assert_eq!(c.bounced_stop, 2);
        }
    }

    #[test]
    fn a_late_step_down_is_not_a_bounce() {
        let mut c = at(3);
        assert_eq!(repeat(&mut c, window(0.5, 1.0), 10), [(10, step(3, 2))]);
        assert!(repeat(&mut c, window(0.8, 1.0), BOUNCE_WINDOWS).is_empty());
        assert_eq!(repeat(&mut c, window(1.1, 0.9), 3), [(3, step(2, 3))]);
        assert_eq!(c.bounces, 0);
    }

    #[test]
    fn a_stop_that_bounced_needs_more_room() {
        let mut c = at(4);
        c.bounces = 1;
        c.bounced_stop = 2;
        let w = window(0.66, 1.0);
        // Stop 3 did not bounce, so the usual room is enough for it.
        assert_eq!(repeat(&mut c, w, 10), [(10, step(4, 3))]);
        assert!(repeat(&mut c, w, 30).is_empty());
        assert_eq!(repeat(&mut c, window(0.55, 1.0), 10), [(10, step(3, 2))]);
    }

    #[test]
    fn a_long_calm_period_forgets_the_bounces() {
        let mut c = at(3);
        c.bounces = 2;
        c.bounced_stop = 2;
        c.since_down = Some(0);
        let steps = repeat(&mut c, window(0.66, 1.0), 2 * FORGET_WINDOWS + 10);
        assert_eq!(c.bounces, 0);
        assert_eq!(c.cooldown(), COOLDOWN_WINDOWS);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].1, step(3, 2));
        assert!(steps[0].0 >= 2 * FORGET_WINDOWS);
    }

    /// Plays `windows` seconds on a simulated GPU. `cost` gives the GPU time
    /// at a scale, and `cpu_fps` is the most the processor can do.
    fn simulate(
        c: &mut Controller,
        windows: u32,
        cpu_fps: f32,
        mut cost: impl FnMut(u32, f32) -> f32,
    ) -> Vec<(u32, Step)> {
        (0..windows)
            .filter_map(|n| {
                let gpu_ms = cost(n, stop_scale(c.stop));
                let fps = (1000.0 / gpu_ms).min(cpu_fps).min(60.0 * 0.999);
                c.judge(WindowSummary {
                    gpu_ms,
                    fps,
                    budget_ms: BUDGET,
                })
                .map(|step| (n, step))
            })
            .collect()
    }

    #[test]
    fn a_steady_load_settles_on_every_kind_of_gpu() {
        for fixed in [0.0, 0.2, 0.35, 0.6, 0.9] {
            for load in 4..=60 {
                let load = load as f32;
                for start in 0..STOPS {
                    let mut c = at(start);
                    let cost = |_, scale: f32| load * (fixed + (1.0 - fixed) * scale * scale);
                    let steps = simulate(&mut c, 400, 1000.0, cost);
                    // A direct drop can go too far when the GPU has less fixed
                    // work than expected. The scale may then climb back, but
                    // it must not drop a second time.
                    let turns = steps
                        .windows(2)
                        .filter(|pair| {
                            (pair[0].1.to > pair[0].1.from) != (pair[1].1.to > pair[1].1.from)
                        })
                        .count();
                    assert!(
                        turns <= 1,
                        "fixed {fixed}, load {load}, start {start}: {steps:?}"
                    );
                    assert!(steps.iter().all(|(n, _)| *n < 100));
                    // The rate is on target, or nothing smaller is left.
                    let gpu_ms = cost(0, stop_scale(c.stop));
                    assert!(gpu_ms <= BUDGET / FPS_MET + 1e-3 || c.stop == LOWEST_STOP);
                }
            }
        }
    }

    #[test]
    fn a_noisy_load_settles() {
        let mut noise = 12345u32;
        for load in 10..=40 {
            let mut c = Controller::default();
            let steps = simulate(&mut c, 600, 1000.0, |_, scale| {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let wobble = 0.95 + 0.10 * ((noise >> 16) & 0x7fff) as f32 / 32767.0;
                load as f32 * wobble * (0.3 + 0.7 * scale * scale)
            });
            assert!(steps.len() <= LOWEST_STOP, "load {load}: {steps:?}");
            assert!(steps.iter().all(|(_, s)| s.to > s.from), "load {load}");
        }
    }

    #[test]
    fn the_scale_comes_back_after_a_heavy_scene() {
        let mut c = Controller::default();
        let steps = simulate(&mut c, 300, 1000.0, |n, scale| {
            let load = if n < 60 { 30.0 } else { 8.0 };
            load * (0.35 + 0.65 * scale * scale)
        });
        assert!(steps[0].1.to > 1 && steps[0].0 == 1);
        assert_eq!(c.stop, 0);
    }

    #[test]
    fn a_slow_processor_keeps_the_full_size_in_the_simulation() {
        let mut c = Controller::default();
        let steps = simulate(&mut c, 300, 35.0, |_, scale| 12.0 * scale * scale);
        assert!(steps.is_empty());
    }

    #[test]
    fn a_stop_that_never_holds_is_tried_less_and_less() {
        // Stop 2 and the larger ones cost far more than the projection
        // expects, as when they no longer fit in the GPU's memory.
        let mut c = at(3);
        let windows = 1200;
        let steps = simulate(&mut c, windows, 1000.0, |_, scale| {
            BUDGET * if scale > 0.8 { 1.1 } else { 0.6 }
        });
        let ups = steps.iter().filter(|(_, s)| s.to < s.from).count() as u32;
        assert!(ups >= 1);
        // Without the bounce rule there would be a try every 13 windows.
        assert!(ups <= windows / 60, "{ups} tries");
    }

    /// Plays frames at a steady rate through a [`Driver`].
    struct Play {
        driver: Driver,
        input: FrameInput,
    }

    impl Play {
        fn new() -> Play {
            Play {
                driver: Driver::new(60.0, SIZE, 0),
                input: FrameInput {
                    seconds: 1.0 / 60.0,
                    gpu: GpuFrameTime {
                        ms: Some(10.0),
                        serial: 0,
                    },
                    drawn: Some(0),
                    hold: None,
                    target_fps: 60.0,
                    window_size: SIZE,
                },
            }
        }

        fn one(&mut self, fps: f32, gpu_ms: f32) -> Option<Outcome> {
            self.input.seconds = 1.0 / fps;
            self.input.gpu.ms = Some(gpu_ms);
            self.input.gpu.serial += 1;
            self.input.drawn = self.input.drawn.map(|n| n + 1);
            self.driver.frame(self.input)
        }

        fn seconds(&mut self, seconds: f32, fps: f32, gpu_ms: f32) -> Vec<Outcome> {
            let frames = (seconds * fps).round() as u32;
            (0..frames).filter_map(|_| self.one(fps, gpu_ms)).collect()
        }
    }

    #[test]
    fn a_steady_overload_steps_down_after_about_three_seconds() {
        let mut play = Play::new();
        assert!(play.seconds(3.5, 55.0, 18.0).is_empty());
        let outcomes = play.seconds(1.0, 55.0, 18.0);
        let [Outcome::Stepped { step: s, window }] = outcomes[..] else {
            panic!("{outcomes:?}");
        };
        assert_eq!(s, step(0, 1));
        assert!((window.gpu_ms - 18.0).abs() < 0.01);
        assert!((window.fps - 55.0).abs() < 0.1);
        assert!((window.budget_ms - BUDGET).abs() < 0.001);
        assert_eq!(play.driver.scale(), 11.0 / 12.0);
    }

    #[test]
    fn a_single_hitch_does_not_step() {
        for hitch_ms in [100.0, 500.0, 3000.0] {
            let mut play = Play::new();
            // The GPU is close to its limit but holds the rate.
            assert!(play.seconds(10.4, 60.0, 15.8).is_empty());
            assert!(play.one(1000.0 / hitch_ms, hitch_ms).is_none());
            assert!(play.seconds(10.0, 60.0, 15.8).is_empty());
        }
    }

    #[test]
    fn holding_keeps_the_scale_and_breaks_the_streak() {
        for (hold, settle) in [
            (Hold::Loading, SETTLE_AFTER_LOADING),
            (Hold::Interrupted, SETTLE_AFTER_INTERRUPTION),
        ] {
            let mut play = Play::new();
            play.driver.settle = 0.0;
            play.driver.controller.stop = 2;
            for _ in 0..5 {
                // Two overloaded windows come before each hold.
                assert!(play.seconds(2.4, 55.0, 18.0).is_empty());
                play.input.hold = Some(hold);
                assert!(play.seconds(5.0, 20.0, 40.0).is_empty());
                play.input.hold = None;
                assert!(play.seconds(settle, 20.0, 40.0).is_empty());
            }
            assert_eq!(play.driver.scale(), 10.0 / 12.0);
        }
    }

    #[test]
    fn the_first_seconds_after_loading_are_left_out() {
        let mut play = Play::new();
        play.input.hold = Some(Hold::Loading);
        play.one(60.0, 10.0);
        play.input.hold = None;
        assert!(play.seconds(2.9, 20.0, 50.0).is_empty());
        assert_eq!(play.driver.partial.frames, 0);
        assert!(play.seconds(20.0, 60.0, 14.0).is_empty());
    }

    #[test]
    fn frames_drawn_while_shaders_compile_are_left_out() {
        let mut play = Play::new();
        play.driver.controller.stop = 3;
        let frozen = play.input.drawn;
        for _ in 0..(8 * 60) {
            assert_eq!(play.one(60.0, 2.0), None);
            play.input.drawn = frozen;
        }
        assert_eq!(play.driver.controller.calm, 0);
        // A shader that never gets ready does not hold the scale for good.
        let mut stepped = false;
        for _ in 0..(150 * 60) {
            stepped |= play.one(60.0, 2.0).is_some();
            play.input.drawn = frozen;
        }
        assert!(stepped);
    }

    #[test]
    fn a_new_target_or_window_size_forgets_the_history() {
        let mut play = Play::new();
        play.driver.controller = Controller {
            stop: 3,
            overloaded: 2,
            severe: 1,
            calm: 5,
            since_down: Some(3),
            since_up: Some(4),
            bounces: 2,
            bounced_stop: 2,
            quiet: 7,
            severe_low_ms: 30.0,
        };
        let before = play.driver.controller.clone();
        for change in 0..2 {
            play.driver.controller = before.clone();
            if change == 0 {
                play.input.target_fps = 120.0;
            } else {
                play.input.window_size = UVec2::new(3840, 2160);
            }
            play.one(60.0, 10.0);
            let c = &play.driver.controller;
            assert_eq!(c.stop, 3);
            assert_eq!((c.overloaded, c.severe, c.calm, c.bounces), (0, 0, 0, 0));
            assert_eq!((c.since_down, c.since_up), (None, None));
            assert!(play.driver.settle > 0.0);
        }
    }

    #[test]
    fn a_missing_gpu_time_keeps_the_full_size_and_is_reported_once() {
        let mut play = Play::new();
        play.driver.controller.stop = 2;
        play.input.gpu.ms = None;
        let mut outcomes = vec![];
        for _ in 0..(30 * 20) {
            outcomes.extend(play.driver.frame(FrameInput {
                seconds: 1.0 / 20.0,
                ..play.input
            }));
        }
        assert_eq!(outcomes, [Outcome::NoGpuTime]);
        assert_eq!(play.driver.scale(), 1.0);
    }

    #[test]
    fn an_old_gpu_time_is_not_counted_again() {
        let mut play = Play::new();
        play.one(60.0, 30.0);
        play.driver.settle = 0.0;
        play.one(60.0, 30.0);
        for _ in 0..10 {
            play.driver.frame(play.input);
        }
        assert_eq!(play.driver.partial.frames, 11);
        assert_eq!(play.driver.partial.gpu_samples, 1);
    }

    #[test]
    fn auto_follows_the_frame_limit_and_the_monitor() {
        let auto = |limit, refresh| target_fps(None, limit, refresh, false);
        assert_eq!(auto(Some(60), Some(144.0)), 60.0);
        assert_eq!(auto(Some(240), Some(144.0)), 144.0);
        assert_eq!(auto(None, Some(144.0)), 144.0);
        assert_eq!(auto(Some(0), Some(144.0)), 144.0);
        assert_eq!(auto(None, None), 60.0);
        assert_eq!(auto(None, Some(0.0)), 60.0);
        assert_eq!(auto(Some(90), None), 90.0);
    }

    #[test]
    fn a_chosen_target_is_capped_to_what_can_be_reached() {
        let chosen = |limit, refresh, vsync| target_fps(Some(120), limit, refresh, vsync);
        assert_eq!(chosen(None, Some(60.0), false), 120.0);
        assert_eq!(chosen(None, Some(60.0), true), 60.0);
        assert_eq!(chosen(None, Some(144.0), true), 120.0);
        assert_eq!(chosen(None, None, true), 120.0);
        assert_eq!(chosen(Some(90), Some(60.0), false), 90.0);
        assert_eq!(chosen(Some(90), Some(60.0), true), 60.0);
        assert_eq!(chosen(Some(0), None, false), 120.0);
    }

    #[test]
    fn the_system_follows_the_setting() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<WindowOccluded>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(Display::default())
            .init_resource::<GpuFrameTime>()
            .init_resource::<MeasureGpuTime>()
            .init_resource::<DynamicScale>()
            .add_systems(Update, choose_scale);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let mut set = |on: bool, upscaler: usize| {
            let world = app.world_mut();
            let mut game = world.resource_mut::<Game>();
            game.menu.gameplay.graphics.dynamic_resolution = on;
            game.menu.gameplay.graphics.upscaler = upscaler;
            app.update();
            (
                app.world().resource::<DynamicScale>().0,
                app.world().resource::<MeasureGpuTime>().0,
            )
        };
        use input::options::{UPSCALER_DLSS, UPSCALER_FSR};
        assert_eq!(set(false, UPSCALER_FSR), (None, false));
        assert_eq!(set(true, UPSCALER_FSR), (Some(1.0), true));
        assert_eq!(set(true, UPSCALER_DLSS), (None, false));
        assert_eq!(set(true, 0), (None, false));
    }
}
