//! Tests of the rule switches one by one, aiming, headshots and cover.

use play::{AbilityId, Aim, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms, Pool};

use crate::aura::{AuraDef, AuraUse, Deed, On, PERMANENT, Reaction, Whom};
use crate::resolve::{Attack, Rng, Stats};
use crate::{
    AbilityDef, AoE, BLOCK_DEBT_MAX, COVER_COOLDOWN_MS, COVER_ROLL_RANGE_CM, CoverOrder,
    CoverPoint, DamageFormula, Event, GCD, Heal, PeriodicEffect, Refusal, Rules, SightHook,
    StackKind, TICK, Travel, Unit, World,
};

const ME: EntityId = EntityId(1);
const FOE: EntityId = EntityId(2);
const OTHER: EntityId = EntityId(3);

const SHOT: AbilityId = AbilityId(1);
const CAST: AbilityId = AbilityId(2);
const BOLT: AbilityId = AbilityId(3);
const SWING: AbilityId = AbilityId(4);
const AREA: AbilityId = AbilityId(5);
const FORCE: AbilityId = AbilityId(6);
const DOT: AbilityId = AbilityId(7);
const HEAL: AbilityId = AbilityId(8);
const CHANNEL: AbilityId = AbilityId(9);
const DOUBLE: AbilityId = AbilityId(10);
const TECH: AbilityId = AbilityId(11);
const FOE_CAST: AbilityId = AbilityId(20);
const FOE_HIT: AbilityId = AbilityId(21);

/// Certain hits and no criticals, so nothing draws a random number.
const FLAT: Stats = Stats {
    accuracy: 1_000,
    defence: 0,
    resist: 0,
    crit: 0,
    ..Stats::PLAYER
};

/// A player and an enemy three metres apart, with `rules` on.
fn field(rules: Rules) -> World {
    let mut w = World {
        rules,
        ..Default::default()
    };
    let mut me = Unit::new(ME, 100_000, [0, 0, 0], false);
    me.stats = FLAT;
    me.target = Some(FOE);
    let mut foe = Unit::new(FOE, 100_000, [0, 300, 0], true);
    foe.stats = FLAT;
    foe.facing_deg = 180;
    w.units = vec![me, foe];

    let def = |id: AbilityId, attack: Attack, range: i32| {
        let mut d = AbilityDef::instant(id, 1_000, range);
        d.attack = attack;
        d
    };
    let shot = def(SHOT, Attack::Ranged, 3_000);
    let mut cast = def(CAST, Attack::Ranged, 3_000);
    cast.activation = Some(Activation::Cast { ms: 1_000 });
    let mut bolt = def(BOLT, Attack::Ranged, 3_000);
    bolt.travel = Some(Travel {
        ms: 500,
        cm_per_s: 0,
    });
    let swing = def(SWING, Attack::Melee, 400);
    let mut area = def(AREA, Attack::Ranged, 3_000);
    area.aoe = AoE::Sphere {
        radius_cm: 500,
        max_targets: 8,
    };
    let force = def(FORCE, Attack::Force, 3_000);
    let mut dot = def(DOT, Attack::Tech, 3_000);
    dot.periodic = Some(PeriodicEffect {
        tick_amount: 1_000,
        interval_ms: 1_000,
        duration_ms: 1_500,
        is_heal: false,
    });
    let mut heal = AbilityDef::healing(
        HEAL,
        Heal {
            coefficient: 0.0,
            standard_health: 100.0,
            share: (0.1, 0.1),
        },
        0,
    );
    heal.attack = Attack::Tech;
    let mut channel = def(CHANNEL, Attack::Ranged, 3_000);
    channel.activation = Some(Activation::channel(2_000, 1_000, false));
    // One follow-up and one off-hand strike.
    let mut double = def(DOUBLE, Attack::Ranged, 3_000);
    double.follow_ups = vec![1_000];
    double.off_hand = vec![DamageFormula {
        coefficient: 0.0,
        share: (0.0, 0.0),
        amount_modifier: 0.0,
        standard_health: 0.0,
        weapon: (10.0, 10.0),
        percent: 100,
    }];
    let tech = def(TECH, Attack::Tech, 3_000);
    let mut foe_cast = def(FOE_CAST, Attack::Force, 3_000);
    foe_cast.activation = Some(Activation::Cast { ms: 1_000 });
    foe_cast.interruptible = true;
    let foe_hit = def(FOE_HIT, Attack::Ranged, 3_000);
    w.abilities = vec![
        shot, cast, bolt, swing, area, force, dot, heal, channel, double, tech, foe_cast, foe_hit,
    ];
    w
}

/// The same field with a player who fights at range.
fn gunner(rules: Rules) -> World {
    let mut w = field(rules);
    w.units[0].ranged_style = true;
    w
}

fn run(w: &mut World, ms: Ms) -> Vec<Event> {
    let mut events = vec![];
    for _ in 0..ms / TICK {
        w.step(&[]);
        events.extend(w.events.iter().cloned());
    }
    events
}

fn go(w: &mut World, intent: Intent) -> Vec<Event> {
    w.step(&[(ME, intent)]);
    w.events.clone()
}

fn uses(w: &mut World, ability: AbilityId) -> Vec<Event> {
    go(
        w,
        Intent::Use {
            ability,
            aim: Aim::Target(FOE),
        },
    )
}

fn headshot(events: &[Event]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, Event::Headshot { by: ME, on: FOE }))
}

fn only(set: impl FnOnce(&mut Rules)) -> Rules {
    let mut r = Rules::default();
    set(&mut r);
    r
}

fn each_alone() -> Vec<Rules> {
    vec![
        only(|r| r.dodge = true),
        only(|r| r.block = true),
        only(|r| r.light_heavy = true),
        only(|r| r.bash = true),
        only(|r| r.break_free = true),
        only(|r| r.off_balance = true),
        only(|r| r.sprint = true),
        only(|r| r.free_aim = true),
        only(|r| r.aim_bonus = true),
        only(|r| r.headshots = true),
    ]
}

// --- The switches ---------------------------------------------------------

/// Tries each extra in a world of its own, and answers which ones worked.
fn observed(rules: Rules) -> Rules {
    let mut seen = Rules::default();

    let mut w = field(rules);
    go(&mut w, Intent::Dodge { x: 1.0, y: 0.0 });
    seen.dodge = w.unit(ME).unwrap().dodge.is_some();
    // The roll starts to move on the tick after its first.
    w.step(&[]);
    assert_eq!(w.unit(ME).unwrap().position != [0, 0, 0], seen.dodge);

    let mut w = field(rules);
    go(&mut w, Intent::Block(true));
    seen.block = w.unit(ME).unwrap().blocking;

    let mut w = field(rules);
    go(
        &mut w,
        Intent::LightAttack {
            ability: SWING,
            aim: Aim::Target(FOE),
        },
    );
    let light = w.unit(FOE).unwrap().hp < 100_000;
    go(&mut w, Intent::HeavyChargeStart);
    assert_eq!(w.unit(ME).unwrap().heavy_charge_started_at.is_some(), light);
    seen.light_heavy = light;

    let mut w = field(rules);
    seen.bash = go(&mut w, Intent::Bash)
        .iter()
        .any(|e| matches!(e, Event::Bashed { .. }));

    let mut w = field(rules);
    w.stun(FOE, ME, FOE_HIT, 3_000);
    go(&mut w, Intent::BreakFree);
    seen.break_free = !w.unit(ME).unwrap().staggered(w.now);

    let mut w = field(rules);
    seen.off_balance = w.apply_off_balance(FOE, ME);

    let mut w = field(rules);
    let walk = w.speed_of(ME);
    go(&mut w, Intent::Sprint(true));
    seen.sprint = w.speed_of(ME) > walk;

    let mut w = field(rules);
    let away = go(
        &mut w,
        Intent::Use {
            ability: SHOT,
            aim: Aim::Facing([0.0, -1.0, 0.0]),
        },
    );
    seen.free_aim = away.iter().any(|e| matches!(e, Event::Whiffed { .. }));

    let mut w = gunner(rules);
    go(&mut w, Intent::Aim(true));
    assert!(w.unit(ME).unwrap().aiming);
    go(&mut w, Intent::Move { x: 1.0, y: 0.0 });
    seen.aim_bonus = w.unit(ME).unwrap().position[0] == w.speed_of(ME) / 2;

    let mut w = field(rules);
    go(&mut w, Intent::HeadAim(Some(FOE)));
    seen.headshots = headshot(&uses(&mut w, SHOT));
    seen
}

#[test]
fn each_switch_turns_on_only_its_own_rule() {
    assert_eq!(observed(Rules::default()), Rules::default());
    for rules in each_alone() {
        assert_eq!(observed(rules), rules);
        assert!(rules.any());
    }
    let all = Rules::all_extras();
    assert!(!all.headshots);
    assert_eq!(observed(all), all);
}

#[test]
fn a_camera_without_blocking_plays_exactly_as_classic() {
    let camera = Rules {
        block: true,
        ..Default::default()
    };
    let (mut a, mut b) = (gunner(Rules::default()), gunner(camera));
    for w in [&mut a, &mut b] {
        for u in &mut w.units {
            u.stats = Stats::PLAYER;
        }
        w.units[0].can_take_cover = true;
        w.set_cover_points(vec![spot([400, 0, 0], 0)]);
    }
    for i in 0..1_200u32 {
        let mut intents = match i % 97 {
            3 => vec![Intent::Use {
                ability: SHOT,
                aim: Aim::Facing([0.0, -1.0, 0.0]),
            }],
            10 => vec![Intent::Aim(true), Intent::HeadAim(Some(FOE))],
            20 => vec![Intent::Use {
                ability: DOUBLE,
                aim: Aim::Target(FOE),
            }],
            30 => vec![Intent::Cover(CoverOrder::Toggle)],
            40 => vec![
                Intent::Dodge { x: 1.0, y: 0.0 },
                Intent::Bash,
                Intent::BreakFree,
                Intent::Sprint(true),
                Intent::HeavyChargeStart,
                Intent::LightAttack {
                    ability: SHOT,
                    aim: Aim::None,
                },
            ],
            50 => vec![Intent::Use {
                ability: BOLT,
                aim: Aim::None,
            }],
            70..=75 => vec![Intent::Move { x: 1.0, y: 0.0 }],
            80 => vec![Intent::Aim(false), Intent::Jump],
            _ => vec![],
        }
        .into_iter()
        .map(|x| (ME, x))
        .collect::<Vec<_>>();
        if i % 61 == 0 {
            intents.push((
                FOE,
                Intent::Use {
                    ability: if i % 2 == 0 { FOE_CAST } else { FOE_HIT },
                    aim: Aim::Target(ME),
                },
            ));
        }
        a.step(&intents);
        b.step(&intents);
        assert_eq!(a.events, b.events, "tick {i}");
        assert_eq!(a.hash(), b.hash(), "tick {i}");
    }
    assert!(a.unit(FOE).unwrap().hp < 100_000, "a fight took place");
}

