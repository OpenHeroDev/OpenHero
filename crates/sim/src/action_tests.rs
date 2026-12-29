//! Deterministic tests of the extra combat rules with all of them on, and of
//! SWTOR's own combat staying untouched with all of them off.

use play::{AbilityId, Aim, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms, Pool};

use crate::action::{
    BASH_COST, BLOCK_COST_SMALL_POOL, BREAK_FREE_COST, DODGE_COST, DODGE_DISTANCE_CM,
    DODGE_DURATION_MS, DODGE_IFRAMES_MS, ENDURANCE_MAX, HEAVY_HEAT_VENT, HEAVY_RAGE_FOCUS_RESTORE,
    LIGHT_ATTACK_COOLDOWN_MS, OFF_BALANCE_DURATION_MS, SPRINT_COST_PER_SEC,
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

/// A test arena with every extra rule on, and an Energy/Ammo pool for the
/// player (max 10_000, regen 500/s).
fn action_world() -> World {
    let mut w = World::default();
    w.rules = Rules::all_extras();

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

// --- Phase 3: endurance and the defensive maneuvers ----------------------

#[test]
fn endurance_pays_for_maneuvers_and_class_resources_stay_alone() {
    // Force, Heat and Focus: a pool that fills, one that vents and one that
    // only builders fill.
    let pools = [
        Pool::new(30_000, 60_000, 800, 0),
        Pool::new(5_000, 10_000, -500, 0).inverted(),
        Pool::new(700, 1_200, 0, 0),
    ];
    for pool in pools {
        let mut w = action_world();
        w.unit_mut(ME).unwrap().resource = pool;
        let mut idle = w.clone();
        let script = [
            Intent::Bash,
            Intent::Dodge { x: 0.0, y: -1.0 },
            Intent::Sprint(true),
            Intent::Sprint(false),
            Intent::Block(true),
        ];
        for intent in script {
            w.step(&[(ME, intent)]);
            idle.step(&[]);
            advance(&mut w, 600);
            advance(&mut idle, 600);
        }
        assert!(w.unit(ME).unwrap().endurance < ENDURANCE_MAX);
        assert_eq!(
            w.unit(ME).unwrap().resource,
            idle.unit(ME).unwrap().resource,
            "the class resource goes on as if nothing had happened"
        );
    }
}

#[test]
fn endurance_waits_then_comes_back_and_stops_when_full() {
    let mut w = action_world();
    w.step(&[(ME, Intent::Bash)]);
    let spent = ENDURANCE_MAX - BASH_COST;
    assert_eq!(w.unit(ME).unwrap().endurance, spent);
    advance(&mut w, 475);
    assert_eq!(w.unit(ME).unwrap().endurance, spent, "held back for 500 ms");
    advance(&mut w, 1_000);
    assert_eq!(
        w.unit(ME).unwrap().endurance,
        spent + 500,
        "5 points a second"
    );
    advance(&mut w, 10_000);
    assert_eq!(w.unit(ME).unwrap().endurance, ENDURANCE_MAX);
}

#[test]
fn too_little_endurance_refuses_a_maneuver() {
    let low = |w: &World| {
        w.events
            .iter()
            .any(|e| matches!(e, Event::ActionStaminaLow { who: ME }))
    };
    let mut w = action_world();
    w.unit_mut(ME).unwrap().endurance = BASH_COST - 1;
    w.step(&[(ME, Intent::Bash)]);
    assert!(low(&w));
    assert_eq!(w.unit(ME).unwrap().bash_cd_until, 0);
    w.unit_mut(ME).unwrap().endurance = DODGE_COST - 100;
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert!(low(&w));
    assert!(w.unit(ME).unwrap().dodge.is_none());
    w.stun(FOE, ME, ab(13), 2_000);
    w.unit_mut(ME).unwrap().endurance = BREAK_FREE_COST - 100;
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(low(&w));
    assert!(w.unit(ME).unwrap().staggered(w.now));
}

#[test]
fn respawn_and_revival_fill_endurance() {
    let mut w = action_world();
    w.unit_mut(ME).unwrap().endurance = 100;
    w.reset_unit_for_respawn(ME);
    assert_eq!(w.unit(ME).unwrap().endurance, ENDURANCE_MAX);
    let me = w.unit_mut(ME).unwrap();
    me.endurance = 100;
    me.hp = 0;
    assert!(crate::defeat::revive(&mut w, ME, [0, 0, 0]));
    assert_eq!(w.unit(ME).unwrap().endurance, ENDURANCE_MAX);
}

#[test]
fn endurance_is_in_the_hash() {
    let a = action_world();
    let mut b = a.clone();
    b.unit_mut(ME).unwrap().endurance -= 1;
    assert_ne!(a.hash(), b.hash());
}

#[test]
fn directional_block_mitigation_perfect_block_icds_and_guard_break() {
    let mut w = action_world();
    // Energy that does not come back, so only blocks change it.
    w.unit_mut(ME).unwrap().resource = Pool::new(10_000, 10_000, 0, 0);
    // 1. Perfect Block (within 250ms): free, 75% mitigation (1000 -> 250).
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
    assert_eq!(w.unit(ME).unwrap().resource.current, 10_000);

    // 2. A second hit in the window is free too.
    w.unit_mut(FOE).unwrap().gcd_until = 0;
    w.step(&[(
        FOE,
        Intent::Use {
            ability: ab(10),
            aim: Aim::Target(ME),
        },
    )]);
    assert_eq!(w.unit(ME).unwrap().resource.current, 10_000);

    // 3. Normal block (after 250ms window): 10 Energy, 50% weapon mitigation (1000 -> 500).
    advance(&mut w, 300);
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
        Event::Blocked {
            amount: 500,
            perfect: false,
            ..
        }
    )));
    assert_eq!(
        w.unit(ME).unwrap().resource.current,
        10_000 - BLOCK_COST_SMALL_POOL
    );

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

    // 6. Guard Break below 10 Energy: block drops and blow lands unblocked.
    w.unit_mut(FOE).unwrap().position = [0, 300, 0];
    w.unit_mut(ME).unwrap().resource.current = BLOCK_COST_SMALL_POOL - 1;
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
    assert_eq!(
        w.unit(ME).unwrap().endurance,
        ENDURANCE_MAX,
        "blocks never touch endurance"
    );
}

