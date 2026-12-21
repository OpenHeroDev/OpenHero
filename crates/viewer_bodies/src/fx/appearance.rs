//! Appearances: one run of an ability's appearance script.
//!
//! The client ends an effect when the appearance that played it ends. An
//! appearance ends as soon as its steps have run, unless something holds it:
//!
//! - a caster animation, until the animation finishes (the usual way), the
//!   caster starts another ability's animation (at once), the cast breaks or
//!   is interrupted (at once), or the caster dies, is stunned or is knocked
//!   down (at once; which caster events count here is inferred);
//! - a projectile, until 1 second after it arrives (the usual way);
//! - a lasting effect such as a buff or debuff, for an `OnApply` appearance,
//!   until the lasting effect is removed (the usual way; inferred).
//!
//! When an appearance ends the usual way, an effect with a master timeout
//! keeps running until the timeout destroys it, and an effect without one is
//! removed. When it ends at once, every effect it played is removed.
//!
//! See `docs/FX-PARITY-AUDIT.md`, unknown 5, and `docs/FX-G1-PLAN.md`.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_world::fx::AppearanceHold;
use viewer::state::Game;

use super::*;

/// How long a caster animation hold waits to see the caster's ability
/// animation start before it lets go. The animation ask and the effect cue
/// come from the same fight event but reach the body and the effects in
/// separate systems.
const ANIMATION_GRACE: f32 = 0.5;
/// How long a projectile hold waits for an arrival before it lets go, when
/// no arrival is seen. OpenHero's own bound, not the client's.
const PROJECTILE_FALLBACK: f32 = 5.0;
/// How long a buff hold waits to see its lasting effect before it falls back
/// to the recorded buff duration.
const BUFF_GRACE: f32 = 0.5;
/// OpenHero's upper bound on any hold, so a lost signal cannot keep an
/// effect forever.
const HOLD_LIMIT: f32 = 120.0;

/// The ability animation each caster is playing.
static PLAYING: Mutex<Option<HashMap<EntityId, AbilityId>>> = Mutex::new(None);
/// Ability animations that ended: the caster, the ability, and whether the
/// effects end at once.
static ENDED: Mutex<Vec<(EntityId, AbilityId, bool)>> = Mutex::new(Vec::new());

/// The body of `caster` started the animation of `ability`. The animation
/// of another ability it was still playing ends at once. A later animation
/// of the same ability, such as a channel's loop after its start, continues
/// the same hold.
pub fn caster_action_started(caster: EntityId, ability: AbilityId) {
    let mut playing = PLAYING.lock().unwrap();
    let map = playing.get_or_insert_with(HashMap::new);
    if let Some(prev) = map.insert(caster, ability)
        && prev != ability
    {
        ENDED.lock().unwrap().push((caster, prev, true));
    }
}

/// The ability animation of `caster` ended. `at_once` is set when something
/// cut it short (a death, a stun or a knockdown).
pub fn caster_action_finished(caster: EntityId, at_once: bool) {
    let mut playing = PLAYING.lock().unwrap();
    if let Some(prev) = playing.as_mut().and_then(|m| m.remove(&caster)) {
        ENDED.lock().unwrap().push((caster, prev, at_once));
    }
}

/// Whether `caster` is playing an ability animation.
pub fn caster_action_playing(caster: EntityId) -> bool {
    PLAYING
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|m| m.contains_key(&caster))
}

pub(super) fn caster_action(caster: EntityId) -> Option<AbilityId> {
    PLAYING
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&caster).copied())
}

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
    buff: Hold,
    /// Who carries the lasting effect, and the ids it may run under.
    buff_holder: Option<(EntityId, AbilityId, Option<AbilityId>)>,
    /// Set when this appearance represents a range-gated aura look script.
    is_look: bool,
    /// Set when a release cut the appearance short.
    at_once: bool,
    ended: bool,
}

/// Every appearance alive, by key. An [`FxInstance`] names its appearance.
#[derive(Resource, Default)]
pub struct FxAppearances {
    next: u64,
    pub(super) map: HashMap<u64, Appearance>,
    /// Appearances that ended since the script runner last looked, with
    /// whether they ended at once.
    pub(super) just_ended: Vec<(u64, bool)>,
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
            (true, true) => Hold::Until(now + 1.0),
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
                buff,
                buff_holder,
                is_look: cue.part == super::HitPart::Looks,
                at_once: false,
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

    /// Starts the appearance of one script run. A run launches its own
    /// projectiles, so its projectile hold waits for their arrival whether
    /// the run started on a use or on a hit.
    pub(super) fn begin_script(
        &mut self,
        now: f32,
        cue: &FxCue,
        hold: AppearanceHold,
        debuff: Option<AbilityId>,
    ) -> u64 {
        let key = self.begin(now, cue, hold, debuff);
        if hold.projectile
            && let Some(a) = self.map.get_mut(&key)
        {
            a.projectile = Hold::Until(now + PROJECTILE_FALLBACK);
            a.on_hit = false;
        }
        key
    }

    /// A projectile of `caster`'s `ability` arrived: every appearance of that
    /// use that waits on a projectile lets go 1 second later.
    pub(super) fn projectile_arrived(&mut self, now: f32, caster: EntityId, ability: AbilityId) {
        for a in self.map.values_mut() {
            if a.caster == caster
                && a.ability == ability
                && !a.on_hit
                && matches!(a.projectile, Hold::Until(t) if t > now + 1.0)
            {
                a.projectile = Hold::Until(now + 1.0);
            }
        }
    }

