//! Tests of the rule switches one by one, aiming, headshots and cover.

use play::{AbilityId, Aim, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms};

use crate::aura::AuraDef;
use crate::resolve::{Attack, Rng, Stats};
use crate::{
    AbilityDef, AoE, COVER_COOLDOWN_MS, COVER_ROLL_RANGE_CM, CoverOrder, CoverPoint, DamageFormula,
    Event, GCD, Heal, PeriodicEffect, Refusal, Rules, SightHook, TICK, Travel, Unit, World,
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
        assert_eq!((u.dodge_iframes_until, u.dodge_fatigue_stacks), (0, 0));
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
    // Endurance fills once nothing spends it, and not before.
    let mut w = field(all);
    go(&mut w, Intent::Bash);
    let spent = w.unit(ME).unwrap().endurance;
    w.set_rules(without(|r| r.bash = false));
    assert_eq!(w.unit(ME).unwrap().endurance, spent);
    w.set_rules(only(|r| r.free_aim = true));
    assert_eq!(w.unit(ME).unwrap().endurance, crate::ENDURANCE_MAX);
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

    // A wall 60 cm high stands in the way. The sight test raises its line to
    // eye height, 150 cm above what it is given.
    w.sight = Some(SightHook::new(|a: [i32; 3], _: [i32; 3]| a[2] + 150 < 60));
    refused(&mut w);
    // A step of 40 cm does not.
    w.sight = Some(SightHook::new(|a: [i32; 3], _: [i32; 3]| a[2] + 150 < 40));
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
fn low_cover_hides_a_crouched_unit_from_its_enemies() {
    let mut w = sniper();
    // A crate one metre high: a line that ends lower than that is blocked.
    // The sight test adds eye height, 150 cm, to what it is given.
    w.sight = Some(SightHook::new(|_: [i32; 3], b: [i32; 3]| b[2] + 150 < 100));
    let blocked = |w: &World, a, b| w.sight_to(w.unit(a).unwrap(), w.unit(b).unwrap());
    assert!(!blocked(&w, FOE, ME));
    cover(&mut w, CoverOrder::Crouch);
    assert!(at(&w).0);
    assert!(blocked(&w, FOE, ME), "the crate hides the crouched unit");
    assert!(!blocked(&w, ME, FOE), "it rises to shoot");
    // Open ground hides nobody.
    w.sight = Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| false));
    assert!(!blocked(&w, FOE, ME));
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
