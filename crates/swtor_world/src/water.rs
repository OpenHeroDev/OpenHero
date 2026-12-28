//! An area's water bodies (`\engine\basewater.wtr` instances, read by
//! `fmt_swtor::wtr`), placed in the area's metres.

use fmt_swtor::area::{self, Prop};
use fmt_swtor::math::{Quat, V3};
use fmt_swtor::wtr;

use crate::spawners::{GR2_TO_METRES, placement_turn};

/// One placed water body.
#[derive(Debug, Clone)]
pub struct WaterBody {
    pub room: String,
    pub instance: u64,
    /// Metres.
    pub position: [f32; 3],
    pub turn: Quat,
    pub scale: [f32; 3],
    pub surface: wtr::Surface,
    /// Linear RGBA as stored: [`wtr::COLOUR_SHALLOW`], [`wtr::COLOUR_DEEP`].
    pub shallow: [f32; 4],
    pub deep: [f32; 4],
    /// The first normal map's path in the archives (`/resources/...dds`), if any.
    pub normal_map: Option<String>,
    /// The second normal map's path in the archives, if any.
    pub normal_map_2: Option<String>,
    /// The surface map's path in the archives, if any. Nearly every body names
    /// the game's blank default ([`WaterBody::drawn_surface_map`]).
    pub surface_map: Option<String>,
    /// Every number the game's water shader reads, as the body stores them.
    pub shading: WaterShading,
    /// The stored depth map over the surface's bounds ([`wtr::DEPTH_TEXTURE`]).
    pub depth: Option<wtr::Mask>,
}

/// The numbers a water body gives the game's water shader, named as the game
/// names them. A property the body does not store reads as 0, except the
/// three colours, which take the defaults of the game's water material:
/// shallow `(0, 0, 1, 1)`, deep and gloss `(0, 1, 1, 1)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterShading {
    pub shallow: [f32; 4],
    pub deep: [f32; 4],
    pub gloss: [f32; 4],
    /// Scroll direction of each normal map, in degrees.
    pub normal_map_dir: [f32; 2],
    /// Extra turn of each normal map, in radians.
    pub normal_map_rotation: [f32; 2],
    /// Scroll speed of each normal map.
    pub normal_map_speed: [f32; 2],
    /// Tiling of each normal map, in repeats per game unit (10 metres).
    pub normal_map_coord_scale: [f32; 2],
    pub surface_map_coord_scale: f32,
    pub normal_map_scale: f32,
    pub distance_opacity_scale: f32,
    pub angle_opacity_scale: f32,
    pub reflection_modulator: f32,
    pub specular_power: f32,
    pub surface_map_shininess: f32,
    /// Where the depth-to-opacity curve bends (`KneePosition1..3`).
    pub knee_position: [f32; 3],
    /// The curve's value at each bend (`KneeValue1..3`).
    pub knee_value: [f32; 3],
    /// The curve's value at full depth (`KneeValueAt1`).
    pub knee_value_at_1: f32,
    /// The surface map's depth curve (`SurfaceKneePosition1..3`).
    pub surface_knee_position: [f32; 3],
    pub surface_knee_value: [f32; 3],
    pub surface_knee_value_at_0: f32,
    pub surface_knee_value_at_1: f32,
    pub depth_modulator: f32,
    pub depth_filter_blurriness: f32,
}

impl Default for WaterShading {
    fn default() -> Self {
        WaterShading {
            shallow: [0.0, 0.0, 1.0, 1.0],
            deep: [0.0, 1.0, 1.0, 1.0],
            gloss: [0.0, 1.0, 1.0, 1.0],
            normal_map_dir: [0.0; 2],
            normal_map_rotation: [0.0; 2],
            normal_map_speed: [0.0; 2],
            normal_map_coord_scale: [0.0; 2],
            surface_map_coord_scale: 0.0,
            normal_map_scale: 0.0,
            distance_opacity_scale: 0.0,
            angle_opacity_scale: 0.0,
            reflection_modulator: 0.0,
            specular_power: 0.0,
            surface_map_shininess: 0.0,
            knee_position: [0.0; 3],
            knee_value: [0.0; 3],
            knee_value_at_1: 0.0,
            surface_knee_position: [0.0; 3],
            surface_knee_value: [0.0; 3],
            surface_knee_value_at_0: 0.0,
            surface_knee_value_at_1: 0.0,
            depth_modulator: 0.0,
            depth_filter_blurriness: 0.0,
        }
    }
}

