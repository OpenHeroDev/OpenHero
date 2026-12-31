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

/// Interpolation segment shape on a Wwise Real-Time Parameter Control (RTPC) curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveShape {
    Log3,
    Sine,
    Log1,
    InvSCurve,
    Linear,
    SCurve,
    Exp1,
    SineRecip,
    Exp3,
    Constant,
    Unknown(u32),
}

impl CurveShape {
    pub fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::Log3,
            1 => Self::Sine,
            2 => Self::Log1,
            3 => Self::InvSCurve,
            4 => Self::Linear,
            5 => Self::SCurve,
            6 => Self::Exp1,
            7 => Self::SineRecip,
            8 => Self::Exp3,
            9 => Self::Constant,
            other => Self::Unknown(other),
        }
    }

    /// How far a segment of this shape has gone from its first value to its
    /// second, 0 to 1, at `t` of its length.
    fn shaped(self, t: f32) -> f32 {
        match self {
            Self::Constant => 0.0,
            Self::Linear | Self::Unknown(_) => t,
            Self::Log1 => (1.0 + 9.0 * t).log10(),
            Self::Log3 => (1.0 + 99.0 * t).log10() / 2.0,
            Self::Exp1 => t * t,
            Self::Exp3 => t * t * t,
            Self::Sine => (t * std::f32::consts::FRAC_PI_2).sin(),
            Self::SineRecip => 1.0 - ((1.0 - t) * std::f32::consts::FRAC_PI_2).sin(),
            Self::SCurve => t * t * (3.0 - 2.0 * t),
            Self::InvSCurve => {
                let s = 1.0 - t;
                1.0 - s * s * (3.0 - 2.0 * s)
            }
        }
    }
}

/// One control point `(x, y)` on a Wwise RTPC curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RtpcCurvePoint {
    pub x: f32,
    pub y: f32,
    pub shape: CurveShape,
}

/// A Wwise RTPC modulation curve mapping a game parameter (`rtpc_id`) onto an
/// audio property (`param_id`, e.g. volume, pitch, or low-pass filter).
#[derive(Debug, Clone, PartialEq)]
pub struct RtpcCurve {
    pub rtpc_id: u32,
    pub param_id: u32,
    pub points: Vec<RtpcCurvePoint>,
}

impl RtpcCurve {
    /// Evaluates the curve at `x`, clamping outside the first/last control point.
    pub fn evaluate(&self, x: f32) -> f32 {
        let Some(first) = self.points.first() else {
            return 0.0;
        };
        if self.points.len() == 1 || x <= first.x {
            return first.y;
        }
        let last = self.points.last().unwrap();
        if x >= last.x {
            return last.y;
        }
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if x >= a.x && x <= b.x {
                let span = b.x - a.x;
                if span.abs() < 1e-6 {
                    return b.y;
                }
                let t = ((x - a.x) / span).clamp(0.0, 1.0);
                return a.y + (b.y - a.y) * a.shape.shaped(t);
            }
        }
        last.y
    }
}

/// Parses a serialized Wwise RTPC block (`u16 count`, followed per curve by
/// `u32 rtpc_id`, `u32 param_id`, `u16 point_count`, and `point_count` records
/// of `f32 x`, `f32 y`, `u32 shape`).
pub fn parse_rtpc_curves(payload: &[u8]) -> Vec<RtpcCurve> {
    let mut b = Bytes::new(payload, Endian::Little);
    let Ok(count) = b.u16() else {
        return Vec::new();
    };
    let mut curves = Vec::with_capacity(usize::from(count).min(64));
    for _ in 0..count {
        let (Ok(rtpc_id), Ok(param_id), Ok(n_points)) = (b.u32(), b.u32(), b.u16()) else {
            break;
        };
        let mut points = Vec::with_capacity(usize::from(n_points).min(128));
        let mut ok = true;
        for _ in 0..n_points {
            let (Ok(x_bits), Ok(y_bits), Ok(shape_raw)) = (b.u32(), b.u32(), b.u32()) else {
                ok = false;
                break;
            };
            let x = f32::from_bits(x_bits);
            let y = f32::from_bits(y_bits);
            if !x.is_finite() || !y.is_finite() {
                ok = false;
                break;
            }
            points.push(RtpcCurvePoint {
                x,
                y,
                shape: CurveShape::from_raw(shape_raw),
            });
        }
        if !ok {
            break;
        }
        curves.push(RtpcCurve {
            rtpc_id,
            param_id,
            points,
        });
    }
    curves
}

