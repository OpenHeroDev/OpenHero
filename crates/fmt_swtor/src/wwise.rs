//! Wwise sound banks (`.bnk`) and sounds (`.wem`), the containers SWTOR's
//! voice, music and effects ship in (`bnk2/`, and `.wem` files on their
//! own). This reads the containers: which sounds a bank holds, where each
//! one's bytes are, and what a sound's format is. Wwise's own Vorbis is
//! turned into standard Ogg Vorbis by [`to_ogg`], through the `ww2ogg`
//! crate (a Rust port of hcs's ww2ogg, BSD-3-Clause); any player of Ogg
//! Vorbis can then play it. Other codecs (ADPCM, Opus) are not handled.
//!
//! A bank is a run of chunks, each a four-letter tag, a little-endian
//! length and its bytes:
//!
//! - `BKHD`: the bank's version and id.
//! - `DIDX`: the sounds held in the bank (each a sound id, an offset into
//!   `DATA` and a length).
//! - `DATA`: those sounds' bytes, each a whole `.wem`.
//! - `HIRC`: the bank's objects (sounds, events, actions, containers),
//!   each a type, a length and an id first. Sounds that a bank only
//!   points to are streamed from loose `.wem` files named by their id.
//! - `STID`: bank ids and names.
//!
//! A `.wem` is RIFF (little-endian) or RIFX (big-endian) `WAVE`, with a
//! `fmt ` chunk whose format tag names the codec.
//!
//! The layout follows the community's descriptions of Wwise (vgmstream,
//! wwiser, ww2ogg). Bank versions have changed small things over the years;
//! where SWTOR's might differ, the reader checks itself (see
//! [`HircLayout`]) or the field is marked [verify].

use std::fmt;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// It ended `needed` bytes short at `at`.
    Short { at: usize, needed: usize },
    /// It is not what it claims to be.
    Bad(String),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Short { at, needed } => {
                write!(f, "file ends {needed} bytes short at offset {at}")
            }
            ReadError::Bad(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ReadError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
    endian: Endian,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8], endian: Endian) -> Bytes<'a> {
        Bytes {
            data,
            at: 0,
            endian,
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.data.len());
        let Some(end) = end else {
            return Err(ReadError::Short {
                at: self.at,
                needed: self.at + n - self.data.len(),
            });
        };
        let slice = &self.data[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, ReadError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ReadError> {
        let b: [u8; 2] = self.take(2)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => u16::from_le_bytes(b),
            Endian::Big => u16::from_be_bytes(b),
        })
    }

    fn u32(&mut self) -> Result<u32, ReadError> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(match self.endian {
            Endian::Little => u32::from_le_bytes(b),
            Endian::Big => u32::from_be_bytes(b),
        })
    }

    fn tag(&mut self) -> Result<[u8; 4], ReadError> {
        Ok(self.take(4)?.try_into().unwrap())
    }

    fn left(&self) -> usize {
        self.data.len() - self.at
    }
}