    /// Whether a use of `caster`'s `ability` still waits for a projectile
    /// that has not arrived: one its scripts have yet to launch, or one in
    /// flight.
    pub fn awaits_projectile(&self, now: f32, caster: EntityId, ability: AbilityId) -> bool {
        self.map.values().any(|a| {
            a.caster == caster
                && a.ability == ability
                && !a.on_hit
                && !a.ended
                && matches!(a.projectile, Hold::Until(t) if t > now + 1.0)
        })
    }

    /// The projectile of the appearance `key` arrived.
    pub(super) fn arrived(&mut self, now: f32, key: u64) {
        if let Some(a) = self.map.get(&key)
            && !a.on_hit
        {
            let (caster, ability) = (a.caster, a.ability);
            self.projectile_arrived(now, caster, ability);
        }
    }

    /// The activation of `caster`'s `ability` failed, or `caster` died
    /// (`ability` is `None`): every appearance it holds with its animation
    /// ends at once.
    pub(super) fn cut(&mut self, caster: EntityId, ability: Option<AbilityId>) {
        for a in self.map.values_mut() {
            if a.caster == caster
                && ability.is_none_or(|x| x == a.ability)
                && a.animation != Hold::None
                && !a.ended
            {
                a.animation = Hold::Done;
                a.at_once = true;
            }
        }
    }

    /// The lasting look appearances of `caster`'s `ability` for `target`
    /// let go when range changes or the ward aura comes off.
    pub(super) fn end_look_hold(
        &mut self,
        caster: EntityId,
        target: EntityId,
        ability: AbilityId,
    ) {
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
    /// run yet; they do not end until it has.
    pub(super) fn update(
        &mut self,
        now: f32,
        game: Option<&Game>,
        unstarted: &std::collections::HashSet<u64>,
    ) -> Vec<(u64, bool)> {
        let ended: Vec<(EntityId, AbilityId, bool)> =
            std::mem::take(&mut *ENDED.lock().unwrap());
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
            if let Hold::Until(t) = a.projectile
                && now >= t
            {
                a.projectile = Hold::Done;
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
            if (free(a.animation)
                && free(a.projectile)
                && free(a.buff)
                && !unstarted.contains(key))
                || now - a.born >= HOLD_LIMIT
            {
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
    mut asks: ResMut<crate::driven::Asks>,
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
                crate::driven::Ask::Stop,
                crate::driven::Wait::Seconds(0.0),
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
    let mut unstarted: std::collections::HashSet<u64> = instances
        .iter()
        .filter(|(_, i)| !i.started)
        .filter_map(|(_, i)| i.appearance)
        .collect();
    // An appearance whose script was started this frame has not had a chance
    // to spawn its effects yet.
    unstarted.extend(appearances.fresh.drain(..));
    let ended = appearances.update(now, game.as_deref(), &unstarted);
    appearances.just_ended.extend(ended.iter().copied());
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
            let timed = inst.spec.master_timeout_authored > 0.0
                && inst.spec.master_timeout == inst.spec.master_timeout_authored
                && inst.started;
            if timed && !at_once {
                // The usual way: the master timeout destroys it.
                inst.appearance = None;
                continue;
            }
            remove_instance(&mut commands, ent, &mut inst, &mut sound_queue);
        }
    }
    // Forget appearances that no effect names any more.
    let alive: std::collections::HashSet<u64> =
        instances.iter().filter_map(|(_, i)| i.appearance).collect();
    appearances
        .map
        .retain(|k, a| !a.ended || alive.contains(k));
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
                swtor_world::fx::NodeRef::Target => inst.target.unwrap_or(inst.caster),
                _ => inst.caster,
            };
            sound_queue.0.push(AttenuatedSoundEvent::stop_only_for(
                snd.audio_stop_event.clone(),
                snd.fade_out_length,
                Some(src_id),
            ));
        }
    }
    for child in inst.owned.drain(..) {
        commands.entity(child).try_despawn();
    }
    inst.appearance = None;
    commands.entity(ent).try_despawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    impl FxAppearances {
        fn update_t(&mut self, now: f32, game: Option<&Game>) -> Vec<(u64, bool)> {
            self.update(now, game, &Default::default())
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
        }
    }

    #[test]
    fn an_appearance_with_no_hold_ends_at_once() {
        let mut a = FxAppearances::default();
        let k = a.begin(0.0, &cue(false), AppearanceHold { known: true, ..default() }, None);
        assert_eq!(a.update_t(0.0, None), vec![(k, false)]);
    }

    #[test]
    fn a_projectile_hit_holds_for_one_second() {
        let mut a = FxAppearances::default();
        let hold = AppearanceHold { known: true, projectile: true, ..default() };
        let k = a.begin(0.0, &cue(true), hold, None);
        assert!(a.update_t(0.9, None).is_empty());
        assert_eq!(a.update_t(1.0, None), vec![(k, false)]);
    }

    #[test]
    fn an_animation_hold_follows_the_caster_animation() {
        let mut a = FxAppearances::default();
        let c = cue(false);
        let hold = AppearanceHold { known: true, animation: true, ..default() };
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
        assert_eq!(a.map.get(&non_look).unwrap().buff, Hold::Waiting(BUFF_GRACE));
        assert_eq!(a.map.get(&look_w1).unwrap().buff, Hold::Done);
        assert_eq!(a.map.get(&initial_look).unwrap().buff, Hold::Done);
        assert_eq!(a.map.get(&look_w2).unwrap().buff, Hold::Waiting(BUFF_GRACE));
    }
}
