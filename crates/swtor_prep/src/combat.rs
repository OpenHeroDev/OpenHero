//! The combat mechanics SWTOR's abilities need and KJK's sim lacks:
//! damage and healing over time, cast bars and channels, interrupts,
//! cooldowns scaled by alacrity, threat with taunts and guarding, executes,
//! class resources (Focus, Centering) and timed buffs.
//!
//! Written the way KJK's sim keeps numbers (`docs/COMBAT.md`): hit points
//! in whole hundredths (`Centi`), times in milliseconds, no randomness and
//! no floating point, so every machine in a session works out the same
//! result. Each piece is a plain state machine: the sim calls it with the
//! time and the facts (who was hit, who is in range), and it answers with
//! events for the sim to apply through its own damage path (guards, the
//! landing share, Force protect...). None of it touches KJK's types.

/// Hit points (and other pools) in hundredths.
pub type Centi = i64;
/// Milliseconds on the sim's clock.
pub type Ms = u64;
/// A character, as the sim numbers them.
pub type Id = u32;
/// An ability, as the SWTOR layer numbers them (its `abl.*` node, say).
pub type Ability = u32;

/// Time scaled by a pace in percent (100 normal, 110 is 10% alacrity):
/// `ms × 100 ÷ pace`, rounded to the nearest millisecond.
pub fn paced(ms: Ms, pace_percent: u32) -> Ms {
    let pace = u64::from(pace_percent.max(1));
    (ms * 100 + pace / 2) / pace
}

// ---------------------------------------------------------------------
// Damage and healing over time
// ---------------------------------------------------------------------

/// Whether an over-time effect hurts or heals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Damage,
    Heal,
}

/// An effect that ticks on its target: a damage-over-time (Rupture, Mind
/// Crush, Sever Force) or a heal-over-time (Rejuvenate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverTime {
    pub ability: Ability,
    pub source: Id,
    pub target: Id,
    pub flow: Flow,
    /// Per tick, before the target's guards.
    pub per_tick: Centi,
    /// KOTOR's damage type row the sim guards it by (none for a heal).
    pub damage_type: Option<u8>,
    pub interval: Ms,
    /// Ticks still to come.
    pub ticks_left: u32,
    pub next_at: Ms,
}

/// One tick for the sim to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    pub at: Ms,
    pub ability: Ability,
    pub source: Id,
    pub target: Id,
    pub flow: Flow,
    pub amount: Centi,
    pub damage_type: Option<u8>,
}

/// What happens when an effect lands on a target that already has it from
/// the same source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reapply {
    /// The tick count starts again; the next tick keeps its time, so a
    /// refresh never delays or hurries a tick (SWTOR's usual rule [verify]).
    Refresh,
    /// The new application stands beside the old.
    Stack,
}

/// Every over-time effect running, in the order they were applied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverTimes {
    pub running: Vec<OverTime>,
}

impl OverTimes {
    /// Lays an effect: `ticks` ticks every `interval`, the first one
    /// `interval` after `now` (or at once with `tick_now`).
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        now: Ms,
        (ability, source, target): (Ability, Id, Id),
        flow: Flow,
        per_tick: Centi,
        damage_type: Option<u8>,
        (interval, ticks, tick_now): (Ms, u32, bool),
        reapply: Reapply,
    ) {
        let interval = interval.max(1);
        if reapply == Reapply::Refresh
            && let Some(old) = self
                .running
                .iter_mut()
                .find(|e| e.ability == ability && e.source == source && e.target == target)
        {
            old.ticks_left = ticks;
            old.per_tick = per_tick;
            old.interval = interval;
            return;
        }
        self.running.push(OverTime {
            ability,
            source,
            target,
            flow,
            per_tick,
            damage_type,
            interval,
            ticks_left: ticks,
            next_at: if tick_now { now } else { now + interval },
        });
    }

    /// The ticks due up to `now`, in time order (ties in the order the
    /// effects were applied). Effects with no ticks left are dropped.
    pub fn advance(&mut self, now: Ms) -> Vec<Tick> {
        let mut due = Vec::new();
        for (order, effect) in self.running.iter_mut().enumerate() {
            while effect.ticks_left > 0 && effect.next_at <= now {
                due.push((
                    effect.next_at,
                    order,
                    Tick {
                        at: effect.next_at,
                        ability: effect.ability,
                        source: effect.source,
                        target: effect.target,
                        flow: effect.flow,
                        amount: effect.per_tick,
                        damage_type: effect.damage_type,
                    },
                ));
                effect.ticks_left -= 1;
                effect.next_at += effect.interval;
            }
        }
        self.running.retain(|e| e.ticks_left > 0);
        due.sort_by_key(|(at, order, _)| (*at, *order));
        due.into_iter().map(|(_, _, tick)| tick).collect()
    }

    /// Ends every effect on `target` (it died, or was cleansed: pass a
    /// `flow` to end only those).
    pub fn clear(&mut self, target: Id, flow: Option<Flow>) {
        self.running
            .retain(|e| e.target != target || flow.is_some_and(|f| f != e.flow));
    }
}

// ---------------------------------------------------------------------
// Cast bars, channels and interrupts
// ---------------------------------------------------------------------

