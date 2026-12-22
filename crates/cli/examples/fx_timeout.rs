//! Each named effect's master timeout and node count, as a cutscene's
//! `Play VFX` would resolve it.
//!
//! cargo run --release -p cli --example fx_timeout -- <fx path> ...

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    for fx in std::env::args().skip(1) {
        match swtor_combat_data::fx::resolve(&install, &fx, false) {
            Some(spec) => println!(
                "{fx}: master {:?} timeout {:.2} s, {} emitters",
                spec.master_name,
                spec.master_timeout,
                spec.emitters.len()
            ),
            None => println!("{fx}: not resolved"),
        }
    }
}
