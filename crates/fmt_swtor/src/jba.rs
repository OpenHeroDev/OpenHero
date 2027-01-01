//! SWTOR's skeletal animations (`.jba`, "joint bone animation").
//!
//! The layout follows the SWTOR Slicers' description of the files from the
//! 32-bit client (their wiki's "JBA File Structure" and their Blender
//! importer), written here in our own words:
//!
//! - A header of 40 bytes: a zero, the length in seconds, the frames a
//!   second (15 or 30), the number of blocks, eight bytes the game fills at
//!   load, the number of bones, and twelve more bytes of no use on disk.
//! - For each block, the frame it starts at and its size in bytes; then four
//!   bytes per block the game fills at load.
//! - At the next multiple of 128 bytes, for each bone, the four vectors its
//!   keys are decoded with: a translation step and base, then a rotation
//!   step and base.
//! - At the next multiple of 128, the blocks. Each holds the number of bones,
//!   four spare bytes, four counts per bone (rotation keys, spare,
//!   translation keys, spare), then each bone's rotation keys (6 bytes each)
//!   and, aligned to 4, its translation keys (4 bytes each). A block's frames
//!   run from its start to the next block's start, both included.
//! - The root's own motion through the clip ("world space"): its frames a
//!   second, the four decoding vectors, its rotation and translation keys.
//! - The bones' names: a count, three offsets, and the names as C strings.
//!
//! A rotation key is three 16-bit numbers. The top bit of the first is the
//! sign of the quaternion's w; the other 15 bits and the two other numbers
//! are x, y and z, each `base + raw × step`. w makes the quaternion whole.
//! A translation key is one 32-bit number: x in its top 11 bits, y in the
//! next 11, z in the low 10, each `base + raw × step`. A bone with no
//! translation keys stands at `base + (2047, 2047, 1023) × step`, as the
//! importer reads it.
//!
//! Keys are in "morpheme" space (NaturalMotion's Morpheme blends SWTOR's
//! animations): Y up. [`SkeletonSpace`] turns them into the `.gr2`
//! skeleton's own space, (x, y, z) becoming (x, z, −y) over 1000, which is
//! verified on real clips. [`MorphemeSpace`] is the older guess for KJK,
//! (x, y, z) becoming (x, −z, y): the opposite turn. [verify] which one
//! KJK's body needs before baking for it.
//!
//! **The 64-bit client** (game update 7.2.1, March 2023, and later) writes a
//! different file: magic `JAWB`, version 2. [`read`] reads both, choosing on
//! the magic, and the two come out as the same [`Jba`]. The 64-bit file's
//! layout, checked on real clips (see [`read_jawb`]):
//!
//! - A 128-byte header region: the magic and version, the length in seconds
//!   at `0x10` and the rate at `0x14`, the block count at `0x18`, and the bone
//!   count at `0x30`.
//! - At `0x50`, a table of blocks: each block's first frame and a number the
//!   32-bit client wrote there, which this reader does not need.
//! - At the next multiple of 128 after that table (the table is counted as
//!   16 bytes a block), the decodings: the same 48 bytes a bone as above.
//! - At the next multiple of 128, the blocks. A block starts with sixteen
//!   bytes, only the first of which is used (its bone count), then 32 bytes a
//!   bone: how many rotation keys (always the block's frames) and, 16 bytes
//!   later, how many translation keys (none, or all of them). Each bone's keys
//!   follow its own entry's place in the file: its rotations, four-byte
//!   aligned, then its translations.
//! - After the last block, at the next multiple of 128, the root's motion
//!   through the clip: its rate at `+8`, the 48 decoding bytes at `+12`, the
//!   number of turns at `+64` and of moves at `+80`, then the keys.
//!
//! The blocks and the root section are aligned relative to a point eight bytes
//! into the file, which is why every offset above is `8 +` a multiple of 128.
//! The 64-bit client's files carry no bone names, so every bone comes out
//! unnamed; [`Jba::name_bones`] names them from the skeleton's own order, which
//! is the order the game writes them in.

use crate::math::{Quat, V3};

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// It ended `needed` bytes short at `at`.
    Short { at: usize, needed: usize },
    /// It is not what the layout says.
    Bad(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Short { at, needed } => {
                write!(f, "file ends {needed} bytes short at offset {at}")
            }
            ReadError::Bad(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ReadError {}

struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        match self.at.checked_add(n).filter(|end| *end <= self.data.len()) {
            Some(end) => {
                let slice = &self.data[self.at..end];
                self.at = end;
                Ok(slice)
            }
            None => Err(ReadError::Short {
                at: self.at,
                needed: self.at + n - self.data.len(),
            }),
        }
    }

    fn u16(&mut self) -> Result<u16, ReadError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, ReadError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f32(&mut self) -> Result<f32, ReadError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn v3(&mut self) -> Result<V3, ReadError> {
        Ok(V3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn align(&mut self, to: usize) {
        self.at = self.at.div_ceil(to) * to;
    }
}

/// How a bone's keys are decoded: `base + raw × step` for each part.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Decoding {
    pub translation_step: V3,
    pub translation_base: V3,
    pub rotation_step: V3,
    pub rotation_base: V3,
}

impl Decoding {
    /// Whether every number in it is one a decode can use.
    fn is_finite(&self) -> bool {
        [
            self.translation_step,
            self.translation_base,
            self.rotation_step,
            self.rotation_base,
        ]
        .iter()
        .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
    }

    fn read(b: &mut Bytes) -> Result<Decoding, ReadError> {
        Ok(Decoding {
            translation_step: b.v3()?,
            translation_base: b.v3()?,
            rotation_step: b.v3()?,
            rotation_base: b.v3()?,
        })
    }

    /// A 6-byte rotation key, as (x, y, z, w).
    pub fn rotation(&self, raw: [u16; 3]) -> Quat {
        let (base, step) = (self.rotation_base, self.rotation_step);
        let x = base.x + f32::from(raw[0] & 0x7fff) * step.x;
        let y = base.y + f32::from(raw[1]) * step.y;
        let z = base.z + f32::from(raw[2]) * step.z;
        let w = (1.0 - (x * x + y * y + z * z)).max(0.0).sqrt();
        let w = if raw[0] & 0x8000 != 0 { -w } else { w };
        Quat { x, y, z, w }.normalized()
    }

    /// A 4-byte translation key.
    pub fn translation(&self, raw: u32) -> V3 {
        let (base, step) = (self.translation_base, self.translation_step);
        V3::new(
            base.x + (raw >> 21) as f32 * step.x,
            base.y + ((raw >> 10) & 0x7ff) as f32 * step.y,
            base.z + (raw & 0x3ff) as f32 * step.z,
        )
    }

    /// Where a bone with no translation keys stands.
    pub fn resting_translation(&self) -> V3 {
        self.translation((0x7ff << 21) | (0x7ff << 10) | 0x3ff)
    }
}

/// One bone's keys, a rotation and a translation for every frame of the
/// clip, in morpheme space.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneKeys {
    /// Its name; `None` where the file does not name its bones (the 64-bit
    /// client's, by report).
    pub name: Option<String>,
    pub decoding: Decoding,
    pub rotations: Vec<Quat>,
    pub translations: Vec<V3>,
    /// Whether the file stores translation keys for it (else it stands
    /// still at `Decoding::resting_translation`).
    pub moves: bool,
}