/// How an ability runs once started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    /// A cast bar: the ability fires when it fills (Disturbance).
    Cast { ms: Ms },
    /// A channel: it runs for `ms` and fires every `interval` while it runs
    /// (Telekinetic Throw, Healing Trance), `ticks` times in all. With
    /// `at_once` the first tick falls the moment it starts and the rest
    /// one interval apart; without it the first falls one interval in. The
    /// game's channel effects say which: Telekinetic Throw's ticking
    /// sub-effect fires on apply and on every tick, so its 3 second channel
    /// at 1 second ticks hits at 0, 1, 2 and 3 seconds. Forcequake's fires
    /// on ticks only, so it hits at 1, 2 and 3 seconds.
    Channel {
        interval: Ms,
        ticks: u32,
        ms: Ms,
        at_once: bool,
    },
}

impl Activation {
    /// A channel of `ms` ticking every `interval`: one tick at each whole
    /// interval up to its end, and one more at its start with `at_once`.
    pub fn channel(ms: Ms, interval: Ms, at_once: bool) -> Activation {
        let interval = interval.max(1);
        let ticks = (ms / interval) as u32 + u32::from(at_once);
        Activation::Channel {
            interval,
            ticks: ticks.max(1),
            ms,
            at_once,
        }
    }
}

/// An activation under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activating {
    pub ability: Ability,
    pub caster: Id,
    pub target: Option<Id>,
    pub activation: Activation,
    pub started: Ms,
    /// When it fills (a cast) or its last tick falls (a channel), after
    /// the caster's pace.
    pub ends: Ms,
    pub interruptible: bool,
    /// Ticks already fired (a channel).
    pub fired: u32,
    pace_percent: u32,
}

/// What an activation did since the last look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastEvent {
    /// A cast filled: apply the ability.
    Fired {
        ability: Ability,
        caster: Id,
        target: Option<Id>,
        at: Ms,
    },
    /// A channel ticked (`tick` from 0).
    Ticked {
        ability: Ability,
        caster: Id,
        target: Option<Id>,
        at: Ms,
        tick: u32,
    },
    /// It ended without firing (moved, interrupted, stunned, cancelled).
    Broken {
        ability: Ability,
        caster: Id,
        at: Ms,
        why: Break,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Break {
    Moved,
    Interrupted,
    Held,
    Cancelled,
}

/// A caster's activation, its cooldowns and its interrupt lockouts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caster {
    pub id: Id,
    pub activating: Option<Activating>,
    /// (ability, ready again at).
    pub cooldowns: Vec<(Ability, Ms)>,
    /// (ability, usable again at): what an interrupt locked.
    pub locked: Vec<(Ability, Ms)>,
}

/// Why an ability could not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Busy,
    Cooling { ready_at: Ms },
    Locked { until: Ms },
}

impl Caster {
    pub fn new(id: Id) -> Caster {
        Caster {
            id,
            ..Caster::default()
        }
    }

    /// When `ability` is next ready, if it is cooling down or locked.
    pub fn ready_at(&self, ability: Ability, now: Ms) -> Option<Refused> {
        if let Some(&(_, until)) = self.locked.iter().find(|(a, t)| *a == ability && *t > now) {
            return Some(Refused::Locked { until });
        }
        self.cooldowns
            .iter()
            .find(|(a, t)| *a == ability && *t > now)
            .map(|&(_, ready_at)| Refused::Cooling { ready_at })
    }

    /// Starts a cooldown of `base` ms, shortened by the caster's pace.
    pub fn start_cooldown(&mut self, ability: Ability, now: Ms, base: Ms, pace_percent: u32) {
        let ready = now + paced(base, pace_percent);
        self.cooldowns.retain(|(a, _)| *a != ability);
        self.cooldowns.push((ability, ready));
    }

    /// Keeps `ability` cooling until at least `ready`: a cooldown it shares
    /// with an ability just used. A cooldown already running longer keeps
    /// its own end.
    pub fn hold_cooldown(&mut self, ability: Ability, ready: Ms) {
        match self.cooldowns.iter_mut().find(|(a, _)| *a == ability) {
            Some(e) => e.1 = e.1.max(ready),
            None => self.cooldowns.push((ability, ready)),
        }
    }

    /// Starts `ability`. A cast or channel's length is shortened by the
    /// caster's pace (alacrity).
    pub fn start(
        &mut self,
        now: Ms,
        ability: Ability,
        target: Option<Id>,
        activation: Activation,
        interruptible: bool,
        pace_percent: u32,
    ) -> Result<(), Refused> {
        if self.activating.is_some() {
            return Err(Refused::Busy);
        }
        if let Some(refused) = self.ready_at(ability, now) {
            return Err(refused);
        }
        let ends = now
            + match activation {
                Activation::Cast { ms } => paced(ms, pace_percent),
                Activation::Channel { ms, .. } => paced(ms, pace_percent),
            };
        self.activating = Some(Activating {
            ability,
            caster: self.id,
            target,
            activation,
            started: now,
            ends,
            interruptible,
            fired: 0,
            pace_percent,
        });
        Ok(())
    }

