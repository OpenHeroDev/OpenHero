//! The parts in `data/saber-parts` can all be used.

use saber_parts::Kind;
use saber_parts::catalog::Catalog;

#[test]
fn the_bundled_parts_load_and_fit() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/saber-parts");
    let catalog = Catalog::read([folder]);
    assert_eq!(catalog.problems, Vec::<String>::new());
    for (kind, least) in [
        (Kind::Emitter, 29),
        (Kind::Shroud, 27),
        (Kind::Pommel, 23),
        (Kind::Connector, 5),
    ] {
        assert!(catalog.of_kind(kind).count() >= least, "{kind:?}");
    }
    for part in catalog.parts() {
        if let Err(e) = catalog.load(&part.id) {
            panic!("{e}");
        }
    }
    for part in catalog.of_kind(Kind::Emitter) {
        // Prongs and claws are up to 6 cm long, and every opening is well
        // above the part's own joint.
        let past = part.header.length - part.blade;
        assert!((0.0019..0.06).contains(&past), "{}: {past}", part.id);
        assert!(part.blade > 0.05, "{}: {}", part.id, part.blade);
    }
    // One with a plain rim, and those with the longest prongs, in millimetres.
    for (id, blade) in [
        ("basic_emitter", 79.3),
        ("bane_emitter", 60.2),
        ("fear_emitter", 53.2),
        ("survivor_emitter", 79.2),
        ("wraith_emitter", 78.9),
    ] {
        let found = catalog.get(id).expect(id).blade * 1000.0;
        assert!((found - blade).abs() < 0.5, "{id}: {found} mm");
    }
    for seed in 0..500 {
        for double in [false, true] {
            let hilt = catalog.random(seed, double).expect("enough parts");
            catalog.layout(&hilt).expect("a hilt that fits");
        }
    }
}
