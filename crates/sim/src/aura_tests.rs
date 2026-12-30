//! Buffs and debuffs from effect records (`aura`).

use super::*;
use crate::aura::{Absorb, AuraDef, AuraTick, AuraUse, CleanseKind, Stat, resolve_bar};
use crate::resolve::Stats;
use play::rotation::ability;

const ME: EntityId = EntityId(1);
const FOE: EntityId = EntityId(2);

/// Two units with certain outcomes (no defence, no criticals, no armour),
/// and abilities that leave the given auras.
fn world(abilities: Vec<AbilityDef>) -> World {
    let mut w = World::default();
    let mut me = Unit::new(ME, 100_000, [0, 0, 0], false);
    me.target = Some(FOE);
    let mut foe = Unit::new(FOE, 100_000, [0, 300, 0], true);
    foe.target = Some(ME);
    w.units = vec![me, foe];
    for u in &mut w.units {
        u.stats = Stats {
            defence: 0,
            crit: 0,
            armour: 0,
            resist: 0,
            shield: 0,
            ..Stats::PLAYER
        };
    }
    w.abilities = abilities;
    w
}

fn strike(name: &str, damage: Centi, auras: Vec<AuraUse>) -> AbilityDef {
    let mut d = AbilityDef::instant(ability(name), damage, 400);
    d.on_gcd = false;
    d.auras = auras;
    d
}

fn on_target(aura: AuraDef) -> AuraUse {
    AuraUse {
        aura,
        on_self: false,
        whom: None,
    }
}

fn on_self(aura: AuraDef) -> AuraUse {
    AuraUse {
        aura,
        on_self: true,
        whom: None,
    }
}

fn use_(w: &mut World, who: EntityId, a: &str) -> Vec<Event> {
    w.step(&[(
        who,
        Intent::Use {
            ability: ability(a),
            aim: Aim::None,
        },
    )]);
    w.events.clone()
}

fn run(w: &mut World, ms: Ms) -> Vec<Event> {
    let mut out = vec![];
    for _ in 0..ms / TICK {
        w.step(&[]);
        out.extend(w.events.iter().cloned());
    }
    out
}

fn hp(w: &World, who: EntityId) -> Centi {
    w.unit(who).unwrap().hp
}

#[test]
fn a_debuff_lands_with_its_strike_and_runs_out() {
    let mut trauma = AuraDef::new(ability("t.trauma"), 6_000);
    trauma.positive = false;
    trauma.stats = vec![(Stat::HealingTaken, -200)];
    let mut w = world(vec![strike("t.slash", 1_000, vec![on_target(trauma)])]);
    let events = use_(&mut w, ME, "t.slash");
    assert!(events.iter().any(|e| matches!(e,
        Event::AuraApplied { who, aura, stacks: 1, .. } if *who == FOE && *aura == ability("t.trauma"))));
    assert_eq!(w.aura_stat(FOE, Stat::HealingTaken), -200);
    // Healing on the wearer is 20% less while it lasts.
    assert_eq!(w.aura_scaled_heal(ME, FOE, 10_000), 8_000);
    let later = run(&mut w, 6_000);
    assert!(later.iter().any(|e| matches!(e,
        Event::AuraRemoved { who, aura } if *who == FOE && *aura == ability("t.trauma"))));
    assert_eq!(w.aura_stat(FOE, Stat::HealingTaken), 0);
}

#[test]
fn a_reapplied_aura_refreshes_and_stacks_up_to_its_limit() {
    let mut sunder = AuraDef::new(ability("t.sunder"), 10_000);
    sunder.max_stacks = 2;
    sunder.stats = vec![(Stat::DamageTaken, 100)];
    let mut w = world(vec![strike("t.hit", 0, vec![on_target(sunder)])]);
    for _ in 0..3 {
        use_(&mut w, ME, "t.hit");
        run(&mut w, 1_000);
    }
    let a: Vec<_> = w.auras_on(FOE).collect();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].stacks, 2);
    assert_eq!(w.aura_stat(FOE, Stat::DamageTaken), 200);
    // Damage taken +20%.
    assert_eq!(
        w.aura_scaled_damage(ME, FOE, 1_000, Attack::Melee, DamageType::Kinetic),
        1_200
    );
}

#[test]
fn aura_stack_by_caster_and_tag() {
    let target = FOE;
    let other = EntityId(3);
    // By caster: each caster keeps its own stacks.
    let mut per_caster = AuraDef::new(ability("t.mark"), 10_000);
    per_caster.max_stacks = 3;
    per_caster.stacking.by_caster = true;
    let mut w = world(vec![]);
    w.units.push(Unit::new(other, 100_000, [100, 0, 0], false));
    w.apply_aura(ME, target, &per_caster);
    w.apply_aura(ME, target, &per_caster);
    w.apply_aura(other, target, &per_caster);
    let a: Vec<_> = w
        .auras_on(target)
        .filter(|a| a.def.id == ability("t.mark"))
        .collect();
    assert_eq!(a.len(), 2);
    assert_eq!(a.iter().find(|x| x.source == ME).unwrap().stacks, 2);
    assert_eq!(a.iter().find(|x| x.source == other).unwrap().stacks, 1);

    // Without by caster, all casters share one aura and its stacks.
    let mut shared = AuraDef::new(ability("t.sharedmark"), 10_000);
    shared.max_stacks = 2;
    let mut w2 = world(vec![]);
    w2.units.push(Unit::new(other, 100_000, [100, 0, 0], false));
    w2.apply_aura(ME, target, &shared);
    w2.apply_aura(ME, target, &shared);
    w2.apply_aura(other, target, &shared);
    let s: Vec<_> = w2
        .auras_on(target)
        .filter(|a| a.def.id == ability("t.sharedmark"))
        .collect();
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].stacks, 2);

    // By tag: two auras carrying the tag share one stack pool.
    let tag_aura = |name: &str| {
        let mut a = AuraDef::new(ability(name), 10_000);
        a.max_stacks = 2;
        a.tags = vec![77];
        a.stacking.by_tag = true;
        a.stacking.tags = vec![77];
        a
    };
    let a1 = tag_aura("t.tag_one");
    let a2 = tag_aura("t.tag_two");
    let mut w3 = world(vec![]);
    w3.apply_aura(ME, target, &a1);
    w3.apply_aura(ME, target, &a2);
    w3.apply_aura(ME, target, &a1);
    let total: u32 = w3.auras_on(target).map(|a| a.stacks).sum();
    assert_eq!(total, 2);

    // Multi-target: stacks on one wearer count toward the limit on another.
    let mut multi = AuraDef::new(ability("t.multi"), 10_000);
    multi.max_stacks = 2;
    multi.stacking.multi_target = true;
    let mut w4 = world(vec![]);
    w4.units.push(Unit::new(other, 100_000, [100, 0, 0], false));
    w4.apply_aura(ME, target, &multi);
    w4.apply_aura(ME, other, &multi);
    w4.apply_aura(ME, other, &multi);
    let total: u32 = w4.auras_on(target).map(|a| a.stacks).sum::<u32>()
        + w4.auras_on(other).map(|a| a.stacks).sum::<u32>();
    assert_eq!(total, 2);
}

#[test]
fn aura_stack_by_tag_and_multi_target_caps_new_applications() {
    let target = FOE;
    let other = EntityId(3);
    let third = EntityId(4);

    // By tag with cap 2: a third distinct ability sharing the tag cannot push
    // total stacks past 2.
    let tag_aura = |name: &str| {
        let mut a = AuraDef::new(ability(name), 10_000);
        a.max_stacks = 2;
        a.tags = vec![99];
        a.stacking.by_tag = true;
        a.stacking.tags = vec![99];
        a
    };
    let mut w = world(vec![]);
    w.apply_aura(ME, target, &tag_aura("t.tag_a"));
    w.apply_aura(ME, target, &tag_aura("t.tag_b"));
    w.apply_aura(ME, target, &tag_aura("t.tag_c"));
    let total: u32 = w.auras_on(target).map(|a| a.stacks).sum();
    assert_eq!(total, 2, "distinct tagged aura must not exceed by_tag cap");
    assert!(
        !w.auras_on(target).any(|a| a.def.id == ability("t.tag_c")),
        "capped third tagged aura should not be added"
    );

    // Multi-target with cap 2: applying to a third target evicts the oldest
    // target's instance so total stacks across all targets remain 2.
    let mut multi = AuraDef::new(ability("t.multi_cap"), 10_000);
    multi.max_stacks = 2;
    multi.stacking.multi_target = true;
    let mut w2 = world(vec![]);
    w2.units.push(Unit::new(other, 100_000, [100, 0, 0], false));
    w2.units.push(Unit::new(third, 100_000, [200, 0, 0], false));
    w2.apply_aura(ME, target, &multi);
    w2.now += 100;
    w2.apply_aura(ME, other, &multi);
    w2.now += 100;
    w2.apply_aura(ME, third, &multi);
    let active_targets: Vec<EntityId> = w2
        .auras
        .iter()
        .filter(|a| a.def.id == ability("t.multi_cap") && a.ends > w2.now)
        .map(|a| a.target)
        .collect();
    assert_eq!(active_targets.len(), 2, "multi_target cap holds at 2");
    assert!(!active_targets.contains(&target), "oldest target evicted");
    assert!(active_targets.contains(&other));
    assert!(active_targets.contains(&third));
}

#[test]
fn alacrity_scales_ticking_aura_unless_ignore_alacrity_is_set() {
    let mut dot = AuraDef::new(ability("t.dot_paced"), 6_000);
    dot.tick = Some(AuraTick {
        every: 2_000,
        amount: 1_000,
        heal: false,
        attack: Attack::Force,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 0,
    });

    let mut frozen = dot.clone();
    frozen.id = ability("t.dot_frozen");
    frozen.from = frozen.id;
    frozen.ignore_alacrity = true;

    let mut w = world(vec![]);
    w.unit_mut(ME).unwrap().pace = 125; // +25% alacrity -> 0.8x time
    w.apply_aura(ME, FOE, &dot);
    w.apply_aura(ME, FOE, &frozen);

    let paced_aura = w
        .auras_on(FOE)
        .find(|a| a.def.id == ability("t.dot_paced"))
        .expect("paced dot applied");
    assert_eq!(paced_aura.ends - paced_aura.started, 4_800);
    assert_eq!(paced_aura.def.tick.unwrap().every, 1_600);

    let frozen_aura = w
        .auras_on(FOE)
        .find(|a| a.def.id == ability("t.dot_frozen"))
        .expect("frozen dot applied");
    assert_eq!(frozen_aura.ends - frozen_aura.started, 6_000);
    assert_eq!(frozen_aura.def.tick.unwrap().every, 2_000);
}

#[test]
fn runtime_enemy_and_friend_conditions_gate_aura_application() {
    let ally = EntityId(3);
    let mut w = world(vec![]);
    w.units.push(Unit::new(ally, 100_000, [100, 0, 0], false));

    let mut enemy_only = AuraDef::new(ability("t.enemy_only"), 5_000);
    enemy_only.runtime = vec![Check::Enemy(true)];
    let mut friend_only = AuraDef::new(ability("t.friend_only"), 5_000);
    friend_only.runtime = vec![Check::Enemy(false)];

    w.apply_aura(ME, FOE, &enemy_only);
    w.apply_aura(ME, ally, &enemy_only);
    w.apply_aura(ME, ME, &enemy_only);
    assert!(w.auras_on(FOE).any(|a| a.def.id == ability("t.enemy_only")));
    assert!(
        !w.auras_on(ally)
            .any(|a| a.def.id == ability("t.enemy_only"))
    );
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.enemy_only")));

    w.apply_aura(ME, FOE, &friend_only);
    w.apply_aura(ME, ally, &friend_only);
    w.apply_aura(ME, ME, &friend_only);
    assert!(
        !w.auras_on(FOE)
            .any(|a| a.def.id == ability("t.friend_only"))
    );
    assert!(
        w.auras_on(ally)
            .any(|a| a.def.id == ability("t.friend_only"))
    );
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.friend_only")));
}

