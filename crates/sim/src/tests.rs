use super::*;
use crate::resolve::Stats;
use play::repeat::Repeater;
use play::rotation::{self, ability};

const ME: EntityId = EntityId(1);
const FOE: EntityId = EntityId(2);

fn world() -> World {
    let mut w = World::default();
    let mut me = Unit::new(ME, 100_000, [0, 0, 0], false);
    me.target = Some(FOE);
    me.resource = Pool::new(0, 1_200, 0, 0);
    w.units = vec![me, Unit::new(FOE, 50_000, [0, 300, 0], true)];
    // Certain outcomes for these tests: no defence, no criticals. Rolls are
    // tested in `resolve` and in `faithful_rolls_*` below.
    for u in &mut w.units {
        u.stats = Stats {
            defence: 0,
            crit: 0,
            ..Stats::PLAYER
        };
    }
    let mut builder = AbilityDef::instant(ability("t.builder"), 1_000, 400);
    builder.builds = 100;
    let mut spender = AbilityDef::instant(ability("t.spender"), 4_000, 400);
    spender.cost = 300;
    let mut dot = AbilityDef::instant(ability("t.dot"), 500, 3_000);
    dot.debuff = Some((ability("t.dot_effect"), 18_000));
    let mut cast = AbilityDef::instant(ability("t.cast"), 6_000, 3_000);
    cast.activation = Some(Activation::Cast { ms: 2_000 });
    cast.interruptible = true;
    let mut cooldown = AbilityDef::instant(ability("t.big"), 9_000, 400);
    cooldown.cooldown = 30_000;
    w.abilities = vec![builder, spender, dot, cast, cooldown];
    w
}

fn run(w: &mut World, ms: Ms) {
    for _ in 0..ms / TICK {
        w.step(&[]);
    }
}

fn use_(w: &mut World, a: &str) -> Vec<Event> {
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability(a),
            aim: Aim::None,
        },
    )]);
    w.events.clone()
}

#[test]
fn gcd_cooldown_and_cost() {
    let mut w = world();
    assert!(matches!(use_(&mut w, "t.big")[0], Event::Used { .. }));
    assert!(matches!(
        use_(&mut w, "t.builder")[0],
        Event::Refused {
            why: Refusal::Gcd,
            ..
        }
    ));
    run(&mut w, GCD);
    assert!(matches!(
        use_(&mut w, "t.big")[0],
        Event::Refused {
            why: Refusal::Cooling,
            ..
        }
    ));
    assert!(matches!(
        use_(&mut w, "t.spender")[0],
        Event::Refused {
            why: Refusal::Cost,
            ..
        }
    ));
    assert_eq!(w.unit(FOE).unwrap().hp, 50_000 - 9_000);
}

#[test]
fn moving_breaks_a_cast() {
    let mut w = world();
    use_(&mut w, "t.cast");
    run(&mut w, 1_000);
    w.step(&[(ME, Intent::Move { x: 1.0, y: 0.0 })]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { .. }))
    );
    run(&mut w, 2_000);
    assert_eq!(w.unit(FOE).unwrap().hp, 50_000, "the cast never landed");
}

#[test]
fn a_cast_lands_when_it_fills() {
    let mut w = world();
    use_(&mut w, "t.cast");
    run(&mut w, 2_000);
    assert_eq!(w.unit(FOE).unwrap().hp, 50_000 - 6_000);
}

#[test]
fn alacrity_shortens_the_gcd() {
    let mut w = world();
    w.units[0].pace = 125;
    use_(&mut w, "t.builder");
    assert_eq!(w.units[0].gcd_until, w.now + 1_200);
}

/// The one-button rotation, driven by the sim's own view, plays a sensible
/// opener: debuff first, builder until it can spend, then spend.
#[test]
fn rotation_plays_through_the_sim() {
    let list = "use t.dot if ready, in_range, target_debuff_missing t.dot_effect\n\
                use t.spender if ready, in_range\n\
                use t.builder if ready, in_range\n";
    let p = rotation::parse(list).unwrap();
    let mut w = world();
    let mut used = vec![];
    for _ in 0..(12_000 / TICK) {
        let intents: Vec<_> = p
            .next(&w.view(ME))
            .map(|a| {
                (
                    ME,
                    Intent::Use {
                        ability: a,
                        aim: Aim::None,
                    },
                )
            })
            .into_iter()
            .collect();
        w.step(&intents);
        used.extend(w.events.iter().filter_map(|e| match e {
            Event::Used { ability, .. } => Some(*ability),
            _ => None,
        }));
        assert!(
            !w.events.iter().any(|e| matches!(e, Event::Refused { .. })),
            "the rotation never asks for what the sim refuses"
        );
    }
    let names = [
        "t.dot",
        "t.builder",
        "t.builder",
        "t.builder",
        "t.spender",
        "t.builder",
        "t.builder",
        "t.builder",
    ];
    assert_eq!(used, names.iter().map(|n| ability(n)).collect::<Vec<_>>());
}

/// Hold-to-attack: the basic attack goes again each GCD while held.
#[test]
fn hold_to_attack() {
    let mut w = world();
    let mut r = Repeater::default();
    r.press();
    let mut hits = 0;
    for _ in 0..(6_000 / TICK) {
        let ready = w.check(ME, ability("t.builder"), Some(FOE)).is_ok();
        let intents: Vec<_> = r
            .tick(ready)
            .then(|| {
                (
                    ME,
                    Intent::Use {
                        ability: ability("t.builder"),
                        aim: Aim::None,
                    },
                )
            })
            .into_iter()
            .collect();
        w.step(&intents);
        hits += w
            .events
            .iter()
            .filter(|e| matches!(e, Event::Hit { .. }))
            .count();
    }
    assert_eq!(hits, 4, "at 0, 1.5, 3 and 4.5 s");
}

#[test]
fn same_intents_same_world() {
    let script = |w: &mut World| {
        for i in 0..400u32 {
            let intent = match i % 7 {
                0 => Intent::Use {
                    ability: ability("t.builder"),
                    aim: Aim::None,
                },
                3 => Intent::Move { x: 0.3, y: -0.7 },
                5 => Intent::Use {
                    ability: ability("t.cast"),
                    aim: Aim::None,
                },
                _ => Intent::Use {
                    ability: ability("t.spender"),
                    aim: Aim::None,
                },
            };
            w.step(&[(ME, intent)]);
        }
        w.hash()
    };
    let (mut a, mut b) = (world(), world());
    assert_eq!(script(&mut a), script(&mut b));
    b.step(&[(ME, Intent::Move { x: 1.0, y: 0.0 })]);
    a.step(&[]);
    assert_ne!(a.hash(), b.hash());
}

// --- Free aim, block, stagger, interrupts, enemies ---------------------

/// A world with every extra rule on: aiming, block and stagger.
fn arena() -> World {
    let mut w = world();
    w.rules = Rules::all_extras();
    // ME at the origin facing +y; FOE 3 m ahead.
    let mut heavy = AbilityDef::instant(ability("foe.heavy"), 4_000, 400);
    heavy.activation = Some(Activation::Cast { ms: 1_000 });
    heavy.defence = Defence::Staggers;
    heavy.cooldown = 8_000;
    let mut slash = AbilityDef::instant(ability("foe.slash"), 800, 400);
    slash.cooldown = 2_000;
    let mut zap = AbilityDef::instant(ability("foe.zap"), 3_000, 2_000);
    zap.activation = Some(Activation::Cast { ms: 2_000 });
    zap.defence = Defence::Unblockable;
    zap.interruptible = true;
    let mut kick = AbilityDef::instant(ability("t.kick"), 100, 400);
    kick.on_gcd = false;
    kick.interrupts = 4_000;
    w.abilities.extend([heavy, slash, zap, kick]);
    w
}

fn foe_uses(w: &mut World, a: &str) {
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability(a),
            aim: Aim::Target(ME),
        },
    )]);
}

#[test]
fn free_aim_hits_what_is_in_front_and_whiffs_otherwise() {
    let mut w = arena();
    // Facing the foe (+y), in melee reach: hits.
    w.units[1].position = [50, 300, 0];
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Hit { on: FOE, .. }))
    );
    run(&mut w, GCD);
    // Facing away: swings at nothing, but the GCD still runs and it costs.
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Facing([0.0, -1.0, 0.0]),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Whiffed { by: ME, .. }))
    );
    assert!(w.units[0].gcd_until > w.now);
    run(&mut w, GCD);
    // Facing it but out of reach: a whiff too, never a refusal.
    w.units[1].position = [0, 2_000, 0];
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(e, Event::Whiffed { .. })));
    // A ranged ability aimed along a line strikes it at range.
    run(&mut w, GCD);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.dot"),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Hit { on: FOE, .. }))
    );
}

#[test]
fn blocking_cuts_weapon_damage_but_not_force() {
    let mut w = arena();
    w.step(&[(ME, Intent::Block(true))]);
    foe_uses(&mut w, "foe.slash");
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Blocked { amount: 200, .. }))
    );
    assert_eq!(w.unit(ME).unwrap().hp, 100_000 - 200);
    // While blocking: no abilities.
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::None,
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Refused {
            why: Refusal::Blocking,
            ..
        }
    )));
    // Force lightning goes straight through a block.
    run(&mut w, GCD);
    foe_uses(&mut w, "foe.zap");
    run(&mut w, 2_000);
    assert_eq!(w.unit(ME).unwrap().hp, 100_000 - 200 - 3_000);
}

