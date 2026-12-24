//! Counts the note numbers that appearance scripts (`epp.`) wait on, in each
//! trigger list, and how many scripts use each list.
//!
//! cargo run --release -p cli --example epp_trigger_census

use std::collections::BTreeMap;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let names = catalog.names_starting_with("epp.");
    let mut notes: [BTreeMap<u32, usize>; 3] = Default::default();
    let mut lists: BTreeMap<&str, usize> = BTreeMap::new();
    let mut scripts = 0usize;
    for name in &names {
        let Ok(fields) = catalog.fields_by_name(&install, name) else {
            continue;
        };
        let s = fmt_swtor::gom::epp::read(&fields.fields);
        scripts += 1;
        for (i, list) in [
            &s.triggers_oneshot,
            &s.triggers_repeatable,
            &s.triggers_target_note,
        ]
        .into_iter()
        .enumerate()
        {
            for (n, _) in list {
                *notes[i].entry(*n).or_default() += 1;
            }
        }
        for (label, used) in [
            ("caster note, once", !s.triggers_oneshot.is_empty()),
            ("caster note, every time", !s.triggers_repeatable.is_empty()),
            ("target note", !s.triggers_target_note.is_empty()),
            ("guaranteed", !s.guaranteed_steps.is_empty()),
            (
                "projectile collide",
                !s.projectile_collide_by_name.is_empty(),
            ),
            ("projectile near", !s.projectile_near_by_name.is_empty()),
            (
                "projectile timeout",
                !s.projectile_timeout_by_name.is_empty(),
            ),
            ("appearance end", !s.on_appearance_end_steps.is_empty()),
            ("replays appearance", s.replays_appearance),
        ] {
            if used {
                *lists.entry(label).or_default() += 1;
            }
        }
    }
    println!("{scripts} scripts");
    for (k, v) in &lists {
        println!("{v:7}  {k}");
    }
    for (i, label) in [
        "caster note, once",
        "caster note, every time",
        "target note",
    ]
    .iter()
    .enumerate()
    {
        println!("{label}: {} distinct notes", notes[i].len());
        let mut v: Vec<_> = notes[i].iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (n, c) in v.iter().take(25) {
            println!("  note {n:#x} ({n}): {c}");
        }
    }
}