impl WaterShading {
    /// Reads every shading property of one water instance.
    pub fn from_instance(inst: &area::Instance) -> Self {
        let f = |id: u32| float(inst, id).unwrap_or(0.0);
        let d = WaterShading::default();
        WaterShading {
            shallow: vec4(inst, wtr::SHALLOW_COLOUR).unwrap_or(d.shallow),
            deep: vec4(inst, wtr::DEEP_COLOUR).unwrap_or(d.deep),
            gloss: vec4(inst, wtr::GLOSS_COLOUR).unwrap_or(d.gloss),
            normal_map_dir: [f(wtr::NORMAL_MAP_1_DIR), f(wtr::NORMAL_MAP_2_DIR)],
            normal_map_rotation: [f(wtr::NORMAL_MAP_1_ROTATION), f(wtr::NORMAL_MAP_2_ROTATION)],
            normal_map_speed: [f(wtr::NORMAL_MAP_1_SPEED), f(wtr::NORMAL_MAP_2_SPEED)],
            normal_map_coord_scale: [
                f(wtr::NORMAL_MAP_1_COORD_SCALE),
                f(wtr::NORMAL_MAP_2_COORD_SCALE),
            ],
            surface_map_coord_scale: f(wtr::SURFACE_MAP_COORD_SCALE),
            normal_map_scale: f(wtr::NORMAL_MAP_SCALE),
            distance_opacity_scale: f(wtr::DISTANCE_OPACITY_SCALE),
            angle_opacity_scale: f(wtr::ANGLE_OPACITY_SCALE),
            reflection_modulator: f(wtr::REFLECTION_MODULATOR),
            specular_power: f(wtr::SPECULAR_POWER),
            surface_map_shininess: f(wtr::SURFACE_MAP_SHININESS),
            knee_position: [
                f(wtr::KNEE_POSITION_1),
                f(wtr::KNEE_POSITION_2),
                f(wtr::KNEE_POSITION_3),
            ],
            knee_value: [
                f(wtr::KNEE_VALUE_1),
                f(wtr::KNEE_VALUE_2),
                f(wtr::KNEE_VALUE_3),
            ],
            knee_value_at_1: f(wtr::KNEE_VALUE_AT_1),
            surface_knee_position: [
                f(wtr::SURFACE_KNEE_POSITION_1),
                f(wtr::SURFACE_KNEE_POSITION_2),
                f(wtr::SURFACE_KNEE_POSITION_3),
            ],
            surface_knee_value: [
                f(wtr::SURFACE_KNEE_VALUE_1),
                f(wtr::SURFACE_KNEE_VALUE_2),
                f(wtr::SURFACE_KNEE_VALUE_3),
            ],
            surface_knee_value_at_0: f(wtr::SURFACE_KNEE_VALUE_AT_0),
            surface_knee_value_at_1: f(wtr::SURFACE_KNEE_VALUE_AT_1),
            depth_modulator: f(wtr::DEPTH_MODULATOR),
            depth_filter_blurriness: f(wtr::DEPTH_FILTER_BLURRINESS),
        }
    }

    /// How fast each normal map scrolls, in texture repeats per second:
    /// `(map 1 x, map 1 y, map 2 x, map 2 y)`. The game adds
    /// `(cos(dir + rotation), sin(dir + rotation)) * speed * coord_scale * dt`
    /// to each map's offset every frame, with the direction in degrees and
    /// the rotation in radians.
    pub fn scroll_velocity(&self) -> [f32; 4] {
        let one = |i: usize| {
            let angle = self.normal_map_dir[i].to_radians() + self.normal_map_rotation[i];
            let rate = self.normal_map_speed[i] * self.normal_map_coord_scale[i];
            [angle.cos() * rate, angle.sin() * rate]
        };
        let [a, b] = one(0);
        let [c, d] = one(1);
        [a, b, c, d]
    }
}

fn string(inst: &area::Instance, id: u32) -> Option<&str> {
    inst.props.iter().find_map(|(p, v)| match v {
        Prop::Str(s) if *p == id => Some(s.as_str()),
        _ => None,
    })
}

/// A 4-byte property read as a little-endian `f32`, which is how every
/// water number reads in Tython's 24 bodies.
fn float(inst: &area::Instance, id: u32) -> Option<f32> {
    inst.props.iter().find_map(|(p, v)| match v {
        Prop::Word(b) if *p == id => Some(f32::from_le_bytes(*b)),
        _ => None,
    })
}

