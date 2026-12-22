//! An area's maps as the minimap uses them: its map pages, each page's
//! texture and where it lies in the world, and the trigger volumes that say
//! which page the player is on. No window: the viewer draws from this, and a
//! test or a tool can ask it the same questions.
//!
//! Established from the game's files (the Jedi Knight's ship is the check):
//!
//! - **Pages** are the list `mapDataContainerMapDataList` in the game object
//!   `world.areas.<area id>.mapdata`. Each page names itself (`mapName`) and
//!   gives `mapPageMinCoord` / `mapPageMaxCoord`, in game units (10 m).
//! - **Textures** are `/resources/world/areas/<area id>/<mapName>_r.dds`. A
//!   texture covers its page's min to max coordinates: u follows +x and v
//!   follows +z (the area's own axes). Drawing the ship's floors over both of
//!   its deck maps lines them up to within a metre.
//! - **Triggers** decide the page. A room places `\engine\trigger.trg`
//!   instances whose instance name is a page's `mapName`. Each is a box: its
//!   full width, depth and height (game units) are the room properties
//!   `0xd9ddf326` (x), `0x1b205d23` (z) and `0x16b4f247` (y), centred on the
//!   instance's position and turned by its rotation. The ship's two decks
//!   overlap in height, so only the boxes tell them apart.
//! - **Box names** need not be page names. Each page lists the boxes that
//!   show it by name hash (FNV-1a of the upper-case name): Tython's
//!   `map_int_jedi_temple_fl01` boxes show `map_int_jedi_temple_floor01`, and
//!   one box the size of the planet, `map_tython_overworld`, shows
//!   `map_overworld`. A page also names its parent; the top page has none.
//! - **Minimap tiles** are separate from the page texture, and much sharper.
//!   A page's `mapPageMiniMinCoord` / `mapPageMiniMaxCoord` (game units)
//!   give a rectangle that the files
//!   `/resources/world/areas/<area id>/minimaps/<mapName>_<x>_<z>_r.dds`
//!   cover in an even grid: `<x>` (two digits from `00`) counts tiles along
//!   +x and `<z>` along +z from the rectangle's minimum corner. Each tile is
//!   256 by 256 pixels, its u following +x and its v following +z, as on the
//!   page texture. On Tython the overworld rectangle is 160 by 288 units
//!   under 5 by 9 tiles (32 units, 1.25 m a pixel), and interiors use 16
//!   units a tile (0.625 m a pixel); the page textures there are 2.6 m a
//!   pixel and coarser. Brightness correlation between the tiles and the page
//!   texture over the same ground picks this layout out of every flip and
//!   order (`minimap_tiles_probe --orient`). A page flagged
//!   `mapUseParentMinimaps` draws its parent's tiles.

use fmt_swtor::area::{Prop, read_area, read_room};
use fmt_swtor::gom::known::{WorldAreaMeta, map_name_hash};
use fmt_swtor::math::{Quat, V3};

use crate::spawners::{GR2_TO_METRES, placement_turn};

/// A room property: the instance's name.
const INSTANCE_NAME: u32 = 0x3980_1eba;
/// Trigger box extents, full sizes in game units.
const TRIGGER_WIDTH_X: u32 = 0xd9dd_f326;
const TRIGGER_DEPTH_Z: u32 = 0x1b20_5d23;
const TRIGGER_HEIGHT_Y: u32 = 0x16b4_f247;

/// One map page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The page's own name, as `mapName` holds it.
    pub name: String,
    /// The map tags it answers to, lower case: the tags map notes name to
    /// show on it.
    pub tags: Vec<String>,
    /// Where its texture lies, in metres (x, z).
    pub min_xz: [f32; 2],
    pub max_xz: [f32; 2],
    /// The texture's path in the archives.
    pub texture: String,
    /// The name hashes of the trigger boxes that show this page.
    pub trigger_names: Vec<u64>,
    /// Whether another page holds this one (an interior); the top page,
    /// the overworld, has no parent.
    pub has_parent: bool,
    /// The id of the parent page that holds this one (`MAP_PAGE_PARENT`),
    /// `None` on the area's top page.
    pub parent: Option<u64>,
    /// The name the map shows for it (`str.sys.worldmap`): "Tython" for the
    /// overworld, "Masters' Retreat" for an interior. Line breaks the table
    /// writes as `<br>` are joined with " - ".
    pub display_name: Option<String>,
    /// The page's minimap tiles, when the install has them.
    pub mini: Option<MiniTiles>,
}

