//! Comprehensive deterministic tests for Action Mode (Phases 2, 3, and 4),
//! class-resource unified maneuvers (Force, Energy/Ammo, Heat, Focus/Rage
//! with 4-point baseline), and Classic SWTOR invariance (`Rules::action == false`).

use play::{AbilityId, Aim, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms, Pool};

use crate::action::{
    DODGE_DISTANCE_CM, DODGE_DURATION_MS, DODGE_IFRAMES_MS, FOCUS_RAGE_BASELINE,
    FOCUS_RAGE_BASH_COST, FOCUS_RAGE_BLOCK_HIT_COST, FOCUS_RAGE_BREAK_FREE_COST,
    FOCUS_RAGE_DODGE_BASE_COST, FOCUS_RAGE_PERFECT_BLOCK_COST, HEAVY_HEAT_VENT,
    HEAVY_RAGE_FOCUS_RESTORE, LIGHT_ATTACK_COOLDOWN_MS, OFF_BALANCE_DURATION_MS,
};
use crate::aura::AuraDef;
use crate::resolve::{Attack, DamageType, Stats};
use crate::{
    AbilityDef, AoE, Avoided, Defence, Event, GCD, Rules, SightHook, TICK, TargetRule,
    TelegraphKind, Unit, World,
};

const ME: EntityId = EntityId(1);
const FOE: EntityId = EntityId(2);
const FOE2: EntityId = EntityId(3);
const FOE3: EntityId = EntityId(4);
const FOE4: EntityId = EntityId(5);

fn ab(id: u64) -> AbilityId {
    AbilityId(id)
}

fn flat_stats() -> Stats {
    Stats {
        accuracy: 1_000,
        defence: 0,
        resist: 0,
        crit: 0,
        surge: 500,
        shield: 0,
        absorb: 0,
        armour: 0,
        bonus_damage: 0,
        bonus_healing: 0,
    }
}

/// Default Action Mode test arena using an Energy/Ammo pool (max 10_000, regen 500/s).
fn action_world() -> World {
    let mut w = World::default();
    w.rules.action = true;

    let mut me = Unit::new(ME, 100_000, [0, 0, 0], false);
    me.stats = flat_stats();
    me.facing_deg = 0; // facing +y
    me.resource = Pool::new(10_000, 10_000, 500, 0);

    let mut foe = Unit::new(FOE, 100_000, [0, 300, 0], true);
    foe.stats = flat_stats();
    foe.facing_deg = 180; // facing -y

    w.units = vec![me, foe];

    // Basic melee swing
    let mut strike = AbilityDef::instant(ab(1), 1_000, 400);
    strike.attack = Attack::Melee;
    strike.damage_type = DamageType::Kinetic;

    // Ranged single-target shot
    let mut shot = AbilityDef::instant(ab(2), 1_000, 3_000);
    shot.attack = Attack::Ranged;
    shot.damage_type = DamageType::Energy;

    // Enemy melee slash
    let mut foe_slash = AbilityDef::instant(ab(10), 1_000, 400);
    foe_slash.attack = Attack::Melee;
    foe_slash.defence = Defence::Blockable;

    // Enemy heavy staggers blow (YellowSparks)
    let mut foe_heavy = AbilityDef::instant(ab(11), 4_000, 400);
    foe_heavy.activation = Some(Activation::Cast { ms: 1_000 });
    foe_heavy.attack = Attack::Melee;
    foe_heavy.defence = Defence::Staggers;

    // Enemy instant Force single-target (non-telegraphed -> 35% blockable)
    let mut foe_shock = AbilityDef::instant(ab(12), 1_000, 2_000);
    foe_shock.attack = Attack::Force;
    foe_shock.defence = Defence::Unblockable;

    // Enemy interruptible Force cast (RedSparks -> Bashable, unblockable)
    let mut foe_cast = AbilityDef::instant(ab(13), 3_000, 2_000);
    foe_cast.activation = Some(Activation::Cast { ms: 2_000 });
    foe_cast.attack = Attack::Force;
    foe_cast.defence = Defence::Unblockable;
    foe_cast.interruptible = true;

    // Enemy ground AoE cast (GroundArea -> unblockable)
    let mut foe_aoe = AbilityDef::instant(ab(14), 2_000, 3_000);
    foe_aoe.activation = Some(Activation::Cast { ms: 1_000 });
    foe_aoe.target_rule = TargetRule::GroundAoE;
    foe_aoe.aoe = AoE::GroundCircle {
        radius_cm: 500,
        max_targets: 8,
    };
    foe_aoe.attack = Attack::Force;
    foe_aoe.defence = Defence::Unblockable;

    // Enemy cone cast (ConeArea)
    let mut foe_cone = AbilityDef::instant(ab(15), 2_000, 800);
    foe_cone.activation = Some(Activation::Cast { ms: 1_000 });
    foe_cone.aoe = AoE::Cone {
        range_cm: 800,
        half_arc_deg: 45,
        max_targets: 4,
    };

    // Player GCD ability (for weaving)
    let mut gcd_skill = AbilityDef::instant(ab(20), 2_000, 400);
    gcd_skill.on_gcd = true;

    // Player cast ability (for defensive cancel testing)
    let mut player_cast = AbilityDef::instant(ab(21), 2_000, 2_000);
    player_cast.activation = Some(Activation::Cast { ms: 1_500 });

    w.abilities = vec![
        strike,
        shot,
        foe_slash,
        foe_heavy,
        foe_shock,
        foe_cast,
        foe_aoe,
        foe_cone,
        gcd_skill,
        player_cast,
    ];
    w
}

