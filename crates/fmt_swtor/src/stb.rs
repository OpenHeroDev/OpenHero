//! String tables (`.stb`): the game's text, one table per file.
//!
//! ```text
//! u8 1 | u16 0 | u32 count
//! count × 26 bytes: u64 id | u8 | u8 | f32 | u32 length | u32 offset | u32 length again
//! the strings, UTF-8, not terminated, at their offsets
//! ```
//!
//! Checked on 23 tables from the English text archive, among them the item,
//! ability and NPC tables (437,433 entries in all):
//! every entry's two lengths agree, every string lies inside the file and
//! is valid UTF-8, and the last one ends at the file's end. Of the two
//! bytes, the first is always 65 and the second mostly 1 for a string with
//! text and 0 for an empty one (not reliably: 66,759 empty item strings
//! have 1); the float is always 1.0.
//!
//! An entry's id is in two halves: the high 32 bits name the string and
//! the low 32 bits a variant of it (0 and 1 seen). A reference from game
//! data gives the string with its low half 0 and may match no entry
//! exactly: in the item table, one checked reference has only variant 1.
//! Of the item table's 227,461 entries, all but two are variant 0 or 1.
//! [`lookup`] finds the variants. Variant 0 is a name and 1 a description:
//! the NPC table holds only variant 0 (mean 16 bytes); in the ability
//! table variant 0 averages 13 bytes and variant 1 82; the ability table
//! also has variants 256, 258 and 260 (further tooltip text, unconfirmed).
//!
//! Game data names a string as `str.<table>#<id>`; the table is the file
//! `/resources/<language>/str/<table, dots as slashes>.stb` (checked:
//! `str.itm`, `str.abl` and `str.npc` are in the English archive at those
//! paths).

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    BadMagic,
    Short { at: usize },
    Entry { index: usize, why: &'static str },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::BadMagic => write!(f, "not a string table"),
            Error::Short { at } => write!(f, "ends early at {at}"),
            Error::Entry { index, why } => write!(f, "entry {index}: {why}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry<'a> {
    pub id: u64,
    /// Two bytes and a float of unknown use, kept as read.
    pub flags: [u8; 2],
    pub value: f32,
    pub text: &'a str,
}

const HEADER: usize = 7;
const ENTRY: usize = 26;

pub fn read(file: &[u8]) -> Result<Vec<Entry<'_>>, Error> {
    read_where(file, |_| true)
}

/// The entries of `file` whose id `wanted` accepts, in table order. The
/// others are passed over unread: the ability table holds the texts of every
/// ability in the game, and a kit asks for a few dozen of them.
pub fn read_where(file: &[u8], wanted: impl Fn(u64) -> bool) -> Result<Vec<Entry<'_>>, Error> {
    if file.get(..3) != Some(&[1, 0, 0]) {
        return Err(Error::BadMagic);
    }
    let u32_at = |at: usize| {
        file.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or(Error::Short { at })
    };
    let count = u32_at(3)? as usize;
    let table_end = HEADER + count * ENTRY;
    if file.len() < table_end {
        return Err(Error::Short { at: file.len() });
    }
    let id_at = |index: usize| {
        let at = HEADER + index * ENTRY;
        u64::from_le_bytes(file[at..at + 8].try_into().unwrap())
    };
    (0..count)
        .filter(|&index| wanted(id_at(index)))
        .map(|index| {
            let at = HEADER + index * ENTRY;
            let id = id_at(index);
            let flags = [file[at + 8], file[at + 9]];
            let value = f32::from_le_bytes(file[at + 10..at + 14].try_into().unwrap());
            let (len, offset, again) = (u32_at(at + 14)?, u32_at(at + 18)?, u32_at(at + 22)?);
            if len != again {
                return Err(Error::Entry {
                    index,
                    why: "its two lengths differ",
                });
            }
            let (start, end) = (offset as usize, offset as usize + len as usize);
            if start < table_end || end > file.len() {
                return Err(Error::Entry {
                    index,
                    why: "its text lies outside the strings",
                });
            }
            let text = std::str::from_utf8(&file[start..end]).map_err(|_| Error::Entry {
                index,
                why: "its text is not UTF-8",
            })?;
            Ok(Entry {
                id,
                flags,
                value,
                text,
            })
        })
        .collect()
}

/// The entries a reference's id names: its exact entry first, then the
/// other variants (same high 32 bits), in table order.
pub fn lookup<'a, 'b>(entries: &'b [Entry<'a>], id: u64) -> Vec<&'b Entry<'a>> {
    let mut found: Vec<_> = entries.iter().filter(|e| e.id >> 32 == id >> 32).collect();
    found.sort_by_key(|e| e.id != id);
    found
}

/// Every entry carrying `id` exactly, in table order. Conversation string
/// tables store a spoken line and its short response-wheel paraphrase as two
/// consecutive entries under the same 64-bit id.
pub fn exact<'a, 'b>(entries: &'b [Entry<'a>], id: u64) -> Vec<&'b Entry<'a>> {
    entries.iter().filter(|e| e.id == id).collect()
}

