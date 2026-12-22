//! An object's field values, decoded. Worked out from real buckets and
//! checked two ways: 1,289 of 1,291 objects in a bucket decode to exactly
//! their last byte, and every field the schema defines (13,220 of them)
//! has the type the schema gives it.
//!
//! **Numbers** are variable length. A byte below `0xc0` is its own value.
//! `0xc8`+k is followed by k+1 bytes of a big-endian number; `0xc0`+k by
//! k+1 bytes of its negative.
//!
//! **The stream** (decompressed): zero padding to an 8-byte boundary,
//! counting from where the data sits in its record; then as many raw
//! little-endian u64 ids as the record says (its u16 at +36); then the
//! object's class value, its field count, and the fields.
//!
//! **A field** is its id, as the difference from the previous field's id
//! (the first from 0), a type byte, and a value:
//!
//! | type | value |
//! |---|---|
//! | 1 | a reference to another object, by id |
//! | 2 | integer |
//! | 3 | boolean (one byte) |
//! | 4 | float (4 bytes, little-endian) |
//! | 5 | enum value |
//! | 6 | string: length, bytes |
//! | 7 | list: element type, count, count again, then per item an index and the value |
//! | 8 | map: key type, value type, count, count again, then per entry the key (string keys after a prefix byte) and value |
//! | 9 | embedded object: a marker byte, then a field count and fields |
//! | 0x0f | another kind of object reference, by id |
//! | 0x12 | three floats (12 bytes, little-endian) |
//! | 0x14 | a time or duration [verify: unit] |

use super::Error;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Ref(u64),
    Int(i64),
    Bool(bool),
    Float(f32),
    Enum(i64),
    Str(String),
    List(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Object(Vec<Field>),
    Ref2(u64),
    Vec3([f32; 3]),
    Time(i64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub id: u64,
    /// The type byte as stored, to check against the schema.
    pub kind: u8,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fields {
    /// Ids carried in the header (meaning not yet known).
    pub header_ids: Vec<u64>,
    /// A per-class value: the same for every object of a kind.
    pub class: i64,
    pub fields: Vec<Field>,
}

struct R<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> R<'a> {
    fn byte(&mut self) -> Result<u8, Error> {
        let x = *self.b.get(self.at).ok_or(Error::Short { at: self.at })?;
        self.at += 1;
        Ok(x)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or(Error::Short { at: self.at })?;
        self.at += n;
        Ok(s)
    }

    /// A number: (negative, magnitude). Magnitudes reach 64 bits (ids).
    fn number(&mut self) -> Result<(bool, u64), Error> {
        let at = self.at;
        let lead = self.byte()?;
        let (neg, len) = match lead {
            0..=0xbf => return Ok((false, lead as u64)),
            0xc0..=0xc7 => (true, (lead - 0xbf) as usize),
            0xc8..=0xcf => (false, (lead - 0xc7) as usize),
            0xd0 => return Ok((false, 0)),
            _ => {
                return Err(Error::Value {
                    at,
                    what: format!("number lead {lead:#x}"),
                });
            }
        };
        let bytes = self.take(len)?;
        Ok((neg, bytes.iter().fold(0u64, |n, b| n << 8 | *b as u64)))
    }

    fn unsigned(&mut self) -> Result<u64, Error> {
        Ok(self.number()?.1)
    }

    fn signed(&mut self) -> Result<i64, Error> {
        let (neg, m) = self.number()?;
        let v = m as i64;
        Ok(if neg { v.wrapping_neg() } else { v })
    }

    fn count(&mut self) -> Result<usize, Error> {
        let n = self.unsigned()? as usize;
        if n > self.b.len() {
            return Err(Error::Value {
                at: self.at,
                what: format!("count {n}"),
            });
        }
        Ok(n)
    }

    fn value(&mut self, kind: u8) -> Result<Value, Error> {
        Ok(match kind {
            1 => Value::Ref(self.unsigned()?),
            2 => Value::Int(self.signed()?),
            3 => Value::Bool(self.byte()? != 0),
            4 => Value::Float(f32::from_le_bytes(self.take(4)?.try_into().unwrap())),
            5 => Value::Enum(self.signed()?),
            6 => {
                let n = self.count()?;
                Value::Str(String::from_utf8_lossy(self.take(n)?).into_owned())
            }
            7 => {
                let element = self.byte()?;
                let n = self.count()?;
                let _again = self.count()?;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    let _index = self.unsigned()?;
                    items.push(self.value(element)?);
                }
                Value::List(items)
            }
            8 => {
                let (key, value) = (self.byte()?, self.byte()?);
                let n = self.count()?;
                let _again = self.count()?;
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    if key == 6 {
                        let _prefix = self.byte()?;
                    }
                    entries.push((self.value(key)?, self.value(value)?));
                }
                Value::Map(entries)
            }
            9 | 0x18 => {
                let _marker = self.byte()?;
                Value::Object(self.fields()?)
            }
            0x0f => Value::Ref2(self.unsigned()?),
            0x12 => {
                let f = self.take(12)?;
                let x = |i: usize| f32::from_le_bytes(f[i..i + 4].try_into().unwrap());
                Value::Vec3([x(0), x(4), x(8)])
            }
            0x14 | 0x15 => Value::Time(self.signed()?),
            other => {
                return Err(Error::Value {
                    at: self.at - 1,
                    what: format!("field type {other:#x}"),
                });
            }
        })
    }

    fn fields(&mut self) -> Result<Vec<Field>, Error> {
        let n = self.count()?;
        let mut id = 0u64;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            id = id.wrapping_add(self.unsigned()?);
            let kind = self.byte()?;
            let value = self.value(kind)?;
            out.push(Field { id, kind, value });
        }
        Ok(out)
    }
}

