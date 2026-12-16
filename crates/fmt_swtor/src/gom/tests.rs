//! Made-up files in the layouts the readers expect.

use super::*;

fn pad8(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(8) {
        v.push(0);
    }
}

/// A bucket record with its fields already compressed.
fn bucket_record_raw(id: u64, name: &str, stored: &[u8]) -> Vec<u8> {
    let name_at = 24u16;
    let data_at = name_at as usize + name.len() + 1;
    let mut r = vec![0u8; 24];
    r[8..16].copy_from_slice(&id.to_le_bytes());
    r[16..18].copy_from_slice(&15u16.to_le_bytes());
    r[18..20].copy_from_slice(&(data_at as u16).to_le_bytes());
    r[20..22].copy_from_slice(&name_at.to_le_bytes());
    r.extend(name.as_bytes());
    r.push(0);
    r.extend(stored);
    let len = r.len() as u32;
    r[0..4].copy_from_slice(&len.to_le_bytes());
    r
}

/// A bucket record: id, name, and zlib-compressed fields.
fn bucket_record(id: u64, name: &str, fields: &[u8]) -> Vec<u8> {
    let z = miniz_oxide::deflate::compress_to_vec_zlib(fields, 6);
    bucket_record_raw(id, name, &z)
}

fn bucket(records: &[Vec<u8>]) -> Vec<u8> {
    let mut b = b"PBUK".to_vec();
    b.extend(2u16.to_le_bytes());
    b.extend(5u16.to_le_bytes());
    b.extend(12u32.to_le_bytes());
    b.extend(b"DBLB");
    b.extend(2u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(b"DBLB");
    b.extend(2u32.to_le_bytes());
    for r in records {
        b.extend(r);
        // Aligned from where the records start (36), as in real buckets.
        while !(b.len() - bucket::RECORDS_AT).is_multiple_of(8) {
            b.push(0);
        }
    }
    b.extend(0u32.to_le_bytes());
    b
}

#[test]
fn reads_a_bucket() {
    let file = bucket(&[
        bucket_record(7, "abl.test.strike", b"field values"),
        bucket_record(8, "npc.test.dummy", b"more"),
    ]);
    let nodes = bucket::read(&file).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].name, "abl.test.strike");
    assert_eq!(nodes[0].kind(), "abl");
    assert_eq!(nodes[0].id, 7);
    assert_eq!(nodes[0].stream().unwrap(), b"field values");
    assert_eq!(nodes[1].kind(), "npc");
}

#[test]
fn reads_a_zstd_bucket_record() {
    let fields = b"zstd field values";
    let z = zstd::bulk::compress(fields, 1).unwrap();
    let file = bucket(&[bucket_record_raw(9, "npc.test.zstd", &z)]);
    let nodes = bucket::read(&file).unwrap();
    assert_eq!(nodes.len(), 1);
    assert!(nodes[0].raw.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]));
    assert_eq!(nodes[0].stream().unwrap(), fields);
}

#[test]
fn reads_a_record_the_flag_calls_compressed_but_is_stored() {
    // The newest buckets set bit 0 on records they leave as they are, and
    // those records start with the stream's own zero padding, not 0x78.
    let stored = b"\0\0\x0d\x05field values";
    let file = bucket(&[bucket_record_raw(10, "npp.test.stored", stored)]);
    let nodes = bucket::read(&file).unwrap();
    assert!(nodes[0].compressed);
    assert_eq!(nodes[0].stream().unwrap(), stored);
}

#[test]
fn reads_a_prototype() {
    let mut f = b"PROT".to_vec();
    f.extend(2u16.to_le_bytes());
    f.extend(5u16.to_le_bytes());
    f.extend(0xE000_0001_2345_6789u64.to_le_bytes());
    let name = b"cnv.test.hello\0";
    f.extend((name.len() as u32).to_le_bytes());
    f.extend(name);
    f.extend([0u8; prototype::FIELDS_AFTER_NAME]);
    f.extend(b"fields");
    let n = prototype::read(&f).unwrap();
    assert_eq!(
        (n.id, n.name, n.raw),
        (0xE000_0001_2345_6789, "cnv.test.hello", &b"fields"[..])
    );
}