fn vec4(inst: &area::Instance, id: u32) -> Option<[f32; 4]> {
    inst.props.iter().find_map(|(p, v)| match v {
        Prop::Vec4(x) if *p == id => Some(*x),
        _ => None,
    })
}

/// `\art\water\x.dds` or `/art/...` as a path in the archives.
fn archive_path(reference: &str) -> String {
    let p = reference.replace('\\', "/");
    let p = p.trim_start_matches('/');
    if p.starts_with("resources/") {
        format!("/{p}")
    } else {
        format!("/resources/{p}")
    }
}

impl WaterBody {
    /// The surface map that shows on the water, or `None` for a body that
    /// names none or the game's blank default. The blank map's alpha is zero
    /// everywhere, so it changes nothing.
    pub fn drawn_surface_map(&self) -> Option<&str> {
        self.surface_map.as_deref().filter(|path| {
            let path = path.to_ascii_lowercase();
            let name = path.rsplit('/').next().unwrap_or(&path);
            name.strip_suffix(".dds").unwrap_or(name) != "blacknoalpha"
        })
    }

    /// Reads one water instance.
    pub fn from_instance(room: &str, inst: &area::Instance) -> Result<Self, String> {
        let text = string(inst, wtr::SURFACE).ok_or("no surface")?;
        let raw = wtr::hex_gzip(text).map_err(|e| format!("surface: {e}"))?;
        let surface = wtr::read_surface(&raw).map_err(|e| format!("surface: {e}"))?;
        Ok(WaterBody {
            room: room.to_string(),
            instance: inst.id,
            position: inst
                .position()
                .unwrap_or([0.0; 3])
                .map(|x| x * GR2_TO_METRES),
            turn: placement_turn(inst.rotation().unwrap_or([0.0; 3])),
            scale: inst.scale().unwrap_or([1.0; 3]),
            surface,
            shallow: vec4(inst, wtr::COLOUR_SHALLOW).unwrap_or([0.2, 0.15, 0.05, 1.0]),
            deep: vec4(inst, wtr::COLOUR_DEEP).unwrap_or([0.2, 0.4, 0.5, 1.0]),
            normal_map: string(inst, wtr::NORMAL_MAP_1)
                .filter(|s| !s.is_empty())
                .map(archive_path),
            normal_map_2: string(inst, wtr::NORMAL_MAP_2)
                .filter(|s| !s.is_empty())
                .map(archive_path),
            surface_map: string(inst, wtr::SURFACE_MAP)
                .filter(|s| !s.is_empty())
                .map(archive_path),
            shading: WaterShading::from_instance(inst),
            // A depth map that does not read leaves the body without one;
            // the shader then treats the whole body as deep water.
            depth: string(inst, wtr::DEPTH_TEXTURE)
                .and_then(|text| wtr::hex_gzip(text).ok())
                .and_then(|raw| wtr::read_mask(&raw).ok())
                .filter(|m| m.width > 0 && m.depth > 0),
        })
    }

    /// A surface point in the area's metres.
    pub fn place(&self, p: [f32; 3]) -> V3 {
        let local = V3::new(
            p[0] * self.scale[0],
            p[1] * self.scale[1],
            p[2] * self.scale[2],
        ) * GR2_TO_METRES;
        V3::from_array(self.position) + self.turn.rotate(local)
    }

    /// The texture coordinates of each surface point on the stored depth
    /// map. The map spans the surface's own bounds, with columns along x
    /// from the smallest x and rows along z from the smallest z, and its
    /// first and last samples sit on the edges of those bounds. A point on
    /// an edge therefore lands on the centre of the edge sample.
    pub fn depth_uvs(&self) -> Vec<[f32; 2]> {
        let pts = &self.surface.points;
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in pts {
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        let (w, d) = self
            .depth
            .as_ref()
            .map_or((2.0, 2.0), |m| (m.width as f32, m.depth as f32));
        let along = |v: f32, lo: f32, hi: f32, n: f32| {
            let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.0 };
            (t * (n - 1.0) + 0.5) / n
        };
        pts.iter()
            .map(|p| [along(p[0], lo[0], hi[0], w), along(p[2], lo[1], hi[1], d)])
            .collect()
    }

    /// Every surface point in the area's metres.
    pub fn world_points(&self) -> Vec<V3> {
        self.surface.points.iter().map(|&p| self.place(p)).collect()
    }