/// A short sketch of a field tree, for a probe showing what a reader did not
/// recognise: field ids, value shapes and small values, nested a few levels
/// deep and cut off after a few fields a level.
pub fn sketch(fields: &[Field]) -> String {
    fn short(value: &Value) -> String {
        match value {
            Value::Str(s) if s.len() > 40 => format!("{:?}...", &s[..s.floor_char_boundary(40)]),
            Value::List(items) => format!("list of {}", items.len()),
            Value::Map(entries) => format!("map of {}", entries.len()),
            Value::Ref(x) | Value::Ref2(x) => format!("ref {x:016x}"),
            other => format!("{other:?}"),
        }
    }

    fn write(fields: &[Field], depth: usize, out: &mut String) {
        if depth > 4 {
            return;
        }
        let pad = "  ".repeat(depth);
        for field in fields.iter().take(8) {
            match &field.value {
                Value::Object(inner) => {
                    out.push_str(&format!(
                        "{pad}{:016x} object ({} fields)\n",
                        field.id,
                        inner.len()
                    ));
                    write(inner, depth + 1, out);
                }
                Value::Map(entries) => {
                    let shown: Vec<String> = entries
                        .iter()
                        .take(6)
                        .map(|(key, value)| format!("{} -> {}", short(key), short(value)))
                        .collect();
                    out.push_str(&format!(
                        "{pad}{:016x} map of {}: {}\n",
                        field.id,
                        entries.len(),
                        shown.join(", ")
                    ));
                    if depth < 3 {
                        for (_, value) in entries.iter().take(3) {
                            if let Value::Object(inner) = value {
                                write(inner, depth + 1, out);
                            }
                        }
                    }
                }
                other => {
                    out.push_str(&format!("{pad}{:016x} {}\n", field.id, short(other)));
                }
            }
        }
    }

    let mut out = String::new();
    write(fields, 0, &mut out);
    out
}

/// Decodes a stream: `data_at` is where the stream's bytes sit in their
/// record (for the padding), `header_ids` how many ids its header carries.
pub fn decode(stream: &[u8], data_at: usize, header_ids: usize) -> Result<Fields, Error> {
    let mut r = R {
        b: stream,
        at: (8 - data_at % 8) % 8,
    };
    let mut ids = Vec::with_capacity(header_ids);
    for _ in 0..header_ids {
        ids.push(u64::from_le_bytes(r.take(8)?.try_into().unwrap()));
    }
    if r.at >= stream.len() {
        return Ok(Fields {
            header_ids: ids,
            class: 0,
            fields: Vec::new(),
        });
    }
    let class = r.signed()?;
    let fields = r.fields()?;
    if r.at != stream.len() {
        return Err(Error::Value {
            at: r.at,
            what: format!("{} bytes left over", stream.len() - r.at),
        });
    }
    Ok(Fields {
        header_ids: ids,
        class,
        fields,
    })
}