fn advance(w: &mut World, ms: Ms) {
    let ticks = ms / TICK;
    for _ in 0..ticks {
        w.step(&[]);
    }
}

// --- Phase 2: 3D Aim, Vertical Elevation, LoS, Melee Cleave --------------

#[test]
fn melee_vertical_elevation_and_los_rejection() {
    let mut w = action_world();
    w.unit_mut(FOE).unwrap().position = [0, 300, 240];
    assert_eq!(w.along(ME, 400, [0.0, 1.0, 0.0]), Some(FOE));

    w.unit_mut(FOE).unwrap().position = [0, 300, 260];
    assert_eq!(w.along(ME, 400, [0.0, 1.0, 0.0]), None);

    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    w.sight = Some(SightHook::new(|_, _| true));
    assert_eq!(w.along(ME, 400, [0.0, 1.0, 0.0]), None);
}

#[test]
fn ranged_3d_aim_and_strict_8_degree_line() {
    let mut w = action_world();
    w.unit_mut(FOE).unwrap().position = [0, 1_000, 1_000];
    assert_eq!(w.along(ME, 3_000, [0.0, 1.0, 0.0]), None);
    assert_eq!(w.along(ME, 3_000, [0.0, 0.707, 0.707]), Some(FOE));

    w.unit_mut(FOE).unwrap().position = [176, 1_000, 0]; // ~10 deg
    assert_eq!(w.along(ME, 3_000, [0.0, 1.0, 0.0]), None);
    w.unit_mut(FOE).unwrap().position = [87, 1_000, 0]; // ~5 deg
    assert_eq!(w.along(ME, 3_000, [0.0, 1.0, 0.0]), Some(FOE));
}

