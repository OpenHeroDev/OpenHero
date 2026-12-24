//! Compiled HeroScript containers (`SCPT`) in `swtor_main_global_1.tor`.
//!
//! Each file holds a 37-byte header (`magic`, `version_major`, `version_minor`,
//! `script_count`, `script_id`, 9-byte flags with XOR obfuscation flag at
//! offset 24, and `payload_len`), followed by a `JInputStream`-encoded payload
//! containing the string constant pool, external FNV-1a function hash table,
//! GOM metadata descriptors, AOT x86-64 machine code blob, and relocations.

use crate::gom::Error;

pub const MAGIC: &[u8; 4] = b"SCPT";
const HEADER_LEN: usize = 37;

/// Parsed `SCPT` header and raw payload slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Script<'a> {
    pub version_major: u16,
    pub version_minor: u16,
    pub script_count: u64,
    pub script_id: u64,
    pub encrypted: bool,
    pub payload_len: u32,
    pub payload: &'a [u8],
}

/// Decoded `SCPT` payload contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedScript {
    pub version_major: u16,
    pub version_minor: u16,
    pub script_count: u64,
    pub script_id: u64,
    pub encrypted: bool,
    pub payload_len: u32,
    pub strings: Vec<String>,
    pub function_hashes: Vec<u32>,
    pub gom_ids: Vec<u64>,
    pub code_offset: Option<usize>,
    pub code_len: usize,
    pub relocation_sites: usize,
}

/// Computes the 32-bit FNV-1a hash of an ASCII name uppercased, matching
/// HeroScript external function hashes.
pub fn fnv1a_upper(name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in name.as_bytes() {
        h ^= b.to_ascii_uppercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// De-obfuscates an `SCPT` payload in place when `encrypted` is true:
/// `payload[i] ^= (0x43 + i * 0x0b) & 0xff`.
pub fn decode_payload_bytes(payload: &[u8], encrypted: bool) -> Vec<u8> {
    if !encrypted {
        return payload.to_vec();
    }
    payload
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ ((0x43usize.wrapping_add(i.wrapping_mul(0x0b))) & 0xff) as u8)
        .collect()
}

/// Reads one HeroEngine `JInputStream` big-endian varint at `*pos`.
///
/// A byte below `0xc0` is the value itself. A byte from `0xc8` to `0xcf` is
/// followed by one to eight big-endian bytes that hold the value. On failure
/// the position is left unchanged.
pub fn read_jvarint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let tag = *buf.get(*pos)?;
    if tag < 0xc0 {
        *pos += 1;
        return Some(tag as u64);
    }
    if !(0xc8..=0xcf).contains(&tag) {
        return None;
    }
    // 0xc8 is followed by one big-endian byte and 0xcf by eight.
    let n = (tag - 0xc7) as usize;
    let s = buf.get(*pos + 1..*pos + 1 + n)?;
    *pos += 1 + n;
    Some(s.iter().fold(0u64, |v, &b| (v << 8) | b as u64))
}

/// Reads an `SCPT` header and returns its raw payload slice.
pub fn read(file: &[u8]) -> Result<Script<'_>, Error> {
    if file.get(..4) != Some(MAGIC) {
        return Err(Error::BadMagic("SCPT"));
    }
    if file.len() < HEADER_LEN {
        return Err(Error::Short { at: file.len() });
    }
    let version_major = u16::from_le_bytes(file[4..6].try_into().unwrap());
    let version_minor = u16::from_le_bytes(file[6..8].try_into().unwrap());
    let script_count = u64::from_le_bytes(file[8..16].try_into().unwrap());
    let script_id = u64::from_le_bytes(file[16..24].try_into().unwrap());
    let encrypted = file[24] != 0;
    let payload_len = u32::from_le_bytes(file[33..37].try_into().unwrap());
    let raw_payload = &file[HEADER_LEN..];
    let payload = if (payload_len as usize) <= raw_payload.len() {
        &raw_payload[..payload_len as usize]
    } else {
        raw_payload
    };
    Ok(Script {
        version_major,
        version_minor,
        script_count,
        script_id,
        encrypted,
        payload_len,
        payload,
    })
}

