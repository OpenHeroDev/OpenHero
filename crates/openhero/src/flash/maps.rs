//! World map, minimap, and radar texture rendering for the Flash HUD.

use bevy::prelude::*;
use std::sync::Arc;

/// The active area's map pages (`swtor_world::minimap`) with each page's
/// texture decoded, in page order.
pub(crate) struct AreaMapCache {
    pub(super) maps: swtor_world::minimap::AreaMaps,
    pub(super) images: Vec<Option<flash_hud::game::Image>>,
    /// The notes the area places, with their templates' icons.
    pub(super) notes: Vec<swtor_world::map_notes::AreaNote>,
    /// The abilities the World Map's footer names (`abl.…`), with their
    /// names and icons from the install.
    pub(super) abilities: Vec<(String, flash_hud::game::Ability)>,
    /// The pages' minimap tiles ([`swtor_world::minimap::MiniTiles`]).
    pub(super) mini_tiles: MiniTileStore,
    /// The pages whose pictures for the map windows are drawn.
    pub(super) drawn: DrawnPages,
}

/// The pictures of one map page, ready for the map windows. The interface
/// takes them without a copy, because copying these 4.25 MB froze the main
/// thread.
#[derive(Clone)]
pub(super) struct PagePictures {
    /// For the small panel of the World Map ([`SMALLMAP_SIZE`]).
    pub(super) small: Arc<flash_hud::game::Image>,
    /// For the overlay map, the World Map and the taxi window
    /// ([`WORLDMAP_SIZE`]).
    pub(super) world: Arc<flash_hud::game::Image>,
}

/// The pages whose pictures are in memory. The page that was used last is at
/// the end.
#[derive(Default)]
pub(super) struct DrawnPages(std::sync::Mutex<Vec<(usize, PagePictures)>>);

/// How many pages keep their pictures, with the area's top page.
const DRAWN_PAGES: usize = 5;

/// The minimap tiles of an area's pages: each tile's file as the install
/// holds it (about 32 KB a tile), decoded when the minimap first needs it.
/// Tython's 26 pages hold about 115 tiles.
#[derive(Default)]
pub(crate) struct MiniTileStore {
    /// By page index, column and row.
    bytes: std::collections::HashMap<(usize, u32, u32), Vec<u8>>,
    /// The tiles decoded so far, cleared when it holds more than
    /// [`MINI_TILES_DECODED`].
    decoded: std::sync::Mutex<
        std::collections::HashMap<(usize, u32, u32), std::sync::Arc<flash_hud::game::Image>>,
    >,
}

/// How many decoded minimap tiles to keep (256 KB each). The minimap at its
/// widest shows parts of four to nine tiles.
const MINI_TILES_DECODED: usize = 36;

impl MiniTileStore {
    /// Reads every tile of every page in `maps`.
    pub(super) fn read(install: &tor_vfs::Install, maps: &swtor_world::minimap::AreaMaps) -> Self {
        let mut bytes = std::collections::HashMap::new();
        for (i, page) in maps.pages.iter().enumerate() {
            let Some(mini) = &page.mini else { continue };
            for x in 0..mini.columns {
                for z in 0..mini.rows {
                    if let Some(Ok(b)) = install.read(&mini.path(x, z)) {
                        bytes.insert((i, x, z), b.into_owned());
                    }
                }
            }
        }
        Self {
            bytes,
            decoded: Default::default(),
        }
    }

    fn tile(&self, page: usize, x: u32, z: u32) -> Option<std::sync::Arc<flash_hud::game::Image>> {
        let key = (page, x, z);
        let mut decoded = self.decoded.lock().ok()?;
        if let Some(t) = decoded.get(&key) {
            return Some(t.clone());
        }
        let d = fmt_swtor::dds::read(self.bytes.get(&key)?).ok()?;
        let image = std::sync::Arc::new(flash_hud::game::Image {
            width: d.width,
            height: d.height,
            rgba: d.rgba,
        });
        if decoded.len() >= MINI_TILES_DECODED {
            decoded.clear();
        }
        decoded.insert(key, image.clone());
        Some(image)
    }
}

/// The minimap tiles around one point, decoded, for [`render_minimap`].
pub(super) struct MiniWindow {
    /// The grid's minimum corner and one tile's size, in metres (x, z).
    min_xz: [f32; 2],
    tile_m: [f32; 2],
    /// Pixels along one side of a tile.
    tile_px: u32,
    /// The first column and row held, and how many of each.
    x0: i32,
    z0: i32,
    columns: i32,
    rows: i32,
    tiles: Vec<Option<std::sync::Arc<flash_hud::game::Image>>>,
}

