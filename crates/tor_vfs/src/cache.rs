//! A cache of the archives' file tables.
//!
//! Opening the install reads every archive's table, which on a full install
//! is 800,000 entries and takes tens of seconds. The entries only change
//! when the game patches an archive, so their parse is saved beside the
//! player's other caches and reused while each archive keeps its size and
//! modification time.
//!
//! The cache is never trusted over the files. Every archive it holds is
//! checked against the file on disk first, and a single mismatch throws the
//! whole cache away and parses again. A corrupt or truncated cache reads as
//! a miss, never as an error.
//!
//! Set `OPENHERO_NO_CACHE=1` to skip it entirely, and `OPENHERO_CACHE` to
//! put it somewhere else.

use crate::myp;
use std::path::{Path, PathBuf};

/// Bumped whenever the record layout below changes.
const MAGIC: &[u8; 8] = b"OHIDXC01";

/// What reading one archive came to.
#[derive(Debug, Clone)]
pub enum Record {
    Read {
        rel: String,
        len: u64,
        modified: u64,
        version: u32,
        bom: u32,
        /// The fingerprint of the entry table, as `Archive` keeps it.
        tables: u64,
        entries: Vec<myp::Entry>,
    },
    /// A table that points past the end of its archive. The launcher was
    /// interrupted, or is patching the file now.
    Incomplete {
        rel: String,
        len: u64,
        modified: u64,
        short_by: u64,
    },
    /// An archive that could not be mapped or parsed at all.
    Unreadable {
        rel: String,
        len: u64,
        modified: u64,
        error: String,
    },
}

impl Record {
    pub fn rel(&self) -> &str {
        match self {
            Record::Read { rel, .. }
            | Record::Incomplete { rel, .. }
            | Record::Unreadable { rel, .. } => rel,
        }
    }

    /// The size and modification time the record was made from.
    pub fn stamp(&self) -> (u64, u64) {
        match self {
            Record::Read { len, modified, .. }
            | Record::Incomplete { len, modified, .. }
            | Record::Unreadable { len, modified, .. } => (*len, *modified),
        }
    }
}

/// Where the cache lives. `OPENHERO_STORE` and `OPENHERO_CACHE` win, then the
/// platform's cache folder, and `None` when there is no home to put it in.
pub fn dir() -> Option<PathBuf> {
    store::Store::root_from(|name| std::env::var(name).ok())
}

fn file(root: &Path) -> Option<PathBuf> {
    let dir = dir()?;
    let key = crate::fnv(0xcbf2_9ce4_8422_2325, root.to_string_lossy().as_bytes());
    Some(dir.join(format!("index-{key:016x}.bin")))
}

fn stat(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some((meta.len(), modified))
}

/// Parses one archive into a cache record, also returning its memory map so
/// `Install::open` does not mmap all archives a second time on cold cache miss.
pub fn parse_with_map(root: &Path, path: &Path) -> (Record, Option<memmap2::Mmap>) {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let Some((len, modified)) = stat(path) else {
        return (
            Record::Unreadable {
                rel,
                len: 0,
                modified: 0,
                error: "cannot stat the archive".into(),
            },
            None,
        );
    };
    let map = match myp::map(path) {
        Ok(m) => m,
        Err(e) => {
            return (
                Record::Unreadable {
                    rel,
                    len,
                    modified,
                    error: e.to_string(),
                },
                None,
            );
        }
    };
    let (header, entries) = match myp::open(&map) {
        Ok(v) => v,
        Err(e) => {
            return (
                Record::Unreadable {
                    rel,
                    len,
                    modified,
                    error: e.to_string(),
                },
                None,
            );
        }
    };
    let end = entries
        .iter()
        .map(|e| e.offset + e.header_size as u64 + e.stored_size as u64)
        .max()
        .unwrap_or(0);
    if end > map.len() as u64 {
        return (
            Record::Incomplete {
                rel,
                len,
                modified,
                short_by: end - map.len() as u64,
            },
            None,
        );
    }
    let mut tables = crate::fnv(0xcbf2_9ce4_8422_2325, &map[..map.len().min(64)]);
    for e in &entries {
        tables = crate::fnv(tables, &e.hash.to_le_bytes());
        tables = crate::fnv(tables, &e.crc.to_le_bytes());
    }
    (
        Record::Read {
            rel,
            len,
            modified,
            version: header.version,
            bom: header.bom,
            tables,
            entries,
        },
        Some(map),
    )
}