    /// What the activation did up to `now`.
    pub fn advance(&mut self, now: Ms) -> Vec<CastEvent> {
        let mut events = Vec::new();
        self.advance_into(now, &mut events);
        events
    }

    /// Appends what the activation did up to `now` into `events`.
    pub fn advance_into(&mut self, now: Ms, events: &mut Vec<CastEvent>) {
        let Some(mut a) = self.activating else {
            return;
        };
        match a.activation {
            Activation::Cast { .. } => {
                if now >= a.ends {
                    events.push(CastEvent::Fired {
                        ability: a.ability,
                        caster: a.caster,
                        target: a.target,
                        at: a.ends,
                    });
                    self.activating = None;
                }
            }
            Activation::Channel {
                interval,
                ticks,
                at_once,
                ..
            } => {
                let step = paced(interval, a.pace_percent);
                let skip = u64::from(!at_once);
                while a.fired < ticks {
                    // Paced ticks and a paced length can round apart, so no
                    // tick falls after the channel's end.
                    let at = (a.started + step * (u64::from(a.fired) + skip)).min(a.ends);
                    if at > now {
                        break;
                    }
                    events.push(CastEvent::Ticked {
                        ability: a.ability,
                        caster: a.caster,
                        target: a.target,
                        at,
                        tick: a.fired,
                    });
                    a.fired += 1;
                }
                // The channel runs its whole length, even when its last
                // tick fell before the end.
                self.activating = (a.fired < ticks || now < a.ends).then_some(a);
            }
        }
    }

    /// Ends the activation without firing (what is left of a channel).
    pub fn break_off(&mut self, now: Ms, why: Break) -> Option<CastEvent> {
        let a = self.activating.take()?;
        Some(CastEvent::Broken {
            ability: a.ability,
            caster: a.caster,
            at: now,
            why,
        })
    }

    /// Another's interrupt (Force Kick, Mind Snap) lands: an interruptible
    /// activation breaks, and its ability is locked for `lockout` ms. `None`
    /// when there was nothing to interrupt (the interrupter's cooldown is
    /// spent either way, as the sim decides).
    pub fn interrupt(&mut self, now: Ms, lockout: Ms) -> Option<CastEvent> {
        let a = self.activating.filter(|a| a.interruptible)?;
        self.locked.retain(|(ability, _)| *ability != a.ability);
        self.locked.push((a.ability, now + lockout));
        self.break_off(now, Break::Interrupted)
    }

    /// How full the cast bar is, in thousandths (for the HUD).
    pub fn bar(&self, now: Ms) -> Option<u32> {
        let a = self.activating?;
        let span = a.ends.saturating_sub(a.started).max(1);
        let done = now.saturating_sub(a.started).min(span);
        let filled = done * 1000 / span;
        Some(match a.activation {
            Activation::Cast { .. } => filled as u32,
            // A channel's bar empties as it runs.
            Activation::Channel { .. } => 1000 - filled as u32,
        })
    }
}

// ---------------------------------------------------------------------
// Guarding (threat itself is the sim's, `sim::World::record_damage_threat`)
// ---------------------------------------------------------------------

/// A guard: the guardian takes a share of the damage aimed at its ward,
/// while the sim says it is in range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    pub guardian: Id,
    pub ward: Id,
    /// The share of each blow on the ward the guardian takes instead, in
    /// percent (SWTOR's 50 [verify]).
    pub share: i64,
}

impl Guard {
    /// Splits a blow on the ward: (the ward's part, the guardian's part).
    /// The sim applies each through its guards as its own blow.
    pub fn split(&self, damage: Centi, in_range: bool) -> (Centi, Centi) {
        if !in_range {
            return (damage, 0);
        }
        let taken = damage * self.share.clamp(0, 100) / 100;
        (damage - taken, taken)
    }
}

// ---------------------------------------------------------------------
// Executes
// ---------------------------------------------------------------------

/// Whether a target is low enough for an execute (Dispatch, Spinning
/// Strike): at or under `threshold_percent` of its most hit points.
pub fn can_execute(hp: Centi, max_hp: Centi, threshold_percent: i64) -> bool {
    max_hp > 0 && hp * 100 <= max_hp * threshold_percent
}

// ---------------------------------------------------------------------
// Class resources
// ---------------------------------------------------------------------

/// A pool that fills or drains over time: Focus, Force, energy, heat.
/// Amounts in hundredths; the rate is per second, kept exact by carrying
/// the remainder between steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pool {
    pub current: Centi,
    pub max: Centi,
    /// Hundredths a second (negative drains, as heat cooling does).
    pub per_second: Centi,
    /// Faster rates while the pool is fuller: each pair is a percentage of
    /// the pool and the rate at or above it, highest first. Energy and
    /// Energy Cells come back in four tiers: at or above the first step,
    /// at or above the second, at or above the third, and below every
    /// step, which uses `per_second`. Below every step the pool uses
    /// `per_second`.
    pub steps: [(i64, Centi); 3],
    /// The pool counts up instead of down (Bounty Hunter Heat): `spend`
    /// adds the cost up to `max`, and `gain` takes it off.
    pub inverted: bool,
    last: Ms,
    carry: i64,
}