#[test]
fn switching_a_rule_off_midway_leaves_nothing_behind() {
    let all = Rules {
        headshots: true,
        ..Rules::all_extras()
    };
    let without = |set: fn(&mut Rules)| {
        let mut r = all;
        set(&mut r);
        r
    };
    // The rule itself going off, then every rule at once.
    for off in [without(|r| r.dodge = false), Rules::default()] {
        let mut w = field(all);
        go(&mut w, Intent::Dodge { x: 1.0, y: 0.0 });
        w.set_rules(off);
        let u = w.unit(ME).unwrap();
        assert!(u.dodge.is_none());
        assert_eq!((u.dodge_iframes_until, u.dodge_cd_until), (0, 0));
        let at = u.position;
        run(&mut w, 500);
        assert_eq!(w.unit(ME).unwrap().position, at);
    }
    for off in [without(|r| r.block = false), Rules::default()] {
        let mut w = field(all);
        go(&mut w, Intent::Block(true));
        w.set_rules(off);
        assert!(!w.unit(ME).unwrap().blocking);
    }
    for off in [without(|r| r.light_heavy = false), Rules::default()] {
        let mut w = field(all);
        go(&mut w, Intent::HeavyChargeStart);
        w.set_rules(off);
        assert_eq!(w.unit(ME).unwrap().heavy_charge_started_at, None);
    }
    for off in [without(|r| r.sprint = false), Rules::default()] {
        let mut w = field(all);
        let walk = w.speed_of(ME);
        go(&mut w, Intent::Sprint(true));
        w.set_rules(off);
        assert!(!w.unit(ME).unwrap().action_sprinting);
        assert_eq!(w.speed_of(ME), walk);
    }
    for off in [without(|r| r.off_balance = false), Rules::default()] {
        let mut w = field(all);
        assert!(w.apply_off_balance(FOE, ME));
        w.set_rules(off);
        let foe = w.unit(FOE).unwrap();
        assert_eq!(
            (foe.off_balance_until, foe.off_balance_immune_until),
            (0, 0)
        );
    }
    for off in [without(|r| r.aim_bonus = false), Rules::default()] {
        let mut w = gunner(all);
        go(&mut w, Intent::Aim(true));
        w.set_rules(off);
        assert!(!w.unit(ME).unwrap().aiming);
    }
    for off in [without(|r| r.headshots = false), Rules::default()] {
        let mut w = field(all);
        go(&mut w, Intent::HeadAim(Some(FOE)));
        uses(&mut w, BOLT);
        w.set_rules(off);
        assert_eq!(w.unit(ME).unwrap().head_aim, None);
        assert!(!headshot(&run(&mut w, 600)), "not from the bolt either");
    }
    // Cooldowns go with their own rule, and not before.
    let mut w = field(all);
    go(&mut w, Intent::Dodge { x: 1.0, y: 0.0 });
    run(&mut w, 600);
    go(&mut w, Intent::Bash);
    let dodge = w.unit(ME).unwrap().dodge_cd_until;
    assert!(dodge > 0);
    w.set_rules(without(|r| r.bash = false));
    assert_eq!(w.unit(ME).unwrap().bash_cd_until, 0);
    assert_eq!(w.unit(ME).unwrap().dodge_cd_until, dodge);
    w.set_rules(only(|r| r.free_aim = true));
    assert_eq!(w.unit(ME).unwrap().dodge_cd_until, 0);
}

#[test]
fn light_attacks_without_free_aim_go_to_the_target() {
    let light = |w: &mut World| {
        go(
            w,
            Intent::LightAttack {
                ability: SWING,
                aim: Aim::Facing([0.0, -1.0, 0.0]),
            },
        )
    };
    let mut w = field(only(|r| r.light_heavy = true));
    light(&mut w);
    assert_eq!(w.unit(FOE).unwrap().hp, 99_000, "facing away still hits");
    // With nothing to strike it is refused, and the next tap is not held up.
    for (target, why) in [(None, Refusal::NoTarget), (Some(FOE), Refusal::OutOfRange)] {
        let mut w = field(only(|r| r.light_heavy = true));
        w.units[0].target = target;
        w.units[1].position = [0, 2_000, 0];
        let events = light(&mut w);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Refused { why: x, .. } if *x == why))
        );
        assert_eq!(w.unit(ME).unwrap().light_attack_cd_until, 0);
    }
}

// --- What blocking costs ---------------------------------------------------

/// Focus or Rage with `current` hundredths in it.
fn focus(current: i64) -> Pool {
    Pool::new(current, 1_200, 0, 0)
}

/// A player with `pool` who has just raised a block.
fn guard_up(pool: Pool) -> World {
    let mut w = field(only(|r| r.block = true));
    w.units[0].resource = pool;
    go(&mut w, Intent::Block(true));
    w
}

/// The same player once the first 250 ms of the block are over.
fn blocker(pool: Pool) -> World {
    let mut w = guard_up(pool);
    run(&mut w, 300);
    w
}

/// The enemy uses `ability` on the player, without waiting.
fn struck_with(w: &mut World, ability: AbilityId) -> Vec<Event> {
    w.units[1].gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability,
            aim: Aim::Target(ME),
        },
    )]);
    w.events.clone()
}

fn struck(w: &mut World) -> Vec<Event> {
    struck_with(w, FOE_HIT)
}

fn blocked(events: &[Event]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, Event::Blocked { on: ME, .. }))
}

fn built(events: &[Event]) -> Option<i64> {
    events.iter().find_map(|e| match e {
        Event::BlockBuilt { who: ME, amount } => Some(*amount),
        _ => None,
    })
}

fn owed(w: &World) -> (i64, i64) {
    let me = w.unit(ME).unwrap();
    (me.resource.current, me.resource_debt)
}

/// A player with no Focus who owes `hits` points for that many blocked hits.
fn in_debt(hits: i64) -> World {
    let mut w = blocker(focus(0));
    for _ in 0..hits {
        assert!(blocked(&struck(&mut w)));
        run(&mut w, 300);
    }
    assert_eq!(owed(&w), (0, hits * 100));
    w
}

#[test]
fn each_class_resource_pays_for_a_blocked_hit() {
    for (pool, after) in [
        (Pool::new(10_000, 10_000, 0, 0), 9_000),
        (Pool::new(60_000, 60_000, 0, 0), 57_000),
        (focus(500), 400),
        (Pool::new(2_000, 10_000, 0, 0).inverted(), 3_000),
    ] {
        let mut w = blocker(pool);
        assert!(blocked(&struck(&mut w)));
        assert_eq!(owed(&w), (after, 0));
        // Another hit within 250 ms is blocked for nothing.
        assert!(blocked(&struck(&mut w)));
        assert_eq!(owed(&w), (after, 0));
    }
}

#[test]
fn a_resource_that_cannot_pay_breaks_the_block() {
    for pool in [
        Pool::new(999, 10_000, 0, 0),
        Pool::new(2_999, 60_000, 0, 0),
        Pool::new(9_001, 10_000, 0, 0).inverted(),
    ] {
        let mut w = blocker(pool);
        let events = struck(&mut w);
        assert!(!blocked(&events));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::GuardBroken { who: ME, by: FOE }))
        );
        assert!(!w.unit(ME).unwrap().blocking);
        assert_eq!(owed(&w), (pool.current, 0), "nothing is spent or owed");
    }
}

#[test]
fn a_well_timed_block_is_free_or_builds_a_point() {
    for pool in [
        Pool::new(0, 10_000, 0, 0),
        Pool::new(0, 60_000, 0, 0),
        Pool::new(10_000, 10_000, 0, 0).inverted(),
    ] {
        let mut w = guard_up(pool);
        let events = struck(&mut w);
        assert!(blocked(&events));
        assert_eq!(built(&events), None);
        assert_eq!(owed(&w), (pool.current, 0));
    }
    let mut w = guard_up(focus(500));
    assert_eq!(built(&struck(&mut w)), Some(100));
    assert_eq!(built(&struck(&mut w)), None, "one point in 250 ms");
    assert_eq!(owed(&w), (600, 0));
    // A full bar builds nothing.
    let mut w = guard_up(focus(1_200));
    let events = struck(&mut w);
    assert!(blocked(&events));
    assert_eq!(built(&events), None);
}

#[test]
fn focus_borrows_three_points_and_the_fourth_hit_breaks_the_block() {
    let mut w = in_debt(3);
    assert_eq!(owed(&w).1, BLOCK_DEBT_MAX);
    let events = struck(&mut w);
    assert!(!blocked(&events));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::GuardBroken { who: ME, .. }))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Hit {
            on: ME,
            amount: 1_000,
            ..
        }
    )));
    assert!(!w.unit(ME).unwrap().blocking);
    assert_eq!(owed(&w), (0, BLOCK_DEBT_MAX));
    // Part of a point is paid, and only the rest is borrowed.
    let mut w = blocker(focus(40));
    struck(&mut w);
    assert_eq!(owed(&w), (0, 60));
}

#[test]
fn points_gained_later_pay_what_was_borrowed_first() {
    const BUILDER: AbilityId = AbilityId(30);
    let mut w = in_debt(2);
    let mut builder = AbilityDef::instant(BUILDER, 1_000, 400);
    builder.builds = 300;
    w.abilities.push(builder);
    go(&mut w, Intent::Block(false));
    uses(&mut w, BUILDER);
    assert_eq!(owed(&w), (100, 0));

    // An effect that restores points.
    let mut w = in_debt(2);
    w.run_deeds(ME, ME, SHOT, &[(Whom::Wearer, Deed::Resource(100))]);
    assert_eq!(owed(&w), (0, 100));
    w.run_deeds(ME, ME, SHOT, &[(Whom::Wearer, Deed::Resource(250))]);
    assert_eq!(owed(&w), (150, 0));

    // A full heavy attack, which gives three points.
    let mut w = in_debt(2);
    go(&mut w, Intent::Block(false));
    w.rules.light_heavy = true;
    go(
        &mut w,
        Intent::HeavyAttack {
            ability: SWING,
            aim: Aim::Target(FOE),
            charge_ms: 1_200,
            full: true,
        },
    );
    assert_eq!(owed(&w), (100, 0));

    // A well-timed block.
    let mut w = in_debt(2);
    go(&mut w, Intent::Block(false));
    // The last Perfect Block window was long ago.
    w.units[0].block_started_at = 0;
    go(&mut w, Intent::Block(true));
    assert_eq!(built(&struck(&mut w)), Some(100));
    assert_eq!(owed(&w), (0, 100));
}

