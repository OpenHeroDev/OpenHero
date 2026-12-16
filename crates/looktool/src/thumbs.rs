//! Small pictures of one model, for the picker's list: a 64-texel square of
//! the mesh turned a little to one side, shaded and textured the way the
//! big view draws it.
//!
//! These are drawn on the processor rather than with OpenGL. The window has
//! one GL context, but a list wants dozens of pictures at once, made as the
//! list is read; a rasteriser keeps that out of the paint callback and
//! needs no texture registering with egui. A piece is a few thousand
//! triangles into 64 by 64 texels, which is quick enough to do a few a
//! frame.

use eframe::egui::{Color32, ColorImage};
use swtor_world::materials::{Dye, Library, Maps};
use tor_vfs::Install;

use crate::scene::{self, Look, Piece, Texture};

/// The picture's side, in texels.
pub const SIDE: usize = 64;

/// How far the model is turned, so a piece shows its side as well as its
/// front.
const YAW: f32 = 0.35;

/// What a pixel is before anything is drawn on it.
const BACKGROUND: Color32 = Color32::from_rgb(28, 30, 34);

/// The largest colour map a picture decodes: far below the preview's 512,
/// because a 64-texel picture cannot show the difference and the smaller
/// maps are several times faster to read. This is what makes a sweep over
/// every model in an install worth doing.
pub const CAP: u32 = 96;

/// The picture of one model: `mesh` is an install path, `material` its
/// colour map when the index names one, and `overrides` the materials the
/// model swaps in for its own groups, by the model's material index.
/// `None` when the model has no faces to draw.
pub fn image(
    install: &Install,
    mesh: &str,
    material: Option<&str>,
    overrides: &[(i32, String)],
    library: &mut Library,
) -> Option<ColorImage> {
    image_at(install, mesh, material, overrides, library, CAP)
}

/// The same, with the colour maps decoded no larger than `cap` texels a side.
pub fn image_at(
    install: &Install,
    mesh: &str,
    material: Option<&str>,
    overrides: &[(i32, String)],
    library: &mut Library,
    cap: u32,
) -> Option<ColorImage> {
    let model = scene::read_model(install, mesh).ok()?;
    // The same choice the big view makes, so a picture cannot show a
    // material the window would draw differently.
    let mut look_for = |group: Option<u32>| -> Look {
        match scene::chosen_material(group, overrides, material) {
            Some(path) => scene::look_of_thumb(install, library, path, cap),
            None => Look::default(),
        }
    };
    let pieces = scene::pieces_with(&model, "", &mut look_for);
    (!pieces.is_empty()).then(|| draw(&pieces))
}

/// Renders a thumbnail of a model with an optional [`Dye`] applied (for armor
/// sets and dyed piece previews in the Outfit Designer browser).
pub fn image_dyed(
    install: &Install,
    mesh: &str,
    material: Option<&str>,
    overrides: &[(i32, String)],
    dye: Option<Dye>,
    library: &mut Library,
    cap: u32,
) -> Option<ColorImage> {
    let model = scene::read_model(install, mesh).ok()?;
    let mut look_for = |group: Option<u32>| -> Look {
        let Some(path) = scene::chosen_material(group, overrides, material) else {
            return Look::default();
        };
        let Some(resolved) = library.capped_maps_dyed(install, path, cap, Maps::All, dye) else {
            return Look::default();
        };
        Look {
            texture: resolved.diffuse.clone(),
            normal: resolved.normal.clone(),
            roughness: resolved.roughness.clone(),
            cut: match resolved.alpha {
                swtor_world::materials::Alpha::Mask(cut) => Some(cut),
                _ => None,
            },
            blended: resolved.alpha == swtor_world::materials::Alpha::Blend,
            two_sided: resolved.two_sided,
            unlit: resolved.unlit,
        }
    };
    let pieces = scene::pieces_with(&model, "", &mut look_for);
    (!pieces.is_empty()).then(|| draw(&pieces))
}