/// How a setting's curve stores its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveScale {
    /// The value itself.
    Plain,
    /// A gain in decibels, bent so that a straight segment is even in
    /// loudness.
    Decibels,
    /// A frequency from 20 Hz to 20 kHz, bent so that a straight segment is
    /// even in pitch.
    Frequency,
}

impl CurveScale {
    fn from_raw(raw: u8) -> Self {
        match raw {
            2 => Self::Decibels,
            3 => Self::Frequency,
            _ => Self::Plain,
        }
    }

    /// The setting's value, from the value stored on the curve.
    fn value(self, stored: f32) -> f32 {
        /// The stored value of silence.
        const FLOOR: f32 = 96.3;
        match self {
            Self::Plain => stored,
            Self::Decibels => {
                let part = stored.abs() / FLOOR;
                if part >= 0.9999 {
                    stored
                } else {
                    (-20.0 * (1.0 - part).log10()).copysign(stored)
                }
            }
            Self::Frequency => 20.0 * 1000f32.powf((stored - 20.0) / 19_980.0),
        }
    }
}

/// A curve that sets one setting of a sound effect from a game parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectCurve {
    /// The setting's number, which the kind of effect gives a meaning.
    pub setting: u32,
    pub scale: CurveScale,
    pub points: Vec<RtpcCurvePoint>,
}

impl EffectCurve {
    /// The setting's value while the game parameter is `x`. A step takes its
    /// new value at its own point.
    pub fn value_at(&self, x: f32) -> f32 {
        /// Whole numbers on a curve are stored a little off at times.
        const NEAR: f32 = 1e-4;
        let Some(first) = self.points.first() else {
            return 0.0;
        };
        let stored = match self.points.iter().rposition(|p| p.x <= x + NEAR) {
            None => first.y,
            Some(at) => {
                let a = self.points[at];
                match self.points.get(at + 1) {
                    Some(b) if b.x - a.x > 1e-6 => {
                        let t = ((x - a.x) / (b.x - a.x)).clamp(0.0, 1.0);
                        a.y + (b.y - a.y) * a.shape.shaped(t)
                    }
                    _ => a.y,
                }
            }
        };
        self.scale.value(stored)
    }
}

