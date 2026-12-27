//! Character texture atlasing and region metadata for `AtlasBody`, `AtlasHead`,
//! and `HighQualityCharacter` rendering pipelines.
//!
//! This module packs per-slot character maps into unified atlas textures and
//! emits normalized UV transforms and per-region vertex flags ready for
//! merged character meshes and multi-region character shaders.

use fmt_swtor::dds::Decoded;

/// Lower `rotationMap1.b` routing threshold separating hair/negative masks
/// from neutral skin (`0.451613`, inverse scale `2.21429`).
pub const ROUTING_NEG_THRESHOLD: f32 = 0.451613;

/// Inverse scale applied to `(ROUTING_NEG_THRESHOLD - value)` for negative
/// routing and wrinkle mask bands.
pub const ROUTING_NEG_SCALE: f32 = 2.21429;

/// Midpoint `rotationMap1.b` threshold separating skin/hair (`<= 0.483871`)
/// from garment regions (`> 0.483871`) in `AtlasBody`.
pub const ROUTING_MID_THRESHOLD: f32 = 0.483871;

/// Upper `rotationMap1.b` routing threshold separating neutral garment/skin
/// from emissive/positive bands (`0.517742`, inverse scale `2.07358`).
pub const ROUTING_POS_THRESHOLD: f32 = 0.517742;

/// Inverse scale applied to `(value - ROUTING_POS_THRESHOLD)` for positive
/// emissive and wrinkle mask bands.
pub const ROUTING_POS_SCALE: f32 = 2.07358;

/// Steepness multiplier for `AtlasHead` non-skin detail routing above
/// [`ROUTING_NEG_THRESHOLD`].
pub const ATLAS_HEAD_NON_SKIN_SCALE: f32 = 16.0;

/// Pixel rectangle occupied by one slot inside a packed character atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Normalized UV transform (`uv_atlas = uv_slot * scale + offset`) for a
/// packed atlas region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub offset: [f32; 2],
    pub scale: [f32; 2],
}

impl UvRect {
    /// Remaps a slot-local UV coordinate into atlas UV space.
    #[inline]
    pub fn remap(self, uv: [f32; 2]) -> [f32; 2] {
        [
            uv[0] * self.scale[0] + self.offset[0],
            uv[1] * self.scale[1] + self.offset[1],
        ]
    }
}

impl AtlasRect {
    /// Computes the normalized UV offset and scale for this rectangle inside
    /// an atlas of size `(atlas_width, atlas_height)`.
    pub fn uv_rect(self, atlas_width: u32, atlas_height: u32) -> UvRect {
        let aw = atlas_width.max(1) as f32;
        let ah = atlas_height.max(1) as f32;
        UvRect {
            offset: [self.x as f32 / aw, self.y as f32 / ah],
            scale: [self.width as f32 / aw, self.height as f32 / ah],
        }
    }
}

/// Metadata recorded for each slot packed into a character atlas.
#[derive(Debug, Clone, PartialEq)]
pub struct AtlasRegion<K> {
    /// Modular slot name (for example `"chest"`, `"head"`, `"hair"`, `"eye"`).
    pub slot: String,
    /// Pixel bounds inside the packed atlas textures.
    pub rect: AtlasRect,
    /// Normalized UV transform for remapping merged mesh vertices.
    pub uv: UvRect,
    /// Shader region kind assigned to this slot.
    pub kind: K,
    /// Per-vertex `texcoord7` payload (`[x, y, z, w]`) carrying region flags
    /// in `.w` and optional eye environment parameters in `.xyz`.
    pub texcoord7: [f32; 4],
}

/// Region class for `AtlasBody` vertices, encoded in `texcoord7.w`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyRegionKind {
    /// Skin or hair region (`texcoord7.w = 0.0`).
    SkinOrHair,
    /// Standard garment/armor region (`texcoord7.w = 0.5`).
    Garment,
    /// Scrolling emissive garment region (`texcoord7.w = 1.0`).
    GarmentScrolling,
}

impl BodyRegionKind {
    /// Encodes the vertex `texcoord7.w` flag read by `AtlasBody`.
    #[inline]
    pub fn texcoord7_w(self) -> f32 {
        match self {
            BodyRegionKind::SkinOrHair => 0.0,
            BodyRegionKind::Garment => 0.5,
            BodyRegionKind::GarmentScrolling => 1.0,
        }
    }
}

/// Per-pixel surface routing target encoded into `AtlasBody` `rotationMap1.b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BodyPixelRouting {
    /// Exposed skin (`rotationMap1.b = 0.483871`).
    Skin,
    /// Hair/fur weight in `[0, 1]` encoded below `0.451613`.
    Hair(f32),
    /// Garment surface with optional emissive intensity in `[0, 1]`.
    Garment { emissive: f32 },
}

/// Decoded `AtlasBody` per-pixel routing weights matching the shader math.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedBodyRouting {
    pub is_garment: bool,
    pub is_scrolling: bool,
    pub skin_weight: f32,
    pub hair_weight: f32,
    pub emissive_weight: f32,
}

