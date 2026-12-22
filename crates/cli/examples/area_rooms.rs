//! An area's rooms and the stages placed in each, by its folder id
//! (`livecontent/systemgenerated/3758002374` for the front end).
//!
//! cargo run --release -p cli --example area_rooms -- <area id>

fn main() {
    let id = std::env::args()
        .nth(1)
        .expect("usage: area_rooms <area id>");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let base = swtor_world::areas::area_folder(&id);
    let area = fmt_swtor::area::read_area(
        &install
            .read(&format!("{base}/area.dat"))
            .expect("area")
            .expect("read"),
    )
    .expect("area.dat");
    let stages = swtor_story::cutscene::area_stages(&install, &id).unwrap_or_default();
    for room in &area.rooms {
        let here: Vec<String> = stages
            .iter()
            .filter(|s| s.room.eq_ignore_ascii_case(room))
            .map(|s| format!("{} at {:?}", s.fqn, s.position.map(|v| v.round())))
            .collect();
        println!(
            "{room}: {}",
            if here.is_empty() {
                "-".to_string()
            } else {
                here.join("; ")
            }
        );
    }
}
