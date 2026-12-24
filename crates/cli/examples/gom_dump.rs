//! Dumps one game object's fields by name, nested values indented.
//!
//! cargo run --release -p cli --example gom_dump -- <name>

use fmt_swtor::gom::fields::Value;

fn show(v: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    match v {
        Value::Object(fields) => {
            out.push_str("{\n");
            for f in fields {
                out.push_str(&format!("{pad}  {:#x} = ", f.id));
                show(&f.value, depth + 1, out);
                out.push('\n');
            }
            out.push_str(&format!("{pad}}}"));
        }
        Value::List(items) => {
            out.push_str("[\n");
            for i in items {
                out.push_str(&format!("{pad}  - "));
                show(i, depth + 1, out);
                out.push('\n');
            }
            out.push_str(&format!("{pad}]"));
        }
        Value::Map(items) => {
            out.push_str("map[\n");
            for (k, v) in items {
                out.push_str(&format!("{pad}  "));
                show(k, depth + 1, out);
                out.push_str(" => ");
                show(v, depth + 1, out);
                out.push('\n');
            }
            out.push_str(&format!("{pad}]"));
        }
        other => out.push_str(&format!("{other:?}")),
    }
}

fn main() {
    let name = std::env::args().nth(1).expect("usage: gom_dump <name>");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    // A name, or a record id in hex (`0x…`).
    let fields = match name
        .strip_prefix("0x")
        .and_then(|h| u64::from_str_radix(h, 16).ok())
    {
        Some(id) => {
            let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
            {
                let (n, f) = catalog.fields_and_name_by_id(&install, id).expect("record");
                eprintln!("record {n}");
                f
            }
        }
        None => catalog.fields_by_name(&install, &name).expect("record"),
    };
    let mut out = String::new();
    for f in &fields.fields {
        out.push_str(&format!("{:#x} = ", f.id));
        show(&f.value, 0, &mut out);
        out.push('\n');
    }
    print!("{out}");
}