#[test]
fn tapping_block_opens_one_perfect_block_window_a_second() {
    let mut w = blocker(focus(0));
    go(&mut w, Intent::Block(false));
    w.units[0].block_started_at = 0;
    let mut opened = std::collections::BTreeSet::new();
    let from = w.now;
    while w.now < from + 2_900 {
        go(&mut w, Intent::Block(true));
        opened.insert(w.unit(ME).unwrap().block_started_at);
        go(&mut w, Intent::Block(false));
        run(&mut w, 100);
    }
    assert_eq!(opened.len(), 3, "{opened:?}");
}

#[test]
fn borrowed_points_are_forgotten_after_the_fight() {
    let mut w = in_debt(2);
    w.units[1].target = Some(ME);
    run(&mut w, 100);
    assert_eq!(owed(&w), (0, 200), "still fighting");
    w.units[1].target = None;
    w.step(&[]);
    assert_eq!(owed(&w), (0, 0));

    let mut w = in_debt(2);
    assert!(crate::defeat::hurt_by_area(&mut w, ME, FOE_HIT, 200_000));
    assert_eq!(owed(&w).1, 0, "death");

    let mut w = in_debt(2);
    w.units[0].hp = 0;
    assert!(crate::defeat::revive(&mut w, ME, [0, 0, 0]));
    assert_eq!(owed(&w).1, 0, "revival");

    let mut w = in_debt(2);
    w.reset_unit_for_respawn(ME);
    assert_eq!(owed(&w).1, 0, "respawn");

    let mut w = in_debt(2);
    w.set_rules(Rules::default());
    assert_eq!(owed(&w).1, 0, "the rule goes off");
}

#[test]
fn only_a_players_blocked_hits_cost_anything() {
    // A companion.
    let mut w = blocker(focus(500));
    w.units[0].master = Some(OTHER);
    assert!(blocked(&struck(&mut w)));
    assert_eq!(owed(&w), (500, 0));
    // An enemy, whose pool is empty.
    let mut w = field(only(|r| r.block = true));
    run(&mut w, 300);
    w.units[1].blocking = true;
    let before = w.unit(FOE).unwrap().resource;
    assert!(
        uses(&mut w, SWING)
            .iter()
            .any(|e| matches!(e, Event::Blocked { on: FOE, .. }))
    );
    let foe = w.unit(FOE).unwrap();
    assert!(foe.blocking);
    assert_eq!(foe.resource.current, before.current);
    assert_eq!(foe.resource_debt, 0);
}

#[test]
fn one_attack_costs_one_blocked_hit() {
    // Follow-ups, off-hand strikes and damage over time cost nothing more.
    for ability in [DOUBLE, DOT] {
        let mut w = blocker(Pool::new(10_000, 10_000, 0, 0));
        assert!(blocked(&struck_with(&mut w, ability)));
        assert_eq!(owed(&w), (9_000, 0));
        run(&mut w, 2_000);
        assert_eq!(owed(&w), (9_000, 0), "{ability:?}");
    }
}

// --- Attacks along a direction ---------------------------------------------

const UP: [f32; 3] = [0.0, 0.0, 1.0];
const DOWN: [f32; 3] = [0.0, 0.0, -1.0];
const AHEAD: [f32; 3] = [0.0, 1.0, 0.0];
const BEHIND: [f32; 3] = [0.0, -1.0, 0.0];

fn along(w: &mut World, ability: AbilityId, dir: [f32; 3]) -> Vec<Event> {
    go(
        w,
        Intent::Use {
            ability,
            aim: Aim::Facing(dir),
        },
    )
}

fn hit_foe(events: &[Event]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, Event::Hit { on: FOE, .. }))
}

fn whiffs(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Whiffed { by: ME, .. }))
        .count()
}

fn refused(events: &[Event]) -> Option<Refusal> {
    events.iter().find_map(|e| match e {
        Event::Refused { by: ME, why, .. } => Some(*why),
        _ => None,
    })
}

/// A field with free aim, where nobody is targeted.
fn range() -> World {
    let mut w = field(only(|r| r.free_aim = true));
    w.units[0].target = None;
    w
}

fn change(w: &mut World, ability: AbilityId, set: impl FnOnce(&mut AbilityDef)) {
    set(w.abilities.iter_mut().find(|d| d.id == ability).unwrap());
}

#[test]
fn a_shot_at_the_sky_or_the_floor_costs_but_gives_nothing() {
    for (dir, line) in [(UP, [0, 0, 1_000]), (DOWN, [0, 0, -1_000])] {
        let mut w = range();
        w.units[0].resource = Pool::new(5_000, 10_000, 0, 0);
        change(&mut w, SHOT, |d| {
            d.cost = 300;
            d.builds = 100;
            d.cooldown = 5_000;
            d.stack_gain = Some((StackKind::UpperHand, 1));
            let mut own = AuraDef::new(AbilityId(40), 5_000);
            own.positive = true;
            d.auras = vec![
                AuraUse {
                    aura: own,
                    on_self: true,
                    whom: None,
                },
                AuraUse {
                    aura: AuraDef::new(AbilityId(41), 5_000),
                    on_self: false,
                    whom: None,
                },
            ];
        });
        // A passive that gives points whenever an ability is used.
        let mut passive = AuraDef::new(AbilityId(42), PERMANENT);
        passive.reactions = vec![Reaction {
            on: On::AbilityUsed,
            every: 0,
            checks: vec![],
            to: Whom::Wearer,
            deeds: vec![Deed::Resource(500)],
        }];
        w.apply_aura(ME, ME, &passive);
        let stacks = |w: &World| w.unit(ME).unwrap().stacks[StackKind::UpperHand.index()].count;

        let events = along(&mut w, SHOT, dir);
        assert!(events.iter().any(|e| matches!(e, Event::Used { .. })));
        assert_eq!(whiffs(&events), 1);
        assert_eq!(w.free_shot(ME), Some(line));
        assert_eq!(w.unit(ME).unwrap().resource.current, 4_700);
        assert!(w.unit(ME).unwrap().gcd_until > w.now);
        assert_eq!(stacks(&w), 0);
        assert!(!w.auras.iter().any(|a| a.def.id != AbilityId(42)));
        assert_eq!(w.unit(FOE).unwrap().hp, 100_000);
        assert!(!w.unit(ME).unwrap().in_combat);
        assert!(!w.unit(FOE).unwrap().in_combat);
        run(&mut w, GCD);
        assert_eq!(refused(&along(&mut w, SHOT, dir)), Some(Refusal::Cooling));

        // The same shot at the enemy gives everything.
        run(&mut w, 5_000);
        assert!(hit_foe(&along(&mut w, SHOT, AHEAD)));
        assert_eq!(w.free_shot(ME), None);
        assert_eq!(
            w.unit(ME).unwrap().resource.current,
            4_700 - 300 + 100 + 500
        );
        assert_eq!(stacks(&w), 1);
        assert!(w.auras.iter().any(|a| a.def.id == AbilityId(41)));
    }
}

#[test]
fn a_ranged_line_strikes_who_is_on_it() {
    for (at, dir, hits) in [
        // Straight above and straight below.
        ([0, 0, 1_000], UP, true),
        ([0, 0, -1_000], DOWN, true),
        ([0, 300, 0], UP, false),
        ([0, 300, 0], DOWN, false),
        // A camera above the shooter looks down at an enemy 2 m away.
        ([0, 200, 0], [0.0, 0.95, -0.31], true),
        // The line goes over the head of an enemy far away.
        ([0, 2_000, 0], [0.0, 0.94, 0.34], false),
        // Past the shoulder of an enemy, and well beside one.
        ([40, 300, 0], AHEAD, true),
        ([120, 300, 0], AHEAD, false),
        ([0, 300, 0], BEHIND, false),
        // Out of reach.
        ([0, 3_101, 0], AHEAD, false),
    ] {
        let mut w = range();
        w.units[1].position = at;
        let events = along(&mut w, SHOT, dir);
        assert_eq!(hit_foe(&events), hits, "{at:?} {dir:?}");
        assert_eq!(whiffs(&events), usize::from(!hits));
        assert_eq!(w.free_shot(ME).is_none(), hits);
    }
    // A wall stops the shot, and it still goes off.
    let mut w = range();
    w.sight = Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| true));
    assert_eq!(whiffs(&along(&mut w, SHOT, AHEAD)), 1);
}

#[test]
fn casts_channels_and_projectiles_go_off_at_nothing() {
    for (ability, ms, times) in [(BOLT, 600, 1), (CAST, 1_100, 1), (CHANNEL, 2_100, 2)] {
        let mut w = range();
        change(&mut w, ability, |d| d.builds = 100);
        let mut events = along(&mut w, ability, BEHIND);
        assert_eq!(refused(&events), None);
        // Turning to a target in the middle changes nothing.
        go(&mut w, Intent::SetTarget(Some(FOE)));
        assert_eq!(w.free_shot(ME), Some([0, -1_000, 0]));
        events.extend(run(&mut w, ms));
        assert_eq!(whiffs(&events), times, "{ability:?}");
        assert_eq!(w.free_shot(ME), Some([0, -1_000, 0]));
        assert_eq!(w.unit(ME).unwrap().resource.current, 0);
        assert_eq!(w.unit(FOE).unwrap().hp, 100_000);
        // An attack on a target ends it.
        run(&mut w, GCD);
        uses(&mut w, SHOT);
        assert_eq!(w.free_shot(ME), None);
    }
}

#[test]
fn areas_and_cones_follow_the_direction() {
    const CONE: AbilityId = AbilityId(31);
    let ready = || {
        let mut w = range();
        change(&mut w, AREA, |d| d.builds = 100);
        let mut cone = AbilityDef::instant(CONE, 1_000, 1_000);
        cone.attack = Attack::Ranged;
        cone.builds = 100;
        cone.aoe = AoE::Cone {
            range_cm: 1_000,
            half_arc_deg: 45,
            max_targets: 8,
        };
        w.abilities.push(cone);
        w
    };
    for (ability, dir, hits) in [
        (AREA, AHEAD, true),
        // The enemy stands within the blast's radius of the player, but the
        // blast does not go off there.
        (AREA, BEHIND, false),
        (AREA, UP, false),
        (CONE, AHEAD, true),
        // Not on the line, but inside the cone around it.
        (CONE, [0.6, 0.8, 0.0], true),
        // The player still faces the enemy.
        (CONE, BEHIND, false),
        (CONE, UP, false),
        (CONE, DOWN, false),
    ] {
        let mut w = ready();
        let events = along(&mut w, ability, dir);
        assert_eq!(refused(&events), None);
        assert_eq!(hit_foe(&events), hits, "{ability:?} {dir:?}");
        assert_eq!(whiffs(&events), usize::from(!hits));
        let built = if hits { 100 } else { 0 };
        assert_eq!(w.unit(ME).unwrap().resource.current, built);
    }
}

