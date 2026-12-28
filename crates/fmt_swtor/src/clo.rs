//! Binary `.clo` (`OLCB` versions 3 and 4) cloth asset reader.
//!
//! Clothing, capes, skirts, robes, hair, and Twi'lek lekku all use this single
//! binary format. All lengths, positions, radii, heights, and gravity values
//! are stored in native `.gr2` units (1 unit = 10 metres).

use std::fmt;

/// Magic header for binary cloth assets.
pub const MAGIC: &[u8; 4] = b"OLCB";

/// The `.clo` format version the game used up to its December 2026 update.
pub const VERSION: u32 = 3;

/// The `.clo` format version of every cloth file since the game's December
/// 2026 update. It differs from version 3 only in the particle table, whose
/// records grew from 36 to 40 bytes ([`particle_size`]).
pub const VERSION_4: u32 = 4;

/// How many bytes one particle record takes in a file of `version`.
/// Version 4 adds four bytes that are always zero in the game's files after
/// the runtime contact masks, so the runtime bone index moves from byte
/// `0x20` to byte `0x24`. None of the fields this reader keeps move.
pub fn particle_size(version: u32) -> usize {
    if version >= VERSION_4 { 40 } else { 36 }
}

/// Flag bit indicating that the optional initial particle position table is present.
pub const FLAG_HAS_INIT_POSITIONS: u32 = 1 << 0;

/// Flag bit indicating that custom squared LOD distance thresholds are present.
pub const FLAG_HAS_LOD_DISTANCES: u32 = 1 << 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Short {
        at: usize,
    },
    BadMagic([u8; 4]),
    UnsupportedVersion(u32),
    BadTableBounds {
        table: &'static str,
        end: usize,
        len: usize,
    },
    BadColliderType(u32),
    InvalidXml(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Short { at } => write!(f, "cloth file ended before byte {at}"),
            Error::BadMagic(m) => write!(f, "unexpected cloth magic {m:?} (expected OLCB)"),
            Error::UnsupportedVersion(v) => {
                write!(f, "unsupported cloth version {v} (expected 3 or 4)")
            }
            Error::BadTableBounds { table, end, len } => {
                write!(
                    f,
                    "cloth table {table} ends at byte {end} past file length {len}"
                )
            }
            Error::BadColliderType(t) => write!(f, "unknown cloth collider type {t}"),
            Error::InvalidXml(msg) => write!(f, "invalid XML cloth file: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

/// Lowercase 32-bit FNV-1a hash used for matching cloth bone names to skeleton bones.
pub fn fnv1a_lower(name: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        let lower = byte.to_ascii_lowercase();
        hash = hash.wrapping_mul(0x0100_0193) ^ u32::from(lower);
    }
    hash
}

/// Collider primitive shape stored in a `.clo` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColliderType {
    Plane = 0,
    Sphere = 1,
    Capsule = 2,
    DualCapsule = 3,
}

impl ColliderType {
    fn from_u32(v: u32) -> Result<Self, Error> {
        match v {
            0 => Ok(Self::Plane),
            1 => Ok(Self::Sphere),
            2 => Ok(Self::Capsule),
            3 => Ok(Self::DualCapsule),
            other => Err(Error::BadColliderType(other)),
        }
    }
}

/// One cloth bone appended to the character skeleton (96 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothBone {
    /// Local rest rotation relative to the parent bone (`[x, y, z, w]`).
    pub bone_to_parent_rot: [f32; 4],
    /// Local rest translation relative to the parent bone, in `.gr2` units.
    pub bone_to_parent_trans: [f32; 3],
    /// Inverse bind rotation from model root to this bone (`[x, y, z, w]`).
    pub root_to_bone_rot: [f32; 4],
    /// Inverse bind translation from model root to this bone, in `.gr2` units.
    pub root_to_bone_trans: [f32; 3],
    /// Unit rest direction vector in local bone space for orientation write-back.
    pub rest_dir_local: [f32; 3],
    /// Start particle index for orientation write-back, or `-1` when unused.
    pub start_particle: i32,
    /// End particle index for orientation write-back, or `-1` when unused.
    pub end_particle: i32,
    /// Index into [`Cloth::bone_names`] for this cloth bone's name.
    pub bone_name_idx: u32,
    /// Index into [`Cloth::bone_names`] for the parent bone's name.
    pub parent_name_idx: u32,
}

/// One simulation particle (36 bytes on disk in version 3, 40 in version 4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// Verlet damping factor in `[0, 1]`.
    pub damping: f32,
    /// Scalar multiplier for character-movement inertial acceleration.
    pub movement_force_factor: f32,
    /// Index into [`Cloth::bone_names`] for the bone driven by this particle.
    pub bone_name_idx: u32,
    /// `1.0 - sim_weight` (`0.0` = fully simulated, `1.0` = pinned to animated pose).
    pub inv_sim_weight: f32,
    /// True when the particle is locked directly to its animated bone position.
    pub is_pinned: bool,
    /// True when the particle skips the animated-pose blend (`inv_sim_weight == 0`).
    pub is_fully_simulated: bool,
    /// 32-bit bitmask of colliders active for this particle.
    pub collider_mask: u32,
}

/// One particle with a finite collision radius (40 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollidableParticle {
    pub particle_idx: u32,
    pub collider_mask: u32,
    pub radius: f32,
}

