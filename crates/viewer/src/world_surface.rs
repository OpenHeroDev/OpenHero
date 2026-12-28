//! What the world shaders read of a `.mat` past Bevy's `StandardMaterial`:
//! the raw gloss map, the environment reflection's numbers and, for the few
//! shaders that move or stack their maps, a second set of them.
//!
//! The material library records them by the `StandardMaterial` it made, and
//! the upgrade systems of `Uber`, `Glass`, `Ice` and `Waterfall` take them
//! from here when they build the drawn material.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use bevy::prelude::*;
use swtor_world::materials::{DetailUse, FlatKind};

/// Which world shader draws a surface, where one shader file draws several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SurfaceKind {
    /// `Uber`, `UberEnvBlend`, `Glass` and `Ice`: one set of maps.
    #[default]
    Plain,
    /// `UberScrolling`.
    Scrolling,
    /// `Rock`.
    Rock,
    /// `Waterfall`, which has a material of its own.
    Waterfall,
    /// The small shaders without lamps ([`crate::flat`]).
    Flat(FlatKind),
}

/// The second set of maps, as `swtor_world::materials::WorldLayers` lists
/// them.
#[derive(Debug, Clone, Default)]
pub struct SurfaceLayers {
    pub diffuse2: Option<Handle<Image>>,
    pub normal2: Option<Handle<Image>>,
    pub gloss2: Option<Handle<Image>>,
    pub mask2: Option<Handle<Image>>,
    pub numbers: [Vec4; 6],
}

#[derive(Debug, Clone)]
pub struct WorldSurface {
    pub kind: SurfaceKind,
    /// The raw gloss map: specular colour, and the exponent in alpha.
    pub gloss: Option<Handle<Image>>,
    pub detail: Option<Handle<Image>>,
    pub detail_use: DetailUse,
    /// The reflection's intensity, blur, contrast and gloss tint, or zero
    /// when the material turns reflections off.
    pub reflection: Vec4,
    /// `GlassParams`.
    pub glass_params: Vec4,
    /// The most a see-through surface covers.
    pub alpha_max: f32,
    pub layers: Option<SurfaceLayers>,
}

impl Default for WorldSurface {
    fn default() -> Self {
        Self {
            kind: SurfaceKind::Plain,
            gloss: None,
            detail: None,
            detail_use: DetailUse::None,
            reflection: Vec4::ZERO,
            glass_params: Vec4::new(1.0, 1.0, 0.0, 0.0),
            alpha_max: 1.0,
            layers: None,
        }
    }
}

static SURFACES: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, WorldSurface>>> =
    LazyLock::new(Default::default);

/// Records what the world shaders read of `material`.
pub fn register(material: AssetId<StandardMaterial>, surface: WorldSurface) {
    if let Ok(mut map) = SURFACES.lock() {
        map.insert(material, surface);
    }
}

/// What was recorded for `material`.
pub fn surface(material: AssetId<StandardMaterial>) -> Option<WorldSurface> {
    SURFACES.lock().ok()?.get(&material).cloned()
}

/// Whether `material` was built from a `Waterfall` `.mat`.
pub fn is_waterfall(material: AssetId<StandardMaterial>) -> bool {
    SURFACES.lock().is_ok_and(|map| {
        map.get(&material)
            .is_some_and(|s| s.kind == SurfaceKind::Waterfall)
    })
}

/// Which small shader without lamps draws `material`, if one does.
pub fn flat_kind(material: AssetId<StandardMaterial>) -> Option<FlatKind> {
    match SURFACES.lock().ok()?.get(&material)?.kind {
        SurfaceKind::Flat(kind) => Some(kind),
        _ => None,
    }
}

/// Drops what was recorded for materials that are gone, and with it the hold
/// on their maps.
pub(crate) fn forget(gone: &HashSet<AssetId<StandardMaterial>>) {
    if let Ok(mut map) = SURFACES.lock() {
        map.retain(|id, _| !gone.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gone_material_lets_go_of_its_maps() {
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let gone = materials.add(StandardMaterial::default()).id();
        let kept = materials.add(StandardMaterial::default()).id();
        let gloss = images.add(Image::default());
        for id in [gone, kept] {
            register(
                id,
                WorldSurface {
                    gloss: Some(gloss.clone()),
                    ..WorldSurface::default()
                },
            );
        }
        forget(&HashSet::from([gone]));
        assert!(surface(gone).is_none());
        assert!(surface(kept).is_some_and(|s| s.gloss == Some(gloss)));
        assert!(!is_waterfall(kept));
        forget(&HashSet::from([kept]));
    }
}