#[test]
fn leaps_pulls_and_harmless_abilities_need_somebody() {
    let sets: [fn(&mut AbilityDef); 3] = [
        |d| d.leap = true,
        |d| d.pull = true,
        |d| {
            d.damage = 0;
            d.stun = 1_000;
        },
    ];
    for set in sets {
        let mut w = range();
        change(&mut w, SHOT, set);
        for dir in [UP, DOWN, BEHIND] {
            assert_eq!(
                refused(&along(&mut w, SHOT, dir)),
                Some(Refusal::NoTarget),
                "{dir:?}"
            );
        }
        let me = w.unit(ME).unwrap();
        assert_eq!(me.gcd_until, 0);
        assert!(me.leaping.is_none());
        assert_eq!(w.free_shot(ME), None);
        assert_eq!(refused(&along(&mut w, SHOT, AHEAD)), None);
    }
    // Damage over time alone is damage.
    let mut w = range();
    change(&mut w, DOT, |d| d.damage = 0);
    assert_eq!(whiffs(&along(&mut w, DOT, UP)), 1);
    // What a player does to themselves needs no target.
    let mut w = range();
    w.units[0].hp = 50_000;
    assert_eq!(refused(&along(&mut w, HEAL, UP)), None);
    assert!(w.unit(ME).unwrap().hp > 50_000);
    assert_eq!(w.free_shot(ME), None);
}

#[test]
fn light_and_heavy_attacks_go_along_a_direction() {
    let rules = only(|r| {
        r.free_aim = true;
        r.light_heavy = true;
    });
    for (ability, dir, line) in [
        (SHOT, UP, [0, 0, 1_000]),
        (SHOT, DOWN, [0, 0, -1_000]),
        (SWING, BEHIND, [0, -1_000, 0]),
    ] {
        let mut w = field(rules);
        let aim = Aim::Facing(dir);
        assert_eq!(whiffs(&go(&mut w, Intent::LightAttack { ability, aim })), 1);
        assert_eq!(w.free_shot(ME), Some(line));
        let heavy = |aim| Intent::HeavyAttack {
            ability,
            aim,
            charge_ms: 1_400,
            full: true,
        };
        assert_eq!(whiffs(&go(&mut w, heavy(aim))), 1);
        assert_eq!(w.free_shot(ME), Some(line));
        assert_eq!(w.unit(ME).unwrap().resource.current, 0);
        assert_eq!(w.unit(FOE).unwrap().hp, 100_000);
        go(&mut w, heavy(Aim::Facing(AHEAD)));
        assert_eq!(w.free_shot(ME), None);
        assert_eq!(w.unit(ME).unwrap().resource.current, 1_800);
        assert!(w.unit(FOE).unwrap().hp < 100_000);
    }
}

#[test]
fn without_free_aim_an_attack_still_needs_its_target() {
    for (target, at, why) in [
        (None, 300, Refusal::NoTarget),
        (Some(FOE), 3_101, Refusal::OutOfRange),
    ] {
        let mut w = field(Rules::default());
        w.units[0].target = target;
        w.units[1].position = [0, at, 0];
        for dir in [UP, DOWN, AHEAD] {
            assert_eq!(refused(&along(&mut w, SHOT, dir)), Some(why));
        }
        assert_eq!(w.unit(ME).unwrap().gcd_until, 0);
        assert_eq!(w.free_shot(ME), None);
    }
}

#[test]
fn block_costs_and_free_shots_replay_the_same() {
    let play = || {
        let mut w = field(Rules::all_extras());
        for u in &mut w.units {
            u.stats = Stats::PLAYER;
        }
        w.units[0].resource = focus(200);
        let mut hashes = vec![];
        for i in 0..1_200u32 {
            let mut intents = match i % 160 {
                1 => vec![Intent::Use {
                    ability: CHANNEL,
                    aim: Aim::Facing([0.3, -0.5, 0.8]),
                }],
                90 => vec![Intent::LightAttack {
                    ability: SHOT,
                    aim: Aim::Facing(DOWN),
                }],
                95 => vec![Intent::Block(true)],
                150 => vec![Intent::Block(false)],
                _ => vec![],
            }
            .into_iter()
            .map(|x| (ME, x))
            .collect::<Vec<_>>();
            if i % 160 > 95 && i % 12 == 0 {
                intents.push((
                    FOE,
                    Intent::Use {
                        ability: FOE_HIT,
                        aim: Aim::Target(ME),
                    },
                ));
            }
            w.step(&intents);
            hashes.push(w.hash());
        }
        hashes
    };
    assert_eq!(play(), play());
    // Both kinds of state count for the hash.
    let w = field(Rules::all_extras());
    let mut owes = w.clone();
    owes.units[0].resource_debt = 100;
    assert_ne!(w.hash(), owes.hash());
    let mut shot = w.clone();
    shot.units[0].free_shot = Some([0, 0, 1_000]);
    assert_ne!(w.hash(), shot.hash());
}

// --- Aiming ---------------------------------------------------------------

#[test]
fn ranged_units_aim_and_melee_units_block() {
    let all = Rules::all_extras();
    let mut melee = field(all);
    go(&mut melee, Intent::Aim(true));
    assert!(!melee.unit(ME).unwrap().aiming);
    go(&mut melee, Intent::Block(true));
    assert!(melee.unit(ME).unwrap().blocking);

    let mut ranged = gunner(all);
    go(&mut ranged, Intent::Block(true));
    assert!(!ranged.unit(ME).unwrap().blocking);
    go(&mut ranged, Intent::Aim(true));
    assert!(ranged.unit(ME).unwrap().aiming);

    // A change of weapon in the middle of a hold ends it.
    melee.unit_mut(ME).unwrap().ranged_style = true;
    ranged.unit_mut(ME).unwrap().ranged_style = false;
    melee.step(&[]);
    ranged.step(&[]);
    assert!(!melee.unit(ME).unwrap().blocking);
    assert!(!ranged.unit(ME).unwrap().aiming);
}

#[test]
fn aiming_ends_on_what_the_rules_name() {
    let aiming = || {
        let mut w = gunner(Rules::all_extras());
        go(&mut w, Intent::Aim(true));
        assert!(w.unit(ME).unwrap().aiming);
        w
    };
    for intent in [
        Intent::Aim(false),
        Intent::Dodge { x: 1.0, y: 0.0 },
        Intent::Sprint(true),
    ] {
        let mut w = aiming();
        go(&mut w, intent.clone());
        assert!(!w.unit(ME).unwrap().aiming, "{intent:?}");
    }
    let mut w = aiming();
    w.stun(FOE, ME, FOE_HIT, 1_000);
    assert!(!w.unit(ME).unwrap().aiming);
    let mut w = aiming();
    w.stagger(ME);
    assert!(!w.unit(ME).unwrap().aiming);
    let mut w = aiming();
    assert!(w.knock_down(FOE, ME, FOE_HIT, 1_000));
    assert!(!w.unit(ME).unwrap().aiming);
    let mut w = aiming();
    assert!(crate::defeat::hurt_by_area(&mut w, ME, FOE_HIT, 200_000));
    assert!(!w.unit(ME).unwrap().aiming);
}

/// A gunner 5% short on accuracy and 10% short of a certain critical. Aiming
/// makes both certain, and a certain result draws no random number.
fn marksman(rules: Rules) -> World {
    let mut w = gunner(rules);
    w.units[0].stats.accuracy = 950;
    w.units[0].stats.crit = 900;
    w
}

/// Whether every roll so far was certain.
fn certain(w: &World) -> bool {
    w.rng == Rng::default()
}

#[test]
fn aiming_helps_ranged_and_tech_damage_only() {
    let bonus = only(|r| r.aim_bonus = true);
    for (ability, helped) in [
        (SHOT, true),
        (TECH, true),
        (AREA, true),
        (FORCE, false),
        (SWING, false),
    ] {
        let mut w = marksman(bonus);
        go(&mut w, Intent::Aim(true));
        uses(&mut w, ability);
        assert_eq!(certain(&w), helped, "{ability:?}");
        if helped {
            assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - 1_500);
        }
    }
    // Not aiming, or no rule: no help.
    let mut w = marksman(bonus);
    uses(&mut w, SHOT);
    assert!(!certain(&w));
    let mut w = marksman(Rules::default());
    go(&mut w, Intent::Aim(true));
    uses(&mut w, SHOT);
    assert!(!certain(&w));
}

#[test]
fn aiming_changes_no_heal_and_no_damage_over_time() {
    let play = |aim: bool, ability: AbilityId| {
        let mut w = marksman(only(|r| r.aim_bonus = true));
        w.units[0].hp = 50_000;
        go(&mut w, Intent::Aim(aim));
        let events = uses(&mut w, ability);
        let healed = events.iter().any(|e| matches!(e, Event::Healed { .. }));
        assert_eq!(healed, ability == HEAL);
        w
    };
    let (a, b) = (play(true, HEAL), play(false, HEAL));
    assert_eq!(a.rng, b.rng);
    assert_eq!(a.unit(ME).unwrap().hp, b.unit(ME).unwrap().hp);

    // The first hit is certain, and the tick after it rolls as always.
    let mut w = play(true, DOT);
    assert!(certain(&w));
    run(&mut w, 1_000);
    let mut one = Rng::default();
    one.next_u64();
    assert_eq!(w.rng, one, "the tick rolls for its critical");
}

#[test]
fn an_attack_keeps_the_aim_it_was_made_with() {
    let bonus = only(|r| r.aim_bonus = true);
    for (ability, ms) in [(CAST, 1_100), (BOLT, 600), (CHANNEL, 2_100)] {
        // Let go in mid-air: it still counts.
        let mut w = marksman(bonus);
        go(&mut w, Intent::Aim(true));
        uses(&mut w, ability);
        go(&mut w, Intent::Aim(false));
        run(&mut w, ms);
        assert!(w.unit(FOE).unwrap().hp <= 100_000 - 1_500);
        assert!(certain(&w), "{ability:?}");
        // Aimed too late: it does not.
        let mut w = marksman(bonus);
        uses(&mut w, ability);
        go(&mut w, Intent::Aim(true));
        run(&mut w, ms);
        assert!(!certain(&w), "{ability:?}");
    }
}