#[test]
fn a_blocked_heavy_blow_staggers_its_attacker_once_in_a_while() {
    let mut w = arena();
    foe_uses(&mut w, "foe.heavy");
    // The player sees the wind-up and blocks in time.
    run(&mut w, 500);
    w.step(&[(ME, Intent::Block(true))]);
    run(&mut w, 600);
    let foe = w.unit(FOE).unwrap();
    assert!(foe.staggered(w.now), "staggered on landing");
    assert_eq!(w.unit(ME).unwrap().hp, 100_000 - 2_000);
    // Staggered: it can't act or move.
    foe_uses(&mut w, "foe.slash");
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Refused {
            why: Refusal::Staggered,
            ..
        }
    )));
    // Another stagger soon after does nothing (no stagger-locking).
    run(&mut w, STAGGER);
    w.stagger(FOE);
    assert!(!w.unit(FOE).unwrap().staggered(w.now));
    // Bosses are never staggered.
    w.units[1].staggerable = false;
    w.units[1].stagger_immune_until = 0;
    w.stagger(FOE);
    assert!(!w.unit(FOE).unwrap().staggered(w.now));
}

#[test]
fn an_interrupt_stops_a_force_cast_and_locks_it() {
    let mut w = arena();
    foe_uses(&mut w, "foe.zap");
    run(&mut w, 500);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.kick"),
            aim: Aim::Target(FOE),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Interrupted { who: FOE, .. }))
    );
    run(&mut w, 2_000);
    assert_eq!(w.unit(ME).unwrap().hp, 100_000, "the zap never landed");
    foe_uses(&mut w, "foe.zap");
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Refused {
            why: Refusal::Locked,
            ..
        }
    )));
}

#[test]
fn enemies_close_in_and_fight_through_the_same_rules() {
    let mut w = arena();
    w.units[1].position = [0, 1_000, 0];
    w.units[1].facing_deg = 180;
    w.units[1].speed = 12;
    w.units[1].brain = Some(ai::Brain::new(
        [0, 1_000, 0],
        vec![ability("foe.heavy"), ability("foe.slash")],
        300,
    ));
    run(&mut w, 3_000);
    let foe = w.unit(FOE).unwrap();
    assert!(
        dist2(foe.position, [0, 0, 0]) <= 400 * 400,
        "closed to striking distance"
    );
    assert!(w.unit(ME).unwrap().hp < 100_000, "and hit");
    // The player runs off past the leash: it gives up and walks home.
    w.units[1].hp = w.units[1].max_hp / 4;
    w.units[0].position = [0, -5_000, 0];
    let mut seen = vec![];
    for _ in 0..10_000 / TICK {
        w.step(&[]);
        seen.extend(w.events.iter().cloned());
    }
    let foe = w.unit(FOE).unwrap();
    assert_eq!(foe.target, None);
    assert!(dist2(foe.position, [0, 1_000, 0]) <= 100 * 100);
    assert_eq!(foe.hp, foe.max_hp);
    // Both ends are in the log with the health as a number.
    let (quarter, max_hp) = (foe.max_hp / 4, foe.max_hp);
    assert!(seen.iter().any(|e| matches!(
        e,
        Event::Leashed { who: FOE, hp, .. } if *hp == quarter
    )));
    assert!(seen.iter().any(|e| matches!(
        e,
        Event::ReturnedHome { who: FOE, hp, max_hp: m } if *hp == quarter && *m == max_hp
    )));
}

#[test]
fn isqrt_is_exact() {
    for n in [
        0i64,
        1,
        2,
        3,
        4,
        15,
        16,
        17,
        999_999,
        1_000_000,
        1 << 40,
        (1 << 40) + 1,
    ] {
        let r = isqrt(n);
        assert!(r * r <= n && (r + 1) * (r + 1) > n, "{n}");
    }
}

/// A cast with a cooldown used to be refused after paying for it.
#[test]
fn a_cast_with_a_cooldown_starts() {
    let mut w = arena();
    foe_uses(&mut w, "foe.heavy");
    assert!(!w.events.iter().any(|e| matches!(e, Event::Refused { .. })));
    assert!(w.unit(FOE).unwrap().caster.activating.is_some());
}

/// By default the world plays by SWTOR's rules: no player block, and no
/// aiming at nothing; a direction falls back to the target.
#[test]
fn faithful_rules_by_default() {
    let mut w = arena();
    w.rules = Rules::default();
    w.step(&[(ME, Intent::Block(true))]);
    assert!(!w.unit(ME).unwrap().blocking);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Facing([0.0, -1.0, 0.0]),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Hit { on: FOE, .. })),
        "hit the target behind, as SWTOR would"
    );
    run(&mut w, GCD);
    w.units[0].target = None;
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Refused {
            why: Refusal::NoTarget,
            ..
        }
    )));
}

/// With SWTOR's base numbers, about one weapon attack in twenty misses a
/// standard enemy, and a Force attack never does.
#[test]
fn faithful_rolls_against_a_standard_enemy() {
    let mut w = world();
    w.units[0].stats = Stats::PLAYER;
    w.units[1].stats = Stats::STANDARD_ENEMY;
    // Far more than the hits take, with room for the sim's percentages.
    w.units[1].hp = i64::MAX / 1_000;
    w.units[1].max_hp = i64::MAX / 1_000;
    let mut zap = AbilityDef::instant(ability("t.zap"), 100, 3_000);
    zap.attack = crate::resolve::Attack::Force;
    zap.on_gcd = false;
    let mut swing = AbilityDef::instant(ability("t.swing"), 100, 3_000);
    swing.on_gcd = false;
    w.abilities.extend([zap, swing]);
    let (mut defended, mut resisted, mut crits) = (0, 0, 0);
    for _ in 0..2_000 {
        w.step(&[
            (
                ME,
                Intent::Use {
                    ability: ability("t.swing"),
                    aim: Aim::Target(FOE),
                },
            ),
            (
                ME,
                Intent::Use {
                    ability: ability("t.zap"),
                    aim: Aim::Target(FOE),
                },
            ),
        ]);
        for e in &w.events {
            match e {
                Event::Defended { .. } => defended += 1,
                Event::Resisted { .. } => resisted += 1,
                Event::Hit { critical: true, .. } => crits += 1,
                _ => {}
            }
        }
    }
    assert!(
        (60..=140).contains(&defended),
        "about 5% of 2000 swings: {defended}"
    );
    assert!(
        (60..=140).contains(&resisted),
        "about 5% of 2000 zaps: {resisted}"
    );
    assert!(
        (140..=260).contains(&crits),
        "about 5% of ~3800 hits: {crits}"
    );
}

/// The same seed and intents give the same rolls; another seed doesn't.
#[test]
fn rolls_are_part_of_the_world() {
    let play = |seed: u64| {
        let mut w = world();
        w.rng = crate::resolve::Rng(seed);
        w.units[1].stats = Stats::STANDARD_ENEMY;
        for _ in 0..200 {
            w.step(&[(
                ME,
                Intent::Use {
                    ability: ability("t.builder"),
                    aim: Aim::Target(FOE),
                },
            )]);
        }
        w.hash()
    };
    assert_eq!(play(5), play(5));
    assert_ne!(play(5), play(6));
}

#[test]
fn quest_progress_is_part_of_the_world() {
    let mut w = world();
    let before = w.hash();
    w.quests.take(0xe000_dde9_0a0f_682e);
    let taken = w.hash();
    assert_ne!(before, taken);
    w.quests.set_step(0xe000_dde9_0a0f_682e, 11);
    assert_ne!(taken, w.hash());
}

#[test]
fn a_self_heal_restores_health() {
    let mut w = world();
    w.abilities.push(AbilityDef::healing(
        ability("t.mend"),
        Heal {
            coefficient: 0.0,
            standard_health: 10.0,
            share: (5.0, 5.0),
        },
        0,
    ));
    w.unit_mut(ME).unwrap().hp = 1_000;
    let events = use_(&mut w, "t.mend");
    // 5 x 10 points of standard health = 5,000 hundredths.
    assert_eq!(w.unit(ME).unwrap().hp, 6_000);
    assert!(matches!(
        events.as_slice(),
        [
            Event::Used { .. },
            Event::Healed {
                amount: 5_000,
                critical: false,
                ..
            }
        ]
    ));
}

#[test]
fn a_heal_crits_for_the_casters_surge() {
    let mut w = world();
    w.abilities.push(AbilityDef::healing(
        ability("t.mend"),
        Heal {
            coefficient: 0.0,
            standard_health: 10.0,
            share: (5.0, 5.0),
        },
        0,
    ));
    let me = w.unit_mut(ME).unwrap();
    me.hp = 1_000;
    me.stats.crit = 1_000; // certain
    me.stats.surge = 500; // half again
    let events = use_(&mut w, "t.mend");
    assert_eq!(w.unit(ME).unwrap().hp, 8_500);
    assert!(matches!(
        events.as_slice(),
        [
            Event::Used { .. },
            Event::Healed {
                amount: 7_500,
                critical: true,
                ..
            }
        ]
    ));
}

#[test]
fn an_overheal_stops_at_full_health() {
    let mut w = world();
    w.abilities.push(AbilityDef::healing(
        ability("t.mend"),
        Heal {
            coefficient: 0.0,
            standard_health: 10.0,
            share: (5.0, 5.0),
        },
        0,
    ));
    w.unit_mut(ME).unwrap().hp = 98_000;
    let events = use_(&mut w, "t.mend");
    assert_eq!(w.unit(ME).unwrap().hp, 100_000);
    // The event says what went back in, not what the heal was worth.
    assert!(matches!(
        events.as_slice(),
        [Event::Used { .. }, Event::Healed { amount: 2_000, .. }]
    ));
}

#[test]
fn the_sheets_bonus_healing_and_damage_reach_the_rolls() {
    use crate::resolve::{Rng, heal, stats_from_sheet};
    let sheet = swtor_prep::stats::Sheet {
        level: 75,
        bonus_damage: 1_000.0,
        bonus_healing: 900.0,
        max_health: 60_000.0,
        accuracy_percent: 100.0,
        crit_percent: 0.0,
        surge_percent: 50.0,
        alacrity_percent: 0.0,
        defence_percent: 5.0,
        shield_percent: 0.0,
        absorb_percent: 0.0,
        damage_reduction_percent: 20.0,
        pace_percent: 100,
    };
    let stats = stats_from_sheet(&sheet);
    assert_eq!((stats.bonus_damage, stats.bonus_healing), (100_000, 90_000));
    // A heal with no share, from that caster: 0.14 x 900 = 126 points.
    let mut rng = Rng(1);
    assert_eq!(heal(0.14, 0.0, 0.0, 1.0, &stats, &mut rng).0, 12_600);
}