impl MiniWindow {
    /// The texel at grid pixel (`gx`, `gz`), counted from the grid's minimum
    /// corner; `None` off the grid or on a missing tile.
    fn texel(&self, gx: i32, gz: i32) -> Option<[u8; 4]> {
        let side = self.tile_px as i32;
        let (tx, tz) = (gx.div_euclid(side), gz.div_euclid(side));
        let (cx, cz) = (tx - self.x0, tz - self.z0);
        if cx < 0 || cz < 0 || cx >= self.columns || cz >= self.rows {
            return None;
        }
        let tile = self.tiles[(cz * self.columns + cx) as usize].as_ref()?;
        let (lx, lz) = (gx.rem_euclid(side) as u32, gz.rem_euclid(side) as u32);
        if lx >= tile.width || lz >= tile.height {
            return None;
        }
        let i = ((lz * tile.width + lx) * 4) as usize;
        tile.rgba.get(i..i + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }

    /// The tiles' colour at world point (`wx`, `wz`) metres, filtered
    /// between the four nearest texels; `None` where no tile lies.
    fn sample(&self, wx: f32, wz: f32) -> Option<[u8; 4]> {
        let side = self.tile_px as f32;
        let fx = (wx - self.min_xz[0]) / self.tile_m[0] * side - 0.5;
        let fz = (wz - self.min_xz[1]) / self.tile_m[1] * side - 0.5;
        let (x0, z0) = (fx.floor() as i32, fz.floor() as i32);
        let (tx, tz) = (fx - fx.floor(), fz - fz.floor());
        let p00 = self.texel(x0, z0);
        let p10 = self.texel(x0 + 1, z0);
        let p01 = self.texel(x0, z0 + 1);
        let p11 = self.texel(x0 + 1, z0 + 1);
        match (p00, p10, p01, p11) {
            (Some(a), Some(b), Some(c), Some(d)) => {
                let mut out = [0u8; 4];
                for k in 0..4 {
                    let top = f32::from(a[k]) * (1.0 - tx) + f32::from(b[k]) * tx;
                    let bot = f32::from(c[k]) * (1.0 - tx) + f32::from(d[k]) * tx;
                    out[k] = (top * (1.0 - tz) + bot * tz).round().clamp(0.0, 255.0) as u8;
                }
                Some(out)
            }
            // At a missing tile's edge, the nearest texel.
            _ => {
                let near = (fx + 0.5).floor() as i32;
                let near_z = (fz + 0.5).floor() as i32;
                self.texel(near, near_z)
            }
        }
    }
}

/// The abilities `WorldMapAbilityUnlockContainer` lists by name: Quick
/// Travel, Fleet Pass and Priority Transport.
pub(super) const MAP_WINDOW_ABILITIES: [&str; 3] = [
    "abl.player.quick_travel_selection",
    "abl.player.quick_travel_to_fleet",
    "abl.legacy.perks.priority_transport.starship",
];

/// Each of [`MAP_WINDOW_ABILITIES`] with its name, description, icon and
/// cooldown, from its record and `str.abl`. Missing records are left out.
pub(super) fn map_window_abilities(
    install: &tor_vfs::Install,
    gom: &swtor_world::catalog::PrototypeCatalog,
) -> Vec<(String, flash_hud::game::Ability)> {
    // Read once a run: a catalog built without ability names (the map
    // loader's own, before the run's shared one is ready) cannot find them,
    // so that case indexes the abilities once, on this loader thread.
    static FOUND: std::sync::OnceLock<Vec<(String, flash_hud::game::Ability)>> =
        std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let found = read_map_window_abilities(install, gom);
            if found.len() == MAP_WINDOW_ABILITIES.len() {
                return found;
            }
            let indexed = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
            read_map_window_abilities(install, &indexed)
        })
        .clone()
}

fn read_map_window_abilities(
    install: &tor_vfs::Install,
    gom: &swtor_world::catalog::PrototypeCatalog,
) -> Vec<(String, flash_hud::game::Ability)> {
    let records: Vec<swtor_world::abilities::Ability> = MAP_WINDOW_ABILITIES
        .iter()
        .filter_map(|fqn| {
            let fields = gom.fields_by_name(install, fqn).ok()?;
            Some(swtor_world::abilities::Ability::from_record(fqn, &fields))
        })
        .collect();
    let refs: Vec<_> = records
        .iter()
        .filter_map(|a| a.name_ref.clone().map(|r| (a.id, r)))
        .collect();
    let names = swtor_world::abilities::english_names(install, &refs);
    let descriptions = swtor_world::abilities::english_descriptions(install, &refs);
    records
        .into_iter()
        .map(|a| {
            let ability = flash_hud::game::Ability {
                icon: a.numbers.animation.clone().unwrap_or_default(),
                name: names.get(&a.id).cloned().unwrap_or_default(),
                description: descriptions.get(&a.id).cloned().unwrap_or_default(),
                cooldown: a.numbers.cooldown_seconds.map_or(0.0, f64::from),
                ..Default::default()
            };
            (a.name, ability)
        })
        .collect()
}