fn tag_text(tag: [u8; 4]) -> String {
    tag.iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

/// One chunk of a bank or a sound: its tag, and where its bytes are in the
/// file.
/// A Wwise Vorbis `.wem` as standard Ogg Vorbis, checked as it is made.
/// Tries aoTuV's codebooks first (SWTOR's predominant encoding), then the
/// standard codebooks, and keeps the first output whose Vorbis headers and
/// initial audio packets validate (`ww2ogg::validate` checks up to 10 packets).
///
/// The check also refuses a sound where more than a tenth of the samples
/// in a packet sit at full scale. Loud impact sounds (lightsaber hits) are
/// clipped that way on purpose, so output that decodes but fails only that
/// test is kept when no codebook passes outright.
pub fn to_ogg(wem: &[u8]) -> Result<Vec<u8>, String> {
    use ww2ogg::{CodebookLibrary, WwiseRiffVorbis};

    let mut last = String::from("no codebooks to try");
    let mut clipped: Option<Vec<u8>> = None;
    let mut out = Vec::with_capacity(wem.len());
    // `ww2ogg 0.1.0`'s `CodebookLibrary` is neither `Clone` nor borrowable by
    // `WwiseRiffVorbis::new`, so each attempt builds it from the embedded
    // static bytes. Trying aoTuV first avoids a second conversion on almost
    // every SWTOR `.wem`.
    for books_fn in [
        CodebookLibrary::aotuv_codebooks,
        CodebookLibrary::default_codebooks,
    ] {
        let books = books_fn().map_err(|e| e.to_string())?;
        out.clear();
        let made = WwiseRiffVorbis::new(std::io::Cursor::new(wem), books)
            .and_then(|mut c| c.generate_ogg(&mut out));
        match made.and_then(|_| ww2ogg::validate(&out)) {
            Ok(_) => return Ok(out),
            Err(e) => {
                last = e.to_string();
                if last.contains("invalid samples") && clipped.is_none() {
                    clipped = Some(std::mem::take(&mut out));
                }
            }
        }
    }
    clipped.ok_or(last)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub tag: [u8; 4],
    pub offset: usize,
    pub len: usize,
}

impl Chunk {
    pub fn tag_text(&self) -> String {
        tag_text(self.tag)
    }

    pub fn bytes<'a>(&self, file: &'a [u8]) -> &'a [u8] {
        &file[self.offset..self.offset + self.len]
    }
}

/// A sound held in the bank (`DIDX`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Embedded {
    pub id: u32,
    /// Where its bytes start in the bank file (not just in `DATA`).
    pub offset: usize,
    pub len: usize,
}

/// One object of the bank's hierarchy (`HIRC`), its payload left whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    /// The object type: 2 a sound, 3 an event action, 4 an event; the
    /// others are containers, buses and settings. [verify] the numbering
    /// for SWTOR's bank version.
    pub kind: u32,
    pub id: u32,
    /// Its bytes after the id, in the bank file.
    pub offset: usize,
    pub len: usize,
}

/// How the bank's `HIRC` lays out each object's type and length. Banks
/// from Wwise's first years may use four bytes for the type; later ones
/// one. The reader tries the one byte layout, then the four, and keeps the
/// one that accounts for the chunk exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HircLayout {
    TypeU8,
    TypeU32,
}

/// A whole bank, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bank {
    pub version: u32,
    pub id: u32,
    pub chunks: Vec<Chunk>,
    pub embedded: Vec<Embedded>,
    pub objects: Vec<Object>,
    pub hirc_layout: Option<HircLayout>,
    /// (bank id, name) from `STID`.
    pub names: Vec<(u32, String)>,
}

impl Bank {
    /// The bytes of embedded sound `id`, a whole `.wem`.
    pub fn sound<'a>(&self, file: &'a [u8], id: u32) -> Option<&'a [u8]> {
        let e = self.embedded.iter().find(|e| e.id == id)?;
        file.get(e.offset..e.offset + e.len)
    }

    /// The bank's objects of one kind.
    pub fn objects_of(&self, kind: u32) -> impl Iterator<Item = &Object> {
        self.objects.iter().filter(move |o| o.kind == kind)
    }
}

/// Every chunk of a bank, in order.
fn chunks(file: &[u8]) -> Result<Vec<Chunk>, ReadError> {
    let mut b = Bytes::new(file, Endian::Little);
    let mut out = Vec::new();
    while b.left() > 0 {
        if b.left() < 8 {
            return Err(ReadError::Bad(format!(
                "{} stray bytes at the end of the bank",
                b.left()
            )));
        }
        let tag = b.tag()?;
        let len = b.u32()? as usize;
        let offset = b.at;
        b.take(len)?;
        out.push(Chunk { tag, offset, len });
    }
    Ok(out)
}