#[test]
fn a_heal_reaches_an_ally_but_not_an_enemy() {
    let mut w = world();
    let ally = EntityId(3);
    let mut unit = Unit::new(ally, 50_000, [0, 0, 0], false);
    unit.hp = 40_000;
    w.units.push(unit);
    w.abilities.push(AbilityDef::healing(
        ability("t.mend"),
        Heal {
            coefficient: 0.0,
            standard_health: 10.0,
            share: (5.0, 5.0),
        },
        3_000,
    ));
    let aim = |t| Intent::Use {
        ability: ability("t.mend"),
        aim: Aim::Target(t),
    };
    w.step(&[(ME, aim(ally))]);
    assert_eq!(w.unit(ally).unwrap().hp, 45_000);
    run(&mut w, GCD);
    // Aimed at an enemy, it heals the caster instead, as in SWTOR.
    w.unit_mut(ME).unwrap().hp = 90_000;
    w.step(&[(ME, aim(FOE))]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::Healed { on, .. } if *on == ME))
    );
    assert_eq!(w.unit(ME).unwrap().hp, 95_000);
    assert_eq!(w.unit(FOE).unwrap().hp, 50_000);
}

#[test]
fn a_leap_carries_its_user_to_the_target() {
    let mut w = world();
    let mut leap = AbilityDef::instant(ability("t.leap"), 100, 3_000);
    leap.leap = true;
    w.abilities.push(leap);
    w.unit_mut(FOE).unwrap().position = [0, 2_000, 0];
    use_(&mut w, "t.leap");
    assert!(w.unit(ME).unwrap().leaping.is_some());
    // Moving does nothing while in the air.
    w.move_by(ME, 50, 0);
    run(&mut w, LEAP_MS + TICK);
    let me = w.unit(ME).unwrap();
    assert!(me.leaping.is_none());
    assert_eq!(me.position, [0, 2_000 - LEAP_STOP_CM, 0]);
}

#[test]
fn a_guard_adds_defence_and_cuts_damage_until_it_ends() {
    let mut w = world();
    let mut ward = AbilityDef::instant(ability("t.ward"), 0, 0);
    ward.on_gcd = false;
    ward.guard = Some(Guard {
        ms: 5_000,
        defence: 0,
        weapon_cut: 250,
        force_cut: 0,
    });
    w.abilities.push(ward);
    let events = use_(&mut w, "t.ward");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Guarded { who, .. } if *who == ME))
    );
    // The foe's strike lands for 75% while the guard lasts.
    let hit = |w: &mut World| {
        let before = w.unit(ME).unwrap().hp;
        w.unit_mut(FOE).unwrap().target = Some(ME);
        w.step(&[(
            FOE,
            Intent::Use {
                ability: ability("t.builder"),
                aim: Aim::Target(ME),
            },
        )]);
        before - w.unit(ME).unwrap().hp
    };
    run(&mut w, GCD);
    let guarded = hit(&mut w);
    run(&mut w, 5_000);
    let open = hit(&mut w);
    assert!(open > 0);
    assert_eq!(guarded, open * 3 / 4);
}

#[test]
fn breaking_a_channel_by_moving_releases_the_global_cooldown() {
    let mut w = world();
    let mut chan = AbilityDef::instant(ability("t.channel"), 1_000, 3_000);
    chan.activation = Some(Activation::channel(3_000, 1_000, false));
    w.abilities.push(chan);
    use_(&mut w, "t.channel");
    assert!(w.unit(ME).unwrap().gcd_until > w.now);
    w.step(&[(ME, Intent::Move { x: 1.0, y: 0.0 })]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { .. }))
    );
    assert!(
        w.unit(ME).unwrap().gcd_until <= w.now,
        "ending a channel early should release the GCD"
    );
}

#[test]
fn encounter_group_aggro_pulls_peers_and_waits_for_pull_delay() {
    let mut w = world();
    let peer = EntityId(3);
    w.units.push(Unit::new(peer, 50_000, [2_500, 0, 0], true));
    // FOE is within 800 cm of ME, while peer is 2500 cm away (outside its own aggro radius)
    // but shares encounter group 7.
    w.unit_mut(FOE).unwrap().position = [300, 0, 0];
    w.unit_mut(FOE).unwrap().brain = Some(ai::Brain::swtor(
        [300, 0, 0],
        vec![ability("t.builder")],
        400,
        800,
        Some(7),
    ));
    w.unit_mut(peer).unwrap().brain = Some(ai::Brain::swtor(
        [2_500, 0, 0],
        vec![ability("t.builder")],
        400,
        800,
        Some(7),
    ));
    w.step(&[]);
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME));
    assert_eq!(
        w.unit(peer).unwrap().target,
        Some(ME),
        "encounter group peer should pull with FOE"
    );
    // During the 750 ms pull delay, FOE has not attacked yet.
    let hp_before = w.unit(ME).unwrap().hp;
    run(&mut w, 500);
    assert_eq!(w.unit(ME).unwrap().hp, hp_before);
    // After 750 ms, FOE lands its first strike.
    run(&mut w, 400);
    assert!(w.unit(ME).unwrap().hp < hp_before);
}

#[test]
fn zero_aggro_enemy_stays_passive_until_attacked() {
    let mut w = world();
    w.unit_mut(FOE).unwrap().position = [0, 0, 0];
    w.unit_mut(FOE).unwrap().brain = Some(ai::Brain::swtor(
        [0, 0, 0],
        vec![ability("t.builder")],
        400,
        0,
        None,
    ));
    run(&mut w, 1_000);
    assert_eq!(
        w.unit(FOE).unwrap().target,
        None,
        "zero-aggro enemy must not proximity-pull even at distance 0"
    );
    // Attacking it adds threat and causes it to fight back.
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.builder"),
            aim: Aim::Target(FOE),
        },
    )]);
    w.step(&[]);
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME));
}

#[test]
fn a_stun_holds_the_target_and_breaks_its_cast() {
    let mut w = world();
    let mut stun = AbilityDef::instant(ability("t.stun"), 100, 400);
    stun.stun = 2_000;
    w.abilities.push(stun);
    // The foe starts a cast, and the stun breaks it.
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability("t.cast"),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.unit(FOE).unwrap().caster.activating.is_some());
    let events = use_(&mut w, "t.stun");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Stunned { who, .. } if *who == FOE))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { by, .. } if *by == FOE))
    );
    let now = w.now;
    assert!(w.unit(FOE).unwrap().staggered(now));
    // A stunned unit does not move.
    let before = w.unit(FOE).unwrap().position;
    w.move_by(FOE, 50, 0);
    assert_eq!(w.unit(FOE).unwrap().position, before);
    run(&mut w, 2_100);
    let now = w.now;
    assert!(!w.unit(FOE).unwrap().staggered(now));
}

#[test]
fn boss_staggerable_false_on_spawn() {
    let mut boss = Unit::new(FOE, 100_000, [0, 0, 0], true);
    boss.set_rank(11);
    assert!(!boss.staggerable);
    assert_eq!(boss.toughness, 11);
    let mut champion = Unit::new(EntityId(3), 100_000, [0, 0, 0], true);
    champion.set_rank(6);
    assert!(!champion.staggerable);
    let mut elite = Unit::new(EntityId(4), 100_000, [0, 0, 0], true);
    elite.set_rank(5);
    assert!(elite.staggerable);
    // The player and companion toughness values count as standard.
    for t in [7, 8] {
        let mut standard = Unit::new(EntityId(5), 100_000, [0, 0, 0], true);
        standard.set_rank(t);
        assert!(standard.staggerable, "toughness {t}");
    }
}

#[test]
fn a_boss_shrugs_off_a_stun() {
    let mut w = world();
    let mut stun = AbilityDef::instant(ability("t.stun"), 100, 400);
    stun.stun = 2_000;
    w.abilities.push(stun);
    w.unit_mut(FOE).unwrap().staggerable = false;
    let events = use_(&mut w, "t.stun");
    assert!(!events.iter().any(|e| matches!(e, Event::Stunned { .. })));
}

#[test]
fn a_slow_cuts_speed_until_it_ends() {
    let mut w = world();
    let mut slow = AbilityDef::instant(ability("t.slow"), 100, 400);
    slow.slow = Some((50, 3_000));
    w.abilities.push(slow);
    let full = w.unit(FOE).unwrap().speed;
    let events = use_(&mut w, "t.slow");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Slowed { percent: 50, .. }))
    );
    assert_eq!(w.speed_of(FOE), full / 2);
    assert!(
        w.auras_on(FOE).any(|a| a.def.slow == Some(50)),
        "the slow is an aura on the foe"
    );
    run(&mut w, 3_100);
    assert_eq!(w.speed_of(FOE), full);
}

#[test]
fn a_brain_skips_an_ability_whose_chance_fails() {
    let mut w = world();
    w.unit_mut(FOE).unwrap().position = [300, 0, 0];
    let mut brain = ai::Brain::new(
        [300, 0, 0],
        vec![ability("t.big"), ability("t.builder")],
        400,
    );
    // A 0% chance is never used (a missing chance would mean 100%), so the
    // foe falls through to the next ability in line.
    brain.chances = vec![0, 100];
    w.unit_mut(FOE).unwrap().brain = Some(brain);
    let mut used = vec![];
    for _ in 0..200 {
        w.step(&[]);
        for e in &w.events {
            if let Event::Used { by, ability, .. } = e
                && *by == FOE
            {
                used.push(*ability);
            }
        }
    }
    assert!(!used.is_empty());
    assert!(used.iter().all(|a| *a == ability("t.builder")));
}