#[test]
fn reads_schema_enums() {
    // One enum record: 30-byte head, names, then the offset table.
    let names = ["NONE", "TOP", "BOTTOM"];
    let mut r = vec![0u8; 30];
    r[16..18].copy_from_slice(&146u16.to_le_bytes());
    let mut offsets = vec![];
    for n in names {
        offsets.push(r.len() as u16);
        r.extend(n.as_bytes());
        r.push(0);
    }
    let table = r.len() as u16;
    for o in offsets {
        r.extend(o.to_le_bytes());
    }
    r[24..26].copy_from_slice(&(names.len() as u16).to_le_bytes());
    r[26..28].copy_from_slice(&table.to_le_bytes());
    r[4..12].copy_from_slice(&42u64.to_le_bytes());
    let len = r.len() as u32;
    r[0..4].copy_from_slice(&len.to_le_bytes());
    let mut file = b"DBLB".to_vec();
    file.extend(2u32.to_le_bytes());
    file.extend(&r);
    pad8(&mut file);
    file.extend(0u32.to_le_bytes());
    let recs = schema::read(&file).unwrap();
    assert_eq!(recs.len(), 1);
    assert_eq!(schema::kind(&recs[0]), schema::Kind::Enum);
    assert_eq!(schema::enum_values(&recs[0]).unwrap(), names);
}

// --- Field streams: a small encoder, and the decoder reading it back ---

use super::fields::{Field, Value, decode};

fn num(out: &mut Vec<u8>, v: i128) {
    let m = v.unsigned_abs() as u64;
    if v >= 0 && m < 0xc0 {
        out.push(m as u8);
        return;
    }
    let bytes: Vec<u8> = m
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    let len = bytes.len().max(1);
    out.push(if v < 0 {
        0xbf + len as u8
    } else {
        0xc7 + len as u8
    });
    out.extend(if bytes.is_empty() { vec![0] } else { bytes });
}

fn put(out: &mut Vec<u8>, kind: u8, v: &Value) {
    match v {
        Value::Ref(x) | Value::Ref2(x) => num(out, *x as i128),
        Value::Int(x) | Value::Enum(x) | Value::Time(x) => num(out, *x as i128),
        Value::Bool(b) => out.push(*b as u8),
        Value::Float(f) => out.extend(f.to_le_bytes()),
        Value::Vec3(v) => v.iter().for_each(|f| out.extend(f.to_le_bytes())),
        Value::Str(s) => {
            num(out, s.len() as i128);
            out.extend(s.as_bytes());
        }
        Value::List(items) => {
            let element = if items.is_empty() {
                2
            } else {
                kind_of(&items[0])
            };
            out.push(element);
            num(out, items.len() as i128);
            num(out, items.len() as i128);
            for (i, x) in items.iter().enumerate() {
                num(out, i as i128 + 1);
                put(out, element, x);
            }
        }
        Value::Map(entries) => {
            let (k, v) = entries
                .first()
                .map_or((6, 2), |(k, v)| (kind_of(k), kind_of(v)));
            out.push(k);
            out.push(v);
            num(out, entries.len() as i128);
            num(out, entries.len() as i128);
            for (key, value) in entries {
                if k == 6 {
                    out.push(0xd2);
                }
                put(out, k, key);
                put(out, v, value);
            }
        }
        Value::Object(fields) => {
            out.push(8);
            put_fields(out, fields);
        }
    }
    let _ = kind;
}

