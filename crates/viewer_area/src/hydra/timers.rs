//! Per-actor Hydra callback timers, phase timed runs, and trigger cooldowns.
//!
//! - `Set Callback Timer <sec>` schedules an `On Timer Callback` event for an
//!   actor at `now + delay_s`, ordered by deadline.
//! - `Clear All Callback Timers` cancels only pending callback timers for that
//!   actor (leaving `Wait`-delayed thread actions intact).
//! - `Start Phase Timed Run` ticks `On Timed Run Timer Tick` periodically and
//!   fires `On Failure` when the timer expires.
//! - Trigger cooldowns implement `hydTriggerBlock` reactivation timers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::queues::ActorContext;

/// A scheduled `Set Callback Timer` waiting to fire `On Timer Callback`.
#[derive(Debug, Clone)]
pub struct CallbackTimer {
    pub actor: String,
    pub script: String,
    pub area: String,
    pub fire_at: f32,
    pub ctx: ActorContext,
    /// What asked for it ([`viewer::cause`]).
    pub cause: u64,
}

/// An active `Start Phase Timed Run` countdown.
#[derive(Debug, Clone)]
pub struct PhaseTimedRun {
    pub script: String,
    pub area: String,
    pub duration_s: f32,
    pub elapsed_s: f32,
    pub tick_interval_s: f32,
    pub next_tick_s: f32,
    pub ctx: ActorContext,
    /// What asked for it ([`viewer::cause`]).
    pub cause: u64,
}

/// An event emitted when a timer or timed run reaches a deadline.
#[derive(Debug, Clone)]
pub struct TimerFire {
    pub script: String,
    pub event: String,
    pub area: String,
    pub ctx: ActorContext,
    /// What asked for the timer ([`viewer::cause`]).
    pub cause: u64,
}

#[derive(Default)]
struct TimerStore {
    clock: f32,
    callbacks: Vec<CallbackTimer>,
    timed_runs: Vec<PhaseTimedRun>,
    /// `(script_lower, scope_key_lower)` -> earliest next fire time (seconds).
    cooldowns: HashMap<(String, String), f32>,
}

static TIMERS: OnceLock<Mutex<TimerStore>> = OnceLock::new();

fn store() -> &'static Mutex<TimerStore> {
    TIMERS.get_or_init(|| Mutex::new(TimerStore::default()))
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

/// Current monotonic timer clock in seconds (reset on area clear).
#[allow(dead_code)]
pub fn timer_clock() -> f32 {
    store().lock().map(|s| s.clock).unwrap_or(0.0)
}

/// Schedules a callback timer for `actor` running `On Timer Callback` on `script`
/// after `delay_s` seconds from the current timer clock.
pub fn schedule_callback_timer(
    actor: &str,
    script: &str,
    area: &str,
    delay_s: f32,
    mut ctx: ActorContext,
) {
    let script = script.trim();
    if script.is_empty() {
        return;
    }
    let actor_key = norm(if actor.trim().is_empty() {
        super::actors::PLAYER_ACTOR
    } else {
        actor
    });
    // Per Hydra spec: callback fires with instigator = owner.self.
    ctx.instigator = ctx.self_actor.clone().or_else(|| Some(actor_key.clone()));
    ctx.current = None;
    if let Ok(mut s) = store().lock() {
        let fire_at = s.clock + delay_s.max(0.0);
        s.callbacks.push(CallbackTimer {
            actor: actor_key,
            script: script.to_string(),
            area: area.to_string(),
            fire_at,
            ctx,
            cause: viewer::cause(),
        });
        // Keep earliest deadlines first for deterministic firing order.
        s.callbacks.sort_by(|a, b| a.fire_at.total_cmp(&b.fire_at));
    }
}

/// Cancels all pending `Set Callback Timer` entries for `actor`.
pub fn clear_actor_callback_timers(actor: &str) {
    let actor_key = norm(if actor.trim().is_empty() {
        super::actors::PLAYER_ACTOR
    } else {
        actor
    });
    if let Ok(mut s) = store().lock() {
        s.callbacks.retain(|t| t.actor != actor_key);
    }
}

