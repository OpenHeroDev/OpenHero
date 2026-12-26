//! The materials a player can give each of a part's two colour areas, and
//! painting a part with them.
//!
//! The game's character shader has no mirror reflections: a surface's shine
//! comes from its gloss map alone. So metal is painted darker than it looks
//! and given a strong gloss map, which is how the game's own hilts are made.

use crate::glb::{Model, Picture};

/// A material: a colour, metal or not, and how rough it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finish {
    /// What a saved design calls it.
    pub id: &'static str,
    /// What the player reads.
    pub name: &'static str,
    /// Linear light, 0 to 1.
    pub colour: [f32; 3],
    pub metal: bool,
    pub rough: f32,
}

const fn finish(
    id: &'static str,
    name: &'static str,
    colour: [f32; 3],
    metal: bool,
    rough: f32,
) -> Finish {
    Finish {
        id,
        name,
        colour,
        metal,
        rough,
    }
}

/// The first is what an unknown name falls back to.
pub const FINISHES: [Finish; 12] = [
    finish("steel", "Steel", [0.33, 0.33, 0.34], true, 0.33),
    finish("silver", "Silver", [0.40, 0.40, 0.41], true, 0.28),
    finish("gunmetal", "Gunmetal", [0.12, 0.12, 0.13], true, 0.36),
    finish("black", "Black Metal", [0.05, 0.05, 0.055], true, 0.36),
    finish("brass", "Brass", [0.55, 0.31, 0.08], true, 0.30),
    finish("gold", "Gold", [0.52, 0.31, 0.08], true, 0.30),
    finish("copper", "Copper", [0.42, 0.19, 0.09], true, 0.32),
    finish("red", "Red Metal", [0.40, 0.03, 0.025], true, 0.32),
    finish("blue", "Blue Metal", [0.03, 0.12, 0.38], true, 0.30),
    finish("leather", "Leather", [0.30, 0.15, 0.06], false, 0.65),
    finish("rubber", "Black Grip", [0.035, 0.035, 0.037], false, 0.70),
    finish("ivory", "Ivory", [0.62, 0.58, 0.48], false, 0.45),
];

pub fn find(id: &str) -> Option<&'static Finish> {
    FINISHES.iter().find(|f| f.id.eq_ignore_ascii_case(id))
}

/// How much of its colour a painted metal keeps in its diffuse map.
const METAL_DIFFUSE: f32 = 0.5;
/// Added to a painted metal's own colour for its gloss map.
const METAL_GLOSS: f32 = 0.1;
/// How strong every surface's shine is, out of the full strength that looks
/// like polished metal: a little worn suits the game's own hilts better.
const SHINE: f32 = 0.8;
/// The converter's average roughness: a part's wear is what differs from it.
const PLAIN_ROUGH: f32 = 0.42;

/// A part's maps as the `UberHueable` shader reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Painted {
    /// Display (sRGB) values, which the shader reads as they are.
    pub diffuse: Picture,
    /// Shine colour, and in alpha how tight the highlight is.
    pub gloss: Picture,
}

fn to_display(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The texel of `picture` at the place of (`x`, `y`) in a `w` by `h` one.
fn texel(picture: &Picture, x: u32, y: u32, w: u32, h: u32) -> [f32; 3] {
    let px = (u64::from(x) * u64::from(picture.width) / u64::from(w)) as usize;
    let py = (u64::from(y) * u64::from(picture.height) / u64::from(h)) as usize;
    let at = (py * picture.width as usize + px) * 4;
    std::array::from_fn(|i| f32::from(picture.rgba[at + i]) / 255.0)
}

/// Paints a part: its main area (red in `mask`) with `main`, its accents
/// (green) with `accent`. What is in neither keeps the part's own colour.
pub fn paint(model: &Model, mask: &Picture, main: &Finish, accent: &Finish) -> Painted {
    let (w, h) = (model.base.width, model.base.height);
    let colours = [main.colour.map(to_display), accent.colour.map(to_display)];
    let metals = [main, accent].map(|f| if f.metal { 1.0 } else { 0.0 });
    let roughs = [main.rough, accent.rough];
    let mut diffuse = Vec::with_capacity(model.base.rgba.len());
    let mut gloss = Vec::with_capacity(model.base.rgba.len());
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for y in 0..h {
        for x in 0..w {
            let base = texel(&model.base, x, y, w, h);
            let [_, rough, metal] = texel(&model.rough_metal, x, y, w, h);
            let [r, g, _] = texel(mask, x, y, w, h);
            // How much is painted, and how that is shared by the two areas.
            let cover = (r + g).min(1.0);
            let share = if cover > 0.0 { g / (r + g) } else { 0.0 };
            let pick = |of: [f32; 2]| mix(of[0], of[1], share);
            let colour: [f32; 3] =
                std::array::from_fn(|i| mix(base[i], pick([colours[0][i], colours[1][i]]), cover));
            let metal = mix(metal, pick(metals), cover);
            let rough = mix(rough, pick(roughs) + rough - PLAIN_ROUGH, cover).clamp(0.05, 1.0);
            let power = ((1.0 - rough) / 0.85).clamp(0.0, 1.0);
            let keep = 1.0 - cover * metal * (1.0 - METAL_DIFFUSE);
            for c in colour {
                diffuse.push(byte(c * keep));
                gloss.push(byte(SHINE * mix(power * 0.2, c + METAL_GLOSS, metal)));
            }
            diffuse.push(255);
            gloss.push(byte(power));
        }
    }
    let picture = |rgba| Picture {
        width: w,
        height: h,
        rgba,
    };
    Painted {
        diffuse: picture(diffuse),
        gloss: picture(gloss),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let mut m = crate::glb::read(&crate::glb::sample("shroud", 0.1)).unwrap();
        m.rough_metal = Picture::plain([0, 107, 0, 255]);
        m
    }

    fn first(p: &Picture) -> [u8; 4] {
        p.rgba[..4].try_into().unwrap()
    }

    #[test]
    fn each_area_takes_its_own_finish_and_bare_metal_stays() {
        let (brass, leather) = (find("brass").unwrap(), find("leather").unwrap());
        let of = |mask| paint(&model(), &Picture::plain(mask), brass, leather);
        let main = of([255, 0, 255, 255]);
        let accent = of([0, 255, 255, 255]);
        let bare = of([0, 0, 255, 255]);
        assert_eq!(first(&bare.diffuse), [150, 150, 150, 255]);
        // Brass is redder than blue and shines; leather hardly shines.
        assert!(first(&main.diffuse)[0] > 2 * first(&main.diffuse)[2]);
        assert!(first(&main.gloss)[0] > 3 * first(&accent.gloss)[0]);
        assert!(first(&main.gloss)[3] > first(&accent.gloss)[3]);
    }

    #[test]
    fn textures_of_different_sizes_are_painted_together() {
        let mut m = model();
        m.base = Picture {
            width: 7,
            height: 3,
            rgba: vec![90; 7 * 3 * 4],
        };
        let steel = &FINISHES[0];
        let out = paint(&m, &Picture::plain([255, 0, 0, 255]), steel, steel);
        assert_eq!(out.diffuse.rgba.len(), 7 * 3 * 4);
        assert_eq!(out.gloss.rgba.len(), 7 * 3 * 4);
    }

    #[test]
    fn finish_names_are_different() {
        for (i, a) in FINISHES.iter().enumerate() {
            assert!(FINISHES[i + 1..].iter().all(|b| a.id != b.id), "{}", a.id);
        }
    }
}