impl AreaMapCache {
    /// Page `page`'s minimap tiles within `range` metres of `centre`,
    /// decoded. `None` when the page has no tiles.
    pub(super) fn mini_window(&self, page: usize, centre: Vec3, range: f32) -> Option<MiniWindow> {
        let mini = self.maps.pages.get(page)?.mini.as_ref()?;
        let tile_m = mini.tile_size();
        if tile_m[0] <= 0.0 || tile_m[1] <= 0.0 {
            return None;
        }
        let cell = |w: f32, lo: f32, size: f32| ((w - lo) / size).floor() as i32;
        let x0 = cell(centre.x - range, mini.min_xz[0], tile_m[0]).max(0);
        let x1 = cell(centre.x + range, mini.min_xz[0], tile_m[0]).min(mini.columns as i32 - 1);
        let z0 = cell(centre.z - range, mini.min_xz[1], tile_m[1]).max(0);
        let z1 = cell(centre.z + range, mini.min_xz[1], tile_m[1]).min(mini.rows as i32 - 1);
        if x1 < x0 || z1 < z0 {
            return None;
        }
        let (columns, rows) = (x1 - x0 + 1, z1 - z0 + 1);
        let mut tiles = Vec::with_capacity((columns * rows) as usize);
        for z in z0..=z1 {
            for x in x0..=x1 {
                tiles.push(self.mini_tiles.tile(page, x as u32, z as u32));
            }
        }
        let tile_px = tiles
            .iter()
            .flatten()
            .map(|t| t.width)
            .find(|&w| w > 0)?;
        Some(MiniWindow {
            min_xz: mini.min_xz,
            tile_m,
            tile_px,
            x0,
            z0,
            columns,
            rows,
            tiles,
        })
    }

    /// The page's texture and its world bounds (metres, x and z).
    pub(super) fn page(&self, page: usize) -> Option<MapPageView<'_>> {
        let p = self.maps.pages.get(page)?;
        Some(MapPageView {
            image: self.images.get(page)?.as_ref()?,
            min_xz: p.min_xz,
            max_xz: p.max_xz,
        })
    }

    /// The area's top page (the overworld, where its taxi pads are noted).
    /// An area with several has one around `near`, and otherwise the first
    /// one counts.
    pub(super) fn top_page(&self, near: Option<Vec3>) -> Option<usize> {
        let pages = &self.maps.pages;
        let around = |p: &swtor_world::minimap::Page| {
            near.is_some_and(|near| {
                (p.min_xz[0]..=p.max_xz[0]).contains(&near.x)
                    && (p.min_xz[1]..=p.max_xz[1]).contains(&near.z)
            })
        };
        pages
            .iter()
            .position(|p| !p.has_parent && around(p))
            .or_else(|| pages.iter().position(|p| !p.has_parent))
    }

    /// The pictures of page `page`, if they are drawn.
    pub(super) fn pictures(&self, page: usize) -> Option<PagePictures> {
        let mut drawn = self.drawn.0.lock().unwrap_or_else(|e| e.into_inner());
        let at = drawn.iter().position(|(p, _)| *p == page)?;
        let used = drawn.remove(at);
        let pictures = used.1.clone();
        drawn.push(used);
        Some(pictures)
    }

    /// Draws the pictures of page `page` and keeps them. This takes 150 to
    /// 180 ms, so a worker does it.
    pub(super) fn draw_pictures(&self, page: usize) -> Option<PagePictures> {
        let view = self.page(page)?;
        let pictures = PagePictures {
            small: Arc::new(render_area_worldmap(&view, SMALLMAP_SIZE)),
            world: Arc::new(render_area_worldmap(&view, WORLDMAP_SIZE)),
        };
        let mut drawn = self.drawn.0.lock().unwrap_or_else(|e| e.into_inner());
        drawn.retain(|(p, _)| *p != page);
        drawn.push((page, pictures.clone()));
        // The taxi window needs the top page at any time, so it always stays.
        if drawn.len() > DRAWN_PAGES {
            let top = self.top_page(None);
            if let Some(oldest) = drawn.iter().position(|(p, _)| Some(*p) != top) {
                drawn.remove(oldest);
            }
        }
        Some(pictures)
    }
}

/// Draws the area's top map page (the overworld, where its taxi pads are
/// noted) into the World Map's picture for the taxi window, which draws
/// `img://rtt_worldmap`: the top page around `near`, else the first. Answers
/// its bounds (min x, min z, max x, max z, metres). [`redraw_maps`] puts the
/// player's own page back.
pub(crate) fn show_taxi_map(overlay: &mut super::Overlay, near: Vec3) -> Option<[f32; 4]> {
    let cached = overlay.area_map.as_ref()?;
    let at = cached.top_page(Some(near))?;
    let view = cached.page(at)?;
    // The bare page, as the game's taxi map shows it: its own icons are the
    // terminals. The area's first top page is drawn since the area loaded.
    let pictures = cached.pictures(at).or_else(|| cached.draw_pictures(at))?;
    let bounds = [
        view.min_xz[0],
        view.min_xz[1],
        view.max_xz[0],
        view.max_xz[1],
    ];
    overlay
        .thread
        .set_dynamic_image("img://rtt_worldmap", pictures.world);
    Some(bounds)
}

/// Draws the player's own map page again on the next sync.
pub(crate) fn redraw_maps(overlay: &mut super::Overlay) {
    overlay.map_page = None;
    overlay.world_map_page = None;
}

/// One page's texture and where it lies.
pub(super) struct MapPageView<'a> {
    pub(super) image: &'a flash_hud::game::Image,
    pub(super) min_xz: [f32; 2],
    pub(super) max_xz: [f32; 2],
}