#[test]
fn aiming_covers_follow_up_and_off_hand_strikes() {
    let mut w = gunner(only(|r| r.aim_bonus = true));
    // The off hand is 22% less accurate, so 117% leaves it 5% short.
    w.units[0].stats.accuracy = 1_170;
    w.units[0].stats.crit = 900;
    go(&mut w, Intent::Aim(true));
    let events = uses(&mut w, DOUBLE);
    let crits = events
        .iter()
        .filter(|e| matches!(e, Event::Hit { critical: true, .. }))
        .count();
    assert_eq!(crits, 3);
    // Only the off hand's own damage range was rolled.
    let mut one = Rng::default();
    one.next_u64();
    assert_eq!(w.rng, one);
}

// --- Headshots ------------------------------------------------------------

/// A player 40% short of a certain critical, with the crosshair on the
/// enemy's head.
fn sharpshooter() -> World {
    let mut w = field(only(|r| r.headshots = true));
    w.units[0].stats.crit = 600;
    go(&mut w, Intent::HeadAim(Some(FOE)));
    w
}

#[test]
fn a_headshot_counts_for_single_target_weapon_and_tech_attacks() {
    for (ability, counts) in [
        (SHOT, true),
        (TECH, true),
        (SWING, true),
        (DOUBLE, true),
        (FORCE, false),
        (AREA, false),
    ] {
        let mut w = sharpshooter();
        let events = uses(&mut w, ability);
        assert_eq!(headshot(&events), counts, "{ability:?}");
        let told = events
            .iter()
            .filter(|e| matches!(e, Event::Headshot { .. }))
            .count();
        assert_eq!(told, usize::from(counts), "told once");
        if counts && ability != DOUBLE {
            assert!(certain(&w));
        }
    }
    // A tick of damage over time is not one.
    let mut w = sharpshooter();
    assert!(headshot(&uses(&mut w, DOT)), "its first hit is");
    assert!(!headshot(&run(&mut w, 1_200)));
    // The crosshair on somebody else's head does nothing here.
    let mut w = sharpshooter();
    go(&mut w, Intent::HeadAim(Some(OTHER)));
    assert!(!headshot(&uses(&mut w, SHOT)));
}

#[test]
fn only_a_player_makes_headshots() {
    // An enemy.
    let mut w = field(only(|r| r.headshots = true));
    w.units[1].head_aim = Some(ME);
    w.step(&[(
        FOE,
        Intent::Use {
            ability: FOE_HIT,
            aim: Aim::Target(ME),
        },
    )]);
    let any = |w: &World| w.events.iter().any(|e| matches!(e, Event::Headshot { .. }));
    assert!(!any(&w));
    // A companion.
    let mut w = sharpshooter();
    w.units[0].master = Some(OTHER);
    uses(&mut w, SHOT);
    assert!(!any(&w));
}

#[test]
fn a_headshot_survives_a_cast_and_a_flight() {
    for (ability, ms) in [(CAST, 1_100), (BOLT, 600)] {
        let mut w = sharpshooter();
        uses(&mut w, ability);
        go(&mut w, Intent::HeadAim(None));
        assert!(headshot(&run(&mut w, ms)), "{ability:?}");
        assert!(certain(&w));
        // Moving onto the head afterwards does not make one.
        let mut w = sharpshooter();
        go(&mut w, Intent::HeadAim(None));
        uses(&mut w, ability);
        go(&mut w, Intent::HeadAim(Some(FOE)));
        assert!(!headshot(&run(&mut w, ms)), "{ability:?}");
    }
}

#[test]
fn the_bonuses_stop_at_a_certain_critical() {
    let dealt = |crit: i32, rules: Rules| {
        let mut w = gunner(rules);
        w.units[0].stats.crit = crit;
        go(&mut w, Intent::HeadAim(Some(FOE)));
        go(&mut w, Intent::Aim(true));
        uses(&mut w, SHOT);
        assert!(certain(&w));
        100_000 - w.unit(FOE).unwrap().hp
    };
    let both = only(|r| {
        r.headshots = true;
        r.aim_bonus = true;
    });
    // 90% + 10% + 40% is a plain critical: nothing spills into its damage.
    assert_eq!(dealt(900, both), 1_500);
    // A player already past 100% keeps exactly what they had.
    assert_eq!(dealt(1_200, both), 1_700);
    assert_eq!(dealt(1_200, Rules::default()), 1_700);
}

#[test]
fn headshots_off_changes_nothing_and_draws_nothing() {
    let play = |head: Option<EntityId>| {
        let mut w = field(Rules::all_extras());
        w.units[0].stats = Stats::PLAYER;
        w.step(&[(ME, Intent::HeadAim(head))]);
        let mut events = vec![];
        for ability in [SHOT, BOLT, DOUBLE, SWING, CAST] {
            events.extend(uses(&mut w, ability));
            events.extend(run(&mut w, GCD));
        }
        (events, w.rng, w.unit(FOE).unwrap().hp)
    };
    assert_eq!(play(Some(FOE)), play(None));
}

// --- Cover ----------------------------------------------------------------

fn spot(position: [i32; 3], facing_deg: i32) -> CoverPoint {
    CoverPoint {
        position,
        facing_deg,
        half_length_cm: 100,
        height_cm: 100,
    }
}

/// A sniper with one spot 6 m to the east and one 8 m north of that.
fn sniper() -> World {
    let mut w = gunner(Rules::default());
    let me = &mut w.units[0];
    me.can_take_cover = true;
    let mut aura = AuraDef::new(AbilityId(90), crate::aura::PERMANENT);
    aura.cover = true;
    me.cover_aura = Some(aura);
    w.units[1].position = [0, 2_500, 0];
    w.set_cover_points(vec![spot([600, 0, 0], 0), spot([600, 800, 0], 90)]);
    w
}

fn cover(w: &mut World, order: CoverOrder) {
    go(w, Intent::Cover(order));
}

fn at(w: &World) -> (bool, Option<usize>, [i32; 3]) {
    let u = w.unit(ME).unwrap();
    (u.in_cover, u.cover_point, u.position)
}

fn has_cover_aura(w: &World) -> bool {
    w.auras_on(ME).any(|a| a.def.cover)
}

#[test]
fn cover_is_taken_at_the_nearest_place_along_its_edge_and_then_from_spot_to_spot() {
    let mut w = sniper();
    cover(&mut w, CoverOrder::Take(0));
    run(&mut w, 800);
    // The edge runs from 5 m to 7 m east, and the unit came from the west.
    assert_eq!(at(&w), (true, Some(0), [500, 0, 0]));
    assert!(has_cover_aura(&w));
    // The cover ability rests for a second.
    cover(&mut w, CoverOrder::Take(1));
    assert_eq!(at(&w).1, Some(0));
    run(&mut w, COVER_COOLDOWN_MS);
    cover(&mut w, CoverOrder::Take(1));
    run(&mut w, 800);
    assert_eq!(at(&w), (true, Some(1), [600, 700, 0]));
    assert_eq!(w.unit(ME).unwrap().cover_facing_deg, Some(90));
    assert_eq!(w.auras_on(ME).filter(|a| a.def.cover).count(), 1);
    cover(&mut w, CoverOrder::Leave);
    assert_eq!(at(&w), (false, None, [600, 700, 0]));
    assert!(!has_cover_aura(&w));
}

#[test]
fn a_spot_out_of_reach_is_refused() {
    let refused = |w: &mut World| {
        assert!(!w.can_reach_cover(ME, 0));
        cover(w, CoverOrder::Take(0));
        assert_eq!(at(w), (false, None, [0, 0, 0]));
    };
    let mut w = sniper();
    assert!(w.can_reach_cover(ME, 0));
    assert!(!w.can_reach_cover(ME, 7), "no such spot");

    // A wall 60 cm high stands in the way.
    w.sight = Some(SightHook::new(|a: [i32; 3], _: [i32; 3]| a[2] < 60));
    refused(&mut w);
    // A step of 40 cm does not.
    w.sight = Some(SightHook::new(|a: [i32; 3], _: [i32; 3]| a[2] < 40));
    assert!(w.can_reach_cover(ME, 0));

    let mut w = sniper();
    let mut root = AuraDef::new(AbilityId(91), 5_000);
    root.root = true;
    w.apply_aura(FOE, ME, &root);
    refused(&mut w);

    let mut w = sniper();
    w.set_cover_points(vec![spot([COVER_ROLL_RANGE_CM + 1, 0, 0], 0)]);
    refused(&mut w);

    let mut w = sniper();
    w.unit_mut(ME).unwrap().can_take_cover = false;
    refused(&mut w);

    let mut w = sniper();
    w.stun(FOE, ME, FOE_HIT, 1_000);
    refused(&mut w);
    cover(&mut w, CoverOrder::Crouch);
    assert!(!at(&w).0, "nor can a stunned unit crouch");
    w.toggle_cover(ME);
    assert!(!at(&w).0);
}

#[test]
fn a_unit_sees_and_is_seen_at_the_heights_of_its_cover() {
    let mut w = field(Rules::default());
    let me = &mut w.units[0];
    assert_eq!(me.eye_point(), [0, 0, 180]);
    assert_eq!(me.sight_points(), [Some([0, 0, 180]), None]);
    // Crouched where it stands, it faces +y.
    me.in_cover = true;
    assert_eq!(me.eye_point(), [0, 0, 165]);
    assert_eq!(me.sight_points(), [Some([0, 0, 165]), Some([0, -20, 80])]);
    // Behind natural cover that faces +x.
    me.cover_facing_deg = Some(90);
    assert_eq!(me.eye_point(), [0, 0, 140]);
    assert_eq!(me.sight_points(), [Some([0, 0, 140]), Some([-20, 0, 50])]);
}

#[test]
fn one_clear_line_is_enough_to_see_a_unit_in_cover() {
    let blocked = |w: &World, a, b| w.sight_to(w.unit(a).unwrap(), w.unit(b).unwrap());
    let mut w = field(Rules::default());
    w.units[0].in_cover = true;
    let mut ally = Unit::new(OTHER, 100_000, [300, 0, 0], false);
    ally.stats = FLAT;
    w.units.push(ally);
    // A wall 1.7 m high hides both of a crouched unit's points, and not a
    // standing one. Friends and enemies are held to the same rule.
    w.sight = Some(SightHook::new(|_: [i32; 3], b: [i32; 3]| b[2] < 170));
    assert!(blocked(&w, FOE, ME) && blocked(&w, OTHER, ME));
    assert!(!blocked(&w, ME, FOE) && !blocked(&w, FOE, OTHER));
    // Over a crate one metre high the upper point is in sight.
    w.sight = Some(SightHook::new(|_: [i32; 3], b: [i32; 3]| b[2] < 100));
    assert!(!blocked(&w, FOE, ME));
    // Under a ledge only the lower point is.
    w.sight = Some(SightHook::new(|_: [i32; 3], b: [i32; 3]| b[2] > 100));
    assert!(!blocked(&w, FOE, ME));
    assert!(blocked(&w, ME, FOE));
}