impl Pool {
    pub fn new(current: Centi, max: Centi, per_second: Centi, now: Ms) -> Pool {
        Pool {
            current: current.clamp(0, max),
            max,
            per_second,
            steps: [(i64::MAX, 0); 3],
            inverted: false,
            last: now,
            carry: 0,
        }
    }

    /// The same pool with faster rates while it is fuller (see
    /// [`Pool::steps`]).
    pub fn with_steps(mut self, steps: [(i64, Centi); 3]) -> Pool {
        self.steps = steps;
        self
    }

    /// The same pool counted up instead of down (see [`Pool::inverted`]).
    pub fn inverted(mut self) -> Pool {
        self.inverted = true;
        self
    }

    /// The rate the pool fills at right now.
    pub fn rate(&self) -> Centi {
        for (percent, rate) in self.steps {
            if self.max > 0
                && self
                    .max
                    .checked_mul(percent)
                    .is_some_and(|line| self.current * 100 >= line)
            {
                return rate;
            }
        }
        self.per_second
    }

    /// Moves the pool on to `now`.
    pub fn advance(&mut self, now: Ms) {
        self.advance_paced(now, 100);
    }

    /// Moves the pool on to `now`, its rate scaled by `pace` percent
    /// (Alacrity: 110 gives 10% more in the same time).
    pub fn advance_paced(&mut self, now: Ms, pace: u32) {
        let elapsed = now.saturating_sub(self.last) as i64;
        self.last = self.last.max(now);
        let scaled = self.rate() * i64::from(pace.max(1));
        let total = scaled * elapsed + self.carry;
        let whole = total / 100_000;
        self.carry = total % 100_000;
        self.current = (self.current + whole).clamp(0, self.max);
        if self.current == self.max || self.current == 0 {
            self.carry = 0;
        }
    }

    /// Whether the pool can pay `cost`: enough left, or (inverted) enough
    /// room to hold the heat.
    pub fn can_spend(&self, cost: Centi) -> bool {
        if self.inverted {
            self.current + cost <= self.max
        } else {
            self.current >= cost
        }
    }

    /// Spends `cost`, if there is that much; `false` changes nothing.
    pub fn spend(&mut self, cost: Centi) -> bool {
        if !self.can_spend(cost) {
            return false;
        }
        if self.inverted {
            self.current += cost;
        } else {
            self.current -= cost;
        }
        true
    }

    pub fn gain(&mut self, amount: Centi) {
        if self.inverted {
            self.current = (self.current - amount).clamp(0, self.max);
        } else {
            self.current = (self.current + amount).clamp(0, self.max);
        }
    }
}

/// A stack count that builds and is spent whole: Centering, which a
/// Sentinel builds by fighting and spends on Zen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stacks {
    pub count: u32,
    pub max: u32,
}

impl Stacks {
    pub fn add(&mut self, n: u32) {
        self.count = (self.count + n).min(self.max);
    }

    /// Spends every stack if it is full (Zen needs 30 [verify]).
    pub fn spend_full(&mut self) -> bool {
        if self.count < self.max {
            return false;
        }
        self.count = 0;
        true
    }
}

// ---------------------------------------------------------------------
// Timed buffs, on one or many (group buffs)
// ---------------------------------------------------------------------

/// A timed buff or debuff on a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buff {
    pub ability: Ability,
    pub source: Id,
    pub target: Id,
    pub stacks: u32,
    pub ends: Ms,
}

/// Every timed buff running.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Buffs {
    pub running: Vec<Buff>,
}

impl Buffs {
    /// Puts `ability` on each of `targets` (a group buff: Transcendence,
    /// Inspiration) until `now + ms`; on one that has it already, the time
    /// starts again and the stacks add up to `max_stacks`.
    pub fn apply(
        &mut self,
        now: Ms,
        ability: Ability,
        source: Id,
        targets: &[Id],
        ms: Ms,
        max_stacks: u32,
    ) {
        for &target in targets {
            match self
                .running
                .iter_mut()
                .find(|b| b.ability == ability && b.target == target)
            {
                Some(b) => {
                    b.ends = now + ms;
                    b.stacks = (b.stacks + 1).min(max_stacks.max(1));
                    b.source = source;
                }
                None => self.running.push(Buff {
                    ability,
                    source,
                    target,
                    stacks: 1,
                    ends: now + ms,
                }),
            }
        }
    }

    /// Drops what has run out by `now`, and says which.
    pub fn advance(&mut self, now: Ms) -> Vec<Buff> {
        let mut ended = Vec::new();
        self.advance_into(now, &mut ended);
        ended
    }

    /// Drops what has run out by `now`, appending expired buffs into `ended`.
    pub fn advance_into(&mut self, now: Ms, ended: &mut Vec<Buff>) {
        if !self.running.iter().any(|b| b.ends <= now) {
            return;
        }
        self.running.retain(|b| {
            if b.ends <= now {
                ended.push(*b);
                false
            } else {
                true
            }
        });
    }

    pub fn on(&self, target: Id, ability: Ability) -> Option<&Buff> {
        self.running
            .iter()
            .find(|b| b.target == target && b.ability == ability)
    }
}