#[test]
fn a_unit_with_god_mode_takes_no_damage() {
    let mut w = world();
    w.unit_mut(FOE).unwrap().position = [200, 0, 0];
    w.unit_mut(ME).unwrap().god_mode = true;
    let start_hp = w.unit(ME).unwrap().hp;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability("t.big"),
            aim: Aim::Target(ME),
        },
    )]);
    assert_eq!(w.unit(ME).unwrap().hp, start_hp);
    assert!(w.unit(ME).unwrap().alive());
}

#[test]
fn a_rest_heals_out_of_combat_only() {
    let mut w = world();
    let mut rest = AbilityDef::instant(ability("t.rest"), 0, 0);
    rest.regen = 70;
    w.abilities.push(rest);
    w.unit_mut(ME).unwrap().hp = 50_000;
    // The foe is fighting the player, so the rest waits.
    w.unit_mut(FOE).unwrap().target = Some(ME);
    let events = use_(&mut w, "t.rest");
    assert!(matches!(
        events[0],
        Event::Refused {
            why: Refusal::Busy,
            ..
        }
    ));
    w.unit_mut(FOE).unwrap().target = None;
    use_(&mut w, "t.rest");
    assert_eq!(w.unit(ME).unwrap().hp, 57_000);
}

#[test]
fn a_pull_brings_the_target_to_the_user() {
    let mut w = world();
    let mut pull = AbilityDef::instant(ability("t.pull"), 100, 3_000);
    pull.pull = true;
    w.abilities.push(pull);
    w.unit_mut(FOE).unwrap().position = [0, 2_000, 0];
    use_(&mut w, "t.pull");
    run(&mut w, LEAP_MS + TICK);
    assert_eq!(w.unit(FOE).unwrap().position, [0, LEAP_STOP_CM, 0]);
}

#[test]
fn min_range_refuses_too_close_and_allows_inside_band() {
    let mut w = world();
    let mut leap = AbilityDef::instant(ability("t.leap"), 1_000, 3_000);
    leap.min_range = 1_000;
    leap.leap = true;
    w.abilities.push(leap);
    // 5 m away: closer than 10 m min_range -> Refusal::TooClose.
    w.unit_mut(FOE).unwrap().position = [0, 500, 0];
    let ev = use_(&mut w, "t.leap");
    assert!(matches!(
        ev[0],
        Event::Refused {
            why: Refusal::TooClose,
            ..
        }
    ));
    // 15 m away: inside 10..30 m -> succeeds.
    w.unit_mut(FOE).unwrap().position = [0, 1_500, 0];
    let ev = use_(&mut w, "t.leap");
    assert!(ev.iter().any(|e| matches!(e, Event::Used { .. })));
}

#[test]
fn cover_blocks_leap_and_pull() {
    let mut w = world();
    let mut leap = AbilityDef::instant(ability("t.leap"), 1_000, 3_000);
    leap.leap = true;
    w.abilities.push(leap);
    w.unit_mut(FOE).unwrap().position = [0, 1_500, 0];
    w.toggle_cover(FOE);
    // Going into cover between steps is reported with the next step.
    let ev = use_(&mut w, "t.leap");
    assert!(matches!(ev[0], Event::CoverChanged { in_cover: true, .. }));
    assert!(matches!(
        ev[1],
        Event::Refused {
            why: Refusal::TargetInCover,
            ..
        }
    ));
}

#[test]
fn target_rule_hostility_enforcement() {
    let mut w = world();
    let ally = EntityId(3);
    w.units.push(Unit::new(ally, 50_000, [0, 200, 0], false));
    // An enemy ability refuses a friendly target.
    w.unit_mut(ME).unwrap().target = Some(ally);
    let ev = use_(&mut w, "t.builder");
    assert!(matches!(
        ev[0],
        Event::Refused {
            why: Refusal::InvalidTarget,
            ..
        }
    ));
    // A friendly ability refuses a hostile target.
    let mut buff = AbilityDef::instant(ability("t.buff"), 0, 400);
    buff.target_rule = TargetRule::Friendly;
    w.abilities.push(buff);
    w.unit_mut(ME).unwrap().target = Some(FOE);
    let ev = use_(&mut w, "t.buff");
    assert!(matches!(
        ev[0],
        Event::Refused {
            why: Refusal::InvalidTarget,
            ..
        }
    ));
    // The same friendly ability accepts the ally.
    w.unit_mut(ME).unwrap().target = Some(ally);
    let ev = use_(&mut w, "t.buff");
    assert!(ev.iter().any(|e| matches!(e, Event::Used { .. })));
}

#[test]
fn los_blocked_refusal() {
    let mut w = world();
    let mut shot = AbilityDef::instant(ability("t.shot"), 1_000, 2_000);
    shot.flags.requires_line_of_sight = true;
    w.abilities.push(shot);
    w.unit_mut(FOE).unwrap().position = [0, 1_000, 0];
    w.sight = Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| true));
    let ev = use_(&mut w, "t.shot");
    assert!(matches!(
        ev[0],
        Event::Refused {
            why: Refusal::NoLineOfSight,
            ..
        }
    ));
    w.sight = Some(SightHook::new(|_: [i32; 3], _: [i32; 3]| false));
    let ev = use_(&mut w, "t.shot");
    assert!(ev.iter().any(|e| matches!(e, Event::Used { .. })));
}

#[test]
fn single_target_arc_check() {
    let mut w = world();
    let mut cleave = AbilityDef::instant(ability("t.cleave"), 1_000, 500);
    cleave.target_arc_deg = 90;
    w.abilities.push(cleave);
    w.unit_mut(ME).unwrap().facing_deg = 0;
    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    let ev = use_(&mut w, "t.cleave");
    assert!(ev.iter().any(|e| matches!(e, Event::Used { .. })));
    run(&mut w, GCD);
    w.unit_mut(ME).unwrap().facing_deg = 180;
    let ev = use_(&mut w, "t.cleave");
    assert!(matches!(
        ev[0],
        Event::Refused {
            why: Refusal::OutOfArc,
            ..
        }
    ));
    // The offset turns the arc from the caster's facing.
    w.unit_mut(ME).unwrap().facing_deg = 0;
    w.abilities
        .iter_mut()
        .find(|a| a.id == ability("t.cleave"))
        .unwrap()
        .target_arc_offset_deg = 90;
    w.unit_mut(FOE).unwrap().position = [300, 0, 0];
    let ev = use_(&mut w, "t.cleave");
    assert!(ev.iter().any(|e| matches!(e, Event::Used { .. })));
}

#[test]
fn free_aim_honors_range_and_min_range() {
    use crate::aura::{AuraDef, MetaMod, MetaStat, PERMANENT};
    let mut w = world();
    w.rules.free_aim = true;
    let mut jab = AbilityDef::instant(ability("t.jab"), 1_000, 400);
    jab.min_range = 200;
    w.abilities.push(jab);
    let dir = [0.0, 1.0, 0.0];
    // Inside min range: nothing is struck.
    w.unit_mut(FOE).unwrap().position = [0, 150, 0];
    assert_eq!(
        w.check_aim(ME, ability("t.jab"), Aim::Facing(dir)),
        Ok(None)
    );
    // Inside the band: the foe is struck.
    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    assert_eq!(
        w.check_aim(ME, ability("t.jab"), Aim::Facing(dir)),
        Ok(Some(FOE))
    );
    // A range talent extends the reach `reach_of` uses.
    let short = AbilityDef::instant(ability("t.short"), 1_000, 200);
    w.abilities.push(short);
    w.unit_mut(FOE).unwrap().position = [0, 400, 0];
    assert_eq!(
        w.check_aim(ME, ability("t.short"), Aim::Facing(dir)),
        Ok(None)
    );
    let mut talent = AuraDef::new(ability("t.talent"), PERMANENT);
    talent.meta = vec![MetaMod {
        abilities: vec![ability("t.short")],
        tags: vec![],
        stat: MetaStat::Range,
        value: 300,
    }];
    w.apply_aura(ME, ME, &talent);
    assert_eq!(
        w.check_aim(ME, ability("t.short"), Aim::Facing(dir)),
        Ok(Some(FOE))
    );
}

#[test]
fn aoe_sphere_and_ground_circle_hit_multiple_targets() {
    let mut w = world();
    let foe2 = EntityId(3);
    let mut u2 = Unit::new(foe2, 100_000, [100, 400, 0], true);
    u2.stats.defence = 0;
    w.units.push(u2);
    w.unit_mut(FOE).unwrap().position = [0, 400, 0];
    w.unit_mut(FOE).unwrap().stats.defence = 0;

    let mut sweep = AbilityDef::instant(ability("t.sweep"), 2_000, 500);
    sweep.aoe = AoE::Sphere {
        radius_cm: 500,
        max_targets: 8,
    };
    w.abilities.push(sweep);
    let ev = use_(&mut w, "t.sweep");
    let hits: Vec<EntityId> = ev
        .iter()
        .filter_map(|e| match *e {
            Event::Hit { on, .. } => Some(on),
            _ => None,
        })
        .collect();
    assert!(
        hits.contains(&FOE) && hits.contains(&foe2),
        "both foes hit: {hits:?}"
    );

    // Ground-targeted AoE via Aim::Ground.
    let mut mortar = AbilityDef::instant(ability("t.mortar"), 2_000, 3_000);
    mortar.target_rule = TargetRule::GroundAoE;
    mortar.aoe = AoE::GroundCircle {
        radius_cm: 600,
        max_targets: 8,
    };
    mortar.on_gcd = false;
    w.abilities.push(mortar);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ability("t.mortar"),
            aim: Aim::Ground([0.5, 4.0, 0.0]),
        },
    )]);
    let g_hits: Vec<EntityId> = w
        .events
        .iter()
        .filter_map(|e| match *e {
            Event::Hit { on, .. } => Some(on),
            _ => None,
        })
        .collect();
    assert!(
        g_hits.contains(&FOE) && g_hits.contains(&foe2),
        "ground AoE hit both: {g_hits:?}"
    );
}

