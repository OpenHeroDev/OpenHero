//! Deterministic tests of the extra combat rules with all of them on, and of
//! SWTOR's own combat staying untouched with all of them off.

use play::{AbilityId, Aim, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms, Pool};

use crate::action::{
    BASH_COOLDOWN_MS, BLOCK_COST_SMALL_POOL, BREAK_FREE_COOLDOWN_MS, DODGE_COOLDOWN_MS,
    DODGE_DISTANCE_CM, DODGE_DURATION_MS, DODGE_IFRAMES_MS, HEAVY_HEAT_VENT, HEAVY_MELEE_CHARGE_MS,
    HEAVY_RAGE_FOCUS_RESTORE, HEAVY_RANGED_CHARGE_MS, LIGHT_ATTACK_COOLDOWN_MS,
    MEDIUM_ATTACK_MIN_MS, Maneuver, OFF_BALANCE_DURATION_MS, SPRINT_MAX_MS, medium_scale_pct,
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

// --- Phase 3: the defensive maneuvers ------------------

fn not_ready(w: &World, wanted: Maneuver) -> bool {
    w.events
        .iter()
        .any(|e| matches!(e, Event::ManeuverNotReady { who: ME, what } if *what == wanted))
}

#[test]
fn maneuvers_leave_class_resources_alone() {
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
        assert_eq!(
            w.unit(ME).unwrap().resource,
            idle.unit(ME).unwrap().resource,
            "the class resource goes on as if nothing had happened"
        );
    }
}

#[test]
fn a_dodge_is_free_and_ready_every_two_seconds() {
    let mut w = action_world();
    let roll = Intent::Dodge { x: 1.0, y: 0.0 };
    w.step(&[(ME, roll.clone())]);
    assert_eq!(
        w.unit(ME).unwrap().dodge_cd_until,
        w.now + DODGE_COOLDOWN_MS
    );
    // A held block does not hold it back.
    advance(&mut w, 600);
    w.step(&[(ME, Intent::Block(true))]);
    advance(&mut w, DODGE_COOLDOWN_MS - 800);
    w.step(&[(ME, roll.clone())]);
    assert!(not_ready(&w, Maneuver::Dodge));
    assert!(w.unit(ME).unwrap().dodge.is_none());
    advance(&mut w, 200);
    w.step(&[(ME, roll)]);
    assert!(w.unit(ME).unwrap().dodge.is_some());
}

#[test]
fn a_maneuver_on_its_cooldown_is_refused() {
    let mut w = action_world();
    w.step(&[(ME, Intent::Bash)]);
    advance(&mut w, BASH_COOLDOWN_MS - 200);
    w.step(&[(ME, Intent::Bash)]);
    assert!(not_ready(&w, Maneuver::Bash));
    advance(&mut w, 300);
    w.step(&[(ME, Intent::Bash)]);
    assert!(!not_ready(&w, Maneuver::Bash));

    w.stun(FOE, ME, ab(13), 2_000);
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    let ready = w.unit(ME).unwrap().break_free_cd_until;
    assert!(ready > w.now + BREAK_FREE_COOLDOWN_MS - 100);
    w.unit_mut(ME).unwrap().stunned_until = w.now + 2_000;
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(not_ready(&w, Maneuver::BreakFree));
    assert!(w.unit(ME).unwrap().staggered(w.now));
}

#[test]
fn respawn_and_revival_end_the_cooldowns() {
    let tire = |w: &mut World| {
        let me = w.unit_mut(ME).unwrap();
        me.dodge_cd_until = 90_000;
        me.bash_cd_until = 90_000;
        me.break_free_cd_until = 90_000;
        me.sprint_ready_at = 90_000;
    };
    let rested = |w: &World| {
        let me = w.unit(ME).unwrap();
        me.dodge_cd_until == 0
            && me.bash_cd_until == 0
            && me.break_free_cd_until == 0
            && me.sprint_ready_at == 0
    };
    let mut w = action_world();
    tire(&mut w);
    w.reset_unit_for_respawn(ME);
    assert!(rested(&w));
    tire(&mut w);
    w.unit_mut(ME).unwrap().hp = 0;
    assert!(crate::defeat::revive(&mut w, ME, [0, 0, 0]));
    assert!(rested(&w));
}