/// A ground area that ticks on whoever stands in it (Salvation, Forcequake):
/// the sim says who is inside at each tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroundArea {
    pub ability: Ability,
    pub source: Id,
    pub centre: [i32; 3],
    /// Radius in the sim's units.
    pub radius: i32,
    pub flow: Flow,
    pub per_tick: Centi,
    pub interval: Ms,
    pub ticks_left: u32,
    pub next_at: Ms,
}

impl GroundArea {
    /// The tick times due up to `now`; for each, the sim lists who is
    /// inside and applies `per_tick` to them.
    pub fn advance(&mut self, now: Ms) -> Vec<Ms> {
        let mut due = Vec::new();
        while self.ticks_left > 0 && self.next_at <= now {
            due.push(self.next_at);
            self.ticks_left -= 1;
            self.next_at += self.interval.max(1);
        }
        due
    }

    /// Whether a point is inside (squared distances, whole units).
    pub fn holds(&self, at: [i32; 3]) -> bool {
        let d: i64 = (0..3)
            .map(|i| i64::from(at[i] - self.centre[i]).pow(2))
            .sum();
        d <= i64::from(self.radius).pow(2)
    }

    pub fn finished(&self) -> bool {
        self.ticks_left == 0
    }
}

#[cfg(test)]
mod pool_step_tests {
    use super::*;

    #[test]
    fn a_stepped_pool_refills_faster_when_fuller() {
        // Hundredths of a point: 100 energy; 5 a second at 60% or more, 3
        // at 40% or more, 2 at 20% or more, else 1.
        let steps = [(60, 500), (40, 300), (20, 200)];
        let mut high = Pool::new(7000, 10_000, 100, 0).with_steps(steps);
        high.advance(1_000);
        assert_eq!(high.current, 7500);
        let mut upper_mid = Pool::new(4000, 10_000, 100, 0).with_steps(steps);
        upper_mid.advance(1_000);
        assert_eq!(upper_mid.current, 4300);
        let mut lower_mid = Pool::new(3000, 10_000, 100, 0).with_steps(steps);
        lower_mid.advance(1_000);
        assert_eq!(lower_mid.current, 3200);
        let mut low = Pool::new(1000, 10_000, 100, 0).with_steps(steps);
        low.advance(1_000);
        assert_eq!(low.current, 1100);
        // A plain pool keeps its one rate.
        let mut plain = Pool::new(1000, 10_000, 200, 0);
        plain.advance(1_000);
        assert_eq!(plain.current, 1200);
        // Alacrity speeds the same rate, by its percent.
        let mut fast = Pool::new(7000, 10_000, 100, 0).with_steps(steps);
        fast.advance_paced(1_000, 110);
        assert_eq!(fast.current, 7550);
    }

