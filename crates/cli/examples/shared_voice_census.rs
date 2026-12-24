//! Counts the conversation lines voiced from a shared bank
//! (`Node::voice_bank` and `Node::sound`), by bank: how many of their sounds
//! the bank holds, and how many the conversation's own bank holds as well.
//!
//! cargo run --release -p cli --example shared_voice_census -- [name prefix]

use std::collections::{BTreeMap, HashMap, HashSet};

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_else(|| "cnv.".into());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let names = |path: &str| -> Option<HashSet<String>> {
        let bytes = install.read(path)?.ok()?;
        let sounds = fmt_swtor::acb::read(&bytes).ok()?;
        Some(sounds.iter().map(|s| s.name.to_string()).collect())
    };
    let mut banks: HashMap<String, Option<HashSet<String>>> = HashMap::new();
    // Bank -> lines, in the bank, in the conversation's own bank.
    let mut counts: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for (_, name, fields) in catalog.records_starting_with(&install, &prefix) {
        let Some(c) = fmt_swtor::cnv::read(&fields) else {
            continue;
        };
        let mut own: Option<Option<HashSet<String>>> = None;
        for n in &c.nodes {
            let (Some(bank), Some(sound)) = (n.voice_bank.as_deref(), n.sound) else {
                continue;
            };
            let n_of = counts.entry(bank.to_string()).or_default();
            n_of[0] += 1;
            let shared = banks.entry(bank.to_string()).or_insert_with(|| {
                names(&format!("/resources/bnk2/{}.acb", bank.replace('.', "_")))
                    .or_else(|| names(&fmt_swtor::cnv::voice_bank_path("en-us", bank)))
            });
            let has = |set: &Option<HashSet<String>>, conversation: &str, node: i64| {
                set.as_ref().is_some_and(|s| {
                    fmt_swtor::cnv::voice_entries(conversation, node, "jedi_knight", false)
                        .iter()
                        .any(|w| s.contains(w))
                })
            };
            n_of[1] += usize::from(has(shared, bank, sound));
            let own =
                own.get_or_insert_with(|| names(&fmt_swtor::cnv::voice_bank_path("en-us", &name)));
            n_of[2] += usize::from(has(own, &name, n.id));
        }
    }
    println!("lines\tin bank\tin own\tbank");
    for (bank, [n, a, b]) in counts {
        println!("{n}\t{a}\t{b}\t{bank}");
    }
}
