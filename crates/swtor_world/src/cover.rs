//! The natural cover spots an area places: the instances of
//! `\engine\cover_point.cvr` in its rooms, turned into the simulation's
//! units. This crate does not depend on the simulation, so the spots come
//! out as a plain [`CoverSpot`], and the area loader hands them on.
//!
//! An instance is one of three kinds. Automatic and manual instances are
//! spots a character can take cover at. An exclusion is a box in which no
//! spot counts.
//!
//! In every area read so far, a cover instance has no parent and turns only
//! about the vertical axis. Its position and yaw are therefore used directly.

use std::collections::HashSet;

use fmt_swtor::area::{
    COVER_EDGE_LENGTH, COVER_EDGE_POINT, COVER_TYPE, Instance, POSITION, Prop, ROTATION, SCALE,
};

use crate::areas::ParsedArea;

/// The end of a cover point's asset path, in lower case.
const COVER_ASSET: &str = "\\engine\\cover_point.cvr";

/// Centimetres in one area unit (10 m).
const CM_PER_UNIT: f64 = 1000.0;

/// Half the side of an exclusion box at a scale of 1, in area units (1 m).
/// This is inferred. The files give the box's scale but not its own size.
const EXCLUSION_HALF_EXTENT: f64 = 0.1;

/// An exclusion scaled by more than this on both ground axes covers the
/// whole area. This is inferred from the one area that has such a box. Its
/// scale is near 1000 and it holds every spot of that area.
const WHOLE_AREA_SCALE: f32 = 100.0;

/// What a cover instance is for (`cvrType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverKind {
    /// A spot the area's tools generated.
    Automatic,
    /// A spot a designer placed by hand.
    Manual,
    /// A box in which no spot counts.
    Exclusion,
}

/// A cover instance's own values, as the room file stores them: lengths in
/// area units of 10 m, angles in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverNode {
    pub id: u64,
    pub kind: CoverKind,
    pub position: [f32; 3],
    /// (pitch, yaw, roll).
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// A point on the edge, in the instance's own frame. Its y is the height
    /// of the edge above the spot.
    pub edge_point: [f32; 3],
    /// The full width of the edge, centred on the spot.
    pub edge_length: f32,
}

/// A place to take cover, in the simulation's units and axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoverSpot {
    /// Centimetres. The third number is the height.
    pub position: [i32; 3],
    /// The direction of the protected front in degrees, `0..360`.
    pub facing_deg: i32,
    /// Half the width of the edge. It is 0 for a spot with no width.
    pub half_length_cm: i32,
    /// The height of the edge above the spot. A few spots have an edge below
    /// them, and theirs is negative.
    pub height_cm: i32,
}

/// `value` in units of `scale`, rounded to the nearest whole number.
fn whole(value: f32, scale: f64) -> i32 {
    (f64::from(value) * scale).round() as i32
}

impl CoverNode {
    /// The cover values of an instance of the cover point asset. `None` when
    /// the instance has no position or no known kind, or when one of its
    /// values is not a finite number.
    pub fn read(inst: &Instance) -> Option<Self> {
        let (mut kind, mut position) = (None, None);
        let mut rotation = [0.0; 3];
        let mut scale = [1.0; 3];
        let mut edge_point = [0.0; 3];
        let mut edge_length = 0.0;
        for (id, value) in &inst.props {
            match (*id, value) {
                (COVER_TYPE, Prop::Group(1)) => kind = Some(CoverKind::Automatic),
                (COVER_TYPE, Prop::Group(2)) => kind = Some(CoverKind::Manual),
                (COVER_TYPE, Prop::Group(3)) => kind = Some(CoverKind::Exclusion),
                (POSITION, Prop::Vec3(v)) => position = Some(*v),
                (ROTATION, Prop::Vec3(v)) => rotation = *v,
                (SCALE, Prop::Vec3(v)) => scale = *v,
                (COVER_EDGE_POINT, Prop::Vec3(v)) => edge_point = *v,
                (COVER_EDGE_LENGTH, Prop::Word(bytes)) => edge_length = f32::from_le_bytes(*bytes),
                _ => {}
            }
        }
        let node = Self {
            id: inst.id,
            kind: kind?,
            position: position?,
            rotation,
            scale,
            edge_point,
            edge_length,
        };
        let finite = [node.position, rotation, scale, edge_point]
            .iter()
            .flatten()
            .all(|v| v.is_finite())
            && edge_length.is_finite();
        finite.then_some(node)
    }

