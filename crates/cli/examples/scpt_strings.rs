//! Searches the string tables of every compiled client script (`SCPT`) for
//! the given words and prints the scripts that contain them.
//!
//! cargo run --release -p cli --example scpt_strings -- <id list file> <word> [...]
//!
//! The id list file holds one decimal script id at the start of each line.
//! Scripts live at `/resources/systemgenerated/compilednative/<decimal id>`.

fn main() {
    let list = std::env::args().nth(1).expect("id list file");
    let words: Vec<String> = std::env::args().skip(2).collect();
    let ids: Vec<u64> = std::fs::read_to_string(list)
        .expect("read id list")
        .lines()
        .filter_map(|l| l.split_whitespace().next()?.parse().ok())
        .collect();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let mut scripts = 0usize;
    for id in ids {
        let path = format!("/resources/systemgenerated/compilednative/{id}");
        let Some(Ok(bytes)) = install.read(&path) else {
            continue;
        };
        let Ok(dec) = fmt_swtor::scpt::decode(&bytes) else {
            continue;
        };
        scripts += 1;
        let hits: Vec<&String> = dec
            .strings
            .iter()
            .filter(|s| words.iter().any(|w| s.contains(w.as_str())))
            .collect();
        if !hits.is_empty() {
            println!(
                "0x{:016x} ({} strings): {:?}",
                dec.script_id,
                dec.strings.len(),
                hits
            );
        }
    }
    eprintln!("{scripts} scripts decoded");
}