/// The minimap's zoom as SWTOR's HUD keeps it (`Map.ZOOM_MIN` 0.843 to
/// `Map.ZOOM_MAX` 2.2; buttons step 0.152, the wheel 0.1).
pub(super) const MINIMAP_ZOOM_DEFAULT: f32 = 0.843;
/// Metres from the minimap's centre to its edge at zoom 1; the range is this
/// over the zoom. The engine's own figure is not in the game's data, so this
/// is set by eye: [verify] against the game's minimap.
pub(super) const MINIMAP_RANGE_AT_ZOOM_1: f32 = 40.0;
/// The size of the `img://rtt_minimap` render, in pixels.
pub(super) const MINIMAP_SIZE: u32 = 256;
/// The whole current page, for the overlay map and the World Map
/// (`img://rtt_worldmap`), and for the World Map's small panel
/// (`img://rtt_smallmap`).
pub(super) const WORLDMAP_SIZE: u32 = 1024;
pub(super) const SMALLMAP_SIZE: u32 = 256;

/// Try to load SWTOR's real area map `.dds` texture and bounds for `area_id`.
pub(super) fn load_area_map_cache(
    install: &tor_vfs::Install,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    area_id: &str,
    area_name_hint: Option<&str>,
) -> Option<AreaMapCache> {
    if !area_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let area_num: u64 = area_id.parse().ok()?;
    // The run's shared catalog when there is one (building one here walked
    // the whole install again on this thread).
    let owned_gom;
    let gom = match catalog {
        Some(c) => c,
        None => {
            owned_gom = swtor_world::catalog::PrototypeCatalog::new(install);
            &owned_gom
        }
    };
    // The area's own map pages, textures and floor triggers.
    if let Some(maps) = swtor_world::minimap::AreaMaps::load(install, gom, area_num) {
        // Large open areas carry dozens of pages; decode page textures in
        // parallel (capped at 4 workers) and keep memory in check.
        let side = if maps.pages.len() > 8 { 512 } else { 1024 };
        let page_count = maps.pages.len();
        let workers = page_count.clamp(1, 4);
        let mut images: Vec<Option<flash_hud::game::Image>> = vec![None; page_count];
        if workers <= 1 {
            for (slot, p) in images.iter_mut().zip(maps.pages.iter()) {
                *slot = install
                    .read(&p.texture)
                    .and_then(|r| r.ok())
                    .and_then(|bytes| fmt_swtor::dds::read_capped(&bytes, side).ok())
                    .map(|d| flash_hud::game::Image {
                        width: d.width,
                        height: d.height,
                        rgba: d.rgba,
                    });
            }
        } else {
            let next_idx = std::sync::atomic::AtomicUsize::new(0);
            let decoded_slots: Vec<std::sync::Mutex<Option<flash_hud::game::Image>>> = (0
                ..page_count)
                .map(|_| std::sync::Mutex::new(None))
                .collect();
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= page_count {
                                break;
                            }
                            let img = install
                                .read(&maps.pages[i].texture)
                                .and_then(|r| r.ok())
                                .and_then(|bytes| fmt_swtor::dds::read_capped(&bytes, side).ok())
                                .map(|d| flash_hud::game::Image {
                                    width: d.width,
                                    height: d.height,
                                    rgba: d.rgba,
                                });
                            if let Ok(mut guard) = decoded_slots[i].lock() {
                                *guard = img;
                            }
                        }
                    });
                }
            });
            for (dst, src) in images.iter_mut().zip(decoded_slots) {
                *dst = src.into_inner().unwrap_or(None);
            }
        }
        if images.iter().any(Option::is_some) {
            info!(
                "minimap: {} map pages, {} floor triggers",
                maps.pages.len(),
                maps.triggers.len()
            );
            let notes = swtor_world::map_notes::load(install, gom, area_id);
            info!("map notes: {}", notes.len());
            let mini_tiles = MiniTileStore::read(install, &maps);
            info!(
                "minimap: {} tiles over {} of {} pages",
                mini_tiles.bytes.len(),
                maps.pages.iter().filter(|p| p.mini.is_some()).count(),
                maps.pages.len()
            );
            return Some(AreaMapCache {
                maps,
                images,
                notes,
                abilities: map_window_abilities(install, gom),
                mini_tiles,
                drawn: DrawnPages::default(),
            });
        }
    }
    // No map pages: the older guesses at a texture name, as one page.
    let mut candidates: Vec<(String, Option<[f32; 3]>, Option<[f32; 3]>)> = Vec::new();
    for (_, _, fields) in gom.records_starting_with(install, "world.") {
        let meta = fmt_swtor::gom::known::WorldAreaMeta::from_fields(&fields);
        if meta.area_id == Some(area_num) {
            for page in meta.pages {
                candidates.push((page.map_name, page.min_coord, page.max_coord));
            }
            if let Some(name) = meta.map_name {
                candidates.push((name, meta.min_coord, meta.max_coord));
            }
            break;
        }
    }
    if let Some(name) = area_name_hint
        && !name.is_empty()
    {
        candidates.push((name.to_ascii_lowercase(), None, None));
    }
    candidates.push(("main".to_string(), None, None));

    for (name, min_c, max_c) in candidates {
        let lower = name.to_ascii_lowercase();
        let paths = [
            format!("/resources/world/areas/{area_id}/{lower}_r.dds"),
            format!("/resources/world/areas/{area_id}/minimaps/{lower}_r.dds"),
            format!("/resources/world/areas/{area_id}/map_{lower}_r.dds"),
        ];
        for path in paths {
            if let Some(Ok(bytes)) = install.read(&path)
                && let Ok(decoded) = fmt_swtor::dds::read(&bytes)
            {
                let (min_xz, max_xz) = match (min_c, max_c) {
                    (Some(mn), Some(mx))
                        if (mx[0] - mn[0]).abs() > 1.0 && (mx[2] - mn[2]).abs() > 1.0 =>
                    {
                        ([mn[0] * 10.0, mn[2] * 10.0], [mx[0] * 10.0, mx[2] * 10.0])
                    }
                    _ => ([-250.0, -250.0], [250.0, 250.0]),
                };
                return Some(AreaMapCache {
                    maps: swtor_world::minimap::AreaMaps {
                        pages: vec![swtor_world::minimap::Page {
                            name: lower.clone(),
                            tags: vec![lower.clone()],
                            min_xz,
                            max_xz,
                            texture: path.clone(),
                            trigger_names: vec![],
                            has_parent: false,
                            parent: None,
                            display_name: None,
                            mini: None,
                        }],
                        triggers: vec![],
                    },
                    images: vec![Some(flash_hud::game::Image {
                        width: decoded.width,
                        height: decoded.height,
                        rgba: decoded.rgba,
                    })],
                    notes: swtor_world::map_notes::load(install, gom, area_id),
                    abilities: map_window_abilities(install, gom),
                    mini_tiles: MiniTileStore::default(),
                    drawn: DrawnPages::default(),
                });
            }
        }
    }
    None
}