#[test]
fn aoe_heal_hits_multiple_allies() {
    let mut w = world();
    let ally = EntityId(3);
    let mut a = Unit::new(ally, 100_000, [150, 0, 0], false);
    a.hp = 20_000;
    a.stats.defence = 0;
    w.units.push(a);
    w.unit_mut(ME).unwrap().hp = 40_000;
    w.unit_mut(ME).unwrap().target = Some(ally);
    let mut heal = AbilityDef::instant(ability("t.aoeheal"), 0, 3_000);
    heal.target_rule = TargetRule::Friendly;
    heal.aoe = AoE::Sphere {
        radius_cm: 500,
        max_targets: 8,
    };
    heal.heal = Some(Heal {
        coefficient: 0.0,
        standard_health: 100_000.0,
        share: (0.1, 0.1),
    });
    w.abilities.push(heal);
    let ev = use_(&mut w, "t.aoeheal");
    let healed: Vec<EntityId> = ev
        .iter()
        .filter_map(|e| match *e {
            Event::Healed { on, .. } => Some(on),
            _ => None,
        })
        .collect();
    assert!(
        healed.contains(&ally) && healed.contains(&ME),
        "both allies healed: {healed:?}"
    );
    assert!(w.unit(ally).unwrap().hp > 20_000);
    assert!(w.unit(ME).unwrap().hp > 40_000);
}

#[test]
fn ground_aoe_enforces_min_range() {
    let mut w = world();
    let mut mortar = AbilityDef::instant(ability("t.mortar"), 2_000, 3_000);
    mortar.target_rule = TargetRule::GroundAoE;
    mortar.aoe = AoE::GroundCircle {
        radius_cm: 600,
        max_targets: 8,
    };
    mortar.min_range = 500;
    mortar.on_gcd = false;
    w.abilities.push(mortar);
    assert_eq!(
        w.check_aim(ME, ability("t.mortar"), Aim::Ground([1.0, 0.0, 0.0])),
        Err(Refusal::TooClose)
    );
    assert_eq!(
        w.check_aim(ME, ability("t.mortar"), Aim::Ground([40.0, 0.0, 0.0])),
        Err(Refusal::OutOfRange)
    );
    assert_eq!(
        w.check_aim(ME, ability("t.mortar"), Aim::Ground([10.0, 0.0, 0.0])),
        Ok(None)
    );
}

#[test]
fn enemy_ground_cast_emits_telegraph_until_cast_ends() {
    let mut w = world();
    let mut cast = AbilityDef::instant(ability("t.quake"), 0, 3_000);
    cast.target_rule = TargetRule::GroundAoE;
    cast.aoe = AoE::GroundCircle {
        radius_cm: 400,
        max_targets: 8,
    };
    cast.activation = Some(Activation::Cast { ms: 2_000 });
    cast.on_gcd = false;
    w.abilities.push(cast);
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability("t.quake"),
            aim: Aim::Ground([0.0, 0.0, 0.0]),
        },
    )]);
    let tele = w.events.iter().find_map(|e| match *e {
        Event::Telegraph {
            by,
            ability: id,
            kind,
            center,
            radius_cm,
            until,
        } => Some((by, id, kind, center, radius_cm, until)),
        _ => None,
    });
    let (by, id, kind, center, radius_cm, until) = tele.expect("telegraph emitted");
    assert_eq!(by, FOE);
    assert_eq!(id, ability("t.quake"));
    assert_eq!(kind, TelegraphKind::GroundArea);
    assert_eq!(center, [0, 0, 0]);
    assert_eq!(radius_cm, 400);
    assert_eq!(until, w.now + 2_000);
}

#[test]
fn enemy_cone_and_sphere_casts_emit_telegraphs_in_classic_mode() {
    let mut w = world();
    assert!(!w.rules.any());

    let mut cone = AbilityDef::instant(ability("t.flame_cone"), 0, 1_000);
    cone.aoe = AoE::Cone {
        range_cm: 800,
        half_arc_deg: 45,
        max_targets: 8,
    };
    cone.activation = Some(Activation::Cast { ms: 1_500 });
    cone.on_gcd = false;
    w.abilities.push(cone);

    let mut nova = AbilityDef::instant(ability("t.nova"), 0, 0);
    nova.aoe = AoE::Sphere {
        radius_cm: 600,
        max_targets: 8,
    };
    nova.activation = Some(Activation::Cast { ms: 1_800 });
    nova.on_gcd = false;
    w.abilities.push(nova);

    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability("t.flame_cone"),
            aim: Aim::Target(ME),
        },
    )]);
    let cone_tele = w.events.iter().find_map(|e| match *e {
        Event::Telegraph {
            by,
            ability: id,
            kind,
            center,
            radius_cm,
            until,
        } => Some((by, id, kind, center, radius_cm, until)),
        _ => None,
    });
    let (by, id, kind, center, radius_cm, until) = cone_tele.expect("cone telegraph emitted");
    assert_eq!(by, FOE);
    assert_eq!(id, ability("t.flame_cone"));
    assert_eq!(kind, TelegraphKind::ConeArea);
    assert_eq!(center, w.unit(FOE).unwrap().position);
    assert_eq!(radius_cm, 800);
    assert_eq!(until, w.now + 1_500);

    // Advance past cone cast so FOE can cast caster-centered Sphere AoE.
    for _ in 0..80 {
        w.step(&[]);
    }
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ability("t.nova"),
            aim: Aim::Target(ME),
        },
    )]);
    let nova_tele = w.events.iter().find_map(|e| match *e {
        Event::Telegraph {
            by,
            ability: id,
            kind,
            center,
            radius_cm,
            until,
        } => Some((by, id, kind, center, radius_cm, until)),
        _ => None,
    });
    let (by, id, kind, center, radius_cm, until) = nova_tele.expect("sphere telegraph emitted");
    assert_eq!(by, FOE);
    assert_eq!(id, ability("t.nova"));
    assert_eq!(kind, TelegraphKind::GroundArea);
    assert_eq!(center, w.unit(FOE).unwrap().position);
    assert_eq!(radius_cm, 600);
    assert_eq!(until, w.now + 1_800);
}

#[test]
fn natural_cover_point_selection_roll_to_cover_and_directional_arc() {
    let mut w = world();
    w.unit_mut(ME).unwrap().position = [0, 0, 0];
    w.unit_mut(FOE).unwrap().position = [1_200, 0, 0];
    // Natural cover point 6 m east (+X = 90 deg bearing), facing east toward FOE.
    w.unit_mut(ME).unwrap().can_take_cover = true;
    w.set_cover_points(vec![CoverPoint {
        position: [600, 0, 0],
        facing_deg: 90,
        half_length_cm: 150,
        height_cm: 100,
    }]);

    w.toggle_cover(ME);
    let me = w.unit(ME).unwrap();
    assert!(me.in_cover);
    assert_eq!(me.cover_point, Some(0));
    assert_eq!(me.cover_facing_deg, Some(90));
    assert!(
        me.leaping.is_some(),
        "rolling to natural cover starts a leap"
    );

    // Step until the roll finishes at the cover point.
    for _ in 0..40 {
        w.step(&[]);
    }
    let me = w.unit(ME).unwrap();
    assert_eq!(me.position, [600, 0, 0]);
    assert!(me.in_cover);

    // FOE is east of ME (+X = 90 deg): inside the frontal +/-90 deg arc -> protected.
    assert!(w.cover_protects_against(FOE, ME, false));
    // `ignores_cover` bypasses natural cover.
    assert!(!w.cover_protects_against(FOE, ME, true));

    // Move FOE behind ME (west, -X = 270 deg): outside the frontal arc -> not protected.
    w.unit_mut(FOE).unwrap().position = [-200, 0, 0];
    assert!(!w.cover_protects_against(FOE, ME, false));

    // Exiting cover clears natural cover state.
    w.toggle_cover(ME);
    let me = w.unit(ME).unwrap();
    assert!(!me.in_cover);
    assert_eq!(me.cover_point, None);
    assert_eq!(me.cover_facing_deg, None);
}

#[test]
fn cover_conditions_gate_requires_cover_and_requires_not_in_cover() {
    let mut w = world();
    let mut snipe = AbilityDef::instant(ability("t.snipe"), 0, 3_000);
    snipe.flags.requires_cover = true;
    let mut roll = AbilityDef::instant(ability("t.roll"), 0, 0);
    roll.flags.requires_not_in_cover = true;
    w.abilities.push(snipe);
    w.abilities.push(roll);

    assert_eq!(
        w.check(ME, ability("t.snipe"), Some(FOE)),
        Err(Refusal::Locked)
    );
    assert_eq!(w.check(ME, ability("t.roll"), None), Ok(()));

    w.toggle_cover(ME);
    assert_eq!(w.check(ME, ability("t.snipe"), Some(FOE)), Ok(()));
    assert_eq!(w.check(ME, ability("t.roll"), None), Err(Refusal::Locked));
}

#[test]
fn channel_survives_small_settle_step_and_breaks_on_jump_releasing_gcd() {
    let mut w = world();
    let mut chan = AbilityDef::instant(ability("t.chan"), 1_000, 3_000);
    chan.activation = Some(Activation::channel(3_000, 1_000, false));
    w.abilities.push(chan);
    use_(&mut w, "t.chan");
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
    // 20 cm settle step is within CHANNEL_MOVE_TOLERANCE_CM (50 cm): channel holds.
    w.move_by(ME, 20, 0);
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
    // Jumping cancels the channel and releases the remaining GCD.
    w.step(&[(ME, Intent::Jump)]);
    assert!(w.unit(ME).unwrap().caster.activating.is_none());
    assert!(w.unit(ME).unwrap().gcd_until <= w.now);
}