#[test]
fn cooldowns_are_in_the_hash() {
    let a = action_world();
    let changes: [fn(&mut Unit); 3] = [
        |u| u.dodge_cd_until = 1,
        |u| u.break_free_cd_until = 1,
        |u| u.sprint_ready_at = 1,
    ];
    for change in changes {
        let mut b = a.clone();
        change(b.unit_mut(ME).unwrap());
        assert_ne!(a.hash(), b.hash());
    }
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
}

#[test]
fn timed_roll_dodge_curve_iframes_and_slow_break() {
    let mut w = action_world();

    // Put a 50% slow aura on ME.
    let mut slow = AuraDef::new(ab(99), 5_000);
    slow.slow = Some(50);
    w.apply_aura(FOE, ME, &slow);
    assert_eq!(w.aura_slow(ME), Some(50));

    // Dodge forward (+y).
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 1.0 })]);
    assert!(w.events.iter().any(|e| matches!(
        e,
        Event::Dodged {
            who: ME,
            duration_ms: DODGE_DURATION_MS,
            ..
        }
    )));
    assert_eq!(
        w.unit(ME).unwrap().dodge_cd_until,
        w.now + DODGE_COOLDOWN_MS
    );
    assert_eq!(
        w.aura_slow(ME),
        None,
        "dodge breaks slow and grants immunity"
    );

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

    advance(&mut w, DODGE_COOLDOWN_MS - DODGE_DURATION_MS);
    w.step(&[(ME, Intent::Dodge { x: 0.0, y: 0.0 })]); // zero input rolls backward (-y)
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

    // Player bashes foe: interrupts, applies Off-Balance (5000ms).
    w.step(&[(ME, Intent::Bash)]);
    assert_eq!(w.unit(ME).unwrap().bash_cd_until, w.now + BASH_COOLDOWN_MS);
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

    // Stun player and use Break Free: clears stun, grants 4000ms Resolve immunity.
    w.stun(FOE, ME, ab(13), 3_000);
    assert!(w.unit(ME).unwrap().staggered(w.now));
    w.step(&[(ME, Intent::BreakFree)]);
    assert!(!w.unit(ME).unwrap().staggered(w.now));
    assert!(w.resolve_immune(ME));
    assert!(
        w.events
            .iter()
            .any(|e| matches!(e, Event::BrokeFree { who: ME, .. }))
    );
}

#[test]
fn combat_action_sprint_boosts_speed_and_needs_a_rest() {
    let mut w = action_world();
    let base_speed = w.speed_of(ME);
    w.step(&[(ME, Intent::Sprint(true))]);
    assert!(w.unit(ME).unwrap().action_sprinting);
    assert_eq!(w.speed_of(ME), base_speed * 135 / 100);

    // A short sprint needs a rest twice as long.
    advance(&mut w, 1_000);
    w.step(&[(ME, Intent::Sprint(false))]);
    let ready = w.unit(ME).unwrap().sprint_ready_at;
    assert!((1_900..=2_100).contains(&(ready - w.now)), "{ready}");
    w.step(&[(ME, Intent::Sprint(true))]);
    assert!(not_ready(&w, Maneuver::Sprint));
    assert!(!w.unit(ME).unwrap().action_sprinting);
    advance(&mut w, 2_100);

    // A long one stops by itself.
    w.step(&[(ME, Intent::Sprint(true))]);
    advance(&mut w, SPRINT_MAX_MS - 200);
    assert!(w.unit(ME).unwrap().action_sprinting);
    advance(&mut w, 300);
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

    // 4. Respawn resets timers and Off-Balance state.
    w.reset_unit_for_respawn(ME);
    let me = w.unit(ME).unwrap();
    assert_eq!(me.dodge_cd_until, 0);
    assert_eq!(me.block_cost_cd_until, 0);
    assert_eq!(me.off_balance_until, 0);
}