#[test]
fn leaving_the_spot_ends_the_roll_to_it() {
    let mut w = sniper();
    cover(&mut w, CoverOrder::Take(0));
    assert!(w.unit(ME).unwrap().leaping.is_some());
    // Another area's spots take the place of this one's.
    w.set_cover_points(Vec::new());
    assert!(w.unit(ME).unwrap().leaping.is_none());
    assert!(!at(&w).0);
}

#[test]
fn the_plain_key_takes_the_nearest_spot_in_reach_or_crouches() {
    let mut w = sniper();
    cover(&mut w, CoverOrder::Toggle);
    assert_eq!(at(&w).1, Some(0));
    cover(&mut w, CoverOrder::Toggle);
    assert!(!at(&w).0, "pressed again, it leaves");

    // The way to the nearest is blocked, so it takes the next.
    let mut w = sniper();
    w.sight = Some(SightHook::new(|_: [i32; 3], b: [i32; 3]| b[1] == 0));
    cover(&mut w, CoverOrder::Toggle);
    assert_eq!(at(&w).1, Some(1));

    // Nobody else rolls to a spot, but anyone can crouch.
    let mut w = sniper();
    w.unit_mut(ME).unwrap().can_take_cover = false;
    cover(&mut w, CoverOrder::Toggle);
    assert_eq!(at(&w), (true, None, [0, 0, 0]));
}

#[test]
fn taking_cover_ends_stealth_and_a_cast_it_rolls_away_from() {
    let mut w = sniper();
    w.set_stealth(ME, true);
    cover(&mut w, CoverOrder::Crouch);
    assert!(!w.unit(ME).unwrap().stealthed);

    let mut w = sniper();
    uses(&mut w, CAST);
    cover(&mut w, CoverOrder::Take(0));
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { by: ME, .. }))
    );
    // Crouching in place breaks nothing.
    let mut w = sniper();
    uses(&mut w, CAST);
    cover(&mut w, CoverOrder::Crouch);
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
}

#[test]
fn moving_dying_and_a_new_area_end_cover() {
    let taken = || {
        let mut w = sniper();
        cover(&mut w, CoverOrder::Take(0));
        run(&mut w, 800);
        assert!(at(&w).0 && has_cover_aura(&w));
        w
    };
    let out = |w: &World| !at(w).0 && at(w).1.is_none() && !has_cover_aura(w);
    let mut w = taken();
    go(&mut w, Intent::Move { x: 1.0, y: 0.0 });
    assert!(out(&w));
    let mut w = taken();
    assert!(crate::defeat::hurt_by_area(&mut w, ME, FOE_HIT, 200_000));
    assert!(out(&w), "death takes the spot and the aura");
    let mut w = taken();
    w.set_cover_points(vec![]);
    assert!(out(&w));
    // A crouch belongs to no area.
    let mut w = sniper();
    cover(&mut w, CoverOrder::Crouch);
    w.set_cover_points(vec![]);
    assert!(at(&w).0);
}

#[test]
fn the_grid_finds_the_same_spots_as_the_whole_list() {
    let mut rng = Rng(9);
    let mut coord = || (rng.next_u64() % 40_000) as i32 - 20_000;
    let points: Vec<CoverPoint> = (0..5_000)
        .map(|_| spot([coord(), coord(), coord() / 40], coord()))
        .collect();
    let mut w = sniper();
    w.set_cover_points(points.clone());
    for pos in [[0, 0, 0], [-19_990, 13_333, 50], [90_000, 0, 0]] {
        for range in [0, 700, 1_500, 100_000] {
            let mut found: Vec<usize> = w.cover_points_near(pos, range).map(|(i, _)| i).collect();
            found.sort_unstable();
            let all: Vec<usize> = points
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    crate::dist2(pos, p.position) <= i64::from(range) * i64::from(range)
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(found, all);
        }
    }
}

#[test]
fn cover_defends_against_every_strike_of_a_ranged_attack() {
    let mut both_landed = false;
    for seed in 0..40 {
        let mut w = field(Rules::default());
        w.rng = Rng(seed);
        w.toggle_cover(FOE);
        let hits = |e: &Vec<Event>| e.iter().filter(|e| matches!(e, Event::Hit { .. })).count();
        w.abilities.iter_mut().for_each(|d| d.off_hand.clear());
        let events = uses(&mut w, DOUBLE);
        if hits(&events) == 0 {
            continue;
        }
        // The first strike and the follow-up each rolled against the cover.
        let mut two = Rng(seed);
        two.next_u64();
        two.next_u64();
        assert_eq!(w.rng, two);
        both_landed |= hits(&events) == 2;
    }
    assert!(both_landed);
}

#[test]
fn an_off_hand_strike_that_kills_after_a_miss_is_a_death() {
    let mut seen = false;
    for seed in 0..200 {
        let mut w = field(Rules::default());
        w.rng = Rng(seed);
        w.units[1].hp = 1;
        w.units[0].stats.accuracy = 600;
        let events = uses(&mut w, DOUBLE);
        let missed = matches!(
            events
                .iter()
                .find(|e| matches!(e, Event::Hit { .. } | Event::Defended { .. })),
            Some(Event::Defended { .. })
        );
        let dead = !w.unit(FOE).unwrap().alive();
        let died = events
            .iter()
            .filter(|e| matches!(e, Event::Died { who: FOE }))
            .count();
        assert_eq!(died, usize::from(dead));
        seen |= missed && dead;
    }
    assert!(seen);
}

// --- Body size --------------------------------------------------------------

#[test]
fn ranges_are_measured_from_the_edge_of_the_larger_body() {
    let check = |body: i32, at: i32, ability: AbilityId, min: i32| {
        let mut w = field(Rules::default());
        change(&mut w, ability, |d| d.min_range = min);
        w.units[1].body_radius = body;
        w.units[1].position = [0, at, 0];
        w.check(ME, ability, Some(FOE))
    };
    // The player's own radius of 1 m counts for a target that is smaller.
    for (body, edge) in [(100, 3_100), (6, 3_100), (700, 3_700)] {
        assert_eq!(check(body, edge, SHOT, 0), Ok(()), "{body}");
        let past = check(body, edge + 1, SHOT, 0);
        assert_eq!(past, Err(Refusal::OutOfRange), "{body}");
        // A minimum range starts at the same edge.
        let near = edge - 2_000;
        assert_eq!(check(body, near, SHOT, 1_000), Ok(()), "{body}");
        let nearer = check(body, near - 1, SHOT, 1_000);
        assert_eq!(nearer, Err(Refusal::TooClose), "{body}");
    }
    // A lightsaber's 4 m reaches 5 m between two centres.
    assert_eq!(check(100, 500, SWING, 0), Ok(()));
    assert_eq!(check(100, 501, SWING, 0), Err(Refusal::OutOfRange));
}

#[test]
fn the_ground_has_no_body_of_its_own() {
    let mut w = field(Rules::default());
    let aim = |w: &World, y: f32| w.check_aim(ME, SHOT, Aim::Ground([0.0, y, 0.0]));
    assert_eq!(aim(&w, 31.0), Ok(None));
    assert_eq!(aim(&w, 31.1), Err(Refusal::OutOfRange));
    w.units[1].body_radius = 700;
    assert_eq!(aim(&w, 31.1), Err(Refusal::OutOfRange));
    w.units[0].body_radius = 200;
    assert_eq!(aim(&w, 31.1), Ok(None));
    assert_eq!(w.units[0].gap_to_point_cm([0, 150, 0]), 0);
    assert_eq!(w.units[0].gap_cm(&w.units[1]), 0, "never below 0");
}

// --- Cover's defense --------------------------------------------------------

#[test]
fn only_hold_position_or_not_being_a_player_makes_cover_defend() {
    use crate::aura::Stat;
    let mut w = field(Rules::default());
    let mut pet = Unit::new(OTHER, 100_000, [100, 0, 0], false);
    pet.master = Some(ME);
    w.units.push(pet);
    let shot = w.ability(SHOT).unwrap().clone();
    let swing = w.ability(SWING).unwrap().clone();
    let mut piercing = shot.clone();
    piercing.flags.ignores_cover = true;
    let total = |w: &World, on: EntityId, def: &AbilityDef| {
        w.effective_stats(on, def.attack).defence + w.cover_defence(on, def)
    };
    for id in [ME, FOE, OTHER] {
        w.unit_mut(id).unwrap().stats.defence = 0;
        assert_eq!(total(&w, id, &shot), 0, "out of cover");
        w.unit_mut(id).unwrap().in_cover = true;
    }
    // The direction of the shot does not matter, and nor does the spot.
    for facing in [None, Some(0), Some(180)] {
        for id in [ME, FOE, OTHER] {
            w.unit_mut(id).unwrap().cover_facing_deg = facing;
        }
        assert_eq!(total(&w, ME, &shot), 0, "a player without Hold Position");
        assert_eq!(total(&w, FOE, &shot), 200);
        assert_eq!(total(&w, OTHER, &shot), 200, "a companion is no player");
    }
    assert_eq!(total(&w, FOE, &swing), 0);
    assert_eq!(total(&w, FOE, &piercing), 0);

    // With Hold Position the player's own cover aura defends.
    let mut hold = AuraDef::new(AbilityId(90), PERMANENT);
    hold.cover = true;
    hold.stats = vec![(Stat::Defence(Attack::Ranged), 200)];
    w.apply_aura(ME, ME, &hold);
    assert_eq!(total(&w, ME, &shot), 200);
    assert_eq!(total(&w, ME, &piercing), 0, "and is bypassed too");
}

// --- Bursts -----------------------------------------------------------------

fn landed(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Hit { .. }))
        .count()
}

fn missed(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Defended { .. }))
        .count()
}

#[test]
fn a_first_miss_ends_a_melee_flurry_but_not_a_burst() {
    for (attack, rest) in [(Attack::Ranged, 2), (Attack::Melee, 0)] {
        let (mut first_missed, mut rest_landed) = (0, 0);
        for seed in 0..100 {
            let mut w = field(Rules::default());
            w.rng = Rng(seed);
            w.units[0].stats.accuracy = 500;
            change(&mut w, DOUBLE, |d| {
                d.attack = attack;
                d.follow_ups = vec![1_000, 1_000];
                d.off_hand.clear();
            });
            let events = uses(&mut w, DOUBLE);
            let first = events
                .iter()
                .find(|e| matches!(e, Event::Hit { .. } | Event::Defended { .. }));
            if !matches!(first, Some(Event::Defended { .. })) {
                continue;
            }
            first_missed += 1;
            rest_landed += landed(&events);
            assert_eq!(landed(&events) + missed(&events), 1 + rest, "{attack:?}");
            let hurt = 1_000 * landed(&events) as i64;
            assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - hurt);
        }
        assert!(first_missed > 0);
        assert_eq!(rest_landed > 0, attack == Attack::Ranged);
    }
}