    /// The spot in the simulation's units. `None` for an exclusion, which is
    /// never a spot. The protected front is the instance's own -z.
    pub fn spot(&self) -> Option<CoverSpot> {
        if self.kind == CoverKind::Exclusion {
            return None;
        }
        let [x, y, z] = self.position;
        Some(CoverSpot {
            position: [
                whole(x, CM_PER_UNIT),
                whole(z, -CM_PER_UNIT),
                whole(y, CM_PER_UNIT),
            ],
            facing_deg: whole(self.rotation[1], -1.0).rem_euclid(360),
            half_length_cm: whole(self.edge_length, CM_PER_UNIT / 2.0),
            height_cm: whole(self.edge_point[1], CM_PER_UNIT),
        })
    }

    /// Whether this exclusion is so large that the area has no cover at all.
    /// Whether SWTOR itself turns cover off there is not known.
    fn covers_area(&self) -> bool {
        self.scale[0].abs() > WHOLE_AREA_SCALE && self.scale[2].abs() > WHOLE_AREA_SCALE
    }

    /// Whether `point`, in area units, is inside this exclusion's box. The
    /// box is centred on the instance and turns with its yaw.
    fn holds(&self, point: [f32; 3]) -> bool {
        let [dx, dy, dz]: [f64; 3] =
            std::array::from_fn(|k| f64::from(point[k]) - f64::from(self.position[k]));
        // The offset in the box's own frame, so the yaw is undone.
        let (sin, cos) = f64::from(self.rotation[1]).to_radians().sin_cos();
        let local = [dx * cos - dz * sin, dy, dx * sin + dz * cos];
        local
            .iter()
            .zip(self.scale)
            .all(|(d, scale)| d.abs() <= EXCLUSION_HALF_EXTENT * f64::from(scale.abs()))
    }
}

/// Every cover instance of the area whose values can be used, in file order.
/// Rooms that could not be read are left out.
pub fn cover_nodes(parsed: &ParsedArea) -> Vec<CoverNode> {
    let assets: HashSet<u64> = parsed
        .area
        .assets
        .iter()
        .filter(|(_, path)| {
            path.replace('/', "\\")
                .to_ascii_lowercase()
                .ends_with(COVER_ASSET)
        })
        .map(|(id, _)| *id)
        .collect();
    if assets.is_empty() {
        return Vec::new();
    }
    parsed
        .rooms
        .iter()
        .filter_map(|(_, room)| room.as_ref()?.as_ref().ok())
        .flatten()
        .filter(|inst| assets.contains(&inst.asset))
        .filter_map(CoverNode::read)
        .collect()
}

/// The spots left once the exclusions among `nodes` are applied. Exact
/// duplicates are dropped. The list is sorted, so a spot has the same index
/// each time the same area loads.
pub fn spots_of(nodes: &[CoverNode]) -> Vec<CoverSpot> {
    let exclusions: Vec<&CoverNode> = nodes
        .iter()
        .filter(|n| n.kind == CoverKind::Exclusion)
        .collect();
    if exclusions.iter().any(|e| e.covers_area()) {
        return Vec::new();
    }
    let mut spots: Vec<CoverSpot> = nodes
        .iter()
        .filter(|n| !exclusions.iter().any(|e| e.holds(n.position)))
        .filter_map(CoverNode::spot)
        .collect();
    spots.sort_unstable();
    spots.dedup();
    spots
}

