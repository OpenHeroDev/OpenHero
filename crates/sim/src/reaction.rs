//! What auras do when something happens to their wearers: the sub-effects
//! of an effect record that wait for a trigger (`effTrigger_*`), such as a
//! proc on a critical hit, a charge gained each time an ability is used, a
//! clean-up when the aura ends. Each is an [`aura::Reaction`]: when it runs,
//! what it checks, whom its deeds go to and what they are.
//!
//! The world calls [`World::react`] at each moment a trigger names (a hit
//! landing, a heal, an ability used, an aura ending, combat starting or
//! ending, a kill), with what happened as a [`Ctx`]. Reactions may set off
//! further ones (a proc's buff ending, a strike from a proc); the chain stops
//! [`MAX_DEPTH`] deep, as a safeguard against records that call each other.

use crate::aura::{Aura, Check, Deed, On, Reaction, Whom};
use crate::{AbilityDef, AoE, Event, PeriodicInstance, TargetRule, World};
use play::{AbilityId, EntityId};

/// How deep reactions may set one another off in one moment.
pub const MAX_DEPTH: u8 = 4;

/// What set a reaction off: the other side (whom the wearer hit, who hit
/// it), the ability, and whether it was a critical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ctx {
    pub other: Option<EntityId>,
    /// The ability behind it, or (`On::EffectReceived`) the aura that went
    /// on.
    pub ability: Option<AbilityId>,
    pub critical: bool,
    /// The aura that went on was one already there, refreshed.
    pub refresh: bool,
    /// The ability was an attack along a direction that strikes nobody. What
    /// it sets off builds no resource and strikes nobody either.
    pub hit_nobody: bool,
}

impl World {
    /// Runs the reactions of every aura on `who` that wait for `on`.
    pub fn react(&mut self, who: EntityId, on: On, ctx: Ctx) {
        if self.react_depth >= MAX_DEPTH {
            return;
        }
        let now = self.now;
        if !self
            .auras
            .iter()
            .any(|a| a.target == who && a.ends > now && a.def.reactions.iter().any(|r| r.on == on))
        {
            return;
        }
        let mut ready = std::mem::take(&mut self.scratch.reaction_auras);
        ready.clear();
        for a in &self.auras {
            if a.target == who && a.ends > now && a.def.reactions.iter().any(|r| r.on == on) {
                ready.push(a.clone());
            }
        }
        for a in &ready {
            self.react_aura(a, on, ctx);
        }
        ready.clear();
        if ready.capacity() >= self.scratch.reaction_auras.capacity() {
            self.scratch.reaction_auras = ready;
        }
    }

