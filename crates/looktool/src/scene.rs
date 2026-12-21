//! A look as triangles: every mesh of every slot in metres, the colour map
//! its material names, and the box the whole thing fills.
//!
//! Nothing here touches OpenGL, so a look can be assembled and checked
//! without a window; [`crate::gl`] uploads what this builds and draws it.
//! The models and textures are read from the player's install, never
//! stored.
//!
//! Legacy NPC previews ([`Scene`], [`build`], [`build_with_skin`]) store
//! unskinned rest-pose triangles. The Outfit Designer pipeline
//! ([`DesignerScene`], [`SkinnedPiece`], [`WeaponPiece`], [`build_designer`])
//! builds skinned submeshes with bone palettes, `FaceLayers`, dye/palette
//! parameters, weapon attachments, and a [`crate::anim::CharacterRigPlayer`].

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use fmt_swtor::appearance::{Appearance, Index, Outfit};
use fmt_swtor::dds::Decoded;
use fmt_swtor::gr2;
use fmt_swtor::mat::{Material, SurfacePalette, install_path as mat_install_path};
use swtor_world::appearance::{
    chosen_material as world_chosen_material, colour_table, dye_palette, face_layers, look_dyes,
    saber_colour_from_name, skin_colour, skin_palette, weapon_color_bucket,
};
use swtor_world::assembly::{
    Gender as AssemblyGender, OutfitAssemblyRequest, OutfitSlot as AssemblySlot, ResolvedOutfit,
    ResolvedSlotColor, ResolvedWeapon, assemble_outfit,
};
use swtor_world::designer_catalog::DesignerCatalog;
use swtor_world::materials::{Alpha, Dye, Library, Maps, Resolved, ShaderKind};
use swtor_world::spawners::GR2_TO_METRES;
use tor_vfs::Install;

use crate::anim::CharacterRigPlayer;
use crate::designer_state::{DesignerState, PreviewOverride};
use crate::url::{Gender as UrlGender, OutfitBase, OutfitSlot as UrlSlot, WeaponStance};

/// A colour map the install holds, decoded.
pub type Texture = Decoded;

/// How one slot's pieces are drawn: the maps and flags of one resolved
/// material, the same ones the viewer turns into a `StandardMaterial`, so
/// both windows draw a look from one description.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub texture: Option<Arc<Texture>>,
    /// The rotation map unpacked to tangent space, for the shading detail
    /// the colour map alone does not carry.
    pub normal: Option<Arc<Texture>>,
    /// The gloss map as roughness, in its green channel as Bevy reads it.
    pub roughness: Option<Arc<Texture>>,
    /// Opacity below which a texel is not drawn; `None` draws every texel.
    pub cut: Option<f32>,
    /// A blended material: drawn see-through.
    pub blended: bool,
    /// Drawn from both sides.
    pub two_sided: bool,
    /// An `EmissiveOnly` material: drawn unlit at its own brightness.
    pub unlit: bool,
}

/// One slot's faces, ready to upload: every vertex of the model's meshes in
/// metres, wound the way its normals face, with the slot's own colour map.
#[derive(Debug, Clone)]
pub struct Piece {
    /// The slot this piece belongs to (`head`, `chest`, …).
    pub slot: String,
    /// Three floats a vertex, y up, in metres.
    pub positions: Vec<f32>,
    /// Three floats a vertex.
    pub normals: Vec<f32>,
    /// Two floats a vertex: the first texture coordinate set.
    pub uvs: Vec<f32>,
    /// Three indices a triangle, into the vertex lists above.
    pub indices: Vec<u32>,
    pub look: Look,
    /// Drawn a hair's breadth in front of whatever it lies on.
    pub overlay: bool,
}

/// A whole look, and the box it fills.
#[derive(Debug, Default)]
pub struct Scene {
    pub pieces: Vec<Piece>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Slots that could not be drawn, and why, so the window can say which.
    pub notes: Vec<String>,
}

impl Scene {
    /// The middle of the box, which is what the camera orbits.
    pub fn centre(&self) -> [f32; 3] {
        if self.pieces.is_empty() {
            return [0.0, 1.0, 0.0];
        }
        let mut out = [0.0; 3];
        for (axis, value) in out.iter_mut().enumerate() {
            *value = (self.min[axis] + self.max[axis]) * 0.5;
        }
        out
    }

