//! The GOM, SWTOR's game-object database: abilities, effects, NPCs, items,
//! spawns, conversations, and the schema that types them. Worked out from
//! the 32-bit client's archives; what is known so far:
//!
//! - **`DBLB` record blocks** hold everything. A block is `DBLB` and a u32
//!   version (2), then records, each starting at an 8-byte boundary:
//!   `u32 length | u32 | u64 id | ...` (the id at +8); a zero length ends
//!   the block.
//! - **The schema** is `/resources/systemgenerated/client.gom`: a `DBLB`
//!   block straight after its header (12,670 records in the 32-bit client).
//!   Records are told apart by the u16 at +16: 146 and 150 are enums (a
//!   name list), 154 and 158 field definitions, 162 and 166 classes (lists
//!   of field ids). Field and class names are not in it; they are known by
//!   their 64-bit ids. See `schema`.
//! - **Buckets** (`PBUK`, in `swtor_main_global_1.tor`) hold ~1,100
//!   objects each, mixed kinds. See `bucket`.
//! - **Prototypes** (`PROT`, same archive) hold one object each, mostly
//!   conversations. See `prototype`.
//! - **The index** is `PINF` and `PBCK`, both in the same archive: the
//!   first names every object and its storage kind, the second names the
//!   bucket files. Between them they give each object's path, so the files
//!   need no probing. See `pack`.
//! - **An object** has an id, a name (`abl.<...>`, `npc.<...>`) and its
//!   field values, zlib- or zstd-compressed in buckets, decoded by `fields`.

pub mod bucket;
pub mod effect;
pub mod epp;
pub mod fields;
pub mod known;
pub mod npc_extra;
pub mod outfits;
pub mod pack;
pub mod phase_modes;
pub mod prototype;
pub mod schema;
pub mod spawner;
pub mod write;

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    BadMagic(&'static str),
    Short {
        at: usize,
    },
    Name {
        at: usize,
    },
    Inflate(String),
    /// A field stream that doesn't follow the known grammar.
    Value {
        at: usize,
        what: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

pub(crate) fn u16_at(b: &[u8], at: usize) -> Result<u16, Error> {
    b.get(at..at + 2)
        .map(|x| u16::from_le_bytes(x.try_into().unwrap()))
        .ok_or(Error::Short { at })
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
    b.get(at..at + 4)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
        .ok_or(Error::Short { at })
}

pub(crate) fn u64_at(b: &[u8], at: usize) -> Result<u64, Error> {
    b.get(at..at + 8)
        .map(|x| u64::from_le_bytes(x.try_into().unwrap()))
        .ok_or(Error::Short { at })
}

pub(crate) fn cstr(b: &[u8], at: usize) -> Result<&str, Error> {
    let rest = b.get(at..).ok_or(Error::Short { at })?;
    let end = rest
        .iter()
        .position(|x| *x == 0)
        .ok_or(Error::Name { at })?;
    std::str::from_utf8(&rest[..end]).map_err(|_| Error::Name { at })
}

/// One record of a `DBLB` block, as a slice of the block (nothing copied).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    pub id: u64,
    /// The whole record, from its length field.
    pub bytes: &'a [u8],
}

/// The records of a `DBLB` block whose first record starts at `start`.
/// Records are 8-byte aligned relative to `start`; a record's id is at +8.
pub fn records(file: &[u8], start: usize) -> Result<Vec<Record<'_>>, Error> {
    let mut at = start;
    let mut out = vec![];
    while at + 16 <= file.len() {
        let len = u32_at(file, at)? as usize;
        if len == 0 {
            break;
        }
        let bytes = file.get(at..at + len).ok_or(Error::Short { at })?;
        out.push(Record {
            id: u64_at(file, at + 8)?,
            bytes,
        });
        at += len.div_ceil(8) * 8; // relative to start: `len` is from `at`
    }
    Ok(out)
}

/// A game object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node<'a> {
    pub id: u64,
    /// Dotted, kind first: `abl.`, `npc.`, `itm.`, `spn.`, `cnv.`...
    pub name: &'a str,
    /// The field values as stored (zlib or zstd in buckets).
    pub raw: &'a [u8],
    pub compressed: bool,
    /// Where `raw` sits in its record, and how many ids the decoded
    /// stream's header carries: what `decode` needs. `None` where the
    /// layout isn't known yet (prototypes).
    pub layout: Option<(usize, usize)>,
}

