//! Appearances: one run of an ability's appearance script.
//!
//! The client ends an effect when the appearance that played it ends. An
//! appearance ends as soon as its steps have run, unless something holds it:
//!
//! - a caster animation, until the animation finishes (the usual way), the
//!   caster starts another ability's animation (at once), the cast breaks or
//!   is interrupted (at once), or the caster dies, is stunned or is knocked
//!   down (at once; which caster events count here is inferred);
//! - its projectiles, until 1 second after the last one ends (the usual way);
//! - the results that its script has yet to play, while it keeps shooting;
//! - a lasting effect such as a buff or debuff, for an `OnApply` appearance,
//!   until the lasting effect is removed (the usual way; inferred).
//!
//! When an appearance ends the usual way, an effect with a master timeout
//! keeps running until the timeout destroys it, and an effect without one is
//! removed. When it ends at once, every effect it played is removed.
//!
//! A projectile outlives what would end its appearance at once, such as the
//! death of its shooter. The other effects of the appearance then go at once,
//! and its script plays no further note. The appearance itself ends the usual
//! way, 1 second after its last projectile.
//!
//! See `docs/FX-PARITY-AUDIT.md`, unknown 5, and `docs/FX-G1-PLAN.md`.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_combat_data::fx::AppearanceHold;
use viewer::state::Game;
pub use viewer_bodies::fx::{
    caster_action, caster_action_finished, caster_action_playing, caster_action_started,
};

use super::*;

/// How long a caster animation hold waits to see the caster's ability
/// animation start before it lets go. The animation ask and the effect cue
/// come from the same fight event but reach the body and the effects in
/// separate systems.
const ANIMATION_GRACE: f32 = 0.5;
/// How long a projectile hold waits for an arrival before it lets go, when
/// no arrival is seen. OpenHero's own bound, not the client's.
const PROJECTILE_FALLBACK: f32 = 5.0;
/// How long an appearance stays after its last projectile, in seconds.
const AFTER_ARRIVAL: f32 = 1.0;
/// How long an appearance with results left waits for its script to play the
/// next one, in seconds. A script asks for it when a shoot animation blends
/// out, so this only has to outlast the end of one clip. OpenHero's own bound.
const RESULTS_GRACE: f32 = 1.5;
/// How long a buff hold waits to see its lasting effect before it falls back
/// to the recorded buff duration.
const BUFF_GRACE: f32 = 0.5;
/// OpenHero's upper bound on any hold, so a lost signal cannot keep an
/// effect forever.
const HOLD_LIMIT: f32 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// The hold does not apply.
    None,
    /// Waiting to see the signal start, until this time.
    Waiting(f32),
    /// Held.
    Held,
    /// Held until this time.
    Until(f32),
    /// Let go.
    Done,
}

/// One appearance and what holds it.
pub(super) struct Appearance {
    caster: EntityId,
    target: Option<EntityId>,
    ability: AbilityId,
    on_hit: bool,
    born: f32,
    animation: Hold,
    projectile: Hold,
    /// Held while the script has results left to play.
    results: Hold,
    buff: Hold,
    /// Who carries the lasting effect, and the ids it may run under.
    buff_holder: Option<(EntityId, AbilityId, Option<AbilityId>)>,
    /// Set when this appearance represents a range-gated aura look script.
    is_look: bool,
    /// Set when a release cut the appearance short.
    at_once: bool,
    /// The script launches projectiles itself.
    launches: bool,
    /// One of its projectiles has flown.
    launched: bool,
    /// It was cut short, so its script plays no further note.
    stopped: bool,
    ended: bool,
}

impl Appearance {
    /// What it waited for has arrived. An appearance that launches its own
    /// projectiles waits for those instead.
    fn arrived(&mut self, now: f32) {
        let end = now + AFTER_ARRIVAL;
        if !self.on_hit && !self.launches && matches!(self.projectile, Hold::Until(t) if t > end) {
            self.projectile = Hold::Until(end);
        }
    }
}