    /// Runs one aura's reactions that wait for `on`: an aura that is still
    /// on, or one coming off (its clean-up).
    pub fn react_aura(&mut self, a: &Aura, on: On, ctx: Ctx) {
        if self.react_depth >= MAX_DEPTH {
            return;
        }
        self.react_depth += 1;
        let now = self.now;
        for (i, r) in a
            .def
            .reactions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.on == on)
        {
            let i = i as u8;
            let resting = self
                .proc_rests
                .iter()
                .any(|&(w, id, j, until)| w == a.target && id == a.def.id && j == i && until > now);
            if resting || !self.passes(a, r, ctx) {
                continue;
            }
            // Talents shorten (or lengthen) a proc's internal cooldown.
            let every = if r.every > 0 {
                (r.every as i64
                    + i64::from(self.meta(a.source, a.def.from, crate::aura::MetaStat::ProcRest)))
                .max(0) as u64
            } else {
                0
            };
            if every > 0 {
                self.proc_rests.retain(|&(_, _, _, until)| until > now);
                self.proc_rests.push((a.target, a.def.id, i, now + every));
            }
            self.perform(a, r, ctx);
        }
        self.react_depth -= 1;
    }

    /// Everyone `w` names for aura `a`: one unit, or a group, or nobody
    /// (no companion out, no master).
    pub fn whoms(&self, a: &Aura, w: Whom, ctx: Ctx) -> Vec<EntityId> {
        self.reach(a.target, a.source, w, ctx.other)
    }

    /// Whom `w` names for `wearer`: as `whoms`, from a wearer, a source and
    /// the other side of what happened.
    pub fn reach(
        &self,
        wearer: EntityId,
        source: EntityId,
        w: Whom,
        other: Option<EntityId>,
    ) -> Vec<EntityId> {
        let alive = |id: EntityId| self.unit(id).is_some_and(|u| u.alive());
        match w {
            Whom::Wearer => vec![wearer],
            Whom::Source => vec![source],
            Whom::Other => other.into_iter().collect(),
            Whom::Companion => self
                .unit(wearer)
                .and_then(|u| u.companion)
                .filter(|c| alive(*c))
                .into_iter()
                .collect(),
            Whom::Master => self
                .unit(wearer)
                .and_then(|u| u.master)
                .filter(|m| alive(*m))
                .into_iter()
                .collect(),
            Whom::Group => {
                let party = self.unit(wearer).map_or(0, |u| u.party);
                let mut out = vec![wearer];
                if party != 0 {
                    out.extend(
                        self.units
                            .iter()
                            .filter(|u| u.id != wearer && u.party == party && u.alive())
                            .map(|u| u.id),
                    );
                }
                out
            }
        }
    }

    fn passes(&mut self, a: &Aura, r: &Reaction, ctx: Ctx) -> bool {
        r.checks
            .iter()
            .all(|c| self.eval_check(a.target, a.source, ctx, c, Some(a)))
    }

    /// Whether one check holds for `wearer` and its `source`, or the aura it
    /// belongs to (`None` while a new aura is being applied).
    pub(crate) fn eval_check(
        &mut self,
        wearer: EntityId,
        source: EntityId,
        ctx: Ctx,
        c: &Check,
        aura: Option<&Aura>,
    ) -> bool {
        let whom =
            |this: &Self, w: Whom| this.reach(wearer, source, w, ctx.other).into_iter().next();
        match c {
            Check::All(list) => list
                .iter()
                .all(|x| self.eval_check(wearer, source, ctx, x, aura)),
            Check::Any(list) => list
                .iter()
                .any(|x| self.eval_check(wearer, source, ctx, x, aura)),
            Check::Not(inner) => !self.eval_check(wearer, source, ctx, inner, aura),
            Check::Critical => ctx.critical,
            Check::Chance(per_mille) => {
                // Talents raise a proc's chance.
                let more = aura.map_or(0, |a| {
                    self.meta(a.source, a.def.from, crate::aura::MetaStat::ProcChance)
                });
                self.rng.chance(*per_mille as i32 + more)
            }
            Check::Has {
                who,
                aura: id,
                negated,
            } => {
                let has = whom(self, *who).is_some_and(|w| {
                    self.auras_on(w)
                        .any(|x| x.def.id == *id || x.def.from == *id)
                });
                has != *negated
            }
            Check::Ability(list) => ctx.ability.is_some_and(|x| list.contains(&x)),
            Check::AbilityTag(tags) => ctx
                .ability
                .and_then(|x| self.ability(x))
                .is_some_and(|d| d.tags.iter().any(|t| tags.contains(t))),
            Check::HasTag { who, tags, negated } => {
                let has = whom(self, *who).is_some_and(|w| {
                    self.auras_on(w)
                        .any(|x| x.def.tags.iter().any(|t| tags.contains(t)))
                });
                has != *negated
            }
            Check::Charges(n) => aura.is_some_and(|a| self.charges_of(a) == *n),
            Check::TickNumber(n) => aura.is_some_and(|a| self.ticks_of(a) == *n),
            Check::Health {
                who,
                cmp,
                per_mille,
                negated,
            } => whom(self, *who)
                .and_then(|w| self.unit(w))
                .is_some_and(|u| {
                    let (has, limit) = (u.hp * 1_000, u.max_hp * i64::from(*per_mille));
                    let holds = match cmp {
                        3 => has > limit,
                        4 => has == limit,
                        5 => has <= limit,
                        6 => has >= limit,
                        _ => has < limit,
                    };
                    holds != *negated
                }),
            Check::Enemy(enemy) => {
                let other = ctx.other.unwrap_or(source);
                match (self.unit(wearer), self.unit(other)) {
                    (Some(me), Some(other)) => me.opposes(other) == *enemy,
                    _ => false,
                }
            }
            Check::Toughness {
                who,
                cmp,
                value,
                negated,
            } => whom(self, *who)
                .and_then(|w| self.unit(w))
                .is_some_and(|u| {
                    crate::aura::toughness_holds(u.toughness, *cmp, *value) != *negated
                }),
            Check::Resource { who, cmp, amount } => whom(self, *who)
                .and_then(|w| self.unit(w))
                .is_some_and(|u| match cmp {
                    2 => u.resource.current < *amount,
                    3 => u.resource.current > *amount,
                    4 => u.resource.current == *amount,
                    5 => u.resource.current <= *amount,
                    _ => u.resource.current >= *amount,
                }),
            Check::IsSource { who, negated } => (whom(self, *who) == Some(source)) != *negated,
            Check::InGroup { who, negated } => {
                let party = self.unit(wearer).map_or(0, |u| u.party);
                let other = whom(self, *who);
                let inside = other == Some(wearer)
                    || (party != 0
                        && other
                            .and_then(|o| self.unit(o))
                            .is_some_and(|u| u.party == party));
                inside != *negated
            }
            Check::Received {
                tags,
                from_source,
                refreshes,
            } => {
                let Some(a) = aura else { return false };
                let Some(id) = ctx.ability.filter(|id| *id != a.def.id) else {
                    return false;
                };
                (!ctx.refresh || *refreshes)
                    && (!*from_source || ctx.other == Some(a.source))
                    && self
                        .auras_on(a.target)
                        .any(|x| x.def.id == id && x.def.tags.iter().any(|t| tags.contains(t)))
            }
            Check::Alive { who, negated } => {
                let alive = whom(self, *who)
                    .and_then(|id| self.unit(id))
                    .is_some_and(|u| u.alive());
                alive != *negated
            }
            Check::InCombat { who, negated } => {
                let fighting = whom(self, *who).is_some_and(|id| self.in_combat(id));
                fighting != *negated
            }
            Check::InCover { who, negated } => {
                let in_cover = whom(self, *who)
                    .and_then(|id| self.unit(id))
                    .is_some_and(|u| u.in_cover);
                in_cover != *negated
            }
            Check::Stealthed { who, negated } => {
                let stealth = whom(self, *who)
                    .and_then(|id| self.unit(id))
                    .is_some_and(|u| u.stealthed);
                stealth != *negated
            }
            Check::DualWielding { who, negated } => {
                let dual = whom(self, *who)
                    .and_then(|id| self.unit(id))
                    .is_some_and(|u| u.dual_wielding);
                dual != *negated
            }
            Check::Player { who, negated } => {
                let player = whom(self, *who)
                    .and_then(|id| self.unit(id))
                    .is_some_and(|u| u.brain.is_none());
                player != *negated
            }
            Check::InRange {
                min_cm,
                max_cm,
                range_type,
                negated,
            } => {
                let inside = match (self.unit(source), self.unit(wearer)) {
                    (Some(a), Some(b)) => {
                        // 2: "to melee distance" measures as every range
                        // does, with the larger body's radius taken off
                        // (inferred). 1 and 3 measure between the centres. The
                        // sim keeps no ground target point, so 3 reads as the
                        // distance to the wearer's centre.
                        let d = if *range_type == 2 {
                            a.gap_cm(b)
                        } else {
                            crate::isqrt(crate::dist2(a.position, b.position)) as i32
                        };
                        min_cm.is_none_or(|m| d >= m) && max_cm.is_none_or(|m| d <= m)
                    }
                    _ => true,
                };
                inside != *negated
            }
            Check::PrimaryTarget { who, negated } => {
                let target = whom(self, *who);
                let is = target.is_some() && self.unit(source).and_then(|u| u.target) == target;
                is != *negated
            }
            Check::SpellHit { negated } => !*negated,
        }
    }

    /// The charges the running copy of `a` holds now.
    fn charges_of(&self, a: &Aura) -> u32 {
        self.auras
            .iter()
            .find(|x| x.def.id == a.def.id && x.target == a.target && x.source == a.source)
            .map_or(a.charges, |x| x.charges)
    }

    fn ticks_of(&self, a: &Aura) -> u32 {
        self.auras
            .iter()
            .find(|x| x.def.id == a.def.id && x.target == a.target && x.source == a.source)
            .map_or(a.ticks, |x| x.ticks)
    }

    fn perform(&mut self, a: &Aura, r: &Reaction, ctx: Ctx) {
        let alive = |id: EntityId| self.unit(id).is_some_and(|u| u.alive());
        match r.to {
            Whom::Wearer => self.perform_on(a, r, ctx, a.target),
            Whom::Source => self.perform_on(a, r, ctx, a.source),
            Whom::Other => {
                if let Some(to) = ctx.other {
                    self.perform_on(a, r, ctx, to);
                }
            }
            Whom::Companion => {
                if let Some(to) = self
                    .unit(a.target)
                    .and_then(|u| u.companion)
                    .filter(|c| alive(*c))
                {
                    self.perform_on(a, r, ctx, to);
                }
            }
            Whom::Master => {
                if let Some(to) = self
                    .unit(a.target)
                    .and_then(|u| u.master)
                    .filter(|m| alive(*m))
                {
                    self.perform_on(a, r, ctx, to);
                }
            }
            Whom::Group => {
                let mut targets = std::mem::take(&mut self.scratch.reaction_targets);
                targets.clear();
                targets.push(a.target);
                let party = self.unit(a.target).map_or(0, |u| u.party);
                if party != 0 {
                    for u in &self.units {
                        if u.id != a.target && u.party == party && u.alive() {
                            targets.push(u.id);
                        }
                    }
                }
                for &to in &targets {
                    self.perform_on(a, r, ctx, to);
                }
                targets.clear();
                if targets.capacity() >= self.scratch.reaction_targets.capacity() {
                    self.scratch.reaction_targets = targets;
                }
            }
        }
    }

    fn perform_on(&mut self, a: &Aura, r: &Reaction, ctx: Ctx, to: EntityId) {
        for d in &r.deeds {
            // The blow that kills is still damage taken, but the dead start
            // nothing new: only what waits for the death itself does.
            if matches!(d, Deed::Hook { .. } | Deed::Execute(_))
                && !matches!(r.on, On::PreDeath | On::Removed)
                && !self.unit(a.source).is_some_and(|u| u.alive())
            {
                continue;
            }
            if let Deed::When { checks, then } = d {
                let holds = checks
                    .iter()
                    .all(|c| self.eval_check(a.target, a.source, ctx, c, Some(a)));
                if holds {
                    let inner = Reaction {
                        on: r.on,
                        every: r.every,
                        checks: vec![],
                        to: r.to,
                        deeds: vec![(**then).clone()],
                    };
                    self.perform_on(a, &inner, ctx, to);
                }
                continue;
            }
            match d {
                // Whoever put the aura on does what it does: the player
                // whose passive procs, the caster whose debuff goes off.
                Deed::Apply(def) => self.apply_aura(a.source, to, def),
                Deed::RemoveSelf => {
                    let now = self.now;
                    for x in &mut self.auras {
                        if x.def.id == a.def.id
                            && x.target == a.target
                            && x.source == a.source
                            && x.ends > now
                        {
                            x.ends = now;
                            x.cut = true;
                        }
                    }
                    self.expire_now();
                }
                Deed::Remove(id) => self.remove_aura(to, *id),
                Deed::RemoveTagged(tags) => {
                    let ids: Vec<AbilityId> = self
                        .auras_on(to)
                        .filter(|x| x.def.tags.iter().any(|t| tags.contains(t)))
                        .map(|x| x.def.id)
                        .collect();
                    for id in ids {
                        self.remove_aura(to, id);
                    }
                }
                Deed::Charges { tags, n } if tags.is_empty() => self.add_charges(a, *n),
                Deed::Charges { tags, n } => {
                    let tagged: Vec<Aura> = self
                        .auras_on(to)
                        .filter(|x| x.def.tags.iter().any(|t| tags.contains(t)))
                        .cloned()
                        .collect();
                    for x in tagged {
                        self.add_charges(&x, *n);
                    }
                }
                Deed::Cooldown(ability, by) => self.move_cooldown(to, *ability, *by),
                Deed::Heal(per_mille) => {
                    let Some(u) = self.unit_mut(to) else { continue };
                    if !u.alive() {
                        continue;
                    }
                    let before = u.hp;
                    u.hp = (u.hp + u.max_hp * i64::from(*per_mille) / 1_000).min(u.max_hp);
                    let amount = u.hp - before;
                    self.events.push(Event::Healed {
                        by: a.source,
                        on: to,
                        ability: a.def.id,
                        amount,
                        critical: false,
                    });
                }
                Deed::Resource(amount) => {
                    if *amount > 0 && ctx.hit_nobody {
                        continue;
                    }
                    if let Some(u) = self.unit_mut(to) {
                        if *amount >= 0 {
                            u.gain_resource(*amount);
                        } else {
                            u.resource.spend(-*amount);
                        }
                    }
                }
                Deed::Damage(t) => {
                    // A strike its owner's aura makes goes at the other
                    // side of what happened, never at the owner.
                    let to = if to == a.source {
                        match ctx.other {
                            Some(o) if o != a.source => o,
                            _ => continue,
                        }
                    } else {
                        to
                    };
                    let inst = PeriodicInstance {
                        ability: a.def.id,
                        source: a.source,
                        target: to,
                        tick_amount: t.amount,
                        interval_ms: t.every,
                        next_tick: self.now,
                        ends: self.now + 1,
                        is_heal: false,
                        attack: t.attack,
                        damage_type: t.damage_type,
                        can_crit: t.can_crit,
                        lifesteal: t.lifesteal,
                        threat_multiplier: 100,
                    };
                    self.periodic_hit(inst);
                }
                Deed::ResetTimer => {
                    let now = self.now;
                    let more =
                        i64::from(self.meta(a.source, a.def.from, crate::aura::MetaStat::Duration));
                    let mut refreshed = None;
                    for x in &mut self.auras {
                        if x.def.id == a.def.id
                            && x.target == a.target
                            && x.source == a.source
                            && x.ends > now
                            && !x.def.permanent()
                        {
                            x.ends =
                                now + (x.def.duration as i64 + more).max(crate::TICK as i64) as u64;
                            refreshed = Some((x.stacks, x.ends));
                        }
                    }
                    if let Some((stacks, until)) = refreshed {
                        self.events.push(Event::AuraApplied {
                            who: a.target,
                            by: a.source,
                            aura: a.def.id,
                            stacks,
                            until,
                        });
                    }
                }
                Deed::Execute(ability) => {
                    // An attack goes at the other side of what happened, or
                    // at whom its user fights, never at the user.
                    let attack = self
                        .ability(*ability)
                        .is_some_and(|d| d.target_rule == TargetRule::Enemy);
                    if attack && ctx.hit_nobody {
                        continue;
                    }
                    let to = if attack && to == a.source {
                        let foe = ctx
                            .other
                            .filter(|o| *o != a.source)
                            .or_else(|| self.unit(a.source).and_then(|u| u.target));
                        match foe {
                            Some(foe) => foe,
                            None => continue,
                        }
                    } else {
                        to
                    };
                    self.execute(a.source, to, *ability);
                }
                Deed::StartCooldown { ability, ms, paced } => {
                    let now = self.now;
                    if let Some(idx) = self.ability_idx_mut(*ability)
                        && let Some(u) = self.unit_mut(to)
                    {
                        let pace = if *paced { u.pace } else { 100 };
                        u.caster.start_cooldown(idx as u32, now, *ms, pace);
                    }
                }
                Deed::SpendHealth { of_current, of_max } => {
                    if let Some(u) = self.unit_mut(to)
                        && u.alive()
                    {
                        let cost = u.hp * i64::from(*of_current) / 1_000
                            + u.max_hp * i64::from(*of_max) / 1_000;
                        u.hp = (u.hp - cost).max(1);
                    }
                }
                Deed::CancelCast => self.cancel_cast(to),
                Deed::CooldownShare(ability, per_mille) => {
                    self.move_cooldown_share(to, *ability, *per_mille)
                }
                Deed::AbilityCharges(ability, n) => self.add_ability_charges(to, *ability, *n),
                Deed::Recharge(ability, ms) => self.move_recharge(to, *ability, *ms),
                Deed::Extend { tags, ms } => {
                    let now = self.now;
                    let mut changed = vec![];
                    for x in &mut self.auras {
                        if x.target == to
                            && x.ends > now
                            && !x.def.permanent()
                            && x.def.tags.iter().any(|t| tags.contains(t))
                        {
                            x.ends = (x.ends as i64 + ms).max(now as i64) as u64;
                            changed.push((x.def.id, x.source, x.stacks, x.ends));
                        }
                    }
                    for (aura, by, stacks, until) in changed {
                        self.events.push(Event::AuraApplied {
                            who: to,
                            by,
                            aura,
                            stacks,
                            until,
                        });
                    }
                    self.expire_now();
                }
                Deed::Cleanse(kinds) => {
                    let now = self.now;
                    let ids: Vec<AbilityId> = self
                        .auras
                        .iter()
                        .filter(|x| {
                            x.target == to
                                && x.ends > now
                                && !x.def.positive
                                && (kinds.is_empty()
                                    || x.def.cleanse_kind.is_some_and(|k| kinds.contains(&k)))
                        })
                        .map(|x| x.def.id)
                        .collect();
                    for id in ids {
                        self.remove_aura(to, id);
                    }
                }
                Deed::Hook {
                    script,
                    event,
                    on_target,
                } => self.events.push(Event::Hook {
                    by: a.source,
                    on: to,
                    script: *script,
                    event: event.clone(),
                    on_target: *on_target,
                }),
                Deed::BreakCrowdControl => {
                    let now = self.now;
                    if let Some(u) = self.unit_mut(to) {
                        u.stunned_until = 0;
                        u.staggered_until = 0;
                        u.knocked_down_until = 0;
                        u.resolve = 0;
                        u.resolve_immune_until = 0;
                        u.resolve_grace_until = 0;
                    }
                    let ids: Vec<AbilityId> = self
                        .auras
                        .iter()
                        .filter(|x| x.target == to && x.ends > now && (x.def.stun || x.def.root))
                        .map(|x| x.def.id)
                        .collect();
                    for id in ids {
                        self.remove_aura(to, id);
                    }
                }
                Deed::When { .. } => {}
            }
        }
    }

    /// `by` uses `ability` on `on` at once, as an effect makes it
    /// (`ExecuteAbility`): no cost, no cooldown, no global cooldown.
    pub fn execute(&mut self, by: EntityId, on: EntityId, ability: AbilityId) {
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        let def = self.take_def_scratch(idx);
        // Its user did not aim it, so it carries no aim.
        self.land_with_ground(by, &def, Some(on), None, crate::ShotAim::default());
        self.restore_def_scratch(def);
    }

    /// `who`'s cast or channel stops (`AbilityCancel`).
    pub fn cancel_cast(&mut self, who: EntityId) {
        let now = self.now;
        let Some(u) = self.unit_mut(who) else { return };
        if let Some(swtor_prep::combat::CastEvent::Broken { ability, .. }) = u
            .caster
            .break_off(now, swtor_prep::combat::Break::Cancelled)
        {
            u.cast_origin = None;
            u.cast_ground = None;
            u.cast_pushed_ms = 0;
            let id = self.abilities[ability as usize].id;
            self.events.push(Event::CastBroken {
                by: who,
                ability: id,
            });
        }
    }

    /// Moves `who`'s cooldown on `ability` on by a share of what is left,
    /// per mille (-1000 finishes it).
    pub fn move_cooldown_share(&mut self, who: EntityId, ability: AbilityId, per_mille: i32) {
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        let now = self.now;
        let Some(u) = self.unit_mut(who) else { return };
        for (a, ready) in &mut u.caster.cooldowns {
            if *a as usize == idx && *ready > now {
                let left = (*ready - now) as i64;
                *ready =
                    (*ready as i64 + left * i64::from(per_mille) / 1_000).max(now as i64) as u64;
            }
        }
    }

    /// Adds `n` charges (or spends them) to the running copy of `a`, up to
    /// its limit; at none left it comes off, unless it keeps at zero.
    fn add_charges(&mut self, a: &Aura, n: i32) {
        let now = self.now;
        let Some(i) = self.auras.iter().position(|x| {
            x.def.id == a.def.id && x.target == a.target && x.source == a.source && x.ends > now
        }) else {
            return;
        };
        let x = &mut self.auras[i];
        let max = x
            .def
            .charges
            .map_or(u32::MAX, |(_, m)| if m == 0 { u32::MAX } else { m });
        let before = x.charges;
        x.charges = (i64::from(x.charges) + i64::from(n)).clamp(0, i64::from(max)) as u32;
        let after = x.charges;
        let gone = after == 0 && !x.def.persist_at_zero && before > 0;
        if gone {
            x.ends = now;
            x.cut = true;
        }
        let copy = x.clone();
        if after != before {
            self.events.push(Event::AuraApplied {
                who: copy.target,
                by: copy.source,
                aura: copy.def.id,
                stacks: copy.stacks,
                until: copy.ends,
            });
            let on = if after > before {
                On::ChargesUp
            } else {
                On::ChargesDown
            };
            self.react_aura(&copy, on, Ctx::default());
        }
        if gone {
            self.expire_now();
        }
    }

    /// Moves `who`'s cooldown on `ability` on by `by` ms (negative brings it
    /// nearer), or finishes it (`None`).
    pub fn move_cooldown(&mut self, who: EntityId, ability: AbilityId, by: Option<i64>) {
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        // An ability holding several charges cools down by recharging them:
        // its next charge comes sooner (at once when finished).
        if self.abilities[idx].charges.is_some_and(|c| c.1 > 1) {
            let now = self.now;
            if let Some(u) = self.unit_mut(who)
                && let Some(e) = u.charges.iter_mut().find(|(a, _, _)| *a as usize == idx)
                && e.2 > 0
            {
                e.2 = match by {
                    None => now,
                    Some(ms) => (e.2 as i64 + ms).max(now as i64) as u64,
                };
            }
            return;
        }
        let now = self.now;
        let Some(u) = self.unit_mut(who) else { return };
        for (a, ready) in &mut u.caster.cooldowns {
            if *a as usize == idx && *ready > now {
                *ready = match by {
                    None => now,
                    Some(ms) => (*ready as i64 + ms).max(now as i64) as u64,
                };
            }
        }
    }

    /// A hit `by` landed on `on`: their auras' reactions to it.
    pub(crate) fn after_hit(
        &mut self,
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        amount: i64,
        critical: bool,
    ) {
        if amount <= 0 || by == on {
            return;
        }
        let ctx = |other| Ctx {
            other: Some(other),
            ability: Some(ability),
            critical,
            refresh: false,
            hit_nobody: false,
        };
        // A shot can land after its shooter fell, and then nothing of theirs
        // answers it.
        let by_lives = self.unit(by).is_some_and(|u| u.alive());
        if by_lives {
            self.react(by, On::DamageDealt, ctx(on));
        }
        self.react(on, On::DamageTaken, ctx(by));
        if by_lives && !self.unit(on).is_some_and(|u| u.alive()) {
            self.react(by, On::Kill, ctx(on));
        }
    }

    /// The center a ground-targeted ability points at: its aimed point,
    /// else its target's or its user's position; `None` for other abilities.
    pub(crate) fn ground_center_of(
        &self,
        by: EntityId,
        def: &AbilityDef,
        target: Option<EntityId>,
        ground_cm: Option<[i32; 3]>,
    ) -> Option<[i32; 3]> {
        let ground = matches!(
            def.target_rule,
            TargetRule::GroundAoE | TargetRule::PersistentGround
        ) || matches!(def.aoe, AoE::GroundCircle { .. });
        if !ground {
            return None;
        }
        ground_cm
            .or_else(|| target.and_then(|t| self.unit(t)).map(|u| u.position))
            .or_else(|| self.unit(by).map(|u| u.position))
    }

    /// An ability's own deeds as it lands (`AbilityDef::deeds`): `by` used
    /// it on `on`.
    pub(crate) fn run_deeds(
        &mut self,
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        deeds: &[(Whom, Deed)],
    ) {
        let now = self.now;
        let a = Aura {
            def: crate::aura::AuraDef::new(ability, 0),
            source: by,
            target: on,
            stacks: 1,
            started: now,
            ends: now,
            next_tick: now,
            absorb_left: 0,
            health_added: 0,
            charges: 0,
            ticks: 0,
            cut: true,
        };
        let ctx = Ctx {
            other: Some(on),
            ability: Some(ability),
            critical: false,
            refresh: false,
            hit_nobody: false,
        };
        for (whom, deed) in deeds {
            let r = Reaction {
                on: On::Removed,
                every: 0,
                checks: vec![],
                to: *whom,
                deeds: vec![deed.clone()],
            };
            self.perform(&a, &r, ctx);
        }
    }

    /// `on` avoided `by`'s attack: its auras' reactions to that.
    pub(crate) fn after_avoided(&mut self, by: EntityId, on: EntityId, ability: AbilityId) {
        self.react(
            on,
            On::Avoided,
            Ctx {
                other: Some(by),
                ability: Some(ability),
                critical: false,
                refresh: false,
                hit_nobody: false,
            },
        );
    }

    /// A heal `by` gave `on`: their auras' reactions to it.
    pub(crate) fn after_heal(
        &mut self,
        by: EntityId,
        on: EntityId,
        ability: AbilityId,
        amount: i64,
        critical: bool,
    ) {
        if amount <= 0 {
            return;
        }
        let ctx = |other| Ctx {
            other: Some(other),
            ability: Some(ability),
            critical,
            refresh: false,
            hit_nobody: false,
        };
        if self.unit(by).is_some_and(|u| u.alive()) {
            self.react(by, On::HealingDealt, ctx(on));
        }
        self.react(on, On::HealingTaken, ctx(by));
    }
}