#[test]
fn action_mode_melee_cleave_hits_up_to_3_with_50_percent_splash() {
    let mut w = action_world();
    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    let mut f2 = Unit::new(FOE2, 100_000, [150, 300, 0], true);
    f2.stats = flat_stats();
    let mut f3 = Unit::new(FOE3, 100_000, [-150, 300, 0], true);
    f3.stats = flat_stats();
    let mut f4 = Unit::new(FOE4, 100_000, [200, 280, 0], true);
    f4.stats = flat_stats();
    w.units.extend([f2, f3, f4]);

    w.step(&[(
        ME,
        Intent::Use {
            ability: ab(1),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);

    assert_eq!(
        w.unit(FOE).unwrap().hp,
        100_000 - 1_000,
        "primary takes 100%"
    );
    assert_eq!(
        w.unit(FOE2).unwrap().hp,
        100_000 - 500,
        "secondary 1 takes 50%"
    );
    assert_eq!(
        w.unit(FOE3).unwrap().hp,
        100_000 - 500,
        "secondary 2 takes 50%"
    );
    assert_eq!(
        w.unit(FOE4).unwrap().hp,
        100_000,
        "4th enemy capped out at 3"
    );
}

// --- Phase 3: Unified Class-Resource Rules (Pool, Force, Heat, Focus/Rage)

#[test]
fn pool_resource_regen_delay_block_pause_and_force_scaling() {
    let mut w = action_world();
    // Force pool: max 60_000 (600 Force), regen 800/s (8 Force/s).
    w.unit_mut(ME).unwrap().resource = Pool::new(60_000, 60_000, 800, 0);

    // Roll Dodge costs 28% of 60_000 = 16_800 Force.
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert_eq!(w.unit(ME).unwrap().resource.current, 60_000 - 16_800);

    // During 500ms regen delay: no passive Force regen (no catch-up burst either).
    advance(&mut w, 400);
    assert_eq!(w.unit(ME).unwrap().resource.current, 60_000 - 16_800);

    // After delay expires, Force regenerates at 800/s (no burst for paused time).
    advance(&mut w, 100);
    let after_delay = w.unit(ME).unwrap().resource.current;
    assert!(
        (after_delay - (60_000 - 16_800)).abs() <= 40,
        "no catch-up regen burst after pause, got {after_delay}"
    );
    advance(&mut w, 1_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, after_delay + 800);

    // Holding block pauses Force regen cleanly.
    w.step(&[(ME, Intent::Block(true))]);
    let while_blocking = w.unit(ME).unwrap().resource.current;
    advance(&mut w, 1_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, while_blocking);
    w.step(&[(ME, Intent::Block(false))]);
}

#[test]
fn heat_inverted_resource_generates_heat_pauses_venting_and_guard_breaks() {
    let mut w = action_world();
    // Bounty Hunter Heat: starts at 0, max 10_000 (100 Heat), vents -500/s.
    w.unit_mut(ME).unwrap().resource = Pool::new(0, 10_000, -500, 0).inverted();

    // Bash generates 16% Heat = +1_600.
    w.step(&[(ME, Intent::Bash)]);
    assert_eq!(w.unit(ME).unwrap().resource.current, 1_600);

    // During 500ms delay: Heat venting is paused.
    advance(&mut w, 400);
    assert_eq!(w.unit(ME).unwrap().resource.current, 1_600);

    // After delay: Heat vents at 500/s.
    advance(&mut w, 1_100);
    assert!(w.unit(ME).unwrap().resource.current < 1_200);

    // Near max Heat (9_500 / 10_000): blocking a hit (18% = 1_800) would exceed max -> Guard Break!
    w.unit_mut(ME).unwrap().resource.current = 9_500;
    w.step(&[(ME, Intent::Block(true))]);
    advance(&mut w, 300); // past perfect block window so cost is 18% (1_800)
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::GuardBroken { who: ME, by: FOE }))
    );
    assert!(!w.unit(ME).unwrap().blocking);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Hit {
            on: ME,
            amount: 1_000,
            ..
        }
    )));
}

#[test]
fn focus_rage_4_point_baseline_regen_cap_ooc_floor_and_scaled_costs() {
    let mut w = action_world();
    // Sith Warrior Rage / Jedi Knight Focus: max 1_200 (12), per_second 0, OOC drain 40/s.
    w.unit_mut(ME).unwrap().resource = Pool::new(0, 1_200, 0, 0);
    w.unit_mut(ME).unwrap().out_of_combat_drain = 40;

    // Passively regenerates at 50 centi/s up to 400 (4 points) in Action Mode.
    advance(&mut w, 2_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, 100, "+1 Focus per 2s");

    advance(&mut w, 10_000);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        FOCUS_RAGE_BASELINE,
        "never auto-regenerates above 4-point baseline"
    );

    // Above 4 points (e.g. 900) out of combat: decays down to 400 and holds at 4 points.
    w.unit_mut(ME).unwrap().resource.current = 900;
    w.unit_mut(ME).unwrap().left_combat_at = 0;
    advance(&mut w, 20_000);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        FOCUS_RAGE_BASELINE,
        "OOC Focus/Rage decay stops at 4-point baseline in Action Mode"
    );

    // Scaled Focus/Rage costs: Bash = 100 (1), Dodge = 200 (2), Perfect Block = 100 (1),
    // Normal Block = 200 (2), Break Free = 300 (3).
    w.unit_mut(ME).unwrap().resource.current = 1_200;
    w.step(&[(ME, Intent::Bash)]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        1_200 - FOCUS_RAGE_BASH_COST
    );
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        1_200 - FOCUS_RAGE_BASH_COST - FOCUS_RAGE_DODGE_BASE_COST
    );
    advance(&mut w, DODGE_DURATION_MS);

    w.unit_mut(ME).unwrap().position = [0, 0, 0];
    w.unit_mut(ME).unwrap().resource.current = 1_200;
    w.step(&[(ME, Intent::Block(true))]);
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        1_200 - FOCUS_RAGE_PERFECT_BLOCK_COST
    );

    advance(&mut w, 300);
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        1_200 - FOCUS_RAGE_PERFECT_BLOCK_COST - FOCUS_RAGE_BLOCK_HIT_COST
    );
    w.step(&[(ME, Intent::Block(false))]);

    w.unit_mut(ME).unwrap().resource.current = 400;
    w.stun(FOE, ME, ab(13), 2_000);
    w.step(&[(ME, Intent::BreakFree)]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        400 - FOCUS_RAGE_BREAK_FREE_COST
    );
}