#[test]
fn pacify_blocks_weapon_attacks_but_allows_force_and_tech() {
    let mut melee = strike("t.melee", 500, vec![]);
    melee.attack = Attack::Melee;
    let mut ranged = strike("t.ranged", 500, vec![]);
    ranged.attack = Attack::Ranged;
    let mut force = strike("t.force", 500, vec![]);
    force.attack = Attack::Force;

    let mut w = world(vec![melee, ranged, force]);
    let mut pacify = AuraDef::new(ability("t.pacify"), 4_000);
    pacify.pacify = true;
    pacify.positive = false;
    w.apply_aura(FOE, ME, &pacify);

    assert_eq!(
        w.check(ME, ability("t.melee"), Some(FOE)),
        Err(Refusal::Silenced)
    );
    assert_eq!(
        w.check(ME, ability("t.ranged"), Some(FOE)),
        Err(Refusal::Silenced)
    );
    assert_eq!(w.check(ME, ability("t.force"), Some(FOE)), Ok(()));
}

#[test]
fn ability_lockout_aura_locks_matching_abilities_and_tags() {
    let mut a1 = strike("t.locked_id", 500, vec![]);
    a1.attack = Attack::Force;
    let mut a2 = strike("t.locked_tag", 500, vec![]);
    a2.tags = vec![555];
    let mut a3 = strike("t.free", 500, vec![]);
    a3.tags = vec![777];

    let mut w = world(vec![a1, a2, a3]);
    let mut lock = AuraDef::new(ability("t.lockout"), 4_000);
    lock.lockout_abilities = vec![ability("t.locked_id")];
    lock.lockout_tags = vec![555];
    lock.positive = false;
    w.apply_aura(FOE, ME, &lock);

    assert_eq!(
        w.check(ME, ability("t.locked_id"), Some(FOE)),
        Err(Refusal::Locked)
    );
    assert_eq!(
        w.check(ME, ability("t.locked_tag"), Some(FOE)),
        Err(Refusal::Locked)
    );
    assert_eq!(w.check(ME, ability("t.free"), Some(FOE)), Ok(()));
}

#[test]
fn armour_modifier_aura_scales_rating_before_reduction() {
    let mut w = world(vec![]);
    let base_dr = crate::resolve::armour_reduction(10_000, 75);
    {
        let u = w.unit_mut(ME).unwrap();
        u.level = 75;
        u.armour_rating = 10_000;
        u.stats.armour = base_dr;
    }

    let mut soresu = AuraDef::new(ability("t.soresu"), 10_000);
    soresu.stats = vec![(Stat::Armour, 600)]; // +60% armor rating
    w.apply_aura(ME, ME, &soresu);

    let eff = w.effective_stats(ME, Attack::Melee);
    let expected = crate::resolve::scaled_armour_reduction(base_dr, 10_000, 75, 600);
    assert_eq!(eff.armour, expected);
}

#[test]
fn sprint_aura_boosts_speed_out_of_combat_suspends_in_combat_and_cancels_rest() {
    let mut rest = AbilityDef::instant(ability("t.rest"), 0, 0);
    rest.regen = 80;
    rest.activation = Some(swtor_prep::combat::Activation::Channel {
        ms: 6_000,
        interval: 1_000,
        ticks: 6,
        at_once: false,
    });
    let mut w = world(vec![rest]);
    w.unit_mut(FOE).unwrap().target = None;
    w.unit_mut(ME).unwrap().hp = 50_000;
    w.unit_mut(ME).unwrap().speed = crate::BASE_RUN_SPEED;
    w.apply_aura(ME, ME, &crate::aura::sprint_aura(135));

    // Out of combat: Sprint grants +35% speed, and class rest channel starts.
    assert_eq!(w.speed_of(ME), crate::BASE_RUN_SPEED * 135 / 100);
    use_(&mut w, ME, "t.rest");
    assert!(w.unit(ME).unwrap().caster.activating.is_some());

    // Entering combat suspends Sprint speed bonus and cancels the rest channel.
    w.unit_mut(FOE).unwrap().target = Some(ME);
    w.step(&[]);
    assert!(w.in_combat(ME));
    assert_eq!(w.speed_of(ME), crate::BASE_RUN_SPEED);
    assert!(w.unit(ME).unwrap().caster.activating.is_none());
    assert!(
        w.auras_on(ME)
            .any(|a| a.def.id == ability("abl.player.sprint")),
        "Sprint aura stays on the buff bar while suspended in combat"
    );

    // Leaving combat resumes Sprint speed bonus automatically.
    w.unit_mut(FOE).unwrap().target = None;
    w.step(&[]);
    assert!(!w.in_combat(ME));
    assert_eq!(w.speed_of(ME), crate::BASE_RUN_SPEED * 135 / 100);
}

#[test]
fn cleanse_by_debuff_category() {
    let mut phys = AuraDef::new(ability("t.phys"), 10_000);
    phys.positive = false;
    phys.cleanse_kind = Some(CleanseKind::Physical);
    let mut force = AuraDef::new(ability("t.force"), 10_000);
    force.positive = false;
    force.cleanse_kind = Some(CleanseKind::Force);
    let mut mental = AuraDef::new(ability("t.mental"), 10_000);
    mental.positive = false;
    mental.cleanse_kind = Some(CleanseKind::Mental);
    let mut w = world(vec![]);
    w.apply_aura(ME, FOE, &phys);
    w.apply_aura(ME, FOE, &force);
    w.apply_aura(ME, FOE, &mental);
    let mut cleanse = AbilityDef::instant(ability("t.cleanse"), 0, 0);
    cleanse.deeds = vec![(
        Whom::Wearer,
        Deed::Cleanse(vec![CleanseKind::Physical, CleanseKind::Mental]),
    )];
    w.abilities.push(cleanse);
    use_(&mut w, ME, "t.cleanse");
    let left: Vec<_> = w.auras_on(FOE).map(|a| a.def.id).collect();
    assert!(!left.contains(&ability("t.phys")), "physical cleansed");
    assert!(!left.contains(&ability("t.mental")), "mental cleansed");
    assert!(left.contains(&ability("t.force")), "force kept: {left:?}");
}

#[test]
fn cc_breaker_clears_stun_while_stunned() {
    let mut breaker = AbilityDef::instant(ability("t.breaker"), 0, 0);
    breaker.on_gcd = false;
    breaker.flags.useable_while_stunned = true;
    breaker.deeds = vec![(Whom::Source, Deed::BreakCrowdControl)];
    let mut stun = AuraDef::new(ability("t.stun"), 5_000);
    stun.stun = true;
    stun.positive = false;
    let mut w = world(vec![breaker]);
    w.apply_aura(FOE, ME, &stun);
    assert!(w.unit(ME).unwrap().staggered(w.now));
    let ev = use_(&mut w, ME, "t.breaker");
    assert!(
        ev.iter()
            .any(|e| matches!(e, Event::Used { ability: id, .. } if *id == ability("t.breaker"))),
        "breaker used while stunned: {ev:?}"
    );
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.stun")));
}

#[test]
fn a_root_holds_still_but_lets_it_act_and_a_slow_cuts_speed() {
    let mut root = AuraDef::new(ability("t.root"), 2_000);
    root.root = true;
    let mut slow = AuraDef::new(ability("t.slow"), 4_000);
    slow.slow = Some(50);
    let mut w = world(vec![
        strike("t.leap", 0, vec![on_target(root), on_target(slow)]),
        strike("t.poke", 100, vec![]),
    ]);
    use_(&mut w, ME, "t.leap");
    let at = w.unit(FOE).unwrap().position;
    w.step(&[(FOE, Intent::Move { x: 1.0, y: 0.0 })]);
    assert_eq!(w.unit(FOE).unwrap().position, at, "rooted");
    // Rooted, it can still act.
    assert!(w.check(FOE, ability("t.poke"), Some(ME)).is_ok());
    run(&mut w, 2_000);
    let speed = w.unit(FOE).unwrap().speed;
    assert_eq!(w.speed_of(FOE), speed / 2, "slowed after the root ends");
    w.step(&[(FOE, Intent::Move { x: 1.0, y: 0.0 })]);
    assert_eq!(w.unit(FOE).unwrap().position[0], at[0] + speed / 2);
}

#[test]
fn stuns_fill_resolve_and_a_full_bar_turns_the_next_one_away() {
    let mut stun = AuraDef::new(ability("t.stasis"), 4_000);
    stun.stun = true;
    stun.positive = false;
    let mut w = world(vec![strike("t.stasis_use", 0, vec![on_target(stun)])]);
    // The foe stuns the player (players carry resolve): a 4 s stun fills
    // 800 of 1000.
    let events = use_(&mut w, FOE, "t.stasis_use");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Stunned { who, .. } if *who == ME))
    );
    assert!(w.unit(ME).unwrap().staggered(w.now));
    assert_eq!(w.unit(ME).unwrap().resolve, 800);
    run(&mut w, 6_000);
    // It drains while free and not full; the second stun still holds, and
    // fills it.
    let after_one = w.unit(ME).unwrap().resolve;
    assert!(after_one < 800 && after_one > 300, "{after_one}");
    let events = use_(&mut w, FOE, "t.stasis_use");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Stunned { who, .. } if *who == ME))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ResolveFull { who, .. } if *who == ME))
    );
    run(&mut w, 4_000);
    // Immune now: the next stun does not land.
    let events = use_(&mut w, FOE, "t.stasis_use");
    assert!(!events.iter().any(|e| matches!(e, Event::Stunned { .. })));
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    // Immunity runs out and the bar empties after the white bar drains.
    run(&mut w, 30_000);
    assert_eq!(w.unit(ME).unwrap().resolve, 0);
    assert!(!w.resolve_immune(ME));
}

#[test]
fn resolve_grace_and_drain_rates() {
    let mut w = world(vec![]);
    // Before full, the bar drains at 25 points a second.
    w.units[0].resolve = 500;
    run(&mut w, 2_000);
    assert_eq!(w.unit(ME).unwrap().resolve, 450);
    // A full bar holds for a 5 s grace, then its white bar drains at
    // 100 points a second.
    w.units[0].resolve = 0;
    w.units[0].resolve_immune_until = 0;
    w.units[0].resolve_grace_until = 0;
    w.units[0].resolve_carry = 0;
    w.fill_resolve_points(ME, resolve_bar::FULL);
    assert!(w.resolve_immune(ME));
    run(&mut w, 4_000);
    assert_eq!(w.unit(ME).unwrap().resolve, resolve_bar::FULL);
    run(&mut w, 2_000);
    let after_grace = w.unit(ME).unwrap().resolve;
    assert!(
        after_grace < resolve_bar::FULL,
        "white bar drains after the grace"
    );
    run(&mut w, 2_000);
    assert_eq!(after_grace - w.unit(ME).unwrap().resolve, 200);
    // Overflow past full extends the white bar.
    w.units[0].resolve = 0;
    w.units[0].resolve_immune_until = 0;
    w.units[0].resolve_grace_until = 0;
    w.units[0].resolve_carry = 0;
    w.fill_resolve_points(ME, resolve_bar::FULL + 500);
    assert_eq!(
        w.unit(ME).unwrap().resolve_grace_until,
        w.now + resolve_bar::GRACE_MS + 5_000
    );
}

#[test]
fn root_under_white_bar_becomes_a_slow() {
    let mut root = AuraDef::new(ability("t.root"), 4_000);
    root.root = true;
    root.positive = false;
    let mut w = world(vec![]);
    w.fill_resolve_points(ME, resolve_bar::FULL);
    w.apply_aura(FOE, ME, &root);
    assert!(!w.rooted(ME), "a full white bar softens the root");
    assert_eq!(w.aura_slow(ME), Some(resolve_bar::ROOT_SLOW_PERCENT));
}

