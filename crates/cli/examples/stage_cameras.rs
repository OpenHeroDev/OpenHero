//! A stage's camera marks: name, field of view, depth of field and where each
//! sits, in the stage's own units. Its automatic cameras follow, each with the
//! two marks and the template it names.
//!
//! cargo run --release -p cli --example stage_cameras -- <stg name> [...]

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    for name in std::env::args().skip(1) {
        let Some((fqn, stage)) = catalog.stage(&install, &name) else {
            println!("{name}: not found");
            continue;
        };
        println!("{fqn}:");
        for m in stage.cameras() {
            println!(
                "  {} fov {:?} dof {:?} at {:?} shot {:?}",
                m.name, m.field_of_view, m.depth_of_field, m.position, m.shot_type
            );
        }
        for a in &stage.auto_cameras {
            println!(
                "  {} of {} with {}: {}",
                a.name, a.subject, a.other, a.template
            );
        }
    }
}
