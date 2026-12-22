//! Every parameter the conversation animation actions carry, counted.
//!
//! The timeline actions `Play Animation`, `Queue Animation`, `Set Posture`
//! and `Snap To Posture` store a parameter string such as `start=2.10;`. This
//! counts each parameter name and its most common values, and the flag, so
//! the ones the cutscene code does not read yet show up. With an argument it
//! also prints every animation action of the conversations whose name holds
//! that text, in time order.
use std::collections::BTreeMap;

use fmt_swtor::cnv;
use fmt_swtor::gom::prototype;

static SHOWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let i = tor_vfs::Install::open(&root).expect("install");
    let show = std::env::args().nth(1);
    let mut keys: BTreeMap<(String, String), (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    let mut flags: BTreeMap<(String, Option<bool>), usize> = BTreeMap::new();
    for h in &i.sweep_order() {
        let Some(Ok(head)) = i.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = i.read_hash(*h) else {
            continue;
        };
        let Ok(node) = prototype::read(&bytes) else {
            continue;
        };
        if node.kind() != "cnv" {
            continue;
        }
        let Some(c) = node.decode().ok().and_then(|f| cnv::read(&f)) else {
            continue;
        };
        let shown = show.as_deref().is_some_and(|s| node.name.contains(s));
        // `PARAM_SHOW=<name>` prints up to 40 actions that carry that
        // parameter, from any conversation, to show what it does.
        let wanted = std::env::var("PARAM_SHOW").ok();
        for n in &c.nodes {
            for t in &n.timelines {
                for k in &t.keyframes {
                    for a in &k.actions {
                        if !a.kind.contains("Animation") && !a.kind.contains("Posture") {
                            continue;
                        }
                        if let Some(w) = &wanted
                            && a.params
                                .to_ascii_lowercase()
                                .contains(&format!("{}=", w.to_ascii_lowercase()))
                            && SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40
                        {
                            println!(
                                "{} node {} t={:.2} actor {} {} {} [{}] flag {:?}",
                                node.name, n.id, k.time, a.actor, a.kind, a.arg, a.params, a.flag
                            );
                        }
                        if shown {
                            println!(
                                "{} node {} t={:.2} actor {} {} {} [{}] flag {:?}",
                                node.name, n.id, k.time, a.actor, a.kind, a.arg, a.params, a.flag
                            );
                        }
                        *flags.entry((a.kind.clone(), a.flag)).or_default() += 1;
                        for part in a.params.split(';') {
                            let Some((key, v)) = part.split_once('=') else {
                                continue;
                            };
                            let e = keys
                                .entry((a.kind.clone(), key.trim().to_string()))
                                .or_default();
                            e.0 += 1;
                            *e.1.entry(v.trim().to_string()).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    for ((kind, key), (n, values)) in &keys {
        let mut v: Vec<_> = values.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = v.iter().take(6).map(|(s, c)| format!("{s} x{c}")).collect();
        println!(
            "{kind:18} {key:16} {n:7}  {} values: {}",
            values.len(),
            top.join(", ")
        );
    }
    for ((kind, flag), n) in &flags {
        println!("{kind:18} flag {flag:?}: {n}");
    }
}