#[test]
fn knockback_grants_resolve_and_knockdown_lands() {
    use crate::aura::Knockdown;
    let mut push = AuraDef::new(ability("t.push"), 2_000);
    push.knockback = 400;
    push.knockdown = Knockdown::Immediately;
    let mut w = world(vec![strike("t.push_use", 0, vec![on_target(push.clone())])]);
    let events = use_(&mut w, ME, "t.push_use");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::KnockedDown { who, .. } if *who == FOE))
    );
    assert!(w.unit(FOE).unwrap().staggered(w.now));
    assert_eq!(
        w.unit(FOE).unwrap().resolve,
        resolve_bar::KNOCKBACK_RESOLVE + resolve_bar::PER_MEZZ_SECOND * 2
    );
    // Boss immunity blocks the throw and the knockdown.
    let mut w = world(vec![strike("t.push_use", 0, vec![on_target(push)])]);
    w.units[1].staggerable = false;
    let events = use_(&mut w, ME, "t.push_use");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::KnockedDown { .. }))
    );
    assert_eq!(w.unit(FOE).unwrap().position, [0, 300, 0]);
    assert_eq!(w.unit(FOE).unwrap().resolve, 0);
}

#[test]
fn a_unit_immune_to_knockback_stays_put_but_can_be_stunned() {
    use crate::aura::Knockdown;
    let mut push = AuraDef::new(ability("t.push"), 2_000);
    push.knockback = 400;
    push.knockdown = Knockdown::Immediately;
    let mut hold = AuraDef::new(ability("t.hold"), 2_000);
    hold.stun = true;
    let mut w = world(vec![
        strike("t.push_use", 0, vec![on_target(push)]),
        strike("t.hold_use", 0, vec![on_target(hold)]),
    ]);
    w.units[1].knockback_immune = true;
    let events = use_(&mut w, ME, "t.push_use");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::KnockedDown { .. }))
    );
    let foe = w.unit(FOE).unwrap();
    assert!(foe.leaping.is_none());
    assert_eq!((foe.position, foe.resolve), ([0, 300, 0], 0));
    use_(&mut w, ME, "t.hold_use");
    assert!(w.unit(FOE).unwrap().staggered(w.now));
}

/// A fight with an enemy that surrenders, one step in.
fn surrender_fight() -> World {
    let mut pose = AuraDef::new(ability("t.surrender"), crate::aura::PERMANENT);
    pose.hidden = true;
    let mut w = world(vec![strike("t.surrender", 0, vec![on_self(pose)])]);
    w.units[1].combat_end_ability = Some(ability("t.surrender"));
    w.step(&[]);
    assert!(w.unit(FOE).unwrap().in_combat);
    w
}

fn surrendered(w: &World) -> bool {
    let used = w.events.iter().any(|e| {
        matches!(e, Event::Used { by, ability: a, .. } if *by == FOE && *a == ability("t.surrender"))
    });
    let held = w.auras_on(FOE).any(|a| a.def.id == ability("t.surrender"));
    assert_eq!(used, held);
    used
}

#[test]
fn an_enemy_made_peaceful_uses_its_combat_end_ability() {
    let mut w = surrender_fight();
    let foe = w.unit_mut(FOE).unwrap();
    foe.hostile = false;
    foe.alignment = Alignment::FriendlyPop;
    w.step(&[]);
    assert!(w.events.contains(&Event::LeftCombat { who: FOE }));
    assert!(surrendered(&w));
}

#[test]
fn an_enemy_that_only_loses_its_target_does_not_surrender() {
    // The player lets go of the enemy, which is still hostile.
    let mut w = surrender_fight();
    w.unit_mut(ME).unwrap().target = None;
    w.step(&[]);
    assert!(w.events.contains(&Event::LeftCombat { who: FOE }));
    assert!(!surrendered(&w));
    // The enemy beat the player.
    let mut w = surrender_fight();
    w.unit_mut(ME).unwrap().hp = 0;
    w.step(&[]);
    assert!(!surrendered(&w));
}

#[test]
fn an_absorb_takes_its_amount_then_comes_off() {
    let mut bubble = AuraDef::new(ability("t.bubble"), 30_000);
    bubble.absorb = Some(Absorb {
        amount: 1_500,
        cut: 1_000,
        force_tech: false,
    });
    let mut w = world(vec![
        strike("t.shield", 0, vec![on_self(bubble)]),
        strike("t.hit", 1_000, vec![]),
    ]);
    use_(&mut w, ME, "t.shield");
    let before = hp(&w, ME);
    use_(&mut w, FOE, "t.hit");
    assert_eq!(hp(&w, ME), before, "all absorbed");
    let events = use_(&mut w, FOE, "t.hit");
    assert_eq!(hp(&w, ME), before - 500, "500 left in the shield");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AuraRemoved { who, .. } if *who == ME))
    );
}

#[test]
fn a_ward_cuts_force_damage_only() {
    let mut ward = AuraDef::new(ability("t.ward"), 12_000);
    ward.stats = vec![(Stat::Defence(Attack::Melee), 500)];
    ward.absorb = Some(Absorb {
        amount: 0,
        cut: 250,
        force_tech: true,
    });
    let mut zap = strike("t.zap", 1_000, vec![]);
    zap.attack = Attack::Force;
    let mut w = world(vec![strike("t.ward_use", 0, vec![on_self(ward)]), zap]);
    use_(&mut w, ME, "t.ward_use");
    assert_eq!(w.effective_stats(ME, Attack::Melee).defence, 500);
    let before = hp(&w, ME);
    use_(&mut w, FOE, "t.zap");
    assert_eq!(hp(&w, ME), before - 750);
}

#[test]
fn a_dot_ticks_on_its_rate_with_its_stacks() {
    let mut bleed = AuraDef::new(ability("t.bleed"), 6_000);
    bleed.positive = false;
    bleed.tick = Some(AuraTick {
        every: 2_000,
        amount: 300,
        heal: false,
        attack: Attack::Melee,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 0,
    });
    let mut w = world(vec![strike("t.cut", 0, vec![on_target(bleed)])]);
    use_(&mut w, ME, "t.cut");
    let before = hp(&w, FOE);
    let events = run(&mut w, 6_100);
    let ticks = events
        .iter()
        .filter(|e| matches!(e, Event::Hit { ability, .. } if *ability == ability_id("t.bleed")))
        .count();
    assert_eq!(ticks, 3);
    assert_eq!(hp(&w, FOE), before - 900);
}

#[test]
fn a_tick_heals_a_share_of_maximum_health() {
    let mut regen = AuraDef::new(ability("t.barrier"), 3_000);
    regen.tick = Some(AuraTick {
        every: 1_000,
        amount: 0,
        heal: true,
        attack: Attack::Force,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 10,
    });
    let mut apply = AbilityDef::instant(ability("t.apply"), 0, 2_000);
    apply.on_gcd = false;
    apply.auras = vec![on_self(regen)];
    let mut w = world(vec![apply]);
    w.unit_mut(ME).unwrap().hp = 50_000;
    use_(&mut w, ME, "t.apply");
    let events = run(&mut w, 1_100);
    let healed = events.iter().find_map(|e| match e {
        Event::Healed { amount, .. } => Some(*amount),
        _ => None,
    });
    assert_eq!(healed, Some(1_000));
    assert_eq!(hp(&w, ME), 51_000);
}

#[test]
fn a_hot_tick_can_critical() {
    let mut regen = AuraDef::new(ability("t.regen"), 3_000);
    regen.tick = Some(AuraTick {
        every: 1_000,
        amount: 1_000,
        heal: true,
        attack: Attack::Force,
        damage_type: DamageType::Internal,
        can_crit: true,
        lifesteal: 0,
        max_health_share: 0,
    });
    let mut apply = AbilityDef::instant(ability("t.apply"), 0, 2_000);
    apply.on_gcd = false;
    apply.auras = vec![on_self(regen)];
    let mut w = world(vec![apply]);
    {
        let me = w.unit_mut(ME).unwrap();
        me.stats.crit = 1_000;
        me.stats.surge = 500;
        me.hp = 50_000;
    }
    use_(&mut w, ME, "t.apply");
    let events = run(&mut w, 1_100);
    let tick = events.iter().find_map(|e| match e {
        Event::Healed {
            ability: id,
            amount,
            critical,
            ..
        } if *id == ability("t.regen") => Some((*amount, *critical)),
        _ => None,
    });
    assert_eq!(tick, Some((1_500, true)));
}

#[test]
fn a_channel_state_aura_lasts_only_while_the_channel_runs() {
    let mut state = AuraDef::new(ability("t.barrier"), 10_000);
    state.channel_bound = true;
    state.root = true;
    state.immune.damage = true;
    let mut barrier = AbilityDef::instant(ability("t.barrier"), 0, 2_000);
    barrier.on_gcd = false;
    barrier.activation = Some(Activation::channel(2_000, 1_000, true));
    barrier.auras = vec![on_self(state)];
    let mut w = world(vec![barrier]);
    use_(&mut w, ME, "t.barrier");
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.barrier")));
    assert!(w.rooted(ME));
    // Ticks do not put it on a second time.
    run(&mut w, 100);
    assert_eq!(
        w.auras_on(ME)
            .filter(|a| a.def.id == ability("t.barrier"))
            .count(),
        1
    );
    let events = run(&mut w, 2_100);
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.barrier")));
    assert!(events.iter().any(|e| matches!(
        e,
        Event::AuraRemoved { who, aura } if *who == ME && *aura == ability("t.barrier")
    )));
}

#[test]
fn runtime_target_condition_recheck() {
    // A bleed whose record asks for the target to be within 5 m.
    let mut bleed = AuraDef::new(ability("t.bleed"), 5_000);
    bleed.positive = false;
    bleed.tick = Some(AuraTick {
        every: 1_000,
        amount: 300,
        heal: false,
        attack: Attack::Melee,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 0,
    });
    bleed.runtime = vec![Check::InRange {
        min_cm: None,
        max_cm: Some(500),
        range_type: 1,
        negated: false,
    }];
    let mut cut = AbilityDef::instant(ability("t.cut"), 0, 2_000);
    cut.on_gcd = false;
    cut.auras = vec![on_target(bleed)];
    let mut w = world(vec![cut]);
    // FOE starts 300 cm away: inside 5 m, so the aura goes on.
    use_(&mut w, ME, "t.cut");
    assert!(w.auras_on(FOE).any(|a| a.def.id == ability("t.bleed")));
    let near = hp(&w, FOE);
    let events = run(&mut w, 1_100);
    let ticks = events
        .iter()
        .filter(|e| matches!(e, Event::Hit { ability, .. } if *ability == ability_id("t.bleed")))
        .count();
    assert_eq!(ticks, 1, "ticks while near");
    assert_eq!(hp(&w, FOE), near - 300);
    // Out of range: the next tick is skipped.
    w.units[1].position = [0, 1_000, 0];
    let events = run(&mut w, 1_100);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Hit { ability, .. } if *ability == ability_id("t.bleed"))),
        "no tick out of range"
    );
    assert_eq!(hp(&w, FOE), near - 300);
    // Back in range: it ticks again.
    w.units[1].position = [0, 300, 0];
    let events = run(&mut w, 1_100);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Hit { ability, .. } if *ability == ability_id("t.bleed"))),
        "ticks again in range"
    );
    assert_eq!(hp(&w, FOE), near - 600);
    // A new application out of range never goes on.
    w.units[1].position = [0, 1_000, 0];
    let events = use_(&mut w, ME, "t.cut");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::AuraApplied { who, .. } if *who == FOE))
    );
}

fn ability_id(n: &str) -> AbilityId {
    ability(n)
}