/// Decodes an `SCPT` file into its string constant pool, external FNV-1a
/// function hashes, GOM metadata IDs, and AOT native code blob summary.
pub fn decode(file: &[u8]) -> Result<DecodedScript, Error> {
    let hdr = read(file)?;
    let plain = decode_payload_bytes(hdr.payload, hdr.encrypted);
    let mut pos = 0usize;

    // 1. String constant pool: `<count>` followed by `<len><bytes>`.
    let mut strings = Vec::new();
    if let Some(str_count) = read_jvarint(&plain, &mut pos) {
        let count = (str_count as usize).min(65_536);
        let saved = pos;
        let mut ok = true;
        for _ in 0..count {
            let Some(len) = read_jvarint(&plain, &mut pos) else {
                ok = false;
                break;
            };
            let len = len as usize;
            let Some(slice) = plain.get(pos..pos + len) else {
                ok = false;
                break;
            };
            pos += len;
            strings.push(String::from_utf8_lossy(slice).into_owned());
        }
        if !ok {
            strings.clear();
            pos = saved;
        }
    }

    // 2. External FNV-1a function hash table: `<count>` followed by `u32` entries.
    let mut function_hashes = Vec::new();
    let hash_saved = pos;
    if let Some(fn_count) = read_jvarint(&plain, &mut pos) {
        let count = (fn_count as usize).min(32_768);
        let mut ok = true;
        for _ in 0..count {
            let Some(h) = read_jvarint(&plain, &mut pos) else {
                ok = false;
                break;
            };
            if h <= u32::MAX as u64 {
                function_hashes.push(h as u32);
            } else {
                ok = false;
                break;
            }
        }
        if !ok {
            function_hashes.clear();
            pos = hash_saved;
        }
    }

    // 3. Scan for `0xcf <u64 BE>` GOM field/class/script IDs in the remaining payload.
    let mut gom_ids = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut i = pos;
    while i + 9 <= plain.len() {
        if plain[i] == 0xcf {
            let id = u64::from_be_bytes(plain[i + 1..i + 9].try_into().unwrap());
            // GOM node/field/class IDs occupy the upper 16-bit namespace tags (0x4000.. / 0xd000.. / 0x0000_0011..).
            if id >= 0x0000_0001_0000_0000 && seen.insert(id) {
                gom_ids.push(id);
            }
            i += 9;
        } else {
            i += 1;
        }
    }

    // 4. Locate AOT x86-64 machine code prologues and `movabs reg, 0; call reg` relocation sites.
    let code_offset = plain
        .windows(4)
        .position(|w| w == [0x55, 0x48, 0x89, 0xe5])
        .or_else(|| {
            plain
                .windows(9)
                .position(|w| w == [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x53])
        });
    let mut relocation_sites = 0usize;
    let code_len = if let Some(start) = code_offset {
        let tail = &plain[start..];
        // Count `48 b8 00..00 ff d0` (`movabs rax, 0; call rax`) or `49 b8..bf 00..00 41 ff d0..d7`.
        let mut k = 0usize;
        while k + 12 <= tail.len() {
            let is_movabs_zero_rax = tail[k] == 0x48
                && (0xb8..=0xbf).contains(&tail[k + 1])
                && tail[k + 2..k + 10] == [0; 8]
                && tail[k + 10] == 0xff
                && (0xd0..=0xd7).contains(&tail[k + 11]);
            let is_movabs_zero_r8 = k + 13 <= tail.len()
                && tail[k] == 0x49
                && (0xb8..=0xbf).contains(&tail[k + 1])
                && tail[k + 2..k + 10] == [0; 8]
                && tail[k + 10] == 0x41
                && tail[k + 11] == 0xff
                && (0xd0..=0xd7).contains(&tail[k + 12]);
            if is_movabs_zero_rax {
                relocation_sites += 1;
                k += 12;
            } else if is_movabs_zero_r8 {
                relocation_sites += 1;
                k += 13;
            } else {
                k += 1;
            }
        }
        tail.len()
    } else {
        0
    };

    Ok(DecodedScript {
        version_major: hdr.version_major,
        version_minor: hdr.version_minor,
        script_count: hdr.script_count,
        script_id: hdr.script_id,
        encrypted: hdr.encrypted,
        payload_len: hdr.payload_len,
        strings,
        function_hashes,
        gom_ids,
        code_offset,
        code_len,
        relocation_sites,
    })
}