/// Every appearance alive, by key. An [`FxInstance`] names its appearance.
#[derive(Resource, Default)]
pub struct FxAppearances {
    next: u64,
    pub(super) map: HashMap<u64, Appearance>,
    /// Appearances that ended since the script runner last looked, with
    /// whether they ended at once.
    pub(super) just_ended: Vec<(u64, bool)>,
    /// Appearances that were cut short this frame while a projectile of theirs
    /// still flies.
    shed: Vec<u64>,
    /// Appearances begun this frame by the script runner.
    pub(super) fresh: Vec<u64>,
}

impl FxAppearances {
    /// Starts an appearance for one script of an effect cue.
    pub(super) fn begin(
        &mut self,
        now: f32,
        cue: &FxCue,
        hold: AppearanceHold,
        debuff: Option<AbilityId>,
    ) -> u64 {
        self.next += 1;
        let key = self.next;
        let animation = if hold.animation {
            Hold::Waiting(now + ANIMATION_GRACE)
        } else {
            Hold::None
        };
        // A hit cue is the projectile's arrival.
        let projectile = match (hold.projectile, cue.on_hit) {
            (false, _) => Hold::None,
            (true, true) => Hold::Until(now + AFTER_ARRIVAL),
            (true, false) => Hold::Until(now + PROJECTILE_FALLBACK),
        };
        let (buff, buff_holder) = if hold.buff {
            let holder = if cue.on_hit {
                cue.target.unwrap_or(cue.caster)
            } else {
                cue.caster
            };
            (
                Hold::Waiting(now + BUFF_GRACE),
                Some((holder, cue.ability, debuff)),
            )
        } else {
            (Hold::None, None)
        };
        self.map.insert(
            key,
            Appearance {
                caster: cue.caster,
                target: cue.target,
                ability: cue.ability,
                on_hit: cue.on_hit,
                born: now,
                animation,
                projectile,
                results: Hold::None,
                buff,
                buff_holder,
                is_look: cue.part == super::HitPart::Looks,
                at_once: false,
                launches: false,
                launched: false,
                stopped: false,
                ended: false,
            },
        );
        key
    }

    /// Marks an appearance as a range-gated aura look so `end_look_hold`
    /// releases only look appearances without ending unrelated buff holds.
    pub(super) fn mark_look(&mut self, key: u64) {
        if let Some(a) = self.map.get_mut(&key) {
            a.is_look = true;
        }
    }

    /// Starts the appearance of one script run. A run that `launches` its own
    /// projectiles waits for them, whether it started on a use or on a hit.
    pub(super) fn begin_script(
        &mut self,
        now: f32,
        cue: &FxCue,
        hold: AppearanceHold,
        debuff: Option<AbilityId>,
        launches: bool,
    ) -> u64 {
        let hold = AppearanceHold {
            projectile: hold.projectile || launches,
            ..hold
        };
        let key = self.begin(now, cue, hold, debuff);
        if hold.projectile
            && let Some(a) = self.map.get_mut(&key)
        {
            a.projectile = Hold::Until(now + PROJECTILE_FALLBACK);
            a.launches = launches;
            a.on_hit = false;
        }
        key
    }

    /// The script of `key` played a step while it still has results to play.
    /// The appearance waits a moment for the next one.
    pub(super) fn has_results(&mut self, now: f32, key: u64, left: bool) {
        if let Some(a) = self.map.get_mut(&key) {
            a.results = if left && !a.stopped {
                Hold::Until(now + RESULTS_GRACE)
            } else {
                Hold::None
            };
        }
    }

    /// The script of `key` plays its caster animation again, so the appearance
    /// waits for that one too.
    pub(super) fn animates_again(&mut self, now: f32, key: u64) {
        if let Some(a) = self.map.get_mut(&key)
            && a.animation == Hold::Done
            && !a.stopped
        {
            a.animation = Hold::Waiting(now + ANIMATION_GRACE);
        }
    }