/// The root's own motion through the clip: where the whole character goes
/// and turns (`world space`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RootMotion {
    pub fps: f32,
    pub rotations: Vec<Quat>,
    pub translations: Vec<V3>,
}

/// A whole animation.
#[derive(Debug, Clone, PartialEq)]
pub struct Jba {
    /// Seconds.
    pub length: f32,
    pub fps: f32,
    /// Frames: `round(length × fps) + 1`.
    pub frames: usize,
    pub bones: Vec<BoneKeys>,
    pub root_motion: RootMotion,
}

/// The name SWTOR's files give their root, and the one its skeletons and
/// the importer use.
pub const FILE_ROOT: &str = "GOD";
pub const ROOT: &str = "Bip01";

/// The magic of the 64-bit client's clips.
pub const JAWB_MAGIC: &[u8; 4] = b"JAWB";
/// The version of that format this reader has seen.
pub const JAWB_VERSION: u32 = 2;

/// Whether a clip is in the 64-bit client's format.
pub fn is_jawb(file: &[u8]) -> bool {
    file.starts_with(JAWB_MAGIC)
}

/// `n` rounded up to a multiple of `to`.
fn align_at(n: usize, to: usize) -> usize {
    n.div_ceil(to) * to
}

/// Reads a `.jba`, in either client's format.
pub fn read(file: &[u8]) -> Result<Jba, ReadError> {
    if is_jawb(file) {
        return read_jawb(file);
    }
    let mut b = Bytes { data: file, at: 0 };
    if b.u32()? != 0 {
        return Err(ReadError::Bad(
            "does not start with a zero: not a .jba".into(),
        ));
    }
    let length = b.f32()?;
    let fps = b.f32()?;
    let block_count = b.u32()? as usize;
    b.take(8)?;
    let bone_count = b.u32()? as usize;
    b.take(12)?;
    if !(length.is_finite() && length >= 0.0 && fps.is_finite() && fps > 0.0) {
        return Err(ReadError::Bad(format!(
            "length {length} at {fps} frames a second"
        )));
    }
    let frames = (length * fps).round() as usize + 1;
    if block_count == 0 || block_count > frames || bone_count > 4096 {
        return Err(ReadError::Bad(format!(
            "{block_count} blocks of {bone_count} bones over {frames} frames"
        )));
    }

    let mut blocks = Vec::with_capacity(block_count);
    for _ in 0..block_count {
        blocks.push((b.u32()? as usize, b.u32()? as usize));
    }
    b.take(4 * block_count)?;

    b.align(128);
    let mut bones = Vec::with_capacity(bone_count);
    for _ in 0..bone_count {
        let decoding = Decoding::read(&mut b)?;
        bones.push(BoneKeys {
            name: None,
            decoding,
            rotations: vec![Quat::IDENTITY; frames],
            translations: vec![decoding.resting_translation(); frames],
            moves: false,
        });
    }

    b.align(128);
    for (i, &(start, size)) in blocks.iter().enumerate() {
        let end_frame = blocks.get(i + 1).map_or(frames, |(next, _)| next + 1);
        if start >= frames || end_frame > frames || end_frame <= start {
            return Err(ReadError::Bad(format!(
                "block {i} starts at frame {start} of {frames}"
            )));
        }
        let block_start = b.at;
        let in_block = b.u32()? as usize;
        if in_block != bone_count {
            return Err(ReadError::Bad(format!(
                "block {i} has {in_block} bones, the file {bone_count}"
            )));
        }
        b.take(4)?;
        let mut counts = Vec::with_capacity(bone_count);
        for _ in 0..bone_count {
            let rotations = b.u32()? as usize;
            b.take(4)?;
            let translations = b.u32()? as usize;
            b.take(4)?;
            counts.push((rotations, translations));
        }
        let span = end_frame - start;
        for (bone, &(rotations, translations)) in bones.iter_mut().zip(&counts) {
            // The counts say how many keys are stored; the block's frames
            // say where they go. [verify] that they agree in every file.
            let stored = if rotations == 0 {
                span
            } else {
                rotations.min(span)
            };
            for k in 0..stored {
                let raw = [b.u16()?, b.u16()?, b.u16()?];
                bone.rotations[start + k] = bone.decoding.rotation(raw);
            }
            b.align(4);
            if translations > 0 {
                bone.moves = true;
                for k in 0..translations.min(span) {
                    let raw = b.u32()?;
                    bone.translations[start + k] = bone.decoding.translation(raw);
                }
            }
        }
        if size > 0 {
            let end = block_start + size;
            if b.at > end {
                return Err(ReadError::Bad(format!("block {i} runs past its size")));
            }
            b.at = end;
        }
    }

    // The root's motion.
    b.take(4)?;
    let root_fps = b.f32()?;
    let decoding = Decoding::read(&mut b)?;
    let rotation_count = b.u32()? as usize;
    b.take(4)?;
    let translation_count = b.u32()? as usize;
    b.take(4)?;
    if rotation_count > frames * 4 || translation_count > frames * 4 {
        return Err(ReadError::Bad(format!(
            "root motion of {rotation_count} turns and {translation_count} moves"
        )));
    }
    let mut root = RootMotion {
        fps: root_fps,
        rotations: Vec::new(),
        translations: Vec::new(),
    };
    // The wiki lays the turns end to end, 6 bytes each; the importer reads
    // them 8 bytes apart. [verify] which on a real file.
    for _ in 0..rotation_count {
        root.rotations
            .push(decoding.rotation([b.u16()?, b.u16()?, b.u16()?]));
    }
    b.align(4);
    for _ in 0..translation_count {
        root.translations.push(decoding.translation(b.u32()?));
    }

    // The bones' names, if the file has them.
    if b.at < file.len() {
        let names = read_names(file, b.at)?;
        if names.len() != bone_count {
            return Err(ReadError::Bad(format!(
                "{} names for {bone_count} bones",
                names.len()
            )));
        }
        for (bone, name) in bones.iter_mut().zip(names) {
            bone.name = Some(if name == FILE_ROOT {
                ROOT.to_string()
            } else {
                name
            });
        }
    }

    Ok(Jba {
        length,
        fps,
        frames,
        bones,
        root_motion: root,
    })
}