/// One distance/spring constraint edge between two particles (28 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub node1: u32,
    pub node2: u32,
    pub rest_length: f32,
    pub max_length: f32,
    pub spring_strength: f32,
    /// Pinning weight mode (`0..=5`).
    pub weight_mode: u32,
    pub min_length: f32,
}

/// One body collider attached to skeleton bones (64 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    /// Local rotation quaternion relative to the primary bone (`[x, y, z, w]`).
    pub rot: [f32; 4],
    /// Local position offset relative to the primary bone, in `.gr2` units.
    pub pos: [f32; 3],
    /// Index into [`Cloth::bone_names`] for the primary parent bone.
    pub bone1_name_idx: u32,
    /// Index into [`Cloth::bone_names`] for the secondary parent bone (used by dual capsules).
    pub bone2_name_idx: u32,
    pub collider_type: ColliderType,
    pub radius: f32,
    pub height: f32,
    pub friction: f32,
}

/// One three-particle angular bending spring (28 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngleConstraint {
    pub node_a: u32,
    pub node_b: u32,
    pub node_c: u32,
    pub spring_strength: f32,
    pub cos_half_rest_angle: f32,
    pub weight_a: f32,
    pub weight_c: f32,
}

/// One cloth collision triangle (16 bytes on disk).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Triangle {
    pub p0: u32,
    pub p1: u32,
    pub p2: u32,
    pub collider_mask: u32,
}

/// A parsed binary `.clo` (`OLCB` version 3 or 4) cloth asset.
#[derive(Debug, Clone, PartialEq)]
pub struct Cloth {
    /// Gravity vector in `.gr2` units per second squared.
    pub gravity: [f32; 3],
    pub flags: u32,
    pub lod_scale: f32,
    pub lod_dist_sq: [f32; 4],
    pub bone_names: Vec<String>,
    pub bone_name_hashes: Vec<u32>,
    pub cloth_bones: Vec<ClothBone>,
    pub particles: Vec<Particle>,
    pub init_positions: Option<Vec<[f32; 3]>>,
    pub collidable_particles: Vec<CollidableParticle>,
    pub edges: Vec<Edge>,
    pub colliders: Vec<Collider>,
    pub angle_constraints: Vec<AngleConstraint>,
    pub triangles: Vec<Triangle>,
}

impl Cloth {
    /// Returns the bone name at `idx`, or an empty string if out of bounds.
    pub fn bone_name(&self, idx: u32) -> &str {
        self.bone_names
            .get(idx as usize)
            .map(String::as_str)
            .unwrap_or("")
    }

    /// Whether custom squared LOD distance thresholds are present.
    pub fn has_custom_lod_distances(&self) -> bool {
        (self.flags & FLAG_HAS_LOD_DISTANCES) != 0
    }
}