#[test]
fn a_medium_attack_grows_over_its_own_weapons_charge_time() {
    for ranged in [false, true] {
        assert_eq!(medium_scale_pct(0, ranged), 110);
        assert_eq!(medium_scale_pct(MEDIUM_ATTACK_MIN_MS, ranged), 110);
        assert_eq!(medium_scale_pct(9_000, ranged), 145);
    }
    assert_eq!(medium_scale_pct(HEAVY_MELEE_CHARGE_MS, false), 145);
    assert_eq!(medium_scale_pct(HEAVY_RANGED_CHARGE_MS, true), 145);
    // 0.8 of the 1.0 s a blaster needs past the shortest charge.
    assert_eq!(medium_scale_pct(1_200, true), 138);

    let struck = |ability: AbilityId| {
        let mut w = action_world();
        w.step(&[(
            ME,
            Intent::HeavyAttack {
                ability,
                aim: Aim::Target(FOE),
                charge_ms: 1_200,
                full: false,
            },
        )]);
        100_000 - w.unit(FOE).unwrap().hp
    };
    assert_eq!((struck(ab(1)), struck(ab(2))), (1_450, 1_380));
}

#[test]
fn a_lightsaber_that_turns_bolts_changes_no_cost_and_no_damage() {
    use crate::Blade;
    // Three shots at a blocker with each kind of weapon, one of them in the time
    // for a Perfect Block.
    let fight = |blade: Blade| {
        let mut w = action_world();
        let me = w.unit_mut(ME).unwrap();
        me.blade = blade;
        me.resource = Pool::new(10_000, 10_000, 0, 0);
        w.step(&[(ME, Intent::Block(true))]);
        let mut blocks = Vec::new();
        for _ in 0..3 {
            let foe = w.unit_mut(FOE).unwrap();
            foe.gcd_until = 0;
            foe.resource = Pool::new(10_000, 10_000, 0, 0);
            w.step(&[(
                FOE,
                Intent::Use {
                    ability: ab(2),
                    aim: Aim::Target(ME),
                },
            )]);
            blocks.extend(w.events.iter().filter_map(|e| match *e {
                Event::Blocked {
                    amount, perfect, ..
                } => Some((amount, perfect)),
                _ => None,
            }));
            advance(&mut w, 400);
        }
        let (me, foe) = (w.unit(ME).unwrap(), w.unit(FOE).unwrap());
        (blocks, me.hp, me.resource.current, foe.hp)
    };
    let saber = fight(Blade::Lightsaber);
    assert_eq!(saber, fight(Blade::Melee));
    assert_eq!(saber.0, [(250, true), (500, false), (500, false)]);
    assert_eq!(saber.1, 100_000 - 1_250);
    assert_eq!(saber.2, 10_000 - 2 * BLOCK_COST_SMALL_POOL);
    assert_eq!(saber.3, 100_000, "a turned bolt does not hurt its shooter");
}

#[test]
fn only_a_lightsaber_turns_a_bolt_and_nothing_else() {
    use crate::Blade;
    let mut w = action_world();
    for (blade, ability, turns) in [
        (Blade::Lightsaber, ab(2), true),
        (Blade::Lightsaber, ab(10), false),
        (Blade::Lightsaber, ab(12), false),
        (Blade::Melee, ab(2), false),
        (Blade::None, ab(2), false),
    ] {
        w.unit_mut(ME).unwrap().blade = blade;
        assert_eq!(w.turns_bolt(ME, ability), turns, "{blade:?} {ability:?}");
    }
}