    /// A radius that holds the whole look: the box's half diagonal, never
    /// zero, so a single flat piece still has a camera that can see it.
    pub fn radius(&self) -> f32 {
        if self.pieces.is_empty() {
            return 1.0;
        }
        let mut sum = 0.0;
        for axis in 0..3 {
            let half = (self.max[axis] - self.min[axis]) * 0.5;
            sum += half * half;
        }
        sum.sqrt().max(0.05)
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// Takes a piece and widens the box around it.
    fn add(&mut self, piece: Piece) {
        if self.pieces.is_empty() {
            self.min = [f32::INFINITY; 3];
            self.max = [f32::NEG_INFINITY; 3];
        }
        for at in (0..piece.positions.len()).step_by(3) {
            for axis in 0..3 {
                let value = piece.positions[at + axis];
                self.min[axis] = self.min[axis].min(value);
                self.max[axis] = self.max[axis].max(value);
            }
        }
        self.pieces.push(piece);
    }
}

/// The look an appearance describes, from the indexes already read: one
/// [`Outfit`] naming each slot's mesh, material and attachments. A slot
/// with no index is kept in the outfit's `no_index` rather than guessed at.
pub fn outfit<I: std::borrow::Borrow<Index>>(
    appearance: &Appearance,
    indexes: &HashMap<String, Option<I>>,
) -> Outfit {
    let found: Vec<Index> = appearance
        .slots
        .iter()
        .filter_map(|slot| {
            indexes
                .get(&slot.slot)
                .and_then(|index| index.as_ref().map(|i| i.borrow().clone()))
        })
        .collect();
    fmt_swtor::appearance::outfit_from(appearance, &found)
}

/// Every piece of a look, read from the install. `library` keeps the
/// decoded materials and textures, so a look that is drawn again, or two
/// slots that share a material, decode each map once.
pub fn build(install: &Install, outfit: &Outfit, library: &mut Library) -> Scene {
    build_with_skin(install, outfit, library, None, &|_| None)
}

/// The same, with the skin a character's own colour slot names painted over
/// the parts the game paints it on via `SkinB` `recolour_skin`.
pub fn build_with_skin(
    install: &Install,
    outfit: &Outfit,
    library: &mut Library,
    skin: Option<[u8; 3]>,
    dye_of: &dyn Fn(&str) -> Option<Dye>,
) -> Scene {
    let mut scene = Scene::default();
    if outfit.parts.is_empty() && !outfit.no_index.is_empty() {
        scene
            .notes
            .push(format!("no index for: {}", outfit.no_index.join(", ")));
    }
    for part in &outfit.parts {
        // A model can swap a material in for one of its own groups: a head
        // keeps its eyes that way, on the group the skin must not draw. An
        // override with index -1 means the model's `defaultMirror` group,
        // which is the eyeballs of every head that uses the short form, so
        // it answers for any group past the first.
        let overrides = &part.overrides;
        let default = part.material.as_deref();
        // The dye a record wears names two colours for this slot, and a
        // recolourable material takes them in place of its own palette.
        let dye = dye_of(&part.slot);
        let mut look_for = |group: Option<u32>| -> Look {
            let path = chosen_material(group, overrides, default);
            let Some(path) = path else {
                return Look::default();
            };
            let Some(resolved) =
                library.capped_maps_dyed(install, path, PREVIEW_MAX_SIDE, Maps::All, dye)
            else {
                return Look::default();
            };
            let mut look = look_from(&resolved);
            // The skin paints the character's own skin map via `SkinPalette::painted`
            // (`recolour_skin`), not a material the index swaps in: a head's eyes keep
            // their eye texture.
            if let Some(colour) = skin
                && SKIN_SLOTS.contains(&part.slot.as_str())
                && Some(path) == default
                && let Some(diffuse) = resolved.diffuse.as_deref()
            {
                look.texture = Some(Arc::new(resolved.skin_painted(diffuse, colour)));
            }
            look
        };
        // `OPENHERO_PARTS=1` prints what each slot draws and with what, which
        // is the quickest way to see why a piece is missing from the window.
        let report = std::env::var_os("OPENHERO_PARTS").is_some();
        if report {
            eprintln!(
                "{}: mesh {}, material {}, {} swap(s)",
                part.slot,
                name_of(&part.mesh),
                default.unwrap_or("none"),
                overrides.len()
            );
        }
        let mut files: Vec<&String> = vec![&part.mesh];
        files.extend(part.attachments.iter());
        let mut drawn = 0;
        for path in files {
            let model = match read_model(install, path) {
                Ok(model) => model,
                Err(e) => {
                    scene.notes.push(format!("{}: {e}", part.slot));
                    continue;
                }
            };
            for piece in pieces_with(&model, &part.slot, &mut look_for) {
                if report {
                    eprintln!(
                        "  {}: {} faces, {} vertices, texture {}, cut {}, blended {}, two-sided {}, overlay {}",
                        piece.slot,
                        piece.indices.len() / 3,
                        piece.positions.len() / 3,
                        piece
                            .look
                            .texture
                            .as_ref()
                            .map(|texture| format!("{}x{}", texture.width, texture.height))
                            .unwrap_or_else(|| "none".into()),
                        piece
                            .look
                            .cut
                            .map_or("none".to_string(), |cut| format!("{cut:.2}")),
                        piece.look.blended,
                        piece.look.two_sided,
                        piece.overlay
                    );
                }
                scene.add(piece);
                drawn += 1;
            }
        }
        if drawn == 0 {
            scene.notes.push(format!(
                "{}: {} has no faces to draw",
                part.slot,
                name_of(&part.mesh)
            ));
        }
    }
    scene
}

/// The material one of a model's groups draws with. The rule is shared with
/// the viewer, so both windows draw a look alike.
pub(crate) use swtor_world::appearance::chosen_material;

/// A model from the install, by path.
pub fn read_model(install: &Install, path: &str) -> Result<gr2::Model, String> {
    let bytes = install
        .read(path)
        .ok_or_else(|| format!("{} is not in the install", name_of(path)))?
        .map_err(|e| e.to_string())?;
    gr2::read(&bytes).map_err(|e| e.to_string())
}

/// The slots the game paints with the character's own skin colour.
const SKIN_SLOTS: [&str; 2] = ["head", "hand"];

/// The slots whose pieces lie on another piece's surface: a face, its hair
/// and its paints are drawn over the head rather than beside it. Drawn
/// exactly where they are, they share the head's depth and fight it, so
/// the renderer draws them a hair's breadth in front.
const OVERLAY_SLOTS: [&str; 5] = ["face", "facehair", "hair", "eyes", "facepaint"];

/// The largest side a look's maps are decoded at. The window shows one
/// figure a few hundred pixels tall, so a finer map than this is wasted
/// bytes and wasted time whenever a slot changes.
const PREVIEW_MAX_SIDE: u32 = 512;

/// How a slot's material draws, from the install. A material the install
/// does not have, or cannot read, leaves the slot its plain colour rather
/// than standing a texture in for it.
pub fn look_of(install: &Install, library: &mut Library, path: &str) -> Look {
    look_of_at(install, library, path, PREVIEW_MAX_SIDE)
}

/// The same, with a dye over the material: a garment worn in the colours a
/// record names rather than the ones its art ships with.
pub fn look_of_dyed(
    install: &Install,
    library: &mut Library,
    path: &str,
    dye: Option<Dye>,
) -> Look {
    match library.capped_maps_dyed(
        install,
        path,
        PREVIEW_MAX_SIDE,
        swtor_world::materials::Maps::All,
        dye,
    ) {
        Some(resolved) => look_from(&resolved),
        None => Look::default(),
    }
}

/// The same, reading only the diffuse map: what a small picture uses, and
/// much cheaper than a full material.
pub fn look_of_thumb(install: &Install, library: &mut Library, path: &str, cap: u32) -> Look {
    let Some(resolved) =
        library.capped_maps(install, path, cap, swtor_world::materials::Maps::Diffuse)
    else {
        return Look::default();
    };
    look_from(&resolved)
}

/// The same, with the colour map decoded no larger than `cap` texels a side.
/// The picker's pictures are 64 texels, so they read their maps far smaller
/// than the big view does; that is most of the difference in how long a
/// picture takes.
pub fn look_of_at(install: &Install, library: &mut Library, path: &str, cap: u32) -> Look {
    let Some(resolved) = library.capped(install, path, cap) else {
        return Look::default();
    };
    look_from(&resolved)
}

fn look_from(resolved: &Resolved) -> Look {
    Look {
        texture: resolved.diffuse.clone(),
        normal: resolved.normal.clone(),
        roughness: resolved.roughness.clone(),
        cut: match resolved.alpha {
            Alpha::Mask(cut) => Some(cut),
            _ => None,
        },
        blended: resolved.alpha == Alpha::Blend,
        two_sided: resolved.two_sided,
        unlit: resolved.unlit,
    }
}

/// A model's drawn meshes as pieces, all of them drawn with `look`: each
/// run of faces that share a material is one piece, turned the way its
/// normals face. The invisible collision shells are left out.
pub fn pieces_of(model: &gr2::Model, slot: &str, look: &Look) -> Vec<Piece> {
    pieces_with(model, slot, |_| look.clone())
}

/// The same, asking `look_for` for the material of each run of faces: a
/// model's groups do not all draw alike, and a head's eyes are one of the
/// groups its skin material must not draw.
pub fn pieces_with(
    model: &gr2::Model,
    slot: &str,
    mut look_for: impl FnMut(Option<u32>) -> Look,
) -> Vec<Piece> {
    let mut out = Vec::new();
    for mesh in &model.meshes {
        if !swtor_world::models::drawn(mesh) {
            continue;
        }
        for sub in mesh.submeshes() {
            if sub.indices.is_empty() {
                continue;
            }
            let look = look_for(sub.material);
            let counter_clockwise = swtor_world::models::winds(mesh, &sub.indices);
            if let Some(piece) = piece_of(mesh, &sub.indices, slot, &look, counter_clockwise) {
                out.push(piece);
            }
        }
    }
    out
}

/// One run of faces as a piece: the model's vertices in metres, and the
/// faces' indices in the order the renderer draws them.
fn piece_of(
    mesh: &gr2::Mesh,
    indices: &[u16],
    slot: &str,
    look: &Look,
    counter_clockwise: bool,
) -> Option<Piece> {
    if indices.len() < 3 {
        return None;
    }
    // Compact each submesh to only the vertices its triangles reference while
    // preserving original vertex order so multi-submesh models do not duplicate
    // unreferenced vertices per piece.
    let mut used = vec![false; mesh.vertices.len()];
    for triangle in indices.as_chunks::<3>().0 {
        if triangle
            .iter()
            .all(|&v| usize::from(v) < mesh.vertices.len())
        {
            for &v in triangle {
                used[usize::from(v)] = true;
            }
        }
    }
    let mut remap = vec![u32::MAX; mesh.vertices.len()];
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut next_vert = 0u32;
    for (orig, &keep) in used.iter().enumerate() {
        if !keep {
            continue;
        }
        remap[orig] = next_vert;
        next_vert += 1;
        let vertex = &mesh.vertices[orig];
        positions.push(vertex.position[0] * GR2_TO_METRES);
        positions.push(vertex.position[1] * GR2_TO_METRES);
        positions.push(vertex.position[2] * GR2_TO_METRES);
        normals.push(vertex.normal[0]);
        normals.push(vertex.normal[1]);
        normals.push(vertex.normal[2]);
        uvs.push(vertex.uv[0][0]);
        uvs.push(vertex.uv[0][1]);
    }
    let mut faces = Vec::with_capacity(indices.len());
    for triangle in indices.as_chunks::<3>().0 {
        let tri = if counter_clockwise {
            [triangle[0], triangle[1], triangle[2]]
        } else {
            [triangle[0], triangle[2], triangle[1]]
        };
        if tri.iter().any(|&v| usize::from(v) >= mesh.vertices.len()) {
            continue;
        }
        for orig in tri {
            faces.push(remap[usize::from(orig)]);
        }
    }
    if faces.is_empty() {
        return None;
    }
    Some(Piece {
        slot: slot.to_string(),
        positions,
        normals,
        uvs,
        indices: faces,
        look: look.clone(),
        overlay: OVERLAY_SLOTS.contains(&slot),
    })
}

/// A file name without its folder, for a line the player reads.
pub fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

// ---------------------------------------------------------------------------
// Outfit Designer Skinned Scene & Shader Pipeline (M3)
// ---------------------------------------------------------------------------

/// Optional portrait lightramp texture path shipped in SWTOR archives.
pub const PORTRAIT_LIGHTRAMP_PATH: &str =
    "/resources/art/lights/ui_character_portrait_lightramp.dds";

/// Character shader program family selected for OpenGL 3.3 rendering in M4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DesignerShaderKind {
    SkinB,
    Garment,
    HairC,
    Eye,
    #[default]
    Uber,
    SaberBlade,
}

impl DesignerShaderKind {
    /// Maps a `swtor_world::materials::ShaderKind` into the Outfit Designer
    /// shader family.
    pub fn from_material_shader(shader: ShaderKind) -> Self {
        match shader {
            ShaderKind::Skin => Self::SkinB,
            ShaderKind::Garment | ShaderKind::GarmentScrolling => Self::Garment,
            ShaderKind::Hair => Self::HairC,
            ShaderKind::Eye => Self::Eye,
            _ => Self::Uber,
        }
    }
}

/// Palette HSbc and specular/metallic parameters for primary or secondary dye channels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaletteParams {
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub specular: [f32; 3],
    pub metallic_specular: [f32; 3],
    pub car_paint: [f32; 4],
    pub metallic_adjust: [f32; 4],
    pub env_map_adjust: [f32; 4],
}

impl Default for PaletteParams {
    fn default() -> Self {
        Self::from(SurfacePalette::default())
    }
}

impl From<SurfacePalette> for PaletteParams {
    fn from(p: SurfacePalette) -> Self {
        Self {
            hue: p.hue,
            saturation: p.saturation,
            brightness: p.brightness,
            contrast: p.contrast,
            specular: p.specular,
            metallic_specular: p.metallic_specular,
            car_paint: p.car_paint,
            metallic_adjust: p.metallic_adjust,
            env_map_adjust: p.env_map_adjust,
        }
    }
}

/// Geometry and color specification for one lightsaber blade emitter on a hilt.
#[derive(Debug, Clone, PartialEq)]
pub struct SaberBladeSpec {
    /// Emitter origin in weapon-local space (metres).
    pub origin: [f32; 3],
    /// Normalized blade direction in weapon-local space.
    pub direction: [f32; 3],
    /// Blade length in metres (from `fx_saber` -> `fx_clash`, or 1.05 m default).
    pub length: f32,
    /// Inner blade core RGB color in linear/sRGB 0..1.
    pub core_color: [f32; 3],
    /// Outer blade glow RGB color in 0..1.
    pub glow_color: [f32; 3],
    /// Inner core radius in metres.
    pub core_radius: f32,
    /// Outer glow aura radius in metres.
    pub glow_radius: f32,
}

/// Weapon socket, blade, crystal, and tuning metadata attached to mainhand/offhand gear.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponAttachment {
    pub slot: UrlSlot,
    pub item_id: u64,
    pub name: String,
    /// Hand bone used when drawn (`RightWeapon` or `LeftWeapon`).
    pub drawn_bone: String,
    /// Body socket used when stowed (`socket_saber_left`, `socket_pistol_right`, etc.).
    pub stowed_bone: Option<String>,
    /// Active bone name matching the current stance.
    pub active_bone: String,
    pub drawn: bool,
    pub blades: Vec<SaberBladeSpec>,
    pub crystal_color_name: Option<String>,
    pub crystal_rgb: Option<[f32; 3]>,
    pub tuning_item_id: Option<u64>,
    pub tuning_epp_id: Option<u64>,
    pub tuning_fx_spec: Option<String>,
    pub fx_spec: Option<String>,
}