/// A page's minimap tiles: an even grid over the page's minimap rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct MiniTiles {
    /// The tiles' path up to the grid numbers:
    /// `/resources/world/areas/<area id>/minimaps/<mapName>`.
    pub stem: String,
    /// The rectangle the grid covers, in metres (x, z).
    pub min_xz: [f32; 2],
    pub max_xz: [f32; 2],
    /// Tiles along x and along z.
    pub columns: u32,
    pub rows: u32,
}

impl MiniTiles {
    /// The tile at column `x` and row `z`.
    pub fn path(&self, x: u32, z: u32) -> String {
        format!("{}_{x:02}_{z:02}_r.dds", self.stem)
    }

    /// One tile's size in metres (x, z).
    pub fn tile_size(&self) -> [f32; 2] {
        [
            (self.max_xz[0] - self.min_xz[0]) / self.columns.max(1) as f32,
            (self.max_xz[1] - self.min_xz[1]) / self.rows.max(1) as f32,
        ]
    }

    /// Finds the grid the install holds for page `name` of `area_id` over
    /// the rectangle `min..max` (game units). `None` when no tile exists or
    /// the rectangle is empty.
    pub fn find(
        install: &tor_vfs::Install,
        area_id: u64,
        name: &str,
        min: [f32; 3],
        max: [f32; 3],
    ) -> Option<MiniTiles> {
        if max[0] - min[0] < 1e-3 || max[2] - min[2] < 1e-3 {
            return None;
        }
        let stem = format!(
            "/resources/world/areas/{area_id}/minimaps/{}",
            name.to_ascii_lowercase()
        );
        let mut tiles = MiniTiles {
            stem,
            min_xz: [min[0] * GR2_TO_METRES, min[2] * GR2_TO_METRES],
            max_xz: [max[0] * GR2_TO_METRES, max[2] * GR2_TO_METRES],
            columns: 0,
            rows: 0,
        };
        // The numbers have two digits. A column or row with no tile past the
        // last one found ends the search, as the grid has no gaps that wide.
        use std::fmt::Write as _;
        let mut scratch = String::with_capacity(tiles.stem.len() + 16);
        for x in 0..100u32 {
            let mut any = false;
            let mut col_rows = 0u32;
            for z in 0..100u32 {
                scratch.clear();
                let _ = write!(scratch, "{}_{x:02}_{z:02}_r.dds", tiles.stem);
                if install.locate(&scratch).is_some() {
                    any = true;
                    tiles.columns = tiles.columns.max(x + 1);
                    tiles.rows = tiles.rows.max(z + 1);
                    col_rows = z + 1;
                } else if z >= col_rows.max(tiles.rows) + 2 {
                    break;
                }
            }
            if !any && x >= tiles.columns + 2 {
                break;
            }
        }
        (tiles.columns > 0).then_some(tiles)
    }
}

/// The `str.sys.worldmap` table (English), by entry id.
pub fn page_names(install: &tor_vfs::Install) -> std::collections::HashMap<u64, String> {
    let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path("en-us", "sys.worldmap")) else {
        return Default::default();
    };
    fmt_swtor::stb::read(&bytes)
        .map(|entries| {
            entries
                .into_iter()
                .filter(|e| !e.text.trim().is_empty())
                .map(|e| (e.id, page_name_text(e.text)))
                .collect()
        })
        .unwrap_or_default()
}

/// A page name as the map shows it on one line.
pub fn page_name_text(raw: &str) -> String {
    raw.split("<br>")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" - ")
}

