//! Lists the abilities that carry the casting-while-moving, grounded-caster,
//! usable-while-stunned and usable-while-silenced flags or a modal group,
//! and every effect record that silences (`effAction_Silence`, action 162),
//! with the abilities that name it.
//!
//! Run: `OPENHERO_GAME_DIR=<install> cargo run -p swtor_world --release
//! --example ability_cc_flags_probe`

use std::collections::BTreeMap;
use std::path::PathBuf;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known;
use fmt_swtor::gom::{bucket, effect, pack, prototype};
use tor_vfs::Install;

const MODAL_GROUP: u64 = 0x4000_001c_c2be_3ef5;
const ACTION_SILENCE: i64 = 162;
const PARAM_LOCK_OUT_PLAYER_ABILITIES: i64 = 278;

#[derive(Default)]
struct Found {
    abilities: BTreeMap<u64, (String, known::Ability, Option<i64>)>,
    /// Effect id, its name, and a line per interesting action.
    effects: BTreeMap<u64, (String, Option<i64>, Vec<String>)>,
}

fn main() {
    let root = std::env::var("OPENHERO_GAME_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(Install::find)
        .unwrap_or_else(|| {
            eprintln!("no game install found; set OPENHERO_GAME_DIR");
            std::process::exit(1)
        });
    let install = Install::open(&root).unwrap_or_else(|e| {
        eprintln!("install {}: {e}", root.display());
        std::process::exit(1)
    });
    let mut found = Found::default();
    for path in gom_paths(&install) {
        let Some(Ok(bytes)) = install.read(&path) else {
            continue;
        };
        if bytes.starts_with(prototype::MAGIC) {
            if let Ok(node) = prototype::read(&bytes) {
                visit(&node, &mut found);
            }
            continue;
        }
        if !bytes.starts_with(bucket::MAGIC) {
            continue;
        }
        let Ok(nodes) = bucket::read(&bytes) else {
            continue;
        };
        for node in nodes {
            visit(&node, &mut found);
        }
    }
    let mut named_by: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (name, a, _) in found.abilities.values() {
        for e in &a.effect_ids {
            named_by.entry(*e).or_default().push(name.clone());
        }
    }
    let mut counts = [0usize; 5];
    for (id, (name, a, modal)) in &found.abilities {
        let f = [
            a.can_cast_while_moving,
            a.requires_grounded_caster,
            a.useable_while_stunned,
            a.useable_while_silenced,
            modal.is_some(),
        ];
        if !f.iter().any(|b| *b) {
            continue;
        }
        for (i, b) in f.iter().enumerate() {
            counts[i] += usize::from(*b);
        }
        println!(
            "abl\t{id:x}\t{name}\tmove={}\tgrounded={}\tstun={}\tsilence={}\tmodal={}\tcast={:?}\tchannel={:?}\tcd={:?}",
            a.can_cast_while_moving,
            a.requires_grounded_caster,
            a.useable_while_stunned,
            a.useable_while_silenced,
            modal.map(|m| m.to_string()).unwrap_or_default(),
            a.casting_seconds,
            a.channeling_seconds,
            a.cooldown_seconds,
        );
    }
    println!(
        "# counts move={} grounded={} stun={} silence={} modal={}",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    for (id, (name, duration, lines)) in &found.effects {
        println!(
            "eff\t{id:x}\t{name}\tduration={duration:?}\tnamed_by={:?}",
            named_by.get(id).cloned().unwrap_or_default()
        );
        for l in lines {
            println!("  {l}");
        }
    }
}

fn visit(node: &fmt_swtor::gom::Node, found: &mut Found) {
    if let Ok(words) = std::env::var("PROBE_NAMES") {
        let lower = node.name.to_ascii_lowercase();
        if words.split(',').any(|w| lower.contains(w)) {
            println!("node\t{:x}\t{}", node.id, node.name);
            if std::env::var_os("PROBE_FIELDS").is_some()
                && let Ok(f) = node.decode()
            {
                println!("{:?}", f.fields);
            }
        }
        return;
    }
    if node.kind() != "abl" {
        return;
    }
    let Ok(fields) = node.decode() else {
        return;
    };
    let numbers = known::Ability::from_fields(&fields);
    let modal = modal_group(&fields);
    let record = effect::record(&fields.fields);
    let mut lines = vec![];
    for (s, action) in record.actions() {
        let lockout = action
            .ints
            .iter()
            .any(|(k, _)| *k == PARAM_LOCK_OUT_PLAYER_ABILITIES)
            || action.flags.contains(&PARAM_LOCK_OUT_PLAYER_ABILITIES)
            || action
                .floats
                .iter()
                .any(|(k, _)| *k == PARAM_LOCK_OUT_PLAYER_ABILITIES);
        if action.kind == ACTION_SILENCE || lockout {
            lines.push(format!(
                "action {} triggers={:?} conds={:?} ints={:?} floats={:?} flags={:?} strings={:?} tags={:?}",
                action.kind, s.triggers, s.conditions, action.ints, action.floats, action.flags,
                action.strings, action.tags
            ));
        }
    }
    if !lines.is_empty() {
        found
            .effects
            .insert(node.id, (node.name.to_string(), record.duration_ms, lines));
    }
    found
        .abilities
        .insert(node.id, (node.name.to_string(), numbers, modal));
}

fn modal_group(fields: &Fields) -> Option<i64> {
    fields
        .fields
        .iter()
        .find(|f| f.id == MODAL_GROUP)
        .and_then(|f| match f.value {
            Value::Int(v) | Value::Enum(v) => Some(v),
            _ => None,
        })
}

fn gom_paths(install: &Install) -> Vec<String> {
    let mut pinf = None;
    let mut pbck = None;
    for (hash, layer) in install.iter() {
        let name = install
            .archive_path(layer.archive)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with("swtor_main_global") {
            continue;
        }
        match install.read_hash_prefix(*hash, 4) {
            Some(Ok(prefix)) if prefix.starts_with(pack::PINF_MAGIC) => pinf = Some(*hash),
            Some(Ok(prefix)) if prefix.starts_with(pack::PBCK_MAGIC) => pbck = Some(*hash),
            _ => {}
        }
    }
    let (Some(pinf), Some(pbck)) = (pinf, pbck) else {
        eprintln!("the install has no object index");
        std::process::exit(1);
    };
    let objects_bytes = install
        .read_hash(pinf)
        .and_then(Result::ok)
        .expect("object index");
    let buckets_bytes = install
        .read_hash(pbck)
        .and_then(Result::ok)
        .expect("bucket index");
    let objects = pack::objects(&objects_bytes).expect("objects");
    let buckets = pack::buckets(&buckets_bytes).expect("buckets");
    let mut paths: Vec<String> = buckets.iter().map(|b| pack::bucket_path(b)).collect();
    paths.extend(
        objects
            .iter()
            .filter(|o| o.is_prototype())
            .map(|o| pack::prototype_path(o.id)),
    );
    paths
}