/// A world where FOE jabs ME (`n` hits) while ME casts `t.cast`, which
/// uses pushback when `flagged`. Returns how far the cast was pushed back.
fn pushed_back(flagged: bool, setup: impl FnOnce(&mut World), hits: usize) -> Ms {
    let mut w = world();
    let mut cast = AbilityDef::instant(ability("t.pcast"), 1_000, 3_000);
    cast.activation = Some(Activation::Cast { ms: 2_000 });
    cast.flags.uses_pushback = flagged;
    w.abilities.push(cast);
    let mut jab = AbilityDef::instant(ability("t.jab"), 500, 3_000);
    jab.on_gcd = false;
    w.abilities.push(jab);
    w.unit_mut(ME).unwrap().stats.defence = 0;
    setup(&mut w);
    use_(&mut w, "t.pcast");
    let orig_end = w.unit(ME).unwrap().caster.activating.unwrap().ends;
    for _ in 0..hits {
        w.step(&[(
            FOE,
            Intent::Use {
                ability: ability("t.jab"),
                aim: Aim::Target(ME),
            },
        )]);
    }
    w.unit(ME).unwrap().caster.activating.unwrap().ends - orig_end
}

#[test]
fn pushback_respects_flag_and_cover() {
    // A cast that uses pushback moves 500 ms a hit, up to 1000 ms in all.
    assert_eq!(pushed_back(true, |_| {}, 1), CAST_PUSHBACK_MS);
    assert_eq!(pushed_back(true, |_| {}, 3), CAST_PUSHBACK_LIMIT_MS);
    // A cast whose ability does not use pushback never moves.
    assert_eq!(pushed_back(false, |_| {}, 3), 0);
    // Cover stops pushback.
    assert_eq!(
        pushed_back(true, |w| w.unit_mut(ME).unwrap().in_cover = true, 3),
        0
    );
    // So does the pushback stat at 1.0 (Psychic Barrier); at 0.5 each push
    // is halved.
    for (resist, one) in [(1_000, 0), (500, CAST_PUSHBACK_MS / 2)] {
        let got = pushed_back(
            true,
            |w| {
                let mut a = aura::AuraDef::new(ability("t.resist"), aura::PERMANENT);
                a.stats = vec![(aura::Stat::PushbackResist, resist)];
                w.apply_aura(ME, ME, &a);
            },
            1,
        );
        assert_eq!(got, one, "resist {resist}");
    }
}

#[test]
fn shared_cooldown_group_locks_members() {
    let mut w = world();
    let shared = 0xe000_6c98_6253_9612;
    let mut shiv = AbilityDef::instant(ability("t.shiv"), 1_000, 400);
    shiv.cooldown = 6_000;
    shiv.shared_timers = vec![shared];
    let mut veiled = AbilityDef::instant(ability("t.veiled"), 1_000, 400);
    veiled.cooldown = 9_000;
    veiled.shared_timers = vec![shared];
    // Off the global cooldown, so only the shared timer can refuse it.
    veiled.on_gcd = false;
    let mut other = AbilityDef::instant(ability("t.other"), 1_000, 400);
    other.cooldown = 6_000;
    other.shared_timers = vec![7];
    w.abilities.extend([shiv, veiled, other]);
    use_(&mut w, "t.shiv");
    // Using Shiv cools Veiled Strike for Shiv's 6 s, and nothing else.
    assert_eq!(
        w.check_ready(ME, ability("t.veiled")),
        Err(Refusal::Cooling)
    );
    let (ready, whole) = w.cooldown_of(ME, ability("t.veiled")).unwrap();
    assert_eq!(ready, w.cooldown_of(ME, ability("t.shiv")).unwrap().0);
    assert_eq!(
        whole, 9_000,
        "the bar shows the longer of its own and the hold"
    );
    assert_eq!(w.cooldown_of(ME, ability("t.other")), None);
    run(&mut w, 6_000);
    assert_eq!(w.check_ready(ME, ability("t.veiled")), Ok(()));
}

#[test]
fn ignore_alacrity_keeps_base_times() {
    let mut w = world();
    let mut rest = AbilityDef::instant(ability("t.rest"), 0, 0);
    rest.cooldown = 10_000;
    rest.activation = Some(Activation::Cast { ms: 2_000 });
    rest.flags.ignore_alacrity = true;
    let mut quick = AbilityDef::instant(ability("t.quick"), 0, 0);
    quick.cooldown = 10_000;
    quick.on_gcd = false;
    w.abilities.extend([rest, quick]);
    w.unit_mut(ME).unwrap().pace = 125;
    use_(&mut w, "t.rest");
    let a = w.unit(ME).unwrap().caster.activating.unwrap();
    let start = a.started;
    assert_eq!(a.ends - a.started, 2_000, "its cast is not shortened");
    w.cancel_cast(ME);
    let (ready, whole) = w.cooldown_of(ME, ability("t.rest")).unwrap();
    assert_eq!(whole, 10_000);
    assert_eq!(ready - start, 10_000);
    use_(&mut w, "t.quick");
    assert_eq!(w.cooldown_of(ME, ability("t.quick")).unwrap().1, 8_000);
}

#[test]
fn periodic_dot_ticks_and_taunt_forces_threat_target() {
    let mut w = world();
    let mut dot = AbilityDef::instant(ability("t.pdot"), 500, 3_000);
    dot.periodic = Some(PeriodicEffect {
        tick_amount: 1_000,
        interval_ms: 100,
        duration_ms: 250,
        is_heal: false,
    });
    w.abilities.push(dot);
    w.unit_mut(FOE).unwrap().stats.defence = 0;
    w.unit_mut(FOE).unwrap().stats.armour = 0;
    w.unit_mut(FOE).unwrap().stats.shield = 0;
    w.unit_mut(FOE).unwrap().brain = Some(ai::Brain::swtor([0, 300, 0], vec![], 500, 1_200, None));
    let start_hp = w.unit(FOE).unwrap().hp;
    use_(&mut w, "t.pdot");
    run(&mut w, 300);
    assert!(
        w.unit(FOE).unwrap().hp <= start_hp - 2_000,
        "DoT ticked (hp={} vs start={})",
        w.unit(FOE).unwrap().hp,
        start_hp
    );

    let mut taunt = AbilityDef::instant(ability("t.taunt"), 0, 3_000);
    taunt.taunt = true;
    taunt.on_gcd = false;
    w.abilities.push(taunt);
    let ev = use_(&mut w, "t.taunt");
    assert!(
        ev.iter()
            .any(|e| matches!(e, Event::Taunted { who, by, .. } if *who == FOE && *by == ME))
    );
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME));
}

#[test]
fn impact_quadrants_match_45_and_135_degree_splits() {
    assert_eq!(impact_quadrant(0, 0), ImpactQuadrant::Front);
    assert_eq!(impact_quadrant(0, 45), ImpactQuadrant::Front);
    assert_eq!(impact_quadrant(0, 90), ImpactQuadrant::RightFlank);
    assert_eq!(impact_quadrant(0, 270), ImpactQuadrant::LeftFlank);
    assert_eq!(impact_quadrant(0, 180), ImpactQuadrant::Rear);
}

#[test]
fn heal_threat_is_shared_between_the_enemies_in_combat() {
    let mut w = world();
    w.abilities.push(AbilityDef::healing(
        ability("t.mend"),
        Heal {
            coefficient: 0.0,
            standard_health: 10.0,
            share: (5.0, 5.0),
        },
        0,
    ));
    let other = EntityId(3);
    w.units.push(Unit::new(other, 50_000, [0, -300, 0], true));
    for (id, at) in [(FOE, [0, 300, 0]), (other, [0, -300, 0])] {
        let u = w.unit_mut(id).unwrap();
        u.target = Some(ME);
        u.brain = Some(ai::Brain::swtor(at, vec![], 400, 800, None));
    }
    w.unit_mut(ME).unwrap().hp = 1_000;
    use_(&mut w, "t.mend");
    // 5,000 healed: half of it as threat, split between the two enemies.
    for id in [FOE, other] {
        let brain = w.unit(id).unwrap().brain.as_ref().unwrap();
        let mine = brain.threat.iter().find(|(who, _)| *who == ME).map(|t| t.1);
        assert_eq!(mine, Some(1_250), "{id:?}");
    }
}

#[test]
fn leaving_combat_starts_recovery_after_a_delay() {
    let mut w = world();
    w.unit_mut(FOE).unwrap().target = Some(ME);
    {
        let me = w.unit_mut(ME).unwrap();
        me.hp = 50_000;
        me.resource.current = 1_000;
        me.out_of_combat_drain = tuning::OUT_OF_COMBAT_FOCUS_DRAIN;
    }
    w.step(&[]);
    assert!(w.unit(ME).unwrap().in_combat);
    // The foe lets go: the player leaves combat once.
    w.unit_mut(FOE).unwrap().target = None;
    w.step(&[]);
    assert!(w.events.contains(&Event::LeftCombat { who: ME }));
    // Nothing comes back before the delay.
    run(&mut w, tuning::OUT_OF_COMBAT_DELAY_MS - 2 * TICK);
    assert_eq!(w.unit(ME).unwrap().hp, 50_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, 1_000);
    // Then 2% of 100,000 a second, and Focus drains 0.4 a second.
    run(&mut w, 2 * TICK + 1_000);
    let me = w.unit(ME).unwrap();
    assert!((51_900..=52_100).contains(&me.hp), "{}", me.hp);
    assert!(
        (955..=965).contains(&me.resource.current),
        "{}",
        me.resource.current
    );
}

#[test]
fn a_shared_ability_strikes_for_each_units_own_damage() {
    // Two enemies share one registered attack (the generic NPC melee): the
    // weak one strikes it for its own small amount, not the registered one.
    let melee = AbilityDef::instant(ability("npc.melee"), 44_000, 400);
    let mut weak = Unit::new(EntityId(2), 3_500, [0, 0, 0], true);
    weak.own_damage = vec![(melee.id, 700)];
    assert_eq!(weak.damage_of(&melee), 700);
    let champion = Unit::new(EntityId(3), 3_500, [0, 0, 0], true);
    assert_eq!(champion.damage_of(&melee), 44_000);
}