impl Page {
    /// The page's own id, as missions' tasks name it: FNV-1a (64-bit) of
    /// its name in upper case.
    pub fn id(&self) -> u64 {
        self.name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b.to_ascii_uppercase())).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Where `p` (metres) falls on the texture, from 0 to 1 each way.
    pub fn uv(&self, x: f32, z: f32) -> (f32, f32) {
        (
            (x - self.min_xz[0]) / (self.max_xz[0] - self.min_xz[0]).max(1e-3),
            (z - self.min_xz[1]) / (self.max_xz[1] - self.min_xz[1]).max(1e-3),
        )
    }

    fn area(&self) -> f32 {
        (self.max_xz[0] - self.min_xz[0]) * (self.max_xz[1] - self.min_xz[1])
    }

    fn contains_xz(&self, x: f32, z: f32) -> bool {
        (self.min_xz[0]..=self.max_xz[0]).contains(&x)
            && (self.min_xz[1]..=self.max_xz[1]).contains(&z)
    }
}

/// One trigger volume: a turned box, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    /// Index into [`AreaMaps::pages`].
    pub page: usize,
    pub centre: V3,
    /// Half its width, height and depth.
    pub half: V3,
    pub turn: Quat,
}

impl Trigger {
    pub fn contains(&self, p: V3) -> bool {
        let local = self.turn.inverse().rotate(p - self.centre);
        local.x.abs() <= self.half.x && local.y.abs() <= self.half.y && local.z.abs() <= self.half.z
    }

    fn volume(&self) -> f32 {
        self.half.x * self.half.y * self.half.z
    }
}

/// An area's map pages and the triggers that choose between them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AreaMaps {
    pub pages: Vec<Page>,
    pub triggers: Vec<Trigger>,
}

impl AreaMaps {
    /// Reads an area's pages from the game objects and its triggers from its
    /// rooms. `None` when the area has no map pages.
    pub fn load(
        install: &tor_vfs::Install,
        catalog: &crate::catalog::PrototypeCatalog,
        area_id: u64,
    ) -> Option<AreaMaps> {
        let prefix = format!("world.areas.{area_id}.mapdata");
        let meta = catalog
            .records_starting_with(install, &prefix)
            .into_iter()
            .map(|(_, _, fields)| WorldAreaMeta::from_fields(&fields))
            .find(|m| !m.pages.is_empty())?;
        let names = page_names(install);
        let pages: Vec<Page> = meta
            .pages
            .iter()
            .filter_map(|p| {
                let (min, max) = (p.min_coord?, p.max_coord?);
                Some(Page {
                    name: p.map_name.clone(),
                    tags: p.tags.clone(),
                    min_xz: [min[0] * GR2_TO_METRES, min[2] * GR2_TO_METRES],
                    max_xz: [max[0] * GR2_TO_METRES, max[2] * GR2_TO_METRES],
                    texture: format!(
                        "/resources/world/areas/{area_id}/{}_r.dds",
                        p.map_name.to_ascii_lowercase()
                    ),
                    trigger_names: p.triggers.clone(),
                    has_parent: p.parent.is_some_and(|parent| Some(parent) != p.id),
                    parent: p.parent.filter(|&parent| Some(parent) != p.id),
                    display_name: p.name_string.and_then(|id| names.get(&id).cloned()),
                    mini: p.mini_min_coord.zip(p.mini_max_coord).and_then(|(lo, hi)| {
                        MiniTiles::find(install, area_id, &p.map_name, lo, hi)
                    }),
                })
            })
            .collect();
        if pages.is_empty() {
            return None;
        }
        // A page that says so draws its parent's minimap tiles.
        let mut pages = pages;
        for p in meta.pages.iter().filter(|p| p.use_parent_minimaps) {
            let parent = p.parent.and_then(|id| {
                meta.pages
                    .iter()
                    .find(|q| q.id == Some(id))
                    .and_then(|q| pages.iter().find(|pg| pg.name == q.map_name))
                    .and_then(|pg| pg.mini.clone())
            });
            if let Some(mini) = parent
                && let Some(page) = pages.iter_mut().find(|pg| pg.name == p.map_name)
            {
                page.mini = Some(mini);
            }
        }
        let triggers = read_triggers(install, area_id, &pages);
        Some(AreaMaps { pages, triggers })
    }