#[test]
fn directional_block_mitigation_perfect_block_icds_and_guard_break() {
    let mut w = action_world();
    // Energy pool: max 10_000, regen 0 so exact costs are easy to assert.
    w.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 0, 0);

    // 1. Perfect Block (within 250ms): 9% (900), 75% mitigation (1000 -> 250).
    w.step(&[(ME, Intent::Block(true))]);
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Blocked {
            amount: 250,
            perfect: true,
            ..
        }
    )));
    assert_eq!(w.unit(ME).unwrap().resource.current, 10_000 - 900);

    // 2. Internal 250ms block resource cooldown: immediate second hit costs 0 extra.
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    let res_before = w.unit(ME).unwrap().resource.current;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert_eq!(w.unit(ME).unwrap().resource.current, res_before);

    // 3. Normal block (after 250ms window): 18% (1800), 50% weapon mitigation (1000 -> 500).
    advance(&mut w, 300);
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    let res_before = w.unit(ME).unwrap().resource.current;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Blocked {
            amount: 500,
            perfect: false,
            ..
        }
    )));
    assert_eq!(w.unit(ME).unwrap().resource.current, res_before - 1_800);

    // 4. Non-telegraphed Force single-target: 35% mitigation (1000 -> 650).
    advance(&mut w, 300);
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(12),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Blocked {
            amount: 650,
            perfect: false,
            ..
        }
    )));

    // 5. Rear attack bypasses block completely (full 1000 damage).
    advance(&mut w, 300);
    w.unit_mut(FOE).unwrap().position = [0, -300, 0];
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Hit {
            on: ME,
            amount: 1_000,
            ..
        }
    )));

    // 6. Guard Break when resource < 1800: block drops and blow lands unblocked.
    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    w.unit_mut(ME).unwrap().resource.current = 1_000;
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::GuardBroken { who: ME, by: FOE }))
    );
    assert!(!w.unit(ME).unwrap().blocking);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Hit {
            on: ME,
            amount: 1_000,
            ..
        }
    )));
}

#[test]
fn timed_roll_dodge_curve_iframes_slow_break_and_fatigue() {
    let mut w = action_world();
    w.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 0, 0);

    // Put a 50% slow aura on ME.
    let mut slow = AuraDef::new(ab(99), 5_000);
    slow.slow = Some(50);
    w.apply_aura(FOE, ME, &slow);
    assert_eq!(w.aura_slow(ME), Some(50));

    // Dodge forward (+y) with base cost 28% (2_800).
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Dodged {
            who: ME,
            duration_ms: DODGE_DURATION_MS,
            ..
        }
    )));
    assert_eq!(w.unit(ME).unwrap().resource.current, 10_000 - 2_800);
    assert_eq!(
        w.aura_slow(ME),
        None,
        "dodge breaks slow and grants immunity"
    );
    assert_eq!(w.unit(ME).unwrap().dodge_fatigue_stacks, 1);

    // During 400ms i-frames, enemy attack is avoided with Avoided::Dodge.
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Avoided {
            on: ME,
            why: Avoided::Dodge,
            ..
        }
    )));
    assert_eq!(w.unit(ME).unwrap().hp, 100_000);

    // Finish the 500ms roll: total distance ~450 cm, front-loaded ease-out.
    advance(&mut w, DODGE_DURATION_MS);
    assert!(w.unit(ME).unwrap().dodge.is_none());
    let moved_y = w.unit(ME).unwrap().position[1];
    assert!(
        (moved_y - DODGE_DISTANCE_CM).abs() <= 5,
        "expected ~450 cm roll, got {moved_y}"
    );
    assert!(w.now >= w.unit(ME).unwrap().dodge_iframes_until);
    const { assert!(DODGE_IFRAMES_MS < DODGE_DURATION_MS) };

    // Second roll within 4000ms costs +33% (2800 * 133 / 100 = 3724).
    let res_before = w.unit(ME).unwrap().resource.current;
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 0.0 })]); // zero input rolls backward (-y)
    assert_eq!(w.unit(ME).unwrap().dodge_fatigue_stacks, 2);
    assert_eq!(w.unit(ME).unwrap().resource.current, res_before - 3_724);
    advance(&mut w, DODGE_DURATION_MS);
    assert!(
        w.unit(ME).unwrap().position[1] < moved_y - 400,
        "zero-direction dodge rolls backward"
    );
}

