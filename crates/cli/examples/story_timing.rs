//! How long each part of a class story's start read takes: the catalog,
//! the missions, the intro, and the area's spawners.
//!
//! cargo run --release -p cli --example story_timing -- <class>

fn main() {
    let class = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "bounty_hunter".into());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let t = std::time::Instant::now();
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    println!("catalog {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let n = catalog.records_starting_with(&install, "qst.").len();
    println!("qst records walk ({n}) {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let n = catalog.records_starting_with(&install, "cnv.").len();
    println!("cnv records walk ({n}) {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
    println!("missions {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let mut found = 0;
    for m in missions.iter().take(200) {
        for step in &m.steps {
            for task in &step.tasks {
                for r in task.kills.iter().chain(&task.talks) {
                    found += catalog.name_by_id(&install, *r).is_some() as usize;
                }
            }
        }
    }
    println!(
        "name_by_id over 200 missions ({found} names) {:?}",
        t.elapsed()
    );
    let t = std::time::Instant::now();
    let start =
        swtor_story::story::class_start(&install, &catalog, &missions, &class).expect("start");
    println!("class_start {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let area = start.area.map(|a| a.to_string()).unwrap_or_default();
    let n = swtor_world::spawners::area_spawners(&install, &area)
        .map(|s| s.len())
        .unwrap_or(0);
    println!("spawners ({n}) {:?}", t.elapsed());
}