/// One undecoded field yielded by [`FieldCursor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawField<'a> {
    pub id: u64,
    pub kind: u8,
    /// Raw encoded value bytes (without the field id delta or kind byte).
    pub raw: &'a [u8],
}

impl<'a> RawField<'a> {
    /// Decodes this field's value into an owned [`Value`].
    pub fn decode(&self) -> Result<Value, Error> {
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        r.value(self.kind)
    }

    /// Reads an integer or enum value without allocating.
    pub fn as_int(&self) -> Option<i64> {
        if !matches!(self.kind, 2 | 5) {
            return None;
        }
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        r.signed().ok()
    }

    /// Reads an object reference (`Ref` or `Ref2`) without allocating.
    pub fn as_ref_id(&self) -> Option<u64> {
        if !matches!(self.kind, 1 | 0x0f) {
            return None;
        }
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        r.unsigned().ok()
    }

    /// Reads a UTF-8 string value without allocating when valid UTF-8.
    pub fn as_str(&self) -> Option<&'a str> {
        if self.kind != 6 {
            return None;
        }
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        let n = r.count().ok()?;
        let bytes = r.take(n).ok()?;
        std::str::from_utf8(bytes).ok()
    }

    /// Reads a string value, falling back to lossy UTF-8 conversion if needed.
    pub fn as_str_lossy(&self) -> Option<std::borrow::Cow<'a, str>> {
        if self.kind != 6 {
            return None;
        }
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        let n = r.count().ok()?;
        let bytes = r.take(n).ok()?;
        Some(String::from_utf8_lossy(bytes))
    }

    /// Appends integer/enum elements of a list field into `out` without allocating an AST.
    pub fn read_int_list(&self, out: &mut Vec<i64>) -> Result<(), Error> {
        if self.kind != 7 {
            return Ok(());
        }
        let mut r = R {
            b: self.raw,
            at: 0,
        };
        let element = r.byte()?;
        let n = r.count()?;
        let _again = r.count()?;
        for _ in 0..n {
            let _index = r.unsigned()?;
            if matches!(element, 2 | 5) {
                out.push(r.signed()?);
            } else {
                r.skip_value(element)?;
            }
        }
        Ok(())
    }
}

impl<'a> R<'a> {
    fn skip_value(&mut self, kind: u8) -> Result<(), Error> {
        match kind {
            1 | 0x0f => {
                self.unsigned()?;
            }
            2 | 5 | 0x14 | 0x15 => {
                self.signed()?;
            }
            3 => {
                self.byte()?;
            }
            4 => {
                self.take(4)?;
            }
            6 => {
                let n = self.count()?;
                self.take(n)?;
            }
            7 => {
                let element = self.byte()?;
                let n = self.count()?;
                let _again = self.count()?;
                for _ in 0..n {
                    let _index = self.unsigned()?;
                    self.skip_value(element)?;
                }
            }
            8 => {
                let (key, value) = (self.byte()?, self.byte()?);
                let n = self.count()?;
                let _again = self.count()?;
                for _ in 0..n {
                    if key == 6 {
                        let _prefix = self.byte()?;
                    }
                    self.skip_value(key)?;
                    self.skip_value(value)?;
                }
            }
            9 | 0x18 => {
                let _marker = self.byte()?;
                let n = self.count()?;
                for _ in 0..n {
                    let _id_delta = self.unsigned()?;
                    let k = self.byte()?;
                    self.skip_value(k)?;
                }
            }
            0x12 => {
                self.take(12)?;
            }
            other => {
                return Err(Error::Value {
                    at: self.at.saturating_sub(1),
                    what: format!("field type {other:#x}"),
                });
            }
        }
        Ok(())
    }
}

/// Zero-copy streaming cursor over an object's top-level GOM fields.
///
/// Yields `(id, kind, raw_slice)` via [`FieldCursor::next_field`] and skips
/// unwanted values in place without allocating [`Value`] AST nodes.
pub struct FieldCursor<'a> {
    r: R<'a>,
    class: i64,
    remaining: usize,
    current_id: u64,
}

