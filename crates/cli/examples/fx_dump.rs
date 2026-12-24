//! Writes every named `.prt` and `.fxspec` file in the install to a folder as
//! UTF-8 text, so the FX audit can scan them without opening the archives.
//!
//! Usage:
//!   OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example fx_dump -- <out_dir>

use std::path::PathBuf;

use tor_vfs::Install;

fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xff, 0xfe])
        || (bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0)
    {
        let body = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).ok()
    } else {
        let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        std::str::from_utf8(utf8).ok().map(str::to_string)
    }
}

fn main() {
    let out_dir = PathBuf::from(std::env::args().nth(1).expect("out_dir"));
    let game_dir = PathBuf::from(std::env::var("OPENHERO_GAME_DIR").unwrap_or_else(|_| {
        "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic"
            .to_string()
    }));
    let (mut prt, mut fxspec) = (0usize, 0usize);
    std::fs::create_dir_all(out_dir.join("prt")).expect("create dir");
    std::fs::create_dir_all(out_dir.join("fxspec")).expect("create dir");
    let mut tors: Vec<PathBuf> = std::fs::read_dir(game_dir.join("Assets"))
        .expect("Assets folder")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tor"))
        .collect();
    tors.sort();
    for tor in &tors {
        let Ok(data) = std::fs::read(tor) else {
            continue;
        };
        let Ok(entries) = tor_vfs::myp::entries(&data) else {
            continue;
        };
        for entry in &entries {
            if entry.size > 8_000_000 {
                continue;
            }
            let Ok(raw) = tor_vfs::myp::read(&data, entry) else {
                continue;
            };
            if raw.len() < 8 || &raw[..4] == b"DDS " {
                continue;
            }
            let Some(text) = decode_text(&raw) else {
                continue;
            };
            let t = text.trim_start_matches('\u{feff}').trim_start();
            let sub = if t.starts_with("<nodeWClasses>") && t.contains("_FxSpec") {
                fxspec += 1;
                "fxspec"
            } else if t.starts_with('!')
                && !t.contains("Character Specification for")
                && t.contains("[SETTINGS]")
            {
                prt += 1;
                "prt"
            } else {
                continue;
            };
            let ext = if sub == "prt" { "prt" } else { "fxspec" };
            std::fs::write(
                out_dir.join(sub).join(format!("{:016x}.{ext}", entry.hash)),
                t,
            )
            .expect("write");
        }
    }
    let _ = Install::find;
    eprintln!("{prt} particle files and {fxspec} FX spec files written");
}
