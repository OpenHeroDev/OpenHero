//! Level of detail schemas (`art/lodschemas3.lod`): at what size on screen a
//! static model changes to its next, coarser mesh, and when it is no longer
//! drawn at all.
//!
//! The file is XML: a `<LODSchemaGroup>` of named `<LODSchema>` elements,
//! each with up to four `<LOD threshold="..."/>` elements. A `.gr2` names its
//! schema in its header (see [`crate::gr2::detail`]).
//!
//! The game measures a placed model by the ball around its box in the world.
//! With `R` the ball's radius, `D` the distance from the camera to the ball's
//! surface, `H` the window's height in pixels and `F` the cotangent of half
//! the vertical field of view, it works out
//!
//! ```text
//! m = D / (H * F * R)
//! ```
//!
//! and draws the level whose number is the count of leading thresholds below
//! `m`. When every threshold is below `m`, the model is not drawn. So a
//! threshold `t` is passed at the surface distance `t * R * (H * F)`, where
//! [`distance_scale`] gives `H * F`.

use std::collections::HashMap;

use crate::mat::{MatError, read_xml_bytes};

/// How many levels of detail a model can have.
pub const LEVELS: usize = 4;

/// The schema of a model that names none.
const DEFAULT_SCHEMA: &str = "granny_legacy_default";

/// One schema's thresholds, each at least as large as the one before it.
#[derive(Debug, Clone, PartialEq)]
pub struct LodSchema {
    thresholds: Vec<f32>,
}

impl LodSchema {
    /// A schema with the thresholds as a file stores them. The game counts
    /// leading thresholds, so one that is smaller than an earlier one is
    /// passed together with it (`1, 0, 0, 0` acts as `1, 1, 1, 1`).
    pub fn new(stored: &[f32]) -> LodSchema {
        let mut largest = 0.0f32;
        LodSchema {
            thresholds: stored
                .iter()
                .take(LEVELS)
                .map(|&t| {
                    largest = largest.max(t);
                    largest
                })
                .collect(),
        }
    }

    /// A schema that always draws the finest level.
    pub fn unlimited() -> LodSchema {
        LodSchema::new(&[f32::MAX])
    }

    pub fn thresholds(&self) -> &[f32] {
        &self.thresholds
    }

    /// Between which two thresholds the meshes of `level` are drawn, for a
    /// model that has meshes at the levels `present` marks. A level without
    /// meshes keeps the nearest finer level drawn, and the finest level is
    /// drawn from the camera on, whatever its number is. `None` when the
    /// schema never reaches the level.
    pub fn span(&self, level: usize, present: [bool; LEVELS]) -> Option<(f32, f32)> {
        if !present.get(level).copied().unwrap_or(false) {
            return None;
        }
        let last = *self.thresholds.last()?;
        let finest = present.iter().position(|p| *p)?;
        let start = if level == finest {
            0.0
        } else if level < self.thresholds.len() {
            self.thresholds[level - 1]
        } else {
            return None;
        };
        let end = (level + 1..self.thresholds.len())
            .find(|&next| present[next])
            .map_or(last, |next| self.thresholds[next - 1]);
        (start < end).then_some((start, end))
    }
}

/// Every schema of the file, by lower-case name.
#[derive(Debug, Clone, PartialEq)]
pub struct LodSchemas {
    by_name: HashMap<String, LodSchema>,
    unlimited: LodSchema,
}

impl Default for LodSchemas {
    /// No schemas: every model is drawn at its finest level, at any distance.
    fn default() -> Self {
        LodSchemas {
            by_name: HashMap::new(),
            unlimited: LodSchema::unlimited(),
        }
    }
}