/// The area's cover spots, in a stable order.
pub fn cover_spots(parsed: &ParsedArea) -> Vec<CoverSpot> {
    spots_of(&cover_nodes(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::Area;

    fn instance(kind: u32, position: [f32; 3], yaw: f32, length: f32) -> Instance {
        Instance {
            id: 1,
            asset: 7,
            props: vec![
                (POSITION, Prop::Vec3(position)),
                (SCALE, Prop::Vec3([1.0; 3])),
                (ROTATION, Prop::Vec3([0.0, yaw, 0.0])),
                (COVER_EDGE_LENGTH, Prop::Word(length.to_le_bytes())),
                (COVER_EDGE_POINT, Prop::Vec3([0.0, 0.1, -0.065])),
                (COVER_TYPE, Prop::Group(kind)),
            ],
        }
    }

    fn node(kind: u32, position: [f32; 3], yaw: f32) -> CoverNode {
        CoverNode::read(&instance(kind, position, yaw, 0.1)).expect("a cover node")
    }

    /// The first cover instance `cover_points` prints for Tython.
    fn tython_instance() -> Instance {
        Instance {
            id: 0x4000_003d_fe01_2381,
            asset: 0x4000_0013_6330_3684,
            props: vec![
                (POSITION, Prop::Vec3([-5.703_068_3, 6.616_842_3, 74.687_94])),
                (SCALE, Prop::Vec3([1.0; 3])),
                (ROTATION, Prop::Vec3([0.0, -66.801_26, 0.0])),
                (COVER_EDGE_LENGTH, Prop::Word(0.0497f32.to_le_bytes())),
                (
                    COVER_EDGE_POINT,
                    Prop::Vec3([0.024_224_762, 0.093_657_5, -0.064_996_73]),
                ),
                (COVER_TYPE, Prop::Group(1)),
            ],
        }
    }

    fn area_of(path: &str, instances: Vec<Instance>) -> ParsedArea {
        ParsedArea {
            area_id: "1".into(),
            area_bytes: vec![],
            area: Area {
                rooms: vec!["room".into(), "missing".into(), "broken".into()],
                assets: vec![
                    (7, path.into()),
                    (8, "\\engine\\cover\\cover_top.gr2".into()),
                ],
                paths: vec![],
                name: "test".into(),
                id: 1,
            },
            rooms: vec![
                ("room".into(), Some(Ok(instances))),
                ("missing".into(), None),
                ("broken".into(), Some(Err("unreadable".into()))),
            ],
            room_schemes: vec![None, None, None],
        }
    }

    #[test]
    fn a_real_tython_instance_converts() {
        let node = CoverNode::read(&tython_instance()).unwrap();
        assert_eq!(node.kind, CoverKind::Automatic);
        assert_eq!(
            node.spot(),
            Some(CoverSpot {
                position: [-5703, -74688, 6617],
                facing_deg: 67,
                half_length_cm: 25,
                height_cm: 94,
            })
        );
    }

    #[test]
    fn facing_is_the_way_the_instances_minus_z_points() {
        // The simulation faces 0 along +y, which is -z here, and 90 along +x.
        for (yaw, facing) in [
            (0.0, 0),
            (-90.0, 90),
            (90.0, 270),
            (180.0, 180),
            (-225.0, 225),
            (360.0, 0),
            (0.4, 0),
        ] {
            let spot = node(1, [0.0; 3], yaw).spot().unwrap();
            assert_eq!(spot.facing_deg, facing, "yaw {yaw}");
            let front = crate::spawners::placement_turn([0.0, yaw, 0.0])
                .rotate(fmt_swtor::math::V3::new(0.0, 0.0, -1.0))
                .to_array();
            let turn = f64::from(facing).to_radians();
            assert!((f64::from(front[0]) - turn.sin()).abs() < 0.01, "yaw {yaw}");
            assert!(
                (f64::from(-front[2]) - turn.cos()).abs() < 0.01,
                "yaw {yaw}"
            );
        }
    }

    #[test]
    fn an_exclusion_removes_the_spots_in_its_box_and_is_no_spot() {
        let nodes = [
            node(3, [5.0, 0.0, 5.0], 0.0),
            node(1, [5.09, 0.0, 5.0], 0.0),
            node(2, [5.0, 0.05, 5.09], 0.0),
            node(1, [5.11, 0.0, 5.0], 0.0),
            node(1, [5.0, 0.2, 5.0], 0.0),
        ];
        assert_eq!(nodes[0].spot(), None);
        let left: Vec<[i32; 3]> = spots_of(&nodes).iter().map(|s| s.position).collect();
        assert_eq!(left, [[5000, -5000, 200], [5110, -5000, 0]]);
    }

    #[test]
    fn an_exclusion_turns_and_grows_with_its_instance() {
        let mut long = node(3, [0.0; 3], 30.0);
        long.scale = [10.0, 1.0, 1.0];
        // The box's long side, x, turned by the same rule as the instance.
        let along = |yaw: f32| {
            crate::spawners::placement_turn([0.0, yaw, 0.0])
                .rotate(fmt_swtor::math::V3::new(0.9, 0.0, 0.0))
                .to_array()
        };
        assert!(long.holds(along(30.0)));
        assert!(!long.holds(along(-30.0)));
        assert!(!long.holds(along(120.0)));
    }

    #[test]
    fn an_area_wide_exclusion_leaves_no_spots() {
        let mut wide = node(3, [0.0; 3], 0.0);
        wide.scale = [999.99, 247.48, 999.99];
        let far = node(1, [5000.0, 0.0, 0.0], 0.0);
        assert!(spots_of(&[far, wide]).is_empty());
        // A box that is long on one ground axis only is an ordinary box.
        wide.scale = [999.99, 1.0, 1.0];
        assert_eq!(spots_of(&[far, wide]).len(), 1);
    }

    #[test]
    fn spots_with_no_width_stay() {
        for kind in [1, 2] {
            let read = CoverNode::read(&instance(kind, [1.0, 2.0, 3.0], 0.0, 0.0)).unwrap();
            let spots = spots_of(&[read]);
            assert_eq!(spots.len(), 1);
            assert_eq!(spots[0].half_length_cm, 0);
        }
    }

    #[test]
    fn values_that_are_not_finite_are_left_out() {
        assert!(CoverNode::read(&instance(1, [f32::NAN, 0.0, 0.0], 0.0, 0.1)).is_none());
        assert!(CoverNode::read(&instance(1, [0.0; 3], f32::INFINITY, 0.1)).is_none());
        assert!(CoverNode::read(&instance(1, [0.0; 3], 0.0, f32::NAN)).is_none());
        // A kind the game does not have is left out too.
        assert!(CoverNode::read(&instance(4, [0.0; 3], 0.0, 0.1)).is_none());
    }

    #[test]
    fn the_order_does_not_depend_on_the_file_and_duplicates_go() {
        let mut nodes = vec![
            node(1, [3.0, 0.0, 0.0], 0.0),
            node(1, [1.0, 0.0, 0.0], 90.0),
            node(1, [1.0, 0.0, 0.0], 0.0),
            node(1, [3.0, 0.0, 0.0], 0.0),
        ];
        let forward = spots_of(&nodes);
        nodes.reverse();
        assert_eq!(forward, spots_of(&nodes));
        // Two spots in one place that face different ways are both kept.
        assert_eq!(forward.len(), 3);
    }

    #[test]
    fn only_the_cover_point_asset_counts_whatever_its_case() {
        let mut other = instance(1, [2.0, 0.0, 0.0], 0.0, 0.1);
        other.asset = 8;
        let instances = vec![instance(1, [1.0, 0.0, 0.0], 0.0, 0.1), other];
        let parsed = area_of("\\Engine\\Cover_Point.CVR", instances.clone());
        assert_eq!(cover_spots(&parsed).len(), 1);
        let parsed = area_of("\\engine\\cover\\cover_dirty_region.cdr", instances);
        assert!(cover_spots(&parsed).is_empty());
    }

    #[test]
    fn tython_gives_its_cover_spots() -> Result<(), String> {
        let Some(root) = tor_vfs::Install::find() else {
            return Ok(());
        };
        let install = tor_vfs::Install::open(&root).map_err(|error| error.to_string())?;
        let parsed = ParsedArea::read(&install, "4611686019869492753")?;
        let nodes = cover_nodes(&parsed);
        // Tython places 10,058 instances. About 2,700 of them are exact
        // copies of another, which leaves about 7,300 spots. The bounds
        // leave room for a game update.
        assert!((9_000..=11_000).contains(&nodes.len()), "{}", nodes.len());
        let spots = spots_of(&nodes);
        assert!((6_500..=8_500).contains(&spots.len()), "{}", spots.len());
        assert!(spots.is_sorted());
        assert!(spots.iter().all(|s| (0..360).contains(&s.facing_deg)));
        assert!(spots.iter().all(|s| s.half_length_cm >= 0));
        assert!(spots.iter().any(|s| s.position == [-5703, -74688, 6617]
            && s.facing_deg == 67
            && s.height_cm == 94));
        assert_eq!(
            spots,
            cover_spots(&ParsedArea::read(&install, "4611686019869492753")?)
        );
        Ok(())
    }
}