#[test]
fn bash_interrupts_and_applies_off_balance_and_break_free_clears_cc() {
    let mut w = action_world();
    w.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 0, 0);

    // Foe starts interruptible cast -> emits RedSparks telegraph.
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(13),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Telegraph {
            by: FOE,
            kind: TelegraphKind::RedSparks,
            ..
        }
    )));

    // Player bashes foe: 16% (1_600), interrupts, applies Off-Balance (5000ms).
    w.step(&[(ME, Intent::Bash)]);
    assert_eq!(w.unit(ME).unwrap().resource.current, 10_000 - 1_600);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Bashed {
            by: ME,
            on: FOE,
            interrupted: true
        }
    )));
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::OffBalance {
            who: FOE,
            by: ME,
            ..
        }
    )));
    assert_eq!(
        w.unit(FOE).unwrap().off_balance_until,
        w.now + OFF_BALANCE_DURATION_MS
    );

    // Stun player and use Break Free: 40% (4_000), clears stun, grants 4000ms Resolve immunity.
    w.stun(FOE, ME, ab(13), 3_000);
    assert!(w.unit(ME).unwrap().staggered(w.now));
    let res_before = w.unit(ME).unwrap().resource.current;
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    assert_eq!(w.unit(ME).unwrap().resource.current, res_before - 4_000);
    assert!(w.resolve_immune(ME));
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::BrokeFree { who: ME, .. }))
    );
}

#[test]
fn combat_action_sprint_boosts_speed_and_drains_class_resource() {
    let mut w = action_world();
    w.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 500, 0);
    let base_speed = w.speed_of(ME);
    w.step(&[(ME, Intent::Sprint(true))]);
    assert!(w.unit(ME).unwrap().action_sprinting);
    assert_eq!(w.speed_of(ME), base_speed * 135 / 100);

    // Drains 11%/s (1_100/s) and pauses passive regen while sprinting.
    let start_res = w.unit(ME).unwrap().resource.current;
    advance(&mut w, 1_000);
    assert_eq!(w.unit(ME).unwrap().resource.current, start_res - 1_100);

    // Stops automatically when resource hits 0.
    w.unit_mut(ME).unwrap().resource.current = 50;
    advance(&mut w, 200);
    assert!(!w.unit(ME).unwrap().action_sprinting);
    assert_eq!(w.speed_of(ME), base_speed);
}

// --- Phase 4: Light/Heavy Attacks, Weaving, Telegraphs, Off-Balance ------

#[test]
fn light_attack_weaving_and_defensive_cancel_priority() {
    let mut w = action_world();

    w.step(&[(
        ME,
        Intent::LightAttack {
            ability: ab(1),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - 1_000);
    assert_eq!(w.unit(ME).unwrap().gcd_until, 0, "light attack is off GCD");
    assert_eq!(
        w.unit(ME).unwrap().light_attack_cd_until,
        w.now + LIGHT_ATTACK_COOLDOWN_MS
    );
    assert!(w.unit(ME).unwrap().light_recovery_until > w.now);

    w.step(&[(
        ME,
        Intent::Use {
            ability: ab(20),
            aim: Aim::Target(FOE),
        },
    )]);
    assert_eq!(w.unit(ME).unwrap().light_recovery_until, 0);
    assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - 3_000);
    assert!(w.unit(ME).unwrap().gcd_until > w.now);

    advance(&mut w, GCD);
    w.step(&[(ME, Intent::HeavyChargeStart)]);
    assert!(w.unit(ME).unwrap().heavy_charge_started_at.is_some());
    w.step(&[(ME, Intent::Block(true))]);
    assert!(w.unit(ME).unwrap().heavy_charge_started_at.is_none());
    w.step(&[(ME, Intent::Block(false))]);

    w.step(&[(
        ME,
        Intent::Use {
            ability: ab(21),
            aim: Aim::Target(FOE),
        },
    )]);
    assert!(w.unit(ME).unwrap().caster.activating.is_some());
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert!(w.unit(ME).unwrap().caster.activating.is_none());
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::CastBroken { by: ME, .. }))
    );
}

