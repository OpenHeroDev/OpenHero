//! Counts every static dynamic-data key and value that appearance scripts
//! (`epp.` records) pass to their effects, with no cap on the list.
//!
//! cargo run --release -p cli --example epp_params_census [-- <key filter>]

use std::collections::BTreeMap;

use fmt_swtor::gom::fields::Field;
use fmt_swtor::gom::{bucket, epp, pack, prototype};

fn main() {
    let filter = std::env::args().nth(1).map(|s| s.to_ascii_uppercase());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let mut pairs: BTreeMap<(String, String), (usize, String)> = BTreeMap::new();
    let mut implicit: BTreeMap<String, usize> = BTreeMap::new();
    let mut scanned = 0usize;
    let mut visit = |name: &str, fields: &[Field]| {
        scanned += 1;
        let s = epp::read(fields);
        for e in &s.effects {
            for (k, v) in &e.params {
                if k.starts_with('@') {
                    continue;
                }
                let entry = pairs
                    .entry((k.clone(), v.clone()))
                    .or_insert((0, format!("{name} -> {}", e.fx)));
                entry.0 += 1;
            }
            for (k, var) in &e.implicit_bindings {
                *implicit.entry(format!("{k} = {var:?}")).or_default() += 1;
            }
        }
    };
    let (mut pinf, mut pbck) = (None, None);
    for (h, l) in install.iter() {
        let archive = install
            .archive_path(l.archive)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !archive.starts_with("swtor_main_global") {
            continue;
        }
        match install.read_hash_prefix(*h, 4) {
            Some(Ok(p)) if p.starts_with(b"PINF") => pinf = Some(*h),
            Some(Ok(p)) if p.starts_with(b"PBCK") => pbck = Some(*h),
            _ => {}
        }
    }
    let objects = pack::objects(&install.read_hash(pinf.expect("PINF")).unwrap().unwrap()).unwrap();
    let buckets = pack::buckets(&install.read_hash(pbck.expect("PBCK")).unwrap().unwrap()).unwrap();
    for name in &buckets {
        if let Some(Ok(bytes)) = install.read(&pack::bucket_path(name)) {
            for node in bucket::read(&bytes).unwrap_or_default() {
                if node.name.starts_with("epp.")
                    && let Ok(decoded) = node.decode()
                {
                    visit(node.name, &decoded.fields);
                }
            }
        }
    }
    for o in objects.iter().filter(|o| o.is_prototype()) {
        if let Some(Ok(bytes)) = install.read(&pack::prototype_path(o.id))
            && let Ok(node) = prototype::read(&bytes)
            && node.name.starts_with("epp.")
            && let Ok(decoded) = node.decode()
        {
            visit(node.name, &decoded.fields);
        }
    }
    println!("{scanned} epp records scanned");
    println!(
        "\n== Static condition keys (key does not start with @): count, key = value, first use"
    );
    for ((k, v), (n, first)) in &pairs {
        if filter
            .as_ref()
            .is_some_and(|f| !k.to_ascii_uppercase().contains(f))
        {
            continue;
        }
        println!("{n:6}  {k} = {v:?}   [{first}]");
    }
    println!("\n== Implicit bindings: count, name = variable");
    for (k, n) in &implicit {
        println!("{n:6}  {k}");
    }
}