// ---------------------------------------------------------------------------
// Full section reader.
//
// The body of a compiled script is a sequence of tables, read in this order:
// strings, external hashes, the context block, types, signatures, imports,
// fields, a second field table, channels, configuration ids, code and data
// sections, symbols, relocations, functions, line numbers and the field
// cache. The body ends with one 0xd3 byte. The layout is recorded in
// docs/EMULATOR-CROSS-REFERENCE.md.

/// One type descriptor from the type table or the context block.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeDesc {
    /// A type with no payload, by its type number.
    Simple(u64),
    /// Types 5, 9 and 15, which carry one id (a class, enum or node id).
    WithId(u64, u64),
    /// Type 7, a list of the element type.
    List(Box<TypeDesc>),
    /// Type 8, a map from the key type to the value type.
    Map(Box<TypeDesc>, Box<TypeDesc>),
    /// Type 23, a function type. Each parameter has a signed direction.
    Function {
        direction: i64,
        ret: Box<TypeDesc>,
        params: Vec<(i64, TypeDesc)>,
    },
    /// Types 24 and 25, which list several member types.
    Group(u64, Vec<TypeDesc>),
}

impl TypeDesc {
    pub fn code(&self) -> u64 {
        match self {
            TypeDesc::Simple(t) | TypeDesc::WithId(t, _) | TypeDesc::Group(t, _) => *t,
            TypeDesc::List(_) => 7,
            TypeDesc::Map(..) => 8,
            TypeDesc::Function { .. } => 23,
        }
    }
}