#[test]
fn full_heavy_attack_restores_class_resources_and_exploits_off_balance() {
    let mut w = action_world();
    w.unit_mut(ME).unwrap().resource = Pool::new(5_000, 10_000, 0, 0); // Energy/Ammo

    // Normal full heavy: 160% damage (1600), +18% resource (+1800).
    w.step(&[(
        ME,
        Intent::HeavyAttack {
            ability: ab(1),
            aim: Aim::Target(FOE),
            charge_ms: 1_200,
            full: true,
        },
    )]);
    assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - 1_600);
    assert_eq!(w.unit(ME).unwrap().resource.current, 5_000 + 1_800);

    // Set FOE Off-Balance via blocking YellowSparks heavy blow.
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(11),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Telegraph {
            by: FOE,
            kind: TelegraphKind::YellowSparks,
            ..
        }
    )));
    advance(&mut w, 850);
    w.step(&[(ME, Intent::Block(true))]);
    advance(&mut w, 200);
    assert!(w.unit(FOE).unwrap().off_balance_until > w.now);
    w.step(&[(ME, Intent::Block(false))]);

    // Test Rage/Focus restoration (+3 base, +6 on Off-Balance) + +40% dmg + 2000ms knockdown.
    let now = w.now;
    w.unit_mut(ME).unwrap().resource = Pool::new(0, 1_200, 0, now);
    w.unit_mut(ME).unwrap().action_regen_delay_until = now + 10_000;
    let foe_hp_before = w.unit(FOE).unwrap().hp;
    w.step(&[(
        ME,
        Intent::HeavyAttack {
            ability: ab(1),
            aim: Aim::Target(FOE),
            charge_ms: 1_200,
            full: true,
        },
    )]);
    assert_eq!(
        w.unit(FOE).unwrap().hp,
        foe_hp_before - 2_240,
        "160% * 140% = 224% damage on Off-Balance"
    );
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        HEAVY_RAGE_FOCUS_RESTORE * 2
    );
    assert!(w.unit(FOE).unwrap().knocked_down_until > w.now);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::HeavyImpact {
            full: true,
            off_balance_exploit: true,
            ..
        }
    )));

    // Heat venting test (-18 base).
    let now = w.now;
    w.unit_mut(ME).unwrap().resource = Pool::new(5_000, 10_000, 0, now).inverted();
    w.step(&[(
        ME,
        Intent::HeavyAttack {
            ability: ab(1),
            aim: Aim::Target(FOE),
            charge_ms: 1_200,
            full: true,
        },
    )]);
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        5_000 - HEAVY_HEAT_VENT
    );
}

#[test]
fn telegraph_kinds_emitted_for_ground_cone_yellow_and_red() {
    let mut w = action_world();
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(14),
            aim: Aim::Ground([0.0, 0.0, 0.0]),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Telegraph {
            kind: TelegraphKind::GroundArea,
            ..
        }
    )));

    w.unit_mut(FOE).unwrap().caster.activating = None;
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(15),
            aim: Aim::Target(ME),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Telegraph {
            kind: TelegraphKind::ConeArea,
            ..
        }
    )));
}

// --- Classic SWTOR Invariance (`Rules::action == false`) -----------------

