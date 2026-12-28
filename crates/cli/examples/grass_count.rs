//! How many grass blades each billboard kind scatters over an area at full
//! density, how tall they are, and whether each kind's texture reads.
//!
//! cargo run --release -p cli --example grass_count -- <area id>

fn main() {
    let id = std::env::args()
        .nth(1)
        .expect("usage: grass_count <area id>");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let parsed = swtor_world::areas::ParsedArea::read(&install, &id).expect("area");
    let kinds = swtor_world::detail::area_billboards(&install, &parsed.area_bytes);
    let (_, tiles, _) = swtor_world::terrain::area_tiles_from(&parsed).expect("tiles");
    let started = std::time::Instant::now();
    let mut total = 0usize;
    for k in &kinds {
        let tex = k
            .diffuse
            .as_deref()
            .map(|p| install.read(p).is_some_and(|r| r.is_ok()));
        let (mut n, mut hmin, mut hmax, mut hsum) = (0usize, f32::MAX, 0f32, 0f64);
        for t in &tiles {
            for b in swtor_world::detail::scatter(t, k, 0..64, 0..64, 1.0) {
                n += 1;
                hmin = hmin.min(b.height);
                hmax = hmax.max(b.height);
                hsum += f64::from(b.height);
            }
        }
        total += n;
        println!(
            "{:3} {:<32} cells {:?} density {:2}: {n:8} blades, height {:.2}..{:.2} m (mean {:.2}); texture {:?} {}",
            k.id,
            k.name,
            k.cells,
            k.placement.density,
            hmin,
            hmax,
            hsum / n.max(1) as f64,
            tex,
            k.diffuse.as_deref().unwrap_or("-")
        );
    }
    println!(
        "{total} blades over {} tiles in {:.0} ms",
        tiles.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
}