#[test]
fn a_follow_up_strike_lands_after_the_first() {
    let mut w = world();
    let mut two = AbilityDef::instant(ability("t.two"), 2_000, 400);
    two.follow_ups = vec![700];
    w.abilities.push(two);
    let events = use_(&mut w, "t.two");
    let hits: Vec<Centi> = events
        .iter()
        .filter_map(|e| match e {
            Event::Hit { amount, .. } => Some(*amount),
            _ => None,
        })
        .collect();
    assert_eq!(hits, vec![2_000, 700], "both strikes, in order");
    assert_eq!(w.unit(FOE).unwrap().hp, 50_000 - 2_700);
}

/// A dual-wielder's off-hand strike lands after the main hand's, rolls to
/// hit on its own at 22% less accuracy, and deals its own formula's
/// damage: the off-hand weapon's roll times (1 + 0.08) times 25% for
/// Slash, with no bonus damage.
#[test]
fn dual_wield_offhand_hit_and_damage() {
    let mut w = world();
    for u in &mut w.units {
        u.stats.defence = 0;
        u.stats.bonus_damage = 100_000;
    }
    w.units[1].hp = 100_000_000;
    let mut slash = AbilityDef::instant(ability("t.slash"), 2_000, 400);
    slash.damage_type = DamageType::Internal;
    slash.off_hand = vec![DamageFormula {
        coefficient: 0.0,
        share: (0.0, 0.0),
        amount_modifier: 1.08 * (1.0 - OFF_HAND_DAMAGE_CUT) - 1.0,
        standard_health: 0.0,
        weapon: (371.0, 557.0),
        percent: 100,
    }];
    slash.cooldown = 0;
    w.abilities.push(slash);
    let (mut main, mut off, mut off_missed) = (0, 0, 0);
    for _ in 0..2_000 {
        w.units[0].gcd_until = 0;
        for e in use_(&mut w, "t.slash") {
            match e {
                Event::Hit { amount: 2_000, .. } => main += 1,
                Event::Hit { amount, .. } => {
                    assert!((10_017..=15_039).contains(&amount), "{amount}");
                    off += 1;
                }
                Event::Defended { .. } => off_missed += 1,
                _ => {}
            }
        }
    }
    assert_eq!(main, 2_000, "the main hand never misses at 100%");
    assert_eq!(off + off_missed, 2_000, "one off-hand strike each time");
    // 78% accuracy against no defence: about 22% of off-hand strikes miss.
    assert!((340..=540).contains(&off_missed), "{off_missed}");
}

#[test]
fn no_follow_up_strike_on_a_fallen_target() {
    let mut w = world();
    w.units[1].hp = 1_500;
    let mut two = AbilityDef::instant(ability("t.two"), 2_000, 400);
    two.follow_ups = vec![700];
    w.abilities.push(two);
    let hits = use_(&mut w, "t.two")
        .iter()
        .filter(|e| matches!(e, Event::Hit { .. }))
        .count();
    assert_eq!(hits, 1, "the first strike fells it");
}

#[test]
fn a_builder_that_fells_its_target_keeps_its_focus() {
    // Force Leap onto a weak foe: it lands, builds 3 Focus and kills, and
    // nobody is fighting the player for a moment. The Focus must last
    // until the out-of-combat delay is over, as in SWTOR, not drain at once.
    let mut w = world();
    w.units[1].hp = 500;
    w.units[0].out_of_combat_drain = tuning::OUT_OF_COMBAT_FOCUS_DRAIN;
    run(&mut w, tuning::OUT_OF_COMBAT_DELAY_MS + 1_000);
    use_(&mut w, "t.builder");
    assert!(!w.unit(FOE).unwrap().alive());
    run(&mut w, 2_000);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        100,
        "nothing drained yet"
    );
    run(&mut w, tuning::OUT_OF_COMBAT_DELAY_MS + 1_000);
    assert!(
        w.unit(ME).unwrap().resource.current < 100,
        "it drains once out of combat"
    );
}

#[test]
fn a_taunt_holds_its_target_for_its_duration_then_threat_decides() {
    const ALLY: EntityId = EntityId(3);
    let mut w = world();
    w.units.push(Unit::new(ALLY, 100_000, [0, 100, 0], false));
    let mut taunt = AbilityDef::instant(ability("t.taunt"), 0, 3_000);
    taunt.taunt = true;
    taunt.taunt_ms = 6_000;
    taunt.on_gcd = false;
    w.abilities.push(taunt);
    {
        let foe = w.unit_mut(FOE).unwrap();
        let mut brain = ai::Brain::swtor([0, 300, 0], vec![], 500, 1_200, None);
        brain.add_threat(ALLY, 1_000);
        foe.brain = Some(brain);
        foe.target = Some(ALLY);
    }
    use_(&mut w, "t.taunt");
    assert_eq!(
        w.unit(FOE).unwrap().target,
        Some(ME),
        "the taunt pulls it at once"
    );
    // The ally's threat far past 110% of the taunter's: the taunt still
    // holds for its 6 s.
    w.unit_mut(FOE)
        .unwrap()
        .brain
        .as_mut()
        .unwrap()
        .add_threat(ALLY, 50_000);
    run(&mut w, 5_000);
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME), "held for the taunt");
    let mut switched = None;
    for _ in 0..(2_000 / TICK) {
        w.step(&[]);
        switched = switched.or_else(|| {
            w.events.iter().find_map(|e| match e {
                Event::ThreatSwitch { to, taunted, .. } => Some((*to, *taunted)),
                _ => None,
            })
        });
    }
    assert_eq!(
        w.unit(FOE).unwrap().target,
        Some(ALLY),
        "then threat decides"
    );
    assert_eq!(switched, Some((ALLY, false)), "the switch is reported");
}

#[test]
fn a_taunted_unit_deals_less_damage_to_anyone_but_its_taunter() {
    const ALLY: EntityId = EntityId(3);
    let mut w = world();
    w.units.push(Unit::new(ALLY, 100_000, [0, 200, 0], false));
    w.unit_mut(ALLY).unwrap().stats = Stats {
        defence: 0,
        crit: 0,
        ..Stats::PLAYER
    };
    let hit = AbilityDef::instant(ability("foe.hit"), 1_000, 400);
    w.abilities.push(hit);
    let hit_ally = |w: &mut World| {
        let before = w.unit(ALLY).unwrap().hp;
        w.step(&[(
            FOE,
            Intent::Use {
                ability: ability("foe.hit"),
                aim: Aim::Target(ALLY),
            },
        )]);
        let lost = before - w.unit(ALLY).unwrap().hp;
        run(w, GCD);
        lost
    };
    w.unit_mut(FOE).unwrap().brain = Some(ai::Brain::swtor([0, 300, 0], vec![], 500, 1_200, None));
    let plain = hit_ally(&mut w);
    let now = w.now;
    w.unit_mut(FOE)
        .unwrap()
        .brain
        .as_mut()
        .unwrap()
        .taunt(ME, now + 6_000);
    let taunted = hit_ally(&mut w);
    assert!(plain > 0, "the hit lands");
    assert_eq!(taunted, plain * (100 - TAUNT_DAMAGE_CUT) / 100, "30% less");
}

#[test]
fn an_enemy_keeps_its_target_until_another_passes_110_percent() {
    const ALLY: EntityId = EntityId(3);
    let mut w = world();
    w.units.push(Unit::new(ALLY, 100_000, [0, 250, 0], false));
    {
        let foe = w.unit_mut(FOE).unwrap();
        let mut brain = ai::Brain::swtor([0, 300, 0], vec![], 500, 1_200, None);
        brain.add_threat(ALLY, 10_000);
        brain.add_threat(ME, 9_500);
        foe.brain = Some(brain);
        foe.target = Some(ALLY);
    }
    // A 1,000-threat hit puts the player at 105% of the ally: held.
    let ev = use_(&mut w, "t.builder");
    assert!(
        ev.iter().any(|e| matches!(
            e,
            Event::ThreatHeld { who, on, by, .. } if *who == FOE && *on == ALLY && *by == ME
        )),
        "105%: the enemy stays on the ally"
    );
    assert_eq!(w.unit(FOE).unwrap().target, Some(ALLY));
    // Another hit (115%): it turns to the player.
    run(&mut w, GCD);
    let mut switched = use_(&mut w, "t.builder")
        .iter()
        .any(|e| matches!(e, Event::ThreatSwitch { to, .. } if *to == ME));
    for _ in 0..(1_000 / TICK) {
        w.step(&[]);
        switched |= w
            .events
            .iter()
            .any(|e| matches!(e, Event::ThreatSwitch { to, .. } if *to == ME));
    }
    assert!(switched, "past 110%: the switch is reported");
    assert_eq!(w.unit(FOE).unwrap().target, Some(ME));
}

#[test]
fn cast_while_moving_flag() {
    let mut w = world();
    let mut channel = AbilityDef::instant(ability("t.onslaught"), 1_000, 3_000);
    channel.activation = Some(Activation::channel(3_000, 1_000, false));
    channel.flags.cast_while_moving = true;
    w.abilities.push(channel);
    use_(&mut w, "t.onslaught");
    for _ in 0..20 {
        w.step(&[(ME, Intent::Move { x: 1.0, y: 0.0 })]);
        assert!(
            !w.events
                .iter()
                .any(|e| matches!(e, Event::CastBroken { .. })),
            "the channel goes on while its user moves"
        );
    }
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
    // A jump does not break it either.
    w.step(&[(ME, Intent::Jump)]);
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
}

#[test]
fn a_block_comes_down_when_the_block_rule_is_switched_off() {
    let mut w = arena();
    w.step(&[(ME, Intent::Block(true))]);
    assert!(w.unit(ME).unwrap().blocking);
    w.set_rules(Rules::default());
    assert!(!w.unit(ME).unwrap().blocking, "the block comes down");
    w.step(&[(ME, Intent::Block(true))]);
    assert!(
        !w.unit(ME).unwrap().blocking,
        "SWTOR's own combat raises none"
    );
}

