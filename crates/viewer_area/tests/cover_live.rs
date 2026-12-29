//! Natural cover on a real area, from its files to the simulation's answers.
//!
//! It reads Tython's cover spots and its real collision, sends a character to
//! a sample of the spots with the simulation's own cover order, and asks the
//! simulation who can see and hit whom.

use fmt_swtor::math::V3;
use play::{AbilityId, EntityId, Intent};
use sim::{AbilityDef, CoverOrder, CoverPoint, SightHook, Unit, World};
use std::sync::Arc;
use swtor_world::areas::Placed;
use swtor_world::collision::Collision;

const TYTHON: &str = "4611686019869492753";
const ME: EntityId = EntityId(1);
const FOE: EntityId = EntityId(2);
const SHOT: AbilityId = AbilityId(10);

/// The area's walking collision, with the terrain.
fn collision(install: &tor_vfs::Install) -> Collision {
    let (_, placed, _) =
        swtor_story::placeables::area_models_with_placeables(install, TYTHON).expect("area");
    let mut passable = std::collections::HashSet::new();
    for name in placed.iter().flat_map(|p| &p.model.materials) {
        if swtor_world::materials::flags(install, name).is_some_and(|f| !f.collides) {
            passable.insert(name.clone());
        }
    }
    let walls: Vec<&Placed> = placed
        .iter()
        .filter(|p| swtor_story::placeables::blocks_walking(p))
        .filter(|p| {
            !swtor_world::areas::design_helper(&p.path) && !swtor_world::areas::fade_portal(&p.path)
        })
        .collect();
    let mut c = Collision::from_placed_refs_skipping(&walls, &passable);
    if let Ok((_, tiles, _)) = swtor_world::terrain::area_tiles(install, TYTHON) {
        c.add_terrain_tiles(&tiles);
    }
    c
}

/// `cm` centimetres from `from` in the direction `deg`.
fn off(from: [i32; 3], deg: i32, cm: f32) -> [i32; 3] {
    let (s, c) = (deg as f32).to_radians().sin_cos();
    [
        from[0] + (s * cm).round() as i32,
        from[1] + (c * cm).round() as i32,
        from[2],
    ]
}

#[test]
#[ignore = "needs the SWTOR install"]
fn tythons_cover_spots_hide_and_protect() {
    let root = tor_vfs::Install::find().expect("install");
    let install = tor_vfs::Install::open(&root).expect("open");
    let parsed = swtor_world::areas::ParsedArea::read(&install, TYTHON).expect("parsed");
    let spots: Vec<CoverPoint> = swtor_world::cover::cover_spots(&parsed)
        .into_iter()
        .map(|s| CoverPoint {
            position: s.position,
            facing_deg: s.facing_deg,
            half_length_cm: s.half_length_cm,
            height_cm: s.height_cm,
        })
        .collect();
    let walls = Arc::new(collision(&install));

    let (mut tried, mut reached, mut open, mut hidden, mut shoots) = (0, 0, 0, 0, 0);
    for index in (0..spots.len()).step_by(spots.len() / 200) {
        let spot = spots[index];
        let mut w = World::default();
        w.abilities.push(AbilityDef::instant(SHOT, 100, 3_000));
        w.abilities[0].flags.requires_line_of_sight = true;
        let mut me = Unit::new(
            ME,
            1_000,
            off(spot.position, spot.facing_deg + 180, 300.0),
            false,
        );
        (me.can_take_cover, me.ranged_style) = (true, true);
        w.units.push(me);
        // Ten metres in front of the spot.
        let front = off(spot.position, spot.facing_deg, 1_000.0);
        w.units.push(Unit::new(FOE, 1_000, front, true));
        let area = walls.clone();
        w.sight = Some(SightHook::new(move |a: [i32; 3], b: [i32; 3]| {
            let eye = |p: [i32; 3]| {
                let v = viewer::to_bevy(p);
                V3::new(v.x, v.y + 1.5, v.z)
            };
            area.segment_blocked(eye(a), eye(b))
        }));
        w.set_cover_points(spots.clone());
        tried += 1;
        if !w.can_reach_cover(ME, index) {
            continue;
        }
        reached += 1;
        w.step(&[(ME, Intent::Cover(CoverOrder::Take(index)))]);
        while w.unit(ME).unwrap().leaping.is_some() {
            w.step(&[]);
        }
        let me = w.unit(ME).unwrap();
        assert!(me.in_cover && me.cover_point == Some(index));
        assert_eq!(me.position, sim::cover_place(&spot, me.position));
        assert_eq!(me.cover_facing_deg, Some(spot.facing_deg));
        assert!(
            w.cover_protects_against(FOE, ME, false),
            "its front protects"
        );
        let sees = |w: &World, who, whom| w.check(who, SHOT, Some(whom)).is_ok();
        // How it would be if the character stood there.
        let mut standing = w.clone();
        standing.units[0].in_cover = false;
        assert_eq!(
            sees(&w, ME, FOE),
            sees(&standing, ME, FOE),
            "spot {index}: cover never changes the character's own view"
        );
        if sees(&standing, FOE, ME) {
            open += 1;
            hidden += usize::from(!sees(&w, FOE, ME));
            shoots += usize::from(sees(&w, ME, FOE));
        }
        // From behind there is no protection.
        w.units[1].position = off(spot.position, spot.facing_deg + 180, 1_000.0);
        assert!(!w.cover_protects_against(FOE, ME, false));
    }
    println!(
        "{tried} spots tried, {reached} in reach from 3 m behind, {open} open to an enemy at \
         10 m while standing, of which {hidden} hide a crouched character and {shoots} let the \
         character shoot back"
    );
    assert!(reached * 3 > tried);
    assert!(hidden * 3 > open);
    // The area's collision can answer differently for the two directions of
    // one line, so a few may differ.
    assert!(shoots * 10 >= open * 9);
}