/// Parses one archive into a cache record.
pub fn parse(root: &Path, path: &Path) -> Record {
    parse_with_map(root, path).0
}

/// Whether this parse is worth keeping for the next run.
///
/// An archive that could not be read leaves the install without every file
/// that archive holds: a mesh reads as `not in the install` and its part is
/// not drawn. A run that was short of memory fails to map the big archives
/// without any of them being damaged, and caching that parse would keep the
/// install short of those files until someone deleted the cache file by
/// hand. A parse that lost an archive is therefore not saved; the next run
/// reads the tables again, which costs seconds, and a damaged archive costs
/// that every time rather than a quietly short install.
pub fn worth_keeping(records: &[Record]) -> bool {
    !records
        .iter()
        .any(|record| matches!(record, Record::Unreadable { .. }))
}

/// The cached records for these paths, or `None` when the cache is off,
/// missing, unreadable, or made from different files.
pub fn load(root: &Path, paths: &[PathBuf]) -> Option<Vec<Record>> {
    if std::env::var_os("OPENHERO_NO_CACHE").is_some() {
        return None;
    }
    let text = std::fs::read(file(root)?).ok()?;
    let mut r = Reader(&text);
    if r.take(8)? != MAGIC {
        return None;
    }
    if r.text()? != root.to_string_lossy() {
        return None;
    }
    let count = r.u32()? as usize;
    // One record per archive, and never a huge allocation from a bad count.
    if count != paths.len() || count > 100_000 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for path in paths {
        let record = r.record()?;
        let relative = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
        if record.rel().replace('/', std::path::MAIN_SEPARATOR_STR) != relative.as_ref() {
            return None;
        }
        // The one thing that matters: the file is the one the record was
        // made from.
        if stat(path)? != record.stamp() {
            return None;
        }
        out.push(record);
    }
    Some(out)
}

/// Writes the records for the next run. Best effort: a read-only cache
/// folder is not a reason to fail a command.
pub fn save(root: &Path, records: &[Record]) {
    if std::env::var_os("OPENHERO_NO_CACHE").is_some() {
        return;
    }
    let Some(path) = file(root) else { return };
    let mut out: Vec<u8> = Vec::with_capacity(64 + records.len() * 4096);
    out.extend_from_slice(MAGIC);
    put_text(&mut out, &root.to_string_lossy());
    put_u32(&mut out, records.len() as u32);
    for r in records {
        put_text(&mut out, r.rel());
        let (len, modified) = r.stamp();
        put_u64(&mut out, len);
        put_u64(&mut out, modified);
        match r {
            Record::Read {
                version,
                bom,
                tables,
                entries,
                ..
            } => {
                out.push(0);
                put_u32(&mut out, *version);
                put_u32(&mut out, *bom);
                put_u64(&mut out, *tables);
                put_u32(&mut out, entries.len() as u32);
                for e in entries {
                    put_u64(&mut out, e.hash);
                    put_u64(&mut out, e.offset);
                    put_u32(&mut out, e.header_size);
                    put_u32(&mut out, e.stored_size);
                    put_u32(&mut out, e.size);
                    put_u32(&mut out, e.crc);
                    put_u16(&mut out, e.compression.code());
                }
            }
            Record::Incomplete { short_by, .. } => {
                out.push(1);
                put_u64(&mut out, *short_by);
            }
            Record::Unreadable { error, .. } => {
                out.push(2);
                put_text(&mut out, error);
            }
        }
    }
    // Written beside the real file and renamed atomically, so a killed command
    // or a concurrent thread leaves the old cache intact.
    let _ = store::write_atomically(&path, &out);
}

/// What each file starts with, so a sweep can tell a bucket from a model
/// without opening 800,000 files. A record is only used while the entry it
/// names still has the same checksum and size, which the archive table
/// already gives us, so a patched file is read again and the rest are not.
pub struct Kinds {
    path: Option<PathBuf>,
    map: crate::hash::U64Map<(u32, u32, [u8; 4])>,
    loaded: bool,
    dirty: bool,
    /// Entries added since the last save, so a sweep that is interrupted
    /// keeps what it had already read.
    since_save: usize,
}