/// Starts a phase timed run on `script` for `duration_s` seconds, emitting
/// `On Timed Run Timer Tick` every `tick_interval_s` (default 1.0s) and
/// `On Failure` on expiry.
pub fn start_phase_timed_run(
    script: &str,
    area: &str,
    duration_s: f32,
    tick_interval_s: f32,
    ctx: ActorContext,
) {
    let script = script.trim();
    if script.is_empty() || duration_s <= 0.0 {
        return;
    }
    let interval = tick_interval_s.max(0.25);
    if let Ok(mut s) = store().lock() {
        // Replace any existing timed run for the same script in the same area.
        s.timed_runs
            .retain(|r| !(r.script.eq_ignore_ascii_case(script) && r.area == area));
        s.timed_runs.push(PhaseTimedRun {
            script: script.to_string(),
            area: area.to_string(),
            duration_s,
            elapsed_s: 0.0,
            tick_interval_s: interval,
            next_tick_s: interval,
            ctx,
            cause: viewer::cause(),
        });
    }
}

/// Stops any active phase timed runs for `script` (or all if `script` is empty).
#[allow(dead_code)]
pub fn stop_phase_timed_run(script: &str) {
    if let Ok(mut s) = store().lock() {
        if script.trim().is_empty() {
            s.timed_runs.clear();
        } else {
            s.timed_runs
                .retain(|r| !r.script.eq_ignore_ascii_case(script.trim()));
        }
    }
}

/// Advances all timers by `dt` seconds and returns every due callback and timed
/// run event for `area` in deadline order.
pub fn advance_timers(dt: f32, area: &str) -> Vec<TimerFire> {
    let mut fired = Vec::new();
    let Ok(mut s) = store().lock() else {
        return fired;
    };
    s.clock += dt.max(0.0);
    let now = s.clock;

    // 1. Drain due callback timers in deadline order.
    let mut remaining = Vec::with_capacity(s.callbacks.len());
    for cb in s.callbacks.drain(..) {
        if !cb.area.is_empty() && !area.is_empty() && cb.area != area {
            continue;
        }
        if now >= cb.fire_at {
            fired.push(TimerFire {
                script: cb.script,
                event: "On Timer Callback".to_string(),
                area: cb.area,
                ctx: cb.ctx,
                cause: cb.cause,
            });
        } else {
            remaining.push(cb);
        }
    }
    s.callbacks = remaining;

    // 2. Advance active phase timed runs.
    let mut remaining_runs = Vec::with_capacity(s.timed_runs.len());
    for mut run in s.timed_runs.drain(..) {
        if !run.area.is_empty() && !area.is_empty() && run.area != area {
            continue;
        }
        run.elapsed_s += dt.max(0.0);
        while run.elapsed_s >= run.next_tick_s && run.next_tick_s < run.duration_s {
            fired.push(TimerFire {
                script: run.script.clone(),
                event: "On Timed Run Timer Tick".to_string(),
                area: run.area.clone(),
                ctx: run.ctx.clone(),
                cause: run.cause,
            });
            run.next_tick_s += run.tick_interval_s;
        }
        if run.elapsed_s >= run.duration_s {
            fired.push(TimerFire {
                script: run.script,
                event: "On Failure".to_string(),
                area: run.area,
                ctx: run.ctx,
                cause: run.cause,
            });
        } else {
            remaining_runs.push(run);
        }
    }
    s.timed_runs = remaining_runs;

    fired
}

/// Checks if a trigger `(script, scope_key)` is currently on cooldown.
pub fn is_trigger_on_cooldown(script: &str, scope_key: &str) -> bool {
    let Ok(s) = store().lock() else {
        return false;
    };
    let key = (norm(script), norm(scope_key));
    s.cooldowns
        .get(&key)
        .is_some_and(|&ready_at| s.clock < ready_at)
}

/// Records a trigger cooldown for `(script, scope_key)` lasting `duration_s`.
pub fn set_trigger_cooldown(script: &str, scope_key: &str, duration_s: f32) {
    if duration_s <= 0.0 {
        return;
    }
    if let Ok(mut s) = store().lock() {
        let ready_at = s.clock + duration_s;
        s.cooldowns
            .insert((norm(script), norm(scope_key)), ready_at);
    }
}

/// Drops the timers and timed runs a scene started that the player has left.
/// Those from before the scene run on.
pub fn drop_scene_timers(scene: viewer::CancelledScene) {
    if let Ok(mut s) = store().lock() {
        s.callbacks.retain(|t| !scene.asked_for(t.cause));
        s.timed_runs.retain(|r| !scene.asked_for(r.cause));
    }
}

/// Clears all timers, timed runs, and cooldowns (on area switch).
pub fn clear_all_timers() {
    if let Ok(mut s) = store().lock() {
        s.clock = 0.0;
        s.callbacks.clear();
        s.timed_runs.clear();
        s.cooldowns.clear();
    }
}

/// Returns how many callback timers are currently pending (for diagnostics/tests).
#[cfg(test)]
pub fn pending_callback_count() -> usize {
    store().lock().map(|s| s.callbacks.len()).unwrap_or(0)
}