#[test]
fn a_health_buff_adds_and_takes_back_maximum_health() {
    let mut enure = AuraDef::new(ability("t.enure"), 10_000);
    enure.stats = vec![(Stat::MaxHealth, 300)];
    let mut w = world(vec![strike("t.enure_use", 0, vec![on_self(enure)])]);
    use_(&mut w, ME, "t.enure_use");
    assert_eq!(w.unit(ME).unwrap().max_hp, 130_000);
    assert_eq!(hp(&w, ME), 130_000);
    run(&mut w, 10_000);
    assert_eq!(w.unit(ME).unwrap().max_hp, 100_000);
    assert_eq!(hp(&w, ME), 100_000);
}

#[test]
fn damage_breaks_what_damage_breaks() {
    let mut lift = AuraDef::new(ability("t.lift"), 8_000);
    lift.stun = true;
    lift.breaks_on_damage = true;
    let mut w = world(vec![
        strike("t.lift_use", 0, vec![on_target(lift)]),
        strike("t.hit", 1_000, vec![]),
    ]);
    use_(&mut w, ME, "t.lift_use");
    assert!(w.unit(FOE).unwrap().staggered(w.now));
    let events = use_(&mut w, ME, "t.hit");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AuraRemoved { who, .. } if *who == FOE))
    );
    assert!(!w.unit(FOE).unwrap().staggered(w.now));
}

#[test]
fn a_damage_buff_raises_the_hit_and_shows_in_the_log() {
    let mut fury = AuraDef::new(ability("t.fury"), 10_000);
    fury.stats = vec![(Stat::DamageDone, 100)];
    let mut w = world(vec![
        strike("t.fury_use", 0, vec![on_self(fury)]),
        strike("t.hit", 1_000, vec![]),
    ]);
    let events = use_(&mut w, ME, "t.fury_use");
    let line = events
        .iter()
        .filter(|e| matches!(e, Event::AuraApplied { .. }))
        .find_map(|e| {
            crate::combat_log::format_event(w.now, e, |u| format!("u{}", u.0), |_| "Fury".into())
        })
        .unwrap();
    assert!(line.contains("[ApplyEffect: Fury]"), "{line}");
    let before = hp(&w, FOE);
    use_(&mut w, ME, "t.hit");
    assert_eq!(before - hp(&w, FOE), 1_100);
}

use crate::aura::{Check, Deed, Immunity, MetaMod, MetaStat, On, PERMANENT, Reaction, Whom};

#[test]
fn conditional_land_deed_checks_runtime_state() {
    let mut cast = AbilityDef::instant(ability("t.deed"), 0, 0);
    cast.on_gcd = false;
    cast.deeds = vec![(
        Whom::Source,
        Deed::When {
            checks: vec![Check::DualWielding {
                who: Whom::Source,
                negated: false,
            }],
            then: Box::new(Deed::Resource(500)),
        },
    )];
    let mut w = world(vec![cast]);
    w.units[0].resource = Pool::new(0, 10_000, 0, 0);
    use_(&mut w, ME, "t.deed");
    assert_eq!(w.unit(ME).unwrap().resource.current, 0);
    w.units[0].dual_wielding = true;
    use_(&mut w, ME, "t.deed");
    assert_eq!(w.unit(ME).unwrap().resource.current, 500);
}

fn reaction(on: On, checks: Vec<Check>, to: Whom, deeds: Vec<Deed>) -> Reaction {
    Reaction {
        on,
        every: 0,
        checks,
        to,
        deeds,
    }
}

#[test]
fn a_passive_procs_a_buff_on_a_critical_hit() {
    let mut surge = AuraDef::new(ability("t.surge"), 6_000);
    surge.stats = vec![(Stat::DamageDone, 100)];
    let mut passive = AuraDef::new(ability("t.passive"), PERMANENT);
    passive.hidden = true;
    passive.reactions = vec![reaction(
        On::DamageDealt,
        vec![Check::Critical],
        Whom::Wearer,
        vec![Deed::Apply(Box::new(surge))],
    )];
    let mut w = world(vec![strike("t.hit", 1_000, vec![])]);
    w.apply_aura(ME, ME, &passive);
    // No critical: nothing.
    use_(&mut w, ME, "t.hit");
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.surge")));
    // Every hit a critical now.
    w.units[0].stats.crit = 1_000;
    run(&mut w, 1_000);
    use_(&mut w, ME, "t.hit");
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.surge")));
    // The passive itself never runs out.
    run(&mut w, 60_000);
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.passive")));
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.surge")));
}

#[test]
fn charges_build_on_use_and_the_tray_shows_them() {
    let mut focus = AuraDef::new(ability("t.focus"), 30_000);
    focus.charges = Some((1, 3));
    focus.reactions = vec![reaction(
        On::AbilityUsed,
        vec![Check::Ability(vec![ability("t.hit")])],
        Whom::Wearer,
        vec![Deed::Charges { tags: vec![], n: 1 }],
    )];
    let mut w = world(vec![
        strike("t.focus_use", 0, vec![on_self(focus)]),
        strike("t.hit", 100, vec![]),
        strike("t.other", 100, vec![]),
    ]);
    use_(&mut w, ME, "t.focus_use");
    let charges = |w: &World| w.auras_on(ME).next().map(|a| (a.charges, a.quantity()));
    assert_eq!(charges(&w), Some((1, 1)));
    use_(&mut w, ME, "t.other");
    assert_eq!(charges(&w), Some((1, 1)));
    for _ in 0..4 {
        run(&mut w, 100);
        use_(&mut w, ME, "t.hit");
    }
    // Up to its limit.
    assert_eq!(charges(&w), Some((3, 3)));
}

#[test]
fn spent_charges_take_the_aura_off_and_its_clean_up_runs() {
    let mut after = AuraDef::new(ability("t.after"), 5_000);
    after.stats = vec![(Stat::DamageDone, 50)];
    let mut proc_ = AuraDef::new(ability("t.proc"), 30_000);
    proc_.charges = Some((2, 2));
    proc_.reactions = vec![
        reaction(
            On::AbilityUsed,
            vec![],
            Whom::Wearer,
            vec![Deed::Charges {
                tags: vec![],
                n: -1,
            }],
        ),
        reaction(
            On::Removed,
            vec![],
            Whom::Wearer,
            vec![Deed::Apply(Box::new(after))],
        ),
    ];
    let mut w = world(vec![
        strike("t.proc_use", 0, vec![on_self(proc_)]),
        strike("t.hit", 100, vec![]),
    ]);
    use_(&mut w, ME, "t.proc_use");
    use_(&mut w, ME, "t.hit");
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.proc")));
    run(&mut w, 100);
    use_(&mut w, ME, "t.hit");
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.proc")));
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.after")));
}

#[test]
fn a_timer_reaction_runs_only_when_the_aura_runs_its_time() {
    let mut bomb = AuraDef::new(ability("t.bomb"), 3_000);
    bomb.positive = false;
    bomb.reactions = vec![reaction(
        On::Expired,
        vec![],
        Whom::Wearer,
        vec![Deed::Damage(AuraTick {
            every: 1_000,
            amount: 500,
            heal: false,
            attack: Attack::Tech,
            damage_type: DamageType::Elemental,
            can_crit: false,
            lifesteal: 0,
            max_health_share: 0,
        })],
    )];
    let mut w = world(vec![strike("t.plant", 0, vec![on_target(bomb)])]);
    use_(&mut w, ME, "t.plant");
    let before = hp(&w, FOE);
    run(&mut w, 2_000);
    assert_eq!(hp(&w, FOE), before);
    run(&mut w, 1_500);
    assert_eq!(before - hp(&w, FOE), 500);
    // Taken off early, it does nothing.
    use_(&mut w, ME, "t.plant");
    w.remove_aura(FOE, ability("t.bomb"));
    let before = hp(&w, FOE);
    run(&mut w, 4_000);
    assert_eq!(hp(&w, FOE), before);
}

#[test]
fn a_cancelled_buff_comes_off_but_not_a_debuff_or_a_passive() {
    let ward = AuraDef::new(ability("t.ward"), 10_000);
    let mut slow = AuraDef::new(ability("t.slow"), 10_000);
    slow.positive = false;
    slow.slow = Some(50);
    let passive = AuraDef::new(ability("t.passive"), PERMANENT);
    let mut w = world(vec![]);
    w.apply_aura(ME, ME, &ward);
    w.apply_aura(FOE, ME, &slow);
    w.apply_aura(ME, ME, &passive);
    for id in ["t.ward", "t.slow", "t.passive"] {
        w.cancel_aura(ME, ability(id));
    }
    let left: Vec<_> = w.auras_on(ME).map(|a| a.def.id).collect();
    assert_eq!(left, vec![ability("t.slow"), ability("t.passive")]);
}

#[test]
fn speed_buffs_and_immunity_to_control() {
    let mut sprint = AuraDef::new(ability("t.sprint"), 10_000);
    sprint.speed = Some(150);
    sprint.immune = Immunity {
        control: true,
        damage: false,
    };
    let mut stun = AuraDef::new(ability("t.stun"), 3_000);
    stun.positive = false;
    stun.stun = true;
    let mut w = world(vec![]);
    let base = w.speed_of(ME);
    w.apply_aura(ME, ME, &sprint);
    assert_eq!(w.speed_of(ME), base * 150 / 100);
    w.apply_aura(FOE, ME, &stun);
    assert!(!w.auras_on(ME).any(|a| a.def.stun));
    assert!(!w.unit(ME).unwrap().staggered(w.now));
}

#[test]
fn talents_change_an_abilitys_damage_and_cooldown_and_procs_reset_it() {
    let mut talent = AuraDef::new(ability("t.talent"), PERMANENT);
    talent.meta = vec![
        MetaMod {
            abilities: vec![ability("t.hit")],
            tags: vec![],
            stat: MetaStat::Damage,
            value: 200,
        },
        MetaMod {
            abilities: vec![ability("t.hit")],
            tags: vec![],
            stat: MetaStat::Cooldown,
            value: -4_000,
        },
    ];
    let mut hit = strike("t.hit", 1_000, vec![]);
    hit.cooldown = 10_000;
    let mut w = world(vec![hit, strike("t.reset", 0, vec![])]);
    w.apply_aura(ME, ME, &talent);
    let before = hp(&w, FOE);
    use_(&mut w, ME, "t.hit");
    assert_eq!(before - hp(&w, FOE), 1_200);
    let (ready, _) = w.cooldown_of(ME, ability("t.hit")).unwrap();
    assert_eq!(ready - w.now, 6_000);
    w.move_cooldown(ME, ability("t.hit"), None);
    assert!(w.cooldown_of(ME, ability("t.hit")).is_none());
}

#[test]
fn a_passive_builds_a_tagged_counter_and_its_glow_waits_for_the_count() {
    // Centering: each hit puts the counter on (or refreshes it) and adds a
    // charge by its tag; the glow lights at three.
    let mut counter = AuraDef::new(ability("t.centering"), 60_000);
    counter.tags = vec![77];
    counter.charges = Some((1, 3));
    counter.procs = vec![(ability("t.zen"), 3)];
    let mut passive = AuraDef::new(ability("t.passive"), PERMANENT);
    passive.reactions = vec![reaction(
        On::DamageDealt,
        vec![],
        Whom::Wearer,
        vec![
            Deed::Apply(Box::new(counter)),
            Deed::Charges {
                tags: vec![77],
                n: 1,
            },
        ],
    )];
    let mut w = world(vec![strike("t.hit", 100, vec![])]);
    w.apply_aura(ME, ME, &passive);
    use_(&mut w, ME, "t.hit");
    assert!(w.proc_glows(ME).is_empty());
    run(&mut w, 100);
    use_(&mut w, ME, "t.hit");
    assert_eq!(
        w.proc_glows(ME),
        vec![(ability("t.centering"), ability("t.zen"))]
    );
    // A dispel by tag takes it off, and the glow goes out.
    let mut cleanse = AuraDef::new(ability("t.cleanse"), 1_000);
    cleanse.reactions = vec![reaction(
        On::AbilityUsed,
        vec![],
        Whom::Wearer,
        vec![Deed::RemoveTagged(vec![77])],
    )];
    w.apply_aura(ME, ME, &cleanse);
    run(&mut w, 100);
    use_(&mut w, ME, "t.hit");
    // The hit itself puts a fresh counter back on at one charge.
    assert!(w.proc_glows(ME).is_empty());
}