/// Reads a binary `.clo` (`OLCB` version 3 or 4) or XML `.clo` file from `bytes`.
pub fn read(bytes: &[u8]) -> Result<Cloth, Error> {
    if bytes.trim_ascii_start().starts_with(b"<") {
        let text = std::str::from_utf8(bytes).map_err(|_| Error::InvalidXml("non-UTF-8 XML"))?;
        return read_xml(text);
    }
    if bytes.len() < 16 {
        return Err(Error::Short { at: 16 });
    }
    let magic: [u8; 4] = bytes[0..4].try_into().unwrap();
    if &magic != MAGIC {
        return Err(Error::BadMagic(magic));
    }
    let version = u32_at(bytes, 4)?;
    if version != VERSION && version != VERSION_4 {
        return Err(Error::UnsupportedVersion(version));
    }
    let particle_size = particle_size(version);
    let data_offset = u32_at(bytes, 8)? as usize;
    let header_end = data_offset
        .checked_add(0x90)
        .ok_or(Error::Short { at: usize::MAX })?;
    if bytes.len() < header_end {
        return Err(Error::Short { at: header_end });
    }

    let gravity = [
        f32_at(bytes, data_offset)?,
        f32_at(bytes, data_offset + 4)?,
        f32_at(bytes, data_offset + 8)?,
    ];
    let flags = u32_at(bytes, data_offset + 0x10)?;
    let lod_scale = f32_at(bytes, data_offset + 0x14)?;
    let lod_dist_sq = [
        f32_at(bytes, data_offset + 0x18)?,
        f32_at(bytes, data_offset + 0x1c)?,
        f32_at(bytes, data_offset + 0x20)?,
        f32_at(bytes, data_offset + 0x24)?,
    ];

    let num_bone_names = u32_at(bytes, data_offset + 0x28)? as usize;
    let num_cloth_bones = u32_at(bytes, data_offset + 0x2c)? as usize;
    let num_particles = u32_at(bytes, data_offset + 0x30)? as usize;
    let num_collidable_particles = u32_at(bytes, data_offset + 0x34)? as usize;
    let num_edges = u32_at(bytes, data_offset + 0x38)? as usize;
    let num_colliders = u32_at(bytes, data_offset + 0x3c)? as usize;
    let num_angle_constraints = u32_at(bytes, data_offset + 0x40)? as usize;
    let num_triangles = u32_at(bytes, data_offset + 0x44)? as usize;

    let bone_names_off = u64_at(bytes, data_offset + 0x48)? as usize;
    let cloth_bones_off = u64_at(bytes, data_offset + 0x50)? as usize;
    let particles_off = u64_at(bytes, data_offset + 0x58)? as usize;
    let init_positions_off = u64_at(bytes, data_offset + 0x60)? as usize;
    let collidable_particles_off = u64_at(bytes, data_offset + 0x68)? as usize;
    let edges_off = u64_at(bytes, data_offset + 0x70)? as usize;
    let colliders_off = u64_at(bytes, data_offset + 0x78)? as usize;
    let angle_constraints_off = u64_at(bytes, data_offset + 0x80)? as usize;
    let triangles_off = u64_at(bytes, data_offset + 0x88)? as usize;

    // 1. Bone names (32 bytes each).
    let mut bone_names = Vec::with_capacity(num_bone_names);
    let mut bone_name_hashes = Vec::with_capacity(num_bone_names);
    if num_bone_names > 0 {
        let start = table_start(
            bytes,
            data_offset,
            bone_names_off,
            num_bone_names,
            32,
            "bone_names",
        )?;
        for i in 0..num_bone_names {
            let slot = &bytes[start + i * 32..start + (i + 1) * 32];
            let end = slot.iter().position(|&b| b == 0).unwrap_or(slot.len());
            let name = String::from_utf8_lossy(&slot[..end]).into_owned();
            bone_name_hashes.push(fnv1a_lower(&name));
            bone_names.push(name);
        }
    }

    // 2. Cloth bones (96 bytes each).
    let mut cloth_bones = Vec::with_capacity(num_cloth_bones);
    if num_cloth_bones > 0 {
        let start = table_start(
            bytes,
            data_offset,
            cloth_bones_off,
            num_cloth_bones,
            96,
            "cloth_bones",
        )?;
        for i in 0..num_cloth_bones {
            let o = start + i * 96;
            cloth_bones.push(ClothBone {
                bone_to_parent_rot: [
                    f32_at(bytes, o)?,
                    f32_at(bytes, o + 4)?,
                    f32_at(bytes, o + 8)?,
                    f32_at(bytes, o + 12)?,
                ],
                bone_to_parent_trans: [
                    f32_at(bytes, o + 0x10)?,
                    f32_at(bytes, o + 0x14)?,
                    f32_at(bytes, o + 0x18)?,
                ],
                root_to_bone_rot: [
                    f32_at(bytes, o + 0x20)?,
                    f32_at(bytes, o + 0x24)?,
                    f32_at(bytes, o + 0x28)?,
                    f32_at(bytes, o + 0x2c)?,
                ],
                root_to_bone_trans: [
                    f32_at(bytes, o + 0x30)?,
                    f32_at(bytes, o + 0x34)?,
                    f32_at(bytes, o + 0x38)?,
                ],
                rest_dir_local: [
                    f32_at(bytes, o + 0x40)?,
                    f32_at(bytes, o + 0x44)?,
                    f32_at(bytes, o + 0x48)?,
                ],
                start_particle: i32_at(bytes, o + 0x50)?,
                end_particle: i32_at(bytes, o + 0x54)?,
                bone_name_idx: u32_at(bytes, o + 0x58)?,
                parent_name_idx: u32_at(bytes, o + 0x5c)?,
            });
        }
    }

    // 3. Particles (36 bytes each in version 3, 40 in version 4).
    let mut particles = Vec::with_capacity(num_particles);
    if num_particles > 0 {
        let start = table_start(
            bytes,
            data_offset,
            particles_off,
            num_particles,
            particle_size,
            "particles",
        )?;
        for i in 0..num_particles {
            let o = start + i * particle_size;
            particles.push(Particle {
                damping: f32_at(bytes, o)?,
                movement_force_factor: f32_at(bytes, o + 0x04)?,
                bone_name_idx: u32_at(bytes, o + 0x08)?,
                inv_sim_weight: f32_at(bytes, o + 0x0c)?,
                is_pinned: bytes[o + 0x10] != 0,
                is_fully_simulated: bytes[o + 0x11] != 0,
                collider_mask: u32_at(bytes, o + 0x14)?,
            });
        }
    }

    // Optional initial particle positions (16 bytes each).
    let init_positions =
        if (flags & FLAG_HAS_INIT_POSITIONS) != 0 && num_particles > 0 && init_positions_off != 0 {
            let start = table_start(
                bytes,
                data_offset,
                init_positions_off,
                num_particles,
                16,
                "init_positions",
            )?;
            let mut positions = Vec::with_capacity(num_particles);
            for i in 0..num_particles {
                let o = start + i * 16;
                positions.push([
                    f32_at(bytes, o)?,
                    f32_at(bytes, o + 4)?,
                    f32_at(bytes, o + 8)?,
                ]);
            }
            Some(positions)
        } else {
            None
        };

    // 4. Collidable particles (40 bytes each).
    let mut collidable_particles = Vec::with_capacity(num_collidable_particles);
    if num_collidable_particles > 0 {
        let start = table_start(
            bytes,
            data_offset,
            collidable_particles_off,
            num_collidable_particles,
            40,
            "collidable_particles",
        )?;
        for i in 0..num_collidable_particles {
            let o = start + i * 40;
            collidable_particles.push(CollidableParticle {
                particle_idx: u32_at(bytes, o)?,
                collider_mask: u32_at(bytes, o + 0x04)?,
                radius: f32_at(bytes, o + 0x08)?,
            });
        }
    }

    // 5. Edges (28 bytes each).
    let mut edges = Vec::with_capacity(num_edges);
    if num_edges > 0 {
        let start = table_start(bytes, data_offset, edges_off, num_edges, 28, "edges")?;
        for i in 0..num_edges {
            let o = start + i * 28;
            edges.push(Edge {
                node1: u32_at(bytes, o)?,
                node2: u32_at(bytes, o + 0x04)?,
                rest_length: f32_at(bytes, o + 0x08)?,
                max_length: f32_at(bytes, o + 0x0c)?,
                spring_strength: f32_at(bytes, o + 0x10)?,
                weight_mode: u32_at(bytes, o + 0x14)?,
                min_length: f32_at(bytes, o + 0x18)?,
            });
        }
    }

    // 6. Colliders (64 bytes each).
    let mut colliders = Vec::with_capacity(num_colliders);
    if num_colliders > 0 {
        let start = table_start(
            bytes,
            data_offset,
            colliders_off,
            num_colliders,
            64,
            "colliders",
        )?;
        for i in 0..num_colliders {
            let o = start + i * 64;
            colliders.push(Collider {
                rot: [
                    f32_at(bytes, o)?,
                    f32_at(bytes, o + 4)?,
                    f32_at(bytes, o + 8)?,
                    f32_at(bytes, o + 12)?,
                ],
                pos: [
                    f32_at(bytes, o + 0x10)?,
                    f32_at(bytes, o + 0x14)?,
                    f32_at(bytes, o + 0x18)?,
                ],
                bone1_name_idx: u32_at(bytes, o + 0x20)?,
                bone2_name_idx: u32_at(bytes, o + 0x24)?,
                collider_type: ColliderType::from_u32(u32_at(bytes, o + 0x28)?)?,
                radius: f32_at(bytes, o + 0x2c)?,
                height: f32_at(bytes, o + 0x30)?,
                friction: f32_at(bytes, o + 0x34)?,
            });
        }
    }

    // 7. Angle constraints (28 bytes each).
    let mut angle_constraints = Vec::with_capacity(num_angle_constraints);
    if num_angle_constraints > 0 {
        let start = table_start(
            bytes,
            data_offset,
            angle_constraints_off,
            num_angle_constraints,
            28,
            "angle_constraints",
        )?;
        for i in 0..num_angle_constraints {
            let o = start + i * 28;
            angle_constraints.push(AngleConstraint {
                node_a: u32_at(bytes, o)?,
                node_b: u32_at(bytes, o + 0x04)?,
                node_c: u32_at(bytes, o + 0x08)?,
                spring_strength: f32_at(bytes, o + 0x0c)?,
                cos_half_rest_angle: f32_at(bytes, o + 0x10)?,
                weight_a: f32_at(bytes, o + 0x14)?,
                weight_c: f32_at(bytes, o + 0x18)?,
            });
        }
    }

    // 8. Triangles (16 bytes each).
    let mut triangles = Vec::with_capacity(num_triangles);
    if num_triangles > 0 {
        let start = table_start(
            bytes,
            data_offset,
            triangles_off,
            num_triangles,
            16,
            "triangles",
        )?;
        for i in 0..num_triangles {
            let o = start + i * 16;
            triangles.push(Triangle {
                p0: u32_at(bytes, o)?,
                p1: u32_at(bytes, o + 0x04)?,
                p2: u32_at(bytes, o + 0x08)?,
                collider_mask: u32_at(bytes, o + 0x0c)?,
            });
        }
    }

    Ok(Cloth {
        gravity,
        flags,
        lod_scale,
        lod_dist_sq,
        bone_names,
        bone_name_hashes,
        cloth_bones,
        particles,
        init_positions,
        collidable_particles,
        edges,
        colliders,
        angle_constraints,
        triangles,
    })
}