impl LodSchemas {
    pub fn read(bytes: &[u8]) -> Result<LodSchemas, MatError> {
        let root = read_xml_bytes(bytes)?;
        if !root.name.eq_ignore_ascii_case("LODSchemaGroup") {
            return Err(MatError(format!(
                "`<{}>` is not a LODSchemaGroup",
                root.name
            )));
        }
        let mut out = LodSchemas::default();
        for schema in &root.children {
            let Some(name) = schema.attribute("name") else {
                continue;
            };
            let thresholds: Vec<f32> = schema
                .children
                .iter()
                .filter(|c| c.name.eq_ignore_ascii_case("LOD"))
                .filter_map(|c| c.attribute("threshold")?.trim().parse::<f32>().ok())
                .filter(|t| t.is_finite())
                .collect();
            if !thresholds.is_empty() {
                out.by_name
                    .insert(name.to_ascii_lowercase(), LodSchema::new(&thresholds));
            }
        }
        Ok(out)
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// The schema a model names. A few files have leftover text after the
    /// name (`building_smallLastPose = undefined`), which is dropped. A model
    /// that names no schema, or one the file does not have, takes
    /// `granny_legacy_default`.
    pub fn get(&self, name: Option<&str>) -> &LodSchema {
        name.map(clean_name)
            .and_then(|name| self.by_name.get(&name))
            .or_else(|| self.by_name.get(DEFAULT_SCHEMA))
            .unwrap_or(&self.unlimited)
    }
}

fn clean_name(stored: &str) -> String {
    let lower = stored.to_ascii_lowercase();
    let end = lower.find("lastpose").unwrap_or(lower.len());
    lower[..end].trim().to_string()
}

/// `H * F`: the window's height in pixels times the cotangent of half the
/// vertical field of view (`fov_y`, in radians).
pub fn distance_scale(window_height: f32, fov_y: f32) -> f32 {
    window_height / (fov_y * 0.5).tan()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<LODSchemaGroup>
  <LODSchema name=\"building_small\">
    <LOD threshold=\"0.005\" />
    <LOD threshold=\"0.015\" />
    <LOD threshold=\"0.05\" />
  </LODSchema>
  <LODSchema name=\"character_default\">
    <LOD threshold=\"1\" /><LOD threshold=\"0\" /><LOD threshold=\"0\" /><LOD threshold=\"0\" />
  </LODSchema>
  <LODSchema name=\"granny_legacy_default\">
    <LOD threshold=\"0.06\" /><LOD threshold=\"0.06\" /><LOD threshold=\"0.06\" />
  </LODSchema>
  <LODSchema name=\"prop_huge\">
    <LOD threshold=\"7E-05\" /><LOD threshold=\"0.0005\" />
    <LOD threshold=\"0.001\" /><LOD threshold=\"10\" />
  </LODSchema>
</LODSchemaGroup>";

    #[test]
    fn schemas_are_found_by_name_and_unknown_names_take_the_default() {
        let all = LodSchemas::read(FILE.as_bytes()).unwrap();
        assert_eq!(all.len(), 4);
        let small = [0.005, 0.015, 0.05];
        assert_eq!(all.get(Some("building_small")).thresholds(), small);
        assert_eq!(
            all.get(Some("building_smallLastPose = undefined"))
                .thresholds(),
            small
        );
        assert_eq!(all.get(Some("prop_huge")).thresholds()[0], 7e-5);
        for name in [None, Some("vfx_geo"), Some("")] {
            assert_eq!(all.get(name).thresholds(), [0.06; 3]);
        }
        assert!(LodSchemas::read(b"<Material/>").is_err());
    }

    #[test]
    fn leading_thresholds_count_up_to_the_first_one_not_passed() {
        let all = LodSchemas::read(FILE.as_bytes()).unwrap();
        let person = all.get(Some("character_default"));
        assert_eq!(person.thresholds(), [1.0; 4]);
        // All its levels end at once, so only the finest is ever drawn.
        assert_eq!(person.span(0, [true; 4]), Some((0.0, 1.0)));
        assert_eq!(person.span(1, [true; 4]), None);
    }

    #[test]
    fn spans_follow_each_other_and_a_missing_level_keeps_the_finer_one() {
        let all = LodSchemas::read(FILE.as_bytes()).unwrap();
        let small = all.get(Some("building_small"));
        let three = [true, true, true, false];
        assert_eq!(small.span(0, three), Some((0.0, 0.005)));
        assert_eq!(small.span(1, three), Some((0.005, 0.015)));
        assert_eq!(small.span(2, three), Some((0.015, 0.05)));
        assert_eq!(small.span(3, three), None, "no such mesh");
        // Three thresholds never reach a fourth level.
        assert_eq!(small.span(3, [true; 4]), None);
        assert_eq!(small.span(2, [true; 4]), Some((0.015, 0.05)));
        // Level 1 has no meshes: level 0 stays until level 2 starts.
        let gap = [true, false, true, false];
        assert_eq!(small.span(0, gap), Some((0.0, 0.015)));
        // One level: drawn until the model is no longer drawn.
        let one = [true, false, false, false];
        assert_eq!(small.span(0, one), Some((0.0, 0.05)));
        // A model whose finest meshes are not level 0 still draws up close.
        let late = [false, true, true, false];
        assert_eq!(small.span(1, late), Some((0.0, 0.015)));
        // Four levels.
        let huge = all.get(Some("prop_huge"));
        assert_eq!(huge.span(3, [true; 4]), Some((0.001, 10.0)));
    }

    #[test]
    fn without_the_file_the_finest_level_is_always_drawn() {
        let none = LodSchemas::default();
        assert!(none.is_empty());
        let schema = none.get(Some("tree_medium"));
        assert_eq!(schema.span(0, [true; 4]), Some((0.0, f32::MAX)));
        assert_eq!(schema.span(1, [true; 4]), None);
    }

    #[test]
    fn the_scale_grows_with_the_window_and_shrinks_with_the_view_angle() {
        let sixty = 60f32.to_radians();
        let scale = distance_scale(1080.0, sixty);
        assert!((scale - 1870.6).abs() < 0.1, "{scale}");
        assert!((distance_scale(2160.0, sixty) - 2.0 * scale).abs() < 0.1);
        assert!(distance_scale(1080.0, 1.4) < scale);
    }
}