/// A conversation line's spoken text and its optional short wheel paraphrase,
/// from the two entries stored under `id`.
pub fn dialogue_line<'a>(entries: &[Entry<'a>], id: u64) -> Option<(&'a str, Option<&'a str>)> {
    let hits = exact(entries, id);
    let spoken = hits.first()?.text;
    let option = hits
        .get(1)
        .map(|entry| entry.text)
        .filter(|text| !text.is_empty());
    Some((spoken, option))
}

/// A string reference from game data: `str.<table>#<id>`.
pub fn parse_ref(r: &str) -> Option<(&str, u64)> {
    let (table, id) = r.strip_prefix("str.")?.split_once('#')?;
    Some((table, id.parse().ok()?))
}

/// The file holding `table` in `language` (`en-us`, `de-de`, `fr-fr`).
pub fn path(language: &str, table: &str) -> String {
    format!("/resources/{language}/str/{}.stb", table.replace('.', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(texts: &[(u64, &str)]) -> Vec<u8> {
        let mut out = vec![1, 0, 0];
        out.extend((texts.len() as u32).to_le_bytes());
        let mut offset = HEADER + texts.len() * ENTRY;
        for (id, t) in texts {
            out.extend(id.to_le_bytes());
            out.extend([0, 1]);
            out.extend(1.5f32.to_le_bytes());
            let len = t.len() as u32;
            out.extend(len.to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            out.extend(len.to_le_bytes());
            offset += t.len();
        }
        for (_, t) in texts {
            out.extend(t.as_bytes());
        }
        out
    }

    #[test]
    fn reads_entries_in_order() {
        let file = table(&[(7, "Hello"), (9, ""), (12, "Ünïcode ok")]);
        let e = read(&file).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].id, e[0].text), (7, "Hello"));
        assert_eq!(e[1].text, "");
        assert_eq!((e[2].id, e[2].text), (12, "Ünïcode ok"));
        assert_eq!((e[0].flags, e[0].value), ([0, 1], 1.5));
    }

    #[test]
    fn reads_only_the_wanted_entries() {
        let file = table(&[(7, "Hello"), (9, "skipped"), (12, "again")]);
        let e = read_where(&file, |id| id != 9).unwrap();
        let texts: Vec<_> = e.iter().map(|e| (e.id, e.text)).collect();
        assert_eq!(texts, [(7, "Hello"), (12, "again")]);
    }

    #[test]
    fn refuses_bad_tables() {
        assert_eq!(read(b"PK\x03\x04"), Err(Error::BadMagic));
        let mut file = table(&[(1, "abc")]);
        file[HEADER + 22] = 9; // the second length
        assert!(matches!(read(&file), Err(Error::Entry { index: 0, .. })));
        let file = table(&[(1, "abc")]);
        assert!(matches!(
            read(&file[..file.len() - 1]),
            Err(Error::Entry { .. })
        ));
        let mut file = table(&[(1, "abc")]);
        let n = file.len();
        file[n - 1] = 0xff;
        assert!(matches!(
            read(&file),
            Err(Error::Entry {
                why: "its text is not UTF-8",
                ..
            })
        ));
    }

    #[test]
    fn references_name_a_table_and_id() {
        assert_eq!(
            parse_ref("str.itm#893013895151616"),
            Some(("itm", 893013895151616))
        );
        assert_eq!(parse_ref("itm#1"), None);
        assert_eq!(parse_ref("str.itm"), None);
        assert_eq!(path("en-us", "itm"), "/resources/en-us/str/itm.stb");
        assert_eq!(path("en-us", "cnv.a.b"), "/resources/en-us/str/cnv/a/b.stb");
    }

    #[test]
    fn lookup_finds_variants() {
        let base = 5u64 << 32;
        let file = table(&[(base + 1, "one"), (7 << 32, "other"), (base, "zero")]);
        let e = read(&file).unwrap();
        let found: Vec<_> = lookup(&e, base).iter().map(|e| e.text).collect();
        assert_eq!(found, ["zero", "one"]);
        let only_one = table(&[(base + 1, "one")]);
        let e = read(&only_one).unwrap();
        assert_eq!(lookup(&e, base).len(), 1);
        assert!(lookup(&e, 9 << 32).is_empty());
    }

    #[test]
    fn dialogue_line_reads_spoken_text_and_wheel_paraphrase() {
        let id = (17u64 << 32) | 477_121;
        let other = (17u64 << 32) | 477_122;
        let file = table(&[
            (id, "Always happy to have another droid."),
            (id, "That's nice to hear."),
            (other, "A fine utility model."),
            (other, ""),
        ]);
        let entries = read(&file).unwrap();
        assert_eq!(
            dialogue_line(&entries, id),
            Some((
                "Always happy to have another droid.",
                Some("That's nice to hear.")
            ))
        );
        assert_eq!(
            dialogue_line(&entries, other),
            Some(("A fine utility model.", None))
        );
        assert_eq!(dialogue_line(&entries, other + 1), None);
    }
}