#[test]
fn classic_mode_invariance_ignores_all_action_mechanics_and_focus_regen() {
    let mut classic = action_world();
    classic.rules = Rules::default();
    assert!(!classic.rules.action);

    // Classic Focus/Rage starts at 0 and MUST NOT passively regenerate.
    classic.unit_mut(ME).unwrap().resource = Pool::new(0, 1_200, 0, 0);
    classic.unit_mut(ME).unwrap().out_of_combat_drain = 40;

    let mut baseline = classic.clone();

    classic.step(&[
        (ME, Intent::Block(true)),
        (ME, Intent::Sprint(true)),
        (ME, Intent::Bash),
        (ME, Intent::BreakFree),
        (ME, Intent::HeavyChargeStart),
        (
            ME,
            Intent::LightAttack {
                ability: ab(1),
                aim: Aim::Facing([0.0, 1.0, 0.0]),
            },
        ),
        (
            ME,
            Intent::HeavyAttack {
                ability: ab(1),
                aim: Aim::Target(FOE),
                charge_ms: 1_200,
                full: true,
            },
        ),
    ]);
    baseline.step(&[]);

    assert_eq!(
        classic.hash(),
        baseline.hash(),
        "Classic mode World::hash must be 100% invariant to Action Mode intents"
    );
    assert!(!classic.unit(ME).unwrap().blocking);
    assert!(!classic.unit(ME).unwrap().action_sprinting);
    assert_eq!(classic.unit(FOE).unwrap().hp, 100_000);

    // Classic Focus/Rage stays at 0 even after 5 seconds (no Action Mode 4-point baseline regen).
    advance(&mut classic, 5_000);
    assert_eq!(classic.unit(ME).unwrap().resource.current, 0);

    // Classic Focus/Rage decays all the way to 0 out of combat (no 4-point floor).
    classic.unit_mut(ME).unwrap().resource.current = 600;
    classic.unit_mut(ME).unwrap().left_combat_at = 0;
    advance(&mut classic, 20_000);
    assert_eq!(classic.unit(ME).unwrap().resource.current, 0);

    // Classic Dodge still performs the original single-tick 400cm step with no resource spend or i-frames.
    classic.unit_mut(ME).unwrap().out_of_combat_drain = 0;
    classic.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 0, 0);
    classic.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert_eq!(classic.unit(ME).unwrap().position, [0, 400, 0]);
    assert_eq!(classic.unit(ME).unwrap().resource.current, 10_000);
    assert_eq!(classic.unit(ME).unwrap().dodge_iframes_until, 0);
}

#[test]
fn action_edge_cases_dodge_busy_followup_scaling_cc_cleanup_and_respawn() {
    let mut w = action_world();

    // 1. Follow-up strikes scale with melee cleave 50% splash.
    let mut multi = AbilityDef::instant(ab(30), 1_000, 400);
    multi.attack = Attack::Melee;
    multi.follow_ups = vec![400];
    w.abilities.push(multi);
    let mut f2 = Unit::new(FOE2, 100_000, [100, 300, 0], true);
    f2.stats = flat_stats();
    w.units.push(f2);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ab(30),
            aim: Aim::Facing([0.0, 1.0, 0.0]),
        },
    )]);
    assert_eq!(w.unit(FOE).unwrap().hp, 100_000 - 1_400, "primary 1000+400");
    assert_eq!(w.unit(FOE2).unwrap().hp, 100_000 - 700, "secondary 500+200");

    // 2. Using a GCD ability mid-dodge is refused with Refusal::Busy.
    advance(&mut w, GCD);
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    w.step(&[(
        ME,
        Intent::Use {
            ability: ab(20),
            aim: Aim::Target(FOE),
        },
    )]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Refused {
            by: ME,
            why: crate::Refusal::Busy,
            ..
        }
    )));

    // 3. Stun clears active dodge, heavy charge, and action sprint.
    w.step(&[(ME, Intent::HeavyChargeStart)]);
    w.unit_mut(ME).unwrap().action_sprinting = true;
    w.stun(FOE, ME, ab(13), 1_000);
    let me = w.unit(ME).unwrap();
    assert!(me.dodge.is_none());
    assert!(me.heavy_charge_started_at.is_none());
    assert!(!me.action_sprinting);

    // 4. Respawn resets Action Mode timers, fatigue, and Off-Balance state.
    w.reset_unit_for_respawn(ME);
    let me = w.unit(ME).unwrap();
    assert_eq!(me.action_regen_delay_until, 0);
    assert_eq!(me.block_cost_cd_until, 0);
    assert_eq!(me.dodge_fatigue_stacks, 0);
    assert_eq!(me.off_balance_until, 0);
}