    /// Whether the appearance was cut short, so that its script plays no
    /// further note.
    pub(super) fn stopped(&self, key: u64) -> bool {
        self.map.get(&key).is_some_and(|a| a.stopped)
    }

    /// Whether the script of `key` can still launch a projectile: its caster's
    /// animation is still to come or still plays, or it has results left.
    pub(super) fn may_launch(&self, now: f32, key: u64) -> bool {
        self.map.get(&key).is_some_and(|a| {
            a.launches
                && !a.stopped
                && !a.ended
                && (!a.launched && a.projectile != Hold::Done
                    || matches!(a.animation, Hold::Waiting(_) | Hold::Held)
                    || matches!(a.results, Hold::Until(t) if t > now)
                    || caster_action(a.caster) == Some(a.ability))
        })
    }

    /// A projectile that no script launched arrived. Every appearance of that
    /// use that waits for a projectile of somebody else lets go 1 second later.
    pub(super) fn projectile_arrived(&mut self, now: f32, caster: EntityId, ability: AbilityId) {
        for a in self.map.values_mut() {
            if a.caster == caster && a.ability == ability {
                a.arrived(now);
            }
        }
    }

    /// A moving part of an effect of the appearance `key` arrived.
    pub(super) fn arrived(&mut self, now: f32, key: u64) {
        if let Some(a) = self.map.get_mut(&key) {
            a.arrived(now);
        }
    }

    /// The activation of `caster`'s `ability` failed, or `caster` died
    /// (`ability` is `None`): every appearance it holds with its animation, or
    /// that launches projectiles, ends at once.
    pub(super) fn cut(&mut self, caster: EntityId, ability: Option<AbilityId>) {
        for a in self.map.values_mut() {
            if a.caster == caster
                && ability.is_none_or(|x| x == a.ability)
                && (a.animation != Hold::None || a.launches)
                && !a.ended
            {
                a.animation = Hold::Done;
                a.at_once = true;
            }
        }
    }

    /// A newer use of the same ability took over the caster's animation. The
    /// script of `key` plays no further note and launches nothing more. Its
    /// effects end in the usual way, and what is in the air still lands.
    pub(super) fn supersede(&mut self, key: u64) {
        if let Some(a) = self.map.get_mut(&key)
            && !a.ended
            && !a.is_look
            && (a.animation != Hold::None || a.launches)
        {
            a.stopped = true;
            a.results = Hold::None;
            a.animation = Hold::Done;
            if a.launches && !a.launched {
                a.projectile = Hold::Done;
            }
        }
    }

    /// The lasting look appearances of `caster`'s `ability` for `target`
    /// let go when range changes or the ward aura comes off.
    pub(super) fn end_look_hold(&mut self, caster: EntityId, target: EntityId, ability: AbilityId) {
        for a in self.map.values_mut() {
            if a.caster == caster
                && a.target == Some(target)
                && a.ability == ability
                && a.is_look
                && !a.ended
            {
                a.buff = Hold::Done;
            }
        }
    }

    /// The cast or channel of `caster`'s `ability` ended. Every appearance
    /// of that use begun before this frame that waits on the caster's
    /// animation lets go, and its effects end in the usual way. An
    /// appearance begun this frame belongs to the activation's last hit (a
    /// cast's end) and keeps its own hold.
    pub(super) fn activation_ended(&mut self, now: f32, caster: EntityId, ability: AbilityId) {
        for a in self.map.values_mut() {
            if a.caster == caster
                && a.ability == ability
                && a.born < now
                && matches!(a.animation, Hold::Waiting(_) | Hold::Held)
            {
                a.animation = Hold::Done;
            }
        }
    }