/// Compacted submesh geometry with skinning weights and bone palette indices.
#[derive(Debug, Clone, Default)]
pub struct SkinnedMeshData {
    /// Vertex positions in model space, metres, y up.
    pub positions: Vec<[f32; 3]>,
    /// Vertex normals in model space.
    pub normals: Vec<[f32; 3]>,
    /// Tangent vectors `(x, y, z, bitangent_sign)`.
    pub tangents: Vec<[f32; 4]>,
    /// Primary texture coordinates (`UV0`).
    pub uvs: Vec<[f32; 2]>,
    /// Optional secondary texture coordinates (`UV1`).
    pub uvs1: Vec<[f32; 2]>,
    /// Counter-clockwise triangle indices into vertex arrays.
    pub indices: Vec<u32>,
    /// Global bone indices into [`CharacterRigPlayer::bone_matrices`].
    pub bone_indices: Vec<[u16; 4]>,
    /// Normalized skinning weights corresponding to `bone_indices`.
    pub bone_weights: Vec<[f32; 4]>,
    /// Sorted unique global bone indices referenced by vertices in this submesh.
    pub used_bones: Vec<u16>,
    /// Per-vertex bone indices remapped into `0..used_bones.len()` for per-submesh
    /// uniform palettes (`used_bones.len() <= 64`).
    pub local_bone_indices: Vec<[u16; 4]>,
    /// True when the submesh carries skinning weights against skeleton bones.
    pub has_skin: bool,
}

impl SkinnedMeshData {
    /// Builds a compacted bone palette for this submesh from the full rig pose.
    pub fn submesh_bone_palette(&self, rig_bones: &[glam::Mat4]) -> Vec<glam::Mat4> {
        self.used_bones
            .iter()
            .map(|&idx| {
                rig_bones
                    .get(idx as usize)
                    .copied()
                    .unwrap_or(glam::Mat4::IDENTITY)
            })
            .collect()
    }

    /// Evaluates CPU linear-blend skinning of `self.positions` against `bone_matrices`.
    pub fn skin_positions(&self, bone_matrices: &[glam::Mat4]) -> Vec<[f32; 3]> {
        if !self.has_skin || bone_matrices.is_empty() {
            return self.positions.clone();
        }
        let mut out = Vec::with_capacity(self.positions.len());
        for (i, &pos) in self.positions.iter().enumerate() {
            let indices = self.bone_indices.get(i).copied().unwrap_or([0; 4]);
            let weights = self.bone_weights.get(i).copied().unwrap_or([0.0; 4]);
            let v = glam::Vec4::new(pos[0], pos[1], pos[2], 1.0);
            let mut accum = glam::Vec3::ZERO;
            let mut total = 0.0f32;
            for slot in 0..4 {
                let w = weights[slot];
                if w <= 0.0 {
                    continue;
                }
                if let Some(&mat) = bone_matrices.get(indices[slot] as usize) {
                    accum += (mat * v).truncate() * w;
                    total += w;
                }
            }
            if total > 0.0 {
                out.push((accum / total).to_array());
            } else {
                out.push(pos);
            }
        }
        out
    }

    /// Evaluates CPU linear-blend skinning of both positions and normals.
    pub fn skin_positions_and_normals(
        &self,
        bone_matrices: &[glam::Mat4],
    ) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        if !self.has_skin || bone_matrices.is_empty() {
            return (self.positions.clone(), self.normals.clone());
        }
        let mut out_pos = Vec::with_capacity(self.positions.len());
        let mut out_norm = Vec::with_capacity(self.normals.len());
        for (i, &pos) in self.positions.iter().enumerate() {
            let norm = self.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let indices = self.bone_indices.get(i).copied().unwrap_or([0; 4]);
            let weights = self.bone_weights.get(i).copied().unwrap_or([0.0; 4]);
            let pv = glam::Vec4::new(pos[0], pos[1], pos[2], 1.0);
            let nv = glam::Vec4::new(norm[0], norm[1], norm[2], 0.0);
            let mut p_acc = glam::Vec3::ZERO;
            let mut n_acc = glam::Vec3::ZERO;
            let mut total = 0.0f32;
            for slot in 0..4 {
                let w = weights[slot];
                if w <= 0.0 {
                    continue;
                }
                if let Some(&mat) = bone_matrices.get(indices[slot] as usize) {
                    p_acc += (mat * pv).truncate() * w;
                    n_acc += (mat * nv).truncate() * w;
                    total += w;
                }
            }
            if total > 0.0 {
                out_pos.push((p_acc / total).to_array());
                let n = n_acc.normalize_or_zero();
                out_norm.push(if n.length_squared() > 0.5 {
                    n.to_array()
                } else {
                    norm
                });
            } else {
                out_pos.push(pos);
                out_norm.push(norm);
            }
        }
        (out_pos, out_norm)
    }

    /// Computes `(min, max)` axis-aligned bounds in metres, optionally skinned
    /// against `bone_matrices`.
    pub fn bounds(&self, bone_matrices: Option<&[glam::Mat4]>) -> Option<([f32; 3], [f32; 3])> {
        if self.positions.is_empty() {
            return None;
        }
        let skinned;
        let pts = match bone_matrices {
            Some(mats) if self.has_skin && !mats.is_empty() => {
                skinned = self.skin_positions(mats);
                skinned.as_slice()
            }
            _ => self.positions.as_slice(),
        };
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut any = false;
        for &p in pts {
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            any = true;
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        any.then_some((min, max))
    }
}

/// Complete material maps and shading uniforms for one [`SkinnedPiece`] or [`WeaponPiece`].
#[derive(Debug, Clone, Default)]
pub struct DesignerMaterial {
    pub shader: DesignerShaderKind,
    pub diffuse: Option<Arc<Texture>>,
    pub normal: Option<Arc<Texture>>,
    /// Raw/tinted `_s.dds` specular gloss texture (`rgb` = specular tint, `a` = exponent).
    pub specular: Option<Arc<Texture>>,
    /// Metallic-roughness map (`g` = roughness, `b` = metallic).
    pub roughness: Option<Arc<Texture>>,
    pub palette_mask: Option<Arc<Texture>>,
    /// Hair strand direction map (`HairC`).
    pub direction_map: Option<Arc<Texture>>,
    /// Packed `RotationMap1` for `Eye` dual-normal evaluation.
    pub raw_rotation: Option<Arc<Texture>>,
    /// `SkinB` age/scar normal + mask map.
    pub age_map: Option<Arc<Texture>>,
    /// Face complexion layer (`FaceLayers::complexion`).
    pub complexion: Option<Arc<Texture>>,
    /// Face cosmetics/makeup layer (`FaceLayers::cosmetics`).
    pub cosmetics: Option<Arc<Texture>>,
    /// Facepaint/tattoo layer (`FaceLayers::facepaint`).
    pub facepaint: Option<Arc<Texture>>,
    /// Optional `/resources/art/lights/ui_character_portrait_lightramp.dds` LUT.
    pub lightramp: Option<Arc<Texture>>,
    pub emissive: Option<Arc<Texture>>,
    pub primary_palette: Option<PaletteParams>,
    pub secondary_palette: Option<PaletteParams>,
    pub primary_hue_id: Option<u32>,
    pub secondary_hue_id: Option<u32>,
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    pub tint_color: [f32; 4],
    pub skin_color: Option<[u8; 3]>,
    pub hair_color: Option<[u8; 3]>,
    pub eye_color: Option<[u8; 3]>,
    pub flush_tone: [f32; 3],
    pub flesh_brightness: f32,
    pub rim_width: f32,
    pub rim_strength: f32,
    pub cut: Option<f32>,
    pub blended: bool,
    pub two_sided: bool,
    pub unlit: bool,
    pub overlay: bool,
}

/// One skinned character or armor submesh ready for GL 3.3 / GLES 3.0 rendering.
#[derive(Debug, Clone)]
pub struct SkinnedPiece {
    pub slot: String,
    pub mesh_name: String,
    pub mesh: SkinnedMeshData,
    pub shader: DesignerShaderKind,
    pub material: DesignerMaterial,
    pub overlay: bool,
    pub weapon_attachment: Option<WeaponAttachment>,
}

impl SkinnedPiece {
    /// CPU skinning helper for bounds and offscreen thumbnail rendering.
    pub fn skin_positions(&self, bone_matrices: &[glam::Mat4]) -> Vec<[f32; 3]> {
        self.mesh.skin_positions(bone_matrices)
    }

    /// CPU skinning helper returning skinned positions and normals.
    pub fn skin_positions_and_normals(
        &self,
        bone_matrices: &[glam::Mat4],
    ) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        self.mesh.skin_positions_and_normals(bone_matrices)
    }
}

/// One weapon submesh attached to a hand or stow socket bone, with optional saber blades.
#[derive(Debug, Clone)]
pub struct WeaponPiece {
    pub slot: UrlSlot,
    pub mesh_name: String,
    pub mesh: SkinnedMeshData,
    pub shader: DesignerShaderKind,
    pub material: DesignerMaterial,
    pub attachment: WeaponAttachment,
}

impl WeaponPiece {
    /// Transforms weapon-local vertex positions by `socket` into character model space.
    pub fn transformed_positions(&self, socket: glam::Mat4) -> Vec<[f32; 3]> {
        self.mesh
            .positions
            .iter()
            .map(|&p| {
                (socket * glam::Vec4::new(p[0], p[1], p[2], 1.0))
                    .truncate()
                    .to_array()
            })
            .collect()
    }
}

/// Assembled Outfit Designer 3D scene holding skinned character pieces,
/// attached weapons/blades, static rest-pose rig sockets, bounds, and
/// non-fatal archive diagnostics.
#[derive(Debug, Clone)]
pub struct DesignerScene {
    pub pieces: Vec<SkinnedPiece>,
    pub weapons: Vec<WeaponPiece>,
    pub rig: CharacterRigPlayer,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub head_center: [f32; 3],
    pub diagnostics: Vec<String>,
    pub resolved: ResolvedOutfit,
}

