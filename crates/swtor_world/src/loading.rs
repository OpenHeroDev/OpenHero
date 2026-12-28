//! The game's loading screens: which picture an area loads behind.
//!
//! The game object `loadingAreaLoadScreenPrototype` maps region keys to a
//! picture name (`tython_overlay`, `tython_flashpoint_overlay`, ...); the
//! interface movie `bwaui_loading_screen` draws `img://gfx/loadingscreen/
//! <name>.dds` at 1600 x 692 on its 1600 x 1200 stage. How a region key is
//! derived from an area is not known, so an area is matched to a picture by
//! the words of its own name (`story_flashpoint_tython` gives
//! `tython_flashpoint_overlay`) and of its display name.

use fmt_swtor::gom::fields::{Field, Value};

/// The game object that holds the table.
pub const SCREENS: &str = "loadingAreaLoadScreenPrototype";
/// The bucket the 2026 install keeps it in; another patch may move it, so
/// the other buckets are searched when it is not there (as the HUD does
/// for its colour table).
const SCREENS_BUCKET: &str = "/resources/systemgenerated/buckets/368.bkt";
/// The field that holds an entry's picture name.
const PICTURE_FIELD: u64 = 0x4000_002a_08f0_9982;

fn screens_object(install: &tor_vfs::Install) -> Option<fmt_swtor::gom::fields::Fields> {
    if install.has_node_overrides()
        && let Some(Ok(bytes)) = install.read_node_override(SCREENS)
        && let Ok(fields) = fmt_swtor::gom::decode_node_override(&bytes)
    {
        return Some(fields);
    }
    let find = |bytes: &[u8]| {
        let nodes = fmt_swtor::gom::bucket::read(bytes).ok()?;
        nodes.iter().find(|n| n.name == SCREENS)?.decode().ok()
    };
    if let Some(Ok(bytes)) = install.read(SCREENS_BUCKET)
        && let Some(fields) = find(&bytes)
    {
        return Some(fields);
    }
    for h in install.sweep_order() {
        if install
            .read_hash_prefix(h, 4)
            .and_then(Result::ok)
            .as_deref()
            != Some(b"PBUK")
        {
            continue;
        }
        if let Some(Ok(bytes)) = install.read_hash(h)
            && let Some(fields) = find(&bytes)
        {
            return Some(fields);
        }
    }
    None
}

/// Every picture name the loading-screen table holds, without repeats.
pub fn screen_names(install: &tor_vfs::Install) -> Vec<String> {
    let Some(fields) = screens_object(install) else {
        return vec![];
    };
    fn walk(fields: &[Field], out: &mut Vec<String>) {
        for f in fields {
            visit(&f.value, f.id, out);
        }
    }
    fn visit(value: &Value, id: u64, out: &mut Vec<String>) {
        match value {
            Value::Str(s) if id == PICTURE_FIELD && !s.trim().is_empty() => {
                out.push(s.trim().to_string())
            }
            Value::Object(inner) => walk(inner, out),
            Value::List(items) => items.iter().for_each(|v| visit(v, id, out)),
            Value::Map(entries) => entries.iter().for_each(|(_, v)| visit(v, id, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&fields.fields, &mut out);
    out.sort();
    out.dedup();
    out
}

fn words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The picture for an area whose names (its own, as `area.dat` gives it,
/// and its display name) are `names`: the table entry all of whose words
/// (bar `overlay`) the names hold, the most specific first. Faction-wide
/// pictures (`republic_overlay`) lose a tie to a planet's.
pub fn screen_for(table: &[String], names: &[&str]) -> Option<String> {
    let have: std::collections::HashSet<String> = names.iter().flat_map(|n| words(n)).collect();
    let generic = ["republic", "imp", "imperial", "rep", "blank"];
    table
        .iter()
        .filter(|name| !name.ends_with("_text"))
        .filter_map(|name| {
            let need: Vec<String> = words(name)
                .into_iter()
                .filter(|w| w != "overlay" && w != "loadscreen")
                .collect();
            if need.is_empty() || !need.iter().all(|w| have.contains(w)) {
                return None;
            }
            let specific = need
                .iter()
                .filter(|w| !generic.contains(&w.as_str()))
                .count();
            Some(((specific, need.len()), name))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(a.1)))
        .map(|(_, name)| name.clone())
}

/// The string table the loading tips' text is in, by the archive's hash
/// (its path is not known): 125 strings, ids `0x391f5_0000_0000 | n`. The
/// `loadingScreenTips` object lists the tips by `n`, each with a level range.
const TIPS_TABLE: u64 = 0xb81f_1cb6_01b1_4195;

/// A loading tip from the game's own table, chosen at random (the level
/// ranges are not applied).
pub fn random_tip(install: &tor_vfs::Install) -> Option<String> {
    let bytes = install.read_hash(TIPS_TABLE)?.ok()?;
    let entries = fmt_swtor::stb::read(&bytes).ok()?;
    let tips: Vec<&str> = entries
        .iter()
        .map(|e| e.text.trim())
        .filter(|t| t.len() > 20)
        .collect();
    if tips.is_empty() {
        return None;
    }
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize ^ d.as_secs() as usize)
        .unwrap_or(0);
    Some(tips[seed % tips.len()].to_string())
}

/// A loading picture's path in the archives.
pub fn picture_path(name: &str) -> String {
    format!(
        "/resources/gfx/loadingscreen/{}.dds",
        name.to_ascii_lowercase()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<String> {
        [
            "tython_overlay",
            "tython_flashpoint_overlay",
            "republic_overlay",
            "korriban_overlay",
            "ziost_overlay_text",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn an_area_finds_its_planet() {
        assert_eq!(
            screen_for(&table(), &["tython_blockout", "(Republic) Tython"]).as_deref(),
            Some("tython_overlay")
        );
        assert_eq!(
            screen_for(&table(), &["story_flashpoint_tython", "Assault on Tython"]).as_deref(),
            Some("tython_flashpoint_overlay")
        );
        assert_eq!(screen_for(&table(), &["spc_ps_jedi_knight"]), None);
        assert_eq!(
            screen_for(&table(), &["ziost_main"]),
            None,
            "a nameplate is not a picture"
        );
    }
}