    /// Triangles wound counter-clockwise seen from above (+y), whatever
    /// order the file gives.
    pub fn upward_indices(&self) -> Vec<u32> {
        let pts = self.world_points();
        let mut out = Vec::with_capacity(self.surface.indices.len());
        for t in self.surface.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(usize::from);
            let n = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
            if n.y >= 0.0 {
                out.extend([a, b, c].map(|i| i as u32));
            } else {
                out.extend([a, c, b].map(|i| i as u32));
            }
        }
        out
    }
}

/// The asset ids an area uses for water.
fn water_assets(area: &area::Area) -> Vec<u64> {
    area.assets
        .iter()
        .filter(|(_, p)| p.to_ascii_lowercase().ends_with(".wtr"))
        .map(|(id, _)| *id)
        .collect()
}

/// Every water body in an already-parsed area, with the instances that did
/// not read.
pub fn area_water(parsed: &crate::areas::ParsedArea) -> (Vec<WaterBody>, Vec<String>) {
    let assets = water_assets(&parsed.area);
    let (mut bodies, mut problems) = (Vec::new(), Vec::new());
    if assets.is_empty() {
        return (bodies, problems);
    }
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for inst in instances.iter().filter(|i| assets.contains(&i.asset)) {
            match WaterBody::from_instance(room, inst) {
                Ok(b) => bodies.push(b),
                Err(e) => problems.push(format!("{room}: water {:x}: {e}", inst.id)),
            }
        }
    }
    (bodies, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(indices: Vec<u16>) -> WaterBody {
        WaterBody {
            room: "r".into(),
            instance: 1,
            position: [10.0, -5.0, 0.0],
            turn: Quat::IDENTITY,
            scale: [1.0; 3],
            surface: wtr::Surface {
                points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                indices,
            },
            shallow: [0.0; 4],
            deep: [0.0; 4],
            normal_map: None,
            normal_map_2: None,
            surface_map: None,
            shading: WaterShading::default(),
            depth: None,
        }
    }

    #[test]
    fn depth_uvs_land_on_edge_sample_centres() {
        let mut b = body(vec![0, 1, 2]);
        b.depth = Some(wtr::Mask {
            width: 4,
            depth: 2,
            values: vec![0; 8],
        });
        let uvs = b.depth_uvs();
        assert_eq!(uvs[0], [0.125, 0.25]);
        assert_eq!(uvs[1], [0.875, 0.25]);
        assert_eq!(uvs[2], [0.125, 0.75]);
    }

    #[test]
    fn scroll_follows_direction_and_rotation() {
        let s = WaterShading {
            normal_map_dir: [90.0, 0.0],
            normal_map_rotation: [0.0, std::f32::consts::PI],
            normal_map_speed: [0.5, 1.0],
            normal_map_coord_scale: [2.0, 0.25],
            ..WaterShading::default()
        };
        let v = s.scroll_velocity();
        assert!(v[0].abs() < 1e-6 && (v[1] - 1.0).abs() < 1e-6);
        assert!((v[2] + 0.25).abs() < 1e-6 && v[3].abs() < 1e-6);
    }

    #[test]
    fn points_are_game_units_from_the_instance() {
        let b = body(vec![0, 1, 2]);
        assert_eq!(b.world_points()[1], V3::new(20.0, -5.0, 0.0));
    }

    #[test]
    fn the_blank_surface_map_is_not_drawn() {
        let mut b = body(vec![0, 1, 2]);
        assert_eq!(b.drawn_surface_map(), None);
        b.surface_map = Some("/resources/art/defaultassets/BlackNoAlpha.dds".into());
        assert_eq!(b.drawn_surface_map(), None);
        b.surface_map = Some("/resources/art/water/surface_map_crl_01.dds".into());
        assert_eq!(b.drawn_surface_map(), b.surface_map.as_deref());
    }

    #[test]
    fn triangles_face_up_either_way_round() {
        // (0,0,0) (1,0,0) (0,0,1): cross of +x and +z is -y, so flip.
        assert_eq!(body(vec![0, 1, 2]).upward_indices(), vec![0, 2, 1]);
        assert_eq!(body(vec![0, 2, 1]).upward_indices(), vec![0, 2, 1]);
    }

    #[test]
    fn archive_paths() {
        assert_eq!(
            archive_path(r"\art\water\water_bump_map_n.dds"),
            "/resources/art/water/water_bump_map_n.dds"
        );
        assert_eq!(
            archive_path("/art/defaultassets/blacknoalpha.dds"),
            "/resources/art/defaultassets/blacknoalpha.dds"
        );
    }
}
