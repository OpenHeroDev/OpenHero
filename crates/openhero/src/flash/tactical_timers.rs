//! Holds SWTOR's own timers still while the tactical style's pause lasts.
//!
//! The interface is told of a cooldown, a cast or a buff once, and then counts
//! it down by the real clock. The sim stands still in a pause, so what is left
//! of each timer is told again every [`EVERY`] and once more as the fight goes
//! on.

use std::time::{Duration, Instant};

use flash_hud::game::{Effect, Timer};
use flash_hud::{HudThread, Value};

use super::{
    Clock, Feed, PLAYER_ID, TARGET_BASE, TIMER_ABILITY_CHARGE_RECHARGE, TIMER_ABILITY_COOLDOWN,
    Unit,
};

/// How far a timer may run on before it is set back.
const EVERY: Duration = Duration::from_millis(100);

/// When the timers were last set back in this pause.
#[derive(Debug, Default)]
pub(super) struct Hold(Option<Instant>);

impl Hold {
    /// How far the timers have run on, whenever they are due to be set back.
    pub(super) fn tick(&mut self, paused: bool, now: Instant) -> Option<Duration> {
        let Some(last) = self.0 else {
            self.0 = paused.then_some(now);
            return None;
        };
        let ran = now.saturating_duration_since(last);
        if paused && ran < EVERY {
            return None;
        }
        self.0 = paused.then_some(now);
        Some(ran)
    }
}

