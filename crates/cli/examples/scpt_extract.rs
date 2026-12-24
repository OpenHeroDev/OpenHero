//! Writes compiled client scripts (`SCPT`) from the install to a folder, for
//! inspection with the private notes' tools. Never commit what it writes.
//!
//! cargo run --release -p cli --example scpt_extract -- <id list file> <out dir>
//!
//! The id list file holds one decimal script id at the start of each line.

fn main() {
    let list = std::env::args().nth(1).expect("id list file");
    let out = std::env::args().nth(2).expect("out dir");
    std::fs::create_dir_all(&out).expect("out dir");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (mut ok, mut missing) = (0usize, 0usize);
    for line in std::fs::read_to_string(list).expect("read list").lines() {
        let Some(id) = line
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        match install.read(&format!("/resources/systemgenerated/compilednative/{id}")) {
            Some(Ok(bytes)) => {
                std::fs::write(format!("{out}/{id:016x}.scpt"), bytes).expect("write");
                ok += 1;
            }
            _ => missing += 1,
        }
    }
    println!("{ok} written, {missing} missing");
}
