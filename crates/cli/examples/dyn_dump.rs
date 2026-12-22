//! Dumps the `plc.` record and its `dyn.` record for each placeable spawner
//! whose visuals name a filter, to read a placeable's states and motion.
//!
//! cargo run --release -p cli --example dyn_dump -- <area id> <filter>

use fmt_swtor::gom::fields::{Field, Fields, Value};
use swtor_world::catalog::{InstallSource, PrototypeSource, spawned_records_from};
use swtor_world::spawners::SpawnerKind;

const PLC_MODEL: u64 = 0x4000_0000_28cf_6280;

fn show(v: &Value, depth: usize) -> String {
    let pad = "  ".repeat(depth);
    match v {
        Value::Object(fields) => {
            let inner: Vec<String> = fields
                .iter()
                .map(|f| format!("{pad}  {:#x} = {}", f.id, show(&f.value, depth + 1)))
                .collect();
            format!("{{\n{}\n{pad}}}", inner.join("\n"))
        }
        Value::List(items) => {
            let inner: Vec<String> = items
                .iter()
                .map(|i| format!("{pad}  - {}", show(i, depth + 1)))
                .collect();
            format!("[\n{}\n{pad}]", inner.join("\n"))
        }
        Value::Map(items) => {
            let inner: Vec<String> = items
                .iter()
                .map(|(k, v)| format!("{pad}  {} => {}", show(k, depth + 1), show(v, depth + 1)))
                .collect();
            format!("map[\n{}\n{pad}]", inner.join("\n"))
        }
        other => format!("{other:?}"),
    }
}

fn dump(name: &str, f: &Fields) {
    println!("=== {name}");
    for Field { id, value, .. } in &f.fields {
        println!("{id:#x} = {}", show(value, 0));
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (id, filter) = (&a[0], a[1].to_ascii_lowercase());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let source = InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let spawners = swtor_world::spawners::area_spawners(&install, id).expect("spawners");
    for s in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let Ok(records) = spawned_records_from(&source, s) else {
            continue;
        };
        let Some((rec_name, rec)) = records.first() else {
            continue;
        };
        let Ok(visuals) = swtor_story::placeables::placeable_visuals(&source, rec) else {
            continue;
        };
        if !visuals
            .iter()
            .any(|v| v.path.to_ascii_lowercase().contains(&filter))
        {
            continue;
        }
        println!("spawner {} at {:?}", s.name, s.position);
        dump(rec_name, rec);
        let model = rec
            .fields
            .iter()
            .find(|f| f.id == PLC_MODEL)
            .and_then(|f| match &f.value {
                Value::Str(t) => Some(t.clone()),
                _ => None,
            });
        if let Some(m) = model.filter(|m| m.starts_with("dyn."))
            && let Ok(d) = source.fields_by_name(&m)
        {
            dump(&m, &d);
        }
    }
}