/// Encodes an `AtlasBody` per-pixel routing value into `rotationMap1.b` (0..255).
pub fn encode_body_routing_b(routing: BodyPixelRouting) -> u8 {
    let f = match routing {
        BodyPixelRouting::Skin => ROUTING_MID_THRESHOLD,
        BodyPixelRouting::Hair(weight) => {
            let w = weight.clamp(0.0, 1.0);
            (ROUTING_NEG_THRESHOLD - w / ROUTING_NEG_SCALE).clamp(0.0, ROUTING_NEG_THRESHOLD)
        }
        BodyPixelRouting::Garment { emissive } => {
            let e = emissive.clamp(0.0, 1.0);
            if e <= 0.0 {
                // Midpoint strictly between 0.483871 (garment gate) and
                // 0.517742 (emissive start): byte 128 (~0.50196).
                0.5019608
            } else {
                (ROUTING_POS_THRESHOLD + e / ROUTING_POS_SCALE).clamp(ROUTING_POS_THRESHOLD, 1.0)
            }
        }
    };
    (f.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Evaluates `AtlasBody` routing weights from normalized `rotationMap1.b` and
/// vertex `texcoord7.w`.
pub fn decode_body_routing(rot_b: f32, texcoord7_w: f32) -> DecodedBodyRouting {
    let region_garment = (texcoord7_w + 0.5).floor();
    let region_scroll = (texcoord7_w + 0.001).floor();
    let above_mid = (rot_b - ROUTING_MID_THRESHOLD).clamp(0.0, 1.0);
    let gate = if above_mid > 0.0 { 1.0 } else { 0.0 };
    let garment_base = gate * region_garment * region_garment;
    let scroll_gate = garment_base * region_scroll;
    let garment_mask = (garment_base + scroll_gate).clamp(0.0, 1.0);
    let non_garment = 1.0 - garment_mask;

    let pos_band = ((rot_b - ROUTING_POS_THRESHOLD) * ROUTING_POS_SCALE).clamp(0.0, 1.0);
    let neg_band = ((ROUTING_NEG_THRESHOLD - rot_b) * ROUTING_NEG_SCALE).clamp(0.0, 1.0);
    let band_sum = pos_band + neg_band;

    let hair_weight = (band_sum * non_garment).clamp(0.0, 1.0);
    let skin_weight = ((1.0 - band_sum) * non_garment).max(0.0);
    let emissive_weight = (band_sum * garment_base).clamp(0.0, 1.0);

    DecodedBodyRouting {
        is_garment: garment_mask >= 0.5,
        is_scrolling: scroll_gate >= 0.5,
        skin_weight,
        hair_weight,
        emissive_weight,
    }
}

/// Encodes `AtlasBody` `rotationMap1.r` from opacity `[0, 1]` and garment
/// metallic factor `[0, 1]`.
///
/// Cutout transparency (`opacity < 0.5`) maps into `(0.75, 1.0]` so the shader's
/// `saturate((1.0 - rot.r) * 2.0) - 0.5` alpha test clips transparent texels.
/// Opaque texels encode metallic strength in `[0.0, 0.5]` (`metallic = 2 * rot.r`).
pub fn encode_body_rot_r(opacity: f32, metallic: f32) -> u8 {
    let v = if opacity < 0.5 {
        1.0 - opacity.clamp(0.0, 0.5) * 0.5
    } else {
        metallic.clamp(0.0, 1.0) * 0.5
    };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Region class for `AtlasHead` vertices, encoded in `texcoord7.w`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadRegionKind {
    /// Head skin and inline eyebrows/stubble (`texcoord7.w = 0.0`).
    Skin,
    /// Separate hair card/volume region (`texcoord7.w = 0.5`).
    Hair,
    /// Eyeball region with `eyeEnvironmentMap` (`texcoord7.w = 1.0`).
    Eye,
}

impl HeadRegionKind {
    /// Encodes the vertex `texcoord7.w` flag read by `AtlasHead`.
    #[inline]
    pub fn texcoord7_w(self) -> f32 {
        match self {
            HeadRegionKind::Skin => 0.0,
            HeadRegionKind::Hair => 0.5,
            HeadRegionKind::Eye => 1.0,
        }
    }
}

/// Per-pixel surface routing target encoded into `AtlasHead` `rotationMap1.b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeadPixelRouting {
    /// Head skin (`rotationMap1.b = 0.451613`).
    Skin,
    /// Hair/eyebrow/beard blend weight in `[0, 1]` on the head texture.
    HairOnHead(f32),
    /// Non-skin head detail (teeth, cybernetics) above `0.451613 + 1/16`.
    NonSkinDetail,
}

/// Decoded `AtlasHead` per-pixel routing weights matching the shader math.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedHeadRouting {
    pub is_eye: bool,
    pub skin_weight: f32,
    pub hair_weight: f32,
    pub skin_region_mask: f32,
}

/// Encodes an `AtlasHead` per-pixel routing value into `rotationMap1.b` (0..255).
pub fn encode_head_routing_b(routing: HeadPixelRouting) -> u8 {
    let f = match routing {
        HeadPixelRouting::Skin => ROUTING_NEG_THRESHOLD,
        HeadPixelRouting::HairOnHead(weight) => {
            let w = weight.clamp(0.0, 1.0);
            (ROUTING_NEG_THRESHOLD - w / ROUTING_NEG_SCALE).clamp(0.0, ROUTING_NEG_THRESHOLD)
        }
        HeadPixelRouting::NonSkinDetail => 1.0,
    };
    (f.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Evaluates `AtlasHead` routing weights from normalized `rotationMap1.b` and
/// vertex `texcoord7.w`.
pub fn decode_head_routing(rot_b: f32, texcoord7_w: f32) -> DecodedHeadRouting {
    let is_eye = texcoord7_w > 0.75;
    let is_hair_mesh = !is_eye && texcoord7_w > 0.25;
    let non_skin_vertex = if is_eye || is_hair_mesh { 1.0 } else { 0.0 };
    let head_base = 1.0 - non_skin_vertex;
    let detail_suppress =
        1.0 - ((rot_b - ROUTING_NEG_THRESHOLD) * ATLAS_HEAD_NON_SKIN_SCALE).clamp(0.0, 1.0);
    let skin_region_mask = head_base * detail_suppress;

    let head_hair = ((ROUTING_NEG_THRESHOLD - rot_b) * ROUTING_NEG_SCALE).clamp(0.0, 1.0);
    let skin_weight = skin_region_mask * (1.0 - head_hair);
    let hair_weight =
        (skin_region_mask * head_hair + if is_hair_mesh { 1.0 } else { 0.0 }).clamp(0.0, 1.0);

    DecodedHeadRouting {
        is_eye,
        skin_weight,
        hair_weight,
        skin_region_mask,
    }
}

/// Eye reflection cubemap configuration carried by `AtlasHead`.
#[derive(Debug, Clone, PartialEq)]
pub struct EyeEnvironmentConfig {
    /// Install path to the `eyeEnvironmentMap` cubemap `.dds`, if authored.
    pub cubemap_path: Option<String>,
    /// Reflection intensity stored in `texcoord7.x` on eye vertices.
    pub intensity: f32,
    /// Gloss-to-mip roughness scale stored in `texcoord7.y` on eye vertices.
    pub mip_scale: f32,
    /// Desaturation / Fresnel blend factor stored in `texcoord7.z` on eye vertices.
    pub desaturation: f32,
}

impl Default for EyeEnvironmentConfig {
    fn default() -> Self {
        Self {
            cubemap_path: None,
            intensity: 0.75,
            mip_scale: 1.0,
            desaturation: 0.25,
        }
    }
}

impl EyeEnvironmentConfig {
    /// Returns the `texcoord7` vector for `AtlasHead` eye vertices.
    #[inline]
    pub fn texcoord7(&self) -> [f32; 4] {
        [
            self.intensity,
            self.mip_scale,
            self.desaturation,
            HeadRegionKind::Eye.texcoord7_w(),
        ]
    }
}

/// Packs a single texel's diffuse RGB and D3D9 packed rotation normal `(rot_a = nx, rot_g = ny)`
/// into the `AtlasBody` / `AtlasHead` layout where `diffuseMap.a` holds normal Y and
/// `rotationMap1.a` holds normal X.
#[inline]
pub fn pack_atlas_texel(
    diffuse_rgb: [u8; 3],
    normal_x: u8,
    normal_y_d3d9: u8,
    rot_r: u8,
    rot_g: u8,
    rot_b: u8,
) -> ([u8; 4], [u8; 4]) {
    let diffuse = [
        diffuse_rgb[0],
        diffuse_rgb[1],
        diffuse_rgb[2],
        normal_y_d3d9,
    ];
    let rotation = [rot_r, rot_g, rot_b, normal_x];
    (diffuse, rotation)
}

/// Unpacks tangent-space normal `(nx, ny, nz)` (D3D9 green-down convention)
/// from an `AtlasBody` or `AtlasHead` `(diffuse_rgba, rotation_rgba)` texel pair.
#[inline]
pub fn unpack_atlas_normal(diffuse_rgba: [u8; 4], rotation_rgba: [u8; 4]) -> [f32; 3] {
    let nx = f32::from(rotation_rgba[3]) / 127.5 - 1.0;
    let ny = f32::from(diffuse_rgba[3]) / 127.5 - 1.0;
    let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
    [nx, ny, nz]
}

/// Input slot descriptor for [`pack_atlas_body`].
pub struct AtlasBodySlot<'a> {
    pub slot: String,
    pub kind: BodyRegionKind,
    pub diffuse: &'a Decoded,
    /// Raw packed `_n.dds` rotation map (`r` = 1 - opacity, `g` = normal Y,
    /// `b` = emissive mask, `a` = normal X). If `None`, a flat opaque normal
    /// is synthesized.
    pub raw_rotation: Option<&'a Decoded>,
    /// Optional raw `_s.dds` gloss map. If `None`, neutral matte gloss is used.
    pub gloss: Option<&'a Decoded>,
    /// Optional per-pixel metallic strength (0..255) for garment regions.
    pub metallic_map: Option<&'a Decoded>,
    /// Optional per-pixel exposed-skin mask (`r >= 128` routes pixel to skin
    /// even on a garment slot).
    pub skin_mask: Option<&'a Decoded>,
}

/// Packed `AtlasBody` texture set and region metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct AtlasBodyPack {
    pub width: u32,
    pub height: u32,
    /// RGB diffuse + normal Y in alpha.
    pub diffuse_map: Decoded,
    /// R = packed opacity/metallic, G = auxiliary, B = region/emissive routing, A = normal X.
    pub rotation_map: Decoded,
    /// Packed RGBA gloss map.
    pub gloss_map: Decoded,
    /// UV transforms and `texcoord7.w` flags per packed slot.
    pub regions: Vec<AtlasRegion<BodyRegionKind>>,
    /// Gamma-space `flushTone` parameter for exposed skin regions.
    pub flush_tone: [f32; 3],
    /// `fleshBrightness` velvet sheen scalar for exposed skin regions.
    pub flesh_brightness: f32,
    /// Optional `animatedTexture1` path for `GarmentScrolling` slots.
    pub animated_texture: Option<String>,
}

/// Input slot descriptor for [`pack_atlas_head`].
pub struct AtlasHeadSlot<'a> {
    pub slot: String,
    pub kind: HeadRegionKind,
    pub diffuse: &'a Decoded,
    /// Raw packed `_n.dds` rotation map (`r` = 1 - opacity, `g` = normal Y,
    /// `b` = optional detail mask, `a` = normal X).
    pub raw_rotation: Option<&'a Decoded>,
    /// Optional raw `_s.dds` gloss map.
    pub gloss: Option<&'a Decoded>,
    /// Optional per-pixel hair-on-head mask (0..255 in red) for eyebrows/beard
    /// painted directly on the head skin tile.
    pub head_hair_mask: Option<&'a Decoded>,
    /// Optional per-pixel rim/environment mask (stored in `rotationMap1.g`).
    pub rim_mask: Option<&'a Decoded>,
}