/// The curves in an object's bytes that the game parameter `parameter` drives.
/// Each begins with the parameter's id, the setting's number, the curve's own
/// id, one byte for the scale and the number of points. The object's other
/// parts have no fixed length, so the curves are found by the parameter's id.
pub fn effect_curves(payload: &[u8], parameter: u32) -> Vec<EffectCurve> {
    const HEAD: usize = 15;
    const POINT: usize = 12;
    let word = |at: usize| -> Option<u32> {
        let bytes = payload.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let read = |at: usize| -> Option<(EffectCurve, usize)> {
        if word(at)? != parameter {
            return None;
        }
        let setting = word(at + 4)?;
        let scale = CurveScale::from_raw(*payload.get(at + 12)?);
        let count = payload.get(at + 13..at + HEAD)?;
        let count = usize::from(u16::from_le_bytes([count[0], count[1]]));
        let mut points = Vec::with_capacity(count.min(128));
        for i in 0..count {
            let p = at + HEAD + i * POINT;
            let point = RtpcCurvePoint {
                x: f32::from_bits(word(p)?),
                y: f32::from_bits(word(p + 4)?),
                shape: CurveShape::from_raw(word(p + 8)?),
            };
            if !point.x.is_finite() || !point.y.is_finite() {
                return None;
            }
            points.push(point);
        }
        let curve = EffectCurve {
            setting,
            scale,
            points,
        };
        (count > 0).then_some((curve, at + HEAD + count * POINT))
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at + HEAD <= payload.len() {
        match read(at) {
            Some((curve, next)) => {
                out.push(curve);
                at = next;
            }
            None => at += 1,
        }
    }
    out
}

/// The object kind of a sound effect with settings of its own, which mixers
/// share.
pub const KIND_EFFECT: u32 = 18;
/// The object kind of a mixer that sounds play through.
pub const KIND_MIXER: u32 = 7;

/// A shared effect's kind and its stored settings, from the bytes after its
/// id.
pub fn effect_settings(payload: &[u8]) -> Option<(u32, &[u8])> {
    let kind = u32::from_le_bytes(payload.get(..4)?.try_into().ok()?);
    let len = u32::from_le_bytes(payload.get(4..8)?.try_into().ok()?) as usize;
    Some((kind, payload.get(8..8usize.checked_add(len)?)?))
}

/// The effects a mixer runs its sound through, in order: each one's place and
/// the id of its object. `payload` is the mixer's bytes after its id.
pub fn mixer_effects(payload: &[u8]) -> Vec<(u8, u32)> {
    const ENTRY: usize = 7;
    let count = payload.get(1).copied().map_or(0, usize::from);
    let entries = payload.get(3..3 + count * ENTRY).unwrap_or(&[]);
    entries
        .as_chunks::<ENTRY>()
        .0
        .iter()
        .map(|e| (e[0], u32::from_le_bytes([e[1], e[2], e[3], e[4]])))
        .collect()
}

/// One switch-to-children entry inside a Wwise `SwitchContainer` (HIRC kind 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchMapping {
    pub switch_id: u32,
    pub child_ids: Vec<u32>,
}

/// Decoded Wwise `SwitchContainer` mapping a switch/state group (`group_id`)
/// and active switch value onto child audio object IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchContainer {
    pub group_id: u32,
    pub default_switch: u32,
    pub mappings: Vec<SwitchMapping>,
}

impl SwitchContainer {
    /// Resolves the child object IDs for `active_switch`, falling back to
    /// `default_switch` and then the first mapping if no exact match exists.
    pub fn resolve_children(&self, active_switch: Option<u32>) -> &[u32] {
        if let Some(sw) = active_switch
            && let Some(m) = self.mappings.iter().find(|m| m.switch_id == sw)
        {
            return &m.child_ids;
        }
        if let Some(m) = self
            .mappings
            .iter()
            .find(|m| m.switch_id == self.default_switch)
        {
            return &m.child_ids;
        }
        self.mappings
            .first()
            .map_or(&[], |m| m.child_ids.as_slice())
    }

    /// Resolves the child object IDs trying each candidate switch in
    /// `active_switches` in priority order (skipping empty mappings only if a
    /// candidate has no entry at all), falling back to `default_switch` and
    /// then the first non-empty mapping.
    pub fn resolve_children_candidates(&self, active_switches: &[u32]) -> &[u32] {
        for &sw in active_switches {
            if let Some(m) = self
                .mappings
                .iter()
                .find(|m| m.switch_id == sw && !m.child_ids.is_empty())
            {
                return &m.child_ids;
            }
        }
        if let Some(m) = self
            .mappings
            .iter()
            .find(|m| m.switch_id == self.default_switch && !m.child_ids.is_empty())
        {
            return &m.child_ids;
        }
        self.mappings
            .iter()
            .find(|m| !m.child_ids.is_empty())
            .map_or(&[], |m| m.child_ids.as_slice())
    }
}