impl<'a> FieldCursor<'a> {
    /// Opens a cursor over a decompressed field stream.
    pub fn new(stream: &'a [u8], data_at: usize, header_ids: usize) -> Result<Self, Error> {
        let mut r = R {
            b: stream,
            at: (8 - data_at % 8) % 8,
        };
        for _ in 0..header_ids {
            r.take(8)?;
        }
        if r.at >= stream.len() {
            return Ok(Self {
                r,
                class: 0,
                remaining: 0,
                current_id: 0,
            });
        }
        let class = r.signed()?;
        let remaining = r.count()?;
        Ok(Self {
            r,
            class,
            remaining,
            current_id: 0,
        })
    }

    pub fn class(&self) -> i64 {
        self.class
    }

    pub fn remaining(&self) -> usize {
        self.remaining
    }

    /// Advances to the next top-level field, returning its id, type byte, and
    /// raw encoded value slice.
    pub fn next_field(&mut self) -> Result<Option<RawField<'a>>, Error> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        let delta = self.r.unsigned()?;
        self.current_id = self.current_id.wrapping_add(delta);
        let kind = self.r.byte()?;
        let start = self.r.at;
        self.r.skip_value(kind)?;
        let raw = &self.r.b[start..self.r.at];
        Ok(Some(RawField {
            id: self.current_id,
            kind,
            raw,
        }))
    }
}