/// Renders a crisp split-diagonal dye swatch image (`side` x `side`) showing
/// `primary` (upper-left) and `secondary` (lower-right) sRGB colors.
pub fn dye_swatch(primary: [u8; 3], secondary: [u8; 3], side: usize) -> ColorImage {
    let side = side.max(4);
    let mut pixels = vec![BACKGROUND; side * side];
    let pri = Color32::from_rgb(primary[0], primary[1], primary[2]);
    let sec = Color32::from_rgb(secondary[0], secondary[1], secondary[2]);
    let border = Color32::from_rgb(58, 62, 70);
    for y in 0..side {
        for x in 0..side {
            let at = y * side + x;
            if x == 0 || y == 0 || x + 1 == side || y + 1 == side {
                pixels[at] = border;
            } else if x + y < side {
                pixels[at] = pri;
            } else {
                pixels[at] = sec;
            }
        }
    }
    ColorImage::new([side, side], pixels)
}

/// Renders a glowing lightsaber crystal swatch (`side` x `side`) with an inner
/// `core` beam and outer `glow` aura over a dark backdrop.
pub fn crystal_swatch(core: [u8; 3], glow: [u8; 3], side: usize) -> ColorImage {
    let side = side.max(4);
    let mut pixels = vec![BACKGROUND; side * side];
    let border = Color32::from_rgb(58, 62, 70);
    let inv_half = 2.0 / side as f32;
    for y in 0..side {
        for x in 0..side {
            let at = y * side + x;
            if x == 0 || y == 0 || x + 1 == side || y + 1 == side {
                pixels[at] = border;
                continue;
            }
            let nx = x as f32 * inv_half - 1.0;
            let ny = y as f32 * inv_half - 1.0;
            let dist = ((nx - ny) * std::f32::consts::FRAC_1_SQRT_2).abs();
            let along = ((nx + ny) * std::f32::consts::FRAC_1_SQRT_2).abs();
            let tip = (1.0 - (along - 0.55).max(0.0) * 3.0).clamp(0.0, 1.0);
            let core_w = ((1.0 - dist / 0.14).clamp(0.0, 1.0)).powf(1.5) * tip;
            let glow_w = ((1.0 - dist / 0.65).clamp(0.0, 1.0)).powf(2.0) * tip;
            let mix_ch = |bg: u8, g: u8, c: u8| -> u8 {
                let b = f32::from(bg);
                let g = f32::from(g);
                let c = f32::from(c);
                let v = b * (1.0 - glow_w) + g * glow_w;
                (v * (1.0 - core_w) + c * core_w).clamp(0.0, 255.0) as u8
            };
            pixels[at] = Color32::from_rgb(
                mix_ch(BACKGROUND.r(), glow[0], core[0]),
                mix_ch(BACKGROUND.g(), glow[1], core[1]),
                mix_ch(BACKGROUND.b(), glow[2], core[2]),
            );
        }
    }
    ColorImage::new([side, side], pixels)
}

/// The picture of a model already read: the pieces in metres, turned and
/// fitted to the square, drawn nearest face first into a depth buffer.
pub fn draw(pieces: &[Piece]) -> ColorImage {
    draw_at(pieces, SIDE)
}

