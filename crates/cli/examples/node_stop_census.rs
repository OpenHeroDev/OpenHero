//! Counts how every node in a folder of effect spec files says it stops.
//!
//! Usage: `node_stop_census <folder>` (a folder written by `fx_dump`).
//!
//! For each node kind it counts the `_fxWhenToStop` triggers and the kind of
//! node each stop names. For groups it also counts `_fxTimerType`, and how
//! many groups set `_fxTimeOut`. These counts show which nodes end through a
//! stop trigger and which have none, the case audit unknown 5 asks about.
use std::collections::BTreeMap;
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "fxspec") {
            out.push(p);
        }
    }
}

fn main() {
    let root = std::env::args().nth(1).expect("folder");
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    let mut stops: BTreeMap<String, usize> = BTreeMap::new();
    let mut timers: BTreeMap<String, usize> = BTreeMap::new();
    let mut masters: BTreeMap<String, usize> = BTreeMap::new();
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        let Ok(x) = fmt_swtor::fxspec::read_fxspec_xml(&bytes) else {
            continue;
        };
        let master = x.master_name.to_ascii_lowercase();
        let kind_of = |name: &str| -> &'static str {
            let lc = name.trim().to_ascii_lowercase();
            if lc.is_empty() {
                "(empty)"
            } else if lc == master || ["root", "main", "master"].contains(&lc.as_str()) {
                "master"
            } else if x.groups.iter().any(|n| n.name.eq_ignore_ascii_case(&lc)) {
                "group"
            } else if x
                .transformers
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case(&lc))
                || x.arcs.iter().any(|n| n.name.eq_ignore_ascii_case(&lc))
            {
                "transform"
            } else if x.emitters.iter().any(|n| n.name.eq_ignore_ascii_case(&lc)) {
                "emitter"
            } else if x.models.iter().any(|n| n.name.eq_ignore_ascii_case(&lc)) {
                "model"
            } else {
                "other"
            }
        };
        let mut add = |kind: &str, when: &str, name: &str, starts: &str| {
            if starts.eq_ignore_ascii_case("NEVER") {
                return;
            }
            let w = if when.trim().is_empty() {
                "(empty)"
            } else {
                when.trim()
            };
            *stops
                .entry(format!("{kind:<10} {w:<20} {}", kind_of(name)))
                .or_default() += 1;
        };
        for n in &x.groups {
            add("group", &n.when_to_stop, &n.stop_fx_name, &n.when_to_start);
            let t = if n.timer_type.trim().is_empty() {
                "(empty)"
            } else {
                n.timer_type.trim()
            };
            *timers
                .entry(format!(
                    "{t:<12} timeout={} stop={}",
                    if n.time_out > 0.0 { "set" } else { "none" },
                    if n.when_to_stop.trim().is_empty() {
                        "(empty)"
                    } else {
                        n.when_to_stop.trim()
                    }
                ))
                .or_default() += 1;
        }
        for n in &x.emitters {
            add(
                "emitter",
                &n.when_to_stop,
                &n.stop_fx_name,
                &n.when_to_start,
            );
        }
        for n in &x.models {
            add("model", &n.when_to_stop, &n.stop_fx_name, &n.when_to_start);
        }
        for n in &x.projectors {
            add(
                "projector",
                &n.when_to_stop,
                &n.stop_fx_name,
                &n.when_to_start,
            );
        }
        for n in &x.lights {
            add("light", &n.when_to_stop, &n.stop_fx_name, &n.when_to_start);
        }
        for n in &x.lightning {
            add(
                "lightning",
                &n.when_to_stop,
                &n.stop_fx_name,
                &n.when_to_start,
            );
        }
        let t = if x.master_timer_type.trim().is_empty() {
            "(empty)"
        } else {
            x.master_timer_type.trim()
        };
        *masters
            .entry(format!(
                "{t:<12} timeout={}",
                if x.master_timeout > 0.0 {
                    "set"
                } else {
                    "none"
                }
            ))
            .or_default() += 1;
    }
    println!("{} files", files.len());
    println!("\nStop triggers of nodes that can start (node kind, trigger, kind of node named):");
    for (k, n) in &stops {
        println!("{n:>7} {k}");
    }
    println!("\nGroup timers (timer type, timeout, stop trigger):");
    for (k, n) in &timers {
        println!("{n:>7} {k}");
    }
    println!("\nMaster group timers:");
    for (k, n) in &masters {
        println!("{n:>7} {k}");
    }
}
