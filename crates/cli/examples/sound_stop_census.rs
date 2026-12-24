//! Counts how the sounds in a folder of effect spec files say they stop.
//!
//! Usage: `sound_stop_census <folder>` (a folder written by `fx_dump`).
//!
//! Each sound is counted by its `_fxWhenToStop` trigger, by whether its
//! `_fxStopFxName` names the same node as its `_fxStartFxName`, by whether it
//! has a stop delay, and by whether it has a stop event at all. A sound with
//! no stop event cannot be cut short, so its stop trigger changes nothing.
use std::collections::{BTreeMap, HashSet};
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
    let mut counts: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    let mut total = 0usize;
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        let Ok(x) = fmt_swtor::fxspec::read_fxspec_xml(&bytes) else {
            continue;
        };
        let mut names: HashSet<String> = HashSet::new();
        names.insert(x.master_name.to_ascii_lowercase());
        for n in x
            .emitters
            .iter()
            .map(|n| &n.name)
            .chain(x.models.iter().map(|n| &n.name))
            .chain(x.groups.iter().map(|n| &n.name))
            .chain(x.lights.iter().map(|n| &n.name))
            .chain(x.lightning.iter().map(|n| &n.name))
            .chain(x.projectors.iter().map(|n| &n.name))
            .chain(x.transformers.iter().map(|n| &n.name))
            .chain(x.arcs.iter().map(|n| &n.name))
            .chain(x.sounds.iter().map(|n| &n.name))
        {
            names.insert(n.to_ascii_lowercase());
        }
        for s in &x.sounds {
            if s.when_to_start.eq_ignore_ascii_case("NEVER") {
                continue;
            }
            total += 1;
            let stop_event = !s.audio_stop_event.trim().is_empty() || s.resource.contains(',');
            let same = s.stop_fx_name.eq_ignore_ascii_case(&s.start_fx_name);
            let self_named = s.stop_fx_name.eq_ignore_ascii_case(&s.name);
            let known = s.stop_fx_name.trim().is_empty()
                || names.contains(&s.stop_fx_name.to_ascii_lowercase());
            let lc = s.stop_fx_name.to_ascii_lowercase();
            let kind = if lc.is_empty()
                || lc == x.master_name.to_ascii_lowercase()
                || ["root", "main", "master"].contains(&lc.as_str())
            {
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
            } else if x
                .projectors
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case(&lc))
                || x.lights.iter().any(|n| n.name.eq_ignore_ascii_case(&lc))
                || x.lightning.iter().any(|n| n.name.eq_ignore_ascii_case(&lc))
            {
                "proj/light/zap"
            } else {
                "other"
            };
            if stop_event && !s.when_to_stop.eq_ignore_ascii_case("NEVER") {
                *by_kind
                    .entry(format!("{:<12} {}", s.when_to_stop, kind))
                    .or_default() += 1;
            }
            let key = format!(
                "{:<12} {:<9} {:<10} {:<9} {:<10} {}",
                s.when_to_stop,
                if same {
                    "same"
                } else if self_named {
                    "self"
                } else {
                    "other"
                },
                if s.stop_delay > 0.0 {
                    "delay"
                } else {
                    "nodelay"
                },
                if stop_event { "stopevt" } else { "nostopevt" },
                if known { "named" } else { "unknown" },
                if s.stop_fx_name.trim().is_empty() {
                    "empty"
                } else {
                    ""
                },
            );
            let ent = counts.entry(key).or_default();
            ent.0 += 1;
            if ent.1.len() < 2 {
                ent.1.push(format!(
                    "{} | {} start={}:{} stop={}:{} delay={:.2} res={}",
                    f.file_name().unwrap().to_string_lossy(),
                    s.name,
                    s.when_to_start,
                    s.start_fx_name,
                    s.when_to_stop,
                    s.stop_fx_name,
                    s.stop_delay,
                    s.resource
                ));
            }
        }
    }
    println!("{} files, {} sounds that can start", files.len(), total);
    println!("Sounds with a stop event and a stop trigger, by the kind of node the trigger names:");
    for (k, n) in &by_kind {
        println!("{n:>6} {k}");
    }
    let mut v: Vec<_> = counts.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    for (k, (n, ex)) in v {
        println!("{n:>6} {k}");
        for e in ex {
            println!("         {e}");
        }
    }
}
