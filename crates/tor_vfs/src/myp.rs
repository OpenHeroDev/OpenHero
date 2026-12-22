//! The `.tor` container (MYP).
//!
//! ```text
//! header   u32 magic "MYP\0" | u32 version (5) | u32 0xFD23EC43 | u64 first_table_offset | ...
//! table    u32 capacity | u64 next_table_offset (0 = last) | capacity x entry
//! entry    u64 offset | u32 header_size | u32 stored_size | u32 size
//!          | u32 hash low | u32 hash high | u32 checksum | u16 compression
//! data     at offset + header_size
//! ```
//!
//! Checked against a real archive from the 32-bit client (one table of 84
//! entries; every entry's `offset + header_size + stored_size` within the
//! file, the furthest ending exactly at its last byte; 36-byte entry
//! headers; data where the layout says).
//!
//! - An entry with offset 0 is an empty slot.
//! - The checksum is not a plain CRC-32 of the stored bytes (with or without
//!   the entry header); it is only used here as a sign that a file changed.
//! - Compression: 0 is stored. Anything else is decoded by what the data
//!   itself starts with, zlib or zstd, so a code we haven't seen (newer
//!   clients may use zstd) still reads.

use std::borrow::Cow;
use std::fmt;
use std::fs::File;
use std::path::Path;

use memmap2::Mmap;

pub const MAGIC: u32 = u32::from_le_bytes(*b"MYP\0");
const ENTRY_LEN: usize = 34;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Zlib,
    Zstd,
}

/// Which decoder the stored bytes need, from their own first bytes.
fn sniff(raw: &[u8]) -> Option<Codec> {
    match raw {
        [0x28, 0xB5, 0x2F, 0xFD, ..] => Some(Codec::Zstd),
        // A zlib header: deflate (low nibble 8), and the two bytes are a
        // multiple of 31 read as a big-endian number.
        [a, b, ..] if a & 0x0F == 8 && (u16::from(*a) << 8 | u16::from(*b)) % 31 == 0 => {
            Some(Codec::Zlib)
        }
        _ => None,
    }
}

thread_local! {
    /// This thread's zstd decoder, kept: making one costs more than decoding
    /// a small file.
    static DECODER: std::cell::RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        const { std::cell::RefCell::new(None) };
}

/// Decodes a zstd frame, stopping after `limit` bytes (a prefix).
fn zstd(raw: &[u8], size: usize, limit: usize) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    if limit >= size {
        return DECODER
            .with_borrow_mut(|d| match d {
                Some(d) => d.decompress(raw, size),
                None => {
                    let mut new = zstd::bulk::Decompressor::new()?;
                    let out = new.decompress(raw, size);
                    *d = Some(new);
                    out
                }
            })
            .map_err(|e| Error::Inflate(format!("zstd: {e}")));
    }
    let d = zstd::stream::read::Decoder::with_buffer(raw)
        .map_err(|e| Error::Inflate(format!("zstd: {e}")))?;
    let mut out = Vec::with_capacity(size.min(limit));
    d.take(limit as u64)
        .read_to_end(&mut out)
        .map_err(|e| Error::Inflate(format!("zstd: {e}")))?;
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Stored,
    Zlib,
    Other(u16),
}