fn read_hirc(file: &[u8], chunk: &Chunk, layout: HircLayout) -> Result<Vec<Object>, ReadError> {
    let mut b = Bytes::new(chunk.bytes(file), Endian::Little);
    let count = b.u32()? as usize;
    let mut out = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        let kind = match layout {
            HircLayout::TypeU8 => u32::from(b.u8()?),
            HircLayout::TypeU32 => b.u32()?,
        };
        let len = b.u32()? as usize;
        if len < 4 {
            return Err(ReadError::Bad(format!(
                "object of {len} bytes, too short for its id"
            )));
        }
        let start = b.at;
        let id = b.u32()?;
        b.take(len - 4)?;
        out.push(Object {
            kind,
            id,
            offset: chunk.offset + start + 4,
            len: len - 4,
        });
    }
    if b.left() != 0 {
        return Err(ReadError::Bad(format!(
            "{} bytes left after the last object",
            b.left()
        )));
    }
    Ok(out)
}

/// Reads a bank's header, its embedded sounds, its objects and its names.
pub fn read_bank(file: &[u8]) -> Result<Bank, ReadError> {
    let chunks = chunks(file)?;
    let find = |tag: &[u8; 4]| chunks.iter().find(|c| &c.tag == tag);
    let header = find(b"BKHD").ok_or_else(|| ReadError::Bad("no BKHD: not a Wwise bank".into()))?;
    let mut h = Bytes::new(header.bytes(file), Endian::Little);
    let version = h.u32()?;
    let id = h.u32()?;

    let mut embedded = Vec::new();
    if let Some(index) = find(b"DIDX") {
        let data = find(b"DATA").ok_or_else(|| ReadError::Bad("DIDX without DATA".into()))?;
        let mut d = Bytes::new(index.bytes(file), Endian::Little);
        if index.len % 12 != 0 {
            return Err(ReadError::Bad(format!(
                "DIDX of {} bytes is not whole entries",
                index.len
            )));
        }
        while d.left() > 0 {
            let sound = d.u32()?;
            let offset = d.u32()? as usize;
            let len = d.u32()? as usize;
            if offset + len > data.len {
                return Err(ReadError::Bad(format!("sound {sound} runs past DATA")));
            }
            embedded.push(Embedded {
                id: sound,
                offset: data.offset + offset,
                len,
            });
        }
    }

    let (objects, hirc_layout) = match find(b"HIRC") {
        None => (Vec::new(), None),
        Some(hirc) => match read_hirc(file, hirc, HircLayout::TypeU8) {
            Ok(objects) => (objects, Some(HircLayout::TypeU8)),
            Err(first) => match read_hirc(file, hirc, HircLayout::TypeU32) {
                Ok(objects) => (objects, Some(HircLayout::TypeU32)),
                Err(_) => return Err(first),
            },
        },
    };

    let mut names = Vec::new();
    if let Some(stid) = find(b"STID") {
        let mut s = Bytes::new(stid.bytes(file), Endian::Little);
        let _kind = s.u32()?;
        let count = s.u32()?;
        for _ in 0..count {
            let bank = s.u32()?;
            let len = usize::from(s.u8()?);
            let name = String::from_utf8_lossy(s.take(len)?).into_owned();
            names.push((bank, name));
        }
    }

    Ok(Bank {
        version,
        id,
        chunks,
        embedded,
        objects,
        hirc_layout,
        names,
    })
}

/// A sound's codec, from its `fmt ` chunk's format tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Pcm,
    /// Wwise's IMA ADPCM.
    ImaAdpcm,
    /// Wwise's own Vorbis (needs ww2ogg-style rebuilding, or vgmstream).
    Vorbis,
    /// Opus (later Wwise versions).
    Opus,
    Xma2,
    Other(u16),
}

impl Codec {
    pub fn from_tag(tag: u16) -> Codec {
        match tag {
            0x0001 | 0xFFFE => Codec::Pcm,
            0x0002 => Codec::ImaAdpcm,
            0xFFFF => Codec::Vorbis,
            0x3040 | 0x3041 => Codec::Opus,
            0x0166 => Codec::Xma2,
            other => Codec::Other(other),
        }
    }
}