/// Packed `AtlasHead` texture set and region metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct AtlasHeadPack {
    pub width: u32,
    pub height: u32,
    /// RGB diffuse + normal Y in alpha.
    pub diffuse_map: Decoded,
    /// R = opacity, G = rim/env mask, B = skin/hair/detail routing, A = normal X.
    pub rotation_map: Decoded,
    /// Packed RGBA gloss map.
    pub gloss_map: Decoded,
    /// UV transforms and `texcoord7` payloads per packed slot.
    pub regions: Vec<AtlasRegion<HeadRegionKind>>,
    /// `skinDetailSmoothing` normal attenuation factor (`0.0` when smoothing is off).
    pub skin_detail_smoothing: f32,
    /// `eyeEnvironmentMap` cubemap path and reflection parameters.
    pub eye_environment: EyeEnvironmentConfig,
    /// Gamma-space `flushTone` parameter.
    pub flush_tone: [f32; 3],
    /// `fleshBrightness` velvet sheen scalar.
    pub flesh_brightness: f32,
}

/// Per-pixel routing weights for `HighQualityCharacter` `paletteMaskMap`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HqMaskWeights {
    /// Rim light suppression in `[0, 1]` (`R = rim_suppression`, shader uses `1 - R`).
    pub rim_suppression: f32,
    /// Skin lighting and UV2 wrinkle gate in `[0, 1]` (`G = skin_weight`).
    pub skin_weight: f32,
    /// Hair lighting and anisotropic specular blend in `[0, 1]` (`B = hair_weight`).
    pub hair_weight: f32,
}