impl DesignerScene {
    /// Returns true if no character or weapon geometry was assembled.
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty() && self.weapons.is_empty()
    }

    /// Center of the scene bounding box in metres.
    pub fn centre(&self) -> [f32; 3] {
        [
            (self.bounds_min[0] + self.bounds_max[0]) * 0.5,
            (self.bounds_min[1] + self.bounds_max[1]) * 0.5,
            (self.bounds_min[2] + self.bounds_max[2]) * 0.5,
        ]
    }

    /// Bounding sphere radius in metres (never zero).
    pub fn radius(&self) -> f32 {
        let mut sum = 0.0f32;
        for axis in 0..3 {
            let half = (self.bounds_max[axis] - self.bounds_min[axis]) * 0.5;
            sum += half * half;
        }
        sum.sqrt().max(0.05)
    }

    /// Skins piece `piece_index` against the current `self.rig.bone_matrices`.
    pub fn skin_piece_positions(&self, piece_index: usize) -> Option<Vec<[f32; 3]>> {
        self.pieces
            .get(piece_index)
            .map(|piece| piece.skin_positions(&self.rig.bone_matrices))
    }

    /// Recomputes `bounds_min`, `bounds_max`, and `head_center` using the
    /// current `self.rig` transforms, attached weapons, and drawn saber blades.
    pub fn recompute_bounds(&mut self) {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut any = false;

        let mut head_min = [f32::INFINITY; 3];
        let mut head_max = [f32::NEG_INFINITY; 3];
        let mut any_head = false;

        let mut include_point = |p: [f32; 3]| {
            if !p.iter().all(|v| v.is_finite()) {
                return;
            }
            any = true;
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        };

        for piece in &self.pieces {
            let positions = piece.skin_positions(&self.rig.bone_matrices);
            let is_head = piece.slot == "head";
            for p in positions {
                include_point(p);
                if is_head && p.iter().all(|v| v.is_finite()) {
                    any_head = true;
                    for axis in 0..3 {
                        head_min[axis] = head_min[axis].min(p[axis]);
                        head_max[axis] = head_max[axis].max(p[axis]);
                    }
                }
            }
        }

        for weapon in &self.weapons {
            let socket = self
                .rig
                .bone_transform(&weapon.attachment.active_bone)
                .unwrap_or_else(|| match weapon.slot {
                    UrlSlot::Offhand => self.rig.left_hand,
                    _ => self.rig.right_hand,
                });
            for p in weapon.transformed_positions(socket) {
                include_point(p);
            }
            if weapon.attachment.drawn {
                for blade in &weapon.attachment.blades {
                    let o = glam::Vec3::from_array(blade.origin);
                    let d = glam::Vec3::from_array(blade.direction).normalize_or_zero();
                    let tip = o + d * blade.length;
                    include_point((socket * o.extend(1.0)).truncate().to_array());
                    include_point((socket * tip.extend(1.0)).truncate().to_array());
                }
            }
        }

        if any {
            self.bounds_min = min;
            self.bounds_max = max;
        } else {
            self.bounds_min = [0.0, 0.0, 0.0];
            self.bounds_max = [0.0, 1.8, 0.0];
        }

        if any_head {
            self.head_center = [
                (head_min[0] + head_max[0]) * 0.5,
                (head_min[1] + head_max[1]) * 0.5,
                (head_min[2] + head_max[2]) * 0.5,
            ];
        } else if self.rig.bone_transform("Head").is_some() && self.rig.head.is_finite() {
            self.head_center = self.rig.head.w_axis.truncate().to_array();
        } else {
            self.head_center = [
                (self.bounds_min[0] + self.bounds_max[0]) * 0.5,
                self.bounds_min[1] + (self.bounds_max[1] - self.bounds_min[1]) * 0.85,
                (self.bounds_min[2] + self.bounds_max[2]) * 0.5,
            ];
        }
    }
}

/// Converts a [`DesignerState`] into an [`OutfitAssemblyRequest`] without requiring
/// a [`DesignerCatalog`] reference.
pub fn assembly_request_from_state(state: &DesignerState) -> OutfitAssemblyRequest {
    assembly_request_from_state_with_catalog(None, state)
}

/// Converts a [`DesignerState`] into an [`OutfitAssemblyRequest`], handling
/// `compare`, `hover_preview`, `unify`, `hide`, `stance`, and `wearer`.
pub fn assembly_request_from_state_with_catalog(
    _catalog: Option<&DesignerCatalog>,
    state: &DesignerState,
) -> OutfitAssemblyRequest {
    let query = state.displayed_query();
    let effective = state.effective_outfit();

    let set_id = effective.base.and_then(|base| match base {
        OutfitBase::Set(id) => Some(id),
        OutfitBase::Npc(_) => None,
    });
    let base_npc_id = effective.base.and_then(|base| match base {
        OutfitBase::Npc(id) => Some(id),
        OutfitBase::Set(_) => None,
    });

    let use_npc_wearer = query
        .wearer
        .as_deref()
        .is_some_and(|w| w.eq_ignore_ascii_case("npc"));
    let wearer_override_id = query
        .wearer
        .as_deref()
        .and_then(|w| w.trim().parse::<u64>().ok());

    let (npc_id, wearer_npc) = if use_npc_wearer {
        (base_npc_id, base_npc_id)
    } else if let Some(wid) = wearer_override_id {
        (base_npc_id, Some(wid))
    } else {
        (base_npc_id, None)
    };

    let mut slots: BTreeMap<AssemblySlot, Option<u64>> = BTreeMap::new();
    let mut dyes: BTreeMap<AssemblySlot, u64> = BTreeMap::new();

    for url_slot in UrlSlot::ALL {
        let asm_slot = to_assembly_slot(url_slot);
        let eff_slot = effective.slot(url_slot);
        let preview_cleared = !query.compare
            && matches!(
                state.hover_preview(),
                PreviewOverride::SlotItem { slot, item_id: 0 } if *slot == url_slot
            );
        if let Some(item_id) = eff_slot.item_id {
            slots.insert(asm_slot, Some(item_id));
        } else if query.outfit.slots.get(&url_slot) == Some(&0) || preview_cleared {
            slots.insert(asm_slot, Some(0));
        }

        if url_slot.is_armor() && !eff_slot.unified_to_chest {
            if let Some(dye_id) = eff_slot.dye_id {
                dyes.insert(asm_slot, dye_id);
            }
        }
    }

    OutfitAssemblyRequest {
        origin: query.origin.background_key().to_string(),
        species: query.species.background_species(query.origin).to_string(),
        gender: match query.gender {
            UrlGender::Male => AssemblyGender::Male,
            UrlGender::Female => AssemblyGender::Female,
        },
        look: query.look.clone(),
        set_id,
        npc_id,
        wearer_npc,
        slots,
        dyes,
        mainhand_crystal: effective.slot(UrlSlot::Mainhand).crystal_id,
        offhand_crystal: effective.slot(UrlSlot::Offhand).crystal_id,
        mainhand_tuning: effective.slot(UrlSlot::Mainhand).tuning_id,
        offhand_tuning: effective.slot(UrlSlot::Offhand).tuning_id,
        hide_head: effective.hide_head,
        unify_colors: effective.unify_colors,
        drawn: query.stance != Some(WeaponStance::Stowed),
    }
}

/// Assembles a complete [`DesignerScene`] offline from `install`, `catalog`,
/// `library`, and `state`, recording non-fatal missing-asset diagnostics cleanly
/// without panicking.
pub fn build_designer(
    install: &Install,
    catalog: &DesignerCatalog,
    library: &mut Library,
    state: &DesignerState,
) -> Result<DesignerScene, String> {
    let query = state.displayed_query();
    let req = assembly_request_from_state_with_catalog(Some(catalog), state);
    let resolved = assemble_outfit(install, catalog, &req)?;
    let mut diagnostics = Vec::new();

    // Load skeleton in static rest/bind pose.
    let rig = load_rig(install, &resolved, &mut diagnostics);

    // Resolve character skin, hair, eye colours, and FaceLayers.
    let skin_rgb = skin_colour(install, &resolved.appearance);
    let skin_pal = resolve_skin_palette(install, catalog, &resolved.appearance);
    let dyes_map = resolve_look_dyes(install, catalog, &resolved.appearance);
    let hair_dye = dyes_map.get("hair").copied();
    let eye_dye = dyes_map.get("eyes").copied();
    let hair_rgb = hair_dye.map(|d| d.0);
    let eye_rgb = eye_dye.map(|d| d.0);
    let faces = face_layers(install, &resolved.appearance);

    let lightramp = library.texture(install, PORTRAIT_LIGHTRAMP_PATH, 256);

    let mut face_tex_cache: HashMap<String, Option<Arc<Texture>>> = HashMap::new();
    let mut load_face_tex = |path: &Option<String>, lib: &mut Library| -> Option<Arc<Texture>> {
        let p = path.as_ref()?;
        if let Some(cached) = face_tex_cache.get(p) {
            return cached.clone();
        }
        let tex = lib.texture(install, p, PREVIEW_MAX_SIDE);
        if tex.is_none() {
            diagnostics.push(format!("missing face layer texture: {p}"));
        }
        face_tex_cache.insert(p.clone(), tex.clone());
        tex
    };

    let complexion_tex = load_face_tex(&faces.complexion, library);
    let cosmetics_tex = load_face_tex(&faces.cosmetics, library);
    let scar_tex = load_face_tex(&faces.scar, library);
    let facepaint_tex = load_face_tex(&faces.facepaint, library);

    // Assemble body, head, hair, and armor pieces.
    let mut pieces = Vec::new();
    for part in &resolved.slots {
        let Some(mesh_path) = part.mesh_path.as_deref() else {
            continue;
        };

        let mut files: Vec<&str> = vec![mesh_path];
        for att in &part.attachment_paths {
            files.push(att.as_str());
        }

        let is_hair_slot = part.app_slot == "hair"
            || (part.app_slot == "facehair"
                && !mesh_path.to_ascii_lowercase().contains("cyber")
                && !part
                    .material_path
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("cyber"));
        let garment_dye = (!is_hair_slot && part.app_slot != "head")
            .then(|| dye_from_slot_color(install, catalog, &part.color))
            .flatten();

        for path in files {
            let mut model = match read_model(install, path) {
                Ok(m) => m,
                Err(err) => {
                    diagnostics.push(format!("{}: {err}", part.app_slot));
                    continue;
                }
            };
            if is_npc_head(&part.app_slot, path) {
                tails_follow_the_neck(&mut model);
            }

            let part_material = part.material_path.as_deref();
            for mesh in &model.meshes {
                if !swtor_world::models::drawn(mesh) || mesh.indices.is_empty() {
                    continue;
                }
                for sub in mesh.submeshes() {
                    if sub.indices.is_empty() {
                        continue;
                    }
                    let mat_path =
                        world_chosen_material(sub.material, &part.overrides, part_material)
                            .map(str::to_string)
                            .or_else(|| {
                                sub.material
                                    .and_then(|idx| model.materials.get(idx as usize))
                                    .and_then(|name| mat_install_path(name))
                            });

                    let is_eye_group =
                        part.app_slot == "head" && mat_path.as_deref() != part_material;
                    let group_dye = if is_eye_group {
                        eye_dye
                    } else if is_hair_slot {
                        None
                    } else {
                        match (garment_dye, mat_path.as_deref()) {
                            (Some(dye), Some(mp)) => {
                                Some(fill_single_channel_from_mat(install, mp, &part.color, dye))
                            }
                            _ => garment_dye,
                        }
                    };
                    let group_hair_dye = is_hair_slot.then_some(hair_dye).flatten();

                    let resolved_mat = mat_path.as_deref().and_then(|mp| {
                        let res = library.capped_maps_dyed_hair(
                            install,
                            mp,
                            PREVIEW_MAX_SIDE,
                            Maps::All,
                            group_dye,
                            group_hair_dye,
                        );
                        if res.is_none() {
                            diagnostics.push(format!("{}: missing material {mp}", part.app_slot));
                        }
                        res
                    });

                    let mut mat = build_designer_material(
                        resolved_mat.as_deref(),
                        &part.color,
                        lightramp.as_ref(),
                        skin_rgb,
                        hair_rgb,
                        eye_rgb,
                        OVERLAY_SLOTS.contains(&part.app_slot.as_str()),
                    );

                    // SkinB palette painting + FaceLayers compositing.
                    if let Some(res) = resolved_mat.as_deref()
                        && res.shader == ShaderKind::Skin
                        && res.takes_skin
                        && !is_eye_group
                    {
                        if let Some(diffuse) = res.diffuse.as_deref() {
                            let mut painted = if let Some(pal) = skin_pal {
                                res.skin_painted_palette(diffuse, pal)
                            } else if let Some(rgb) = skin_rgb {
                                res.skin_painted(diffuse, rgb)
                            } else {
                                diffuse.clone()
                            };
                            if part.app_slot == "head" && !faces.is_empty() {
                                painted = swtor_world::materials::painted_face(
                                    &painted,
                                    complexion_tex.as_deref(),
                                    cosmetics_tex.as_deref(),
                                    scar_tex.as_deref(),
                                    facepaint_tex.as_deref(),
                                    res.character.flush_tone,
                                );
                            }
                            mat.diffuse = Some(Arc::new(painted));
                        }
                        if part.app_slot == "head" {
                            mat.complexion = complexion_tex.clone();
                            mat.cosmetics = cosmetics_tex.clone();
                            mat.facepaint = facepaint_tex.clone();
                            if let (Some(base_norm), Some(scar)) =
                                (res.normal.as_deref(), scar_tex.as_deref())
                            {
                                mat.normal = Some(Arc::new(
                                    swtor_world::materials::scarred_normal(base_norm, scar),
                                ));
                            }
                        }
                        if let Some(pal) = skin_pal
                            && let Some(tinted_gloss) = res.skin_gloss_palette(pal)
                        {
                            mat.specular = Some(Arc::new(tinted_gloss));
                        }
                    }

                    let counter_clockwise = swtor_world::models::winds(mesh, &sub.indices);
                    if let Some(skinned_mesh) = build_skinned_submesh(
                        mesh,
                        &sub.indices,
                        counter_clockwise,
                        rig.skeleton(),
                    ) {
                        pieces.push(SkinnedPiece {
                            slot: part.app_slot.clone(),
                            mesh_name: mesh.name.clone(),
                            mesh: skinned_mesh,
                            shader: mat.shader,
                            material: mat,
                            overlay: OVERLAY_SLOTS.contains(&part.app_slot.as_str()),
                            weapon_attachment: None,
                        });
                    }
                }
            }
        }
    }

    // Assemble mainhand & offhand weapon meshes and lightsaber blade specifications.
    let mut weapons = Vec::new();
    let drawn = query.stance != Some(WeaponStance::Stowed);
    for (url_slot, resolved_weapon) in [
        (UrlSlot::Mainhand, resolved.mainhand.as_ref()),
        (UrlSlot::Offhand, resolved.offhand.as_ref()),
    ] {
        let Some(w) = resolved_weapon else {
            continue;
        };
        build_weapon_pieces(
            install,
            library,
            url_slot,
            w,
            drawn,
            lightramp.as_ref(),
            &mut weapons,
            &mut diagnostics,
        );
    }

    let mut scene = DesignerScene {
        pieces,
        weapons,
        rig,
        bounds_min: [0.0; 3],
        bounds_max: [0.0; 3],
        head_center: [0.0, 1.6, 0.0],
        diagnostics,
        resolved,
    };
    scene.recompute_bounds();
    Ok(scene)
}