#[test]
fn an_immunity_by_tag_keeps_tagged_debuffs_off_and_avoided_attacks_proc() {
    let mut ward = AuraDef::new(ability("t.ward"), 10_000);
    ward.immune_tags = vec![5];
    ward.reactions = vec![reaction(
        On::Avoided,
        vec![],
        Whom::Wearer,
        vec![Deed::Heal(100)],
    )];
    let mut poison = AuraDef::new(ability("t.poison"), 5_000);
    poison.positive = false;
    poison.tags = vec![5];
    let mut w = world(vec![strike("t.hit", 1_000, vec![])]);
    w.apply_aura(ME, ME, &ward);
    w.apply_aura(FOE, ME, &poison);
    assert!(!w.auras_on(ME).any(|a| a.def.id == ability("t.poison")));
    // Every attack on ME is avoided: the ward heals 10%.
    w.units[0].stats.defence = 1_000;
    w.units[0].hp = 50_000;
    w.units[1].stats.accuracy = 0;
    use_(&mut w, FOE, "t.hit");
    assert_eq!(hp(&w, ME), 60_000);
}

// Round 3: the handlers the effect records use that rounds 1 and 2 left.

const ALLY: EntityId = EntityId(3);

fn with_ally(w: &mut World) {
    let mut ally = Unit::new(ALLY, 100_000, [200, 0, 0], false);
    ally.stats = w.units[0].stats;
    w.units.push(ally);
}

#[test]
fn reset_timer_refreshes_the_aura_and_extend_lengthens_tagged_ones() {
    let mut rebuke = AuraDef::new(ability("t.rebuke"), 6_000);
    rebuke.tags = vec![9];
    rebuke.reactions = vec![reaction(
        On::DamageTaken,
        vec![],
        Whom::Wearer,
        vec![Deed::ResetTimer],
    )];
    let mut w = world(vec![strike("t.hit", 100, vec![])]);
    w.apply_aura(ME, ME, &rebuke);
    run(&mut w, 4_000);
    use_(&mut w, FOE, "t.hit");
    // Attacked at 4 s: it runs its whole 6 s again from then.
    let a = w
        .auras_on(ME)
        .find(|a| a.def.id == ability("t.rebuke"))
        .unwrap();
    assert_eq!(a.ends, w.now + 6_000);
    // ModifyActiveDuration: tagged auras last 2 s longer.
    let mut stretch = AuraDef::new(ability("t.stretch"), 1_000);
    stretch.reactions = vec![reaction(
        On::AbilityUsed,
        vec![],
        Whom::Wearer,
        vec![Deed::Extend {
            tags: vec![9],
            ms: 2_000,
        }],
    )];
    w.apply_aura(ME, ME, &stretch);
    let before = w
        .auras_on(ME)
        .find(|a| a.def.id == ability("t.rebuke"))
        .unwrap()
        .ends;
    use_(&mut w, ME, "t.hit");
    let after = w
        .auras_on(ME)
        .find(|a| a.def.id == ability("t.rebuke"))
        .unwrap()
        .ends;
    assert_eq!(after, before + 2_000);
}

#[test]
fn effect_received_and_pre_death_reactions_run() {
    // A passive that restores Focus when a tagged effect lands on it.
    let mut adamant = AuraDef::new(ability("t.adamant"), aura::PERMANENT);
    adamant.reactions = vec![reaction(
        On::EffectReceived,
        vec![Check::Received {
            tags: vec![4],
            from_source: false,
            refreshes: false,
        }],
        Whom::Wearer,
        vec![Deed::Resource(100)],
    )];
    let mut stun = AuraDef::new(ability("t.stun"), 1_000);
    stun.tags = vec![4];
    let mut w = world(vec![strike("t.hit", 1_000_000, vec![])]);
    w.apply_aura(ME, ME, &adamant);
    let focus = w.unit(ME).unwrap().resource.current;
    w.apply_aura(FOE, ME, &stun);
    assert_eq!(w.unit(ME).unwrap().resource.current, focus + 100);
    // A refresh does not count unless the trigger says so.
    w.apply_aura(FOE, ME, &stun);
    assert_eq!(w.unit(ME).unwrap().resource.current, focus + 100);
    // A DoT that heals its caster when its wearer dies.
    let mut dot = AuraDef::new(ability("t.dot"), 10_000);
    dot.positive = false;
    dot.reactions = vec![reaction(
        On::PreDeath,
        vec![],
        Whom::Source,
        vec![Deed::Heal(100)],
    )];
    w.apply_aura(ME, FOE, &dot);
    w.units[0].hp = 50_000;
    let events = use_(&mut w, ME, "t.hit");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Died { who } if *who == FOE))
    );
    assert_eq!(hp(&w, ME), 60_000);
}

#[test]
fn a_rank_gate_keeps_a_stun_off_strong_enemies() {
    let mut stun = AuraDef::new(ability("t.kick"), 2_000);
    stun.positive = false;
    stun.stun = true;
    // Weak and standard only (`IfToughness` standard, less or equal).
    stun.requires = vec![Check::Toughness {
        who: Whom::Wearer,
        cmp: 5,
        value: 3,
        negated: false,
    }];
    let mut w = world(vec![strike("t.kick", 0, vec![on_target(stun)])]);
    w.units[1].toughness = 4;
    use_(&mut w, ME, "t.kick");
    assert!(w.auras_on(FOE).next().is_none(), "strong: no stun");
    w.units[1].toughness = 3;
    run(&mut w, 2_000);
    use_(&mut w, ME, "t.kick");
    assert!(w.auras_on(FOE).any(|a| a.def.stun), "standard: stunned");
}

#[test]
fn group_and_companion_buffs_reach_whoever_is_there() {
    let mut might = AuraDef::new(ability("t.might"), 60_000);
    might.stats = vec![(Stat::DamageDone, 50)];
    let mut buff = AbilityDef::instant(ability("t.force_might"), 0, 0);
    buff.auras = vec![
        AuraUse {
            aura: might.clone(),
            on_self: true,
            whom: Some(Whom::Group),
        },
        AuraUse {
            aura: might,
            on_self: true,
            whom: Some(Whom::Companion),
        },
    ];
    // Alone: on the user only.
    let mut w = world(vec![buff.clone()]);
    use_(&mut w, ME, "t.force_might");
    assert_eq!(
        w.auras
            .iter()
            .filter(|a| a.def.id == ability("t.might"))
            .count(),
        1
    );
    // With a companion and a group member: on all three.
    let mut w = world(vec![buff]);
    with_ally(&mut w);
    let mut pet = Unit::new(EntityId(4), 50_000, [0, 100, 0], false);
    pet.master = Some(ME);
    w.units.push(pet);
    w.units[0].companion = Some(EntityId(4));
    w.units[0].party = 1;
    w.units[2].party = 1;
    use_(&mut w, ME, "t.force_might");
    let on: Vec<EntityId> = w
        .auras
        .iter()
        .filter(|a| a.def.id == ability("t.might"))
        .map(|a| a.target)
        .collect();
    assert_eq!(on, vec![ME, ALLY, EntityId(4)]);
    assert_eq!(
        w.reach(EntityId(4), EntityId(4), Whom::Master, None),
        vec![ME]
    );
}

#[test]
fn guard_hands_half_of_a_players_hit_to_the_guardian() {
    let mut guarded = AuraDef::new(ability("t.guarded"), aura::PERMANENT);
    guarded.stats = vec![(Stat::DamageTaken, -50), (Stat::Threat, -250)];
    guarded.redirect = Some(aura::Redirect {
        share: 500,
        players: true,
        range: 1_600,
    });
    let mut guard = AbilityDef::instant(ability("t.guard"), 0, 3_000);
    guard.on_gcd = false;
    guard.target_rule = TargetRule::Friendly;
    guard.auras = vec![on_target(guarded)];
    let mut w = world(vec![guard, strike("t.hit", 10_000, vec![])]);
    with_ally(&mut w);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.guard"),
            aim: Aim::Target(ALLY),
        },
    )]);
    assert!(w.auras_on(ALLY).any(|a| a.def.redirect.is_some()));
    // FOE (no brain: a player) hits the ally for 10,000, 5% less: 9,500.
    w.units[1].target = Some(ALLY);
    w.units[1].stats.accuracy = 1_000;
    let events = use_(&mut w, FOE, "t.hit");
    assert_eq!(100_000 - hp(&w, ALLY), 4_750);
    assert_eq!(100_000 - hp(&w, ME), 4_750);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Hit { on, amount: 4_750, .. } if *on == ME))
    );
    // An NPC's hits are the ally's own (the guard's "from players").
    w.units[1].brain = Some(ai::Brain::swtor([0, 300, 0], vec![], 400, 2_000, None));
    run(&mut w, 2_000);
    let (a, m) = (hp(&w, ALLY), hp(&w, ME));
    use_(&mut w, FOE, "t.hit");
    assert_eq!(a - hp(&w, ALLY), 9_500);
    assert_eq!(hp(&w, ME), m);
}

#[test]
fn a_reflect_turns_ranged_attacks_back_and_spares_the_wearer() {
    let mut reflect = AuraDef::new(ability("t.reflect"), 5_000);
    reflect.reflect = Some(aura::Reflect {
        share: 1_000,
        absorb: true,
        melee: false,
        ranged: true,
        force: true,
        tech: true,
        cap: 3_000,
    });
    let mut shot = strike("t.shot", 10_000, vec![]);
    shot.attack = Attack::Ranged;
    let mut w = world(vec![shot, strike("t.slash", 10_000, vec![])]);
    w.apply_aura(ME, ME, &reflect);
    use_(&mut w, FOE, "t.shot");
    assert_eq!(hp(&w, ME), 100_000);
    assert_eq!(100_000 - hp(&w, FOE), 3_000, "capped");
    // What goes back is the wearer's damage and not the attacker's.
    w.damage_scale.enemies = 500;
    run(&mut w, 100);
    let before = hp(&w, FOE);
    use_(&mut w, FOE, "t.shot");
    assert_eq!(before - hp(&w, FOE), 3_000, "not the enemies' share");
    w.damage_scale.power = 50;
    w.damage_scale.weapon = 200;
    run(&mut w, 100);
    let before = hp(&w, FOE);
    use_(&mut w, FOE, "t.shot");
    assert_eq!(before - hp(&w, FOE), 6_000, "the wearer's share");
    w.damage_scale = Default::default();
    // Melee gets through.
    run(&mut w, 100);
    use_(&mut w, FOE, "t.slash");
    assert_eq!(100_000 - hp(&w, ME), 10_000);
}

#[test]
fn a_conditional_stat_holds_against_a_marked_target() {
    let mut passive = AuraDef::new(ability("t.passive"), aura::PERMANENT);
    passive.conditional = vec![aura::Conditional {
        tag: 7,
        own: true,
        on_wearer: false,
        change: aura::CondChange::Stat(Stat::DamageDone, 100),
    }];
    let mut mark = AuraDef::new(ability("t.mark"), 10_000);
    mark.positive = false;
    mark.tags = vec![7];
    let mut w = world(vec![strike("t.hit", 1_000, vec![])]);
    w.apply_aura(ME, ME, &passive);
    assert_eq!(
        w.aura_scaled_damage(ME, FOE, 1_000, Attack::Melee, DamageType::Kinetic),
        1_000
    );
    // Someone else's mark does not count.
    w.apply_aura(FOE, FOE, &mark);
    assert_eq!(
        w.aura_scaled_damage(ME, FOE, 1_000, Attack::Melee, DamageType::Kinetic),
        1_000
    );
    w.apply_aura(ME, FOE, &mark);
    assert_eq!(
        w.aura_scaled_damage(ME, FOE, 1_000, Attack::Melee, DamageType::Kinetic),
        1_100
    );
}