    /// The index of the page whose [`Page::id`] is `id`.
    pub fn page_index_by_id(&self, id: u64) -> Option<usize> {
        self.pages.iter().position(|p| p.id() == id)
    }

    /// The page whose [`Page::id`] is `id`.
    pub fn page_by_id(&self, id: u64) -> Option<&Page> {
        self.pages.iter().find(|p| p.id() == id)
    }

    /// The tags and lower-cased name that notes on `page_idx` match against.
    pub fn page_tags(&self, page_idx: usize) -> Option<Vec<String>> {
        let page = self.pages.get(page_idx)?;
        let mut tags = page.tags.clone();
        tags.push(page.name.to_ascii_lowercase());
        Some(tags)
    }

    /// The next-hop page id along the parent tree from `from_page_idx` toward
    /// `to_page_id`. Returns `None` when already on `to_page_id`, when
    /// `to_page_id` is not in this area, or when no parent link leads out.
    pub fn next_hop(&self, from_page_idx: usize, to_page_id: u64) -> Option<u64> {
        let from = self.pages.get(from_page_idx)?;
        let from_id = from.id();
        if from_id == to_page_id {
            return None;
        }
        self.page_by_id(to_page_id)?;
        // Walk up from the destination toward the root; if `from_id` lies on
        // that chain, the hop is the child directly below `from_id`.
        let mut cur_id = to_page_id;
        for _ in 0..self.pages.len() {
            let Some(cur) = self.page_by_id(cur_id) else {
                break;
            };
            let Some(parent_id) = cur.parent else {
                break;
            };
            if parent_id == from_id {
                return Some(cur_id);
            }
            cur_id = parent_id;
        }
        // Otherwise the destination is outside `from_id`'s subtree (a parent
        // or sibling branch), so the first step out is `from.parent`.
        from.parent
    }

    /// The page for a point (metres). The smallest trigger box holding the
    /// point wins. Between boxes the page stays what it was (`current`), as a
    /// trigger only changes the map when it is entered. With no box at all,
    /// a top page (one no other page holds) whose texture covers the point,
    /// else the smallest page covering it, else the first. Interiors are
    /// small and overlap the overworld, so the smallest page alone picked a
    /// cave's map outdoors.
    pub fn page_at(&self, p: V3, current: Option<usize>) -> Option<usize> {
        if self.pages.is_empty() {
            return None;
        }
        let inside = self
            .triggers
            .iter()
            .filter(|t| t.contains(p))
            .min_by(|a, b| a.volume().total_cmp(&b.volume()));
        if let Some(t) = inside {
            return Some(t.page);
        }
        if let Some(c) = current.filter(|c| *c < self.pages.len()) {
            return Some(c);
        }
        let covering = || {
            self.pages
                .iter()
                .enumerate()
                .filter(|(_, pg)| pg.contains_xz(p.x, p.z))
        };
        covering()
            .filter(|(_, pg)| !pg.has_parent)
            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .or_else(|| covering().min_by(|a, b| a.1.area().total_cmp(&b.1.area())))
            .map(|(i, _)| i)
            .or(Some(0))
    }
}

