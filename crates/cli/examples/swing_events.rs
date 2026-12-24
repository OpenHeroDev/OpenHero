//! The weapon swing events a folder's clips fire: for each group of clips
//! (a name without its last number), how many clips swing with the right hand,
//! with the left, or not at all.
//!
//! cargo run --release -p cli --example swing_events -- [folder] [text in the name] [each]

use fmt_swtor::aam;
use std::collections::BTreeMap;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().unwrap_or_else(|| "humanoid/bmanew".into());
    let text = args.next().unwrap_or_else(|| "saber".into());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let path = format!("/resources/anim/{folder}/anim_library.mph");
    let bytes = install.read(&path).expect(&path).expect("read");
    let network = fmt_swtor::mph::read(&bytes).expect("network");
    let mut groups: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    for clip in network.clips.iter().filter(|c| c.name.contains(&text)) {
        let group = if std::env::args().nth(3).is_some() {
            clip.name.as_str()
        } else {
            clip.name.trim_end_matches(|c: char| c.is_ascii_digit())
        };
        let n = groups.entry(group.to_string()).or_default();
        let has = |ids: [u32; 2]| clip.events.iter().any(|e| ids.contains(&e.id));
        let right = has([
            aam::RIGHT_WEAPON_SWING_START,
            aam::RIGHT_WEAPON_SLOW_SWING_START,
        ]);
        let left = has([
            aam::LEFT_WEAPON_SWING_START,
            aam::LEFT_WEAPON_SLOW_SWING_START,
        ]);
        n[0] += 1;
        n[1] += usize::from(right);
        n[2] += usize::from(left);
        n[3] += usize::from(!right && !left);
    }
    println!("clips\tright\tleft\tneither\tgroup");
    for (g, [n, r, l, none]) in groups {
        println!("{n}\t{r}\t{l}\t{none}\t{g}");
    }
}