/// Reads the 64-bit client's clip (see the module's notes). Every bone comes
/// out unnamed, in the order the skeleton holds its bones; the root's motion
/// through the clip becomes [`Jba::root_motion`].
pub fn read_jawb(file: &[u8]) -> Result<Jba, ReadError> {
    let mut b = Bytes { data: file, at: 0 };
    if b.take(4)? != JAWB_MAGIC {
        return Err(ReadError::Bad("not a JAWB clip".into()));
    }
    let version = b.u32()?;
    if version != JAWB_VERSION {
        return Err(ReadError::Bad(format!(
            "JAWB version {version}, which this reader has not seen"
        )));
    }
    b.take(8)?;
    let length = b.f32()?;
    let fps = b.f32()?;
    let block_count = b.u32()? as usize;
    b.take(4 + 16)?;
    let bone_count = b.u32()? as usize;
    b.take(28)?;
    if !(length.is_finite() && length >= 0.0 && fps.is_finite() && fps > 0.0 && fps <= 120.0) {
        return Err(ReadError::Bad(format!(
            "length {length} at {fps} frames a second"
        )));
    }
    let frames = (length * fps).round() as usize + 1;
    if block_count == 0 || block_count > 4096 || bone_count == 0 || bone_count > 4096 {
        return Err(ReadError::Bad(format!(
            "{block_count} blocks of {bone_count} bones"
        )));
    }
    if frames.saturating_mul(bone_count) > 2_000_000 {
        return Err(ReadError::Bad(format!(
            "{frames} frames of {bone_count} bones is more than this reader decodes"
        )));
    }

    let mut starts = Vec::with_capacity(block_count);
    for _ in 0..block_count {
        let start = b.u32()? as usize;
        let _written = b.u32()?;
        starts.push(start);
    }
    if starts[0] != 0
        || starts.windows(2).any(|pair| pair[1] <= pair[0])
        || starts.iter().any(|start| *start >= frames)
    {
        return Err(ReadError::Bad(format!(
            "{block_count} blocks over {frames} frames do not start in order"
        )));
    }

    // The table of decodings: the block table counts 16 bytes a block.
    b.at = 8 + align_at(72 + 16 * block_count, 128);
    let mut bones = Vec::with_capacity(bone_count);
    for _ in 0..bone_count {
        let decoding = Decoding::read(&mut b)?;
        if !decoding.is_finite() {
            return Err(ReadError::Bad("a bone's decoding is not a number".into()));
        }
        bones.push(BoneKeys {
            name: None,
            decoding,
            rotations: vec![Quat::IDENTITY; frames],
            translations: vec![decoding.resting_translation(); frames],
            moves: false,
        });
    }

    let mut pos = 8 + align_at(b.at - 8, 128);
    for (i, &start) in starts.iter().enumerate() {
        // A block holds its first frame and every frame up to the next
        // block's first; the last block stops one frame short of its end.
        let samples = match starts.get(i + 1) {
            Some(next) => next - start + 1,
            None => frames - start,
        };
        let at = 8 + align_at(pos - 8, 128);
        if at > file.len() {
            return Err(ReadError::Short {
                at: file.len(),
                needed: at - file.len(),
            });
        }
        if at > pos && file[pos..at].iter().any(|byte| *byte != 0) {
            return Err(ReadError::Bad(format!(
                "block {i} leaves {} bytes of something before it",
                at - pos
            )));
        }
        b.at = at;
        let in_block = b.u32()? as usize;
        if in_block != bone_count {
            return Err(ReadError::Bad(format!(
                "block {i} has {in_block} bones, the file {bone_count}"
            )));
        }
        let spare = b.u32()?;
        if spare != 0 {
            return Err(ReadError::Bad(format!(
                "block {i} starts with {spare:#x} rather than zeros"
            )));
        }
        let table = at + 16;
        for t in 0..bone_count {
            let (rotations, translations) = descriptors(file, table, t)?;
            if rotations as usize != samples {
                return Err(ReadError::Bad(format!(
                    "block {i} gives bone {t} {rotations} turns over its {samples} frames"
                )));
            }
            if translations != 0 && translations as usize != samples {
                return Err(ReadError::Bad(format!(
                    "block {i} gives bone {t} {translations} moves over its {samples} frames"
                )));
            }
        }
        b.at = table + 32 * bone_count;
        for (t, bone) in bones.iter_mut().enumerate() {
            for k in 0..samples {
                let raw = [b.u16()?, b.u16()?, b.u16()?];
                bone.rotations[start + k] = bone.decoding.rotation(raw);
            }
            b.align(4);
            let (_, translations) = descriptors(file, table, t)?;
            if translations != 0 {
                bone.moves = true;
                for k in 0..samples {
                    let raw = b.u32()?;
                    bone.translations[start + k] = bone.decoding.translation(raw);
                }
            }
        }
        pos = b.at;
    }

    // The root's own motion through the clip.
    let world = 8 + align_at(pos - 8, 128);
    if world > file.len() {
        return Err(ReadError::Short {
            at: file.len(),
            needed: world - file.len(),
        });
    }
    if world > pos && file[pos..world].iter().any(|byte| *byte != 0) {
        return Err(ReadError::Bad(
            "something sits between the last block and the root's motion".into(),
        ));
    }
    b.at = world;
    b.take(8)?;
    let root_fps = b.f32()?;
    let decoding = Decoding::read(&mut b)?;
    b.take(4)?;
    let rotation_count = b.u32()? as usize;
    b.take(12)?;
    let translation_count = b.u32()? as usize;
    b.take(12)?;
    if rotation_count > frames * 4 || translation_count > frames * 4 {
        return Err(ReadError::Bad(format!(
            "root motion of {rotation_count} turns and {translation_count} moves"
        )));
    }
    let mut root = RootMotion {
        fps: root_fps,
        rotations: Vec::with_capacity(rotation_count),
        translations: Vec::with_capacity(translation_count),
    };
    for _ in 0..rotation_count {
        root.rotations
            .push(decoding.rotation([b.u16()?, b.u16()?, b.u16()?]));
    }
    b.align(4);
    for _ in 0..translation_count {
        root.translations.push(decoding.translation(b.u32()?));
    }

    Ok(Jba {
        length,
        fps,
        frames,
        bones,
        root_motion: root,
    })
}