    #[test]
    fn an_inverted_pool_counts_heat_up_and_cools_down() {
        let mut heat = Pool::new(0, 10_000, -500, 0)
            .with_steps([(80, -100), (60, -200), (40, -300)])
            .inverted();
        assert!(heat.spend(2_000));
        assert_eq!(heat.current, 2_000);
        assert_eq!(heat.rate(), -500, "under 40 heat: fastest cooling");
        heat.advance(1_000);
        assert_eq!(heat.current, 1_500);
        heat.current = 5_000;
        assert_eq!(heat.rate(), -300);
        heat.current = 7_000;
        assert_eq!(heat.rate(), -200);
        heat.current = 9_000;
        assert_eq!(heat.rate(), -100);
        // Overheating is refused: the cost must fit under the cap.
        assert!(heat.can_spend(1_000), "90 heat plus 10 reaches 100");
        assert!(!heat.can_spend(1_001));
        // Venting takes heat off.
        heat.gain(1_000);
        assert_eq!(heat.current, 8_000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_shortens_time() {
        assert_eq!(paced(1500, 100), 1500);
        assert_eq!(paced(1500, 110), 1364);
        assert_eq!(paced(1500, 0), 150_000, "a zero pace is read as 1%");
    }

    #[test]
    fn dot_ticks_on_time_and_ends() {
        let mut o = OverTimes::default();
        o.apply(
            0,
            (7, 1, 2),
            Flow::Damage,
            300,
            Some(2),
            (3000, 6, false),
            Reapply::Refresh,
        );
        assert!(o.advance(2999).is_empty());
        let ticks = o.advance(18_000);
        assert_eq!(ticks.len(), 6);
        assert_eq!(ticks[0].at, 3000);
        assert_eq!(ticks[5].at, 18_000);
        assert!(ticks.iter().all(|t| t.amount == 300 && t.target == 2));
        assert!(o.running.is_empty());
    }

    #[test]
    fn refresh_keeps_the_tick_time() {
        let mut o = OverTimes::default();
        o.apply(
            0,
            (7, 1, 2),
            Flow::Damage,
            300,
            None,
            (3000, 2, false),
            Reapply::Refresh,
        );
        assert_eq!(o.advance(3000).len(), 1);
        // Refreshed at 4.5 s: two more ticks, still on the 3 s beat.
        o.apply(
            4500,
            (7, 1, 2),
            Flow::Damage,
            300,
            None,
            (3000, 2, false),
            Reapply::Refresh,
        );
        let ticks = o.advance(20_000);
        assert_eq!(
            ticks.iter().map(|t| t.at).collect::<Vec<_>>(),
            vec![6000, 9000]
        );
    }

    #[test]
    fn another_source_stacks_beside() {
        let mut o = OverTimes::default();
        o.apply(
            0,
            (7, 1, 2),
            Flow::Damage,
            100,
            None,
            (1000, 1, false),
            Reapply::Refresh,
        );
        o.apply(
            0,
            (7, 9, 2),
            Flow::Damage,
            100,
            None,
            (1000, 1, false),
            Reapply::Refresh,
        );
        assert_eq!(o.advance(1000).len(), 2);
    }

    #[test]
    fn hot_ticks_at_once_and_cleanse_spares_it() {
        let mut o = OverTimes::default();
        o.apply(
            0,
            (3, 1, 1),
            Flow::Heal,
            200,
            None,
            (3000, 3, true),
            Reapply::Refresh,
        );
        o.apply(
            0,
            (7, 9, 1),
            Flow::Damage,
            100,
            None,
            (1000, 5, false),
            Reapply::Refresh,
        );
        o.clear(1, Some(Flow::Damage));
        let ticks = o.advance(6000);
        assert_eq!(
            ticks.iter().map(|t| t.at).collect::<Vec<_>>(),
            vec![0, 3000, 6000]
        );
        assert!(ticks.iter().all(|t| t.flow == Flow::Heal));
    }

    #[test]
    fn cast_fires_when_full_and_alacrity_hurries_it() {
        let mut c = Caster::new(1);
        c.start(0, 10, Some(2), Activation::Cast { ms: 1500 }, true, 110)
            .unwrap();
        assert_eq!(c.bar(682), Some(500));
        assert!(c.advance(1363).is_empty());
        assert_eq!(
            c.advance(1364),
            vec![CastEvent::Fired {
                ability: 10,
                caster: 1,
                target: Some(2),
                at: 1364
            }]
        );
        assert!(c.activating.is_none());
    }

    #[test]
    fn busy_and_cooling_refuse() {
        let mut c = Caster::new(1);
        c.start(0, 10, None, Activation::Cast { ms: 1000 }, true, 100)
            .unwrap();
        assert_eq!(
            c.start(10, 11, None, Activation::Cast { ms: 1000 }, true, 100),
            Err(Refused::Busy)
        );
        c.advance(1000);
        c.start_cooldown(10, 1000, 6000, 100);
        assert_eq!(
            c.start(2000, 10, None, Activation::Cast { ms: 1000 }, true, 100),
            Err(Refused::Cooling { ready_at: 7000 })
        );
        assert!(
            c.start(7000, 10, None, Activation::Cast { ms: 1000 }, true, 100)
                .is_ok()
        );
    }

    #[test]
    fn interrupt_breaks_and_locks() {
        let mut c = Caster::new(1);
        c.start(0, 10, None, Activation::Cast { ms: 2000 }, true, 100)
            .unwrap();
        let broken = c.interrupt(800, 4000);
        assert_eq!(
            broken,
            Some(CastEvent::Broken {
                ability: 10,
                caster: 1,
                at: 800,
                why: Break::Interrupted
            })
        );
        assert_eq!(
            c.start(1000, 10, None, Activation::Cast { ms: 2000 }, true, 100),
            Err(Refused::Locked { until: 4800 })
        );
        // Another ability is free.
        assert!(
            c.start(1000, 11, None, Activation::Cast { ms: 2000 }, true, 100)
                .is_ok()
        );
    }

    #[test]
    fn uninterruptible_casts_ignore_interrupts() {
        let mut c = Caster::new(1);
        c.start(0, 10, None, Activation::Cast { ms: 2000 }, false, 100)
            .unwrap();
        assert_eq!(c.interrupt(500, 4000), None);
        assert!(c.activating.is_some());
    }

    #[test]
    fn channel_ticks_from_the_start_and_can_break() {
        let mut c = Caster::new(1);
        c.start(
            0,
            20,
            Some(5),
            Activation::channel(4000, 1000, true),
            true,
            100,
        )
        .unwrap();
        let first = c.advance(0);
        assert_eq!(first.len(), 1);
        assert_eq!(c.advance(2000).len(), 2);
        assert_eq!(c.bar(2000), Some(500));
        let broken = c.break_off(2500, Break::Moved).unwrap();
        assert!(matches!(
            broken,
            CastEvent::Broken {
                why: Break::Moved,
                ..
            }
        ));
        assert!(c.advance(5000).is_empty());
    }

    fn tick_times(c: &mut Caster, until: Ms) -> Vec<Ms> {
        let mut at = Vec::new();
        for now in (0..=until).step_by(25) {
            for e in c.advance(now) {
                if let CastEvent::Ticked { at: t, .. } = e {
                    at.push(t);
                }
            }
        }
        at
    }

    #[test]
    fn channel_full_duration_ticks() {
        // Telekinetic Throw: 3 s, a tick every second, the first on apply.
        let mut c = Caster::new(1);
        let tt = Activation::channel(3000, 1000, true);
        assert_eq!(
            tt,
            Activation::Channel {
                interval: 1000,
                ticks: 4,
                ms: 3000,
                at_once: true
            }
        );
        c.start(0, 1, Some(5), tt, true, 100).unwrap();
        assert_eq!(c.activating.unwrap().ends, 3000);
        assert_eq!(tick_times(&mut c, 2975), vec![0, 1000, 2000]);
        assert!(c.activating.is_some(), "still channelling before 3 s");
        assert_eq!(tick_times(&mut c, 3000), vec![3000]);
        assert!(c.activating.is_none());

        // Forcequake: 3 s, ticks only, so the first falls one second in.
        let mut c = Caster::new(1);
        c.start(
            0,
            2,
            None,
            Activation::channel(3000, 1000, false),
            true,
            100,
        )
        .unwrap();
        assert_eq!(tick_times(&mut c, 3000), vec![1000, 2000, 3000]);
        assert!(c.activating.is_none());

        // A 1.5 s channel at 1 s ticks hits at 0 and 1 s and still runs
        // to 1.5 s.
        let mut c = Caster::new(1);
        c.start(
            0,
            3,
            Some(5),
            Activation::channel(1500, 1000, true),
            true,
            100,
        )
        .unwrap();
        assert_eq!(tick_times(&mut c, 1475), vec![0, 1000]);
        assert!(c.activating.is_some());
        assert!(c.advance(1500).is_empty());
        assert!(c.activating.is_none());

        // With 25% alacrity the whole channel shrinks to 2.4 s and keeps
        // its four ticks.
        let mut c = Caster::new(1);
        c.start(0, 1, Some(5), tt, true, 125).unwrap();
        assert_eq!(c.activating.unwrap().ends, 2400);
        assert_eq!(tick_times(&mut c, 2400), vec![0, 800, 1600, 2400]);
    }

    #[test]
    fn guard_splits_in_range_only() {
        let g = Guard {
            guardian: 1,
            ward: 2,
            share: 50,
        };
        assert_eq!(g.split(1001, true), (501, 500));
        assert_eq!(g.split(1001, false), (1001, 0));
    }

    #[test]
    fn execute_threshold() {
        assert!(can_execute(3000, 10_000, 30));
        assert!(!can_execute(3001, 10_000, 30));
        assert!(!can_execute(0, 0, 30));
    }

    #[test]
    fn pool_regenerates_exactly() {
        // 1.5 points a second, in hundredths.
        let mut p = Pool::new(0, 1200, 150, 0);
        for t in (0..=1000).step_by(7) {
            p.advance(t);
        }
        p.advance(1000);
        assert_eq!(p.current, 150);
        assert!(p.spend(100));
        assert!(!p.spend(100));
        assert_eq!(p.current, 50);
        p.gain(5000);
        assert_eq!(p.current, 1200);
    }

    #[test]
    fn heat_drains_to_zero() {
        let mut p = Pool::new(1000, 1000, -500, 0);
        p.advance(3000);
        assert_eq!(p.current, 0);
    }

    #[test]
    fn centering_spends_only_when_full() {
        let mut s = Stacks { count: 0, max: 30 };
        s.add(29);
        assert!(!s.spend_full());
        s.add(5);
        assert_eq!(s.count, 30);
        assert!(s.spend_full());
        assert_eq!(s.count, 0);
    }

    #[test]
    fn group_buff_lands_on_all_and_runs_out() {
        let mut b = Buffs::default();
        b.apply(0, 50, 1, &[1, 2, 3], 10_000, 1);
        assert!(b.on(3, 50).is_some());
        b.apply(4000, 50, 1, &[2], 10_000, 1);
        let ended = b.advance(10_000);
        assert_eq!(
            ended.iter().map(|x| x.target).collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert!(b.on(2, 50).is_some());
        assert_eq!(b.advance(14_000).len(), 1);
    }

    #[test]
    fn stacking_debuff_caps() {
        let mut b = Buffs::default();
        for t in 0..5 {
            b.apply(t * 100, 60, 1, &[9], 5000, 3);
        }
        assert_eq!(b.on(9, 60).unwrap().stacks, 3);
    }

    #[test]
    fn ground_area_ticks_and_holds() {
        let mut a = GroundArea {
            ability: 70,
            source: 1,
            centre: [0, 0, 0],
            radius: 400,
            flow: Flow::Heal,
            per_tick: 250,
            interval: 1000,
            ticks_left: 3,
            next_at: 1000,
        };
        assert_eq!(a.advance(2500), vec![1000, 2000]);
        assert!(a.holds([300, 200, 0]));
        assert!(!a.holds([300, 300, 0]));
        assert_eq!(a.advance(9000), vec![3000]);
        assert!(a.finished());
    }
}

// ---------------------------------------------------------------------
// Alacrity: the global cooldown's own steps
// ---------------------------------------------------------------------

/// The global cooldown before alacrity, in milliseconds.
pub const BASE_GCD: Ms = 1_500;

/// A time shortened by alacrity given as a percentage (`7.15` is 7.15%):
/// `ms × 100 ÷ (100 + alacrity)`, to the nearest millisecond. SWTOR divides
/// by the speed rather than subtracting a share, so 10% alacrity is 90.9% of
/// the time, not 90%. Negative alacrity (a debuff) slows nothing here.
pub fn paced_by(ms: Ms, alacrity_percent: f32) -> Ms {
    if alacrity_percent <= 0.0 {
        return ms;
    }
    let pace = 100.0 + f64::from(alacrity_percent);
    (ms as f64 * 100.0 / pace).round() as Ms
}

/// A time rounded up to the next tenth of a second: the step the global
/// cooldown moves in.
pub fn tenths(ms: Ms) -> Ms {
    ms.div_ceil(100) * 100
}

/// The global cooldown at an alacrity percentage, as the game shows it: the
/// shortened 1.5 s, rounded up to the next tenth of a second.
///
/// [verify] that the global cooldown steps in tenths at all; it is what the
/// published thresholds imply. 7.143% alacrity is the first that reaches
/// 1.4 s, 15.385% the first that reaches 1.3 s, and 25% reaches 1.2 s.
pub fn gcd_with_alacrity(alacrity_percent: f32) -> Ms {
    let paced = BASE_GCD as f64 * 100.0 / (100.0 + f64::from(alacrity_percent.max(0.0)));
    // A hair under, so a rating that lands exactly on a tier stays on it
    // through the division's rounding.
    (((paced - 1e-6) / 100.0).ceil() * 100.0) as Ms
}

/// The global cooldown at the sim's whole-percent pace (`100` is none): the
/// same step, so a pace of 108 is the first that reaches 1.4 s.
pub fn gcd_at_pace(pace_percent: u32) -> Ms {
    gcd_with_alacrity(pace_percent as f32 - 100.0)
}

/// The alacrity percentage at which the global cooldown first falls to
/// `gcd` (`1_400` is 1.4 s).
pub fn alacrity_for_gcd(gcd: Ms) -> f32 {
    if gcd == 0 {
        return 0.0;
    }
    100.0 * (BASE_GCD as f32 / gcd as f32 - 1.0)
}

/// One tick's share of a total dealt over `ticks` ticks: the game divides an
/// over-time effect's total evenly, so the parts are whole hundredths and
/// [`spread`] gives the leftover to the last one.
pub fn per_tick(total: Centi, ticks: u32) -> Centi {
    if ticks == 0 {
        return total;
    }
    total.div_euclid(i64::from(ticks))
}

/// `total` split into `ticks` ticks that add back up exactly: each gets
/// [`per_tick`], and the last takes the remainder.
pub fn spread(total: Centi, ticks: u32) -> Vec<Centi> {
    if ticks == 0 {
        return vec![total];
    }
    let each = per_tick(total, ticks);
    let mut out = vec![each; ticks as usize];
    if let Some(last) = out.last_mut() {
        *last += total - each * i64::from(ticks);
    }
    out
}

#[cfg(test)]
mod alacrity_tests {
    use super::*;

    #[test]
    fn the_gcd_steps_in_tenths() {
        // The published thresholds: each tier's first rating.
        assert_eq!(gcd_with_alacrity(7.15), 1_400);
        assert_eq!(gcd_with_alacrity(7.14), 1_500);
        assert_eq!(gcd_with_alacrity(15.39), 1_300);
        assert_eq!(gcd_with_alacrity(15.38), 1_400);
        assert_eq!(gcd_with_alacrity(25.0), 1_200);
        assert_eq!(gcd_with_alacrity(0.0), 1_500);
        assert_eq!(gcd_with_alacrity(-5.0), 1_500, "a slow never slows the gcd");
        // A whole-percent pace reaches 1.4 s at 108, the first whole
        // percent past the 7.143% tier.
        assert_eq!(gcd_at_pace(107), 1_500);
        assert_eq!(gcd_at_pace(108), 1_400);
        assert_eq!(gcd_at_pace(125), 1_200);
    }

    #[test]
    fn the_tier_rating_comes_back_out() {
        for gcd in [1_500, 1_400, 1_300, 1_200] {
            let alacrity = alacrity_for_gcd(gcd);
            // A hair past the boundary: the rating it reports is the step's
            // exact edge, and a step is a discontinuity in floating point.
            assert_eq!(gcd_with_alacrity(alacrity + 0.001), gcd, "{gcd}");
            if gcd > 1_500 {
                assert_eq!(gcd_with_alacrity(alacrity), gcd, "{gcd}");
            }
        }
        assert!(alacrity_for_gcd(1_400) > 7.14 && alacrity_for_gcd(1_400) < 7.15);
    }

    #[test]
    fn paced_times_divide_by_the_speed() {
        assert_eq!(paced_by(1_500, 0.0), 1_500);
        assert_eq!(paced_by(1_500, 10.0), 1_364, "90.9%, not 90%");
        assert_eq!(paced_by(2_000, 25.0), 1_600);
        assert_eq!(tenths(1_201), 1_300);
        assert_eq!(tenths(1_200), 1_200);
    }

    #[test]
    fn ticks_add_back_up() {
        assert_eq!(per_tick(1_000, 4), 250);
        assert_eq!(spread(1_000, 3), vec![333, 333, 334]);
        assert_eq!(spread(999, 1), vec![999]);
        assert_eq!(spread(500, 0), vec![500]);
        assert_eq!(spread(1_000, 4).iter().sum::<i64>(), 1_000);
    }
}