impl Node<'_> {
    /// The kind, from the name's first part (`abl`, `npc`, ...); `table`
    /// for undotted names such as `cbtStandardDamageInfo`.
    pub fn kind(&self) -> &str {
        if self.name.contains('.') {
            self.name.split('.').next().unwrap_or("")
        } else {
            "table"
        }
    }

    /// The field values, decoded (`fields`).
    pub fn decode(&self) -> Result<fields::Fields, Error> {
        let (data_at, ids) = self.layout.ok_or(Error::Value {
            at: 0,
            what: "field layout not known for this kind of file".into(),
        })?;
        fields::decode(&self.stream_cow()?, data_at, ids)
    }

    /// Decodes only the requested top-level field IDs without allocating the
    /// full recursive [`fields::Fields`] AST for skipped fields.
    pub fn find_fields(&self, wanted: &[u64]) -> Result<Vec<fields::Field>, Error> {
        let (data_at, ids) = self.layout.ok_or(Error::Value {
            at: 0,
            what: "field layout not known for this kind of file".into(),
        })?;
        fields::find_fields(&self.stream_cow()?, data_at, ids, wanted)
    }

    /// The field values' bytes, borrowing directly when uncompressed to avoid
    /// copying raw payloads.
    pub fn stream_cow(&self) -> Result<std::borrow::Cow<'_, [u8]>, Error> {
        if !self.compressed {
            return Ok(std::borrow::Cow::Borrowed(self.raw));
        }
        if !self.raw.starts_with(&[0x78]) && !self.raw.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
            return Ok(std::borrow::Cow::Borrowed(self.raw));
        }
        if self.raw.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
            return crate::unzstd(self.raw, usize::MAX)
                .map(std::borrow::Cow::Owned)
                .map_err(|e| Error::Inflate(format!("zstd: {e}")));
        }
        miniz_oxide::inflate::decompress_to_vec_zlib(self.raw)
            .map(std::borrow::Cow::Owned)
            .map_err(|e| {
                // Naming the first bytes says which compressor the record uses
                // when it is neither zlib nor zstd.
                let head: Vec<String> = self
                    .raw
                    .iter()
                    .take(4)
                    .map(|b| format!("{b:02x}"))
                    .collect();
                Error::Inflate(format!(
                    "{e:?}, {} bytes starting {}",
                    self.raw.len(),
                    head.join(" ")
                ))
            })
    }

    /// The field values' bytes, decompressed. Buckets in the current
    /// 64-bit client use zstd; older archives use zlib; and the newest
    /// buckets set the compressed flag on records they leave as they are.
    /// A zlib stream always starts with 0x78, so a record whose bytes start
    /// with neither that nor a zstd frame is stored already.
    pub fn stream(&self) -> Result<Vec<u8>, Error> {
        self.stream_cow().map(std::borrow::Cow::into_owned)
    }
}

/// Decodes a standalone `.node` override payload (uncompressed GOM field
/// stream, zstd/zlib-compressed stream, or a standalone `PROT` prototype file).
pub fn decode_node_override(bytes: &[u8]) -> Result<fields::Fields, Error> {
    if bytes.starts_with(prototype::MAGIC) {
        return prototype::read(bytes)?.decode();
    }
    Node {
        id: 0,
        name: "",
        raw: bytes,
        compressed: true,
        layout: Some((0, 0)),
    }
    .decode()
}

/// Decodes only the requested top-level field IDs from a standalone `.node`
/// override payload (uncompressed, zstd/zlib-compressed, or `PROT`).
pub fn find_fields_node_override(bytes: &[u8], wanted: &[u64]) -> Result<Vec<fields::Field>, Error> {
    if bytes.starts_with(prototype::MAGIC) {
        return prototype::read(bytes)?.find_fields(wanted);
    }
    Node {
        id: 0,
        name: "",
        raw: bytes,
        compressed: true,
        layout: Some((0, 0)),
    }
    .find_fields(wanted)
}

#[cfg(test)]
mod override_tests {
    use super::*;

    /// Minimal valid GOM field stream at `data_at = 0, ids = 0`:
    /// class = 5, count = 2, field 10 = Int(42), field 15 = Str("hello").
    const SAMPLE_FIELDS: &[u8] = &[
        0x05, 0x02, 0x0a, 0x02, 0x2a, 0x05, 0x06, 0x05, b'h', b'e', b'l', b'l', b'o',
    ];

    fn assert_decoded(f: &fields::Fields) {
        assert!(f.header_ids.is_empty());
        assert_eq!(f.class, 5);
        assert_eq!(f.fields.len(), 2);
        assert_eq!(f.fields[0].id, 10);
        assert_eq!(f.fields[0].value, fields::Value::Int(42));
        assert_eq!(f.fields[1].id, 15);
        assert_eq!(f.fields[1].value, fields::Value::Str("hello".to_string()));
    }

    #[test]
    fn decodes_uncompressed_node_override() {
        let f = decode_node_override(SAMPLE_FIELDS).unwrap();
        assert_decoded(&f);
        let found = find_fields_node_override(SAMPLE_FIELDS, &[15]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 15);
        assert_eq!(found[0].value, fields::Value::Str("hello".to_string()));
    }

    #[test]
    fn decodes_zstd_node_override() {
        let compressed = zstd::bulk::compress(SAMPLE_FIELDS, 1).unwrap();
        let f = decode_node_override(&compressed).unwrap();
        assert_decoded(&f);
        let found = find_fields_node_override(&compressed, &[10]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 10);
        assert_eq!(found[0].value, fields::Value::Int(42));
    }

    #[test]
    fn decodes_prot_node_override() {
        let mut prot = b"PROT".to_vec();
        prot.extend(2u16.to_le_bytes());
        prot.extend(5u16.to_le_bytes());
        prot.extend(0xE000_0000_0000_0001u64.to_le_bytes());
        let name = b"cnv.test.override\0";
        prot.extend((name.len() as u32).to_le_bytes());
        prot.extend(name);
        prot.extend(vec![0u8; prototype::FIELDS_AFTER_NAME]);
        prot.extend(SAMPLE_FIELDS);

        let f = decode_node_override(&prot).unwrap();
        assert_decoded(&f);
        let found = find_fields_node_override(&prot, &[15]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].value, fields::Value::Str("hello".to_string()));
    }
}

#[cfg(test)]
mod tests;