fn kind_of(v: &Value) -> u8 {
    match v {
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

fn put_fields(out: &mut Vec<u8>, fields: &[Field]) {
    num(out, fields.len() as i128);
    let mut last = 0u64;
    for f in fields {
        num(out, (f.id - last) as i128);
        last = f.id;
        out.push(f.kind);
        put(out, f.kind, &f.value);
    }
}

fn field(id: u64, value: Value) -> Field {
    Field {
        id,
        kind: kind_of(&value),
        value,
    }
}

#[test]
fn decodes_every_field_type() {
    let fields = vec![
        field(0x4000_0000_0000_0010, Value::Enum(30)),
        field(0x4000_0000_0000_0020, Value::Int(-1)),
        field(0x4000_0000_0000_0030, Value::Int(1_500)),
        field(0x4000_0000_0000_0031, Value::Ref(0xE000_0196_BF63_FF2F)),
        field(0x4000_0000_0000_0040, Value::Bool(true)),
        field(0x4000_0000_0000_0050, Value::Float(1.2)),
        field(
            0x4000_0000_0000_0060,
            Value::Str("Can't do that now.".into()),
        ),
        field(0x4000_0000_0000_0070, Value::Vec3([1.0, 2.0, 3.0])),
        field(0x4000_0000_0000_0080, Value::Time(1_500)),
        field(0x4000_0000_0000_0090, Value::Ref2(0xE000_0000_0000_0001)),
        field(
            0x4000_0000_0000_00A0,
            Value::List(vec![Value::Object(vec![field(
                0x4000_0000_0000_0001,
                Value::Int(5),
            )])]),
        ),
        field(
            0x4000_0000_0000_00B0,
            Value::Map(vec![(Value::Str("On Use".into()), Value::Int(-7))]),
        ),
    ];
    // Data at record offset 106: padding to 112 is 6 zero bytes; one header id.
    let mut stream = vec![0u8; 6];
    stream.extend(0x4000_0004_BCCA_E2B3u64.to_le_bytes());
    num(&mut stream, 0x5d);
    put_fields(&mut stream, &fields);
    let decoded = decode(&stream, 106, 1).unwrap();
    assert_eq!(decoded.header_ids, [0x4000_0004_BCCA_E2B3]);
    assert_eq!(decoded.class, 0x5d);
    assert_eq!(decoded.fields, fields);
}

#[test]
fn rejects_what_it_doesnt_know() {
    let mut stream = vec![];
    num(&mut stream, 1); // class
    stream.extend([1, 1, 0x63]); // one field, id 1, type 0x63
    assert!(matches!(decode(&stream, 0, 0), Err(Error::Value { .. })));
    // Leftover bytes are an error, not silently ignored.
    let mut stream = vec![];
    num(&mut stream, 1);
    stream.extend([0, 0xFF]);
    assert!(matches!(decode(&stream, 0, 0), Err(Error::Value { .. })));
}

#[test]
fn decodes_empty_stream_d0_and_types_15_and_18() {
    assert!(decode(&[], 168, 0).unwrap().fields.is_empty());
    assert!(decode(&[0, 0, 0], 85, 0).unwrap().fields.is_empty());

    // class=1, 3 fields: (1, 0x15, 42), (2, 2, 0xd0), (3, 0x18, object(1 field: id 1, int 7))
    let stream = [
        1, 3, // class=1, 3 fields
        1, 0x15, 42, // field 1: type 0x15, value 42
        1, 2, 0xd0, // field 2: type 2, lead 0xd0
        1, 0x18, 3, 1, 1, 2, 7, // field 3: type 0x18, marker 3, 1 field (id 1, int 7)
    ];
    let decoded = decode(&stream, 0, 0).unwrap();
    assert_eq!(decoded.fields.len(), 3);
    assert_eq!(decoded.fields[0].value, Value::Time(42));
    assert_eq!(decoded.fields[1].value, Value::Int(0));
    assert_eq!(
        decoded.fields[2].value,
        Value::Object(vec![Field {
            id: 1,
            kind: 2,
            value: Value::Int(7),
        }])
    );
}