#[test]
fn an_immunity_or_a_refused_tag_stops_an_interrupt() {
    let kicked = |w: &World| {
        w.events
            .iter()
            .any(|e| matches!(e, Event::Interrupted { who: FOE, .. }))
    };
    let kick = |w: &mut World| {
        w.step(&[(
            ME,
            Intent::Use {
                ability: ability("t.kick"),
                aim: Aim::Target(FOE),
            },
        )]);
    };
    for case in 0..3 {
        let mut w = arena();
        {
            let k = w
                .abilities
                .iter_mut()
                .find(|a| a.id == ability("t.kick"))
                .unwrap();
            k.interrupt_tags = vec![7];
            k.interrupt_unless = vec![9];
        }
        let mut ward = aura::AuraDef::new(ability("t.ward"), 10_000);
        ward.positive = true;
        match case {
            // Immune to the interrupting effect's tag (Unshakable).
            0 => ward.immune_tags = vec![7],
            // Carries the tag the interrupt refuses (Force Barrier).
            1 => ward.tags = vec![9],
            // Neither: the interrupt lands.
            _ => ward.tags = vec![3],
        }
        w.apply_aura(FOE, FOE, &ward);
        foe_uses(&mut w, "foe.zap");
        run(&mut w, 500);
        kick(&mut w);
        assert_eq!(kicked(&w), case == 2, "case {case}");
    }
}

#[test]
fn secondary_stacks_gate_spend_and_build() {
    let mut w = world();
    let mut gain = AbilityDef::instant(ability("t.gain"), 100, 400);
    gain.stack_gain = Some((StackKind::UpperHand, 1));
    let mut spend = AbilityDef::instant(ability("t.spend"), 100, 400);
    spend.stack_cost = Some((StackKind::UpperHand, 1));
    w.abilities.push(gain);
    w.abilities.push(spend);
    let idx = StackKind::UpperHand.index();
    assert_eq!(w.check_ready(ME, ability("t.spend")), Err(Refusal::Stacks));
    use_(&mut w, "t.gain");
    assert_eq!(w.unit(ME).unwrap().stacks[idx].count, 1);
    // The stacks cap at the bar's maximum.
    for _ in 0..5 {
        run(&mut w, 2_000);
        use_(&mut w, "t.gain");
    }
    assert_eq!(w.unit(ME).unwrap().stacks[idx].count, 3);
    run(&mut w, 2_000);
    use_(&mut w, "t.spend");
    assert_eq!(w.unit(ME).unwrap().stacks[idx].count, 2);
}

#[test]
fn threat_110_melee_130_ranged_switch() {
    let (tank, ranged, melee) = (EntityId(1), EntityId(2), EntityId(3));
    let mut b = ai::Brain::new([0, 0, 0], vec![], 200);
    b.add_threat(tank, 1_000);
    b.add_threat(ranged, 1_200);
    // Beyond 4.0 m (> 400 cm): 120% does not pull off tank (needs 130%).
    let far_sq = 600i64 * 600;
    assert_eq!(
        b.highest_threat_target_at(Some(tank), |_| true, |_| ai::threat_switch_pct(far_sq)),
        Some(tank)
    );
    b.add_threat(ranged, 100);
    assert_eq!(
        b.highest_threat_target_at(Some(tank), |_| true, |_| ai::threat_switch_pct(far_sq)),
        Some(ranged)
    );
    // Taunt at range sets threat to 130% of top (1_300 * 130 / 100 = 1_690).
    b.taunt_at(melee, 6_000, far_sq);
    let melee_threat = b.threat.iter().find(|(id, _)| *id == melee).unwrap().1;
    assert_eq!(melee_threat, 1_690);
}

#[test]
fn heal_threat_with_guard_reduction() {
    let mut w = world();
    w.units[0].stats = Stats::default();
    let mut ally = Unit::new(EntityId(3), 10_000, [0, 0, 0], false);
    ally.hp = 2_000;
    w.units.push(ally);
    w.units[1].brain = Some(ai::Brain::swtor([0, 300, 0], vec![], 400, 0, None));
    w.units[1].target = Some(EntityId(3));

    let mut heal = AbilityDef::instant(ability("t.heal"), 0, 3_000);
    heal.target_rule = TargetRule::Friendly;
    heal.heal = Some(Heal {
        coefficient: 0.0,
        standard_health: 20_000.0,
        share: (0.1, 0.1),
    });
    w.abilities.push(heal);

    let mut guard = aura::AuraDef::new(ability("t.guard"), aura::PERMANENT);
    guard.stats.push((aura::Stat::Threat, -250));
    w.apply_aura(EntityId(3), ME, &guard);

    w.use_ability(ME, ability("t.heal"), Aim::Target(EntityId(3)))
        .unwrap();
    let healed = w
        .events
        .iter()
        .find_map(|e| match *e {
            Event::Healed { amount, .. } => Some(amount),
            _ => None,
        })
        .unwrap();
    let threat = w.units[1]
        .brain
        .as_ref()
        .unwrap()
        .threat
        .iter()
        .find(|(id, _)| *id == ME)
        .map_or(0, |(_, t)| *t);
    // Guard (-25% threat) reduces base heal threat (healed / 2) by 25%.
    assert_eq!(threat, healed / 2 * 750 / 1_000);
}

#[test]
fn taunt_damage_cut_pvp_and_dots() {
    let mut w = world();
    // PvP: player ME (brain: None) vs player FOE2 (brain: None) and bystander EntityId(3).
    w.units[1].brain = None;
    let mut bystander = Unit::new(EntityId(3), 100_000, [0, 200, 0], true);
    bystander.stats = Stats::default();
    w.units.push(bystander);

    let mut taunt = AbilityDef::instant(ability("t.taunt"), 0, 3_000);
    taunt.taunt = true;
    taunt.taunt_ms = 6_000;
    let mut dot = AbilityDef::instant(ability("t.pvp_dot"), 1_000, 3_000);
    dot.attack = Attack::Force;
    dot.damage_type = DamageType::Internal;
    dot.can_crit = false;
    dot.periodic = Some(PeriodicEffect {
        tick_amount: 1_000,
        interval_ms: 500,
        duration_ms: 1_500,
        is_heal: false,
    });
    w.abilities.push(taunt);
    w.abilities.push(dot);

    // FOE taunts ME, then ME hits bystander with a direct hit + DoT.
    w.use_ability(FOE, ability("t.taunt"), Aim::Target(ME))
        .unwrap();
    let before = w.unit(EntityId(3)).unwrap().hp;
    w.use_ability(ME, ability("t.pvp_dot"), Aim::Target(EntityId(3)))
        .unwrap();
    let after_hit = w.unit(EntityId(3)).unwrap().hp;
    assert_eq!(
        before - after_hit,
        700,
        "direct hit cut by 30% on PvP taunted player"
    );
    run(&mut w, 500);
    let after_dot = w.unit(EntityId(3)).unwrap().hp;
    assert_eq!(
        after_hit - after_dot,
        700,
        "DoT tick cut by 30% while taunted"
    );
}

#[test]
fn threat_drop_reduces_and_wipes_threat() {
    let mut w = world();
    let mut b = ai::Brain::swtor([0, 300, 0], vec![], 400, 0, None);
    b.add_threat(ME, 1_000);
    w.units[1].brain = Some(b);

    let mut drop = AbilityDef::instant(ability("t.drop"), 0, 0);
    drop.target_rule = TargetRule::SelfOrNone;
    drop.threat_change = Some(ThreatChange {
        flat: 0,
        share: -250,
    });
    let mut wipe = AbilityDef::instant(ability("t.wipe"), 0, 0);
    wipe.target_rule = TargetRule::SelfOrNone;
    wipe.threat_change = Some(ThreatChange {
        flat: 0,
        share: -1_000,
    });
    w.abilities.push(drop);
    w.abilities.push(wipe);

    use_(&mut w, "t.drop");
    let t1 = w.units[1].brain.as_ref().unwrap().threat[0].1;
    assert_eq!(t1, 750);

    run(&mut w, 2_000);
    use_(&mut w, "t.wipe");
    let t2 = w.units[1].brain.as_ref().unwrap().threat[0].1;
    assert_eq!(t2, 0);
}

#[test]
fn the_damage_settings_scale_the_player_and_the_enemies_apart() {
    const FRIEND: EntityId = EntityId(3);
    let scale = DamageScale {
        weapon: 200,
        power: 50,
        enemies: 300,
    };
    let dealt = |by: EntityId, on: EntityId, attack: Attack, scale: DamageScale| {
        let mut w = world();
        let mut friend = w.units[0].clone();
        friend.id = FRIEND;
        friend.master = Some(ME);
        w.units.push(friend);
        w.damage_scale = scale;
        let mut def = AbilityDef::instant(ability("t.scaled"), 1_000, 3_000);
        def.attack = attack;
        w.abilities.push(def.clone());
        w.land_inner(by, &def, Some(on), true, ShotAim::default());
        let hit = w.events.iter().find_map(|e| match *e {
            Event::Hit { by: b, amount, .. } if b == by => Some(amount),
            _ => None,
        });
        hit.expect("a hit")
    };
    for (by, on, attack, percent) in [
        (ME, FOE, Attack::Melee, 200),
        (ME, FOE, Attack::Ranged, 200),
        (ME, FOE, Attack::Force, 50),
        (ME, FOE, Attack::Tech, 50),
        (FRIEND, FOE, Attack::Melee, 100),
        (FOE, ME, Attack::Melee, 300),
        (FOE, ME, Attack::Force, 300),
        (FOE, FRIEND, Attack::Ranged, 300),
    ] {
        let normal = dealt(by, on, attack, DamageScale::default());
        assert!(normal > 0);
        assert_eq!(
            dealt(by, on, attack, scale),
            normal * percent / 100,
            "{by:?} on {on:?} with {attack:?}"
        );
    }
}