impl Compression {
    pub fn code(self) -> u16 {
        match self {
            Compression::Stored => 0,
            Compression::Zlib => 1,
            Compression::Other(n) => n,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CompactEntry {
    pub offset: u64,
    pub header_size: u32,
    pub stored_size: u32,
    pub size: u32,
    pub crc: u32,
    pub compression: Compression,
}

impl From<Entry> for CompactEntry {
    fn from(e: Entry) -> Self {
        Self {
            offset: e.offset,
            header_size: e.header_size,
            stored_size: e.stored_size,
            size: e.size,
            crc: e.crc,
            compression: e.compression,
        }
    }
}

impl CompactEntry {
    pub fn with_hash(self, hash: u64) -> Entry {
        Entry {
            hash,
            offset: self.offset,
            header_size: self.header_size,
            stored_size: self.stored_size,
            size: self.size,
            crc: self.crc,
            compression: self.compression,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub hash: u64,
    pub offset: u64,
    pub header_size: u32,
    pub stored_size: u32,
    pub size: u32,
    pub crc: u32,
    pub compression: Compression,
}

#[derive(Debug)]
pub enum Error {
    BadMagic(u32),
    Truncated {
        at: u64,
        want: usize,
    },
    TableLoop(u64),
    Unsupported(u16),
    Inflate(String),
    SizeMismatch {
        want: u32,
        got: usize,
    },
    /// An override file could not be read from disk.
    Io(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

fn get<const N: usize>(b: &[u8], at: u64) -> Result<[u8; N], Error> {
    let s = at as usize;
    b.get(s..s + N)
        .map(|x| x.try_into().unwrap())
        .ok_or(Error::Truncated { at, want: N })
}
fn u16_at(b: &[u8], at: u64) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(get(b, at)?))
}
fn u32_at(b: &[u8], at: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(get(b, at)?))
}
fn u64_at(b: &[u8], at: u64) -> Result<u64, Error> {
    Ok(u64::from_le_bytes(get(b, at)?))
}

/// A whole `.tor` mapped read-only, to read in place: a real archive is
/// gigabytes, and opening one only needs its header and tables. `open`,
/// `read` and `read_prefix` take the map as their `bytes`.
pub fn map(path: &Path) -> std::io::Result<Mmap> {
    let file = File::open(path)?;
    if file.metadata()?.len() == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "empty file",
        ));
    }
    // SAFETY: the map is read-only, and only read through. Another program
    // changing the file while it is mapped is what could make a read fault:
    // - Windows refuses to shrink or replace a mapped file, so the launcher's
    //   patch fails rather than us (close OpenHero to patch).
    // - Unix lets it; `Install::changed_on_disk` is how the game notices and
    //   stops reading before it touches a shortened file.
    unsafe { Mmap::map(&file) }
}

/// Every non-empty entry of an archive. Parses bytes only; `bytes` may be a
/// memory map of the whole file.
pub fn entries(bytes: &[u8]) -> Result<Vec<Entry>, Error> {
    Ok(open(bytes)?.1)
}

/// Versions this reader has been checked against. Any other version is
/// still read (the layout has been stable), but reported, so a game update
/// that changes it is noticed instead of misread silently.
pub const KNOWN_VERSIONS: &[u32] = &[5];

#[derive(Debug, Clone, Copy)]
pub struct Header {
    pub version: u32,
    pub bom: u32,
}

/// The header and every non-empty entry.
pub fn open(bytes: &[u8]) -> Result<(Header, Vec<Entry>), Error> {
    let magic = u32_at(bytes, 0)?;
    if magic != MAGIC {
        return Err(Error::BadMagic(magic));
    }
    let header = Header {
        version: u32_at(bytes, 4)?,
        bom: u32_at(bytes, 8)?,
    };
    let mut table = u64_at(bytes, 12)?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    while table != 0 {
        if !seen.insert(table) {
            return Err(Error::TableLoop(table));
        }
        let capacity = u32_at(bytes, table)?;
        let next = u64_at(bytes, table + 4)?;
        for i in 0..capacity as u64 {
            let e = table + 12 + i * ENTRY_LEN as u64;
            let offset = u64_at(bytes, e)?;
            if offset == 0 {
                continue;
            }
            let sh = u32_at(bytes, e + 20)?;
            let ph = u32_at(bytes, e + 24)?;
            out.push(Entry {
                hash: ((ph as u64) << 32) | sh as u64,
                offset,
                header_size: u32_at(bytes, e + 8)?,
                stored_size: u32_at(bytes, e + 12)?,
                size: u32_at(bytes, e + 16)?,
                crc: u32_at(bytes, e + 28)?,
                compression: match u16_at(bytes, e + 32)? {
                    0 => Compression::Stored,
                    1 => Compression::Zlib,
                    n => Compression::Other(n),
                },
            });
        }
        table = next;
    }
    Ok((header, out))
}

thread_local! {
    static INFLATER: std::cell::RefCell<Box<miniz_oxide::inflate::core::DecompressorOxide>> =
        std::cell::RefCell::new(Box::new(miniz_oxide::inflate::core::DecompressorOxide::new()));
}

fn inflate_zlib_into(raw: &[u8], out: &mut [u8], prefix_only: bool) -> Result<usize, Error> {
    use miniz_oxide::inflate::{
        TINFLStatus,
        core::{decompress, inflate_flags::*},
    };
    INFLATER.with(|cell| {
        let mut d = cell.borrow_mut();
        d.init();
        let mut flags = TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        if prefix_only {
            flags |= TINFL_FLAG_HAS_MORE_INPUT;
        }
        let (status, _, written) = decompress(&mut d, raw, out, 0, flags);
        match status {
            TINFLStatus::Done => Ok(written),
            TINFLStatus::HasMoreOutput | TINFLStatus::NeedsMoreInput if prefix_only => Ok(written),
            other => Err(Error::Inflate(format!("{other:?}"))),
        }
    })
}

/// One entry's contents, straight from the archive bytes (a memory map).
/// A stored entry is borrowed: no copy, nothing decompressed, nothing
/// written to disk. A zlib entry is inflated in memory, that entry alone.
pub fn read<'a>(bytes: &'a [u8], e: &Entry) -> Result<Cow<'a, [u8]>, Error> {
    let raw = stored(bytes, e)?;
    let data: Cow<[u8]> = match e.compression {
        Compression::Stored => Cow::Borrowed(raw),
        _ => Cow::Owned(match sniff(raw) {
            Some(Codec::Zlib) => {
                let mut out = vec![0u8; e.size as usize];
                let written = inflate_zlib_into(raw, &mut out, false)?;
                out.truncate(written);
                out
            }
            Some(Codec::Zstd) => zstd(raw, e.size as usize, usize::MAX)?,
            None => return Err(Error::Unsupported(e.compression.code())),
        }),
    };
    if data.len() != e.size as usize {
        return Err(Error::SizeMismatch {
            want: e.size,
            got: data.len(),
        });
    }
    Ok(data)
}