/// The same, at `side` texels a side.
fn draw_at(pieces: &[Piece], side: usize) -> ColorImage {
    let mut pixels = vec![BACKGROUND; side * side];
    let mut depth = vec![f32::NEG_INFINITY; side * side];
    let Some((low, high)) = bounds(pieces) else {
        return ColorImage::new([side, side], pixels);
    };
    let centre = [
        (low[0] + high[0]) * 0.5,
        (low[1] + high[1]) * 0.5,
        (low[2] + high[2]) * 0.5,
    ];
    let mut extent = 0.0f32;
    for axis in 0..3 {
        extent = extent.max(high[axis] - low[axis]);
    }
    let scale = side as f32 * 0.86 / extent.max(0.0001);
    let (sin, cos) = YAW.sin_cos();
    let middle = side as f32 * 0.5;
    let key = normalize([0.40, 0.75, 0.60]);
    let fill = normalize([-0.50, 0.15, -0.40]);

    for piece in pieces {
        let texture = piece.look.texture.as_deref();
        let faces = piece.indices.as_chunks::<3>().0;
        for face in faces {
            let mut point = [[0.0f32; 3]; 3];
            let mut uv = [[0.0f32; 2]; 3];
            let mut normal = [[0.0f32; 3]; 3];
            for (at, vertex) in face.iter().enumerate() {
                let vertex = *vertex as usize;
                let x = coordinate(&piece.positions, vertex * 3) - centre[0];
                let y = coordinate(&piece.positions, vertex * 3 + 1) - centre[1];
                let z = coordinate(&piece.positions, vertex * 3 + 2) - centre[2];
                // Turned about the vertical, then fitted to the square with
                // y pointing up the picture.
                point[at] = [
                    middle + (x * cos - z * sin) * scale,
                    middle - y * scale,
                    x * sin + z * cos,
                ];
                uv[at] = [
                    coordinate(&piece.uvs, vertex * 2),
                    coordinate(&piece.uvs, vertex * 2 + 1),
                ];
                let nx = coordinate(&piece.normals, vertex * 3);
                let ny = coordinate(&piece.normals, vertex * 3 + 1);
                let nz = coordinate(&piece.normals, vertex * 3 + 2);
                normal[at] = [nx * cos - nz * sin, ny, nx * sin + nz * cos];
            }
            let area = (point[1][0] - point[0][0]) * (point[2][1] - point[0][1])
                - (point[2][0] - point[0][0]) * (point[1][1] - point[0][1]);
            if area.abs() < 1e-6 {
                continue;
            }
            let (x0, x1) = span(point.iter().map(|p| p[0]), side);
            let (y0, y1) = span(point.iter().map(|p| p[1]), side);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let sample = [x as f32 + 0.5, y as f32 + 0.5];
                    let w0 = edge(point[1], point[2], sample) / area;
                    let w1 = edge(point[2], point[0], sample) / area;
                    let w2 = edge(point[0], point[1], sample) / area;
                    let inside = (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0)
                        || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0);
                    if !inside {
                        continue;
                    }
                    let at = y * side + x;
                    let mut z = w0 * point[0][2] + w1 * point[1][2] + w2 * point[2][2];
                    // A face or a hair lies on the head: a millimetre in
                    // front of it keeps the two from taking turns.
                    if piece.overlay {
                        z += 0.001;
                    }
                    if z <= depth[at] {
                        continue;
                    }
                    let u = w0 * uv[0][0] + w1 * uv[1][0] + w2 * uv[2][0];
                    let v = w0 * uv[0][1] + w1 * uv[1][1] + w2 * uv[2][1];
                    let texel = match texture {
                        Some(texture) => sample_texture(texture, u, v),
                        None => [0.62, 0.60, 0.57, 1.0],
                    };
                    if piece.look.cut.is_some_and(|cut| texel[3] < cut) {
                        continue;
                    }
                    let mixed = normalize([
                        w0 * normal[0][0] + w1 * normal[1][0] + w2 * normal[2][0],
                        w0 * normal[0][1] + w1 * normal[1][1] + w2 * normal[2][1],
                        w0 * normal[0][2] + w1 * normal[1][2] + w2 * normal[2][2],
                    ]);
                    let light =
                        0.42 + 0.70 * dot(mixed, key).max(0.0) + 0.20 * dot(mixed, fill).max(0.0);
                    depth[at] = z;
                    pixels[at] = Color32::from_rgb(
                        shade(texel[0], light),
                        shade(texel[1], light),
                        shade(texel[2], light),
                    );
                }
            }
        }
    }
    ColorImage::new([side, side], pixels)
}

/// The pixels a triangle covers, as a range inside the picture.
fn span(values: impl Iterator<Item = f32>, side: usize) -> (usize, usize) {
    let mut low = f32::MAX;
    let mut high = f32::MIN;
    for value in values {
        low = low.min(value);
        high = high.max(value);
    }
    let last = side as f32 - 1.0;
    let low = low.floor().clamp(0.0, last) as usize;
    let high = high.ceil().clamp(0.0, last) as usize;
    (low.min(high), low.max(high))
}