/// A melee attack of three swings that lands one swing at a time.
fn one_by_one() -> World {
    let mut w = field(Rules::default());
    w.units[0].one_swing_at_a_time = Some(DOUBLE);
    change(&mut w, DOUBLE, |d| {
        d.attack = Attack::Melee;
        d.follow_ups = vec![1_000, 1_000];
        d.off_hand.clear();
    });
    w
}

/// Steps until the next swing can land.
fn until_ready(w: &mut World) {
    for _ in 0..200 {
        if w.next_swing_ready(ME) {
            return;
        }
        w.step(&[]);
    }
    panic!("no swing became ready");
}

#[test]
fn a_press_lands_one_swing_and_later_ones_the_rest() {
    let mut w = one_by_one();
    assert_eq!(landed(&uses(&mut w, DOUBLE)), 1);
    assert!(w.has_waiting_swings(ME) && !w.next_swing_ready(ME));
    assert_eq!(landed(&go(&mut w, Intent::NextSwing)), 0, "too soon");
    for left in [1, 0] {
        until_ready(&mut w);
        let events = go(&mut w, Intent::NextSwing);
        assert!(matches!(events[0], Event::Swing { by: ME, .. }));
        assert_eq!(landed(&events), 1);
        assert_eq!(w.has_waiting_swings(ME), left > 0);
    }
    assert_eq!(w.unit(FOE).unwrap().hp, 97_000, "all three swings");
    assert_eq!(landed(&go(&mut w, Intent::NextSwing)), 0);
}

#[test]
fn swings_nobody_asks_for_are_given_up() {
    let mut w = one_by_one();
    uses(&mut w, DOUBLE);
    for _ in 0..200 {
        w.step(&[]);
    }
    assert!(!w.has_waiting_swings(ME));
    assert_eq!(landed(&go(&mut w, Intent::NextSwing)), 0);
    assert_eq!(w.unit(FOE).unwrap().hp, 99_000);
}

#[test]
fn a_target_out_of_reach_takes_no_later_swing() {
    let mut w = one_by_one();
    uses(&mut w, DOUBLE);
    w.units[1].position[0] += 10_000;
    until_ready(&mut w);
    assert_eq!(landed(&go(&mut w, Intent::NextSwing)), 0);
}

#[test]
fn every_swing_is_made_when_fewer_land() {
    // The roll of the blows is random, so several worlds are tried.
    let mut fewer = 0;
    for seed in 0..12 {
        let mut w = one_by_one();
        for _ in 0..seed {
            w.rng.next_u64();
        }
        change(&mut w, DOUBLE, |d| d.blows = Some((1, 3)));
        let mut hits = landed(&uses(&mut w, DOUBLE));
        for _ in 0..2 {
            until_ready(&mut w);
            let events = go(&mut w, Intent::NextSwing);
            assert!(matches!(events[0], Event::Swing { by: ME, .. }));
            hits += landed(&events);
        }
        assert!(!w.has_waiting_swings(ME));
        fewer += usize::from(hits < 3);
    }
    assert!(fewer > 0, "no attack rolled fewer blows");
}

#[test]
fn an_attack_that_kills_or_misses_still_makes_its_swings() {
    for kills in [true, false] {
        let mut w = one_by_one();
        if kills {
            w.units[1].hp = 1;
        } else {
            w.units[1].stats.defence = 10_000;
        }
        uses(&mut w, DOUBLE);
        for _ in 0..2 {
            until_ready(&mut w);
            let events = go(&mut w, Intent::NextSwing);
            assert!(matches!(events[0], Event::Swing { by: ME, .. }));
            assert_eq!(landed(&events), 0);
        }
        assert!(!w.has_waiting_swings(ME));
    }
}

#[test]
fn a_later_swing_that_kills_is_a_death() {
    // The second swing kills, then the third, then the off hand of the third.
    for (hp, kills_at, off_hand) in [(1_500, 1, false), (2_500, 2, false), (3_050, 2, true)] {
        let off = field(Rules::default())
            .ability(DOUBLE)
            .unwrap()
            .off_hand
            .clone();
        assert!(!off.is_empty(), "the attack has an off hand");
        // The off hand can miss, so several worlds are tried.
        let killed = (0..40).any(|seed| {
            let mut w = one_by_one();
            w.rng = Rng(seed);
            w.units[0].stats.accuracy = 2_000;
            if off_hand {
                change(&mut w, DOUBLE, |d| d.off_hand = off.clone());
            }
            w.units[1].hp = hp;
            uses(&mut w, DOUBLE);
            let mut deaths = Vec::new();
            for swing in 1..=2 {
                until_ready(&mut w);
                let events = go(&mut w, Intent::NextSwing);
                let died = |e: &&Event| matches!(e, Event::Died { who: FOE });
                deaths.extend(events.iter().filter(died).map(|_| swing));
            }
            let dead = !w.unit(FOE).unwrap().alive();
            assert_eq!(deaths, if dead { vec![kills_at] } else { vec![] });
            dead
        });
        assert!(killed, "nobody died of {hp}");
    }
}

/// A ranged attack of three shots that fires one shot at a time.
fn shot_by_shot(rules: Rules) -> World {
    let mut w = field(rules);
    w.units[0].one_swing_at_a_time = Some(DOUBLE);
    change(&mut w, DOUBLE, |d| {
        d.follow_ups = vec![2_000, 3_000];
        d.off_hand.clear();
    });
    w
}

fn next_shot(w: &mut World, aim: Aim) -> Vec<Event> {
    until_ready(w);
    go(w, Intent::NextShot { aim })
}

fn is_shot(e: &Event, n: u32) -> bool {
    matches!(e, Event::Shot { by: ME, ability: DOUBLE, number } if *number == n)
}

#[test]
fn a_press_fires_one_shot_and_later_ones_the_rest() {
    let mut w = shot_by_shot(Rules::default());
    assert_eq!(landed(&uses(&mut w, DOUBLE)), 1);
    let aim = Aim::Target(FOE);
    let early = go(&mut w, Intent::NextShot { aim });
    assert!(!early.iter().any(|e| is_shot(e, 1)), "too soon");
    assert!(w.has_waiting_swings(ME));
    for (number, hurt) in [(1, 3_000), (2, 6_000)] {
        let events = next_shot(&mut w, aim);
        assert!(is_shot(&events[0], number), "{events:?}");
        assert_eq!((landed(&events), lost(&w, FOE)), (1, hurt));
    }
    assert!(!w.has_waiting_swings(ME));
    // Without the option the burst lands at once.
    let mut w = shot_by_shot(Rules::default());
    w.units[0].one_swing_at_a_time = None;
    assert_eq!(landed(&uses(&mut w, DOUBLE)), 3);
    assert!(!w.has_waiting_swings(ME));
}

#[test]
fn a_missed_shot_leaves_the_later_shots_their_own_rolls() {
    let mut w = shot_by_shot(Rules::default());
    w.units[1].stats.defence = 10_000;
    assert_eq!(missed(&uses(&mut w, DOUBLE)), 1);
    w.units[1].stats.defence = 0;
    assert_eq!(landed(&next_shot(&mut w, Aim::Target(FOE))), 1);
    assert_eq!(lost(&w, FOE), 2_000);
    assert!(w.unit(FOE).unwrap().engaged_by_player);
}

#[test]
fn each_shot_goes_where_the_player_aims() {
    let mut w = shot_by_shot(only(|r| r.free_aim = true));
    let mut other = Unit::new(OTHER, 2_500, [1_000, 0, 0], true);
    other.stats = FLAT;
    w.units.push(other);
    along(&mut w, DOUBLE, AHEAD);
    assert_eq!(lost(&w, FOE), 1_000);
    // The next shot hits nobody, and the last one kills the other enemy.
    let events = next_shot(&mut w, Aim::Facing(UP));
    assert!(is_shot(&events[0], 1));
    assert_eq!((landed(&events), whiffs(&events)), (0, 1));
    assert!(w.free_shot(ME).is_some());
    let events = next_shot(&mut w, Aim::Target(OTHER));
    assert!(events.contains(&Event::Died { who: OTHER }));
    assert!(w.free_shot(ME).is_none());
    assert_eq!(lost(&w, FOE), 1_000);
}

#[test]
fn a_shot_without_a_target_waits_when_free_aim_is_off() {
    let mut w = shot_by_shot(Rules::default());
    uses(&mut w, DOUBLE);
    until_ready(&mut w);
    w.units[1].position = [0, 20_000, 0];
    let aim = Aim::Target(FOE);
    assert!(!w.can_fire_next_shot(ME, aim));
    let events = go(&mut w, Intent::NextShot { aim });
    assert!(!events.iter().any(|e| is_shot(e, 1)));
    assert!(w.has_waiting_swings(ME));
    w.units[1].position = [0, 300, 0];
    assert!(w.can_fire_next_shot(ME, aim));
    assert_eq!(landed(&go(&mut w, Intent::NextShot { aim })), 1);
}

#[test]
fn a_charged_shot_fires_the_whole_burst() {
    let mut w = shot_by_shot(only(|r| r.light_heavy = true));
    let events = go(
        &mut w,
        Intent::HeavyAttack {
            ability: DOUBLE,
            aim: Aim::Target(FOE),
            charge_ms: 1_400,
            full: true,
        },
    );
    assert_eq!(landed(&events), 3);
    assert!(!w.has_waiting_swings(ME));
}

#[test]
fn casts_channels_flights_and_areas_stay_whole() {
    let sets: [fn(&mut AbilityDef); 4] = [
        |d| d.activation = Some(Activation::Cast { ms: 1_000 }),
        |d| d.activation = Some(Activation::channel(2_000, 1_000, false)),
        |d| {
            d.travel = Some(Travel {
                ms: 500,
                cm_per_s: 0,
            })
        },
        |d| {
            d.aoe = AoE::Sphere {
                radius_cm: 500,
                max_targets: 3,
            }
        },
    ];
    for (n, set) in sets.into_iter().enumerate() {
        let mut w = shot_by_shot(Rules::default());
        change(&mut w, DOUBLE, set);
        uses(&mut w, DOUBLE);
        for _ in 0..3_000 / TICK {
            assert!(!w.has_waiting_swings(ME), "case {n}");
            w.step(&[]);
        }
        assert!(lost(&w, FOE) >= 6_000, "case {n}");
    }
}

#[test]
fn every_shot_lands_when_a_burst_rolls_its_blows() {
    for seed in 0..12 {
        let mut w = shot_by_shot(Rules::default());
        w.rng = Rng(seed);
        change(&mut w, DOUBLE, |d| d.blows = Some((1, 3)));
        uses(&mut w, DOUBLE);
        next_shot(&mut w, Aim::Target(FOE));
        next_shot(&mut w, Aim::Target(FOE));
        assert_eq!(lost(&w, FOE), 6_000);
    }
}