fn draw_map_dot(rgba: &mut [u8], w: u32, h: u32, cx: i32, cy: i32, radius: i32, color: [u8; 4]) {
    for oy in -radius..=radius {
        for ox in -radius..=radius {
            if ox * ox + oy * oy > radius * radius {
                continue;
            }
            let x = cx + ox;
            let y = cy + oy;
            if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                rgba[idx..idx + 4].copy_from_slice(&color);
            }
        }
    }
}

fn sample_bilinear(img: &flash_hud::game::Image, fx: f32, fy: f32) -> [u8; 4] {
    let w = img.width.max(1) as i32;
    let h = img.height.max(1) as i32;
    let x0 = (fx.floor() as i32).clamp(0, w - 1);
    let y0 = (fy.floor() as i32).clamp(0, h - 1);
    let x1 = (x0 + 1).clamp(0, w - 1);
    let y1 = (y0 + 1).clamp(0, h - 1);
    let tx = (fx - fx.floor()).clamp(0.0, 1.0);
    let ty = (fy - fy.floor()).clamp(0.0, 1.0);
    let px = |x: i32, y: i32| -> &[u8] {
        let idx = ((y as u32 * img.width + x as u32) * 4) as usize;
        &img.rgba[idx..idx + 4]
    };
    let p00 = px(x0, y0);
    let p10 = px(x1, y0);
    let p01 = px(x0, y1);
    let p11 = px(x1, y1);
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = f32::from(p00[c]) * (1.0 - tx) + f32::from(p10[c]) * tx;
        let bot = f32::from(p01[c]) * (1.0 - tx) + f32::from(p11[c]) * tx;
        out[c] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// A map page's texture scaled to `out` pixels square, nothing drawn on it.
fn page_pixels(cached: &MapPageView<'_>, out: u32) -> Vec<u8> {
    #[allow(non_snake_case)]
    let OUT = out.clamp(1, 4096);
    let img = cached.image;
    let (sw, sh) = (img.width.max(1), img.height.max(1));
    if sw == OUT && sh == OUT && img.rgba.len() == (OUT * OUT * 4) as usize {
        return img.rgba.clone();
    }
    let mut rgba = vec![0u8; (OUT * OUT * 4) as usize];
    if sw >= OUT * 2 && sh >= OUT * 2 {
        // Box filter: each output pixel is the mean of its source block.
        let (kx, ky) = (sw / OUT, sh / OUT);
        for y in 0..OUT {
            for x in 0..OUT {
                let mut acc = [0u32; 4];
                for sy in y * ky..(y + 1) * ky {
                    for sx in x * kx..(x + 1) * kx {
                        let i = ((sy * sw + sx) * 4) as usize;
                        for (c, slot) in acc.iter_mut().enumerate() {
                            *slot += u32::from(img.rgba[i + c]);
                        }
                    }
                }
                let n = kx * ky;
                let d = ((y * OUT + x) * 4) as usize;
                for c in 0..4 {
                    rgba[d + c] = (acc[c] / n) as u8;
                }
            }
        }
    } else {
        let scale_x = (sw as f32 - 1.0) / (OUT - 1).max(1) as f32;
        let scale_y = (sh as f32 - 1.0) / (OUT - 1).max(1) as f32;
        for y in 0..OUT {
            let fy = y as f32 * scale_y;
            for x in 0..OUT {
                let fx = x as f32 * scale_x;
                let d_idx = ((y * OUT + x) * 4) as usize;
                rgba[d_idx..d_idx + 4].copy_from_slice(&sample_bilinear(img, fx, fy));
            }
        }
    }
    rgba
}

/// Render a whole map page at `out` x `out`. The HUD draws the player's
/// arrow and the map's icons itself (`map_markers`), from the page's
/// bounds; SWTOR's map marks no NPC or foe as a dot. A page larger than
/// `out` is averaged down, so it stays clean rather than aliased.
pub(super) fn render_area_worldmap(cached: &MapPageView<'_>, out: u32) -> flash_hud::game::Image {
    let out = out.clamp(1, 4096);
    flash_hud::game::Image {
        width: out,
        height: out,
        rgba: page_pixels(cached, out),
    }
}

/// The HUD minimap's picture (`img://rtt_minimap`): the map around the
/// player, `range` metres to each edge, north (-z) up. The page's minimap
/// tiles draw it where they lie (`mini`), and the page's coarser world-map
/// texture elsewhere. The HUD draws the player's arrow at the centre and the
/// map's icons on top, from `setMinimapBounds` and `setPlayerPosition`. Off
/// the page, or with no page, the ground is the HUD's dark blue.
pub(super) fn render_minimap(
    page: Option<&MapPageView<'_>>,
    mini: Option<&MiniWindow>,
    player_feet: Vec3,
    range: f32,
    rgba: &mut Vec<u8>,
) -> flash_hud::game::Image {
    const OFF_MAP: [u8; 4] = [10, 22, 36, 220];
    let size = MINIMAP_SIZE;
    let half = size as f32 * 0.5;
    let byte_len = (size * size * 4) as usize;
    if rgba.len() != byte_len {
        rgba.resize(byte_len, 0);
    }
    for y in 0..size {
        let wz = player_feet.z + ((y as f32 + 0.5 - half) / half) * range;
        for x in 0..size {
            let wx = player_feet.x + ((x as f32 + 0.5 - half) / half) * range;
            let i = ((y * size + x) * 4) as usize;
            let colour = mini.and_then(|m| m.sample(wx, wz)).or_else(|| {
                page.and_then(|p| {
                    let u = (wx - p.min_xz[0]) / (p.max_xz[0] - p.min_xz[0]).max(1e-3);
                    let v = (wz - p.min_xz[1]) / (p.max_xz[1] - p.min_xz[1]).max(1e-3);
                    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then(|| {
                        let w = p.image.width.max(1) as f32;
                        let h = p.image.height.max(1) as f32;
                        sample_bilinear(p.image, u * (w - 1.0), v * (h - 1.0))
                    })
                })
            });
            // The map's see-through parts (outside its rooms) show the
            // HUD's ground, as off the page does.
            let colour = match colour {
                Some(c) if c[3] > 8 => {
                    let a = u32::from(c[3]);
                    let mix =
                        |m: u8, g: u8| ((u32::from(m) * a + u32::from(g) * (255 - a)) / 255) as u8;
                    [
                        mix(c[0], OFF_MAP[0]),
                        mix(c[1], OFF_MAP[1]),
                        mix(c[2], OFF_MAP[2]),
                        240,
                    ]
                }
                _ => OFF_MAP,
            };
            rgba[i..i + 4].copy_from_slice(&colour);
        }
    }
    flash_hud::game::Image {
        width: size,
        height: size,
        rgba: rgba.clone(),
    }
}

pub(super) struct MinimapJob {
    pub(super) area_map: Option<std::sync::Arc<AreaMapCache>>,
    pub(super) map_page: Option<usize>,
    pub(super) player_feet: Vec3,
    pub(super) range: f32,
}

/// Offloads CPU minimap sampling off the main and HUD threads, coalescing
/// pending requests so only the latest position/page/zoom is rendered.
pub(super) struct MinimapWorker {
    pending: std::sync::Arc<(std::sync::Mutex<Option<MinimapJob>>, std::sync::Condvar)>,
    ready: std::sync::Arc<std::sync::Mutex<Option<flash_hud::game::Image>>>,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Default for MinimapWorker {
    fn default() -> Self {
        let pending = std::sync::Arc::new((
            std::sync::Mutex::<Option<MinimapJob>>::new(None),
            std::sync::Condvar::new(),
        ));
        let ready = std::sync::Arc::new(std::sync::Mutex::new(None));
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let p = pending.clone();
        let r = ready.clone();
        let s = shutdown.clone();
        let handle = std::thread::Builder::new()
            .name("openhero-minimap".into())
            .spawn(move || {
                let mut scratch = Vec::new();
                loop {
                    let job = {
                        let (lock, cvar) = &*p;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while guard.is_none() && !s.load(std::sync::atomic::Ordering::Acquire) {
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                        if s.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        guard.take()
                    };
                    if let Some(job) = job {
                        let page = job
                            .area_map
                            .as_ref()
                            .zip(job.map_page)
                            .and_then(|(cached, i)| cached.page(i));
                        let mini = job
                            .area_map
                            .as_ref()
                            .zip(job.map_page)
                            .and_then(|(cached, i)| cached.mini_window(i, job.player_feet, job.range));
                        let img = render_minimap(
                            page.as_ref(),
                            mini.as_ref(),
                            job.player_feet,
                            job.range,
                            &mut scratch,
                        );
                        if let Ok(mut out) = r.lock() {
                            *out = Some(img);
                        }
                    }
                }
            })
            .ok();
        Self {
            pending,
            ready,
            shutdown,
            handle,
        }
    }
}

impl Drop for MinimapWorker {
    fn drop(&mut self) {
        {
            let _guard = self.pending.0.lock().unwrap_or_else(|e| e.into_inner());
            self.shutdown.store(true, std::sync::atomic::Ordering::Release);
            self.pending.1.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl MinimapWorker {
    pub(super) fn request(&self, job: MinimapJob) {
        let (lock, cvar) = &*self.pending;
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(job);
            cvar.notify_one();
        }
    }

    pub(super) fn take(&self) -> Option<flash_hud::game::Image> {
        self.ready.lock().ok()?.take()
    }
}

/// Cached radar fallback image for [`SMALLMAP_SIZE`] and [`WORLDMAP_SIZE`],
/// avoiding synchronous per-`area_changed` 1024x1024 pixel generation.
pub(super) fn cached_radar(size: u32) -> Arc<flash_hud::game::Image> {
    static SMALL: std::sync::OnceLock<Arc<flash_hud::game::Image>> = std::sync::OnceLock::new();
    static WORLD: std::sync::OnceLock<Arc<flash_hud::game::Image>> = std::sync::OnceLock::new();
    let drawn = || Arc::new(render_radar(size));
    match size {
        SMALLMAP_SIZE => SMALL.get_or_init(drawn).clone(),
        WORLDMAP_SIZE => WORLD.get_or_init(drawn).clone(),
        _ => drawn(),
    }
}

/// A plain grid for when the area has no map page, centred on the player,
/// who is a cyan dot.
pub(super) fn render_radar(size: u32) -> flash_hud::game::Image {
    let half = (size as f32) * 0.5;
    let step = (size / 8).max(1);
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - half;
            let dy = y as f32 - half;
            let r2 = dx * dx + dy * dy;
            let idx = ((y * size + x) * 4) as usize;
            let grid = (x % step == 0 || y % step == 0) && r2 < half * half;
            let c = if grid {
                [22, 44, 68, 220]
            } else {
                [10, 22, 36, 220]
            };
            rgba[idx..idx + 4].copy_from_slice(&c);
        }
    }
    let dot_r = ((size / 48) as i32).max(3);
    let centre = half.round() as i32;
    draw_map_dot(
        &mut rgba,
        size,
        size,
        centre,
        centre,
        dot_r + 1,
        [110, 225, 255, 255],
    );
    flash_hud::game::Image {
        width: size,
        height: size,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_radar_matches_render_radar_and_avoids_recomputation() {
        let t_cold = std::time::Instant::now();
        let cached_small = cached_radar(SMALLMAP_SIZE);
        let cached_world = cached_radar(WORLDMAP_SIZE);
        let cold_us = t_cold.elapsed().as_secs_f64() * 1e6;

        let t_hot = std::time::Instant::now();
        let cached_small_hit = cached_radar(SMALLMAP_SIZE);
        let cached_world_hit = cached_radar(WORLDMAP_SIZE);
        let hot_us = t_hot.elapsed().as_secs_f64() * 1e6;

        let t_uncached = std::time::Instant::now();
        let direct_small = render_radar(SMALLMAP_SIZE);
        let direct_world = render_radar(WORLDMAP_SIZE);
        let uncached_us = t_uncached.elapsed().as_secs_f64() * 1e6;

        assert_eq!(*cached_small, direct_small);
        assert_eq!(*cached_world, direct_world);
        // A later call gives the same picture and not a copy of it.
        assert!(Arc::ptr_eq(&cached_small, &cached_small_hit));
        assert!(Arc::ptr_eq(&cached_world, &cached_world_hit));
        eprintln!(
            "maps::cached_radar (256+1024): uncached={uncached_us:.1} us, first={cold_us:.1} us, cached_hit={hot_us:.1} us"
        );
    }

    /// A made-up area whose page `i` has the parent `parents[i]` says, with a
    /// texture of its own for each page. Page `i` covers 100 m from `100 * i`.
    fn area(parents: &[bool]) -> AreaMapCache {
        let page = |i: usize, has_parent: bool| swtor_world::minimap::Page {
            name: format!("page{i}"),
            tags: vec![],
            min_xz: [100.0 * i as f32, 0.0],
            max_xz: [100.0 * i as f32 + 100.0, 100.0],
            texture: String::new(),
            trigger_names: vec![],
            has_parent,
            parent: None,
            display_name: None,
            mini: None,
        };
        let image = |i: usize| flash_hud::game::Image {
            width: 6,
            height: 4,
            rgba: (0..6 * 4 * 4).map(|at| (at * 7 + i * 31) as u8).collect(),
        };
        AreaMapCache {
            maps: swtor_world::minimap::AreaMaps {
                pages: parents
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| page(i, p))
                    .collect(),
                triggers: vec![],
            },
            images: (0..parents.len()).map(|i| Some(image(i))).collect(),
            notes: vec![],
            abilities: vec![],
            mini_tiles: MiniTileStore::default(),
            drawn: DrawnPages::default(),
        }
    }

    #[test]
    fn a_page_is_drawn_once_and_handed_over_without_a_copy() {
        let map = area(&[true, false]);
        assert!(map.pictures(1).is_none());
        let first = map.draw_pictures(1).expect("the page has a texture");
        let view = map.page(1).expect("the page has a texture");
        assert_eq!(*first.small, render_area_worldmap(&view, SMALLMAP_SIZE));
        assert_eq!(*first.world, render_area_worldmap(&view, WORLDMAP_SIZE));
        let again = map.pictures(1).expect("the page is drawn");
        assert!(Arc::ptr_eq(&first.small, &again.small));
        assert!(Arc::ptr_eq(&first.world, &again.world));
        assert!(map.pictures(0).is_none());
        assert!(map.draw_pictures(2).is_none(), "there is no such page");
    }

    #[test]
    fn the_top_page_and_the_last_four_pages_keep_their_pictures() {
        let map = area(&[true, true, false, true, true, true, true]);
        for page in [2, 0, 1, 3, 4] {
            map.draw_pictures(page);
        }
        // Page 0 is the oldest one, but it is used again.
        assert!(map.pictures(0).is_some());
        map.draw_pictures(5);
        map.draw_pictures(6);
        let kept: Vec<usize> = (0..7).filter(|&p| map.pictures(p).is_some()).collect();
        assert_eq!(kept, [0, 2, 4, 5, 6]);
    }

    #[test]
    fn the_taxi_map_is_the_top_page_around_the_pad() {
        let map = area(&[true, false, true, false]);
        assert_eq!(map.top_page(None), Some(1));
        assert_eq!(map.top_page(Some(Vec3::new(350.0, 0.0, 50.0))), Some(3));
        // No top page lies around these places.
        assert_eq!(map.top_page(Some(Vec3::new(50.0, 0.0, 50.0))), Some(1));
        assert_eq!(map.top_page(Some(Vec3::new(350.0, 0.0, 500.0))), Some(1));
        assert_eq!(area(&[true, true]).top_page(None), None);
    }
}

/// Builds the flat stride-7 array returned by `getsQuickTravelMapNoteData()`
/// (`BindPointIcon.parseMapNote`):
/// `[label, variableId, noteId, noteServerId, isLocked, cost, canTravel]`.
#[allow(dead_code)]
pub(crate) fn build_quick_travel_map_note_data(
    points: &[swtor_world::travel::BindPoint],
    state: &swtor_world::travel::TravelState,
    now_secs: u64,
    forbidden: bool,
) -> Vec<flash_hud::Value> {
    use flash_hud::Value;
    let ready = !forbidden && state.cooldown_remaining(now_secs) == 0;
    let mut out = Vec::with_capacity(points.len() * 7);
    for bp in points {
        let discovered = state.is_discovered(&bp.record);
        let variable_id = if discovered { bp.id as f64 } else { 0.0 };
        out.push(Value::String(bp.name.clone()));
        out.push(Value::Number(variable_id));
        out.push(Value::Number(bp.id as f64));
        out.push(Value::Number(bp.id as f64));
        out.push(Value::Bool(!discovered));
        out.push(Value::Number(0.0));
        out.push(Value::Bool(discovered && ready));
    }
    out
}

/// Pushes `getsQuickTravelMapNoteData` and per-bindpoint `getsMapNoteData:<id>`
/// answers into `flash_hud`.
#[allow(dead_code)]
pub(crate) fn push_quick_travel_answers(
    points: &[swtor_world::travel::BindPoint],
    state: &swtor_world::travel::TravelState,
    now_secs: u64,
    forbidden: bool,
) {
    use flash_hud::Value;
    let flat = build_quick_travel_map_note_data(points, state, now_secs, forbidden);
    let ready = !forbidden && state.cooldown_remaining(now_secs) == 0;
    let mut batch: Vec<(String, Value)> = Vec::with_capacity(points.len() + 1);
    batch.push(("getsQuickTravelMapNoteData".to_string(), Value::List(flat)));
    for bp in points {
        let discovered = state.is_discovered(&bp.record);
        let variable_id = if discovered { bp.id as f64 } else { 0.0 };
        batch.push((
            format!("getsMapNoteData:{}", bp.id),
            Value::List(vec![
                Value::String(bp.name.clone()),
                Value::Number(variable_id),
                Value::Number(bp.id as f64),
                Value::Number(bp.id as f64),
                Value::Bool(!discovered),
                Value::Number(0.0),
                Value::Bool(discovered && ready),
            ]),
        ));
    }
    flash_hud::set_answers_batch(batch);
}