#[test]
fn timed_roll_dodge_curve_iframes_slow_break_and_fatigue() {
    let mut w = action_world();

    // Put a 50% slow aura on ME.
    let mut slow = AuraDef::new(ab(99), 5_000);
    slow.slow = Some(50);
    w.apply_aura(FOE, ME, &slow);
    assert_eq!(w.aura_slow(ME), Some(50));

    // Dodge forward (+y) with base cost 28 points.
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Dodged {
            who: ME,
            duration_ms: DODGE_DURATION_MS,
            ..
        }
    )));
    assert_eq!(w.unit(ME).unwrap().endurance, ENDURANCE_MAX - DODGE_COST);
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
    let res_before = w.unit(ME).unwrap().endurance;
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 0.0 })]); // zero input rolls backward (-y)
    assert_eq!(w.unit(ME).unwrap().dodge_fatigue_stacks, 2);
    assert_eq!(w.unit(ME).unwrap().endurance, res_before - 3_724);
    advance(&mut w, DODGE_DURATION_MS);
    assert!(
        w.unit(ME).unwrap().position[1] < moved_y - 400,
        "zero-direction dodge rolls backward"
    );
}

#[test]
fn bash_interrupts_and_applies_off_balance_and_break_free_clears_cc() {
    let mut w = action_world();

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

    // Player bashes foe: 16 points, interrupts, applies Off-Balance (5000ms).
    w.step(&[(ME, Intent::Bash)]);
    assert_eq!(w.unit(ME).unwrap().endurance, ENDURANCE_MAX - BASH_COST);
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

    // Stun player and use Break Free: 40 points, clears stun, grants 4000ms Resolve immunity.
    w.stun(FOE, ME, ab(13), 3_000);
    assert!(w.unit(ME).unwrap().staggered(w.now));
    let res_before = w.unit(ME).unwrap().endurance;
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    assert_eq!(w.unit(ME).unwrap().endurance, res_before - BREAK_FREE_COST);
    assert!(w.resolve_immune(ME));
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::BrokeFree { who: ME, .. }))
    );
}