/// An entry's bytes as the archive holds them (still compressed if it is).
/// For callers that only need a prefix of a stored file, or a checksum.
pub fn stored<'a>(bytes: &'a [u8], e: &Entry) -> Result<&'a [u8], Error> {
    let start = e.offset + e.header_size as u64;
    bytes
        .get(start as usize..(start as usize).saturating_add(e.stored_size as usize))
        .ok_or(Error::Truncated {
            at: start,
            want: e.stored_size as usize,
        })
}

/// Reads only the first `n` bytes of an entry: free for a stored entry, and
/// for a zlib entry it inflates just enough. For sniffing a file's magic and
/// version without decoding all of it.
pub fn read_prefix<'a>(bytes: &'a [u8], e: &Entry, n: usize) -> Result<Cow<'a, [u8]>, Error> {
    let raw = stored(bytes, e)?;
    match e.compression {
        Compression::Stored => Ok(Cow::Borrowed(&raw[..n.min(raw.len())])),
        _ if sniff(raw) == Some(Codec::Zstd) => Ok(Cow::Owned(zstd(raw, e.size as usize, n)?)),
        _ if sniff(raw).is_none() => Err(Error::Unsupported(e.compression.code())),
        _ => {
            let want = n.min(e.size as usize);
            let mut out = vec![0u8; want];
            let written = inflate_zlib_into(raw, &mut out, true)?;
            out.truncate(written);
            Ok(Cow::Owned(out))
        }
    }
}