fn table_start(
    bytes: &[u8],
    data_offset: usize,
    rel_offset: usize,
    count: usize,
    stride: usize,
    table: &'static str,
) -> Result<usize, Error> {
    let start = data_offset
        .checked_add(rel_offset)
        .ok_or(Error::BadTableBounds {
            table,
            end: usize::MAX,
            len: bytes.len(),
        })?;
    let size = count.checked_mul(stride).ok_or(Error::BadTableBounds {
        table,
        end: usize::MAX,
        len: bytes.len(),
    })?;
    let end = start.checked_add(size).ok_or(Error::BadTableBounds {
        table,
        end: usize::MAX,
        len: bytes.len(),
    })?;
    if end > bytes.len() {
        return Err(Error::BadTableBounds {
            table,
            end,
            len: bytes.len(),
        });
    }
    Ok(start)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Error> {
    let slice = bytes.get(at..at + 4).ok_or(Error::Short { at: at + 4 })?;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn i32_at(bytes: &[u8], at: usize) -> Result<i32, Error> {
    let slice = bytes.get(at..at + 4).ok_or(Error::Short { at: at + 4 })?;
    Ok(i32::from_le_bytes(slice.try_into().unwrap()))
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, Error> {
    let slice = bytes.get(at..at + 8).ok_or(Error::Short { at: at + 8 })?;
    Ok(u64::from_le_bytes(slice.try_into().unwrap()))
}

fn f32_at(bytes: &[u8], at: usize) -> Result<f32, Error> {
    let slice = bytes.get(at..at + 4).ok_or(Error::Short { at: at + 4 })?;
    Ok(f32::from_le_bytes(slice.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_f32(buf: &mut Vec<u8>, v: f32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_i32(buf: &mut Vec<u8>, v: i32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u64(buf: &mut Vec<u8>, v: u64) {
        buf.extend_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn fnv1a_lower_is_case_insensitive() {
        assert_eq!(fnv1a_lower("Pelvis"), fnv1a_lower("pelvis"));
        assert_eq!(fnv1a_lower("LeftKnee"), fnv1a_lower("LEFTKNEE"));
        assert_ne!(fnv1a_lower("LeftKnee"), fnv1a_lower("RightKnee"));
    }

    /// A cloth file of `version` with one record in every table and two
    /// particles, written the way the game's files lay them out.
    fn complete_file(version: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(MAGIC);
        push_u32(&mut buf, version);
        push_u32(&mut buf, 16); // data_offset
        push_u32(&mut buf, 0); // placeholder payload size

        let base = 16usize;
        // Payload header (0x90 bytes)
        push_f32(&mut buf, 0.0);
        push_f32(&mut buf, -2.5);
        push_f32(&mut buf, 0.0);
        push_f32(&mut buf, 0.0);
        push_u32(&mut buf, FLAG_HAS_INIT_POSITIONS | FLAG_HAS_LOD_DISTANCES);
        push_f32(&mut buf, 0.005);
        for d in [1.0, 4.0, 9.0, 16.0] {
            push_f32(&mut buf, d);
        }
        // Counts: 2 names, 1 cloth_bone, 2 particles, 1 cpart, 1 edge, 1 collider, 1 angle, 1 tri
        for c in [2u32, 1, 2, 1, 1, 1, 1, 1] {
            push_u32(&mut buf, c);
        }
        let ptrs_at = buf.len();
        for _ in 0..9 {
            push_u64(&mut buf, 0);
        }

        // 1. bone_names (2 * 32)
        let off_names = (buf.len() - base) as u64;
        for name in ["Pelvis", "loin_p0"] {
            let mut slot = [0u8; 32];
            slot[..name.len()].copy_from_slice(name.as_bytes());
            buf.extend_from_slice(&slot);
        }
        // 2. cloth_bones (1 * 96)
        let off_bones = (buf.len() - base) as u64;
        for v in [
            0.0, 0.0, 0.0, 1.0, 0.1, 0.2, 0.3, 0.1, 0.0, 0.0, 0.0, 1.0, -0.1, -0.2, -0.3, -0.1,
            0.0, -1.0, 0.0, 0.0,
        ] {
            push_f32(&mut buf, v);
        }
        push_i32(&mut buf, 0);
        push_i32(&mut buf, 1);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        // 3. particles (2 * 36 in version 3, 2 * 40 in version 4)
        let off_parts = (buf.len() - base) as u64;
        for (pin, full, inv_w, mask) in [(1u8, 0u8, 1.0f32, 0x1u32), (0u8, 1u8, 0.0f32, 0x7)] {
            push_f32(&mut buf, 0.2);
            push_f32(&mut buf, 0.5);
            push_u32(&mut buf, 1);
            push_f32(&mut buf, inv_w);
            buf.extend_from_slice(&[pin, full, 0, 0]);
            push_u32(&mut buf, mask);
            push_u32(&mut buf, 0);
            push_u32(&mut buf, 0);
            if version >= VERSION_4 {
                push_u32(&mut buf, 0);
            }
            push_i32(&mut buf, -1);
        }
        // init_positions (2 * 16)
        let off_init = (buf.len() - base) as u64;
        for p in [[0.0, 1.0, 0.0, 0.0], [0.0, 0.9, 0.0, 0.0]] {
            for v in p {
                push_f32(&mut buf, v);
            }
        }
        // 4. collidable_particles (1 * 40)
        let off_cparts = (buf.len() - base) as u64;
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0x1);
        push_f32(&mut buf, 0.015);
        push_u32(&mut buf, 0);
        buf.extend_from_slice(&[0u8; 24]);
        // 5. edges (1 * 28)
        let off_edges = (buf.len() - base) as u64;
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 1);
        push_f32(&mut buf, 0.1);
        push_f32(&mut buf, 0.125);
        push_f32(&mut buf, 4.0);
        push_u32(&mut buf, 0);
        push_f32(&mut buf, 0.05);
        // 6. colliders (1 * 64)
        let off_colls = (buf.len() - base) as u64;
        for v in [0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 0.0] {
            push_f32(&mut buf, v);
        }
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 2); // Capsule
        push_f32(&mut buf, 0.02);
        push_f32(&mut buf, 0.04);
        push_f32(&mut buf, 0.5);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 0);
        // 7. angle_constraints (1 * 28)
        let off_angles = (buf.len() - base) as u64;
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 1);
        push_f32(&mut buf, 2.0);
        push_f32(&mut buf, 0.707);
        push_f32(&mut buf, 0.5);
        push_f32(&mut buf, 0.5);
        // 8. triangles (1 * 16)
        let off_tris = (buf.len() - base) as u64;
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0x1);

        let offs = [
            off_names, off_bones, off_parts, off_init, off_cparts, off_edges, off_colls,
            off_angles, off_tris,
        ];
        for (i, off) in offs.iter().enumerate() {
            buf[ptrs_at + i * 8..ptrs_at + (i + 1) * 8].copy_from_slice(&off.to_le_bytes());
        }
        let payload_len = (buf.len() - base) as u32;
        buf[12..16].copy_from_slice(&payload_len.to_le_bytes());
        buf
    }

    #[test]
    fn reads_complete_olcb_v3_tables() {
        let cloth = read(&complete_file(VERSION)).expect("valid OLCB v3");
        assert_eq!(cloth.gravity, [0.0, -2.5, 0.0]);
        assert!(cloth.has_custom_lod_distances());
        assert_eq!(cloth.bone_names, vec!["Pelvis", "loin_p0"]);
        assert_eq!(cloth.cloth_bones.len(), 1);
        assert_eq!(cloth.particles.len(), 2);
        assert!(cloth.particles[0].is_pinned);
        assert!(cloth.particles[1].is_fully_simulated);
        assert_eq!(cloth.init_positions.as_ref().unwrap().len(), 2);
        assert_eq!(cloth.collidable_particles.len(), 1);
        assert_eq!(cloth.edges[0].min_length, 0.05);
        assert_eq!(cloth.colliders[0].collider_type, ColliderType::Capsule);
        assert_eq!(cloth.angle_constraints[0].weight_a, 0.5);
        assert_eq!(cloth.triangles[0].collider_mask, 0x1);
    }

    /// The game's files since its December 2026 update are version 4, whose
    /// particles are 40 bytes: every table after them is still found, and
    /// the second particle is read from its own record, not four bytes early.
    #[test]
    fn reads_complete_olcb_v4_tables() {
        let cloth = read(&complete_file(VERSION_4)).expect("valid OLCB v4");
        assert_eq!(cloth.particles.len(), 2);
        assert!(cloth.particles[0].is_pinned);
        assert_eq!(cloth.particles[0].collider_mask, 0x1);
        assert!(cloth.particles[1].is_fully_simulated);
        assert!(!cloth.particles[1].is_pinned);
        assert_eq!(cloth.particles[1].inv_sim_weight, 0.0);
        assert_eq!(cloth.particles[1].bone_name_idx, 1);
        assert_eq!(cloth.particles[1].collider_mask, 0x7);
        assert_eq!(cloth.init_positions.as_ref().unwrap().len(), 2);
        assert_eq!(cloth.edges[0].min_length, 0.05);
        assert_eq!(cloth.triangles[0].collider_mask, 0x1);
    }

    #[test]
    fn rejects_an_unknown_version() {
        let mut buf = complete_file(VERSION_4);
        buf[4..8].copy_from_slice(&5u32.to_le_bytes());
        assert_eq!(read(&buf), Err(Error::UnsupportedVersion(5)));
    }

    #[test]
    fn reads_xml_cloth_fallback() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<cloth gravity="0 -2.5 0" lodScale="1.0">
  <clothBone name="loin_p0" parent="Pelvis" boneToParentRot="0 0 0 1" boneToParentTrans="0 -0.1 0" rootToBoneRot="0 0 0 1" rootToBoneTrans="0 0.1 0" restDirLocal="0 -1 0" startParticle="0" endParticle="1" />
  <particle bone="Pelvis" damping="0.1" movementForceFactor="0.5" simWeight="0.0" colliderMask="1" />
  <particle bone="loin_p0" damping="0.2" movementForceFactor="0.7" simWeight="1.0" colliderMask="3" />
  <collidableParticle particle="1" colliderMask="1" radius="0.02" />
  <edge node1="0" node2="1" restLength="0.1" maxLength="0.0" minLength="0.05" springStrength="200.0" pinMode="0" />
  <collider type="capsule" parent="Pelvis" localRot="0 0 0 1" localPos="0 0 0" radius="50.0" height="100.0" friction="0.3" />
  <triangle p0="0" p1="1" p2="1" colliderMask="1" />
</cloth>"#;
        let cloth = read(xml.as_bytes()).expect("valid XML cloth");
        assert_eq!(cloth.gravity, [0.0, -2.5, 0.0]);
        assert_eq!(cloth.cloth_bones.len(), 1);
        assert_eq!(cloth.particles.len(), 2);
        assert!(cloth.particles[0].is_pinned);
        assert!(cloth.particles[1].is_fully_simulated);
        assert_eq!(cloth.edges[0].max_length, 0.125);
        assert_eq!(cloth.colliders[0].collider_type, ColliderType::Capsule);
        assert!((cloth.colliders[0].radius - 0.05).abs() < 1e-6);
        assert!((cloth.colliders[0].height - 0.10).abs() < 1e-6);
        assert_eq!(cloth.triangles.len(), 1);
    }
}

/// Status: unverified against live install assets (sampled `.clo` files in the
/// live SWTOR install use binary `OLCB` v3/v4). Bone attribute names
/// `m_boneToParentRot`, `m_boneToParentTrans`, `m_rootToBoneRot`,
/// `m_rootToBoneTrans`, `startParticle`, and `endParticle` match retail
/// client disassembly; legacy unprefixed names are also accepted.
fn read_xml(text: &str) -> Result<Cloth, Error> {
    let mut gravity = [0.0_f32, -0.98, 0.0];
    let mut flags = 0_u32;
    let mut lod_scale = 1.0_f32;
    let mut lod_dist_sq = [-1.0_f32; 4];
    let mut bone_names: Vec<String> = Vec::new();
    let mut bone_name_hashes: Vec<u32> = Vec::new();
    let mut cloth_bones = Vec::new();
    let mut particles = Vec::new();
    let mut init_positions: Vec<[f32; 3]> = Vec::new();
    let mut has_init_positions = false;
    let mut collidable_particles = Vec::new();
    let mut edges = Vec::new();
    let mut colliders = Vec::new();
    let mut angle_constraints = Vec::new();
    let mut triangles = Vec::new();

    let mut intern_bone = |name: &str| -> u32 {
        let h = fnv1a_lower(name);
        if let Some(pos) = bone_name_hashes.iter().position(|&existing| existing == h) {
            return pos as u32;
        }
        let idx = bone_names.len() as u32;
        bone_names.push(name.to_string());
        bone_name_hashes.push(h);
        idx
    };

    let mut rest = text;
    let mut found_root = false;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        if rest.starts_with('?') || rest.starts_with('!') || rest.starts_with('/') {
            if let Some(close) = rest.find('>') {
                rest = &rest[close + 1..];
                continue;
            }
            break;
        }
        let Some(close) = rest.find('>') else {
            return Err(Error::InvalidXml("unclosed tag"));
        };
        let tag_body = rest[..close].trim_end_matches('/').trim();
        rest = &rest[close + 1..];

        let mut parts = tag_body.splitn(2, char::is_whitespace);
        let tag = parts.next().unwrap_or("");
        let attrs_str = parts.next().unwrap_or("");

        match tag.to_ascii_lowercase().as_str() {
            "cloth" | "clothdata" => {
                found_root = true;
                if let Some(g) = xml_attr(attrs_str, "gravity") {
                    gravity = parse_vec3(g).unwrap_or(gravity);
                }
                if let Some(s) = xml_attr(attrs_str, "lodScale").and_then(|v| v.parse().ok()) {
                    lod_scale = s;
                }
                for (i, key) in ["lodDist0", "lodDist1", "lodDist2", "lodDist3"]
                    .iter()
                    .enumerate()
                {
                    if let Some(v) = xml_attr(attrs_str, key).and_then(|s| s.parse::<f32>().ok()) {
                        lod_dist_sq[i] = v * v;
                        flags |= FLAG_HAS_LOD_DISTANCES;
                    }
                }
            }
            "gravity" => {
                if let (Some(x), Some(y), Some(z)) = (
                    xml_attr(attrs_str, "x").and_then(|v| v.parse().ok()),
                    xml_attr(attrs_str, "y").and_then(|v| v.parse().ok()),
                    xml_attr(attrs_str, "z").and_then(|v| v.parse().ok()),
                ) {
                    gravity = [x, y, z];
                }
            }
            "clothbone" | "bone" => {
                let name = xml_attr(attrs_str, "name").unwrap_or("");
                let parent = xml_attr(attrs_str, "parent").unwrap_or("");
                let bone_name_idx = intern_bone(name);
                let parent_name_idx = intern_bone(parent);
                cloth_bones.push(ClothBone {
                    bone_to_parent_rot: xml_attr(attrs_str, "m_boneToParentRot")
                        .or_else(|| xml_attr(attrs_str, "boneToParentRot"))
                        .and_then(parse_quat)
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]),
                    bone_to_parent_trans: xml_attr(attrs_str, "m_boneToParentTrans")
                        .or_else(|| xml_attr(attrs_str, "boneToParentTrans"))
                        .and_then(parse_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]),
                    root_to_bone_rot: xml_attr(attrs_str, "m_rootToBoneRot")
                        .or_else(|| xml_attr(attrs_str, "rootToBoneRot"))
                        .and_then(parse_quat)
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]),
                    root_to_bone_trans: xml_attr(attrs_str, "m_rootToBoneTrans")
                        .or_else(|| xml_attr(attrs_str, "rootToBoneTrans"))
                        .and_then(parse_vec3)
                        .unwrap_or([0.0, 0.0, 0.0]),
                    rest_dir_local: xml_attr(attrs_str, "restDirLocal")
                        .and_then(parse_vec3)
                        .unwrap_or([0.0, -1.0, 0.0]),
                    start_particle: xml_attr(attrs_str, "startParticle")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(-1),
                    end_particle: xml_attr(attrs_str, "endParticle")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(-1),
                    bone_name_idx,
                    parent_name_idx,
                });
            }
            "particle" => {
                let bone = xml_attr(attrs_str, "bone")
                    .or_else(|| xml_attr(attrs_str, "drivenBone"))
                    .unwrap_or("");
                let bone_name_idx = intern_bone(bone);
                let damping = xml_attr(attrs_str, "damping")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.1);
                let movement_force_factor = xml_attr(attrs_str, "movementForceFactor")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1.0);
                let inv_sim_weight = if let Some(inv) =
                    xml_attr(attrs_str, "invSimWeight").and_then(|v| v.parse().ok())
                {
                    inv
                } else {
                    let sim_w = xml_attr(attrs_str, "simWeight")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1.0_f32);
                    1.0 - sim_w
                };
                let is_pinned = xml_attr(attrs_str, "isPinned")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(inv_sim_weight >= 1.0 - 1e-6);
                let is_fully_simulated = inv_sim_weight <= 1e-6 && !is_pinned;
                let collider_mask = xml_attr(attrs_str, "colliderMask")
                    .and_then(parse_u32_radix)
                    .unwrap_or(0);
                if let Some(pos) = xml_attr(attrs_str, "initPos").and_then(parse_vec3) {
                    has_init_positions = true;
                    init_positions.push(pos);
                } else {
                    init_positions.push([0.0, 0.0, 0.0]);
                }
                particles.push(Particle {
                    damping,
                    movement_force_factor,
                    bone_name_idx,
                    inv_sim_weight,
                    is_pinned,
                    is_fully_simulated,
                    collider_mask,
                });
            }
            "collidableparticle" => {
                let particle_idx = xml_attr(attrs_str, "particle")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let collider_mask = xml_attr(attrs_str, "colliderMask")
                    .and_then(parse_u32_radix)
                    .unwrap_or(0);
                let radius = xml_attr(attrs_str, "radius")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0);
                collidable_particles.push(CollidableParticle {
                    particle_idx,
                    collider_mask,
                    radius,
                });
            }
            "edge" => {
                let node1 = xml_attr(attrs_str, "node1")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let node2 = xml_attr(attrs_str, "node2")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let rest_length = xml_attr(attrs_str, "restLength")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0_f32);
                let raw_max = xml_attr(attrs_str, "maxLength")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0_f32);
                let max_length = if raw_max <= 0.0 {
                    rest_length * 1.25
                } else {
                    raw_max
                };
                let min_length = xml_attr(attrs_str, "minLength")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0);
                let spring_strength = xml_attr(attrs_str, "springStrength")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0);
                let weight_mode = xml_attr(attrs_str, "pinMode")
                    .or_else(|| xml_attr(attrs_str, "weightMode"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(2);
                edges.push(Edge {
                    node1,
                    node2,
                    rest_length,
                    max_length,
                    spring_strength,
                    weight_mode,
                    min_length,
                });
            }
            "collider" => {
                let type_str = xml_attr(attrs_str, "type").unwrap_or("0");
                let collider_type = match type_str.to_ascii_lowercase().as_str() {
                    "plane" | "0" => ColliderType::Plane,
                    "sphere" | "1" => ColliderType::Sphere,
                    "capsule" | "2" => ColliderType::Capsule,
                    "dualcapsule" | "dual_capsule" | "3" => ColliderType::DualCapsule,
                    _ => return Err(Error::InvalidXml("unknown collider type")),
                };
                let bone1 = xml_attr(attrs_str, "parent")
                    .or_else(|| xml_attr(attrs_str, "bone1"))
                    .unwrap_or("");
                let bone2 = xml_attr(attrs_str, "parent2")
                    .or_else(|| xml_attr(attrs_str, "bone2"))
                    .unwrap_or("");
                let bone1_name_idx = intern_bone(bone1);
                let bone2_name_idx = intern_bone(bone2);
                let rot = xml_attr(attrs_str, "localRot")
                    .or_else(|| xml_attr(attrs_str, "rot"))
                    .and_then(parse_quat)
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let pos = xml_attr(attrs_str, "localPos")
                    .or_else(|| xml_attr(attrs_str, "pos"))
                    .and_then(parse_vec3)
                    .unwrap_or([0.0, 0.0, 0.0]);
                let radius = xml_attr(attrs_str, "radius")
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.0)
                    * 0.001;
                let height = xml_attr(attrs_str, "height")
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.0)
                    * 0.001;
                let friction = xml_attr(attrs_str, "friction")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0);
                colliders.push(Collider {
                    rot,
                    pos,
                    bone1_name_idx,
                    bone2_name_idx,
                    collider_type,
                    radius,
                    height,
                    friction,
                });
            }
            "angleconstraint" => {
                let node_a = xml_attr(attrs_str, "particleA")
                    .or_else(|| xml_attr(attrs_str, "nodeA"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let node_b = xml_attr(attrs_str, "particleB")
                    .or_else(|| xml_attr(attrs_str, "nodeB"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let node_c = xml_attr(attrs_str, "particleC")
                    .or_else(|| xml_attr(attrs_str, "nodeC"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let spring_strength = xml_attr(attrs_str, "springStrength")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.0);
                let cos_half_rest_angle = xml_attr(attrs_str, "cosHalfRestAngle")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1.0);
                let weight_a = xml_attr(attrs_str, "weightA")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.5);
                let weight_c = xml_attr(attrs_str, "weightC")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.5);
                angle_constraints.push(AngleConstraint {
                    node_a,
                    node_b,
                    node_c,
                    spring_strength,
                    cos_half_rest_angle,
                    weight_a,
                    weight_c,
                });
            }
            "triangle" => {
                let p0 = xml_attr(attrs_str, "p0")
                    .or_else(|| xml_attr(attrs_str, "particleA"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let p1 = xml_attr(attrs_str, "p1")
                    .or_else(|| xml_attr(attrs_str, "particleB"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let p2 = xml_attr(attrs_str, "p2")
                    .or_else(|| xml_attr(attrs_str, "particleC"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let collider_mask = xml_attr(attrs_str, "colliderMask")
                    .and_then(parse_u32_radix)
                    .unwrap_or(0);
                triangles.push(Triangle {
                    p0,
                    p1,
                    p2,
                    collider_mask,
                });
            }
            _ => {}
        }
    }

    if !found_root {
        return Err(Error::InvalidXml("missing <cloth> root element"));
    }
    if has_init_positions {
        flags |= FLAG_HAS_INIT_POSITIONS;
    }
    Ok(Cloth {
        gravity,
        flags,
        lod_scale,
        lod_dist_sq,
        bone_names,
        bone_name_hashes,
        cloth_bones,
        particles,
        init_positions: has_init_positions.then_some(init_positions),
        collidable_particles,
        edges,
        colliders,
        angle_constraints,
        triangles,
    })
}

fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while !rest.is_empty() {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        rest = &rest[1..];
        let end = rest.find(quote)?;
        let val = &rest[..end];
        rest = &rest[end + 1..];
        if key.eq_ignore_ascii_case(name) {
            return Some(val);
        }
    }
    None
}

fn parse_vec3(s: &str) -> Option<[f32; 3]> {
    let mut it = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty());
    Some([
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    ])
}

fn parse_quat(s: &str) -> Option<[f32; 4]> {
    let mut it = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty());
    Some([
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    ])
}

fn parse_u32_radix(s: &str) -> Option<u32> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        s.parse().ok()
    }
}