    /// Moves every hold on by the signals of this frame and returns the
    /// appearances that ended, with whether their effects end at once.
    /// `unstarted` names the appearances with an effect whose step has not
    /// run yet; they do not end until it has. `flying` names the appearances
    /// with a projectile in flight.
    pub(super) fn update(
        &mut self,
        now: f32,
        game: Option<&Game>,
        unstarted: &HashSet<u64>,
        flying: &HashSet<u64>,
    ) -> Vec<(u64, bool)> {
        let ended: Vec<(EntityId, AbilityId, bool)> = viewer_bodies::fx::take_caster_action_ended();
        for (caster, ability, at_once) in ended {
            for a in self.map.values_mut() {
                if a.caster == caster && a.ability == ability && a.animation == Hold::Held {
                    a.animation = Hold::Done;
                    a.at_once |= at_once;
                }
            }
        }
        let mut out = Vec::new();
        for (key, a) in self.map.iter_mut() {
            if a.ended {
                continue;
            }
            if let Hold::Waiting(until) = a.animation {
                if caster_action(a.caster) == Some(a.ability) {
                    a.animation = Hold::Held;
                } else if now >= until {
                    a.animation = Hold::Done;
                }
            }
            if flying.contains(key) {
                a.launched = true;
                a.projectile = Hold::Held;
            } else if a.projectile == Hold::Held {
                a.projectile = Hold::Until(now + AFTER_ARRIVAL);
            } else if a.launches && !a.launched && now > a.born + ANIMATION_GRACE {
                // Without the animation that would launch it, no projectile is
                // coming. The script then launches it as it ends (inferred).
                if matches!(a.animation, Hold::None | Hold::Done)
                    && caster_action(a.caster) != Some(a.ability)
                {
                    a.projectile = Hold::Done;
                }
            }
            if a.at_once && !a.stopped {
                a.stopped = true;
                a.results = Hold::None;
                if a.launched {
                    // What is in the air still lands.
                    a.at_once = false;
                    self.shed.push(*key);
                } else if a.launches {
                    a.projectile = Hold::Done;
                }
            }
            for hold in [&mut a.projectile, &mut a.results] {
                if matches!(*hold, Hold::Until(t) if now >= t) {
                    *hold = Hold::Done;
                }
            }
            if let Some((holder, ability, debuff)) = a.buff_holder {
                let running = game.is_some_and(|g| fight_shows(g, holder, ability, debuff));
                a.buff = match a.buff {
                    Hold::Waiting(_) | Hold::Held if running => Hold::Held,
                    Hold::Held => Hold::Done,
                    // The lasting effect never showed in the fight, so
                    // nothing holds the appearance.
                    Hold::Waiting(until) if now >= until => Hold::Done,
                    other => other,
                };
            }
            let free = |h: Hold| matches!(h, Hold::None | Hold::Done);
            let held = [a.animation, a.projectile, a.results, a.buff]
                .into_iter()
                .any(|h| !free(h));
            if (!held && !unstarted.contains(key)) || now - a.born >= HOLD_LIMIT {
                a.ended = true;
                out.push((*key, a.at_once));
            }
        }
        out
    }
}

/// Watches each unit's activation (a cast or a channel). When one ends, for
/// any reason, the body stops its looping ability clip, and the appearances
/// of that use that wait on the caster's animation let go. A cast's or a
/// channel's own end script then plays its end clip.
pub fn watch_activations(
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut last: Local<HashMap<EntityId, AbilityId>>,
    mut asks: ResMut<viewer_bodies::driven::Asks>,
    mut appearances: ResMut<FxAppearances>,
) {
    let Some(game) = game else { return };
    let now = time.elapsed_secs();
    let mut current: HashMap<EntityId, AbilityId> = HashMap::new();
    for u in &game.world.units {
        if let Some(act) = u.caster.activating
            && let Some(def) = game.world.abilities.get(act.ability as usize)
        {
            current.insert(u.id, def.id);
        }
    }
    for (&who, &ability) in last.iter() {
        if current.get(&who) != Some(&ability) {
            asks.0.push((
                who,
                viewer_bodies::driven::Ask::Stop,
                viewer_bodies::driven::Wait::Seconds(0.0),
            ));
            appearances.activation_ended(now, who, ability);
        }
    }
    *last = current;
}