#[test]
fn ability_charges_recharge_and_effects_give_them() {
    let mut scamper = AbilityDef::instant(ability("t.scamper"), 0, 0);
    scamper.on_gcd = false;
    scamper.cooldown = 10_000;
    scamper.charges = Some((2, 2, 10_000));
    let mut leap = strike("t.leap", 100, vec![]);
    leap.cooldown = 15_000;
    let mut w = world(vec![scamper, leap]);
    use_(&mut w, ME, "t.scamper");
    use_(&mut w, ME, "t.scamper");
    assert_eq!(w.ability_charges(ME, ability("t.scamper")), Some((0, 2)));
    assert_eq!(
        w.check_ready(ME, ability("t.scamper")),
        Err(Refusal::Cooling)
    );
    assert!(w.cooldown_of(ME, ability("t.scamper")).is_some());
    run(&mut w, 10_000);
    assert_eq!(w.ability_charges(ME, ability("t.scamper")), Some((1, 2)));
    // ModifyRechargeTime brings the next one 5 s nearer.
    w.move_recharge(ME, ability("t.scamper"), -5_000);
    run(&mut w, 5_000);
    assert_eq!(w.ability_charges(ME, ability("t.scamper")), Some((2, 2)));
    // A one-charge ability: a charge given finishes its cooldown, and a
    // share of what is left moves it on.
    use_(&mut w, ME, "t.leap");
    w.move_cooldown_share(ME, ability("t.leap"), -500);
    let (ready, _) = w.cooldown_of(ME, ability("t.leap")).unwrap();
    assert!(ready <= w.now + 7_500);
    w.add_ability_charges(ME, ability("t.leap"), 1);
    assert!(w.cooldown_of(ME, ability("t.leap")).is_none());
}

#[test]
fn execute_and_cancel_from_reactions() {
    let mut spill = AuraDef::new(ability("t.globules"), 10_000);
    spill.reactions = vec![reaction(
        On::DamageTaken,
        vec![],
        Whom::Other,
        vec![Deed::Execute(ability("t.burst"))],
    )];
    let mut w = world(vec![
        strike("t.hit", 1_000, vec![]),
        strike("t.burst", 2_000, vec![]),
    ]);
    w.apply_aura(ME, ME, &spill);
    use_(&mut w, FOE, "t.hit");
    // The burst went off from ME on FOE, at no cost.
    assert_eq!(100_000 - hp(&w, FOE), 2_000);
    // A channel stops when its cast is cancelled.
    let mut channel = strike("t.channel", 100, vec![]);
    channel.activation = Some(Activation::channel(3_000, 1_000, false));
    w.abilities.push(channel);
    use_(&mut w, ME, "t.channel");
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
    w.cancel_cast(ME);
    assert!(w.unit(ME).unwrap().caster.activating.is_none());
}

#[test]
fn talents_change_duration_cast_gcd_reach_and_procs() {
    let mut talents = AuraDef::new(ability("t.talents"), aura::PERMANENT);
    let m = |stat, value| aura::MetaMod {
        abilities: vec![ability("t.cast")],
        tags: vec![],
        stat,
        value,
    };
    talents.meta = vec![
        m(aura::MetaStat::Duration, 2_000),
        m(aura::MetaStat::CastTime, -2_000),
        m(aura::MetaStat::Gcd, -1_500),
        m(aura::MetaStat::Range, 1_000),
    ];
    let mut slow = AuraDef::new(ability("t.slowed"), 3_000);
    slow.from = ability("t.cast");
    slow.positive = false;
    let mut cast = strike("t.cast", 100, vec![on_target(slow)]);
    cast.on_gcd = true;
    cast.activation = Some(Activation::Cast { ms: 1_500 });
    let mut w = world(vec![cast]);
    w.apply_aura(ME, ME, &talents);
    w.units[1].position = [0, 1_300, 0];
    // Out of its own 4 m, within the talent's 14 m.
    assert!(w.check(ME, ability("t.cast"), Some(FOE)).is_ok());
    use_(&mut w, ME, "t.cast");
    // The cast is instant, off the global cooldown, and its slow lasts 5 s.
    assert!(w.unit(ME).unwrap().caster.activating.is_none());
    assert!(w.gcd_of(ME).is_none());
    let a = w.auras_on(FOE).next().unwrap();
    assert_eq!(a.ends - w.now, 5_000);
    // A proc's internal cooldown and chance.
    let mut proc = AuraDef::new(ability("t.proc"), aura::PERMANENT);
    proc.from = ability("t.cast");
    proc.reactions = vec![Reaction {
        on: On::AbilityUsed,
        every: 3_000,
        checks: vec![Check::Chance(0)],
        to: Whom::Wearer,
        deeds: vec![Deed::Resource(100)],
    }];
    let mut w2 = world(vec![strike("t.hit", 0, vec![])]);
    let mut t2 = AuraDef::new(ability("t.talents2"), aura::PERMANENT);
    t2.meta = vec![
        aura::MetaMod {
            abilities: vec![ability("t.cast")],
            tags: vec![],
            stat: aura::MetaStat::ProcChance,
            value: 1_000,
        },
        aura::MetaMod {
            abilities: vec![ability("t.cast")],
            tags: vec![],
            stat: aura::MetaStat::ProcRest,
            value: -3_000,
        },
    ];
    w2.apply_aura(ME, ME, &t2);
    w2.apply_aura(ME, ME, &proc);
    let focus = w2.unit(ME).unwrap().resource.current;
    use_(&mut w2, ME, "t.hit");
    run(&mut w2, 100);
    use_(&mut w2, ME, "t.hit");
    // A 0% proc made certain, and its 3 s rest taken away: it fired twice.
    assert_eq!(w2.unit(ME).unwrap().resource.current, focus + 200);
}

#[test]
fn a_projectile_lands_when_it_arrives() {
    let mut bolt = strike("t.bolt", 1_000, vec![]);
    bolt.range = 3_000;
    // 60 m/s over 3 m: 50 ms.
    bolt.travel = Some(Travel {
        ms: 0,
        cm_per_s: 6_000,
    });
    let mut thrown = strike("t.throw", 1_000, vec![]);
    thrown.range = 3_000;
    thrown.travel = Some(Travel {
        ms: 500,
        cm_per_s: 0,
    });
    let mut w = world(vec![bolt, thrown]);
    let events = use_(&mut w, ME, "t.bolt");
    assert!(
        !events.iter().any(|e| matches!(e, Event::Hit { .. })),
        "in flight"
    );
    assert_eq!(w.flights.len(), 1);
    let later = run(&mut w, 50);
    assert!(
        later
            .iter()
            .any(|e| matches!(e, Event::Hit { on, .. } if *on == FOE))
    );
    let events = use_(&mut w, ME, "t.throw");
    assert!(!events.iter().any(|e| matches!(e, Event::Hit { .. })));
    let mid = run(&mut w, 450);
    assert!(!mid.iter().any(|e| matches!(e, Event::Hit { .. })));
    let end = run(&mut w, 50);
    assert!(end.iter().any(|e| matches!(e, Event::Hit { .. })));
}

#[test]
fn moving_breaks_what_moving_breaks_and_resource_group_checks() {
    let mut damper = AuraDef::new(ability("t.damper"), 20_000);
    damper.reactions = vec![reaction(
        On::Moved,
        vec![],
        Whom::Wearer,
        vec![Deed::RemoveSelf],
    )];
    let mut w = world(vec![strike("t.hit", 100, vec![])]);
    w.apply_aura(ME, ME, &damper);
    w.step(&[]);
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.damper")));
    w.step(&[(ME, Intent::Move { x: 1.0, y: 0.0 })]);
    assert!(
        !w.auras_on(ME).any(|a| a.def.id == ability("t.damper")),
        "moved: gone"
    );
    // A proc that needs 5 Focus on its source, the other side not to be
    // its source, and the other side in the wearer's group.
    let mut proc = AuraDef::new(ability("t.proc"), 20_000);
    proc.reactions = vec![reaction(
        On::DamageTaken,
        vec![
            Check::Resource {
                who: Whom::Source,
                cmp: 6,
                amount: 500,
            },
            Check::IsSource {
                who: Whom::Other,
                negated: true,
            },
            Check::InGroup {
                who: Whom::Other,
                negated: true,
            },
        ],
        Whom::Wearer,
        vec![Deed::Heal(100)],
    )];
    w.apply_aura(ME, ME, &proc);
    w.units[0].hp = 50_000;
    use_(&mut w, FOE, "t.hit");
    assert_eq!(hp(&w, ME), 50_000 - 100, "no Focus: no heal");
    w.units[0].resource.current = 500;
    run(&mut w, 100);
    use_(&mut w, FOE, "t.hit");
    assert_eq!(hp(&w, ME), 50_000 - 200 + 10_000);
}

/// A tank stance's +2.0 threat stat (stat 81, the stances' "threat
/// generation by 200%") makes three times the threat, once: no other
/// multiplier stacks on it. A heal's threat follows the same stat.
#[test]
fn tank_stance_threat_multiplier_no_double_count() {
    let mut stance = AuraDef::new(ability("t.soresu"), aura::PERMANENT);
    stance.stats = vec![(Stat::Threat, 2_000)];
    let mut w = world(vec![strike("t.hit", 10_000, vec![])]);
    w.units[1].brain = Some(ai::Brain::swtor([0, 300, 0], vec![], 400, 2_000, None));
    let threat = |w: &World| {
        w.units[1]
            .brain
            .as_ref()
            .unwrap()
            .threat
            .iter()
            .find(|(id, _)| *id == ME)
            .map_or(0, |(_, t)| *t)
    };
    use_(&mut w, ME, "t.hit");
    let plain = threat(&w);
    assert_eq!(plain, 10_000, "one point of threat per point of damage");
    w.apply_aura(ME, ME, &stance);
    use_(&mut w, ME, "t.hit");
    assert_eq!(threat(&w) - plain, 30_000, "three times, not more");
}

#[test]
fn silence_blocks_non_exempt_abilities() {
    let mut hush = AuraDef::new(ability("t.hush"), 2_000);
    hush.silence = true;
    let mut barrier = strike("t.barrier", 0, vec![]);
    barrier.flags.useable_while_silenced = true;
    let mut cast = strike("t.cast", 100, vec![]);
    cast.activation = Some(Activation::Cast { ms: 1_500 });
    let mut w = world(vec![
        strike("t.hush_it", 0, vec![on_target(hush)]),
        strike("t.poke", 100, vec![]),
        barrier,
        cast,
    ]);
    // A silence breaks a cast under way.
    use_(&mut w, FOE, "t.cast");
    assert!(w.unit(FOE).unwrap().caster.activating.is_some());
    let events = use_(&mut w, ME, "t.hush_it");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Silenced { who, .. } if *who == FOE))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { by, .. } if *by == FOE))
    );
    assert_eq!(
        w.check(FOE, ability("t.poke"), Some(ME)),
        Err(Refusal::Silenced)
    );
    assert!(w.check(FOE, ability("t.barrier"), Some(ME)).is_ok());
    run(&mut w, 2_000);
    assert!(
        w.check(FOE, ability("t.poke"), Some(ME)).is_ok(),
        "the silence ran out"
    );
}

