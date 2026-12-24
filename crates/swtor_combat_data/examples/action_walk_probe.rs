//! Walks one action through the humanoid action table and its network, and
//! prints every node on the way, with the control values the walk read.
//!
//! Usage: action_walk_probe <action> <weapon> [input=value ...] [control:name=number ...]
//! Example: action_walk_probe Attack DualSaber ChainCounter=1

use fmt_swtor::mph_graph::Node;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = args.first().expect("action").clone();
    let weapon = args.get(1).cloned().unwrap_or_else(|| "Saber".into());
    let root = tor_vfs::Install::find().expect("install");
    let install = tor_vfs::Install::open(&root).unwrap();
    let table =
        swtor_combat_data::actions::table(&install, swtor_combat_data::actions::HUMANOID_ACTIONS)
            .unwrap();
    let folder = "/resources/anim/humanoid/bmanew";
    let mut inputs = swtor_combat_data::actions::ActionInputs::default();
    inputs
        .set("Weapon", &weapon)
        .set("Stance", "Combat")
        .set("Posture", "Posture_Upright")
        .set("BrainState", "Lucid")
        .set("OverridePosture", "None")
        .set("Ballistic", "No");
    for a in args.iter().skip(2) {
        if let Some(rest) = a.strip_prefix("control:") {
            let (k, v) = rest.split_once('=').unwrap();
            inputs.set_control(k, v.parse().unwrap());
        } else if let Some((k, v)) = a.split_once('=') {
            inputs.set(k, v);
        }
    }
    if let Ok(out) = std::env::var("DUMP_XML") {
        let bytes = install
            .read(swtor_combat_data::actions::HUMANOID_ACTIONS)
            .unwrap()
            .unwrap();
        std::fs::write(out, &bytes[..]).unwrap();
    }
    if std::env::var("DUMP_INPUTS").is_ok() {
        for (name, values) in &table.inputs {
            println!("input {name}: {values:?}");
        }
    }
    for copy in table.all(&action) {
        println!(
            "copy: when={:?} clip={:?} state={:?} request={:?} provider={} inputs={:?} controls={:?} full={} locked={}",
            copy.when,
            copy.clip,
            copy.state,
            copy.request,
            copy.provider,
            copy.inputs,
            copy.controls,
            copy.full_body,
            copy.locked
        );
    }
    let mut pick = |_: &[f32]| 0usize;
    match swtor_combat_data::actions::resolve_action(
        &install, folder, &table, &action, &inputs, &mut pick,
    ) {
        Ok(r) => println!("resolved: {} via {:?}", r.clip, r.network),
        Err(e) => println!("error: {e}"),
    }
    // Walk again, by hand, printing each node.
    let base = |input: &str| {
        inputs
            .values
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(input))
            .map(|(_, v)| v.clone())
    };
    let Some(entry) = table
        .all(&action)
        .find(|a| a.when.as_ref().is_none_or(|c| c.holds(&base)))
    else {
        return;
    };
    let value_of = |input: &str| {
        entry
            .inputs
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(input))
            .map(|(_, v)| v.clone())
            .or_else(|| base(input))
    };
    let Some(fqn) = table.network_for(&entry.provider, &value_of) else {
        return;
    };
    let path = format!("{folder}/{}", fqn.replace('\\', "/").to_ascii_lowercase());
    println!("network: {path}");
    let net = swtor_combat_data::actions::cached_network(&install, &path).unwrap();
    let graph = net.graph.as_ref().unwrap();
    let control = |cp: &str| -> Option<f32> {
        if let Some(input) = cp.strip_prefix("input_") {
            let value = value_of(input)?;
            return table.input_index(input, &value).map(|i| i as f32);
        }
        entry
            .controls
            .iter()
            .chain(inputs.controls.iter())
            .find(|(k, _)| k.eq_ignore_ascii_case(cp))
            .map(|(_, v)| *v)
    };
    let name_of = |id: u32| match graph.nodes.get(id as usize) {
        Some(Node::Control { name, default }) => {
            format!("{name} (default {default}, given {:?})", control(name))
        }
        Some(Node::Operator { input, op, a, b }) => format!("op{op}({a},{b}) of node {input}"),
        other => format!("{other:?}"),
    };
    if let Ok(list) = std::env::var("BONES") {
        for clip in list.split(',') {
            let bones = net.bones_for(clip).map(|b| b.to_vec()).unwrap_or_default();
            let events: Vec<String> = net
                .events_for(clip)
                .map(|e| e.iter().map(|x| format!("{:?}", x)).collect())
                .unwrap_or_default();
            println!("{clip}: {} bones, events {events:?}", bones.len());
        }
    }
    if std::env::var("ADDITIVES").is_ok() {
        for (i, n) in graph.nodes.iter().enumerate() {
            if let Node::Additive { layer, base } = n {
                let c = |s: u32| {
                    graph
                        .reachable_clips(s)
                        .iter()
                        .map(|r| net.records[*r as usize].clone())
                        .collect::<Vec<_>>()
                };
                println!("additive {i}: layer {:?} | base {:?}", c(*layer), c(*base));
                let mut stack = vec![(*layer, 0)];
                while let Some((id, depth)) = stack.pop() {
                    if depth > 4 {
                        continue;
                    }
                    let node = graph.nodes.get(id as usize);
                    println!(
                        "    {}{id}: {}",
                        "  ".repeat(depth),
                        match node {
                            Some(Node::Control { .. }) | Some(Node::Operator { .. }) => name_of(id),
                            other => format!("{other:?}"),
                        }
                    );
                    match node {
                        Some(Node::Blend2 { a, b, weight }) => {
                            stack.push((*weight, depth + 1));
                            stack.push((*b, depth + 1));
                            stack.push((*a, depth + 1));
                        }
                        Some(Node::Value { input, children }) => {
                            stack.push((*input, depth + 1));
                            for c in children.iter().rev() {
                                stack.push((c.0, depth + 1));
                            }
                        }
                        Some(Node::Switch {
                            input: Some(inp),
                            children,
                            ..
                        }) => {
                            stack.push((*inp, depth + 1));
                            for c in children.iter().rev() {
                                stack.push((*c, depth + 1));
                            }
                        }
                        Some(Node::Operator { input, .. }) => stack.push((*input, depth + 1)),
                        _ => {}
                    }
                }
            }
        }
    }
    let Some(state) = entry.state.as_deref() else {
        return;
    };
    let mut id = graph.node(state).expect("state");
    for _ in 0..64 {
        let node = &graph.nodes[id as usize];
        print!("  node {id}: ");
        id = match node {
            Node::Clip { record } => {
                println!("CLIP {}", net.records[*record as usize]);
                break;
            }
            Node::StateMachine { default, children } => {
                println!("state machine, default {default} of {children:?}");
                children[*default]
            }
            Node::Switch {
                input,
                children,
                weights,
            } => match input {
                Some(i) => {
                    let v = graph.value(*i, &control);
                    println!("switch on [{}] = {v:?}, children {children:?}", name_of(*i));
                    let k =
                        (v.unwrap_or(1.0).round() as i64 - 1).clamp(0, children.len() as i64 - 1);
                    children[k as usize]
                }
                None => {
                    println!("random switch {weights:?} of {children:?}");
                    children[0]
                }
            },
            Node::Value { input, children } => {
                let v = graph.value(*input, &control);
                println!(
                    "value blend on [{}] = {v:?}, children {children:?}",
                    name_of(*input)
                );
                let v = v.unwrap_or(0.0);
                children
                    .iter()
                    .min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs()))
                    .unwrap()
                    .0
            }
            Node::Blend2 { a, b, weight } => {
                println!(
                    "BLEND2 {a} / {b} weight [{}] = {:?}",
                    name_of(*weight),
                    graph.value(*weight, &control)
                );
                for side in [a, b] {
                    let clips: Vec<_> = graph
                        .reachable_clips(*side)
                        .iter()
                        .map(|r| net.records[*r as usize].clone())
                        .collect();
                    println!("      side {side}: {clips:?}");
                }
                if graph.value(*weight, &control).unwrap_or(0.0) < 0.5 {
                    *a
                } else {
                    *b
                }
            }
            Node::Additive { layer, base } => {
                let clips: Vec<_> = graph
                    .reachable_clips(*layer)
                    .iter()
                    .map(|r| net.records[*r as usize].clone())
                    .collect();
                println!("ADDITIVE layer {layer} {clips:?} over base {base}");
                *base
            }
            other => {
                println!("{other:?}");
                break;
            }
        };
    }
}