/// Parses a Wwise HIRC kind 6 (`SwitchContainer`) object payload by skipping
/// `NodeBaseParams` and decoding the group ID, default switch, child list, and
/// switch-to-children mappings.
pub fn parse_hirc_switch_container(payload: &[u8]) -> Option<SwitchContainer> {
    let num_fx = *payload.get(1)? as usize;
    let mut at = 2 + if num_fx > 0 { 1 + 7 * num_fx } else { 0 } + 10;
    let num_props = *payload.get(at)? as usize;
    at += 1 + 5 * num_props;
    let num_ranged = *payload.get(at)? as usize;
    at += 1 + 9 * num_ranged;

    let u32_at = |pos: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            payload.get(pos..pos + 4)?.try_into().ok()?,
        ))
    };

    let scan_end = payload.len().min(at + 128);
    for start in at..scan_end {
        let Some(&group_type) = payload.get(start) else {
            break;
        };
        if group_type > 1 {
            continue;
        }
        let Some(group_id) = u32_at(start + 1) else {
            break;
        };
        if group_id < 0x10000 {
            continue;
        }
        let Some(default_switch) = u32_at(start + 5) else {
            break;
        };
        let Some(&is_continuous) = payload.get(start + 9) else {
            break;
        };
        if is_continuous > 1 {
            continue;
        }
        let Some(children_count) = u32_at(start + 10).map(|v| v as usize) else {
            break;
        };
        if children_count == 0 || children_count > 1024 {
            continue;
        }
        let children_start = start + 14;
        let Some(switch_count_pos) = children_start.checked_add(children_count * 4) else {
            continue;
        };
        let Some(switch_count) = u32_at(switch_count_pos).map(|v| v as usize) else {
            continue;
        };
        if switch_count == 0 || switch_count > 1024 {
            continue;
        }
        let mut valid_children = true;
        for i in 0..children_count {
            let Some(cid) = u32_at(children_start + i * 4) else {
                valid_children = false;
                break;
            };
            if cid == 0 {
                valid_children = false;
                break;
            }
        }
        if !valid_children {
            continue;
        }

        let mut p = switch_count_pos + 4;
        let mut mappings = Vec::with_capacity(switch_count);
        let mut ok = true;
        for _ in 0..switch_count {
            let Some(switch_id) = u32_at(p) else {
                ok = false;
                break;
            };
            let Some(cnt) = u32_at(p + 4).map(|v| v as usize) else {
                ok = false;
                break;
            };
            if cnt > 1024 {
                ok = false;
                break;
            }
            p += 8;
            let mut child_ids = Vec::with_capacity(cnt);
            for _ in 0..cnt {
                let Some(cid) = u32_at(p) else {
                    ok = false;
                    break;
                };
                if cid == 0 {
                    ok = false;
                    break;
                }
                child_ids.push(cid);
                p += 4;
            }
            if !ok {
                break;
            }
            mappings.push(SwitchMapping {
                switch_id,
                child_ids,
            });
        }
        if !ok || !mappings.iter().any(|m| !m.child_ids.is_empty()) {
            continue;
        }
        // After switch mappings comes `num_switch_params: u32` (at least 4 bytes left).
        if p + 4 <= payload.len() {
            return Some(SwitchContainer {
                group_id,
                default_switch,
                mappings,
            });
        }
    }
    None
}

/// Parses a compact Wwise switch-container table (`u32 group_id`,
/// `u32 default_switch`, `u32 group_count`, and per group: `u32 switch_id`,
/// `u32 child_count`, `child_count * u32 child_id`).
pub fn parse_switch_container(payload: &[u8]) -> Option<SwitchContainer> {
    let mut b = Bytes::new(payload, Endian::Little);
    let group_id = b.u32().ok()?;
    let default_switch = b.u32().ok()?;
    let group_count = b.u32().ok()? as usize;
    if group_count > 1024 {
        return None;
    }
    let mut mappings = Vec::with_capacity(group_count);
    for _ in 0..group_count {
        let switch_id = b.u32().ok()?;
        let child_count = b.u32().ok()? as usize;
        if child_count > 1024 {
            return None;
        }
        let mut child_ids = Vec::with_capacity(child_count);
        for _ in 0..child_count {
            child_ids.push(b.u32().ok()?);
        }
        mappings.push(SwitchMapping {
            switch_id,
            child_ids,
        });
    }
    Some(SwitchContainer {
        group_id,
        default_switch,
        mappings,
    })
}