#[test]
fn a_grounded_ability_waits_for_the_ground() {
    let mut kick = strike("t.kick", 100, vec![]);
    kick.flags.requires_grounded = true;
    let mut w = world(vec![kick, strike("t.poke", 100, vec![])]);
    w.unit_mut(ME).unwrap().airborne = true;
    assert_eq!(
        w.check(ME, ability("t.kick"), Some(FOE)),
        Err(Refusal::NotGrounded)
    );
    assert!(w.check(ME, ability("t.poke"), Some(FOE)).is_ok());
    w.unit_mut(ME).unwrap().airborne = false;
    assert!(w.check(ME, ability("t.kick"), Some(FOE)).is_ok());
}

#[test]
fn a_modal_group_keeps_one_toggle_on() {
    let mut a = strike(
        "t.form_a",
        0,
        vec![on_self(AuraDef::new(ability("t.form_a"), aura::PERMANENT))],
    );
    let mut b = strike(
        "t.form_b",
        0,
        vec![on_self(AuraDef::new(ability("t.form_b"), aura::PERMANENT))],
    );
    a.flags.modal_group = Some(7);
    b.flags.modal_group = Some(7);
    let mut w = world(vec![a, b]);
    let on = |w: &World, n: &str| w.auras_on(ME).any(|x| x.def.from == ability(n));
    use_(&mut w, ME, "t.form_a");
    assert!(on(&w, "t.form_a"));
    use_(&mut w, ME, "t.form_b");
    assert!(on(&w, "t.form_b") && !on(&w, "t.form_a"), "B replaces A");
    use_(&mut w, ME, "t.form_b");
    assert!(
        !on(&w, "t.form_b") && !on(&w, "t.form_a"),
        "B again turns it off"
    );
    use_(&mut w, ME, "t.form_b");
    assert!(on(&w, "t.form_b"), "and on again");
}

#[test]
fn a_cast_modal_toggle_comes_off_at_once() {
    let mut scope = strike(
        "t.scope",
        0,
        vec![on_self(AuraDef::new(ability("t.scope"), aura::PERMANENT))],
    );
    scope.activation = Some(Activation::Cast { ms: 1_800 });
    scope.flags.modal_group = Some(9);
    let mut w = world(vec![scope]);
    let on = |w: &World| w.auras_on(ME).any(|x| x.def.from == ability("t.scope"));
    use_(&mut w, ME, "t.scope");
    run(&mut w, 2_000);
    assert!(on(&w), "on after its cast");
    use_(&mut w, ME, "t.scope");
    assert!(!on(&w), "off at once");
    assert!(
        w.unit(ME).unwrap().caster.activating.is_none(),
        "no cast bar"
    );
    run(&mut w, 2_000);
    assert!(!on(&w), "and it stays off");
}

#[test]
fn abl_breaks_stealth_flag() {
    let mut probe = strike("t.probe", 0, vec![]);
    probe.flags.breaks_stealth = true;
    let mut w = world(vec![
        probe,
        strike("t.dart", 0, vec![]),
        strike("t.stab", 100, vec![]),
    ]);
    w.set_stealth(ME, true);
    use_(&mut w, ME, "t.dart");
    assert!(
        w.unit(ME).unwrap().stealthed,
        "an unmarked harmless ability keeps stealth"
    );
    use_(&mut w, ME, "t.probe");
    assert!(
        !w.unit(ME).unwrap().stealthed,
        "a marked ability ends it, even with no damage"
    );
    w.set_stealth(ME, true);
    use_(&mut w, ME, "t.stab");
    assert!(
        !w.unit(ME).unwrap().stealthed,
        "a damaging attack ends it too"
    );
}

#[test]
fn leaving_stealth_takes_off_its_stealth_levels() {
    let mut hide = AuraDef::new(ability("t.stealth"), aura::PERMANENT);
    hide.stealth = true;
    hide.stats.push((Stat::StealthLevel, 15_000));
    let mut w = world(vec![]);
    w.set_stealth(ME, true);
    w.apply_aura(ME, ME, &hide);
    assert_eq!(w.stealth_level(ME), 15);
    w.set_stealth(ME, false);
    assert_eq!(w.stealth_level(ME), 0);
}

#[test]
fn an_enemy_notices_a_stealthed_player_only_by_detection() {
    let mut w = world(vec![strike("t.poke", 100, vec![])]);
    {
        let foe = w.unit_mut(FOE).unwrap();
        foe.target = None;
        foe.position = [0, 400, 0];
        foe.facing_deg = 180;
        foe.toughness = 3;
        foe.brain = Some(crate::ai::Brain::new(
            [0, 400, 0],
            vec![ability("t.poke")],
            2_000,
        ));
    }
    let mut hide = AuraDef::new(ability("t.stealth"), aura::PERMANENT);
    hide.stealth = true;
    hide.stats.push((Stat::StealthLevel, 15_000));
    w.set_stealth(ME, true);
    w.apply_aura(ME, ME, &hide);
    run(&mut w, 500);
    assert_eq!(
        w.unit(FOE).unwrap().target,
        None,
        "4 m away, a class stealth hides"
    );
    w.unit_mut(ME).unwrap().position = [0, 320, 0];
    // The next detection check comes within half a second.
    run(&mut w, 500);
    assert_eq!(
        w.unit(FOE).unwrap().target,
        Some(ME),
        "within 1 m it is seen"
    );
}

#[test]
fn a_half_seen_stealthed_player_makes_an_enemy_suspicious() {
    let mut w = world(vec![strike("t.poke", 100, vec![])]);
    {
        let foe = w.unit_mut(FOE).unwrap();
        foe.target = None;
        foe.position = [0, 400, 0];
        foe.facing_deg = 90;
        foe.toughness = 3;
        foe.brain = Some(crate::ai::Brain::new(
            [0, 400, 0],
            vec![ability("t.poke")],
            2_000,
        ));
    }
    // 4 m to the enemy's side gives a score of 20; facing it, 75. Eight
    // stealth levels take 40 off: 35 is suspicious but not seen.
    let mut hide = AuraDef::new(ability("t.stealth"), aura::PERMANENT);
    hide.stealth = true;
    hide.stats.push((Stat::StealthLevel, 8_000));
    w.set_stealth(ME, true);
    w.apply_aura(ME, ME, &hide);
    run(&mut w, 500);
    assert_eq!(w.unit(FOE).unwrap().brain.as_ref().unwrap().suspect, None);
    w.unit_mut(FOE).unwrap().facing_deg = 180;
    let mut events = vec![];
    for _ in 0..20 {
        w.step(&[]);
        events.append(&mut w.events);
    }
    let foe = w.unit(FOE).unwrap();
    assert_eq!(
        foe.target, None,
        "a score of 35 does not give the player away"
    );
    assert_eq!(foe.brain.as_ref().unwrap().suspect, Some(ME));
    assert_eq!(foe.facing_deg, 180, "it watches the player");
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Suspicious { who: FOE, of: ME }))
            .count(),
        1,
        "the suspicion is reported once"
    );
    // Out of stealth, it is seen at once on the next check.
    w.set_stealth(ME, false);
    run(&mut w, 500);
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME));
}

#[test]
fn detection_checks_wait_between_a_fifth_and_half_a_second() {
    let waits: Vec<_> = (0..200u32)
        .map(|i| crate::stealth::detect_interval(EntityId(i % 7), u64::from(i) * 25))
        .collect();
    assert!(waits.iter().all(|w| (200..=500).contains(w)));
    assert!(waits.iter().any(|&w| w < 260) && waits.iter().any(|&w| w > 440));
}

#[test]
fn a_knockback_flies_for_its_own_time() {
    let mut push = AuraDef::new(ability("t.push"), 2_000);
    push.knockback = 1_200;
    push.knockback_ms = 590;
    let mut w = world(vec![strike("t.push_use", 0, vec![on_target(push)])]);
    use_(&mut w, ME, "t.push_use");
    let leap = w.unit(FOE).unwrap().leaping.expect("thrown");
    assert_eq!(leap.end - leap.start, 590);
    assert_eq!(leap.to[1] - leap.from[1], 1_200);
}

#[test]
fn an_additive_speed_buff_adds_to_the_fastest_one() {
    let mut sprint = AuraDef::new(ability("t.sprint"), 10_000);
    sprint.speed = Some(150);
    let mut dash = AuraDef::new(ability("t.dash"), 10_000);
    dash.speed = Some(130);
    let mut swift = AuraDef::new(ability("t.swift"), 10_000);
    swift.speed_add = 5;
    let mut w = world(vec![]);
    let base = w.unit(ME).unwrap().speed;
    w.apply_aura(ME, ME, &sprint);
    w.apply_aura(ME, ME, &dash);
    assert_eq!(w.speed_of(ME), base * 150 / 100, "the fastest wins");
    w.apply_aura(ME, ME, &swift);
    assert_eq!(w.speed_of(ME), base * 155 / 100, "additive points add on");
}

#[test]
fn a_dot_reads_its_abilitys_talents_at_each_tick() {
    let mut bleed = AuraDef::new(ability("t.bleed"), 6_000);
    bleed.from = ability("t.cut");
    bleed.positive = false;
    bleed.tick = Some(AuraTick {
        every: 2_000,
        amount: 1_000,
        heal: false,
        attack: Attack::Tech,
        damage_type: DamageType::Elemental,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 0,
    });
    let mut w = world(vec![strike("t.cut", 0, vec![on_target(bleed)])]);
    use_(&mut w, ME, "t.cut");
    let before = hp(&w, FOE);
    run(&mut w, 2_000);
    assert_eq!(before - hp(&w, FOE), 1_000);
    // A talent that raises the ability's damage counts from the next tick.
    let mut talent = AuraDef::new(ability("t.talent"), PERMANENT);
    talent.meta = vec![MetaMod {
        abilities: vec![ability("t.cut")],
        tags: vec![],
        stat: MetaStat::Damage,
        value: 300,
    }];
    w.apply_aura(ME, ME, &talent);
    let before = hp(&w, FOE);
    run(&mut w, 2_000);
    assert_eq!(before - hp(&w, FOE), 1_300);
}

#[test]
fn a_record_less_guard_and_slow_are_auras() {
    let mut ward = AbilityDef::instant(ability("t.ward"), 0, 0);
    ward.on_gcd = false;
    ward.guard = Some(Guard {
        ms: 5_000,
        defence: 0,
        weapon_cut: 0,
        force_cut: 400,
    });
    let mut bolt = strike("t.bolt", 1_000, vec![]);
    bolt.attack = Attack::Force;
    let mut w = world(vec![ward, bolt, strike("t.slash", 1_000, vec![])]);
    use_(&mut w, ME, "t.ward");
    assert!(w.auras_on(ME).any(|a| a.def.id == ability("t.ward")));
    use_(&mut w, FOE, "t.bolt");
    assert_eq!(100_000 - hp(&w, ME), 600, "Force damage cut by 40%");
    run(&mut w, 100);
    use_(&mut w, FOE, "t.slash");
    assert_eq!(100_000 - hp(&w, ME), 1_600, "weapon damage not cut");
}

#[test]
fn a_resolve_gate_picks_the_root_or_the_slow() {
    let mut root = AuraDef::new(ability("t.root"), 5_000);
    root.root = true;
    root.resolve_gate = Some(false);
    let mut slow = AuraDef::new(ability("t.slow"), 5_000);
    slow.slow = Some(30);
    slow.resolve_gate = Some(true);
    let mut w = world(vec![]);
    w.apply_aura(FOE, ME, &root);
    w.apply_aura(FOE, ME, &slow);
    assert!(w.rooted(ME));
    assert_eq!(w.aura_slow(ME), None, "the slow waits for a full white bar");
    w.remove_aura(ME, ability("t.root"));
    w.fill_resolve_points(ME, resolve_bar::FULL);
    w.apply_aura(FOE, ME, &root);
    w.apply_aura(FOE, ME, &slow);
    assert!(!w.rooted(ME), "the root waits for an empty bar");
    assert_eq!(w.aura_slow(ME), Some(30));
}