impl HqMaskWeights {
    /// Encodes `HighQualityCharacter` routing weights into an RGBA8 `paletteMaskMap` texel.
    #[inline]
    pub fn to_rgba(self) -> [u8; 4] {
        [
            (self.rim_suppression.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.skin_weight.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.hair_weight.clamp(0.0, 1.0) * 255.0).round() as u8,
            255,
        ]
    }
}

/// Secondary UV (`UV2` / `texcoord8`) wrinkle map layout for `HighQualityCharacter`.
#[derive(Debug, Clone, PartialEq)]
pub struct Uv2WrinkleLayout {
    /// Normalized UV2 transform mapping face vertices into the wrinkle atlas region.
    pub uv2: UvRect,
    /// Global wrinkle normal perturbation scale.
    pub wrinkle_intensity: f32,
    /// Positive wrinkle region weights (`w_mask > 0.517742`).
    pub wrinkle_mult1: [f32; 4],
    /// Negative wrinkle region weights (`w_mask < 0.451613`).
    pub wrinkle_mult2: [f32; 4],
}

impl Default for Uv2WrinkleLayout {
    fn default() -> Self {
        Self {
            uv2: UvRect {
                offset: [0.0, 0.0],
                scale: [1.0, 1.0],
            },
            wrinkle_intensity: 1.0,
            wrinkle_mult1: [0.0; 4],
            wrinkle_mult2: [0.0; 4],
        }
    }
}

impl Uv2WrinkleLayout {
    /// Evaluates the signed wrinkle blend weight from an `animatedWrinkleMask`
    /// RGBA sample using the exact `0.517742` / `2.07358` and `0.451613` / `2.21429`
    /// thresholds.
    pub fn evaluate_wrinkle_mask(&self, mask_rgba: [f32; 4]) -> f32 {
        let mut sum = 0.0f32;
        for c in 0..4 {
            let pos = ((mask_rgba[c] - ROUTING_POS_THRESHOLD) * ROUTING_POS_SCALE).clamp(0.0, 1.0);
            let neg = ((ROUTING_NEG_THRESHOLD - mask_rgba[c]) * ROUTING_NEG_SCALE).clamp(0.0, 1.0);
            sum += pos * self.wrinkle_mult1[c] + neg * self.wrinkle_mult2[c];
        }
        sum
    }
}

/// Packed `HighQualityCharacter` texture set and UV2 wrinkle layout.
#[derive(Debug, Clone, PartialEq)]
pub struct HighQualityCharacterPack {
    pub width: u32,
    pub height: u32,
    /// RGB diffuse map (normal Y remains in `rotation_map.g`, not `diffuse_map.a`).
    pub diffuse_map: Decoded,
    /// Standard packed normal map (`r` = 1 - opacity, `g` = normal Y, `b` = unused, `a` = normal X).
    pub rotation_map: Decoded,
    /// Packed RGBA gloss map.
    pub gloss_map: Decoded,
    /// Per-pixel routing mask (`R` = rim suppression, `G` = skin + wrinkle gate, `B` = hair).
    pub palette_mask_map: Decoded,
    /// UV2 wrinkle channel layout and expression weights.
    pub uv2_wrinkle: Uv2WrinkleLayout,
    /// Gamma-space `flushTone` parameter.
    pub flush_tone: [f32; 3],
    /// `fleshBrightness` velvet sheen scalar.
    pub flesh_brightness: f32,
}

/// Shelf bin-packer placing rectangles into a power-of-two atlas.
fn shelf_pack(sizes: &[(u32, u32)]) -> (u32, u32, Vec<AtlasRect>) {
    if sizes.is_empty() {
        return (1, 1, Vec::new());
    }
    let total_area: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w.max(1)) * u64::from(h.max(1)))
        .sum();
    let max_w = sizes.iter().map(|&(w, _)| w.max(1)).max().unwrap_or(1);
    let target_w = ((total_area as f64).sqrt().ceil() as u32)
        .max(max_w)
        .next_power_of_two();

    let mut rects = Vec::with_capacity(sizes.len());
    let mut cur_x = 0u32;
    let mut cur_y = 0u32;
    let mut row_h = 0u32;

    for &(w, h) in sizes {
        let (w, h) = (w.max(1), h.max(1));
        if cur_x + w > target_w {
            cur_x = 0;
            cur_y += row_h;
            row_h = 0;
        }
        rects.push(AtlasRect {
            x: cur_x,
            y: cur_y,
            width: w,
            height: h,
        });
        cur_x += w;
        row_h = row_h.max(h);
    }

    let atlas_h = (cur_y + row_h).max(1).next_power_of_two();
    (target_w, atlas_h, rects)
}

#[inline]
fn sample_nearest(map: &Decoded, x: u32, y: u32, dst_w: u32, dst_h: u32) -> [u8; 4] {
    if map.width == 0 || map.height == 0 || map.rgba.len() < 4 {
        return [0, 128, 0, 128];
    }
    let sx = if map.width == dst_w {
        x
    } else {
        (u64::from(x) * u64::from(map.width) / u64::from(dst_w.max(1))) as u32
    }
    .min(map.width - 1);
    let sy = if map.height == dst_h {
        y
    } else {
        (u64::from(y) * u64::from(map.height) / u64::from(dst_h.max(1))) as u32
    }
    .min(map.height - 1);
    let at = ((sy * map.width + sx) * 4) as usize;
    [
        map.rgba[at],
        map.rgba[at + 1],
        map.rgba[at + 2],
        map.rgba[at + 3],
    ]
}