/// One thing the interface is told.
#[derive(Debug, PartialEq)]
pub(super) enum Call {
    Ability(u32, Timer),
    Gcd(Timer),
    Cast(u32, Timer),
    Effect(u32, Effect),
    /// One of the movie's own functions.
    Function(&'static str, Vec<Value>),
    /// One of the movie's events.
    Event(&'static str, Vec<Value>),
}

impl Call {
    pub(super) fn send(self, to: &HudThread) {
        match self {
            Call::Ability(id, t) => to.set_timer(id, Some(t)),
            Call::Gcd(t) => to.set_gcd(Some(t)),
            Call::Cast(id, t) => to.set_cast_timer(id, Some(t)),
            Call::Effect(id, e) => to.set_effect(id, Some(e)),
            Call::Function(name, args) => to.invoke_function(name, args),
            Call::Event(name, args) => to.invoke(name, args),
        }
    }
}

/// Every running timer of `sent`, set back to what the sim's time leaves of
/// it. `ran` is how far the movie has counted on since they were last set.
pub(super) fn held_calls(sent: &Feed, clock: Clock, ran: Duration) -> Vec<Call> {
    let now = Instant::now();
    let timer = |ends: i64, length: i64| Timer {
        ends: now + Duration::from_millis((ends - clock.0).max(0) as u64),
        duration: length as f64 / 1000.0,
    };
    let left = |ends: i64| Value::Number((ends - clock.0).max(0) as f64 / 1000.0);
    let mut out = Vec::new();
    for (list, kind) in [
        (&sent.cooldowns, TIMER_ABILITY_COOLDOWN),
        (&sent.charge_timers, TIMER_ABILITY_CHARGE_RECHARGE),
    ] {
        for &(id, ends, length) in list {
            if kind == TIMER_ABILITY_COOLDOWN {
                out.push(Call::Ability(id, timer(ends, length)));
            }
            out.push(Call::Function(
                "updatePlayerAbilityTimers",
                vec![
                    Value::Number(f64::from(id)),
                    Value::Number(kind),
                    left(ends),
                    Value::Number(length as f64 / 1000.0),
                ],
            ));
        }
    }
    if let Some((ends, length)) = sent.gcd {
        out.push(Call::Gcd(timer(ends, length)));
        // The event starts a sweep of the time it is given.
        out.push(Call::Event("setGlobalCooldownTime", vec![left(ends)]));
    }

    let player = sent.player.iter().map(|u| (PLAYER_ID, u));
    let others = [&sent.target, &sent.target_of_target, &sent.focus_target];
    let others = others.into_iter().flatten().chain(&sent.party_members);
    let others = others
        .filter(|u| u.sim_id != viewer::PLAYER.0 as u64)
        .map(|u| (TARGET_BASE + u.sim_id as f64, u));
    // One character may stand in several frames; each is told once.
    let mut told: Vec<u64> = Vec::new();
    for (id, u) in player.chain(others) {
        if !told.contains(&u.sim_id) {
            told.push(u.sim_id);
            unit_calls(&mut out, id, u, &timer, ran);
        }
    }
    out
}

fn unit_calls(
    out: &mut Vec<Call>,
    id: f64,
    u: &Unit,
    timer: &impl Fn(i64, i64) -> Timer,
    ran: Duration,
) {
    if let Some(c) = &u.cast {
        out.push(Call::Cast(id as u32, timer(c.ends, c.length)));
        // The movie moves its bar by a difference, as for a pushed-back cast.
        let args = vec![Value::Number(id), Value::Number(ran.as_secs_f64())];
        out.push(Call::Event("updateCharacterCastTime", args));
    }
    for e in &u.effects {
        let effect = Effect {
            icon: e.icon.to_string(),
            name: e.name.to_string(),
            description: e.description.to_string(),
            timer: timer(e.ends, e.length.max(1)),
        };
        out.push(Call::Effect(e.id, effect));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::{Cast, EffectSlot};

    #[test]
    fn timers_are_set_back_through_a_pause_and_once_after_it() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut hold = Hold::default();
        assert_eq!(hold.tick(false, at(0)), None);
        assert_eq!(hold.tick(true, at(10)), None);
        assert_eq!(hold.tick(true, at(60)), None);
        let ms = Duration::from_millis;
        assert_eq!(hold.tick(true, at(120)), Some(ms(110)));
        assert_eq!(hold.tick(false, at(150)), Some(ms(30)));
        assert_eq!(hold.tick(false, at(900)), None);
    }

    #[test]
    fn what_is_left_follows_the_fight_and_not_the_real_clock() {
        let unit = |sim_id| Unit {
            sim_id,
            cast: Some(Cast {
                ends: 11_000,
                length: 2_000,
                ..Default::default()
            }),
            effects: vec![EffectSlot {
                id: 5,
                ends: 14_000,
                length: 9_000,
                ..Default::default()
            }],
            ..Default::default()
        };
        let sent = Feed {
            player: Some(unit(viewer::PLAYER.0 as u64)),
            target: Some(unit(900)),
            focus_target: Some(unit(900)),
            target_of_target: Some(unit(viewer::PLAYER.0 as u64)),
            cooldowns: vec![(7, 30_000, 60_000)],
            gcd: Some((10_500, 1_500)),
            ..Default::default()
        };
        let calls = held_calls(&sent, Clock(10_000), Duration::from_millis(100));
        let left = |t: &Timer| t.remaining().round();
        let mut seen = Vec::new();
        for c in &calls {
            match c {
                Call::Ability(7, t) => assert_eq!(left(t), 20.0),
                Call::Effect(5, e) => assert_eq!(left(&e.timer), 4.0),
                Call::Event("updateCharacterCastTime", args) => {
                    assert_eq!(args[1], Value::Number(0.1));
                    seen.push(args[0].clone());
                }
                Call::Event("setGlobalCooldownTime", args) => {
                    assert_eq!(args[..], [Value::Number(0.5)]);
                }
                Call::Function(_, args) => {
                    assert_eq!(args[2..], [Value::Number(20.0), Value::Number(60.0)]);
                }
                Call::Cast(..) | Call::Gcd(_) => {}
                other => panic!("{other:?}"),
            }
        }
        // The player and the target, each once.
        let ids = [PLAYER_ID, TARGET_BASE + 900.0].map(Value::Number);
        assert_eq!(seen, ids);
    }
}