fn load_rig(
    install: &Install,
    resolved: &ResolvedOutfit,
    diagnostics: &mut Vec<String>,
) -> CharacterRigPlayer {
    let mut candidates = Vec::new();
    if let Some(path) = &resolved.skeleton_path {
        candidates.push(path.clone());
    }
    if !resolved.body_type.is_empty() {
        candidates.push(format!(
            "/resources/art/dynamic/spec/{}new_skeleton.gr2",
            resolved.body_type
        ));
        candidates.push(format!(
            "/resources/art/dynamic/spec/{}_skeleton.gr2",
            resolved.body_type
        ));
    }
    candidates.push(swtor_world::clips::SKELETON.to_string());

    for path in candidates {
        if let Ok(model) = read_model(install, &path) {
            return CharacterRigPlayer::from_skeleton(model);
        }
    }

    diagnostics.push(format!(
        "skeleton not found for body type '{}' (using empty bind pose)",
        resolved.body_type
    ));
    CharacterRigPlayer::empty()
}

fn to_assembly_slot(slot: UrlSlot) -> AssemblySlot {
    match slot {
        UrlSlot::Head => AssemblySlot::Head,
        UrlSlot::Chest => AssemblySlot::Chest,
        UrlSlot::Hands => AssemblySlot::Hands,
        UrlSlot::Wrists => AssemblySlot::Wrists,
        UrlSlot::Waist => AssemblySlot::Waist,
        UrlSlot::Legs => AssemblySlot::Legs,
        UrlSlot::Feet => AssemblySlot::Feet,
        UrlSlot::Mainhand => AssemblySlot::MainHand,
        UrlSlot::Offhand => AssemblySlot::OffHand,
    }
}

fn resolve_skin_palette(
    install: &Install,
    catalog: &DesignerCatalog,
    appearance: &Appearance,
) -> Option<SurfacePalette> {
    if let Some(pal) = skin_palette(install, appearance) {
        return Some(pal);
    }
    let id = appearance.slot("skincolor")?.model;
    let table = colour_table(install, "skincolor")?;
    let stem = table
        .art_name(id)
        .map(str::to_string)
        .or_else(|| {
            let file = table.file(id)?;
            let name = file.rsplit(['/', '\\']).next()?;
            Some(
                name.strip_suffix(".xml")
                    .unwrap_or(name)
                    .to_ascii_lowercase(),
            )
        })?;
    let fqn = format!("dynamic.skincolor.{stem}");
    catalog.dynamic_palettes.get(&fqn).copied()
}

fn resolve_look_dyes(
    install: &Install,
    catalog: &DesignerCatalog,
    appearance: &Appearance,
) -> HashMap<String, Dye> {
    let mut dyes = look_dyes(install, appearance);
    for (slot, key) in [("haircolor", "hair"), ("eyecolor", "eyes")] {
        let Some(id) = appearance.slot(slot).map(|s| s.model) else {
            continue;
        };
        let Some(table) = colour_table(install, slot) else {
            continue;
        };
        if dyes.get(key).and_then(|d| d.palettes()).is_some() {
            continue;
        }
        let stem = table.art_name(id).map(str::to_string).or_else(|| {
            let file = table.file(id)?;
            let name = file.rsplit(['/', '\\']).next()?;
            Some(
                name.strip_suffix(".xml")
                    .unwrap_or(name)
                    .to_ascii_lowercase(),
            )
        });
        let Some(stem) = stem else {
            continue;
        };
        let fqn = format!("dynamic.{slot}.{stem}");
        if let Some(&pal) = catalog.dynamic_palettes.get(&fqn) {
            let rgb = table.get(id).unwrap_or([128, 128, 128]);
            if key == "eyes" {
                dyes.insert(
                    key.to_string(),
                    Dye::with_palettes(rgb, [235, 232, 228], Some([pal, SurfacePalette::default()])),
                );
            } else {
                dyes.insert(key.to_string(), Dye::with_palettes(rgb, rgb, Some([pal, pal])));
            }
        }
    }
    dyes
}