/// Wwise-style voice priority classes (0 = lowest, 100 = highest) used for
/// queue trimming and dynamic voice-stealing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AudioPriorityClass {
    Ambient = 20,
    NpcFoley = 35,
    AbilityFx = 65,
    CombatImpact = 80,
    VocalBark = 90,
    PlayerAbility = 100,
}

impl AudioPriorityClass {
    pub const fn base_priority(self) -> u8 {
        self as u8
    }
}

/// Computes Wwise distance-adjusted voice priority in `0..=100`.
///
/// Mirrors Wwise's "Offset priority by X at max distance" behavior so distant
/// foley voices yield cleanly to nearby impacts and player abilities.
pub fn effective_priority(base: u8, distance: f32, max_distance: f32, offset_at_max: i16) -> u8 {
    if max_distance <= 1e-4 {
        return base.min(100);
    }
    let t = (distance / max_distance).clamp(0.0, 1.0);
    let delta = (f32::from(offset_at_max) * t).round() as i16;
    (i16::from(base) + delta).clamp(0, 100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A curve as an effect stores it.
    fn stored_curve(
        parameter: u32,
        setting: u32,
        scale: u8,
        points: &[(f32, f32, u32)],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(parameter.to_le_bytes());
        out.extend(setting.to_le_bytes());
        out.extend(99u32.to_le_bytes());
        out.push(scale);
        out.extend((points.len() as u16).to_le_bytes());
        for (x, y, shape) in points {
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
            out.extend(shape.to_le_bytes());
        }
        out
    }

    #[test]
    fn an_effects_curves_are_found_among_its_other_bytes() {
        let mut payload = vec![7u8; 9];
        payload.extend(stored_curve(
            5,
            1,
            0,
            &[(0.0, 2.0, 9), (3.0, 8.0, 4), (5.0, 10.0, 4)],
        ));
        payload.extend(stored_curve(6, 4, 0, &[(0.0, 1.0, 9)]));
        payload.extend(stored_curve(5, 2, 2, &[(0.0, 48.035_7, 9)]));
        payload.extend(stored_curve(5, 3, 3, &[(0.0, 20_000.0, 9), (1.0, 20.0, 9)]));
        let curves = effect_curves(&payload, 5);
        let settings: Vec<u32> = curves.iter().map(|c| c.setting).collect();
        assert_eq!(settings, [1, 2, 3]);
        // A step holds until the next point and has the new value there.
        assert_eq!(curves[0].value_at(2.0), 2.0);
        assert_eq!(curves[0].value_at(3.0), 8.0);
        assert_eq!(curves[0].value_at(4.0), 9.0);
        assert_eq!(curves[0].value_at(60.0), 10.0);
        assert!((curves[1].value_at(1.0) - 6.0).abs() < 0.05);
        assert!((curves[2].value_at(0.0) - 20_000.0).abs() < 5.0);
        assert!((curves[2].value_at(1.0) - 20.0).abs() < 1e-3);
        // A curve cut short is left out, and nothing is read past the end.
        assert_eq!(effect_curves(&payload[..payload.len() - 1], 5).len(), 2);
    }

    #[test]
    fn a_mixer_lists_its_effects_in_order() {
        let mut payload = vec![0u8, 2, 0];
        for (at, id) in [(0u8, 11u32), (1, 22)] {
            payload.push(at);
            payload.extend(id.to_le_bytes());
            payload.extend([1, 0]);
        }
        payload.extend([0; 6]);
        assert_eq!(mixer_effects(&payload), [(0, 11), (1, 22)]);
        assert!(mixer_effects(&[0, 0, 9, 9]).is_empty());
        assert!(mixer_effects(&[0, 9, 9]).is_empty());
        let mut effect = 0x0069_0003u32.to_le_bytes().to_vec();
        effect.extend(2u32.to_le_bytes());
        effect.extend([4, 5, 6]);
        assert_eq!(effect_settings(&effect), Some((0x0069_0003, &[4u8, 5][..])));
        assert_eq!(effect_settings(&effect[..9]), None);
    }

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

    #[test]
    fn wwise_rtpc_curve_and_switch_container_evaluate() {
        // Build a 1-curve RTPC payload mapping health [0.0..1.0] to gain [-12.0..0.0] dB.
        let mut rtpc_bytes = Vec::new();
        rtpc_bytes.extend(1u16.to_le_bytes());
        rtpc_bytes.extend(101u32.to_le_bytes()); // rtpc_id
        rtpc_bytes.extend(0u32.to_le_bytes()); // param_id (Volume)
        rtpc_bytes.extend(3u16.to_le_bytes()); // 3 points
        for (x, y, shape) in [
            (0.0f32, -12.0f32, 4u32), // Linear
            (0.5f32, -6.0f32, 9u32),  // Constant step
            (1.0f32, 0.0f32, 4u32),
        ] {
            rtpc_bytes.extend(x.to_bits().to_le_bytes());
            rtpc_bytes.extend(y.to_bits().to_le_bytes());
            rtpc_bytes.extend(shape.to_le_bytes());
        }
        let curves = parse_rtpc_curves(&rtpc_bytes);
        assert_eq!(curves.len(), 1);
        let c = &curves[0];
        assert!((c.evaluate(-0.5) - (-12.0)).abs() < 1e-4);
        assert!((c.evaluate(0.25) - (-9.0)).abs() < 1e-4);
        assert!((c.evaluate(0.75) - (-6.0)).abs() < 1e-4); // constant segment
        assert!((c.evaluate(1.5) - 0.0).abs() < 1e-4);

        // Build a SwitchContainer mapping surface IDs (10 = stone, 20 = metal, 30 = water).
        let mut sw_bytes = Vec::new();
        sw_bytes.extend(777u32.to_le_bytes()); // group_id
        sw_bytes.extend(10u32.to_le_bytes()); // default_switch (stone)
        sw_bytes.extend(3u32.to_le_bytes()); // 3 mappings
        for (sw, children) in [(10u32, &[1001u32, 1002][..]), (20, &[2001]), (30, &[3001])] {
            sw_bytes.extend(sw.to_le_bytes());
            sw_bytes.extend((children.len() as u32).to_le_bytes());
            for &ch in children {
                sw_bytes.extend(ch.to_le_bytes());
            }
        }
        let container = parse_switch_container(&sw_bytes).unwrap();
        assert_eq!(container.resolve_children(Some(20)), &[2001]);
        assert_eq!(container.resolve_children(Some(30)), &[3001]);
        // Unknown switch falls back to default_switch (stone = 10).
        assert_eq!(container.resolve_children(Some(999)), &[1001, 1002]);
        assert_eq!(container.resolve_children(None), &[1001, 1002]);

        // Distance-adjusted voice priority.
        let near = effective_priority(AudioPriorityClass::NpcFoley.base_priority(), 0.0, 40.0, -25);
        let far = effective_priority(
            AudioPriorityClass::NpcFoley.base_priority(),
            40.0,
            40.0,
            -25,
        );
        assert_eq!(near, 35);
        assert_eq!(far, 10);
        assert!(AudioPriorityClass::PlayerAbility.base_priority() > near);
    }
}