/// A bone's two counts in a 64-bit block: its rotation keys at `+0` and its
/// translation keys 16 bytes later.
fn descriptors(file: &[u8], table: usize, bone: usize) -> Result<(u32, u32), ReadError> {
    let at = table + 32 * bone;
    let word = |at: usize| -> Result<u32, ReadError> {
        match file.get(at..at + 4) {
            Some(bytes) => Ok(u32::from_le_bytes(bytes.try_into().unwrap())),
            None => Err(ReadError::Short {
                at,
                needed: at + 4 - file.len(),
            }),
        }
    };
    let rotations = word(at)?;
    for spare in [4, 8, 12, 20, 24, 28] {
        if word(at + spare)? != 0 {
            return Err(ReadError::Bad(format!(
                "bone {bone}'s counts are not laid out as this reader reads them"
            )));
        }
    }
    Ok((rotations, word(at + 16)?))
}

fn read_names(file: &[u8], start: usize) -> Result<Vec<String>, ReadError> {
    let mut b = Bytes {
        data: file,
        at: start,
    };
    let count = b.u32()? as usize;
    b.take(4)?;
    let _indices = b.u32()?;
    let offsets = b.u32()? as usize;
    let names = b.u32()? as usize;
    if count > 4096 {
        return Err(ReadError::Bad(format!("{count} bone names")));
    }
    let mut table = Bytes {
        data: file,
        at: start + offsets,
    };
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let at = start + names + table.u32()? as usize;
        let rest = file.get(at..).ok_or(ReadError::Short { at, needed: 1 })?;
        let end = rest
            .iter()
            .position(|c| *c == 0)
            .ok_or_else(|| ReadError::Bad("a name runs off the file".into()))?;
        out.push(String::from_utf8_lossy(&rest[..end]).into_owned());
    }
    Ok(out)
}

impl Jba {
    /// Turns the clip around: it starts at frame `from` and goes back to its
    /// first frame. The character's own motion through the world is dropped.
    pub fn play_backwards(&mut self, from: usize) {
        let from = from.min(self.frames.saturating_sub(1));
        for bone in &mut self.bones {
            bone.rotations.truncate(from + 1);
            bone.rotations.reverse();
            bone.translations.truncate(from + 1);
            bone.translations.reverse();
        }
        self.frames = from + 1;
        self.length = from as f32 / self.fps.max(1.0);
        self.root_motion = RootMotion::default();
    }

    /// Names unnamed bones from the skeleton's own order (the 64-bit
    /// client's files, by report, keep the order but not the names). A
    /// bone past the list's end stays unnamed.
    pub fn name_bones(&mut self, skeleton: &[&str]) {
        for (bone, name) in self.bones.iter_mut().zip(skeleton) {
            if bone.name.is_none() {
                bone.name = Some(name.to_string());
            }
        }
    }

    /// Each bone's rotation and translation at `seconds`, blended between
    /// the frames either side (held at the ends), in morpheme space.
    pub fn pose_at(&self, seconds: f32) -> Vec<(Quat, V3)> {
        let at = (seconds.max(0.0) * self.fps).min((self.frames.saturating_sub(1)) as f32);
        let i = at.floor() as usize;
        let j = (i + 1).min(self.frames.saturating_sub(1));
        let t = at - i as f32;
        self.bones
            .iter()
            .map(|bone| {
                let rotation = bone.rotations[i].slerp(bone.rotations[j], t);
                let translation = bone.translations[i].lerp(bone.translations[j], t);
                (rotation, translation)
            })
            .collect()
    }
}

/// Morpheme's Y-up space to KJK's Z-up space: (x, y, z) becomes
/// (x, −z, y), times `scale` metres per unit. [verify] the scale against
/// the skeleton the clip plays on: the importer scales by 1000 for Blender.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphemeSpace {
    pub scale: f32,
}

impl MorphemeSpace {
    /// The quarter turn about X that takes Y up to Z up.
    fn turn() -> Quat {
        Quat::from_axis_degrees(V3::X, 90.0)
    }

    pub fn point(&self, p: V3) -> V3 {
        V3::new(p.x, -p.z, p.y) * self.scale
    }

    /// A bone's local turn in KJK's space: the same turn, seen through the
    /// change of axes.
    pub fn rotation(&self, q: Quat) -> Quat {
        let turn = Self::turn();
        (turn * q * turn.inverse()).normalized()
    }
}