/// Builds a small archive in memory, for tests and fixtures. Never used on
/// real installs (they are only ever read).
pub fn build(files: &[(u64, &[u8], bool)]) -> Vec<u8> {
    let coded: Vec<_> = files
        .iter()
        .map(|(h, d, z)| {
            if *z {
                (*h, *d, 1, miniz_oxide::deflate::compress_to_vec_zlib(d, 6))
            } else {
                (*h, *d, 0, d.to_vec())
            }
        })
        .collect();
    build_coded(&coded)
}

/// As `build`, with each entry's compression code and stored bytes given.
pub fn build_coded(files: &[(u64, &[u8], u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(MAGIC.to_le_bytes());
    out.extend(5u32.to_le_bytes());
    out.extend(0xFD23_EC43u32.to_le_bytes());
    let table_at = 28u64;
    out.extend(table_at.to_le_bytes());
    out.resize(table_at as usize, 0);
    let cap = files.len() as u32 + 1; // one empty slot on purpose
    out.extend(cap.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    let entries_at = out.len();
    out.resize(entries_at + cap as usize * ENTRY_LEN, 0);
    for (i, (hash, data, code, stored)) in files.iter().enumerate() {
        let offset = out.len() as u64;
        out.extend(stored);
        let mut e = Vec::with_capacity(ENTRY_LEN);
        e.extend(offset.to_le_bytes());
        e.extend(0u32.to_le_bytes());
        e.extend((stored.len() as u32).to_le_bytes());
        e.extend((data.len() as u32).to_le_bytes());
        e.extend((*hash as u32).to_le_bytes());
        e.extend(((*hash >> 32) as u32).to_le_bytes());
        // A stand-in checksum (not SWTOR's), so fixtures differ when content does.
        e.extend(
            data.iter()
                .fold(0x811c_9dc5u32, |h, b| {
                    (h ^ *b as u32).wrapping_mul(0x0100_0193)
                })
                .to_le_bytes(),
        );
        e.extend(code.to_le_bytes());
        let at = entries_at + i * ENTRY_LEN;
        out[at..at + ENTRY_LEN].copy_from_slice(&e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::file_hash;

    #[test]
    fn round_trip() {
        let a = file_hash("/resources/en-us/str/gui.stb");
        let b = file_hash("/resources/art/x.dds");
        let bytes = build(&[(a, b"hello", false), (b, &[7u8; 4000], true)]);
        let es = entries(&bytes).unwrap();
        assert_eq!(es.len(), 2);
        assert!(matches!(
            read(&bytes, &es[0]).unwrap(),
            Cow::Borrowed(b"hello")
        ));
        assert_eq!(es[1].compression, Compression::Zlib);
        assert_eq!(&*read(&bytes, &es[1]).unwrap(), &[7u8; 4000][..]);
        assert_eq!(&*read_prefix(&bytes, &es[1], 16).unwrap(), &[7u8; 16][..]);
        assert_eq!(&*read_prefix(&bytes, &es[0], 3).unwrap(), b"hel");
        assert_eq!(es[1].hash, b);
    }

    /// Decoding goes by the data, not the code: a zstd entry under a code
    /// we have never seen still reads, prefix and all.
    #[test]
    fn zstd_by_content() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let z = zstd::bulk::compress(&data, 1).unwrap();
        let junk = [0x13u8, 0x37, 0, 0];
        let bytes = build_coded(&[(1, &data, 7, z), (2, b"????", 9, junk.to_vec())]);
        let es = entries(&bytes).unwrap();
        assert_eq!(&*read(&bytes, &es[0]).unwrap(), &data[..]);
        assert_eq!(&*read_prefix(&bytes, &es[0], 10).unwrap(), &data[..10]);
        assert!(matches!(read(&bytes, &es[1]), Err(Error::Unsupported(9))));
    }

    #[test]
    fn rejects_other_files() {
        assert!(matches!(
            entries(b"BIFFV1  ......"),
            Err(Error::BadMagic(_))
        ));
    }
}