/// A player whose melee swings hurt everyone they touch. They attack FOE, and
/// OTHER stands beside it.
fn sweeping(mut w: World) -> World {
    w.rules.sweep = true;
    let mut other = Unit::new(OTHER, 100_000, [200, 100, 0], true);
    other.stats = FLAT;
    w.units.push(other);
    change(&mut w, DOUBLE, |d| {
        d.attack = Attack::Melee;
        d.range = 400;
        d.follow_ups = vec![2_000, 3_000];
        d.off_hand.clear();
    });
    w
}

fn lost(w: &World, who: EntityId) -> i64 {
    100_000 - w.unit(who).unwrap().hp
}

#[test]
fn a_swing_hurts_everyone_it_touches_once() {
    let mut w = sweeping(field(Rules::default()));
    uses(&mut w, DOUBLE);
    assert_eq!((lost(&w, FOE), lost(&w, OTHER)), (6_000, 0));
    // Each pass of the blade is one strike of the attack, in its own order.
    for total in [1_000, 3_000, 6_000] {
        for _ in 0..3 {
            go(&mut w, Intent::SweepHit(OTHER));
            assert_eq!(lost(&w, OTHER), total, "two blades strike once");
        }
        run(&mut w, 300);
    }
    // The attack has no swing left, and its target is never struck twice.
    go(&mut w, Intent::SweepHit(OTHER));
    go(&mut w, Intent::SweepHit(FOE));
    assert_eq!((lost(&w, FOE), lost(&w, OTHER)), (6_000, 6_000));
}

#[test]
fn a_touch_hurts_only_an_enemy_in_reach_of_an_attack_with_the_rule() {
    let hurt = |set: fn(&mut World), ability: Option<AbilityId>| {
        let mut w = sweeping(field(Rules::default()));
        set(&mut w);
        if let Some(ability) = ability {
            uses(&mut w, ability);
        }
        let before = lost(&w, OTHER);
        go(&mut w, Intent::SweepHit(OTHER));
        lost(&w, OTHER) - before
    };
    assert_eq!(hurt(|_| {}, Some(SWING)), 1_000);
    assert_eq!(hurt(|_| {}, None), 0, "no attack");
    assert_eq!(hurt(|_| {}, Some(SHOT)), 0, "a shot");
    assert_eq!(hurt(|w| w.rules.sweep = false, Some(SWING)), 0, "no rule");
    let far = |w: &mut World| w.units[2].position = [2_000, 0, 0];
    assert_eq!(hurt(far, Some(SWING)), 0, "out of reach");
    let friend = |w: &mut World| w.units[2].alignment = w.units[0].alignment;
    assert_eq!(hurt(friend, Some(SWING)), 0, "a friend");
}

#[test]
fn a_touch_can_kill_and_is_too_late_after_the_attack() {
    let mut w = sweeping(field(Rules::default()));
    w.units[2].hp = 500;
    uses(&mut w, SWING);
    let events = go(&mut w, Intent::SweepHit(OTHER));
    assert!(events.contains(&Event::Died { who: OTHER }));

    let mut w = sweeping(field(Rules::default()));
    uses(&mut w, SWING);
    run(&mut w, 2_000);
    go(&mut w, Intent::SweepHit(OTHER));
    assert_eq!(lost(&w, OTHER), 0);
}

#[test]
fn a_split_attack_touches_once_for_each_swing() {
    let mut w = sweeping(one_by_one());
    uses(&mut w, DOUBLE);
    for total in [1_000, 3_000, 6_000] {
        for _ in 0..2 {
            go(&mut w, Intent::SweepHit(OTHER));
            run(&mut w, 300);
            assert_eq!(lost(&w, OTHER), total);
        }
        if w.has_waiting_swings(ME) {
            until_ready(&mut w);
            go(&mut w, Intent::NextSwing);
        }
    }
}

#[test]
fn a_free_attack_with_the_rule_hurts_the_others_in_full() {
    for (sweep, second) in [(false, 500), (true, 1_000)] {
        let mut w = sweeping(field(Rules {
            free_aim: true,
            ..Default::default()
        }));
        w.rules.sweep = sweep;
        w.units[2].position = [100, 300, 0];
        along(&mut w, SWING, AHEAD);
        go(&mut w, Intent::SweepHit(OTHER));
        assert_eq!((lost(&w, FOE), lost(&w, OTHER)), (1_000, second));
    }
}

#[test]
fn a_burst_stops_when_its_target_falls() {
    let mut w = field(Rules::default());
    w.units[1].hp = 1_500;
    change(&mut w, DOUBLE, |d| d.follow_ups = vec![1_000; 4]);
    let events = uses(&mut w, DOUBLE);
    assert_eq!(landed(&events), 2);
    let died = |e: &&Event| matches!(e, Event::Died { who: FOE });
    assert_eq!(events.iter().filter(died).count(), 1);
}

#[test]
fn a_blocker_blocks_every_shot_of_a_burst() {
    let mut w = blocker(Pool::new(10_000, 10_000, 0, 0));
    change(&mut w, DOUBLE, |d| {
        d.follow_ups = vec![1_000, 1_000];
        d.off_hand.clear();
    });
    let events = struck_with(&mut w, DOUBLE);
    let blocks = events
        .iter()
        .filter(|e| matches!(e, Event::Blocked { on: ME, .. }))
        .count();
    assert_eq!((blocks, landed(&events)), (3, 0));
}

#[test]
fn a_swing_rolls_its_number_of_blows_and_shares_its_damage() {
    let mut seen = [0; 4];
    for seed in 0..60 {
        let mut w = field(Rules::default());
        w.rng = Rng(seed);
        change(&mut w, SHOT, |d| {
            d.follow_ups = vec![1_000, 1_000];
            d.blows = Some((1, 3));
        });
        let events = uses(&mut w, SHOT);
        seen[landed(&events)] += 1;
        assert_eq!(w.unit(FOE).unwrap().hp, 97_000, "always all the damage");
        let mut one = Rng(seed);
        one.next_u64();
        assert_eq!(w.rng, one, "one roll for the number");
    }
    assert!(seen[0] == 0 && seen[1..].iter().all(|n| *n > 5), "{seen:?}");

    // A fixed number draws nothing, and a later follow-up is no blow.
    for (blows, hits) in [(None, 3), (Some((3, 3)), 3), (Some((2, 2)), 3)] {
        let mut w = field(Rules::default());
        change(&mut w, SHOT, |d| {
            d.follow_ups = vec![1_000, 1_000];
            d.blows = blows;
        });
        assert_eq!(landed(&uses(&mut w, SHOT)), hits);
        assert!(certain(&w), "{blows:?}");
    }
}

// --- Shots in flight ----------------------------------------------------------

#[test]
fn a_shot_lands_after_its_shooter_fell_and_gives_them_nothing() {
    let mut w = field(Rules::default());
    w.units[1].brain = Some(crate::ai::Brain::new([0, 300, 0], vec![], 400));
    let mut buff = AuraDef::new(AbilityId(41), 5_000);
    buff.positive = true;
    change(&mut w, BOLT, |d| {
        d.builds = 100;
        d.lifesteal = 500;
        d.taunt = true;
        d.leap = true;
        d.auras = vec![AuraUse {
            aura: buff,
            on_self: true,
            whom: None,
        }];
    });
    // A passive that would give points for each hit.
    let mut proc = AuraDef::new(AbilityId(42), PERMANENT);
    proc.reactions = vec![Reaction {
        on: On::DamageDealt,
        every: 0,
        checks: vec![],
        to: Whom::Wearer,
        deeds: vec![Deed::Resource(500)],
    }];
    w.apply_aura(ME, ME, &proc);
    uses(&mut w, BOLT);
    let me = w.unit_mut(ME).unwrap();
    me.hp = 0;
    let had = me.resource.current;
    let foe = w.unit_mut(FOE).unwrap();
    foe.target = None;
    foe.brain.as_mut().unwrap().threat.clear();
    let events = run(&mut w, 600);
    // The enemy has nobody left to fight, so it heals again at its post.
    let hurt = events.iter().find_map(|e| match *e {
        Event::Hit {
            on: FOE, amount, ..
        } => Some(amount),
        _ => None,
    });
    assert_eq!(hurt, Some(1_000));
    let me = w.unit(ME).unwrap();
    assert_eq!((me.hp, me.resource.current), (0, had));
    assert!(me.leaping.is_none());
    assert!(!w.auras_on(ME).any(|a| a.def.id == AbilityId(41)));
    let foe = w.unit(FOE).unwrap();
    assert_eq!((foe.target, foe.taunted_by), (None, None));
    assert!(foe.brain.as_ref().unwrap().threat.is_empty());
}

#[test]
fn a_shot_lands_after_its_shooter_left_the_world() {
    let mut w = field(Rules::default());
    w.units[0].own_damage = vec![(BOLT, 2_000)];
    uses(&mut w, BOLT);
    w.units.retain(|u| u.id != ME);
    let events = run(&mut w, 600);
    assert!(hit_foe(&events));
    assert_eq!(w.unit(FOE).unwrap().hp, 98_000, "for its own damage");
    assert!(w.unit(ME).is_none());
    assert_eq!(w.units.len(), 1);
}

#[test]
fn a_wall_met_on_the_way_stops_a_shot() {
    let wall = || Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| true));
    let mut w = field(Rules::default());
    change(&mut w, BOLT, |d| d.builds = 100);
    uses(&mut w, BOLT);
    w.sight = wall();
    let events = run(&mut w, 600);
    assert_eq!((whiffs(&events), landed(&events)), (1, 0));
    assert_eq!(w.unit(FOE).unwrap().hp, 100_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, 0);
    // One that was in the way at the launch already does not.
    let mut w = field(Rules::default());
    w.sight = wall();
    uses(&mut w, BOLT);
    assert_eq!(landed(&run(&mut w, 600)), 1);
}

#[test]
fn a_shot_ends_a_hundred_metres_from_where_it_was_fired() {
    for (at, hits) in [(9_000, 1), (10_100, 0)] {
        let mut w = field(Rules::default());
        uses(&mut w, BOLT);
        w.units[1].position = [0, at, 0];
        let events = run(&mut w, 600);
        assert_eq!((landed(&events), whiffs(&events)), (hits, 1 - hits));
    }
    // A target that is gone is not there to be struck either.
    let mut w = field(Rules::default());
    uses(&mut w, BOLT);
    w.units.retain(|u| u.id != FOE);
    assert_eq!(whiffs(&run(&mut w, 600)), 1);
}
