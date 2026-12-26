//! The parts in this repository's own addon can all be used.

use saber_parts::Kind;
use saber_parts::catalog::Catalog;

#[test]
fn the_bundled_parts_load_and_fit() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../addons/saber-hilts/saber-parts"
    );
    let catalog = Catalog::read([folder]);
    assert_eq!(catalog.problems, Vec::<String>::new());
    for (kind, least) in [
        (Kind::Emitter, 20),
        (Kind::Shroud, 20),
        (Kind::Pommel, 15),
        (Kind::Core, 1),
        (Kind::Connector, 1),
    ] {
        assert!(catalog.of_kind(kind).count() >= least, "{kind:?}");
    }
    for part in catalog.parts() {
        if let Err(e) = catalog.load(&part.id) {
            panic!("{e}");
        }
    }
    for seed in 0..500 {
        for double in [false, true] {
            let hilt = catalog.random(seed, double).expect("enough parts");
            catalog.layout(&hilt).expect("a hilt that fits");
        }
    }
}
