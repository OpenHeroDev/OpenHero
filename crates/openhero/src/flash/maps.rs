//! World map, minimap, and radar texture rendering for the Flash HUD.

use bevy::prelude::*;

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
    /// The page's texture and its world bounds (metres, x and z).
    pub(super) fn page(&self, page: usize) -> Option<MapPageView<'_>> {
        let p = self.maps.pages.get(page)?;
        Some(MapPageView {
            image: self.images.get(page)?.as_ref()?,
            min_xz: p.min_xz,
            max_xz: p.max_xz,
        })
    }
}

/// Draws the area's top map page (the overworld, where its taxi pads are
/// noted) into the World Map's picture for the taxi window, which draws
/// `img://rtt_worldmap`: the top page around `near`, else the first. Answers
/// its bounds (min x, min z, max x, max z, metres). [`redraw_maps`] puts the
/// player's own page back.
pub(crate) fn show_taxi_map(overlay: &mut super::Overlay, near: Vec3) -> Option<[f32; 4]> {
    let cached = overlay.area_map.as_ref()?;
    let pages = &cached.maps.pages;
    let around = |p: &swtor_world::minimap::Page| {
        (p.min_xz[0]..=p.max_xz[0]).contains(&near.x)
            && (p.min_xz[1]..=p.max_xz[1]).contains(&near.z)
    };
    let at = pages
        .iter()
        .position(|p| !p.has_parent && around(p))
        .or_else(|| pages.iter().position(|p| !p.has_parent))?;
    let view = cached.page(at)?;
    // The bare page, as the game's taxi map shows it: its own icons are the
    // terminals.
    let image = flash_hud::game::Image {
        width: WORLDMAP_SIZE,
        height: WORLDMAP_SIZE,
        rgba: page_pixels(&view, WORLDMAP_SIZE),
    };
    let bounds = [
        view.min_xz[0],
        view.min_xz[1],
        view.max_xz[0],
        view.max_xz[1],
    ];
    overlay
        .thread
        .set_dynamic_image("img://rtt_worldmap", image);
    Some(bounds)
}

/// Draws the player's own map page again on the next sync.
pub(crate) fn redraw_maps(overlay: &mut super::Overlay) {
    overlay.map_page = None;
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
        // Large open areas carry dozens of pages; keep their memory in check.
        let side = if maps.pages.len() > 8 { 512 } else { 1024 };
        let images: Vec<Option<flash_hud::game::Image>> = maps
            .pages
            .iter()
            .map(|p| {
                let bytes = install.read(&p.texture)?.ok()?;
                let d = fmt_swtor::dds::read_capped(&bytes, side).ok()?;
                Some(flash_hud::game::Image {
                    width: d.width,
                    height: d.height,
                    rgba: d.rgba,
                })
            })
            .collect();
        if images.iter().any(Option::is_some) {
            info!(
                "minimap: {} map pages, {} floor triggers",
                maps.pages.len(),
                maps.triggers.len()
            );
            let notes = swtor_world::map_notes::load(install, gom, area_id);
            info!("map notes: {}", notes.len());
            return Some(AreaMapCache {
                maps,
                images,
                notes,
                abilities: map_window_abilities(install, gom),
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
                            display_name: None,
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
    let mut rgba = vec![0u8; (OUT * OUT * 4) as usize];
    let img = cached.image;
    let (sw, sh) = (img.width.max(1), img.height.max(1));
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

/// The HUD minimap's picture (`img://rtt_minimap`): the page's map around
/// the player, `range` metres to each edge, north (-z) up. The HUD draws
/// the player's arrow at the centre and the map's icons on top, from
/// `setMinimapBounds` and `setPlayerPosition`. Off the page, or with no
/// page, the ground is the HUD's dark blue.
pub(super) fn render_minimap(
    page: Option<&MapPageView<'_>>,
    player_feet: Vec3,
    range: f32,
) -> flash_hud::game::Image {
    const OFF_MAP: [u8; 4] = [10, 22, 36, 220];
    let size = MINIMAP_SIZE;
    let half = size as f32 * 0.5;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        let wz = player_feet.z + ((y as f32 + 0.5 - half) / half) * range;
        for x in 0..size {
            let wx = player_feet.x + ((x as f32 + 0.5 - half) / half) * range;
            let i = ((y * size + x) * 4) as usize;
            let colour = page.and_then(|p| {
                let u = (wx - p.min_xz[0]) / (p.max_xz[0] - p.min_xz[0]).max(1e-3);
                let v = (wz - p.min_xz[1]) / (p.max_xz[1] - p.min_xz[1]).max(1e-3);
                ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then(|| {
                    let w = p.image.width.max(1) as f32;
                    let h = p.image.height.max(1) as f32;
                    sample_bilinear(p.image, u * (w - 1.0), v * (h - 1.0))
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
        rgba,
    }
}

/// Cached radar fallback image for [`SMALLMAP_SIZE`] and [`WORLDMAP_SIZE`],
/// avoiding synchronous per-`area_changed` 1024x1024 pixel generation.
pub(super) fn cached_radar(size: u32) -> flash_hud::game::Image {
    static SMALL: std::sync::OnceLock<flash_hud::game::Image> = std::sync::OnceLock::new();
    static WORLD: std::sync::OnceLock<flash_hud::game::Image> = std::sync::OnceLock::new();
    match size {
        SMALLMAP_SIZE => SMALL.get_or_init(|| render_radar(SMALLMAP_SIZE)).clone(),
        WORLDMAP_SIZE => WORLD.get_or_init(|| render_radar(WORLDMAP_SIZE)).clone(),
        _ => render_radar(size),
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

        assert_eq!(cached_small, direct_small);
        assert_eq!(cached_small_hit, direct_small);
        assert_eq!(cached_world, direct_world);
        assert_eq!(cached_world_hit, direct_world);
        eprintln!(
            "maps::cached_radar (256+1024): uncached={uncached_us:.1} us, first={cold_us:.1} us, cached_hit={hot_us:.1} us"
        );
    }
}