const KINDS_MAGIC: &[u8; 8] = b"OHKIND01";

impl Kinds {
    /// Creates a lazy `Kinds` handle that avoids reading the multi-megabyte
    /// `kinds-*.bin` file until a sweep actually queries it.
    pub fn lazy(root: &Path) -> Self {
        let path = dir().map(|d| {
            let key = crate::fnv(0xcbf2_9ce4_8422_2325, root.to_string_lossy().as_bytes());
            d.join(format!("kinds-{key:016x}.bin"))
        });
        Kinds {
            path,
            map: crate::hash::U64Map::default(),
            loaded: false,
            dirty: false,
            since_save: 0,
        }
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if std::env::var_os("OPENHERO_NO_CACHE").is_none()
            && let Some(text) = self.path.as_ref().and_then(|p| std::fs::read(p).ok())
            && text.starts_with(KINDS_MAGIC)
        {
            let mut r = Reader(&text[KINDS_MAGIC.len()..]);
            let count = r.u32().unwrap_or(0) as usize;
            self.map.reserve(count.min(4_000_000));
            let mut ok = true;
            for _ in 0..count {
                let (Some(h), Some(crc), Some(size), Some(m)) =
                    (r.u64(), r.u32(), r.u32(), r.take(4))
                else {
                    ok = false;
                    break;
                };
                self.map.insert(h, (crc, size, m.try_into().unwrap()));
            }
            if !ok {
                self.map.clear();
            }
        }
    }

    pub fn load(root: &Path) -> Self {
        let mut k = Self::lazy(root);
        k.ensure_loaded();
        k
    }

    pub fn get(&mut self, h: u64, crc: u32, size: u32) -> Option<[u8; 4]> {
        self.ensure_loaded();
        self.map
            .get(&h)
            .filter(|(c, s, _)| *c == crc && *s == size)
            .map(|(_, _, m)| *m)
    }

    pub fn put(&mut self, h: u64, crc: u32, size: u32, magic: [u8; 4]) {
        self.ensure_loaded();
        if self.map.get(&h) == Some(&(crc, size, magic)) {
            return;
        }
        // A bad map cannot grow without bound; an install this large would be
        // something else entirely.
        if self.map.len() < 4_000_000 || self.map.contains_key(&h) {
            self.map.insert(h, (crc, size, magic));
            self.dirty = true;
            self.since_save += 1;
        }
    }

    /// Saves once enough new entries have been read. A sweep of a whole
    /// install takes minutes on a slow drive, and a command the player
    /// interrupts should not throw that away.
    pub fn maybe_save(&mut self) {
        if self.since_save >= 50_000 {
            self.save();
        }
    }

    /// Writes the map when anything was added or changed. Best effort, like
    /// the index cache: a read-only folder only costs the next run's sweep.
    pub fn save(&mut self) {
        if !self.dirty || std::env::var_os("OPENHERO_NO_CACHE").is_some() {
            return;
        }
        let Some(path) = &self.path else { return };
        let mut out: Vec<u8> = Vec::with_capacity(16 + self.map.len() * 20);
        out.extend_from_slice(KINDS_MAGIC);
        put_u32(&mut out, self.map.len() as u32);
        for (h, (crc, size, m)) in &self.map {
            put_u64(&mut out, *h);
            put_u32(&mut out, *crc);
            put_u32(&mut out, *size);
            out.extend_from_slice(m);
        }
        let _ = store::write_atomically(path, &out);
        self.dirty = false;
        self.since_save = 0;
    }
}

const CLIPS_MAGIC: &str = "# OHCLIPS01 ";

fn clip_names_file(root: &Path) -> Option<PathBuf> {
    let dir = dir()?;
    let key = crate::fnv(0xcbf2_9ce4_8422_2325, root.to_string_lossy().as_bytes());
    Some(dir.join(format!("clip-names-{key:016x}.txt")))
}

fn format_clip_names(stamp: u64, text: &str) -> String {
    format!("{CLIPS_MAGIC}{stamp:016x}\n{text}")
}

