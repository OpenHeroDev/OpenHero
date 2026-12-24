//! Walks the animation network graphs of one body folder for the combat
//! defence and reaction states, and prints the clip each set of inputs
//! picks. A check that the graph reader agrees with the networks' own node
//! names.
//!
//! cargo run --release -p cli --example mph_graph_probe -- [folder] [network state]
//!
//! With a network and a state, it prints every clip that state can reach
//! and the clip for each value of `input_EnemyQuadrant`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().cloned().unwrap_or_else(|| "bmanew".into());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let load = |name: &str| {
        let path = format!("/resources/anim/humanoid/{folder}/{name}");
        let bytes = install.read(&path)?.ok()?;
        fmt_swtor::mph::read(&bytes).ok()
    };
    let first = || 0usize;
    let mut pick = |_: &[f32]| first();
    if args.len() >= 3 {
        let net = load(&args[1]).expect("network");
        println!("reachable: {:?}", net.state_clips(&args[2]));
        for q in 1..=4 {
            let clip = net.state_clip(
                &args[2],
                &|n| (n == "input_EnemyQuadrant").then_some(q as f32),
                &mut pick,
            );
            println!("quadrant {q}: {clip:?}");
        }
        return;
    }
    let quads = ["N", "E", "S", "W"];
    for net_name in [
        "humanoid_action_combat_melee_saber.mph",
        "humanoid_action_combat_melee_pole.mph",
        "humanoid_action_combat_melee_unarmed.mph",
        "humanoid_action_combat_dodge_saber.mph",
        "humanoid_action_combat_dodge_pistol.mph",
    ] {
        let Some(net) = load(net_name) else {
            println!("{net_name}: not read");
            continue;
        };
        println!(
            "== {net_name} ({} records, graph {})",
            net.records.len(),
            net.graph.is_some()
        );
        for state in [
            "Attack|Normal|Action|Parry",
            "Attack|Normal|Action|Block",
            "Attack|Normal|Action|Deflect",
            "Attack|Normal|Action|Glance",
            "Dodge",
        ] {
            if net.graph.as_ref().and_then(|g| g.node(state)).is_none() {
                continue;
            }
            for (qi, q) in quads.iter().enumerate() {
                for (height, stroke) in [(2.0, 2.0), (2.0, 1.0), (1.0, 2.0)] {
                    let clip = net.state_clip(
                        state,
                        &|n| match n {
                            "input_EnemyQuadrant" => Some(qi as f32 + 1.0),
                            "input_AttackHeight" => Some(height),
                            "input_AttackStroke" => Some(stroke),
                            _ => None,
                        },
                        &mut pick,
                    );
                    println!("  {state} {q} height {height} stroke {stroke}: {clip:?}");
                }
            }
        }
    }
    if let Some(net) = load("humanoid_overlay.mph") {
        println!("== humanoid_overlay.mph");
        for kind in [1.0, 3.0] {
            for weapon in [3.0, 6.0, 8.0] {
                for dir in [-180.0, -90.0, 0.0, 90.0, 180.0] {
                    let clip = net.state_clip(
                        "Action1|Multiplex1",
                        &|n| match n {
                            "input_OverlayActionType" => Some(kind),
                            "input_Weapon" => Some(weapon),
                            "ImpactDirection" => Some(dir),
                            _ => None,
                        },
                        &mut pick,
                    );
                    println!("  type {kind} weapon {weapon} direction {dir}: {clip:?}");
                }
            }
        }
    }
    if let Some(net) = load("humanoid_action_combat_saber.mph") {
        println!("== humanoid_action_combat_saber.mph");
        for state in [
            "CombatSaber|Action|ParryLock|ParryLockLoopEven",
            "CombatSaber|Action|ParryLock|ParryLockLoopOdd",
            "CombatSaber|Action|ParryLock|ParryLockEndWinEven",
            "CombatSaber|Action|ParryLock|ParryLockEndLoseOdd",
        ] {
            for d in [0.0, 0.2, 0.4, 0.5, 0.6, 0.8, 1.0] {
                let clip = net.state_clip(
                    state,
                    &|n| (n == "SaberLockDisposition").then_some(d),
                    &mut pick,
                );
                println!("  {state} disposition {d}: {clip:?}");
            }
        }
    }
}