/// Packs modular body slots into an [`AtlasBodyPack`] with normal-Y in
/// `diffuseMap.a`, routing/emissive flags in `rotationMap1.b`, and per-slot
/// `texcoord7.w` region flags.
pub fn pack_atlas_body(
    slots: &[AtlasBodySlot<'_>],
    flush_tone: [f32; 3],
    flesh_brightness: f32,
    animated_texture: Option<String>,
) -> AtlasBodyPack {
    let sizes: Vec<(u32, u32)> = slots
        .iter()
        .map(|s| (s.diffuse.width.max(1), s.diffuse.height.max(1)))
        .collect();
    let (width, height, rects) = shelf_pack(&sizes);
    let len = (width as usize) * (height as usize) * 4;
    let mut diffuse_rgba = vec![0u8; len];
    let mut rotation_rgba = vec![0u8; len];
    let mut gloss_rgba = vec![0u8; len];
    let mut regions = Vec::with_capacity(slots.len());

    for (slot, rect) in slots.iter().zip(rects) {
        let uv = rect.uv_rect(width, height);
        regions.push(AtlasRegion {
            slot: slot.slot.clone(),
            rect,
            uv,
            kind: slot.kind,
            texcoord7: [0.0, 0.0, 0.0, slot.kind.texcoord7_w()],
        });

        for y in 0..rect.height {
            for x in 0..rect.width {
                let diff = sample_nearest(slot.diffuse, x, y, rect.width, rect.height);
                let raw_rot = slot
                    .raw_rotation
                    .map(|r| sample_nearest(r, x, y, rect.width, rect.height))
                    .unwrap_or([0, 128, 0, 128]);
                let gloss = slot
                    .gloss
                    .map(|g| sample_nearest(g, x, y, rect.width, rect.height))
                    .unwrap_or([32, 32, 32, 64]);

                let opacity = 1.0 - f32::from(raw_rot[0]) / 255.0;
                let metallic = slot
                    .metallic_map
                    .map(|m| f32::from(sample_nearest(m, x, y, rect.width, rect.height)[0]) / 255.0)
                    .unwrap_or(0.0);
                let is_exposed_skin = slot
                    .skin_mask
                    .is_some_and(|m| sample_nearest(m, x, y, rect.width, rect.height)[0] >= 128);

                let routing = match slot.kind {
                    BodyRegionKind::SkinOrHair => BodyPixelRouting::Skin,
                    BodyRegionKind::Garment | BodyRegionKind::GarmentScrolling => {
                        if is_exposed_skin {
                            BodyPixelRouting::Skin
                        } else {
                            let emissive = f32::from(raw_rot[2]) / 255.0;
                            BodyPixelRouting::Garment { emissive }
                        }
                    }
                };
                let rot_r = encode_body_rot_r(opacity, metallic);
                let rot_b = encode_body_routing_b(routing);
                let (d_out, r_out) = pack_atlas_texel(
                    [diff[0], diff[1], diff[2]],
                    raw_rot[3],
                    raw_rot[1],
                    rot_r,
                    255,
                    rot_b,
                );

                let dst = (((rect.y + y) * width + (rect.x + x)) * 4) as usize;
                diffuse_rgba[dst..dst + 4].copy_from_slice(&d_out);
                rotation_rgba[dst..dst + 4].copy_from_slice(&r_out);
                gloss_rgba[dst..dst + 4].copy_from_slice(&gloss);
            }
        }
    }

    AtlasBodyPack {
        width,
        height,
        diffuse_map: Decoded::new(width, height, diffuse_rgba),
        rotation_map: Decoded::new(width, height, rotation_rgba),
        gloss_map: Decoded::new(width, height, gloss_rgba),
        regions,
        flush_tone,
        flesh_brightness,
        animated_texture,
    }
}

/// Packs head skin, hair, and eye slots into an [`AtlasHeadPack`] with
/// normal-Y in `diffuseMap.a`, `rotationMap1.b` routing, `skinDetailSmoothing`,
/// and `eyeEnvironmentMap` metadata.
pub fn pack_atlas_head(
    slots: &[AtlasHeadSlot<'_>],
    skin_detail_smoothing: f32,
    eye_environment: EyeEnvironmentConfig,
    flush_tone: [f32; 3],
    flesh_brightness: f32,
) -> AtlasHeadPack {
    let sizes: Vec<(u32, u32)> = slots
        .iter()
        .map(|s| (s.diffuse.width.max(1), s.diffuse.height.max(1)))
        .collect();
    let (width, height, rects) = shelf_pack(&sizes);
    let len = (width as usize) * (height as usize) * 4;
    let mut diffuse_rgba = vec![0u8; len];
    let mut rotation_rgba = vec![0u8; len];
    let mut gloss_rgba = vec![0u8; len];
    let mut regions = Vec::with_capacity(slots.len());

    for (slot, rect) in slots.iter().zip(rects) {
        let uv = rect.uv_rect(width, height);
        let texcoord7 = match slot.kind {
            HeadRegionKind::Eye => eye_environment.texcoord7(),
            other => [0.0, 0.0, 0.0, other.texcoord7_w()],
        };
        regions.push(AtlasRegion {
            slot: slot.slot.clone(),
            rect,
            uv,
            kind: slot.kind,
            texcoord7,
        });

        for y in 0..rect.height {
            for x in 0..rect.width {
                let diff = sample_nearest(slot.diffuse, x, y, rect.width, rect.height);
                let raw_rot = slot
                    .raw_rotation
                    .map(|r| sample_nearest(r, x, y, rect.width, rect.height))
                    .unwrap_or([0, 128, 0, 128]);
                let gloss = slot
                    .gloss
                    .map(|g| sample_nearest(g, x, y, rect.width, rect.height))
                    .unwrap_or([32, 32, 32, 64]);
                let rim_g = slot
                    .rim_mask
                    .map(|m| sample_nearest(m, x, y, rect.width, rect.height)[0])
                    .unwrap_or(255);

                let opacity = 1.0 - f32::from(raw_rot[0]) / 255.0;
                let rot_r = ((1.0 - opacity.clamp(0.0, 1.0) * 0.5) * 255.0).round() as u8;
                let rot_r = if opacity >= 0.99 { 0 } else { rot_r };

                let routing = match slot.kind {
                    HeadRegionKind::Skin => {
                        if let Some(hair_mask) = slot.head_hair_mask {
                            let hw = f32::from(
                                sample_nearest(hair_mask, x, y, rect.width, rect.height)[0],
                            ) / 255.0;
                            if hw > 0.0 {
                                HeadPixelRouting::HairOnHead(hw)
                            } else {
                                HeadPixelRouting::Skin
                            }
                        } else {
                            HeadPixelRouting::Skin
                        }
                    }
                    HeadRegionKind::Hair => HeadPixelRouting::HairOnHead(1.0),
                    HeadRegionKind::Eye => HeadPixelRouting::NonSkinDetail,
                };
                let rot_b = encode_head_routing_b(routing);
                let (d_out, r_out) = pack_atlas_texel(
                    [diff[0], diff[1], diff[2]],
                    raw_rot[3],
                    raw_rot[1],
                    rot_r,
                    rim_g,
                    rot_b,
                );

                let dst = (((rect.y + y) * width + (rect.x + x)) * 4) as usize;
                diffuse_rgba[dst..dst + 4].copy_from_slice(&d_out);
                rotation_rgba[dst..dst + 4].copy_from_slice(&r_out);
                gloss_rgba[dst..dst + 4].copy_from_slice(&gloss);
            }
        }
    }

    AtlasHeadPack {
        width,
        height,
        diffuse_map: Decoded::new(width, height, diffuse_rgba),
        rotation_map: Decoded::new(width, height, rotation_rgba),
        gloss_map: Decoded::new(width, height, gloss_rgba),
        regions,
        skin_detail_smoothing: skin_detail_smoothing.clamp(0.0, 1.0),
        eye_environment,
        flush_tone,
        flesh_brightness,
    }
}

/// Packs a [`HighQualityCharacterPack`] with per-pixel `paletteMaskMap` routing
/// (`R` = rim suppression, `G` = skin weight and UV2 wrinkle gate, `B` = hair
/// weight) and [`Uv2WrinkleLayout`].
pub fn pack_high_quality_character(
    diffuse: &Decoded,
    raw_rotation: Option<&Decoded>,
    gloss: Option<&Decoded>,
    weights: impl Fn(u32, u32) -> HqMaskWeights,
    uv2_wrinkle: Uv2WrinkleLayout,
    flush_tone: [f32; 3],
    flesh_brightness: f32,
) -> HighQualityCharacterPack {
    let width = diffuse.width.max(1);
    let height = diffuse.height.max(1);
    let len = (width as usize) * (height as usize) * 4;
    let mut rot_rgba = vec![0u8; len];
    let mut gloss_rgba = vec![0u8; len];
    let mut mask_rgba = vec![0u8; len];

    for y in 0..height {
        for x in 0..width {
            let r = raw_rotation
                .map(|m| sample_nearest(m, x, y, width, height))
                .unwrap_or([0, 128, 0, 128]);
            let g = gloss
                .map(|m| sample_nearest(m, x, y, width, height))
                .unwrap_or([32, 32, 32, 64]);
            let w = weights(x, y).to_rgba();
            let dst = ((y * width + x) * 4) as usize;
            rot_rgba[dst..dst + 4].copy_from_slice(&r);
            gloss_rgba[dst..dst + 4].copy_from_slice(&g);
            mask_rgba[dst..dst + 4].copy_from_slice(&w);
        }
    }

    HighQualityCharacterPack {
        width,
        height,
        diffuse_map: diffuse.clone(),
        rotation_map: Decoded::new(width, height, rot_rgba),
        gloss_map: Decoded::new(width, height, gloss_rgba),
        palette_mask_map: Decoded::new(width, height, mask_rgba),
        uv2_wrinkle,
        flush_tone,
        flesh_brightness,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Decoded {
        Decoded::new(w, h, rgba.repeat((w * h) as usize))
    }

    #[test]
    fn atlas_body_routing_thresholds_round_trip_cleanly() {
        // Skin pixel on a skin slot
        let skin_b = encode_body_routing_b(BodyPixelRouting::Skin);
        let skin = decode_body_routing(
            f32::from(skin_b) / 255.0,
            BodyRegionKind::SkinOrHair.texcoord7_w(),
        );
        assert!(!skin.is_garment);
        assert!(skin.skin_weight > 0.99, "{skin:?}");
        assert!(skin.hair_weight < 0.01, "{skin:?}");

        // Exposed skin pixel inside a garment slot still routes to skin (rot.b <= 0.483871)
        let exposed = decode_body_routing(
            f32::from(skin_b) / 255.0,
            BodyRegionKind::Garment.texcoord7_w(),
        );
        assert!(!exposed.is_garment);
        assert!(exposed.skin_weight > 0.99, "{exposed:?}");

        // Full hair pixel on a skin/hair slot
        let hair_b = encode_body_routing_b(BodyPixelRouting::Hair(1.0));
        let hair = decode_body_routing(
            f32::from(hair_b) / 255.0,
            BodyRegionKind::SkinOrHair.texcoord7_w(),
        );
        assert!(!hair.is_garment);
        assert!(hair.hair_weight > 0.99, "{hair:?}");
        assert!(hair.skin_weight < 0.01, "{hair:?}");

        // Non-emissive garment pixel
        let garm_b = encode_body_routing_b(BodyPixelRouting::Garment { emissive: 0.0 });
        let garm = decode_body_routing(
            f32::from(garm_b) / 255.0,
            BodyRegionKind::Garment.texcoord7_w(),
        );
        assert!(garm.is_garment);
        assert!(!garm.is_scrolling);
        assert_eq!(garm.emissive_weight, 0.0);

        // Emissive scrolling garment pixel
        let emis_b = encode_body_routing_b(BodyPixelRouting::Garment { emissive: 0.75 });
        let emis = decode_body_routing(
            f32::from(emis_b) / 255.0,
            BodyRegionKind::GarmentScrolling.texcoord7_w(),
        );
        assert!(emis.is_garment);
        assert!(emis.is_scrolling);
        assert!((emis.emissive_weight - 0.75).abs() < 0.02, "{emis:?}");
    }

    #[test]
    fn atlas_head_routing_thresholds_and_eye_envmap_metadata() {
        let skin_b = encode_head_routing_b(HeadPixelRouting::Skin);
        let skin = decode_head_routing(
            f32::from(skin_b) / 255.0,
            HeadRegionKind::Skin.texcoord7_w(),
        );
        assert!(!skin.is_eye);
        assert!(skin.skin_weight > 0.98, "{skin:?}");
        assert!(skin.hair_weight < 0.02, "{skin:?}");

        let brow_b = encode_head_routing_b(HeadPixelRouting::HairOnHead(0.8));
        let brow = decode_head_routing(
            f32::from(brow_b) / 255.0,
            HeadRegionKind::Skin.texcoord7_w(),
        );
        assert!((brow.hair_weight - 0.8).abs() < 0.02, "{brow:?}");
        assert!((brow.skin_weight - 0.2).abs() < 0.02, "{brow:?}");

        let hair_mesh = decode_head_routing(0.0, HeadRegionKind::Hair.texcoord7_w());
        assert!(!hair_mesh.is_eye);
        assert_eq!(hair_mesh.hair_weight, 1.0);
        assert_eq!(hair_mesh.skin_weight, 0.0);

        let eye = decode_head_routing(1.0, HeadRegionKind::Eye.texcoord7_w());
        assert!(eye.is_eye);
        assert_eq!(eye.skin_weight, 0.0);
    }

    #[test]
    fn pack_atlas_body_packs_normal_y_into_diffuse_alpha_and_remaps_uvs() {
        let chest_diff = solid(4, 4, [200, 100, 50, 255]);
        // Packed normal: opacity=1 (r=0), normal_y=210 (g=210), emissive=0 (b=0), normal_x=180 (a=180)
        let chest_rot = solid(4, 4, [0, 210, 0, 180]);
        let hand_diff = solid(4, 4, [180, 140, 110, 255]);
        let hand_rot = solid(4, 4, [0, 128, 0, 128]);

        let pack = pack_atlas_body(
            &[
                AtlasBodySlot {
                    slot: "chest".into(),
                    kind: BodyRegionKind::Garment,
                    diffuse: &chest_diff,
                    raw_rotation: Some(&chest_rot),
                    gloss: None,
                    metallic_map: None,
                    skin_mask: None,
                },
                AtlasBodySlot {
                    slot: "hand".into(),
                    kind: BodyRegionKind::SkinOrHair,
                    diffuse: &hand_diff,
                    raw_rotation: Some(&hand_rot),
                    gloss: None,
                    metallic_map: None,
                    skin_mask: None,
                },
            ],
            [0.85, 0.35, 0.25],
            0.12,
            None,
        );

        assert_eq!(pack.regions.len(), 2);
        assert_eq!(pack.regions[0].texcoord7[3], 0.5);
        assert_eq!(pack.regions[1].texcoord7[3], 0.0);

        let r0 = pack.regions[0].rect;
        let idx = ((r0.y * pack.width + r0.x) * 4) as usize;
        let d_px: [u8; 4] = pack.diffuse_map.rgba[idx..idx + 4].try_into().unwrap();
        let r_px: [u8; 4] = pack.rotation_map.rgba[idx..idx + 4].try_into().unwrap();
        assert_eq!(&d_px[..3], &[200, 100, 50]);
        assert_eq!(d_px[3], 210, "diffuseMap.a must hold normal Y");
        assert_eq!(r_px[3], 180, "rotationMap1.a must hold normal X");

        let n = unpack_atlas_normal(d_px, r_px);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((len - 1.0).abs() < 0.01);
        assert!(n[0] > 0.3 && n[1] > 0.5);
    }

    #[test]
    fn pack_atlas_head_records_smoothing_and_eye_environment_config() {
        let head_diff = solid(4, 4, [210, 170, 140, 255]);
        let eye_diff = solid(2, 2, [80, 140, 220, 255]);
        let eye_env = EyeEnvironmentConfig {
            cubemap_path: Some("/art/defaultassets/eye_env.dds".into()),
            intensity: 0.9,
            mip_scale: 1.2,
            desaturation: 0.3,
        };

        let pack = pack_atlas_head(
            &[
                AtlasHeadSlot {
                    slot: "head".into(),
                    kind: HeadRegionKind::Skin,
                    diffuse: &head_diff,
                    raw_rotation: None,
                    gloss: None,
                    head_hair_mask: None,
                    rim_mask: None,
                },
                AtlasHeadSlot {
                    slot: "eye".into(),
                    kind: HeadRegionKind::Eye,
                    diffuse: &eye_diff,
                    raw_rotation: None,
                    gloss: None,
                    head_hair_mask: None,
                    rim_mask: None,
                },
            ],
            0.35,
            eye_env.clone(),
            [0.9, 0.4, 0.3],
            0.15,
        );

        assert!((pack.skin_detail_smoothing - 0.35).abs() < 1e-6);
        assert_eq!(pack.eye_environment, eye_env);
        assert_eq!(pack.regions[0].texcoord7, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(pack.regions[1].texcoord7, [0.9, 1.2, 0.3, 1.0]);
    }

    #[test]
    fn high_quality_character_packs_mask_channels_and_uv2_wrinkles() {
        let diff = solid(2, 2, [200, 160, 130, 255]);
        let rot = solid(2, 2, [0, 140, 0, 120]);
        let uv2 = Uv2WrinkleLayout {
            uv2: UvRect {
                offset: [0.25, 0.5],
                scale: [0.5, 0.5],
            },
            wrinkle_intensity: 0.8,
            wrinkle_mult1: [1.0, 0.0, 0.0, 0.0],
            wrinkle_mult2: [0.0, 0.5, 0.0, 0.0],
        };
        let pack = pack_high_quality_character(
            &diff,
            Some(&rot),
            None,
            |x, _| HqMaskWeights {
                rim_suppression: if x == 0 { 0.25 } else { 0.0 },
                skin_weight: if x == 0 { 1.0 } else { 0.0 },
                hair_weight: if x == 1 { 1.0 } else { 0.0 },
            },
            uv2.clone(),
            [0.85, 0.35, 0.25],
            0.1,
        );

        // Normal Y stays in rotation_map.g (not moved to diffuse_map.a)
        assert_eq!(pack.diffuse_map.rgba[3], 255);
        assert_eq!(pack.rotation_map.rgba[1], 140);
        // Pixel (0, 0): rim_supp=64, skin=255, hair=0
        assert_eq!(&pack.palette_mask_map.rgba[0..4], &[64, 255, 0, 255]);
        // Pixel (1, 0): rim_supp=0, skin=0, hair=255
        assert_eq!(&pack.palette_mask_map.rgba[4..8], &[0, 0, 255, 255]);

        // UV2 wrinkle threshold evaluation
        assert_eq!(pack.uv2_wrinkle.uv2.remap([0.5, 0.5]), [0.5, 0.75]);
        let w_pos = pack.uv2_wrinkle.evaluate_wrinkle_mask([1.0, 0.5, 0.5, 0.5]);
        assert!((w_pos - 1.0).abs() < 0.01, "w_pos={w_pos}");
        let w_neg = pack.uv2_wrinkle.evaluate_wrinkle_mask([0.5, 0.0, 0.5, 0.5]);
        assert!((w_neg - 0.5).abs() < 0.01, "w_neg={w_neg}");
        let w_mid = pack.uv2_wrinkle.evaluate_wrinkle_mask([0.5, 0.5, 0.5, 0.5]);
        assert_eq!(w_mid, 0.0);
    }

    #[test]
    fn traces_live_character_dds_mips_and_atlas_packing() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let catalog = crate::catalog::PrototypeCatalog::new(&install);
        let appearance = crate::appearance::appearance_for_record(
            &install,
            &catalog,
            "npp.companion.jedi_knight.kira_carsen",
        )
        .expect("resolve Kira Carsen appearance");
        let outfit = crate::appearance::outfit_for_appearance(&install, &appearance);
        let dyes = crate::appearance::look_dyes(&install, &appearance);

        let mut lib = crate::materials::Library::default();
        let mut head_slots_owned: Vec<(
            String,
            HeadRegionKind,
            Decoded,
            Option<Decoded>,
            Option<Decoded>,
        )> = Vec::new();
        let mut body_slots_owned: Vec<(
            String,
            BodyRegionKind,
            Decoded,
            Option<Decoded>,
            Option<Decoded>,
        )> = Vec::new();
        let mut traced_mips = 0usize;

        for part in &outfit.parts {
            let Some(mat_path) = part.material.as_deref() else {
                continue;
            };
            let is_hair_slot =
                part.slot == "hair" || part.slot == "facehair" || part.slot == "beard";
            let hair_dye = is_hair_slot.then(|| dyes.get("hair").copied()).flatten();
            let part_dye = if is_hair_slot {
                None
            } else {
                dyes.get(&part.slot).copied()
            };
            let Some(res) = lib.capped_maps_dyed_hair(
                &install,
                mat_path,
                crate::materials::HEAD_MAX_SIDE,
                crate::materials::Maps::All,
                part_dye,
                hair_dye,
            ) else {
                continue;
            };

            if let Some(norm) = &res.normal {
                assert!(
                    norm.mip_count() > 1,
                    "live character normal map {} should preserve authored DDS mip chain (got {}x{}, mips={})",
                    part.slot,
                    norm.width,
                    norm.height,
                    norm.mip_count()
                );
                traced_mips += 1;
                eprintln!(
                    "TRACE slot={} shader={:?} normal={}x{} authored_mips={} diffuse_mips={}",
                    part.slot,
                    res.shader,
                    norm.width,
                    norm.height,
                    norm.mip_count(),
                    res.diffuse.as_ref().map_or(0, |d| d.mip_count())
                );
            }

            if let Some(diff) = &res.diffuse {
                match res.shader {
                    crate::materials::ShaderKind::Skin if part.slot == "head" => {
                        head_slots_owned.push((
                            part.slot.clone(),
                            HeadRegionKind::Skin,
                            (**diff).clone(),
                            res.raw_rotation.as_deref().cloned(),
                            res.gloss.as_deref().cloned(),
                        ));
                    }
                    crate::materials::ShaderKind::Hair => {
                        head_slots_owned.push((
                            part.slot.clone(),
                            HeadRegionKind::Hair,
                            (**diff).clone(),
                            res.raw_rotation.as_deref().cloned(),
                            res.gloss.as_deref().cloned(),
                        ));
                    }
                    crate::materials::ShaderKind::Eye => {
                        head_slots_owned.push((
                            part.slot.clone(),
                            HeadRegionKind::Eye,
                            (**diff).clone(),
                            res.raw_rotation.as_deref().cloned(),
                            res.gloss.as_deref().cloned(),
                        ));
                    }
                    crate::materials::ShaderKind::Garment => {
                        body_slots_owned.push((
                            part.slot.clone(),
                            BodyRegionKind::Garment,
                            (**diff).clone(),
                            res.raw_rotation.as_deref().cloned(),
                            res.gloss.as_deref().cloned(),
                        ));
                    }
                    _ => {}
                }
            }
        }

        assert!(
            traced_mips >= 3,
            "expected at least 3 live character normal maps with authored mips"
        );
        assert!(
            !head_slots_owned.is_empty(),
            "expected live head/hair/eye slots"
        );
        assert!(!body_slots_owned.is_empty(), "expected live garment slots");

        let head_slots: Vec<AtlasHeadSlot<'_>> = head_slots_owned
            .iter()
            .map(|(slot, kind, diff, rot, gloss)| AtlasHeadSlot {
                slot: slot.clone(),
                kind: *kind,
                diffuse: diff,
                raw_rotation: rot.as_ref(),
                gloss: gloss.as_ref(),
                head_hair_mask: None,
                rim_mask: None,
            })
            .collect();
        let head_pack = pack_atlas_head(
            &head_slots,
            0.25,
            EyeEnvironmentConfig::default(),
            [0.85, 0.35, 0.25],
            0.12,
        );
        assert_eq!(head_pack.regions.len(), head_slots.len());
        assert!(head_pack.width.is_power_of_two() && head_pack.height.is_power_of_two());
        eprintln!(
            "TRACE AtlasHead packed {} slots into {}x{}",
            head_pack.regions.len(),
            head_pack.width,
            head_pack.height
        );

        let body_slots: Vec<AtlasBodySlot<'_>> = body_slots_owned
            .iter()
            .map(|(slot, kind, diff, rot, gloss)| AtlasBodySlot {
                slot: slot.clone(),
                kind: *kind,
                diffuse: diff,
                raw_rotation: rot.as_ref(),
                gloss: gloss.as_ref(),
                metallic_map: None,
                skin_mask: None,
            })
            .collect();
        let body_pack = pack_atlas_body(&body_slots, [0.85, 0.35, 0.25], 0.12, None);
        assert_eq!(body_pack.regions.len(), body_slots.len());
        assert!(body_pack.width.is_power_of_two() && body_pack.height.is_power_of_two());
        eprintln!(
            "TRACE AtlasBody packed {} slots into {}x{}",
            body_pack.regions.len(),
            body_pack.width,
            body_pack.height
        );
    }
}