fn dye_from_slot_color(
    install: &Install,
    catalog: &DesignerCatalog,
    color: &ResolvedSlotColor,
) -> Option<Dye> {
    if color.primary_hue.is_none()
        && color.secondary_hue.is_none()
        && color.primary_palette.is_none()
        && color.secondary_palette.is_none()
        && color.primary_rep.is_none()
        && color.secondary_rep.is_none()
    {
        return None;
    }

    let table = colour_table(install, "garmenthue");
    let to_u8 = |rgb: [f32; 3]| -> [u8; 3] {
        [
            (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    };

    let pri_rgb = color
        .primary_hue
        .and_then(|id| {
            table
                .as_ref()
                .and_then(|t| t.get(id))
                .or_else(|| {
                    catalog
                        .garment_colours
                        .as_ref()
                        .and_then(|c| c.get(id))
                })
        })
        .or_else(|| color.primary_rep.map(to_u8))
        .unwrap_or([128, 128, 128]);

    let sec_rgb = color
        .secondary_hue
        .and_then(|id| {
            table
                .as_ref()
                .and_then(|t| t.get(id))
                .or_else(|| {
                    catalog
                        .garment_colours
                        .as_ref()
                        .and_then(|c| c.get(id))
                })
        })
        .or_else(|| color.secondary_rep.map(to_u8))
        .unwrap_or(pri_rgb);

    let pri_pal = color.primary_palette.or_else(|| {
        color
            .primary_hue
            .and_then(|id| catalog.garment_hue_palette(install, id))
            .or_else(|| {
                color
                    .primary_hue
                    .and_then(|id| table.as_ref().and_then(|t| dye_palette(install, t, id)))
            })
    });
    let sec_pal = color.secondary_palette.or_else(|| {
        color
            .secondary_hue
            .and_then(|id| catalog.garment_hue_palette(install, id))
            .or_else(|| {
                color
                    .secondary_hue
                    .and_then(|id| table.as_ref().and_then(|t| dye_palette(install, t, id)))
            })
    });

    let palettes = match (pri_pal, sec_pal) {
        (Some(p), Some(s)) => Some([p, s]),
        (Some(p), None) if color.secondary_hue.is_none() && color.secondary_rep.is_none() => {
            Some([p, p])
        }
        (None, Some(s)) if color.primary_hue.is_none() && color.primary_rep.is_none() => {
            Some([s, s])
        }
        _ => None,
    };

    Some(Dye::with_palettes(pri_rgb, sec_rgb, palettes))
}

fn fill_single_channel_from_mat(
    install: &Install,
    mat_path: &str,
    color: &ResolvedSlotColor,
    dye: Dye,
) -> Dye {
    let Dye(pri_rgb, sec_rgb, _) = dye;
    let Some([p0, p1]) = dye.palettes() else {
        return dye;
    };
    let only_primary = color.primary_palette.is_some()
        && color.secondary_palette.is_none()
        && color.secondary_hue.is_none()
        && color.secondary_rep.is_none();
    let only_secondary = color.secondary_palette.is_some()
        && color.primary_palette.is_none()
        && color.primary_hue.is_none()
        && color.primary_rep.is_none();
    if !only_primary && !only_secondary {
        return dye;
    }
    let Some(Ok(bytes)) = install.read(mat_path) else {
        return dye;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return dye;
    };
    let Ok(mat) = Material::read(text) else {
        return dye;
    };
    let Some(recolour) = mat.surface_maps().recolour else {
        return dye;
    };
    let palettes = if only_primary {
        [p0, recolour.palettes[1]]
    } else {
        [recolour.palettes[0], p1]
    };
    Dye::with_palettes(pri_rgb, sec_rgb, Some(palettes))
}

#[allow(clippy::too_many_arguments)]
fn build_designer_material(
    resolved: Option<&Resolved>,
    color: &ResolvedSlotColor,
    lightramp: Option<&Arc<Texture>>,
    skin_color: Option<[u8; 3]>,
    hair_color: Option<[u8; 3]>,
    eye_color: Option<[u8; 3]>,
    overlay: bool,
) -> DesignerMaterial {
    let Some(res) = resolved else {
        return DesignerMaterial {
            primary_palette: color.primary_palette.map(PaletteParams::from),
            secondary_palette: color.secondary_palette.map(PaletteParams::from),
            primary_hue_id: color.primary_hue,
            secondary_hue_id: color.secondary_hue,
            roughness_factor: 0.7,
            tint_color: [1.0; 4],
            skin_color,
            hair_color,
            eye_color,
            lightramp: lightramp.cloned(),
            overlay,
            ..Default::default()
        };
    };

    let shader = DesignerShaderKind::from_material_shader(res.shader);
    let cut = match res.alpha {
        Alpha::Mask(c) => Some(c),
        _ => None,
    };
    let blended = res.alpha == Alpha::Blend;
    let metallic_factor = if res.metallic { 1.0 } else { 0.0 };
    let roughness_factor = if res.roughness.is_some() { 1.0 } else { 0.65 };

    DesignerMaterial {
        shader,
        diffuse: res.diffuse.clone(),
        normal: res.normal.clone(),
        specular: res.gloss.clone(),
        roughness: res.roughness.clone(),
        palette_mask: res.palette_mask.clone(),
        direction_map: res.direction.clone(),
        raw_rotation: res.raw_rotation.clone(),
        age_map: res.age_map.clone(),
        complexion: None,
        cosmetics: None,
        facepaint: None,
        lightramp: lightramp.cloned(),
        emissive: res.emissive.clone(),
        primary_palette: color.primary_palette.map(PaletteParams::from),
        secondary_palette: color.secondary_palette.map(PaletteParams::from),
        primary_hue_id: color.primary_hue,
        secondary_hue_id: color.secondary_hue,
        metallic_factor,
        roughness_factor,
        tint_color: res.tint,
        skin_color,
        hair_color,
        eye_color,
        flush_tone: res.character.flush_tone,
        flesh_brightness: res.character.flesh_brightness,
        rim_width: res.character.rim_width,
        rim_strength: res.character.rim_strength,
        cut,
        blended,
        two_sided: res.two_sided,
        unlit: res.unlit,
        overlay,
    }
}

fn build_skinned_submesh(
    mesh: &gr2::Mesh,
    indices: &[u16],
    counter_clockwise: bool,
    skeleton: Option<&gr2::Model>,
) -> Option<SkinnedMeshData> {
    if indices.len() < 3 {
        return None;
    }

    let mut remap = vec![u32::MAX; mesh.vertices.len()];
    let mut used_vertices = Vec::new();
    for &old_idx in indices {
        let idx = usize::from(old_idx);
        if let Some(slot) = remap.get_mut(idx)
            && *slot == u32::MAX
        {
            *slot = used_vertices.len() as u32;
            used_vertices.push(idx);
        }
    }
    if used_vertices.is_empty() {
        return None;
    }

    let mut remapped_indices = Vec::with_capacity(indices.len());
    for tri in indices.as_chunks::<3>().0 {
        let ordered = if counter_clockwise {
            [tri[0], tri[1], tri[2]]
        } else {
            [tri[0], tri[2], tri[1]]
        };
        if ordered
            .iter()
            .any(|&v| usize::from(v) >= mesh.vertices.len())
        {
            continue;
        }
        for orig in ordered {
            remapped_indices.push(remap[usize::from(orig)]);
        }
    }
    if remapped_indices.is_empty() {
        return None;
    }

    let vcount = used_vertices.len();
    let mut positions = Vec::with_capacity(vcount);
    let mut normals = Vec::with_capacity(vcount);
    let mut tangents = Vec::with_capacity(vcount);
    let mut uvs = Vec::with_capacity(vcount);
    let mut uvs1 = Vec::with_capacity(vcount);
    let mut has_uv1 = false;
    let mut missing_tangents = false;

    for &orig in &used_vertices {
        let v = &mesh.vertices[orig];
        positions.push([
            v.position[0] * GR2_TO_METRES,
            v.position[1] * GR2_TO_METRES,
            v.position[2] * GR2_TO_METRES,
        ]);
        normals.push(v.normal);
        let t_len_sq =
            v.tangent[0] * v.tangent[0] + v.tangent[1] * v.tangent[1] + v.tangent[2] * v.tangent[2];
        if t_len_sq > 1e-6 {
            let inv = t_len_sq.sqrt().recip();
            let sign = if v.tangent[3] < 0.0 { -1.0 } else { 1.0 };
            tangents.push([
                v.tangent[0] * inv,
                v.tangent[1] * inv,
                v.tangent[2] * inv,
                sign,
            ]);
        } else {
            missing_tangents = true;
            tangents.push([0.0; 4]);
        }
        uvs.push(v.uv[0]);
        if v.uv[1] != v.uv[0] && v.uv[1] != [0.0, 0.0] {
            has_uv1 = true;
        }
        uvs1.push(v.uv[1]);
    }
    if !has_uv1 {
        uvs1.clear();
    }
    if missing_tangents {
        fill_fallback_tangents(&positions, &normals, &uvs, &remapped_indices, &mut tangents);
    }

    // Resolve bone indices against skeleton (case-sensitive, then case-insensitive).
    let mut bone_indices = vec![[0u16; 4]; vcount];
    let mut bone_weights = vec![[0.0f32; 4]; vcount];
    let mut has_skin = false;
    let mut unweighted_indices = Vec::new();
    let mut weighted_indices = Vec::new();

    if let Some(skel) = skeleton
        && !skel.skeleton.is_empty()
        && !mesh.bones.is_empty()
    {
        let mut exact_map = HashMap::with_capacity(skel.skeleton.len());
        let mut lower_map = HashMap::with_capacity(skel.skeleton.len());
        for (i, bone) in skel.skeleton.iter().enumerate() {
            exact_map.insert(bone.name.as_str(), i as u16);
            lower_map
                .entry(bone.name.to_ascii_lowercase())
                .or_insert(i as u16);
        }
        let mesh_bone_to_skel: Vec<Option<u16>> = mesh
            .bones
            .iter()
            .map(|name| {
                exact_map
                    .get(name.as_str())
                    .copied()
                    .or_else(|| lower_map.get(&name.to_ascii_lowercase()).copied())
            })
            .collect();

        for (compact_idx, &orig) in used_vertices.iter().enumerate() {
            let v = &mesh.vertices[orig];
            let mut bi = [0u16; 4];
            let mut bw = [0.0f32; 4];
            for slot in 0..4 {
                let w = v.weights[slot];
                if w <= 0.0 {
                    continue;
                }
                if let Some(Some(skel_idx)) = mesh_bone_to_skel.get(v.bones[slot] as usize) {
                    bi[slot] = *skel_idx;
                    bw[slot] = w;
                }
            }
            let total: f32 = bw.iter().sum();
            if total > 0.0 {
                for w in &mut bw {
                    *w /= total;
                }
                has_skin = true;
                weighted_indices.push(compact_idx);
            } else {
                unweighted_indices.push(compact_idx);
            }
            bone_indices[compact_idx] = bi;
            bone_weights[compact_idx] = bw;
        }

        if has_skin && !unweighted_indices.is_empty() {
            for &u in &unweighted_indices {
                let p = glam::Vec3::from_array(positions[u]);
                let mut best_idx = weighted_indices[0];
                let mut best_dist = f32::INFINITY;
                for &w_idx in &weighted_indices {
                    let d = glam::Vec3::from_array(positions[w_idx]).distance_squared(p);
                    if d < best_dist {
                        best_dist = d;
                        best_idx = w_idx;
                    }
                }
                bone_indices[u] = bone_indices[best_idx];
                bone_weights[u] = bone_weights[best_idx];
            }
        }
    }

    let mut used_bones = Vec::new();
    let mut local_bone_indices = vec![[0u16; 4]; vcount];
    if has_skin {
        for (bi, bw) in bone_indices.iter().zip(&bone_weights) {
            for slot in 0..4 {
                if bw[slot] > 0.0 {
                    used_bones.push(bi[slot]);
                }
            }
        }
        used_bones.sort_unstable();
        used_bones.dedup();
        let mut global_to_local = HashMap::with_capacity(used_bones.len());
        for (local, &global) in used_bones.iter().enumerate() {
            global_to_local.insert(global, local as u16);
        }
        for (v_idx, (bi, bw)) in bone_indices.iter().zip(&bone_weights).enumerate() {
            let mut local = [0u16; 4];
            for slot in 0..4 {
                if bw[slot] > 0.0 {
                    local[slot] = global_to_local.get(&bi[slot]).copied().unwrap_or(0);
                }
            }
            local_bone_indices[v_idx] = local;
        }
    }

    Some(SkinnedMeshData {
        positions,
        normals,
        tangents,
        uvs,
        uvs1,
        indices: remapped_indices,
        bone_indices,
        bone_weights,
        used_bones,
        local_bone_indices,
        has_skin,
    })
}

fn fill_fallback_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
    tangents: &mut [[f32; 4]],
) {
    let n_verts = positions.len();
    let mut tan1 = vec![glam::Vec3::ZERO; n_verts];
    let mut tan2 = vec![glam::Vec3::ZERO; n_verts];

    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            continue;
        }
        let p0 = glam::Vec3::from_array(positions[i0]);
        let p1 = glam::Vec3::from_array(positions[i1]);
        let p2 = glam::Vec3::from_array(positions[i2]);
        let uv0 = glam::Vec2::from_array(uvs[i0]);
        let uv1 = glam::Vec2::from_array(uvs[i1]);
        let uv2 = glam::Vec2::from_array(uvs[i2]);

        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let duv1 = uv1 - uv0;
        let duv2 = uv2 - uv0;
        let det = duv1.x * duv2.y - duv2.x * duv1.y;
        if det.abs() <= 1e-8 {
            continue;
        }
        let r = 1.0 / det;
        let sdir = (e1 * duv2.y - e2 * duv1.y) * r;
        let tdir = (e2 * duv1.x - e1 * duv2.x) * r;
        tan1[i0] += sdir;
        tan1[i1] += sdir;
        tan1[i2] += sdir;
        tan2[i0] += tdir;
        tan2[i1] += tdir;
        tan2[i2] += tdir;
    }

    for i in 0..n_verts {
        let len_sq =
            tangents[i][0] * tangents[i][0] + tangents[i][1] * tangents[i][1] + tangents[i][2] * tangents[i][2];
        if len_sq > 1e-6 {
            continue;
        }
        let n = glam::Vec3::from_array(normals[i]).normalize_or(glam::Vec3::Z);
        let t = tan1[i];
        let ortho = (t - n * n.dot(t)).normalize_or_zero();
        if ortho.length_squared() > 1e-6 {
            let handedness = if n.cross(t).dot(tan2[i]) < 0.0 {
                -1.0
            } else {
                1.0
            };
            tangents[i] = [ortho.x, ortho.y, ortho.z, handedness];
        } else {
            let fallback = if n.x.abs() < 0.9 {
                glam::Vec3::X
            } else {
                glam::Vec3::Y
            };
            let ortho = (fallback - n * n.dot(fallback)).normalize_or(glam::Vec3::X);
            tangents[i] = [ortho.x, ortho.y, ortho.z, 1.0];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_weapon_pieces(
    install: &Install,
    library: &mut Library,
    slot: UrlSlot,
    weapon: &ResolvedWeapon,
    drawn: bool,
    lightramp: Option<&Arc<Texture>>,
    out: &mut Vec<WeaponPiece>,
    diagnostics: &mut Vec<String>,
) {
    let Some(mesh_path) = weapon.mesh_path.as_deref() else {
        diagnostics.push(format!("{}: weapon '{}' has no mesh path", slot, weapon.name));
        return;
    };
    let model = match read_model(install, mesh_path) {
        Ok(m) => m,
        Err(err) => {
            diagnostics.push(format!("{}: {err}", slot));
            return;
        }
    };

    let drawn_bone = match slot {
        UrlSlot::Offhand => "LeftWeapon".to_string(),
        _ => "RightWeapon".to_string(),
    };
    let stowed_bone = weapon_stowed_socket(weapon, slot == UrlSlot::Offhand);
    let active_bone = if drawn {
        drawn_bone.clone()
    } else {
        stowed_bone.clone().unwrap_or_else(|| drawn_bone.clone())
    };

    let blades = extract_saber_blades(&model, weapon);
    let attachment = WeaponAttachment {
        slot,
        item_id: weapon.item_id,
        name: weapon.name.clone(),
        drawn_bone,
        stowed_bone,
        active_bone,
        drawn,
        blades,
        crystal_color_name: weapon.crystal_color_name.clone(),
        crystal_rgb: weapon.crystal_rgb,
        tuning_item_id: weapon.tuning_item_id,
        tuning_epp_id: weapon.tuning_epp_id,
        tuning_fx_spec: weapon.tuning_fx_spec.clone(),
        fx_spec: weapon.fx_spec.clone(),
    };

    let default_mat_path = model
        .materials
        .first()
        .and_then(|name| mat_install_path(name));
    let empty_color = ResolvedSlotColor::default();

    for mesh in &model.meshes {
        if !swtor_world::models::drawn(mesh) || mesh.indices.is_empty() {
            continue;
        }
        for sub in mesh.submeshes() {
            if sub.indices.is_empty() {
                continue;
            }
            let mat_path = sub
                .material
                .and_then(|idx| model.materials.get(idx as usize))
                .and_then(|name| mat_install_path(name))
                .or_else(|| default_mat_path.clone());
            let resolved_mat = mat_path
                .as_deref()
                .and_then(|mp| library.capped(install, mp, PREVIEW_MAX_SIDE));
            let mat = build_designer_material(
                resolved_mat.as_deref(),
                &empty_color,
                lightramp,
                None,
                None,
                None,
                false,
            );
            let counter_clockwise = swtor_world::models::winds(mesh, &sub.indices);
            if let Some(submesh) = build_skinned_submesh(mesh, &sub.indices, counter_clockwise, None)
            {
                out.push(WeaponPiece {
                    slot,
                    mesh_name: mesh.name.clone(),
                    mesh: submesh,
                    shader: mat.shader,
                    material: mat,
                    attachment: attachment.clone(),
                });
            }
        }
    }
}

fn weapon_stowed_socket(weapon: &ResolvedWeapon, offhand: bool) -> Option<String> {
    if let Some(bone) = weapon.bone_name.as_deref().filter(|s| !s.is_empty()) {
        return Some(bone.to_string());
    }
    let stance = weapon
        .combat_stance
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let spec = weapon
        .fx_spec
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let mesh = weapon
        .mesh_path
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    if stance.contains("pole") || stance.contains("staff") || mesh.contains("dualsaber") {
        Some("socket_staff_back_right".to_string())
    } else if stance.contains("saber") || spec.contains("saber") || mesh.contains("saber") {
        Some(if offhand {
            "socket_saber_right".to_string()
        } else {
            "socket_saber_left".to_string()
        })
    } else if stance.contains("bfg") || stance.contains("cannon") || mesh.contains("cannon") {
        Some("socket_bfg_right".to_string())
    } else if stance.contains("rifle") || mesh.contains("rifle") {
        Some("socket_weapon_back_left".to_string())
    } else if stance.contains("pistol") || mesh.contains("pistol") || mesh.contains("blaster") {
        Some(if offhand {
            "socket_pistol_left".to_string()
        } else {
            "socket_pistol_right".to_string()
        })
    } else {
        None
    }
}

fn extract_saber_blades(model: &gr2::Model, weapon: &ResolvedWeapon) -> Vec<SaberBladeSpec> {
    let glow_color = weapon
        .crystal_rgb
        .or_else(|| {
            weapon
                .crystal_color_name
                .as_deref()
                .and_then(saber_colour_from_name)
        })
        .or_else(|| {
            weapon
                .default_color
                .as_deref()
                .and_then(saber_colour_from_name)
        })
        .unwrap_or([0.25, 0.65, 1.0]);
    let core_color = [
        (0.85 + 0.15 * glow_color[0]).min(1.0),
        (0.85 + 0.15 * glow_color[1]).min(1.0),
        (0.85 + 0.15 * glow_color[2]).min(1.0),
    ];

    let mut blades = Vec::new();
    for att in &model.attachments {
        let lower = att.name.to_ascii_lowercase();
        if lower != "fx_saber" && !lower.starts_with("fx_saber_") {
            continue;
        }
        let m = att.matrix;
        let from = glam::Vec3::new(m[12], m[13], m[14]) * GR2_TO_METRES;
        let suffix = lower.strip_prefix("fx_saber").unwrap_or("");
        let clash_name = format!("fx_clash{suffix}");

        let clash_vec = model
            .attachments
            .iter()
            .find(|other| other.name.eq_ignore_ascii_case(&clash_name))
            .map(|other| {
                glam::Vec3::new(other.matrix[12], other.matrix[13], other.matrix[14])
                    * GR2_TO_METRES
                    - from
            });

        let (direction, length) = match clash_vec {
            Some(vec) if vec.length() > 0.05 => (vec.normalize(), vec.length()),
            _ => {
                let axis = glam::Vec3::new(m[4], m[5], m[6]).normalize_or(glam::Vec3::Y);
                (axis, 1.05)
            }
        };

        blades.push(SaberBladeSpec {
            origin: from.to_array(),
            direction: direction.to_array(),
            length,
            core_color,
            glow_color,
            core_radius: 0.012,
            glow_radius: 0.036,
        });
    }

    if blades.is_empty() && is_lightsaber_weapon(weapon) {
        blades.push(SaberBladeSpec {
            origin: [0.0, 0.15, 0.0],
            direction: [0.0, 1.0, 0.0],
            length: 1.05,
            core_color,
            glow_color,
            core_radius: 0.012,
            glow_radius: 0.036,
        });
    }
    blades
}

fn is_lightsaber_weapon(weapon: &ResolvedWeapon) -> bool {
    weapon
        .fx_spec
        .as_deref()
        .is_some_and(|s| s.to_ascii_lowercase().contains("saber"))
        || weapon
            .combat_stance
            .as_deref()
            .is_some_and(|s| {
                let l = s.to_ascii_lowercase();
                l.contains("saber") || l.contains("pole")
            })
        || weapon
            .mesh_path
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains("saber"))
        || weapon
            .crystal_color_name
            .as_deref()
            .is_some_and(|_| weapon_color_bucket(weapon.crystal_color_name.as_deref().unwrap_or("")) != "white")
            && weapon
                .mesh_path
                .as_deref()
                .is_some_and(|s| s.to_ascii_lowercase().contains("saber"))
}

fn is_npc_head(slot: &str, mesh: &str) -> bool {
    slot == "head"
        && mesh
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|file| file.to_ascii_lowercase().contains("_non_"))
}