/// Every trigger box in the area's rooms that names one of `pages`.
fn read_triggers(install: &tor_vfs::Install, area_id: u64, pages: &[Page]) -> Vec<Trigger> {
    let dir = format!("/resources/world/areas/{area_id}");
    let Some(Ok(bytes)) = install.read(&format!("{dir}/area.dat")) else {
        return vec![];
    };
    let Ok(area) = read_area(&bytes) else {
        return vec![];
    };
    let mut out = vec![];
    for room in &area.rooms {
        let Some(Ok(bytes)) = install.read(&format!("{dir}/{room}.dat")) else {
            continue;
        };
        let Ok(instances) = read_room(&bytes) else {
            continue;
        };
        for inst in &instances {
            let is_trigger = area
                .asset(inst.asset)
                .is_some_and(|a| a.to_ascii_lowercase().ends_with("trigger.trg"));
            if !is_trigger {
                continue;
            }
            let name = inst.props.iter().find_map(|(p, v)| match v {
                Prop::Str(s) if *p == INSTANCE_NAME => Some(s.as_str()),
                _ => None,
            });
            // The page that lists the box's name hash, else the page of
            // the same name.
            let Some(page) = name.and_then(|n| {
                let hash = map_name_hash(n);
                pages
                    .iter()
                    .position(|pg| pg.trigger_names.contains(&hash))
                    .or_else(|| pages.iter().position(|pg| pg.name.eq_ignore_ascii_case(n)))
            }) else {
                continue;
            };
            let float = |id: u32| {
                inst.props.iter().find_map(|(p, v)| match v {
                    Prop::Word(w) if *p == id => Some(f32::from_le_bytes(*w)),
                    _ => None,
                })
            };
            let (Some(w), Some(d), Some(h), Some(at)) = (
                float(TRIGGER_WIDTH_X),
                float(TRIGGER_DEPTH_Z),
                float(TRIGGER_HEIGHT_Y),
                inst.position(),
            ) else {
                continue;
            };
            out.push(Trigger {
                page,
                centre: V3::from_array(at) * GR2_TO_METRES,
                half: V3::new(w, h, d) * (GR2_TO_METRES * 0.5),
                turn: placement_turn(inst.rotation().unwrap_or([0.0; 3])),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(name: &str, min: [f32; 2], max: [f32; 2]) -> Page {
        Page {
            name: name.into(),
            tags: vec![],
            min_xz: min,
            max_xz: max,
            texture: String::new(),
            trigger_names: vec![],
            has_parent: name != "world",
            parent: None,
            display_name: None,
            mini: None,
        }
    }

    #[test]
    fn minimap_tiles_split_their_rectangle_evenly() {
        // Tython's overworld: 160 by 288 game units under 5 by 9 tiles.
        let tiles = MiniTiles {
            stem: "/resources/world/areas/4611686019869492753/minimaps/map_overworld".into(),
            min_xz: [-1051.144, -1618.568],
            max_xz: [548.856, 1261.432],
            columns: 5,
            rows: 9,
        };
        let [w, d] = tiles.tile_size();
        assert!((w - 320.0).abs() < 1e-2 && (d - 320.0).abs() < 1e-2);
        assert_eq!(
            tiles.path(4, 8),
            "/resources/world/areas/4611686019869492753/minimaps/map_overworld_04_08_r.dds"
        );
    }

    #[test]
    fn page_names_join_their_lines() {
        assert_eq!(page_name_text("Tython"), "Tython");
        assert_eq!(
            page_name_text("Jedi Temple<br>Level 2"),
            "Jedi Temple - Level 2"
        );
    }

    fn maps() -> AreaMaps {
        AreaMaps {
            pages: vec![
                page("world", [-100.0, -100.0], [100.0, 100.0]),
                page("upper", [-40.0, -50.0], [40.0, 30.0]),
                page("lower", [-30.0, -5.0], [30.0, 50.0]),
            ],
            triggers: vec![
                Trigger {
                    page: 0,
                    centre: V3::new(0.0, 20.0, 0.0),
                    half: V3::new(95.0, 30.0, 120.0),
                    turn: Quat::IDENTITY,
                },
                Trigger {
                    page: 1,
                    centre: V3::new(0.0, 17.0, -20.0),
                    half: V3::new(10.0, 4.0, 15.0),
                    turn: Quat::IDENTITY,
                },
                Trigger {
                    page: 2,
                    centre: V3::new(0.0, 10.0, 20.0),
                    half: V3::new(10.0, 3.0, 15.0),
                    turn: Quat::IDENTITY,
                },
                // A stair box pitched along its slope.
                Trigger {
                    page: 2,
                    centre: V3::new(30.0, 13.0, 0.0),
                    half: V3::new(2.0, 2.0, 5.0),
                    turn: placement_turn([-29.0, 0.0, 0.0]),
                },
            ],
        }
    }

    #[test]
    fn the_smallest_box_holding_the_point_picks_the_page() {
        let m = maps();
        assert_eq!(m.page_at(V3::new(0.0, 15.0, -20.0), None), Some(1));
        assert_eq!(m.page_at(V3::new(0.0, 9.0, 20.0), None), Some(2));
        // Inside only the ship-wide box: the world page.
        assert_eq!(m.page_at(V3::new(60.0, 10.0, 60.0), None), Some(0));
    }

    #[test]
    fn between_boxes_the_page_stays() {
        let mut m = maps();
        m.triggers.remove(0);
        assert_eq!(m.page_at(V3::new(0.0, 15.0, 0.0), Some(2)), Some(2));
        // With nothing known, the top page covering the point.
        assert_eq!(m.page_at(V3::new(0.0, 15.0, 0.0), None), Some(0));
    }

    #[test]
    fn a_turned_box_follows_its_turn() {
        let m = maps();
        let stair = &m.triggers[3];
        // Along the pitched box's own length the point is inside; the same
        // offset straight along z, unturned, would leave it.
        let along = stair.turn.rotate(V3::new(0.0, 0.0, 4.5));
        assert!(stair.contains(stair.centre + along));
        assert!(!stair.contains(stair.centre + V3::new(0.0, 2.5, 0.0)));
    }

    #[test]
    fn outside_every_box_a_top_page_beats_a_smaller_interior() {
        let mut m = maps();
        m.triggers.clear();
        // Inside the lower deck's texture as well as the world's: with no
        // box and nothing known, the top page wins over the smaller one.
        assert_eq!(m.page_at(V3::new(0.0, 15.0, 20.0), None), Some(0));
    }

    #[test]
    fn map_names_hash_as_the_game_files_them() {
        // Ids read from Tython's `mapdata`.
        assert_eq!(map_name_hash("map_overworld"), 0xc661_dfb6_9e26_89bc);
        assert_eq!(
            map_name_hash("map_int_jedi_temple_fl01"),
            0xd239_e587_3c03_cc62
        );
    }

    #[test]
    fn a_page_maps_its_corners_to_the_texture_corners() {
        let p = page("p", [-10.0, -20.0], [30.0, 20.0]);
        assert_eq!(p.uv(-10.0, -20.0), (0.0, 0.0));
        assert_eq!(p.uv(30.0, 20.0), (1.0, 1.0));
    }

    #[test]
    fn next_hop_walks_into_nested_interiors_and_out_to_parents_or_siblings() {
        let mut world = page("map_overworld", [-100.0, -100.0], [100.0, 100.0]);
        world.has_parent = false;
        let world_id = world.id();

        let mut fl01 = page("map_temple_fl01", [-20.0, -20.0], [20.0, 20.0]);
        fl01.parent = Some(world_id);
        let fl01_id = fl01.id();

        let mut fl02 = page("map_temple_fl02", [-20.0, -20.0], [20.0, 20.0]);
        fl02.parent = Some(fl01_id);
        let fl02_id = fl02.id();

        let mut cave = page("map_cave", [-20.0, -20.0], [20.0, 20.0]);
        cave.parent = Some(world_id);
        let cave_id = cave.id();

        let area = AreaMaps {
            pages: vec![world, fl01, fl02, cave],
            triggers: vec![],
        };

        // Same page -> None, unknown page -> None.
        assert_eq!(area.next_hop(0, world_id), None);
        assert_eq!(area.next_hop(0, 0xdead_beef), None);
        // Entering a 2-level interior from overworld hops to floor 1, then floor 2.
        assert_eq!(area.next_hop(0, fl02_id), Some(fl01_id));
        assert_eq!(area.next_hop(1, fl02_id), Some(fl02_id));
        // Exiting floor 2 to overworld or to a sibling cave hops to floor 1.
        assert_eq!(area.next_hop(2, world_id), Some(fl01_id));
        assert_eq!(area.next_hop(2, cave_id), Some(fl01_id));
        // Exiting floor 1 to overworld hops to overworld.
        assert_eq!(area.next_hop(1, world_id), Some(world_id));
    }
}
