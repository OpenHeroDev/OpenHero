//! Resolves effects through the engine's own resolver, applies the condition
//! values and play-time bindings a caller passes, and lists which nodes would
//! start.
//!
//! cargo run --release -p cli --example fx_gate_trace -- <fx name> [KEY=VALUE,KEY=VALUE ...]
//!
//! Each argument after the effect name is one play request, written as
//! comma-separated pairs. With none, the effect is played with no values.

use swtor_combat_data::fx::ResolvedFx;

fn row(
    kind: &str,
    name: &str,
    g: &fmt_swtor::fxspec::StartGate,
    fx: &ResolvedFx,
    params: &[(String, String)],
) {
    if !g.check_dyn_data && g.conditions.is_empty() {
        return;
    }
    let cond: Vec<String> = g
        .conditions
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    println!(
        "    {:5} {kind:9} {name:40} flag={} if [{}]",
        if g.passes(&fx.condition_values) {
            "START"
        } else {
            "skip"
        },
        g.check_dyn_data,
        cond.join(" ")
    );
    // Fields this node's table binds from the values this play passes.
    let bound: Vec<String> = g
        .bindings
        .iter()
        .filter(|(key, _)| params.iter().any(|(k, _)| k == key))
        .map(|(key, field)| format!("{key} -> {field}"))
        .collect();
    if !bound.is_empty() {
        println!("          binds {}", bound.join(", "));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let name = args.next().expect("fx name");
    let mut plays: Vec<String> = args.collect();
    if plays.is_empty() {
        plays.push(String::new());
    }
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    // A path to a loose `.fxspec` file on disk is read from there; the files
    // it names are still read from the install.
    let disk = std::path::Path::new(&name)
        .is_file()
        .then(|| std::fs::read(&name).ok())
        .flatten();
    for play in plays {
        let params: Vec<(String, String)> = play
            .split(',')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        // Resolving with the values writes the `@` bindings into the fields
        // their nodes name, then stores the condition values.
        let resolved = match &disk {
            Some(bytes) => swtor_combat_data::fx::resolve_with_default_params(
                "loose/effect",
                swtor_combat_data::fx::AttachTarget::Caster,
                &params,
                |path| {
                    if path.ends_with("loose/effect.fxspec") {
                        Some(bytes.clone())
                    } else {
                        install
                            .read(path)
                            .and_then(Result::ok)
                            .map(|c| c.into_owned())
                    }
                },
            ),
            None => swtor_combat_data::fx::resolve_with_params(&install, &name, false, &params),
        };
        let Some(fx) = resolved else {
            let path = fmt_swtor::fxspec::normalize_fx_path(
                &format!("{}.fxspec", name.trim_end_matches(".fxspec")),
                "/resources/art/fx/fxspec",
            );
            println!("{name}: did not resolve (path {path:?})");
            if let Some(p) = path {
                match install.read(&p) {
                    Some(Ok(b)) => println!(
                        "  read {} bytes, parse: {:?}",
                        b.len(),
                        fmt_swtor::fxspec::read_fxspec_xml(&b).err()
                    ),
                    other => println!("  read failed: {:?}", other.map(|r| r.err())),
                }
            }
            return;
        };
        println!("{name}  play [{play}]  values {:?}", fx.condition_values);
        let mut total = 0usize;
        let mut started = 0usize;
        macro_rules! nodes {
            ($list:ident, $kind:expr) => {
                for n in &fx.$list {
                    total += 1;
                    if n.gate.passes(&fx.condition_values) {
                        started += 1;
                    }
                    row($kind, &n.name, &n.gate, &fx, &params);
                }
            };
        }
        nodes!(groups, "group");
        nodes!(dummies, "dummy");
        nodes!(models, "model");
        nodes!(emitters, "emitter");
        nodes!(projectors, "projector");
        nodes!(lights, "light");
        nodes!(lightning, "lightning");
        nodes!(attachers, "attacher");
        nodes!(transformers, "transform");
        nodes!(arcs, "arc");
        nodes!(model_faders, "fader");
        for n in &fx.sounds {
            total += 1;
            let starts = n.gate.passes(&fx.condition_values);
            if starts {
                started += 1;
            }
            println!(
                "    {:5} sound     {:40} {:?} <- {:?} delay {:.2}s",
                if starts { "START" } else { "skip" },
                n.name,
                n.when_to_start,
                n.start_fx_name,
                n.start_delay
            );
            println!(
                "          events {:?} / {:?}, stops {:?} <- {:?} delay {:.2}s{}",
                n.audio_start_event,
                n.audio_stop_event,
                n.when_to_stop,
                n.stop_fx_name,
                n.stop_delay,
                if n.audio_stop_event.is_empty() {
                    " (no stop event, plays to its end)"
                } else {
                    ""
                }
            );
            row("sound", &n.name, &n.gate, &fx, &params);
        }
        println!("  {started} of {total} nodes start\n");
    }
}