#[test]
fn combat_action_sprint_boosts_speed_and_drains_endurance() {
    let mut w = action_world();
    let base_speed = w.speed_of(ME);
    w.step(&[(ME, Intent::Sprint(true))]);
    assert!(w.unit(ME).unwrap().action_sprinting);
    assert_eq!(w.speed_of(ME), base_speed * 135 / 100);

    // Drains 11 points a second.
    let start_res = w.unit(ME).unwrap().endurance;
    advance(&mut w, 1_000);
    assert_eq!(
        w.unit(ME).unwrap().endurance,
        start_res - SPRINT_COST_PER_SEC
    );

    // Stops automatically when endurance hits 0.
    w.unit_mut(ME).unwrap().endurance = 50;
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

#[test]
fn only_an_enemys_cast_is_telegraphed() {
    let heal = crate::Heal {
        coefficient: 1.0,
        standard_health: 100.0,
        share: (0.05, 0.05),
    };
    const ALLY: EntityId = EntityId(9);
    let mut w = action_world();
    let mut ally = Unit::new(ALLY, 100_000, [200, 0, 0], false);
    ally.stats = flat_stats();
    w.units.push(ally);
    let mut channel = AbilityDef::healing(ab(30), heal, 3_000);
    channel.activation = Some(Activation::Channel {
        interval: 1_000,
        ticks: 3,
        ms: 3_000,
        at_once: false,
    });
    channel.interruptible = true;
    w.abilities.push(channel);
    let telegraphed = |w: &World| {
        w.events
            .iter()
            .any(|e| matches!(e, Event::Telegraph { .. }))
    };

    // The player's channel, a player's area cast and an ally's channel.
    for (who, ability) in [(ME, ab(30)), (ME, ab(14)), (ALLY, ab(30))] {
        w.unit_mut(who).unwrap().caster.activating = None;
        w.unit_mut(who).unwrap().gcd_until = 0;
        let aim = if ability == ab(14) {
            Aim::Ground([0.0, 1.0, 0.0])
        } else {
            Aim::None
        };
        w.step(&[(who, Intent::Use { ability, aim })]);
        assert!(w.unit(who).unwrap().caster.activating.is_some(), "{who:?}");
        assert!(!telegraphed(&w), "{who:?} {ability:?}");
    }

    // An enemy's cast still tells the player to bash.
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
}

#[test]
fn a_heal_goes_to_the_friend_asked_for_or_to_its_caster() {
    let heal = crate::Heal {
        coefficient: 1.0,
        standard_health: 100.0,
        share: (0.05, 0.05),
    };
    const ALLY: EntityId = EntityId(9);
    let mut w = action_world();
    w.units.push(Unit::new(ALLY, 100_000, [200, 0, 0], false));
    w.abilities.push(AbilityDef::healing(ab(30), heal, 3_000));
    w.abilities.push(AbilityDef::healing(ab(31), heal, 0));
    for (target, asked, to) in [
        (None, None, ME),
        (Some(FOE), None, ME),
        (Some(ALLY), None, ALLY),
        (Some(ALLY), Some(FOE), ME),
        (Some(FOE), Some(ALLY), ALLY),
    ] {
        w.unit_mut(ME).unwrap().target = target;
        assert_eq!(w.heal_recipient(ME, ab(30), asked), to);
        let aim = asked.map_or(Aim::None, Aim::Target);
        assert_eq!(w.check_aim(ME, ab(30), aim), Ok(Some(to)));
        // A heal without reach is always its caster's.
        assert_eq!(w.heal_recipient(ME, ab(31), asked), ME);
        assert_eq!(w.check_aim(ME, ab(31), aim), Ok(Some(ME)));
    }
    w.unit_mut(ME).unwrap().target = Some(ALLY);
    w.unit_mut(ALLY).unwrap().hp = 0;
    assert_eq!(w.heal_recipient(ME, ab(30), None), ME);
}

// --- SWTOR's own combat, with every rule off ------------------------------

#[test]
fn classic_mode_ignores_every_extra_and_keeps_its_focus_rules() {
    let mut classic = action_world();
    classic.rules = Rules::default();
    assert!(!classic.rules.any());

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
        "Classic mode World::hash must not change with the extra rules' intents"
    );
    assert!(!classic.unit(ME).unwrap().blocking);
    assert!(!classic.unit(ME).unwrap().action_sprinting);
    assert_eq!(classic.unit(FOE).unwrap().hp, 100_000);

    // Classic Focus/Rage stays at 0 even after 5 seconds (nothing regenerates it).
    advance(&mut classic, 5_000);
    assert_eq!(classic.unit(ME).unwrap().resource.current, 0);

    // Classic Focus/Rage decays all the way to 0 out of combat (nothing holds it up).
    classic.unit_mut(ME).unwrap().resource.current = 600;
    classic.unit_mut(ME).unwrap().left_combat_at = 0;
    advance(&mut classic, 20_000);
    assert_eq!(classic.unit(ME).unwrap().resource.current, 0);

    // A dodge does nothing at all.
    let before = classic.unit(ME).unwrap().position;
    classic.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert_eq!(classic.unit(ME).unwrap().position, before);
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

    // 4. Respawn resets endurance, timers, fatigue, and Off-Balance state.
    w.reset_unit_for_respawn(ME);
    let me = w.unit(ME).unwrap();
    assert_eq!(me.endurance, ENDURANCE_MAX);
    assert_eq!(me.block_cost_cd_until, 0);
    assert_eq!(me.dodge_fatigue_stacks, 0);
    assert_eq!(me.off_balance_until, 0);
}