/// Whether the fight shows `ability`'s lasting effect running on `holder`:
/// its effect or debuff in the fight's effect list, an aura it put on the
/// holder, or the stun it gives, while that lasts.
fn fight_shows(g: &Game, holder: EntityId, ability: AbilityId, debuff: Option<AbilityId>) -> bool {
    let w = &g.world;
    if w.has_debuff(holder, ability) || debuff.is_some_and(|d| w.has_debuff(holder, d)) {
        return true;
    }
    let (Some(def), Some(u)) = (w.ability(ability), w.unit(holder)) else {
        return false;
    };
    // Any aura the ability put on the holder: its records' buffs and
    // debuffs (Guard's protection on the ward and its mark on the
    // guardian), and a guard or slow read without effect records.
    w.auras_on(holder)
        .any(|a| a.def.id == ability || a.def.from == ability)
        || (def.stun > 0 && w.now < u.stunned_until)
}

/// Ends the effects of every appearance that ended this frame.
#[allow(clippy::type_complexity)]
pub fn end_appearances(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut appearances: ResMut<FxAppearances>,
    mut sound_queue: ResMut<FxSoundQueue>,
    oracle: Res<crate::projectile_oracle::ProjectileOracle>,
    mut instances: Query<(Entity, &mut FxInstance)>,
) {
    let now = time.elapsed_secs();
    // A projectile seen arriving in an effect lets its appearance go.
    for (_, mut inst) in &mut instances {
        if std::mem::take(&mut inst.saw_arrival)
            && let Some(key) = inst.appearance
        {
            appearances.arrived(now, key);
        }
    }
    let mut unstarted: HashSet<u64> = instances
        .iter()
        .filter(|(_, i)| !i.started)
        .filter_map(|(_, i)| i.appearance)
        .collect();
    // An appearance whose script was started this frame has not had a chance
    // to spawn its effects yet.
    unstarted.extend(appearances.fresh.drain(..));
    let ended = appearances.update(now, game.as_deref(), &unstarted, &oracle.flying_runs());
    let shed = std::mem::take(&mut appearances.shed);
    if !shed.is_empty() {
        for (ent, mut inst) in &mut instances {
            let rides = inst.carrier_flight.is_some() || inst.launch.is_some();
            if !rides && inst.appearance.is_some_and(|key| shed.contains(&key)) {
                remove_instance(&mut commands, ent, &mut inst, &mut sound_queue);
            }
        }
    }
    // An appearance that was cut short launches nothing more, also when a bolt
    // of it was still in the air and kept it alive.
    for &(key, at_once) in &ended {
        let cut = at_once || appearances.stopped(key);
        appearances.just_ended.push((key, cut));
    }
    if !ended.is_empty() {
        let ended: HashMap<u64, bool> = ended.into_iter().collect();
        for (ent, mut inst) in &mut instances {
            let Some(key) = inst.appearance else {
                continue;
            };
            let Some(&at_once) = ended.get(&key) else {
                continue;
            };
            // A step that has not run yet never runs: the appearance is over.
            if inst.timed() && inst.started && !at_once {
                // The usual way: the master timeout destroys it.
                inst.appearance = None;
                continue;
            }
            remove_instance(&mut commands, ent, &mut inst, &mut sound_queue);
        }
    }
    // Forget appearances that no effect names any more.
    let alive: HashSet<u64> = instances.iter().filter_map(|(_, i)| i.appearance).collect();
    appearances.map.retain(|k, a| !a.ended || alive.contains(k));
}

