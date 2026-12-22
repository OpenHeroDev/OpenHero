//! Prints the clip a body type's folder gives each role, in every stance, so
//! a change to the role names can be checked before and after.
//!
//! Usage: `clipset_dump <weapon token> <body type> [<body type> ...]`, where
//! the weapon token is one of saber, rifle, pistol, unarmed and so on.
use swtor_world::clipset::{Stance, Weapon};
use swtor_physics::driver::Sets;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("install");
    let mut args = std::env::args().skip(1);
    let token = args.next().unwrap_or_else(|| "unarmed".into());
    let weapon = Weapon::ALL
        .into_iter()
        .find(|w| w.token() == token)
        .expect("weapon");
    let dictionary = swtor_world::clips::game_clip_names(&install);
    for body in args {
        let mut clips = std::collections::BTreeSet::new();
        let folder = swtor_world::clips::body_folder(&install, &body);
        let short = folder
            .as_deref()
            .map(|f| f.trim_start_matches("/resources/anim/").to_string())
            .unwrap_or_else(|| format!("humanoid/{body}"));
        clips.extend(swtor_world::clipset::folder_clips(&dictionary, &short));
        if let Some(f) = &folder {
            clips.extend(swtor_world::clips::library_clip_names(&install, f));
        }
        let sets = Sets::from_clips(&clips, weapon);
        println!("== {body} ({short}, {} clips)", clips.len());
        for (name, stance) in [
            ("normal", Stance::Normal),
            ("ready", Stance::Ready(weapon)),
            ("combat", Stance::Combat(weapon)),
        ] {
            for role in swtor_world::clipset::Role::ALL {
                if let Some(c) = sets.clip(stance, role) {
                    println!("{name}\t{role:?}\t{c}");
                }
            }
        }
        println!("deaths\t{}", sets.deaths.join(" "));
        println!("creature\t{}", sets_creature(&sets));
    }
}

fn sets_creature(sets: &Sets) -> String {
    sets.creature.to_string()
}
