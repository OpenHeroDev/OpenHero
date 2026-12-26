//! `tor saber`: the lightsaber parts there are, and a quick way to give a
//! character a built saber.

use std::path::Path;

use saber_parts::Kind;
use saber_parts::catalog::{self, Catalog};
use saber_parts::design::Design;
use swtor_story::save::{atomic_write_str, char_dir, saber_path};

pub fn run(args: &[String]) -> Result<String, String> {
    let addons = tor_vfs::overrides::default_dir().ok_or("there is no override folder here")?;
    let profile = tor_vfs::profile::default_path().ok_or("there is no settings folder here")?;
    let settings = input::settings_dir().ok_or("there is no settings folder here")?;
    let (profile, _) = tor_vfs::profile::Profile::load(&profile);
    let on = tor_vfs::package::scan(&addons, &profile).packages;
    let catalog = Catalog::read(catalog::folders(on.iter().map(|p| &p.dir)));
    let clock = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    run_in(&catalog, &settings, args, clock)
}

fn run_in(
    catalog: &Catalog,
    settings: &Path,
    args: &[String],
    mut seed: u64,
) -> Result<String, String> {
    let mut double = false;
    let mut words = Vec::new();
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        match arg {
            "--double" => double = true,
            "--seed" => {
                let n = rest.next().and_then(|n| n.parse().ok());
                seed = n.ok_or("--seed needs a whole number")?;
            }
            _ => words.push(arg),
        }
    }
    match words.as_slice() {
        [] => Ok(list(catalog)),
        ["random", who] => {
            let path = character(settings, who)?;
            let hilt = catalog
                .random(seed, double)
                .ok_or("no addon that is on supplies enough parts to build a saber")?;
            let mut out = format!("{who} now carries (seed {seed}):\n");
            for piece in hilt.pieces.iter().rev() {
                let name = catalog.get(&piece.part).map_or("", |p| &p.name);
                let turned = if piece.turned { ", turned over" } else { "" };
                out += &format!("  {name}: {} and {}{turned}\n", piece.main, piece.accent);
            }
            // One hilt for each hand: a character with one saber uses the first.
            let design = Design {
                off_hand: (!double).then(|| hilt.clone()),
                main_hand: Some(hilt),
            };
            atomic_write_str(&path, &design.to_text())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            out += if double {
                "It is drawn when they have a double-bladed lightsaber equipped.\n"
            } else {
                "It is drawn when they have a lightsaber equipped.\n"
            };
            Ok(out)
        }
        ["off", who] => {
            let path = character(settings, who)?;
            match std::fs::remove_file(&path) {
                Ok(()) => Ok(format!("{who} carries the game's own saber again\n")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Ok(format!("{who} has built no saber\n"))
                }
                Err(e) => Err(format!("{}: {e}", path.display())),
            }
        }
        _ => Err(
            "usage: tor saber [random <character> [--double] [--seed n] | off <character>]".into(),
        ),
    }
}

/// The design file of a character who has a save folder.
fn character(settings: &Path, who: &str) -> Result<std::path::PathBuf, String> {
    let saves = settings.join("saves");
    let mut there: Vec<String> = std::fs::read_dir(&saves)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    there.sort();
    if there.iter().any(|id| id == who) && char_dir(settings, who).is_dir() {
        return Ok(saber_path(settings, who));
    }
    Err(if there.is_empty() {
        format!("there are no saved characters in {}", saves.display())
    } else {
        format!("no character {who}; there are: {}", there.join(", "))
    })
}

fn list(catalog: &Catalog) -> String {
    let mut out = String::new();
    for problem in &catalog.problems {
        out += &format!("notice: {problem}\n");
    }
    if !catalog.has_parts() {
        out += "there are no lightsaber parts: the data/saber-parts folder is missing\n";
        return out;
    }
    for kind in Kind::ALL {
        for part in catalog.of_kind(kind) {
            let millimetres = part.header.length * 1000.0;
            let author = part.credit.author.as_deref();
            let author = author.map(|a| format!("  by {a}")).unwrap_or_default();
            let license = part.credit.license.as_deref();
            let license = license.map(|l| format!(", {l}")).unwrap_or_default();
            out += &format!(
                "{:<9}  {:<24}  {millimetres:>4.0} mm{author}{license}\n",
                kind.name(),
                part.id
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_is_given_a_random_saber_and_can_put_it_down() {
        let root = std::env::temp_dir().join(format!("tor_saber_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let parts = root.join(catalog::FOLDER);
        std::fs::create_dir_all(&parts).unwrap();
        std::fs::create_dir_all(char_dir(&root, "7")).unwrap();
        for kind in ["emitter", "shroud", "pommel"] {
            let bytes = saber_parts::glb::sample(kind, 0.1);
            std::fs::write(parts.join(format!("my_{kind}.glb")), bytes).unwrap();
        }
        std::fs::write(parts.join("parts.txt"), "author A Maker\n").unwrap();
        let catalog = Catalog::read([&parts]);
        let run = |args: &str| {
            let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
            run_in(&catalog, &root, &args, 3)
        };
        assert!(run("").unwrap().contains("my_shroud"));
        assert!(run("").unwrap().contains("by A Maker"));
        assert_eq!(run("random 8").unwrap_err(), "no character 8; there are: 7");
        assert!(run("random 7").unwrap().contains("My Emitter"));
        let saved = std::fs::read_to_string(saber_path(&root, "7")).unwrap();
        let design = Design::parse(&saved).unwrap();
        assert!(design.main_hand.is_some() && design.off_hand.is_some());
        run("random 7 --double --seed 9").unwrap();
        let saved = std::fs::read_to_string(saber_path(&root, "7")).unwrap();
        let hilt = Design::parse(&saved).unwrap().main_hand.unwrap();
        assert_eq!(catalog.layout(&hilt).unwrap().blades.len(), 2);
        run("off 7").unwrap();
        assert!(!saber_path(&root, "7").exists());
        assert_eq!(run("off 7").unwrap(), "7 has built no saber\n");
        assert!(run("polish 7").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