/// Removes an effect at once, with its nodes, and stops its sounds.
pub(super) fn remove_instance(
    commands: &mut Commands,
    ent: Entity,
    inst: &mut FxInstance,
    sound_queue: &mut FxSoundQueue,
) {
    for i in inst.sounds_started.iter().copied().collect::<Vec<_>>() {
        if let Some(snd) = inst.spec.sounds.get(i as usize)
            && !snd.audio_stop_event.is_empty()
        {
            let src_id = match snd.place.attach {
                swtor_combat_data::fx::NodeRef::Target => inst.target.unwrap_or(inst.caster),
                _ => inst.caster,
            };
            sound_queue.0.push(AttenuatedSoundEvent::stop_only_for(
                snd.audio_stop_event.clone(),
                snd.fade_out_length,
                Some(src_id),
            ));
        }
    }
    end_loops(ent, inst, sound_queue);
    for child in inst.owned.drain(..) {
        commands.entity(child).try_despawn();
    }
    inst.appearance = None;
    commands.entity(ent).try_despawn();
}

/// Ends the endless sounds an effect leaves behind. Not every one has a stop
/// event, and nothing else could end those once the effect is gone.
pub(super) fn end_loops(ent: Entity, inst: &mut FxInstance, sound_queue: &mut FxSoundQueue) {
    let started = std::mem::take(&mut inst.sounds_started);
    let fade = started
        .iter()
        .filter_map(|i| inst.spec.sounds.get(*i as usize))
        .map(|s| s.fade_out_length)
        .fold(0.1, f32::max);
    if !started.is_empty() {
        sound_queue
            .0
            .push(AttenuatedSoundEvent::end_loops_of(ent, fade));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by each test here. An update takes every ended caster animation
    /// from one shared list, so tests side by side take each other's.
    static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl FxAppearances {
        fn update_t(&mut self, now: f32, game: Option<&Game>) -> Vec<(u64, bool)> {
            self.update(now, game, &Default::default(), &Default::default())
        }
    }

    fn cue(on_hit: bool) -> FxCue {
        FxCue {
            caster: EntityId(7001),
            target: Some(EntityId(7002)),
            ability: AbilityId(9001),
            on_hit,
            ground_pos: None,
            result: None,
            part: super::HitPart::Whole,
            blow: None,
        }
    }

    #[test]
    fn an_appearance_with_no_hold_ends_at_once() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let k = a.begin(
            0.0,
            &cue(false),
            AppearanceHold {
                known: true,
                ..default()
            },
            None,
        );
        assert_eq!(a.update_t(0.0, None), vec![(k, false)]);
    }

    #[test]
    fn a_projectile_hit_holds_for_one_second() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let hold = AppearanceHold {
            known: true,
            projectile: true,
            ..default()
        };
        let k = a.begin(0.0, &cue(true), hold, None);
        assert!(a.update_t(0.9, None).is_empty());
        assert_eq!(a.update_t(1.0, None), vec![(k, false)]);
    }

    #[test]
    fn an_animation_hold_follows_the_caster_animation() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let c = cue(false);
        let hold = AppearanceHold {
            known: true,
            animation: true,
            ..default()
        };
        let k = a.begin(0.0, &c, hold, None);
        caster_action_started(c.caster, c.ability);
        assert!(a.update_t(0.1, None).is_empty());
        assert!(a.update_t(2.0, None).is_empty());
        caster_action_finished(c.caster, false);
        assert_eq!(a.update_t(2.1, None), vec![(k, false)]);
        // A second use, cut short by the next ability's animation.
        let k2 = a.begin(3.0, &c, hold, None);
        caster_action_started(c.caster, c.ability);
        assert!(a.update_t(3.1, None).is_empty());
        caster_action_started(c.caster, AbilityId(9002));
        assert_eq!(a.update_t(3.2, None), vec![(k2, true)]);
        caster_action_finished(c.caster, false);
    }

    #[test]
    fn end_look_hold_releases_only_look_appearances() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let hold = AppearanceHold {
            known: true,
            buff: true,
            ..default()
        };
        let ward_1 = EntityId(7002);
        let ward_2 = EntityId(7003);
        let non_look = a.begin(0.0, &cue(false), hold, None);
        let look_cue_w1 = FxCue {
            target: Some(ward_1),
            part: super::HitPart::Looks,
            ..cue(true)
        };
        let look_cue_w2 = FxCue {
            target: Some(ward_2),
            part: super::HitPart::Looks,
            ..cue(true)
        };
        let look_w1 = a.begin(0.0, &look_cue_w1, hold, None);
        let look_w2 = a.begin(0.0, &look_cue_w2, hold, None);
        // Also test marking an initial hit-started look appearance via `mark_look`.
        let initial_look = a.begin(0.0, &cue(true), hold, None);
        a.mark_look(initial_look);

        // Ending look hold on ward_1 must release ward_1's look appearances, leave
        // non-look buff holds untouched, and leave ward_2's look hold untouched.
        a.end_look_hold(cue(false).caster, ward_1, cue(false).ability);
        assert_eq!(
            a.map.get(&non_look).unwrap().buff,
            Hold::Waiting(BUFF_GRACE)
        );
        assert_eq!(a.map.get(&look_w1).unwrap().buff, Hold::Done);
        assert_eq!(a.map.get(&initial_look).unwrap().buff, Hold::Done);
        assert_eq!(a.map.get(&look_w2).unwrap().buff, Hold::Waiting(BUFF_GRACE));
    }

    const SHOOTS: AppearanceHold = AppearanceHold {
        known: true,
        animation: true,
        projectile: true,
        buff: false,
    };

    #[test]
    fn a_bolt_in_flight_outlives_its_shooter() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let c = cue(false);
        let none = HashSet::new();
        let k = a.begin_script(0.0, &c, SHOOTS, None, true);
        caster_action_started(c.caster, c.ability);
        assert!(a.update_t(0.1, None).is_empty());
        assert!(a.may_launch(0.1, k));
        let flying = HashSet::from([k]);
        assert!(a.update(0.2, None, &none, &flying).is_empty());
        // The shooter dies.
        caster_action_finished(c.caster, true);
        a.cut(c.caster, None);
        assert!(a.update(0.3, None, &none, &flying).is_empty());
        assert_eq!(std::mem::take(&mut a.shed), vec![k]);
        assert!(a.stopped(k) && !a.may_launch(0.3, k));
        // The bolt lands, and the run ends the usual way a second later.
        assert!(a.update_t(0.6, None).is_empty());
        assert!(a.update_t(1.5, None).is_empty());
        assert_eq!(a.update_t(1.7, None), vec![(k, false)]);
    }

    #[test]
    fn a_shot_that_was_not_fired_dies_with_its_shooter() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let c = cue(false);
        let k = a.begin_script(0.0, &c, SHOOTS, None, true);
        caster_action_started(c.caster, c.ability);
        assert!(a.update_t(0.1, None).is_empty());
        caster_action_finished(c.caster, true);
        a.cut(c.caster, None);
        assert_eq!(a.update_t(0.2, None), vec![(k, true)]);
        assert!(a.stopped(k));
    }

    #[test]
    fn a_burst_holds_its_appearance_between_two_shots() {
        let _guard = serial();
        let mut a = FxAppearances::default();
        let c = cue(false);
        let k = a.begin_script(0.0, &c, SHOOTS, None, true);
        caster_action_started(c.caster, c.ability);
        let (none, flying) = (HashSet::new(), HashSet::from([k]));
        assert!(a.update(0.2, None, &none, &flying).is_empty());
        a.has_results(0.8, k, true);
        caster_action_finished(c.caster, false);
        assert!(a.update_t(0.9, None).is_empty());
        assert!(a.update_t(2.0, None).is_empty());
        assert!(a.may_launch(2.0, k));
        // The script shoots again.
        a.animates_again(2.0, k);
        caster_action_started(c.caster, c.ability);
        a.has_results(2.0, k, false);
        assert!(a.update_t(2.1, None).is_empty());
        caster_action_finished(c.caster, false);
        assert_eq!(a.update_t(3.0, None), vec![(k, false)]);
    }
}