fn tails_follow_the_neck(model: &mut gr2::Model) {
    const CHEST: [&str; 5] = ["Chest", "Chest1", "Chest2", "LeftCollar", "RightCollar"];
    for mesh in &mut model.meshes {
        for bone in &mut mesh.bones {
            if CHEST.iter().any(|c| bone.eq_ignore_ascii_case(c)) {
                *bone = "Neck1".into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gr2::{Attachment, Bone, Bounds, Kind, Mesh, Model, Vertex};
    use fmt_swtor::mat::SurfacePalette;
    use swtor_world::palette::{Recolour, recolour_skin};

    #[test]
    fn recolour_skin_and_face_layers_composite_cleanly() {
        let skin = Texture {
            width: 2,
            height: 1,
            rgba: vec![200, 160, 140, 255, 100, 80, 70, 255],
            mips: Vec::new(),
        };
        let palette_map = Texture {
            width: 2,
            height: 1,
            rgba: vec![220, 128, 128, 180, 180, 128, 128, 140],
            mips: Vec::new(),
        };
        let mask = Texture {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 255, 0, 0, 255],
            mips: Vec::new(),
        };
        let recoloured = recolour_skin(
            &skin,
            &Recolour {
                palettes: [SurfacePalette::default(); 2],
                palette_map: Some(&palette_map),
                mask: &mask,
            },
        );
        assert_eq!((recoloured.width, recoloured.height), (2, 1));
        assert_eq!(recoloured.rgba.len(), 8);

        let complexion = Texture {
            width: 2,
            height: 1,
            rgba: vec![128, 128, 128, 255, 255, 255, 255, 255],
            mips: Vec::new(),
        };
        let face = swtor_world::materials::painted_face(
            &recoloured,
            Some(&complexion),
            None,
            None,
            None,
            [0.85, 0.35, 0.25],
        );
        assert!(face.rgba[0] <= recoloured.rgba[0]);
        assert_eq!(&face.rgba[4..], &recoloured.rgba[4..]);
    }

    #[test]
    fn empty_texture_passes_through_painted_face_unchanged() {
        let map = Texture {
            width: 0,
            height: 0,
            rgba: vec![],
            mips: Vec::new(),
        };
        let out = swtor_world::materials::painted_face(
            &map,
            None,
            None,
            None,
            None,
            [0.85, 0.35, 0.25],
        );
        assert_eq!(out.rgba, Vec::<u8>::new());
    }

    fn quad(vertex_size: u16) -> Mesh {
        let vertex = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            uv: [[x, y], [0.0; 2], [0.0; 2]],
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        };
        Mesh {
            name: "quad".into(),
            vertex_size,
            vertices: vec![
                vertex(0.0, 0.0),
                vertex(1.0, 0.0),
                vertex(1.0, 1.0),
                vertex(0.0, 1.0),
            ],
            indices: vec![
                0, 1, 2, // the first triangle
                0, 2, 3, // the second
            ],
            pieces: vec![],
            bones: vec![],
        }
    }

    #[test]
    fn a_quad_becomes_one_piece_in_metres() {
        // Counter-clockwise, as its +z normals say it faces.
        let mesh = quad(32);
        let piece =
            piece_of(&mesh, &mesh.indices, "chest", &Look::default(), true).expect("a quad draws");
        assert_eq!(piece.indices, [0, 1, 2, 0, 2, 3]);
        // A gr2 unit is a tenth of a metre.
        assert_eq!(&piece.positions[..6], &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
        assert_eq!(piece.uvs[..4], [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(piece.positions.len(), 12);
        assert_eq!(piece.normals.len(), 12);
        assert_eq!(piece.uvs.len(), 8);
    }

    #[test]
    fn a_short_override_answers_for_the_mirror_group() {
        let overrides = vec![(-1, "eye.mat".to_string())];
        // The skin keeps its own material; the eyeballs take the short form.
        assert_eq!(
            chosen_material(Some(0), &overrides, Some("skin.mat")),
            Some("skin.mat")
        );
        assert_eq!(
            chosen_material(Some(1), &overrides, Some("skin.mat")),
            Some("eye.mat")
        );
        // A model with more groups keeps its own material on those.
        assert_eq!(
            chosen_material(Some(2), &overrides, Some("skin.mat")),
            Some("skin.mat")
        );
        // A named override still wins over the short form.
        let both = vec![
            (-1, "eye.mat".to_string()),
            (1, "eye_named.mat".to_string()),
        ];
        assert_eq!(
            chosen_material(Some(1), &both, Some("skin.mat")),
            Some("eye_named.mat")
        );
        // Without any override the part's own material is drawn.
        assert_eq!(
            chosen_material(Some(1), &[], Some("skin.mat")),
            Some("skin.mat")
        );
    }

    #[test]
    fn a_face_and_its_hair_are_overlays_and_armour_is_not() {
        let mesh = quad(32);
        let face = piece_of(&mesh, &mesh.indices, "face", &Look::default(), true).unwrap();
        let hair = piece_of(&mesh, &mesh.indices, "hair", &Look::default(), true).unwrap();
        let chest = piece_of(&mesh, &mesh.indices, "chest", &Look::default(), true).unwrap();
        assert!(face.overlay);
        assert!(hair.overlay);
        assert!(!chest.overlay);
    }

    #[test]
    fn a_quad_that_winds_backwards_is_turned_round() {
        let mesh = quad(32);
        let piece =
            piece_of(&mesh, &mesh.indices, "chest", &Look::default(), false).expect("a quad draws");
        assert_eq!(piece.indices, [0, 2, 1, 0, 3, 2]);
    }

    #[test]
    fn the_scene_box_holds_every_piece() {
        let mesh = quad(32);
        let piece = piece_of(&mesh, &mesh.indices, "chest", &Look::default(), true).unwrap();
        let mut scene = Scene::default();
        assert!(scene.is_empty());
        scene.add(piece);
        assert!(!scene.is_empty());
        assert_eq!(scene.min, [0.0, 0.0, 0.0]);
        assert_eq!(scene.max, [10.0, 10.0, 0.0]);
        assert_eq!(scene.centre(), [5.0, 5.0, 0.0]);
        assert!((scene.radius() - 50.0_f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn an_empty_scene_still_has_a_place_to_look_at() {
        let scene = Scene::default();
        assert_eq!(scene.centre(), [0.0, 1.0, 0.0]);
        assert_eq!(scene.radius(), 1.0);
    }

    #[test]
    fn a_file_name_loses_its_folder() {
        assert_eq!(name_of("/art/dynamic/head/model/x.gr2"), "x.gr2");
        assert_eq!(name_of("x.gr2"), "x.gr2");
    }

    #[test]
    fn skinned_submesh_compacts_bones_computes_tangents_and_skins_cpu_bounds() {
        let id = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut head_local = id;
        head_local[3][1] = 0.16;
        let skel = Model {
            kind: Kind::Skeleton,
            bounds: Bounds::default(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: vec![
                Bone {
                    name: "Root".into(),
                    parent: None,
                    local: id,
                    inverse_bind: id,
                },
                Bone {
                    name: "Pelvis".into(),
                    parent: Some(0),
                    local: id,
                    inverse_bind: id,
                },
                Bone {
                    name: "Head".into(),
                    parent: Some(1),
                    local: head_local,
                    inverse_bind: id,
                },
            ],
            attachments: Vec::new(),
        };

        let mut mesh = quad(32);
        for v in &mut mesh.vertices {
            v.bones = [0, 0, 0, 0];
            v.weights = [1.0, 0.0, 0.0, 0.0];
        }
        mesh.bones = vec!["Head".into()];

        let sub = build_skinned_submesh(&mesh, &mesh.indices, true, Some(&skel)).unwrap();
        assert!(sub.has_skin);
        assert_eq!(sub.used_bones, vec![2]);
        assert_eq!(sub.bone_indices, vec![[2, 0, 0, 0]; 4]);
        assert_eq!(sub.local_bone_indices, vec![[0, 0, 0, 0]; 4]);
        for t in &sub.tangents {
            let len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "tangent not unit length: {t:?}");
        }

        let rig = CharacterRigPlayer::from_skeleton(skel);
        let skinned = sub.skin_positions(&rig.bone_matrices);
        assert_eq!(skinned, sub.positions);
        let (min, max) = sub.bounds(Some(&rig.bone_matrices)).unwrap();
        assert_eq!(min, [0.0, 0.0, 0.0]);
        assert_eq!(max, [10.0, 10.0, 0.0]);
    }

    #[test]
    fn extract_saber_blades_reads_fx_saber_and_fx_clash_in_metres() {
        let model = Model {
            kind: Kind::Model,
            bounds: Bounds::default(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            attachments: vec![
                Attachment {
                    name: "fx_saber".into(),
                    bone: String::new(),
                    matrix: [
                        1.0, 0.0, 0.0, 0.0, //
                        0.0, 1.0, 0.0, 0.0, //
                        0.0, 0.0, 1.0, 0.0, //
                        0.0, 0.02, 0.0, 1.0,
                    ],
                },
                Attachment {
                    name: "fx_clash".into(),
                    bone: String::new(),
                    matrix: [
                        1.0, 0.0, 0.0, 0.0, //
                        0.0, 1.0, 0.0, 0.0, //
                        0.0, 0.0, 1.0, 0.0, //
                        0.0, 0.12, 0.0, 1.0,
                    ],
                },
            ],
        };
        let weapon = ResolvedWeapon {
            crystal_rgb: Some([1.0, 0.15, 0.12]),
            ..Default::default()
        };
        let blades = extract_saber_blades(&model, &weapon);
        assert_eq!(blades.len(), 1);
        assert!((blades[0].origin[1] - 0.2).abs() < 1e-5);
        assert!((blades[0].length - 1.0).abs() < 1e-4);
        assert_eq!(blades[0].glow_color, [1.0, 0.15, 0.12]);
    }

    #[test]
    fn assembly_request_from_state_translates_url_slugs_d_dyes_and_stance() {
        let state = DesignerState::from_url(
            "origin=sith-inquisitor&species=zabrak&gender=male&look=2.1.3&outfit=s17461397668971130108~chest.10~dchest.20~cmainhand.30~tmainhand.40~unify~hide&stance=stowed",
        );
        let req = assembly_request_from_state(&state);
        assert_eq!(req.origin, "sith_inquisitor");
        assert_eq!(req.species, "zabrak_imp");
        assert_eq!(req.gender, AssemblyGender::Male);
        assert_eq!(req.look, vec![2, 1, 3]);
        assert_eq!(req.set_id, Some(17461397668971130108));
        assert_eq!(req.slots.get(&AssemblySlot::Chest), Some(&Some(10)));
        assert_eq!(req.dyes.get(&AssemblySlot::Chest), Some(&20));
        assert_eq!(req.mainhand_crystal, Some(30));
        assert_eq!(req.mainhand_tuning, Some(40));
        assert!(req.unify_colors);
        assert!(req.hide_head);
        assert!(!req.drawn);
    }
}