fn parse_clip_names(content: &str, stamp: u64) -> Option<String> {
    let (first_line, rest) = content.split_once('\n')?;
    let first_line = first_line.strip_suffix('\r').unwrap_or(first_line);
    let expected = format!("{CLIPS_MAGIC}{stamp:016x}");
    (first_line == expected).then(|| rest.to_string())
}

fn load_clip_names_from(path: &Path, stamp: u64) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    parse_clip_names(&content, stamp)
}

fn save_clip_names_to(path: &Path, stamp: u64, text: &str) {
    let body = format_clip_names(stamp, text);
    let _ = store::write_atomically(path, body.as_bytes());
}

/// Reads the cached clip-name list for `root` if `stamp` matches and `OPENHERO_NO_CACHE` is unset.
pub fn load_clip_names(root: &Path, stamp: u64) -> Option<String> {
    if std::env::var_os("OPENHERO_NO_CACHE").is_some() {
        return None;
    }
    let path = clip_names_file(root)?;
    load_clip_names_from(&path, stamp)
}

/// Writes the clip-name list cache for `root` with `stamp` unless `OPENHERO_NO_CACHE` is set.
pub fn save_clip_names(root: &Path, stamp: u64, text: &str) {
    if std::env::var_os("OPENHERO_NO_CACHE").is_some() {
        return;
    }
    let Some(path) = clip_names_file(root) else {
        return;
    };
    save_clip_names_to(&path, stamp, text);
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_text(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// A reader that returns `None` at the first short count, so a truncated
/// cache is a miss rather than a panic.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn record(&mut self) -> Option<Record> {
        let rel = self.text()?;
        let len = self.u64()?;
        let modified = self.u64()?;
        match self.take(1)?[0] {
            0 => {
                let version = self.u32()?;
                let bom = self.u32()?;
                let tables = self.u64()?;
                let n = self.u32()? as usize;
                let mut entries = Vec::with_capacity(n.min(1 << 20));
                for _ in 0..n {
                    entries.push(myp::Entry {
                        hash: self.u64()?,
                        offset: self.u64()?,
                        header_size: self.u32()?,
                        stored_size: self.u32()?,
                        size: self.u32()?,
                        crc: self.u32()?,
                        compression: match self.u16()? {
                            0 => myp::Compression::Stored,
                            1 => myp::Compression::Zlib,
                            n => myp::Compression::Other(n),
                        },
                    });
                }
                Some(Record::Read {
                    rel,
                    len,
                    modified,
                    version,
                    bom,
                    tables,
                    entries,
                })
            }
            1 => Some(Record::Incomplete {
                rel,
                len,
                modified,
                short_by: self.u64()?,
            }),
            2 => Some(Record::Unreadable {
                rel,
                len,
                modified,
                error: self.text()?,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> Record {
        Record::Read {
            rel: "Assets/a.tor".into(),
            len: 1,
            modified: 2,
            version: 2,
            bom: 0,
            tables: 3,
            entries: vec![],
        }
    }

    #[test]
    fn a_parse_that_lost_an_archive_is_not_cached() {
        assert!(worth_keeping(&[read()]));
        let lost = Record::Unreadable {
            rel: "Assets/b.tor".into(),
            len: 1,
            modified: 2,
            error: "Cannot allocate memory (os error 12)".into(),
        };
        assert!(!worth_keeping(&[read(), lost]));
    }

    #[test]
    fn clip_names_cache_round_trips_and_checks_stamp() {
        let dir = std::env::temp_dir().join(format!("oh-clip-cache-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("clip-names.txt");
        let sample = "/resources/anim/humanoid/idle.jba\n/resources/anim/humanoid/walk.jba\n";
        save_clip_names_to(&path, 0x1234_5678_9abc_def0, sample);

        assert_eq!(
            load_clip_names_from(&path, 0x1234_5678_9abc_def0).as_deref(),
            Some(sample)
        );
        assert_eq!(load_clip_names_from(&path, 0xdead_beef), None);

        let crlf = format!("# OHCLIPS01 000000000000002a\r\n{sample}");
        assert_eq!(parse_clip_names(&crlf, 42).as_deref(), Some(sample));
        assert_eq!(parse_clip_names("corrupt header\nfoo\n", 42), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