/// Clip keys in the skeleton's own space (the `.gr2` bones' local
/// transforms), which is how clips play on SWTOR's skeletons.
///
/// The two spaces differ by a quarter turn about X: a clip point
/// (x, y, z) is (x, z, −y) on the skeleton, and a clip turn is seen through
/// that same change of axes. Clip translations are also 1000 times the
/// skeleton's unit. This is the change the Slicers' importer applies,
/// checked on real clips against `bmanew_skeleton.gr2`: with it, every
/// bone's translation in three clips equals its rest offset, and 35–38% of
/// bones (the ones those clips leave alone) turn within 2° of rest, against
/// about 6% with no change or the opposite one. The root (`Bip01`) is off
/// rest by a half turn: SWTOR's clips turn characters to face away from
/// the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkeletonSpace;

impl SkeletonSpace {
    /// Clip translation units per skeleton unit.
    pub const SCALE: f32 = 1000.0;

    pub fn point(p: V3) -> V3 {
        V3::new(p.x, p.z, -p.y) * (1.0 / Self::SCALE)
    }

    #[inline]
    pub fn rotation(q: Quat) -> Quat {
        // Equivalent to `(turn.inverse() * q * turn).normalized()` where
        // `turn = Quat::from_axis_degrees(V3::X, 90.0)`, without per-bone `sin_cos`.
        Quat {
            x: q.x,
            y: q.z,
            z: -q.y,
            w: q.w,
        }
        .normalized()
    }
}

impl Jba {
    /// [`Jba::pose_at`] in the skeleton's own space: each bone's local turn
    /// and offset from its parent, as the `.gr2` skeleton holds its rest
    /// pose.
    pub fn skeleton_pose_at(&self, seconds: f32) -> Vec<(Quat, V3)> {
        let at = (seconds.max(0.0) * self.fps).min((self.frames.saturating_sub(1)) as f32);
        let i = at.floor() as usize;
        let j = (i + 1).min(self.frames.saturating_sub(1));
        let t = at - i as f32;
        self.bones
            .iter()
            .map(|bone| {
                let rotation = bone.rotations[i].slerp(bone.rotations[j], t);
                let translation = bone.translations[i].lerp(bone.translations[j], t);
                (
                    SkeletonSpace::rotation(rotation),
                    SkeletonSpace::point(translation),
                )
            })
            .collect()
    }
}

/// How [`bake`] treats the bones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bake {
    pub space: MorphemeSpace,
    /// Leave the facial bones (`fc_…`) at their rest place and play only
    /// their turns: the importer's default, as their translation keys move
    /// them too far.
    pub still_faces: bool,
    /// Leave the root (`Bip01`) unturned: SWTOR's clips turn characters to
    /// face away from the camera.
    pub unturned_root: bool,
}

/// One bone's track for KJK, in the shape of `asset_odyssey::anim::NodeTrack`:
/// position keys as offsets from the node's rest place, orientation keys
/// as (x, y, z, w).
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub node: String,
    pub positions: Vec<(f32, [f32; 3])>,
    pub orientations: Vec<(f32, [f32; 4])>,
}