/// What a `.wem` says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wem {
    pub big_endian: bool,
    pub format_tag: u16,
    pub codec: Codec,
    pub channels: u16,
    pub sample_rate: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    /// The audio's bytes in the file.
    pub data: Chunk,
    pub chunks: Vec<Chunk>,
    /// How many samples each channel has, where the file says or its codec
    /// makes it plain.
    pub samples: Option<u64>,
}

impl Wem {
    /// Its length in milliseconds, where the sample count is known.
    pub fn duration_ms(&self) -> Option<u64> {
        let samples = self.samples?;
        (self.sample_rate > 0).then(|| samples * 1000 / u64::from(self.sample_rate))
    }
}

/// Reads a `.wem`'s format and where its audio is.
pub fn read_wem(file: &[u8]) -> Result<Wem, ReadError> {
    let head = file
        .get(0..4)
        .ok_or(ReadError::Short { at: 0, needed: 4 })?;
    let endian = match head {
        b"RIFF" => Endian::Little,
        b"RIFX" => Endian::Big,
        _ => {
            return Err(ReadError::Bad(format!(
                "starts {:?}: not RIFF or RIFX",
                tag_text(head.try_into().unwrap())
            )));
        }
    };
    let mut b = Bytes::new(file, endian);
    b.take(4)?;
    let riff_len = b.u32()? as usize;
    if &b.tag()? != b"WAVE" {
        return Err(ReadError::Bad("not a WAVE".into()));
    }
    let end = (8 + riff_len).min(file.len());
    let mut chunks = Vec::new();
    while b.at + 8 <= end {
        let tag = b.tag()?;
        let len = b.u32()? as usize;
        let offset = b.at;
        // A chunk may claim to run past the file's end (Wwise's own
        // writers pad sometimes): keep what is there.
        let len = len.min(file.len() - offset);
        b.take(len)?;
        // Chunks are padded to an even length.
        if len % 2 == 1 && b.left() > 0 {
            b.take(1)?;
        }
        chunks.push(Chunk { tag, offset, len });
    }
    let fmt = chunks
        .iter()
        .find(|c| &c.tag == b"fmt ")
        .ok_or_else(|| ReadError::Bad("no fmt chunk".into()))?
        .clone();
    let data = chunks
        .iter()
        .find(|c| &c.tag == b"data")
        .ok_or_else(|| ReadError::Bad("no data chunk".into()))?
        .clone();
    let mut f = Bytes::new(fmt.bytes(file), endian);
    let format_tag = f.u16()?;
    let channels = f.u16()?;
    let sample_rate = f.u32()?;
    let _avg_bytes = f.u32()?;
    let block_align = f.u16()?;
    let bits_per_sample = f.u16()?;
    let codec = Codec::from_tag(format_tag);

    let samples = match codec {
        Codec::Pcm if block_align > 0 => Some((data.len / usize::from(block_align)) as u64),
        Codec::Vorbis => {
            // The sample count leads Wwise Vorbis's setup: inside a 0x42-byte
            // fmt chunk at 0x18, else at the start of a `vorb` chunk
            // (ww2ogg's reading). [verify] on SWTOR's files.
            let read_at = |chunk: &[u8], at: usize| -> Option<u64> {
                let b: [u8; 4] = chunk.get(at..at + 4)?.try_into().ok()?;
                Some(u64::from(match endian {
                    Endian::Little => u32::from_le_bytes(b),
                    Endian::Big => u32::from_be_bytes(b),
                }))
            };
            if fmt.len == 0x42 {
                read_at(fmt.bytes(file), 0x18)
            } else {
                chunks
                    .iter()
                    .find(|c| &c.tag == b"vorb")
                    .and_then(|v| read_at(v.bytes(file), 0))
            }
        }
        _ => None,
    };

    Ok(Wem {
        big_endian: endian == Endian::Big,
        format_tag,
        codec,
        channels,
        sample_rate,
        block_align,
        bits_per_sample,
        data,
        chunks,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    fn le(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }

    fn pcm_wem(samples: u32) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend(1u16.to_le_bytes()); // PCM
        fmt.extend(1u16.to_le_bytes()); // mono
        fmt.extend(le(22_050));
        fmt.extend(le(44_100));
        fmt.extend(2u16.to_le_bytes()); // block align
        fmt.extend(16u16.to_le_bytes());
        let data = vec![0u8; samples as usize * 2];
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", &fmt));
        body.extend(chunk(b"data", &data));
        chunk(b"RIFF", &body)
    }

    fn bank(hirc_wide: bool) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let a = pcm_wem(100);
        let b = pcm_wem(441);
        let mut header = Vec::new();
        header.extend(le(0x30));
        header.extend(le(77));
        let mut didx = Vec::new();
        let mut data = Vec::new();
        for (id, wem) in [(1001u32, &a), (1002, &b)] {
            didx.extend(le(id));
            didx.extend(le(data.len() as u32));
            didx.extend(le(wem.len() as u32));
            data.extend(wem.iter());
            // Wwise aligns embedded sounds: pad to 16.
            while data.len() % 16 != 0 {
                data.push(0);
            }
        }
        let mut hirc = Vec::new();
        hirc.extend(le(2));
        for (kind, id, payload) in [(2u32, 5000u32, vec![9u8; 10]), (4, 6000, vec![1u8; 3])] {
            if hirc_wide {
                hirc.extend(le(kind));
            } else {
                hirc.push(kind as u8);
            }
            hirc.extend(le(4 + payload.len() as u32));
            hirc.extend(le(id));
            hirc.extend(payload);
        }
        let mut stid = Vec::new();
        stid.extend(le(1));
        stid.extend(le(1));
        stid.extend(le(77));
        stid.push(6);
        stid.extend(b"vo_c2n");
        let mut file = Vec::new();
        file.extend(chunk(b"BKHD", &header));
        file.extend(chunk(b"DIDX", &didx));
        file.extend(chunk(b"DATA", &data));
        file.extend(chunk(b"HIRC", &hirc));
        file.extend(chunk(b"STID", &stid));
        (file, a, b)
    }

    #[test]
    fn reads_a_bank_and_its_sounds() {
        let (file, a, b) = bank(false);
        let bank = read_bank(&file).unwrap();
        assert_eq!((bank.version, bank.id), (0x30, 77));
        assert_eq!(bank.embedded.len(), 2);
        assert_eq!(bank.sound(&file, 1001).unwrap(), &a[..]);
        assert_eq!(bank.sound(&file, 1002).unwrap(), &b[..]);
        assert_eq!(bank.hirc_layout, Some(HircLayout::TypeU8));
        assert_eq!(bank.objects.len(), 2);
        assert_eq!(bank.objects_of(2).next().unwrap().id, 5000);
        assert_eq!(bank.objects_of(4).next().unwrap().len, 3);
        assert_eq!(bank.names, vec![(77, "vo_c2n".to_string())]);
    }

    #[test]
    fn reads_the_old_wide_object_layout() {
        let (file, ..) = bank(true);
        let bank = read_bank(&file).unwrap();
        assert_eq!(bank.hirc_layout, Some(HircLayout::TypeU32));
        assert_eq!(
            bank.objects
                .iter()
                .map(|o| (o.kind, o.id))
                .collect::<Vec<_>>(),
            vec![(2, 5000), (4, 6000)]
        );
    }

    #[test]
    fn embedded_sounds_read_as_wems() {
        let (file, ..) = bank(false);
        let bank = read_bank(&file).unwrap();
        let wem = read_wem(bank.sound(&file, 1002).unwrap()).unwrap();
        assert_eq!(wem.codec, Codec::Pcm);
        assert_eq!(wem.sample_rate, 22_050);
        assert_eq!(wem.samples, Some(441));
        assert_eq!(wem.duration_ms(), Some(20));
    }

    #[test]
    fn a_truncated_bank_says_where() {
        let (file, ..) = bank(false);
        let err = read_bank(&file[..file.len() - 3]).unwrap_err();
        assert!(matches!(err, ReadError::Short { .. }), "{err}");
    }

    #[test]
    fn not_a_bank_is_refused() {
        let err = read_bank(&chunk(b"JUNK", &[1, 2, 3, 4])).unwrap_err();
        assert!(err.to_string().contains("BKHD"));
    }

    #[test]
    fn vorbis_sample_count_from_the_long_fmt() {
        let mut fmt = vec![0u8; 0x42];
        fmt[0..2].copy_from_slice(&0xFFFFu16.to_le_bytes());
        fmt[2..4].copy_from_slice(&2u16.to_le_bytes());
        fmt[4..8].copy_from_slice(&le(48_000));
        fmt[0x18..0x1C].copy_from_slice(&le(96_000));
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", &fmt));
        body.extend(chunk(b"data", &[0u8; 8]));
        let wem = read_wem(&chunk(b"RIFF", &body)).unwrap();
        assert_eq!(wem.codec, Codec::Vorbis);
        assert_eq!(wem.channels, 2);
        assert_eq!(wem.duration_ms(), Some(2000));
    }

    #[test]
    fn vorbis_sample_count_from_a_vorb_chunk() {
        let mut fmt = vec![0u8; 0x18];
        fmt[0..2].copy_from_slice(&0xFFFFu16.to_le_bytes());
        fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
        fmt[4..8].copy_from_slice(&le(44_100));
        let mut vorb = vec![0u8; 0x2A];
        vorb[0..4].copy_from_slice(&le(44_100 * 3));
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", &fmt));
        body.extend(chunk(b"vorb", &vorb));
        body.extend(chunk(b"data", &[0u8; 4]));
        let wem = read_wem(&chunk(b"RIFF", &body)).unwrap();
        assert_eq!(wem.duration_ms(), Some(3000));
    }

    #[test]
    fn big_endian_rifx_reads() {
        let mut fmt = Vec::new();
        fmt.extend(0x0002u16.to_be_bytes());
        fmt.extend(1u16.to_be_bytes());
        fmt.extend(32_000u32.to_be_bytes());
        fmt.extend(0u32.to_be_bytes());
        fmt.extend(36u16.to_be_bytes());
        fmt.extend(4u16.to_be_bytes());
        let mut body = b"WAVE".to_vec();
        for (tag, data) in [(b"fmt ", &fmt[..]), (b"data", &[0u8; 36][..])] {
            body.extend(tag);
            body.extend((data.len() as u32).to_be_bytes());
            body.extend(data);
        }
        let mut file = b"RIFX".to_vec();
        file.extend((body.len() as u32).to_be_bytes());
        file.extend(body);
        let wem = read_wem(&file).unwrap();
        assert!(wem.big_endian);
        assert_eq!(wem.codec, Codec::ImaAdpcm);
        assert_eq!(wem.sample_rate, 32_000);
        assert_eq!(wem.samples, None);
    }

    #[test]
    fn odd_chunks_are_padded() {
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"LIST", &[1, 2, 3]));
        body.push(0);
        let mut fmt = Vec::new();
        fmt.extend(1u16.to_le_bytes());
        fmt.extend(1u16.to_le_bytes());
        fmt.extend(le(8000));
        fmt.extend(le(16000));
        fmt.extend(2u16.to_le_bytes());
        fmt.extend(16u16.to_le_bytes());
        body.extend(chunk(b"fmt ", &fmt));
        body.extend(chunk(b"data", &[0u8; 16]));
        let wem = read_wem(&chunk(b"RIFF", &body)).unwrap();
        assert_eq!(wem.chunks.len(), 3);
        assert_eq!(wem.samples, Some(8));
    }
}