/// Twice the signed area of the triangle `a`, `b`, `p`.
fn edge(a: [f32; 3], b: [f32; 3], p: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn coordinate(values: &[f32], at: usize) -> f32 {
    values.get(at).copied().unwrap_or(0.0)
}

/// The colour a texture holds at `u`, `v`, repeated where they run past
/// one, as values from zero to one.
fn sample_texture(texture: &Texture, u: f32, v: f32) -> [f32; 4] {
    let (width, height) = (texture.width as usize, texture.height as usize);
    if width == 0 || height == 0 {
        return [0.62, 0.60, 0.57, 1.0];
    }
    let x = ((u.rem_euclid(1.0) * width as f32) as usize).min(width - 1);
    let y = ((v.rem_euclid(1.0) * height as f32) as usize).min(height - 1);
    let at = (y * width + x) * 4;
    let Some(texel) = texture.rgba.get(at..at + 4) else {
        return [0.62, 0.60, 0.57, 1.0];
    };
    [
        f32::from(texel[0]) / 255.0,
        f32::from(texel[1]) / 255.0,
        f32::from(texel[2]) / 255.0,
        f32::from(texel[3]) / 255.0,
    ]
}

fn shade(value: f32, light: f32) -> u8 {
    (value * light * 255.0).clamp(0.0, 255.0) as u8
}

fn bounds(pieces: &[Piece]) -> Option<([f32; 3], [f32; 3])> {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for piece in pieces {
        for at in (0..piece.positions.len()).step_by(3) {
            any = true;
            for axis in 0..3 {
                low[axis] = low[axis].min(piece.positions[at + axis]);
                high[axis] = high[axis].max(piece.positions[at + axis]);
            }
        }
    }
    any.then_some((low, high))
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if length <= f32::EPSILON {
        return [0.0, 0.0, 1.0];
    }
    [v[0] / length, v[1] / length, v[2] / length]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A square facing the camera, from -0.5 to 0.5 metres either way, at
    /// `z`, wearing `texture` when one is given.
    fn square(z: f32, texture: Option<Arc<Texture>>) -> Piece {
        let corner = |x: f32, y: f32| [x, y, z];
        let mut positions = Vec::new();
        for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            positions.extend_from_slice(&corner(x, y));
        }
        Piece {
            slot: "chest".into(),
            positions,
            normals: [0.0, 0.0, 1.0].repeat(4),
            uvs: [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0].to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
            look: Look {
                texture,
                ..Look::default()
            },
            overlay: false,
        }
    }

    fn solid(red: u8, green: u8, blue: u8, alpha: u8) -> Arc<Texture> {
        Arc::new(Texture {
            width: 1,
            height: 1,
            rgba: vec![red, green, blue, alpha],
            mips: Vec::new(),
        })
    }

    fn covered(image: &ColorImage) -> usize {
        image
            .pixels
            .iter()
            .filter(|pixel| **pixel != BACKGROUND)
            .count()
    }

    #[test]
    fn a_square_fills_the_middle_of_the_picture_and_leaves_its_corners() {
        let image = draw(&[square(0.0, None)]);
        assert_eq!(image.size, [SIDE, SIDE]);
        let drawn = covered(&image);
        assert!(drawn > SIDE * SIDE / 10, "only {drawn} texels drawn");
        assert!(drawn < SIDE * SIDE * 9 / 10, "{drawn} texels drawn");
        assert_eq!(image.pixels[0], BACKGROUND);
    }

    #[test]
    fn the_nearer_of_two_squares_is_the_one_seen() {
        let near = square(0.2, Some(solid(255, 0, 0, 255)));
        let far = square(-0.2, Some(solid(0, 0, 255, 255)));
        let image = draw(&[far, near]);
        let middle = image.pixels[(SIDE / 2) * SIDE + SIDE / 2];
        assert!(middle.r() > middle.b(), "{middle:?}");
    }

    #[test]
    fn a_texel_cut_out_is_not_drawn() {
        let hidden = square(0.0, Some(solid(255, 0, 0, 0)));
        let mut piece = hidden;
        piece.look.cut = Some(0.5);
        let image = draw(&[piece]);
        assert_eq!(covered(&image), 0);
    }

    #[test]
    fn a_piece_with_no_faces_draws_nothing() {
        let image = draw(&[]);
        assert_eq!(covered(&image), 0);
    }

    #[test]
    fn a_colour_is_turned_into_a_byte_within_range() {
        assert_eq!(shade(1.0, 2.0), 255);
        assert_eq!(shade(0.0, 2.0), 0);
        assert_eq!(shade(0.5, 1.0), 127);
    }

    #[test]
    fn dye_and_crystal_swatches_render_expected_colors() {
        let dye = dye_swatch([220, 20, 20], [15, 15, 18], 32);
        assert_eq!(dye.size, [32, 32]);
        assert_eq!(dye.pixels[2 * 32 + 2], Color32::from_rgb(220, 20, 20));
        assert_eq!(dye.pixels[29 * 32 + 29], Color32::from_rgb(15, 15, 18));

        let crystal = crystal_swatch([255, 255, 255], [40, 140, 255], 32);
        assert_eq!(crystal.size, [32, 32]);
        let center = crystal.pixels[16 * 32 + 16];
        assert!(center.r() > 200 && center.g() > 200 && center.b() > 200);
    }
}
