//! Writes records the way SWTOR's buckets hold them, for tests and tools.

use super::fields::{Field, Fields, Value};

/// A bucket's bytes around already-built records.
pub fn bucket_of(records: &[Vec<u8>]) -> Vec<u8> {
    let mut bucket = b"PBUK".to_vec();
    bucket.extend(2u16.to_le_bytes());
    bucket.extend(5u16.to_le_bytes());
    bucket.extend(12u32.to_le_bytes());
    bucket.extend(b"DBLB");
    bucket.extend(2u32.to_le_bytes());
    bucket.extend(0u32.to_le_bytes());
    bucket.extend(0u32.to_le_bytes());
    bucket.extend(b"DBLB");
    bucket.extend(2u32.to_le_bytes());
    for record in records {
        bucket.extend(record);
        // Aligned from where the records start (36), as in real buckets.
        while !(bucket.len() - 36).is_multiple_of(8) {
            bucket.push(0);
        }
    }
    bucket.extend(0u32.to_le_bytes());
    bucket
}

/// One bucket record: its id, its name at 40, and its fields as the game
/// stores them, from the record's data offset on.
pub fn bucket_record(id: u64, name: &str, fields: &Fields) -> Vec<u8> {
    const NAME_AT: usize = 40;
    let data_at = NAME_AT + name.len() + 1;
    let mut record = vec![0; NAME_AT];
    record[8..16].copy_from_slice(&id.to_le_bytes());
    record[16..18].copy_from_slice(&15u16.to_le_bytes());
    record[18..20].copy_from_slice(&(data_at as u16).to_le_bytes());
    record[20..22].copy_from_slice(&(NAME_AT as u16).to_le_bytes());
    record.extend(name.as_bytes());
    record.push(0);
    let stream = field_stream(fields, data_at);
    record.extend(miniz_oxide::deflate::compress_to_vec_zlib(&stream, 6));
    let len = record.len() as u32;
    record[0..4].copy_from_slice(&len.to_le_bytes());
    record
}

/// A record's field stream as the game stores it: padding up to where the
/// stream sits in its record, its class, its field count, then the fields
/// with their ids as differences (none of these carry header ids).
fn field_stream(fields: &Fields, data_at: usize) -> Vec<u8> {
    let mut out = vec![0; (8 - data_at % 8) % 8];
    number(&mut out, fields.class);
    stream_fields(&mut out, &fields.fields);
    out
}

/// The field count, then each field's id (a difference from the last),
/// its type byte and its value. Ids go out in order, as the reader reads
/// them.
fn stream_fields(out: &mut Vec<u8>, fields: &[Field]) {
    let mut ordered: Vec<&Field> = fields.iter().collect();
    ordered.sort_by_key(|field| field.id);
    number(out, ordered.len() as i64);
    let mut previous = 0;
    for field in ordered {
        number(out, (field.id - previous) as i64);
        previous = field.id;
        out.push(kind_of(&field.value));
        stream_value(out, &field.value);
    }
}

/// The type byte the reader expects for a value.
fn kind_of(value: &Value) -> u8 {
    match value {
        Value::Ref(_) => 1,
        Value::Int(_) => 2,
        Value::Bool(_) => 3,
        Value::Float(_) => 4,
        Value::Enum(_) => 5,
        Value::Str(_) => 6,
        Value::List(_) => 7,
        Value::Map(_) => 8,
        Value::Object(_) => 9,
        Value::Ref2(_) => 0x0f,
        Value::Vec3(_) => 0x12,
        Value::Time(_) => 0x14,
    }
}

/// A number as the stream stores it: one byte below 0xc0, else a lead byte
/// and its big-endian magnitude.
fn number(out: &mut Vec<u8>, n: i64) {
    let magnitude = n.unsigned_abs();
    let len = (64 - magnitude.leading_zeros() as usize).div_ceil(8);
    if n >= 0 && magnitude < 0xc0 {
        out.push(magnitude as u8);
        return;
    }
    out.push(if n < 0 { 0xbf + len } else { 0xc7 + len } as u8);
    out.extend_from_slice(&magnitude.to_be_bytes()[8 - len..]);
}

/// A value's bytes after its type byte (for list and map elements, whose
/// type is written once for the whole shape).
fn stream_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Ref(id) | Value::Ref2(id) => number(out, *id as i64),
        Value::Int(i) | Value::Enum(i) | Value::Time(i) => number(out, *i),
        Value::Bool(b) => out.push(*b as u8),
        Value::Float(f) => out.extend_from_slice(&f.to_le_bytes()),
        Value::Vec3(v) => {
            for x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        Value::Str(s) => {
            number(out, s.len() as i64);
            out.extend_from_slice(s.as_bytes());
        }
        Value::List(items) => {
            out.push(items.first().map_or(2, kind_of));
            number(out, items.len() as i64);
            number(out, items.len() as i64);
            for (i, item) in items.iter().enumerate() {
                number(out, i as i64);
                stream_value(out, item);
            }
        }
        Value::Map(entries) => {
            let (key, value) = match entries.first() {
                Some((key, value)) => (kind_of(key), kind_of(value)),
                None => (6, 2),
            };
            out.push(key);
            out.push(value);
            number(out, entries.len() as i64);
            number(out, entries.len() as i64);
            for (k, v) in entries {
                if key == 6 {
                    out.push(0); // string keys carry a prefix byte
                }
                stream_value(out, k);
                stream_value(out, v);
            }
        }
        Value::Object(fields) => {
            out.push(0); // marker byte
            stream_fields(out, fields);
        }
    }
}