/// One value from the context block.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptValue {
    Unsigned(u64),
    Signed(i64),
    Byte(u8),
    Float(f32),
    Text(Vec<u8>),
    Vec3([f32; 3]),
    Pair(u64, u64),
    List(Vec<ScriptValue>),
    Map(Vec<(ScriptValue, ScriptValue)>),
    /// Field-id deltas are kept as the absolute field ids they add up to.
    Object(Vec<(i64, ScriptValue)>),
    Tuple(Vec<ScriptValue>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub alignment: u64,
    /// The section's bytes, or `None` when only its size is stored.
    pub data: Option<Vec<u8>>,
    pub size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    /// Kind 1, a place in a section.
    Local { section: u64, offset: u64 },
    /// Kinds 2 and 3, a named place in a section.
    Named {
        kind: u8,
        name: u64,
        section: u64,
        offset: u64,
    },
    /// Kind 4, a string from the string table.
    String { index: u64 },
    /// Kind 5, a named import.
    Import { name: u64, import: u64 },
    /// Kinds 6 and 7, a bare name.
    Name { kind: u8, name: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relocation {
    pub symbol: i64,
    pub kind: u64,
    pub section: u64,
    pub offset: u64,
    pub addend: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Function {
    /// An index into the name-hash table.
    pub name: u64,
    pub signature: u64,
    pub line: u64,
    pub flags: u64,
}

impl Function {
    /// Bit 0x4 lets an area request call the function.
    pub fn area_callable(&self) -> bool {
        self.flags & 0x4 != 0 && self.flags & 0x600 == 0
    }
    /// Bit 0x8 lets a node request call the function.
    pub fn node_callable(&self) -> bool {
        self.flags & 0x8 != 0 && self.flags & 0x600 == 0
    }
}

/// Every table of one compiled script.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub content_version: u16,
    pub transport_version: u16,
    pub script_id: u64,
    pub encrypted: bool,
    pub platform: u64,
    pub strings: Vec<String>,
    /// External function hashes. Unencrypted files also store each name.
    pub hashes: Vec<(u32, Option<String>)>,
    pub context: Vec<(TypeDesc, ScriptValue)>,
    pub types: Vec<TypeDesc>,
    /// Each signature lists (direction, type index) pairs. Pair 0 is the return.
    pub signatures: Vec<Vec<(u64, u64)>>,
    /// (name-hash index, signature index).
    pub imports: Vec<(u64, u64)>,
    /// (name-hash index, type index, offset).
    pub fields: Vec<(u64, u64, u64)>,
    pub fields2: Vec<(u64, u64)>,
    pub channels: Vec<u64>,
    pub config_ids: Vec<u64>,
    pub code_size: u64,
    pub data_size: u64,
    pub code_sections: Vec<Section>,
    pub data_sections: Vec<Section>,
    pub symbols: Vec<Symbol>,
    pub relocations: Vec<Relocation>,
    pub functions: Vec<Function>,
    pub lines: Vec<u64>,
    pub field_cache: Vec<(u64, u64)>,
}

impl Module {
    pub fn string(&self, i: u64) -> Option<&str> {
        self.strings.get(i as usize).map(String::as_str)
    }
    /// The name hash at an index of the name-hash table. Imports, fields,
    /// symbols and functions name themselves by this index.
    pub fn name_hash(&self, i: u64) -> Option<u32> {
        self.hashes.get(i as usize).map(|h| h.0)
    }
    /// The call target a remote request uses for a function of this script.
    pub fn rpc_target(script: &str, method: &str) -> u64 {
        ((fnv1a_upper(script) as u64) << 32) | fnv1a_upper(method) as u64
    }
}

const MAX_COUNT: u64 = 1 << 20;
const MAX_DEPTH: u32 = 64;

struct Body<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Body<'a> {
    fn err(&self, what: &str) -> Error {
        Error::Value {
            at: self.p,
            what: what.into(),
        }
    }
    fn byte(&mut self) -> Result<u8, Error> {
        let v = *self.b.get(self.p).ok_or(Error::Short { at: self.p })?;
        self.p += 1;
        Ok(v)
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let s = self
            .b
            .get(self.p..self.p.saturating_add(n))
            .ok_or(Error::Short { at: self.p })?;
        self.p += n;
        Ok(s)
    }
    fn u(&mut self) -> Result<u64, Error> {
        read_jvarint(self.b, &mut self.p).ok_or_else(|| self.err("packed unsigned"))
    }
    fn i(&mut self) -> Result<i64, Error> {
        let b = *self.b.get(self.p).ok_or(Error::Short { at: self.p })?;
        if (0xc0..=0xc7).contains(&b) {
            self.p += 1;
            let s = self.bytes((b - 0xbf) as usize)?;
            let v = s.iter().fold(0u64, |v, &x| (v << 8) | x as u64);
            return Ok((v as i64).wrapping_neg());
        }
        if b == 0xd0 {
            self.p += 1;
            return Ok(i64::MIN);
        }
        Ok(self.u()? as i64)
    }
    fn count(&mut self) -> Result<u64, Error> {
        let n = self.u()?;
        if n > MAX_COUNT {
            return Err(self.err("count too large"));
        }
        Ok(n)
    }
    fn blob(&mut self) -> Result<&'a [u8], Error> {
        let n = self.count()? as usize;
        self.bytes(n)
    }
    fn expect(&mut self, t: u8) -> Result<(), Error> {
        if self.byte()? != t {
            self.p -= 1;
            return Err(self.err(&format!("expected byte {t:#x}")));
        }
        Ok(())
    }
    fn f32(&mut self) -> Result<f32, Error> {
        // Floats are stored little-endian.
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn type_desc(&mut self, depth: u32) -> Result<TypeDesc, Error> {
        if depth > MAX_DEPTH {
            return Err(self.err("type nesting too deep"));
        }
        self.expect(0xd1)?;
        if self.u()? != 0 {
            return Err(self.err("type descriptor marker"));
        }
        let t = self.u()?;
        let d = match t {
            5 | 9 | 15 => TypeDesc::WithId(t, self.u()?),
            7 => TypeDesc::List(Box::new(self.type_desc(depth + 1)?)),
            8 => {
                let k = self.type_desc(depth + 1)?;
                TypeDesc::Map(Box::new(k), Box::new(self.type_desc(depth + 1)?))
            }
            23 => {
                let direction = self.i()?;
                let ret = Box::new(self.type_desc(depth + 1)?);
                let n = self.count()?;
                let mut params = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let d = self.i()?;
                    params.push((d, self.type_desc(depth + 1)?));
                }
                TypeDesc::Function {
                    direction,
                    ret,
                    params,
                }
            }
            24 | 25 => {
                let n = self.count()?;
                let mut v = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    v.push(self.type_desc(depth + 1)?);
                }
                TypeDesc::Group(t, v)
            }
            _ => TypeDesc::Simple(t),
        };
        self.expect(0xd3)?;
        Ok(d)
    }

    fn value(&mut self, tag: u64, depth: u32) -> Result<ScriptValue, Error> {
        if depth > MAX_DEPTH {
            return Err(self.err("value nesting too deep"));
        }
        Ok(match tag {
            1 | 5 | 14 | 15 | 16 | 19 => ScriptValue::Unsigned(self.u()?),
            2 | 20 | 21 => ScriptValue::Signed(self.i()?),
            3 => ScriptValue::Byte(self.byte()?),
            4 => ScriptValue::Float(self.f32()?),
            6 | 22 => ScriptValue::Text(self.blob()?.to_vec()),
            18 => ScriptValue::Vec3([self.f32()?, self.f32()?, self.f32()?]),
            23 => ScriptValue::Pair(self.u()?, self.u()?),
            7 => {
                let e = self.u()?;
                let _counter = self.u()?;
                let n = self.count()?;
                let mut v = Vec::with_capacity(n.min(4096) as usize);
                for _ in 0..n {
                    v.push(self.value(e, depth + 1)?);
                }
                ScriptValue::List(v)
            }
            8 => {
                let (k, vt) = (self.u()?, self.u()?);
                let _counter = self.u()?;
                let n = self.count()?;
                let mut v = Vec::with_capacity(n.min(4096) as usize);
                for _ in 0..n {
                    let key = self.value(k, depth + 1)?;
                    v.push((key, self.value(vt, depth + 1)?));
                }
                ScriptValue::Map(v)
            }
            9 => {
                let _counter = self.u()?;
                let n = self.count()?;
                let mut id = 0i64;
                let mut v = Vec::with_capacity(n.min(4096) as usize);
                for _ in 0..n {
                    id = id.wrapping_add(self.i()?);
                    let t = self.u()?;
                    v.push((id, self.value(t, depth + 1)?));
                }
                ScriptValue::Object(v)
            }
            24 => {
                let _counter = self.u()?;
                let n = self.count()?;
                let mut v = Vec::with_capacity(n.min(4096) as usize);
                for _ in 0..n {
                    let t = self.u()?;
                    v.push(self.value(t, depth + 1)?);
                }
                ScriptValue::Tuple(v)
            }
            _ => return Err(self.err(&format!("value tag {tag}"))),
        })
    }

    fn sections(&mut self, n: u64) -> Result<Vec<Section>, Error> {
        let mut v = Vec::with_capacity(n.min(4096) as usize);
        for _ in 0..n {
            let has = self.u()? != 0;
            let alignment = self.u()?;
            if alignment == 0 || !alignment.is_power_of_two() || alignment > 4096 {
                return Err(self.err("section alignment"));
            }
            if has {
                let d = self.blob()?.to_vec();
                v.push(Section {
                    alignment,
                    size: d.len(),
                    data: Some(d),
                });
            } else {
                let size = self.u()? as usize;
                v.push(Section {
                    alignment,
                    size,
                    data: None,
                });
            }
        }
        Ok(v)
    }
}