/// Every named bone of `clip` as a KJK track, one key a frame. `rest` gives
/// a node's rest place in the body (KJK's position keys are offsets from
/// it), and `node_of` the body's node for a SWTOR bone name (the identity
/// for a SWTOR body; none leaves the bone out).
pub fn bake(
    clip: &Jba,
    how: &Bake,
    rest: &dyn Fn(&str) -> Option<V3>,
    node_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<Track> {
    let mut out = Vec::new();
    for bone in &clip.bones {
        let Some(name) = bone.name.as_deref() else {
            continue;
        };
        let Some(node) = node_of(name) else { continue };
        let face = name.to_ascii_lowercase().starts_with("fc_");
        let root = name.eq_ignore_ascii_case(ROOT);
        let rest_at = rest(&node).unwrap_or(V3::ZERO);
        let mut track = Track {
            node,
            positions: Vec::new(),
            orientations: Vec::new(),
        };
        for frame in 0..clip.frames {
            let time = frame as f32 / clip.fps;
            if !(how.unturned_root && root) {
                track
                    .orientations
                    .push((time, how.space.rotation(bone.rotations[frame]).to_xyzw()));
            }
            if bone.moves && !(how.still_faces && face) {
                let at = how.space.point(bone.translations[frame]);
                track.positions.push((time, (at - rest_at).to_array()));
            }
        }
        out.push(track);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{close, close_v3};

    /// A bone to write: its decoding and, per frame, raw keys.
    struct Raw {
        decoding: Decoding,
        rotations: Vec<[u16; 3]>,
        translations: Option<Vec<u32>>,
    }

    fn put_v3(out: &mut Vec<u8>, v: V3) {
        for f in [v.x, v.y, v.z] {
            out.extend(f.to_le_bytes());
        }
    }

    fn pad(out: &mut Vec<u8>, to: usize) {
        while !out.len().is_multiple_of(to) {
            out.push(0);
        }
    }

    /// A file in the documented layout, its blocks starting at `starts`.
    fn write(
        length: f32,
        fps: f32,
        starts: &[usize],
        bones: &[Raw],
        names: Option<&[&str]>,
    ) -> Vec<u8> {
        let frames = (length * fps).round() as usize + 1;
        let block_frames = |i: usize| {
            let end = starts.get(i + 1).map_or(frames, |n| n + 1);
            (starts[i], end)
        };
        let mut bodies = Vec::new();
        for i in 0..starts.len() {
            let (from, to) = block_frames(i);
            let mut body = Vec::new();
            body.extend((bones.len() as u32).to_le_bytes());
            body.extend(0u32.to_le_bytes());
            for bone in bones {
                let n = (to - from) as u32;
                body.extend(n.to_le_bytes());
                body.extend(0u32.to_le_bytes());
                body.extend((if bone.translations.is_some() { n } else { 0 }).to_le_bytes());
                body.extend(0u32.to_le_bytes());
            }
            for bone in bones {
                for raw in &bone.rotations[from..to] {
                    for part in raw {
                        body.extend(part.to_le_bytes());
                    }
                }
                pad(&mut body, 4);
                if let Some(t) = &bone.translations {
                    for raw in &t[from..to] {
                        body.extend(raw.to_le_bytes());
                    }
                }
            }
            pad(&mut body, 128);
            bodies.push(body);
        }
        let mut out = Vec::new();
        out.extend(0u32.to_le_bytes());
        out.extend(length.to_le_bytes());
        out.extend(fps.to_le_bytes());
        out.extend((starts.len() as u32).to_le_bytes());
        out.extend([0u8; 8]);
        out.extend((bones.len() as u32).to_le_bytes());
        out.extend([0u8; 12]);
        for (i, body) in bodies.iter().enumerate() {
            out.extend((starts[i] as u32).to_le_bytes());
            out.extend((body.len() as u32).to_le_bytes());
        }
        out.extend(vec![0u8; 4 * starts.len()]);
        pad(&mut out, 128);
        for bone in bones {
            let d = bone.decoding;
            put_v3(&mut out, d.translation_step);
            put_v3(&mut out, d.translation_base);
            put_v3(&mut out, d.rotation_step);
            put_v3(&mut out, d.rotation_base);
        }
        pad(&mut out, 128);
        for body in &bodies {
            out.extend(body);
        }
        // Root motion: two frames, one turn and one move each.
        out.extend(0u32.to_le_bytes());
        out.extend(fps.to_le_bytes());
        let root = Decoding {
            translation_step: V3::new(0.01, 0.01, 0.01),
            translation_base: V3::ZERO,
            rotation_step: V3::new(1.0 / 32767.0, 1.0 / 65535.0, 1.0 / 65535.0),
            rotation_base: V3::ZERO,
        };
        put_v3(&mut out, root.translation_step);
        put_v3(&mut out, root.translation_base);
        put_v3(&mut out, root.rotation_step);
        put_v3(&mut out, root.rotation_base);
        out.extend(2u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(2u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        for _ in 0..2 {
            out.extend([0u8; 6]);
        }
        pad(&mut out, 4);
        out.extend((100u32 << 21).to_le_bytes());
        out.extend((200u32 << 21).to_le_bytes());
        if let Some(names) = names {
            let start = out.len();
            let n = names.len() as u32;
            out.extend(n.to_le_bytes());
            out.extend(0u32.to_le_bytes());
            out.extend(20u32.to_le_bytes());
            out.extend((20 + 4 * n).to_le_bytes());
            out.extend((20 + 8 * n).to_le_bytes());
            for i in 0..n {
                out.extend(i.to_le_bytes());
            }
            let mut offset = 0u32;
            for name in names {
                out.extend(offset.to_le_bytes());
                offset += name.len() as u32 + 1;
            }
            assert_eq!(out.len() - start, 20 + 8 * names.len());
            for name in names {
                out.extend(name.as_bytes());
                out.push(0);
            }
        }
        out
    }

    /// A decoding whose raw numbers are exact: steps of 1/1000 for turns
    /// and centimetres for moves, bases at −1 and 0.
    fn decoding() -> Decoding {
        Decoding {
            translation_step: V3::new(0.01, 0.01, 0.01),
            translation_base: V3::new(-1.0, -1.0, -1.0),
            rotation_step: V3::new(0.001, 0.001, 0.001),
            rotation_base: V3::new(-1.0, -1.0, -1.0),
        }
    }

    /// The raw rotation for a quaternion under `decoding()`.
    fn raw_rotation(q: Quat) -> [u16; 3] {
        let q = if q.w < 0.0 {
            Quat {
                x: -q.x,
                y: -q.y,
                z: -q.z,
                w: -q.w,
            }
        } else {
            q
        };
        let raw = |v: f32| ((v + 1.0) / 0.001).round() as u16;
        [raw(q.x) & 0x7fff, raw(q.y), raw(q.z)]
    }

    fn raw_translation(v: V3) -> u32 {
        let raw = |v: f32| ((v + 1.0) / 0.01).round() as u32;
        (raw(v.x) << 21) | (raw(v.y) << 10) | raw(v.z)
    }

    fn sample_bones(frames: usize) -> Vec<Raw> {
        let turns: Vec<_> = (0..frames)
            .map(|f| raw_rotation(Quat::from_axis_degrees(V3::Y, 10.0 * f as f32)))
            .collect();
        let moves: Vec<_> = (0..frames)
            .map(|f| raw_translation(V3::new(0.1 * f as f32, 0.2, 0.0)))
            .collect();
        vec![
            Raw {
                decoding: decoding(),
                rotations: turns.clone(),
                translations: Some(moves),
            },
            Raw {
                decoding: decoding(),
                rotations: turns,
                translations: None,
            },
        ]
    }

    #[test]
    fn reads_keys_across_blocks_and_names() {
        // 0.4 s at 15 fps: 7 frames, in blocks from frames 0 and 3.
        let bones = sample_bones(7);
        let file = write(0.4, 15.0, &[0, 3], &bones, Some(&["GOD", "fc_jaw"]));
        let clip = read(&file).unwrap();
        assert_eq!(clip.frames, 7);
        assert_eq!(clip.bones.len(), 2);
        assert_eq!(
            clip.bones[0].name.as_deref(),
            Some("Bip01"),
            "GOD is the root"
        );
        assert_eq!(clip.bones[1].name.as_deref(), Some("fc_jaw"));
        for f in 0..7 {
            let want = Quat::from_axis_degrees(V3::Y, 10.0 * f as f32);
            assert!(
                clip.bones[0].rotations[f].same_turn(want, 1e-5),
                "frame {f}"
            );
            assert!(close_v3(
                clip.bones[0].translations[f],
                V3::new(0.1 * f as f32, 0.2, 0.0),
                1e-4
            ));
        }
        assert!(clip.bones[0].moves && !clip.bones[1].moves);
        // A still bone stands at base + max raw × step.
        assert!(close_v3(
            clip.bones[1].translations[4],
            V3::new(19.47, 19.47, 9.23),
            1e-3
        ));
        assert_eq!(clip.root_motion.translations.len(), 2);
        assert!(close(clip.root_motion.translations[1].x, 2.0, 1e-5));
    }

    #[test]
    fn unnamed_bones_take_the_skeletons_order() {
        let bones = sample_bones(4);
        let file = write(0.2, 15.0, &[0], &bones, None);
        let mut clip = read(&file).unwrap();
        assert!(clip.bones.iter().all(|b| b.name.is_none()));
        clip.name_bones(&["Bip01", "Bip01 Pelvis"]);
        assert_eq!(clip.bones[1].name.as_deref(), Some("Bip01 Pelvis"));
    }

    #[test]
    fn the_sign_bit_flips_w() {
        let d = decoding();
        let q = d.rotation([1000 | 0x8000, 1000, 1000]);
        // x, y, z are base + 1000 × 0.001 = 0, so w is ±1.
        assert!(close(q.w, -1.0, 1e-6));
        assert!(close(d.rotation([1000, 1000, 1000]).w, 1.0, 1e-6));
    }

    #[test]
    fn pose_blends_between_frames() {
        let bones = sample_bones(7);
        let clip = read(&write(0.4, 15.0, &[0, 3], &bones, Some(&["GOD", "fc_jaw"]))).unwrap();
        let (turn, at) = clip.pose_at(1.5 / 15.0)[0];
        assert!(turn.same_turn(Quat::from_axis_degrees(V3::Y, 15.0), 1e-4));
        assert!(close_v3(at, V3::new(0.15, 0.2, 0.0), 1e-4));
        // Held past the end.
        let (end, _) = clip.pose_at(10.0)[0];
        assert!(end.same_turn(Quat::from_axis_degrees(V3::Y, 60.0), 1e-4));
    }

    #[test]
    fn morpheme_space_is_y_up() {
        let s = MorphemeSpace { scale: 1.0 };
        assert!(close_v3(
            s.point(V3::new(1.0, 2.0, 3.0)),
            V3::new(1.0, -3.0, 2.0),
            1e-6
        ));
        // A turn about morpheme's up (Y) is a turn about KJK's up (Z).
        let r = s.rotation(Quat::from_axis_degrees(V3::Y, 30.0));
        assert!(r.same_turn(Quat::from_axis_degrees(V3::Z, 30.0), 1e-5));
        // Turning a point then converting equals converting then turning.
        let q = Quat::from_axis_degrees(V3::new(1.0, 2.0, 0.5), 50.0);
        let p = V3::new(0.3, -0.7, 1.1);
        assert!(close_v3(
            s.point(q.rotate(p)),
            s.rotation(q).rotate(s.point(p)),
            1e-5
        ));
    }

    #[test]
    fn skeleton_space_is_the_quarter_turn_back() {
        assert!(close_v3(
            SkeletonSpace::point(V3::new(1000.0, 2000.0, 3000.0)),
            V3::new(1.0, 3.0, -2.0),
            1e-6
        ));
        // A turn about the clip's Y is a turn about the skeleton's −Z.
        let r = SkeletonSpace::rotation(Quat::from_axis_degrees(V3::Y, 30.0));
        assert!(r.same_turn(Quat::from_axis_degrees(V3::Z, -30.0), 1e-5));
        // Turning then converting equals converting then turning.
        let q = Quat::from_axis_degrees(V3::new(1.0, 2.0, 0.5), 50.0);
        let p = V3::new(300.0, -700.0, 1100.0);
        assert!(close_v3(
            SkeletonSpace::point(q.rotate(p)),
            SkeletonSpace::rotation(q).rotate(SkeletonSpace::point(p)),
            1e-5
        ));
    }

    #[test]
    fn bake_makes_offsets_and_keeps_faces_still() {
        let bones = sample_bones(4);
        let clip = read(&write(0.2, 15.0, &[0], &bones, Some(&["GOD", "fc_jaw"]))).unwrap();
        let how = Bake {
            space: MorphemeSpace { scale: 1.0 },
            still_faces: true,
            unturned_root: false,
        };
        let rest = |node: &str| (node == "Bip01").then(|| V3::new(0.0, 0.0, 0.2));
        let tracks = bake(&clip, &how, &rest, &|name| Some(name.to_string()));
        assert_eq!(tracks.len(), 2);
        let root = &tracks[0];
        assert_eq!(root.orientations.len(), 4);
        // Frame 1 at (0.1, 0.2, 0) in morpheme space is (0.1, 0, 0.2) here;
        // less the rest place (0, 0, 0.2).
        let (time, offset) = root.positions[1];
        assert!(close(time, 1.0 / 15.0, 1e-6));
        assert!(close_v3(
            V3::from_array(offset),
            V3::new(0.1, 0.0, 0.0),
            1e-4
        ));
        // The jaw's turns play; it has no moves (and would keep still anyway).
        assert_eq!(tracks[1].orientations.len(), 4);
        assert!(tracks[1].positions.is_empty());
        let unturned = Bake {
            unturned_root: true,
            ..how
        };
        let tracks = bake(&clip, &unturned, &rest, &|name| Some(name.to_string()));
        assert!(tracks[0].orientations.is_empty());
    }

    #[test]
    fn bad_files_are_refused() {
        assert!(matches!(read(&[1, 0, 0, 0]), Err(ReadError::Bad(_))));
        let bones = sample_bones(4);
        let file = write(0.2, 15.0, &[0], &bones, Some(&["GOD", "fc_jaw"]));
        assert!(matches!(read(&file[..200]), Err(ReadError::Short { .. })));
    }

    /// The frames a block of a 64-bit clip holds: its first up to the next
    /// block's first, both included, and the last one short of the clip's end.
    fn block_frames(starts: &[usize], i: usize, frames: usize) -> usize {
        match starts.get(i + 1) {
            Some(next) => next - starts[i] + 1,
            None => frames - starts[i],
        }
    }

    /// A file in the 64-bit client's layout, the way [`read_jawb`] reads it.
    fn write_jawb(length: f32, fps: f32, starts: &[usize], bones: &[Raw], root: &Raw) -> Vec<u8> {
        let frames = (length * fps).round() as usize + 1;
        let mut bodies = Vec::new();
        for i in 0..starts.len() {
            let n = block_frames(starts, i, frames);
            let from = starts[i];
            let mut body = Vec::new();
            body.extend((bones.len() as u32).to_le_bytes());
            body.extend([0u8; 12]);
            for bone in bones {
                body.extend((n as u32).to_le_bytes());
                body.extend([0u8; 12]);
                body.extend(
                    (if bone.translations.is_some() {
                        n as u32
                    } else {
                        0
                    })
                    .to_le_bytes(),
                );
                body.extend([0u8; 12]);
            }
            for bone in bones {
                for raw in &bone.rotations[from..from + n] {
                    for part in raw {
                        body.extend(part.to_le_bytes());
                    }
                }
                pad(&mut body, 4);
                if let Some(t) = &bone.translations {
                    for raw in &t[from..from + n] {
                        body.extend(raw.to_le_bytes());
                    }
                }
            }
            bodies.push(body);
        }

        let mut out = Vec::new();
        out.extend(JAWB_MAGIC);
        out.extend(JAWB_VERSION.to_le_bytes());
        out.extend([0u8; 8]);
        out.extend(length.to_le_bytes());
        out.extend(fps.to_le_bytes());
        out.extend((starts.len() as u32).to_le_bytes());
        out.extend([0u8; 4 + 16]);
        out.extend((bones.len() as u32).to_le_bytes());
        out.extend([0u8; 28]);
        assert_eq!(out.len(), 0x50);
        for start in starts {
            out.extend((*start as u32).to_le_bytes());
            out.extend(0u32.to_le_bytes());
        }
        let align = |out: &mut Vec<u8>| {
            while out.len() < 8 + (out.len() - 8).div_ceil(128) * 128 {
                out.push(0);
            }
        };
        // The table counts 16 bytes a block, whether or not it uses them.
        while out.len() < 8 + (72 + 16 * starts.len()).div_ceil(128) * 128 {
            out.push(0);
        }
        for bone in bones {
            let d = bone.decoding;
            put_v3(&mut out, d.translation_step);
            put_v3(&mut out, d.translation_base);
            put_v3(&mut out, d.rotation_step);
            put_v3(&mut out, d.rotation_base);
        }
        for body in &bodies {
            align(&mut out);
            out.extend(body);
        }

        // The root's motion: its own decoding and its keys, one a frame.
        align(&mut out);
        out.extend([0u8; 8]);
        out.extend(fps.to_le_bytes());
        let d = root.decoding;
        put_v3(&mut out, d.translation_step);
        put_v3(&mut out, d.translation_base);
        put_v3(&mut out, d.rotation_step);
        put_v3(&mut out, d.rotation_base);
        out.extend(0u32.to_le_bytes());
        out.extend((frames as u32).to_le_bytes());
        out.extend([0u8; 12]);
        out.extend(
            (if root.translations.is_some() {
                frames as u32
            } else {
                0
            })
            .to_le_bytes(),
        );
        out.extend([0u8; 12]);
        for raw in &root.rotations[..frames] {
            for part in raw {
                out.extend(part.to_le_bytes());
            }
        }
        pad(&mut out, 4);
        if let Some(t) = &root.translations {
            for raw in &t[..frames] {
                out.extend(raw.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn reads_a_64_bit_clip() {
        // 0.4 s at 15 fps: 7 frames, in blocks from frames 0 and 3.
        let bones = sample_bones(7);
        let root = Raw {
            decoding: decoding(),
            rotations: bones[0].rotations.clone(),
            translations: bones[0].translations.clone(),
        };
        let file = write_jawb(0.4, 15.0, &[0, 3], &bones, &root);
        let clip = read(&file).unwrap();
        assert_eq!(clip.frames, 7);
        assert_eq!(clip.bones.len(), 2);
        // The 64-bit client writes no names; the order is all there is.
        assert!(clip.bones.iter().all(|bone| bone.name.is_none()));
        for frame in 0..7 {
            let want = Quat::from_axis_degrees(V3::Y, 10.0 * frame as f32);
            assert!(
                clip.bones[0].rotations[frame].same_turn(want, 1e-5),
                "frame {frame}"
            );
            assert!(close_v3(
                clip.bones[0].translations[frame],
                V3::new(0.1 * frame as f32, 0.2, 0.0),
                1e-4
            ));
        }
        assert!(clip.bones[0].moves && !clip.bones[1].moves);
        // A bone with no keys stands at base + max raw × step.
        assert!(close_v3(
            clip.bones[1].translations[4],
            V3::new(19.47, 19.47, 9.23),
            1e-3
        ));
        assert!(close(clip.root_motion.fps, 15.0, 1e-6));
        assert_eq!(clip.root_motion.rotations.len(), 7);
        assert!(close(clip.root_motion.translations[6].x, 0.6, 1e-5));
    }

    #[test]
    fn a_64_bit_clip_names_its_bones_from_the_skeleton() {
        let bones = sample_bones(4);
        let root = Raw {
            decoding: decoding(),
            rotations: bones[0].rotations.clone(),
            translations: None,
        };
        let file = write_jawb(0.2, 15.0, &[0], &bones, &root);
        let mut clip = read(&file).unwrap();
        assert!(clip.bones.iter().all(|bone| bone.name.is_none()));
        clip.name_bones(&["Bip01", "fc_jaw"]);
        assert_eq!(clip.bones[1].name.as_deref(), Some("fc_jaw"));
    }

    #[test]
    fn a_64_bit_clip_that_is_cut_is_refused() {
        let bones = sample_bones(4);
        let root = Raw {
            decoding: decoding(),
            rotations: bones[0].rotations.clone(),
            translations: None,
        };
        let file = write_jawb(0.2, 15.0, &[0], &bones, &root);
        for cut in [8, 0x60, 0x200, file.len() - 8] {
            assert!(read(&file[..cut]).is_err(), "{cut} bytes should not read");
        }
        // A version this reader has not seen is refused rather than guessed at.
        let mut newer = file.clone();
        newer[4..8].copy_from_slice(&3u32.to_le_bytes());
        assert!(matches!(read(&newer), Err(ReadError::Bad(_))));
    }
}
