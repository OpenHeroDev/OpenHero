//! `OPENHERO_WARDROBE_CENSUS=1` with an install: what the wardrobe scan finds.

use swtor_world::wardrobe::{SLOTS, Wardrobe, hues};

#[test]
fn census_of_the_install() {
    if std::env::var_os("OPENHERO_WARDROBE_CENSUS").is_none() {
        return;
    }
    let root = std::path::PathBuf::from(std::env::var("OPENHERO_GAME_DIR").unwrap());
    let install = tor_vfs::Install::open(&root).unwrap();
    let started = std::time::Instant::now();
    let w = Wardrobe::scan(&install);
    println!("scan: {:.1} s", started.elapsed().as_secs_f64());
    let text = w.to_text();
    let started = std::time::Instant::now();
    assert_eq!(Wardrobe::from_text(&text).as_ref(), Some(&w));
    println!(
        "stored: {:.1} MB, read back in {} ms",
        text.len() as f64 / 1e6,
        started.elapsed().as_millis()
    );
    for (at, slot) in SLOTS.iter().enumerate() {
        let of: Vec<_> = w.styles.iter().filter(|s| s.fits(at)).collect();
        let classed = of.iter().filter(|s| s.source_for(None).is_none()).count();
        println!(
            "{slot:?}: {} styles, {classed} not offered without a class",
            of.len()
        );
        for s in of.iter().step_by(of.len() / 4 + 1) {
            let from = &s.sources[0];
            println!(
                "  {} | {} | {} | {}",
                s.key, from.name, from.record, from.icon
            );
        }
    }
    println!("{} records left out", w.left_out);
    let hues = hues(&install);
    println!(
        "{} hues, largest id {:?}",
        hues.len(),
        hues.iter().map(|h| h.id).max()
    );
    assert!(hues.iter().all(|h| h.id < 0x8000_0000));
}
