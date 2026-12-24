//! `tor companion --sim`: prints `CompanionBrain` decisions for a scripted encounter.

use play::{AbilityId, EntityId};
use sim::ai::{Brain, CompanionBrain, CompanionStance};
use sim::companions::CompanionRole;
use sim::{AbilityDef, Event, Heal, TargetRule, Unit, World};

const OWNER: EntityId = EntityId(1);
const COMP: EntityId = EntityId(2);
const FOE: EntityId = EntityId(3);

/// Runs a deterministic scripted encounter and prints the companion brain's
/// movement, targeting, ability, and regen decisions.
pub fn run_sim(role_str: &str, stance_str: &str, influence_rank: u32, ticks: usize) {
    let role = CompanionRole::parse(role_str).unwrap_or(CompanionRole::Damage);
    let stance = match stance_str.trim().to_ascii_lowercase().as_str() {
        "active" => CompanionStance::Active,
        "passive" => CompanionStance::Passive,
        _ => CompanionStance::Follow,
    };

    let scaling = swtor_story::companions::CompanionScaling::load(std::path::Path::new(
        "data/combat/companions.txt",
    ));
    let stats = scaling.stats_for(role.into(), None, 50, influence_rank.max(1));

    let mut w = World::default();
    let mut heal = AbilityDef::healing(
        AbilityId(101),
        Heal {
            coefficient: 0.0,
            standard_health: 2_500.0 * (stats.healing_pct as f32 / 100.0),
            share: (0.1, 0.1),
        },
        3_000,
    );
    heal.target_rule = TargetRule::Friendly;
    let mut taunt = AbilityDef::instant(AbilityId(102), 0, 3_000);
    taunt.taunt = true;
    let burst = AbilityDef::instant(AbilityId(103), 2_000 * stats.damage_pct / 100, 3_000);
    let filler = AbilityDef::instant(AbilityId(104), 500 * stats.damage_pct / 100, 3_000);
    for def in [&heal, &taunt, &burst, &filler] {
        w.abilities.push(def.clone());
    }

    let (abilities, priorities) = match role {
        CompanionRole::Tank => (vec![taunt.id, filler.id], vec![10, 0]),
        CompanionRole::Heal => (vec![heal.id, filler.id], vec![10, 0]),
        CompanionRole::Damage => (vec![filler.id, burst.id], vec![0, 10]),
    };

    // Start owner 40m ahead of companion to demonstrate catch-up teleport,
    // wounded to 50% HP to demonstrate healer priority, and in combat with foe.
    let mut owner = Unit::new(OWNER, 20_000, [4_000, 0, 0], false);
    owner.hp = 10_000;
    owner.in_combat = true;
    owner.target = Some(FOE);

    let mut comp = Unit::new(COMP, stats.max_hp, [0, 0, 0], false);
    let mut cb = CompanionBrain::new(OWNER, role, abilities, 3_000);
    cb.stance = stance;
    cb.priorities = priorities;
    comp.companion_brain = Some(cb);

    let mut foe = Unit::new(FOE, 30_000, [4_500, 0, 0], true);
    foe.target = Some(OWNER);
    foe.brain = Some(Brain::new([4_500, 0, 0], vec![filler.id], 400));

    w.units = vec![owner, comp, foe];

    println!(
        "companion sim: role={} stance={:?} rank={} max_hp={} dmg_pct={}% heal_pct={}%",
        role.as_str(),
        stance,
        influence_rank.max(1),
        stats.max_hp / 100,
        stats.damage_pct,
        stats.healing_pct
    );

    for tick in 0..ticks.max(1) {
        let prev_pos = w.unit(COMP).map(|u| u.position).unwrap_or([0, 0, 0]);
        w.step(&[]);
        let comp_u = w.unit(COMP).unwrap();
        let foe_u = w.unit(FOE).unwrap();
        let owner_u = w.unit(OWNER).unwrap();

        if comp_u.position != prev_pos {
            let jumped = (comp_u.position[0] - prev_pos[0]).abs() > 1_000;
            println!(
                "tick {tick:>3} ({:>4}ms): {} pos={:?}",
                w.now,
                if jumped { "TELEPORT" } else { "MOVE" },
                comp_u.position
            );
        }
        for ev in &w.events {
            if let Event::Used {
                by, ability, at, ..
            } = *ev
                && by == COMP
            {
                let name = match ability.0 {
                    101 => "heal",
                    102 => "taunt",
                    103 => "burst",
                    104 => "filler",
                    _ => "ability",
                };
                println!(
                    "tick {tick:>3} ({:>4}ms): USE {name} at {:?} (owner_hp={}/{}, foe_hp={}/{})",
                    w.now,
                    at,
                    owner_u.hp / 100,
                    owner_u.max_hp / 100,
                    foe_u.hp / 100,
                    foe_u.max_hp / 100,
                );
            }
        }
    }
}