/// Reads every table of a compiled script. Returns an error unless the body
/// ends exactly on its closing byte.
pub fn parse(file: &[u8]) -> Result<Module, Error> {
    let hdr = read(file)?;
    if hdr.payload.len() != hdr.payload_len as usize {
        return Err(Error::Short { at: file.len() });
    }
    let plain = decode_payload_bytes(hdr.payload, hdr.encrypted);
    let platform = u64::from_le_bytes(file[25..33].try_into().unwrap());
    let mut r = Body { b: &plain, p: 0 };

    let n = r.count()?;
    let mut strings = Vec::with_capacity(n as usize);
    for _ in 0..n {
        strings.push(String::from_utf8_lossy(r.blob()?).into_owned());
    }
    let n = r.count()?;
    let mut hashes = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let h = r.u()?;
        if h > u32::MAX as u64 {
            return Err(r.err("hash wider than 32 bits"));
        }
        let name = if hdr.encrypted {
            None
        } else {
            Some(String::from_utf8_lossy(r.blob()?).into_owned())
        };
        hashes.push((h as u32, name));
    }

    r.expect(0xd1)?;
    if r.u()? != 3 {
        return Err(r.err("context block marker"));
    }
    let n = r.count()?;
    let mut context = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let t = r.type_desc(0)?;
        let v = r.value(t.code(), 0)?;
        context.push((t, v));
    }
    r.expect(0xd3)?;

    let n = r.count()?;
    let mut types = Vec::with_capacity(n as usize);
    for _ in 0..n {
        types.push(r.type_desc(0)?);
    }
    let n = r.count()?;
    let mut signatures = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let argc = r.count()?;
        let mut s = Vec::with_capacity(argc as usize);
        for _ in 0..argc {
            s.push((r.u()?, r.u()?));
        }
        signatures.push(s);
    }
    let n = r.count()?;
    let mut imports = Vec::with_capacity(n as usize);
    for _ in 0..n {
        imports.push((r.u()?, r.u()?));
    }
    let n = r.count()?;
    let mut fields = Vec::with_capacity(n as usize);
    for _ in 0..n {
        fields.push((r.u()?, r.u()?, r.u()?));
    }
    let n = r.count()?;
    let mut fields2 = Vec::with_capacity(n as usize);
    for _ in 0..n {
        fields2.push((r.u()?, r.u()?));
    }
    let n = r.count()?;
    let channels = (0..n).map(|_| r.u()).collect::<Result<Vec<_>, _>>()?;
    let n = r.count()?;
    let config_ids = (0..n).map(|_| r.u()).collect::<Result<Vec<_>, _>>()?;

    let code_size = r.u()?;
    let code_count = r.count()?;
    let data_size = r.u()?;
    let data_count = r.count()?;
    let code_sections = r.sections(code_count)?;
    let data_sections = r.sections(data_count)?;

    let mut symbols = Vec::new();
    loop {
        let k = r.u()?;
        let s = match k {
            0 => break,
            1 => Symbol::Local {
                section: r.u()?,
                offset: r.u()?,
            },
            2 | 3 => Symbol::Named {
                kind: k as u8,
                name: r.u()?,
                section: r.u()?,
                offset: r.u()?,
            },
            4 => Symbol::String { index: r.u()? },
            5 => Symbol::Import {
                name: r.u()?,
                import: r.u()?,
            },
            6 | 7 => Symbol::Name {
                kind: k as u8,
                name: r.u()?,
            },
            _ => return Err(r.err(&format!("symbol kind {k}"))),
        };
        if symbols.len() as u64 >= MAX_COUNT {
            return Err(r.err("too many symbols"));
        }
        symbols.push(s);
    }
    let mut relocations = Vec::new();
    loop {
        let symbol = r.i()?;
        if symbol == -1 {
            break;
        }
        if relocations.len() as u64 >= MAX_COUNT {
            return Err(r.err("too many relocations"));
        }
        relocations.push(Relocation {
            symbol,
            kind: r.u()?,
            section: r.u()?,
            offset: r.u()?,
            addend: r.u()?,
        });
    }
    let n = r.count()?;
    let mut functions = Vec::with_capacity(n as usize);
    for _ in 0..n {
        functions.push(Function {
            name: r.u()?,
            signature: r.u()?,
            line: r.u()?,
            flags: r.u()?,
        });
    }
    let n = r.count()?;
    let lines = (0..n).map(|_| r.u()).collect::<Result<Vec<_>, _>>()?;
    let n = r.count()?;
    let mut field_cache = Vec::with_capacity(n as usize);
    for _ in 0..n {
        field_cache.push((r.u()?, r.u()?));
    }
    r.expect(0xd3)?;
    if r.p != plain.len() {
        return Err(r.err("bytes after the closing byte"));
    }

    Ok(Module {
        content_version: hdr.version_major,
        transport_version: hdr.version_minor,
        script_id: hdr.script_id,
        encrypted: hdr.encrypted,
        platform,
        strings,
        hashes,
        context,
        types,
        signatures,
        imports,
        fields,
        fields2,
        channels,
        config_ids,
        code_size,
        data_size,
        code_sections,
        data_sections,
        symbols,
        relocations,
        functions,
        lines,
        field_cache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scpt_header() {
        let mut b = vec![0u8; 41];
        b[..4].copy_from_slice(MAGIC);
        b[4..6].copy_from_slice(&6u16.to_le_bytes());
        b[6..8].copy_from_slice(&5u16.to_le_bytes());
        b[8..16].copy_from_slice(&1u64.to_le_bytes());
        b[16..24].copy_from_slice(&0xd000_0a2c_00ad_6235u64.to_le_bytes());
        b[24] = 1;
        b[33..37].copy_from_slice(&4u32.to_le_bytes());
        let s = read(&b).unwrap();
        assert_eq!(s.version_major, 6);
        assert_eq!(s.version_minor, 5);
        assert_eq!(s.script_count, 1);
        assert_eq!(s.script_id, 0xd000_0a2c_00ad_6235);
        assert!(s.encrypted);
        assert_eq!(s.payload_len, 4);
        assert_eq!(s.payload.len(), 4);
    }

    #[test]
    fn packed_integers_use_every_width() {
        let b = [
            0x05, 0xc8, 0xff, 0xc9, 0x01, 0x02, 0xcf, 0, 0, 0, 0, 0, 0, 0, 7,
        ];
        let mut p = 0;
        assert_eq!(read_jvarint(&b, &mut p), Some(5));
        assert_eq!(read_jvarint(&b, &mut p), Some(0xff));
        assert_eq!(read_jvarint(&b, &mut p), Some(0x102));
        assert_eq!(read_jvarint(&b, &mut p), Some(7));
        assert_eq!(p, b.len());
    }

    #[test]
    fn rpc_target_combines_script_and_method_hashes() {
        let t = Module::rpc_target("a", "b");
        assert_eq!(t >> 32, fnv1a_upper("A") as u64);
        assert_eq!(t & 0xffff_ffff, fnv1a_upper("B") as u64);
    }

    #[test]
    fn fnv1a_upper_matches_known_heroscript_hash() {
        assert_eq!(fnv1a_upper("StartCameraShake"), 0xf8b2_0fb6);
    }

    #[test]
    fn decodes_encrypted_scpt_payload_strings_hashes_gom_and_code() {
        let mut plain = Vec::new();
        // String pool: 2 strings ("Missing return.", "StartCameraShake")
        plain.push(2);
        let s0 = b"Missing return.";
        plain.push(s0.len() as u8);
        plain.extend_from_slice(s0);
        let s1 = b"StartCameraShake";
        plain.push(s1.len() as u8);
        plain.extend_from_slice(s1);
        // Function hash table: 1 entry (0xf8b20fb6)
        plain.push(1);
        plain.push(0xcb);
        plain.extend_from_slice(&0xf8b2_0fb6u32.to_be_bytes());
        // GOM metadata record: 0xd1 + 0xcf <u64 BE>
        plain.push(0xd1);
        plain.push(0xcf);
        plain.extend_from_slice(&0x4000_0006_efa6_aec8u64.to_be_bytes());
        // AOT x86-64 prologue + one `movabs rax, 0; call rax` site
        plain.extend_from_slice(&[0x55, 0x48, 0x89, 0xe5]);
        plain.extend_from_slice(&[0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xd0]);

        // Encrypt payload with `(0x43 + i * 0x0b) & 0xff`.
        let enc = decode_payload_bytes(&plain, true);
        let mut file = vec![0u8; HEADER_LEN];
        file[..4].copy_from_slice(MAGIC);
        file[4..6].copy_from_slice(&6u16.to_le_bytes());
        file[6..8].copy_from_slice(&5u16.to_le_bytes());
        file[8..16].copy_from_slice(&1u64.to_le_bytes());
        file[16..24].copy_from_slice(&0xd000_f534_bd0c_832du64.to_le_bytes());
        file[24] = 1;
        file[33..37].copy_from_slice(&(enc.len() as u32).to_le_bytes());
        file.extend_from_slice(&enc);

        let dec = decode(&file).unwrap();
        assert_eq!(dec.script_id, 0xd000_f534_bd0c_832d);
        assert_eq!(dec.strings, vec!["Missing return.", "StartCameraShake"]);
        assert_eq!(dec.function_hashes, vec![0xf8b2_0fb6]);
        assert_eq!(dec.gom_ids, vec![0x4000_0006_efa6_aec8]);
        assert!(dec.code_offset.is_some());
        assert_eq!(dec.relocation_sites, 1);
    }
}