/// Scans an encoded GOM field stream with [`FieldCursor`] and decodes only the
/// top-level fields whose IDs appear in `wanted`, without allocating [`Value`]
/// AST nodes for skipped fields.
///
/// Returned fields preserve stream order and match the corresponding entries
/// from [`decode`] identically.
pub fn find_fields(
    stream: &[u8],
    data_at: usize,
    header_ids: usize,
    wanted: &[u64],
) -> Result<Vec<Field>, Error> {
    let mut cursor = FieldCursor::new(stream, data_at, header_ids)?;
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(wanted.len().min(cursor.remaining()));
    while let Some(rf) = cursor.next_field()? {
        if wanted.contains(&rf.id) {
            out.push(Field {
                id: rf.id,
                kind: rf.kind,
                value: rf.decode()?,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod sketch_tests {
    use super::*;

    #[test]
    fn a_sketch_shows_ids_shapes_and_nesting() {
        let fields = vec![
            Field {
                id: 0x10,
                kind: 4,
                value: Value::Float(1.5),
            },
            Field {
                id: 0x11,
                kind: 9,
                value: Value::Object(vec![Field {
                    id: 0x12,
                    kind: 7,
                    value: Value::List(vec![Value::Int(1)]),
                }]),
            },
            Field {
                id: 0x13,
                kind: 8,
                value: Value::Map(vec![(Value::Str("CAM1".into()), Value::Int(2))]),
            },
        ];
        let text = sketch(&fields);
        assert!(text.contains("0000000000000010 Float(1.5)"), "{text}");
        assert!(
            text.contains("0000000000000011 object (1 fields)"),
            "{text}"
        );
        assert!(text.contains("0000000000000012 list of 1"), "{text}");
        assert!(text.contains("Str(\"CAM1\") -> Int(2)"), "{text}");
    }

    #[test]
    fn field_cursor_matches_full_decode_without_allocating() {
        // Build a synthetic field stream with data_at = 0, header_ids = 1:
        // header_id (8 bytes), class = 5, count = 4:
        //   field 0x10: int (kind 2) = 42
        //   field 0x15: list of ints (kind 7, elem 2, len 2) = [7, 13]
        //   field 0x17: nested object (kind 9, marker 0, 1 field: id 1, str "skip")
        //   field 0x20: str (kind 6) = "icon_medpac"
        let mut stream = Vec::new();
        stream.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        stream.push(5); // class
        stream.push(4); // count
        // 0x10: int 42
        stream.push(0x10);
        stream.push(2);
        stream.push(42);
        // 0x15 (delta 5): list of ints [7, 13]
        stream.push(5);
        stream.push(7);
        stream.push(2); // elem kind = int
        stream.push(2); // count
        stream.push(2); // count again
        stream.push(0);
        stream.push(7);
        stream.push(1);
        stream.push(13);
        // 0x17 (delta 2): object
        stream.push(2);
        stream.push(9);
        stream.push(0); // marker
        stream.push(1); // inner count
        stream.push(1); // inner delta
        stream.push(6); // inner str
        stream.push(4); // len
        stream.extend_from_slice(b"skip");
        // 0x20 (delta 9): str "icon_medpac"
        stream.push(9);
        stream.push(6);
        stream.push(11);
        stream.extend_from_slice(b"icon_medpac");

        let decoded = decode(&stream, 0, 1).unwrap();
        let mut cursor = FieldCursor::new(&stream, 0, 1).unwrap();
        assert_eq!(cursor.class(), decoded.class);
        assert_eq!(cursor.remaining(), decoded.fields.len());

        let mut seen = Vec::new();
        let mut list_buf = Vec::new();
        while let Some(rf) = cursor.next_field().unwrap() {
            if rf.id == 0x10 {
                assert_eq!(rf.as_int(), Some(42));
            } else if rf.id == 0x15 {
                rf.read_int_list(&mut list_buf).unwrap();
                assert_eq!(list_buf, vec![7, 13]);
            } else if rf.id == 0x20 {
                assert_eq!(rf.as_str(), Some("icon_medpac"));
            }
            seen.push((rf.id, rf.kind, rf.decode().unwrap()));
        }
        assert_eq!(cursor.remaining(), 0);
        let expected: Vec<_> = decoded
            .fields
            .into_iter()
            .map(|f| (f.id, f.kind, f.value))
            .collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn find_fields_matches_full_decode_for_selected_ids() {
        // Stream with data_at = 3 (requires 5 bytes of 8-byte alignment padding),
        // 2 header ids, and a mix of scalar, list, map, nested object, vec3, and ref fields.
        let mut stream = vec![0u8; 5]; // (8 - 3 % 8) % 8 == 5
        stream.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        stream.extend_from_slice(&0x1112_1314_1516_1718u64.to_le_bytes());
        stream.push(9); // class
        stream.push(6); // field count

        // 0x10: Ref (kind 1)
        stream.push(0x10);
        stream.push(1);
        stream.push(0xc9); // 2-byte unsigned
        stream.extend_from_slice(&0x1234u16.to_be_bytes());

        // 0x14 (delta 4): Map<Str, Int> (kind 8)
        stream.push(4);
        stream.push(8);
        stream.push(6); // key = str
        stream.push(2); // val = int
        stream.push(1); // count
        stream.push(1); // count again
        stream.push(0); // str key prefix
        stream.push(3); // len
        stream.extend_from_slice(b"key");
        stream.push(77); // int value

        // 0x18 (delta 4): Vec3 (kind 0x12)
        stream.push(4);
        stream.push(0x12);
        for v in [1.25f32, -2.5, 3.75] {
            stream.extend_from_slice(&v.to_le_bytes());
        }

        // 0x20 (delta 8): Nested object (kind 9)
        stream.push(8);
        stream.push(9);
        stream.push(0); // marker
        stream.push(1); // inner count
        stream.push(0x05); // inner id
        stream.push(6); // str
        stream.push(5); // len
        stream.extend_from_slice(b"inner");

        // 0x25 (delta 5): Str (kind 6)
        stream.push(5);
        stream.push(6);
        stream.push(6);
        stream.extend_from_slice(b"target");

        // 0x30 (delta 0x0b): Float (kind 4)
        stream.push(0x0b);
        stream.push(4);
        stream.extend_from_slice(&4.5f32.to_le_bytes());

        let full = decode(&stream, 3, 2).unwrap();

        // Requesting a subset in arbitrary order returns matching fields in stream order.
        let wanted = [0x30, 0x14, 0x25, 0x9999];
        let found = find_fields(&stream, 3, 2, &wanted).unwrap();
        let expected: Vec<Field> = full
            .fields
            .iter()
            .filter(|f| wanted.contains(&f.id))
            .cloned()
            .collect();
        assert_eq!(found, expected);
        assert_eq!(found.len(), 3);

        // Requesting every field matches decode() completely.
        let all_ids: Vec<u64> = full.fields.iter().map(|f| f.id).collect();
        let all_found = find_fields(&stream, 3, 2, &all_ids).unwrap();
        assert_eq!(all_found, full.fields);

        // Requesting no fields returns empty without error.
        assert!(find_fields(&stream, 3, 2, &[]).unwrap().is_empty());

        // Requesting absent fields returns empty without error.
        assert!(find_fields(&stream, 3, 2, &[0xdead_beef]).unwrap().is_empty());
    }
}