#[test]
fn lifesteal_heals_the_attacker_for_its_share_with_talent_bonuses() {
    // Leeching Strike's action has HealthStealPercentage 0.5: 500 per mille.
    let mut hit = strike("t.leech", 1_000, vec![]);
    hit.lifesteal = 500;
    let mut w = world(vec![hit]);
    w.units[0].hp = 50_000;
    use_(&mut w, ME, "t.leech");
    assert_eq!(hp(&w, ME), 50_500);

    // +10% lifesteal added (Focused Insight): 500 + 100 = 600 per mille.
    let mut tal = AuraDef::new(ability("t.leech_talent"), PERMANENT);
    tal.meta = vec![MetaMod {
        abilities: vec![ability("t.leech")],
        tags: vec![],
        stat: MetaStat::LifestealFixed,
        value: 100,
    }];
    w.apply_aura(ME, ME, &tal);
    w.units[0].hp = 50_000;
    use_(&mut w, ME, "t.leech");
    assert_eq!(hp(&w, ME), 50_600);

    // +100% lifesteal (Parasitism): (500 + 100) * 2 = 1,200 per mille.
    let mut pct = AuraDef::new(ability("t.leech_pct"), PERMANENT);
    pct.meta = vec![MetaMod {
        abilities: vec![ability("t.leech")],
        tags: vec![],
        stat: MetaStat::LifestealPercent,
        value: 1_000,
    }];
    w.apply_aura(ME, ME, &pct);
    w.units[0].hp = 50_000;
    use_(&mut w, ME, "t.leech");
    assert_eq!(hp(&w, ME), 51_200);

    // A periodic tick's own lifesteal share heals its source on each tick.
    let mut dot = AuraDef::new(ability("t.dot"), 3_000);
    dot.positive = false;
    dot.tick = Some(AuraTick {
        every: 1_000,
        amount: 1_000,
        heal: false,
        attack: Attack::Tech,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 500,
        max_health_share: 0,
    });
    let mut w2 = world(vec![strike("t.apply", 0, vec![on_target(dot)])]);
    w2.units[0].hp = 50_000;
    use_(&mut w2, ME, "t.apply");
    run(&mut w2, 1_000);
    assert_eq!(hp(&w2, ME), 50_500);
}

#[test]
fn conditional_damage_talents_check_target_health_and_debuff_tags() {
    let mut dots = AuraDef::new(ability("t.cond"), PERMANENT);
    let m = |stat, value| MetaMod {
        abilities: vec![ability("t.hit")],
        tags: vec![],
        stat,
        value,
    };
    dots.meta = vec![
        m(MetaStat::DamageLowHealth, 250),
        m(MetaStat::DamageVsBleeding, 250),
        m(MetaStat::DamageVsBurning, 250),
        m(MetaStat::DamageVsAccuracyReduced, 150),
    ];
    let mut w = world(vec![strike("t.hit", 1_000, vec![])]);
    w.apply_aura(ME, ME, &dots);
    let hit = |w: &mut World| {
        let before = hp(w, FOE);
        use_(w, ME, "t.hit");
        before - hp(w, FOE)
    };
    // Full health, no debuffs: normal damage.
    assert_eq!(hit(&mut w), 1_000);
    // Below 30% of max health: +25%.
    w.units[1].hp = 29_000;
    assert_eq!(hit(&mut w), 1_250);
    w.units[1].hp = 30_000;
    assert_eq!(hit(&mut w), 1_000);
    w.units[1].hp = 100_000;
    // Bleed, burn and accuracy-reduced tags each add their share.
    let mut bleed = AuraDef::new(ability("t.bleed"), 10_000);
    bleed.tags = vec![aura::TAG_DEBUFF_BLEED];
    w.apply_aura(ME, FOE, &bleed);
    assert_eq!(hit(&mut w), 1_250);
    let mut burn = AuraDef::new(ability("t.burn"), 10_000);
    burn.tags = vec![aura::TAG_DEBUFF_BURN];
    w.apply_aura(ME, FOE, &burn);
    assert_eq!(hit(&mut w), 1_500);
    let mut unsteady = AuraDef::new(ability("t.unsteady"), 10_000);
    unsteady.tags = vec![aura::TAG_DEBUFF_ACCURACY_REDUCED];
    w.apply_aura(ME, FOE, &unsteady);
    assert_eq!(hit(&mut w), 1_650);
    // Low health stacks with all three.
    w.units[1].hp = 10_000;
    assert_eq!(hit(&mut w), 1_900);
}

#[test]
fn aoe_radius_talent_widens_the_abilitys_sphere() {
    let mut aoe = AbilityDef::instant(ability("t.aoe"), 1_000, 400);
    aoe.on_gcd = false;
    aoe.aoe = AoE::Sphere {
        radius_cm: 510,
        max_targets: 8,
    };
    let mut w = world(vec![aoe]);
    // A third foe 520 cm from the target: outside 510 cm, inside 610 cm.
    let far = EntityId(3);
    let mut third = Unit::new(far, 100_000, [0, 820, 0], true);
    third.target = Some(ME);
    w.units.push(third);
    for u in &mut w.units {
        u.stats = Stats {
            defence: 0,
            crit: 0,
            armour: 0,
            resist: 0,
            shield: 0,
            ..Stats::PLAYER
        };
    }
    use_(&mut w, ME, "t.aoe");
    assert_eq!(hp(&w, far), 100_000);
    let mut tal = AuraDef::new(ability("t.aoe_talent"), PERMANENT);
    tal.meta = vec![MetaMod {
        abilities: vec![ability("t.aoe")],
        tags: vec![],
        stat: MetaStat::AoeRadius,
        value: 100,
    }];
    w.apply_aura(ME, ME, &tal);
    use_(&mut w, ME, "t.aoe");
    assert_eq!(hp(&w, far), 99_000);
}

#[test]
fn a_tick_reaction_builds_charges_on_named_ticks() {
    use crate::aura::{Deed, On, Reaction, Whom};
    let mut barrier = AuraDef::new(ability("t.barrier"), 10_000);
    barrier.charges = Some((1, 4));
    barrier.tick = Some(AuraTick {
        every: 1_000,
        amount: 0,
        heal: true,
        attack: Attack::Force,
        damage_type: DamageType::Internal,
        can_crit: false,
        lifesteal: 0,
        max_health_share: 0,
    });
    for n in [2, 4, 6] {
        barrier.reactions.push(Reaction {
            on: On::Tick,
            every: 0,
            checks: vec![Check::TickNumber(n)],
            to: Whom::Wearer,
            deeds: vec![Deed::Charges { tags: vec![], n: 1 }],
        });
    }
    let mut w = world(vec![]);
    w.apply_aura(ME, ME, &barrier);
    let charges = |w: &World| {
        w.auras_on(ME)
            .find(|a| a.def.id == ability("t.barrier"))
            .unwrap()
            .charges
    };
    run(&mut w, 1_100);
    assert_eq!(charges(&w), 1);
    run(&mut w, 1_000);
    assert_eq!(charges(&w), 2);
    run(&mut w, 1_000);
    assert_eq!(charges(&w), 2);
    run(&mut w, 1_000);
    assert_eq!(charges(&w), 3);
    run(&mut w, 2_000);
    assert_eq!(charges(&w), 4);
}

#[test]
fn if_charges_matches_its_exact_count() {
    use crate::aura::{Deed, On, Reaction, Whom};
    let mut base = AuraDef::new(ability("t.base"), 5_000);
    base.charges = Some((2, 4));
    base.reactions.push(Reaction {
        on: On::Removed,
        every: 0,
        checks: vec![Check::Charges(1)],
        to: Whom::Wearer,
        deeds: vec![Deed::Apply(Box::new(AuraDef::new(ability("t.low"), 5_000)))],
    });
    base.reactions.push(Reaction {
        on: On::Removed,
        every: 0,
        checks: vec![Check::Charges(2)],
        to: Whom::Wearer,
        deeds: vec![Deed::Apply(Box::new(AuraDef::new(
            ability("t.high"),
            5_000,
        )))],
    });
    let mut w = world(vec![]);
    w.apply_aura(ME, ME, &base);
    w.remove_aura(ME, ability("t.base"));
    let has = |w: &World, n: &str| w.auras_on(ME).any(|a| a.def.id == ability(n));
    assert!(!has(&w, "t.low"));
    assert!(has(&w, "t.high"));
}

// An enemy's passives.

/// A passive that asks for a script's event at half health, and one that
/// raises its health.
fn boss_passives() -> std::sync::Arc<[AuraDef]> {
    let mut phase = AuraDef::new(ability("t.phase"), PERMANENT);
    phase.hidden = true;
    phase.reactions = vec![reaction(
        On::DamageTaken,
        vec![Check::Health {
            who: Whom::Wearer,
            cmp: 5,
            per_mille: 500,
            negated: false,
        }],
        Whom::Wearer,
        vec![
            Deed::Hook {
                script: Some(7),
                event: "phase_two".into(),
                on_target: false,
            },
            Deed::RemoveSelf,
        ],
    )];
    let mut tough = AuraDef::new(ability("t.tough"), PERMANENT);
    tough.stats = vec![(Stat::MaxHealth, 100)];
    vec![phase, tough].into()
}

fn hooks(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Hook { event, script: Some(7), .. } if event == "phase_two"))
        .count()
}

#[test]
fn an_enemys_passives_go_on_when_struck_and_run_its_script_at_half_health() {
    let mut w = world(vec![strike("t.hit", 30_000, vec![])]);
    w.unit_mut(FOE).unwrap().passives = boss_passives();
    assert_eq!(w.auras_on(FOE).count(), 0);
    let first = use_(&mut w, ME, "t.hit");
    assert_eq!(w.auras_on(FOE).count(), 2);
    assert_eq!(w.unit(FOE).unwrap().max_hp, 110_000);
    assert_eq!(hp(&w, FOE), 80_000);
    assert_eq!(hooks(&first), 0);
    // 50,000 of 110,000 is under half, and it happens once.
    assert_eq!(hooks(&use_(&mut w, ME, "t.hit")), 1);
    assert_eq!(hooks(&use_(&mut w, ME, "t.hit")), 0);
    // The next fight starts over.
    w.settle(FOE);
    assert_eq!(w.auras_on(FOE).count(), 0);
    assert_eq!(w.unit(FOE).unwrap().max_hp, 100_000);
    w.unit_mut(FOE).unwrap().hp = 60_000;
    assert_eq!(hooks(&use_(&mut w, ME, "t.hit")), 1);
}

#[test]
fn a_killing_blow_starts_no_phase_and_a_respawn_brings_the_passives_back() {
    let mut w = world(vec![strike("t.kill", 200_000, vec![])]);
    w.unit_mut(FOE).unwrap().passives = boss_passives();
    assert_eq!(hooks(&use_(&mut w, ME, "t.kill")), 0);
    assert!(!w.unit(FOE).unwrap().alive());
    w.reset_unit_for_respawn(FOE);
    assert_eq!(w.unit(FOE).unwrap().max_hp, 100_000);
    w.rouse(FOE);
    assert_eq!(w.auras_on(FOE).count(), 2);
}

#[test]
fn an_attack_an_enemys_passive_sets_off_strikes_its_foe() {
    let mut burst = strike("t.burst", 10_000, vec![]);
    burst.target_rule = TargetRule::Enemy;
    let mut w = world(vec![strike("t.hit", 1_000, vec![]), burst]);
    let mut p = AuraDef::new(ability("t.answer"), PERMANENT);
    p.reactions = vec![reaction(
        On::DamageTaken,
        vec![],
        Whom::Wearer,
        vec![Deed::Execute(ability("t.burst"))],
    )];
    w.unit_mut(FOE).unwrap().passives = vec![p].into();
    use_(&mut w, ME, "t.hit");
    assert_eq!(hp(&w, FOE), 99_000);
    assert_eq!(hp(&w, ME), 90_000);
}
