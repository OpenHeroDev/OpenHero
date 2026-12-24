//! `tor water <area id>`: every water body an area's rooms place, with each
//! of its properties by the name the game gives it. No window.

use fmt_swtor::area::Prop;
use fmt_swtor::wtr;
use tor_vfs::Install;

pub fn show(install: &Install, id: &str) {
    let parsed = match swtor_world::areas::ParsedArea::read(install, id) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let assets: Vec<u64> = parsed
        .area
        .assets
        .iter()
        .filter(|(_, p)| p.to_ascii_lowercase().ends_with(".wtr"))
        .map(|(id, _)| *id)
        .collect();
    let mut bodies = 0;
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for inst in instances.iter().filter(|i| assets.contains(&i.asset)) {
            bodies += 1;
            println!("{room}: water {:#x}", inst.id);
            for (prop, value) in &inst.props {
                let name = wtr::name(*prop).unwrap_or("?");
                println!("  {prop:#010x} {name:<24} {}", value_text(value));
            }
        }
    }
    println!("{bodies} water bodies");
}

fn value_text(value: &Prop) -> String {
    match value {
        Prop::Word(b) => {
            let f = f32::from_le_bytes(*b);
            format!(
                "{f} (bytes {:02x}{:02x}{:02x}{:02x})",
                b[0], b[1], b[2], b[3]
            )
        }
        Prop::Str(s) if s.len() > 48 => format!("text of {} characters", s.len()),
        other => format!("{other:?}"),
    }
}
