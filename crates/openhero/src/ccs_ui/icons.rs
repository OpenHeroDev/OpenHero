//! Texture cache for SWTOR character creation icons and emblems.
//!
//! Reads live `.dds` icons from the game's `.tor` archives via
//! [`viewer::SharedInstall`] and sprite sheets via [`viewer_hud::uiart`].
//! Missing entries return `None` so callers can render styled fallbacks.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::prelude::*;

/// Sprite sheet manifest containing faction emblems and discipline role icons.
const SHEET_ICONS: &str = include_str!("../../../../data/ui/sheet_icons.txt");

/// The pieces of the sprite sheets, cut by a worker before the creator opens.
/// The cache takes them from here.
static CUT: Mutex<Option<Vec<(&'static str, fmt_swtor::dds::Decoded)>>> = Mutex::new(None);

/// Cuts the pieces of the sprite sheets. It decodes whole sheets for them, so
/// a worker does it.
pub(crate) fn cut_sprites_ahead(install: &tor_vfs::Install) {
    let cut = viewer_hud::uiart::cut_sprites(install, SHEET_ICONS);
    if let Ok(mut kept) = CUT.lock() {
        *kept = Some(cut);
    }
}

/// Caches decoded Bevy [`Image`] handles for character creation UI textures.
#[derive(Resource, Default)]
pub(crate) struct CcsIconCache {
    textures: HashMap<String, Option<Handle<Image>>>,
    sprites: Option<HashMap<&'static str, Handle<Image>>>,
}

impl CcsIconCache {
    /// Loads an icon from `/resources/gfx/icons/character/<key>.dds`.
    ///
    /// Falls back to `/resources/gfx/icons/<key>.dds` if the character icon
    /// directory does not contain the file. Both Origin and Combat Style tiles
    /// use this path in SWTOR's live `bwaui_character_create` movie.
    pub(super) fn load_character(
        &mut self,
        key: &str,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let lower = key.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        let cache_key = format!("char:{lower}");
        let paths = [
            format!("/resources/gfx/icons/character/{lower}.dds"),
            format!("/resources/gfx/icons/{lower}.dds"),
        ];
        self.load_first(&cache_key, &paths, install, images)
    }

    /// Loads a portrait or badge from `/resources/gfx/icons/larger/<key>.dds`.
    ///
    /// Falls back to `/resources/gfx/icons/<key>.dds` if the larger icon is
    /// absent. Species tiles and game mode cards use this path.
    pub(super) fn load_larger(
        &mut self,
        key: &str,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let lower = key.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        let cache_key = format!("larger:{lower}");
        let paths = [
            format!("/resources/gfx/icons/larger/{lower}.dds"),
            format!("/resources/gfx/icons/{lower}.dds"),
        ];
        self.load_first(&cache_key, &paths, install, images)
    }

    /// Returns the faction emblem sprite for Republic (`2`) or Empire (`3`).
    pub(super) fn faction_emblem(
        &mut self,
        faction: u32,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let name = if faction == 3 {
            "emblem.empire"
        } else {
            "emblem.republic"
        };
        self.sprite(name, install, images)
    }

    /// Returns the discipline role sprite for Heal (`2`), Tank (`3`), or Damage.
    pub(super) fn role_icon(
        &mut self,
        role: i64,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let name = match role {
            2 => "role.heal",
            3 => "role.tank",
            _ => "role.damage",
        };
        self.sprite(name, install, images)
    }

    fn sprite(
        &mut self,
        name: &str,
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if self.sprites.is_none() {
            let shared = install?;
            let cut = CUT.lock().ok().and_then(|mut cut| cut.take());
            let cut = cut.unwrap_or_else(|| viewer_hud::uiart::cut_sprites(&shared.0, SHEET_ICONS));
            self.sprites = Some(viewer_hud::uiart::sprites(&cut, images));
        }
        self.sprites.as_ref().and_then(|m| m.get(name).cloned())
    }

    fn load_first(
        &mut self,
        cache_key: &str,
        paths: &[String],
        install: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if let Some(cached) = self.textures.get(cache_key) {
            return cached.clone();
        }
        let shared = install?;
        let mut loaded = None;
        for path in paths {
            if let Some(Ok(bytes)) = shared.0.read(path)
                && let Ok(img) = viewer::dds::image(&bytes)
            {
                loaded = Some(images.add(img));
                break;
            }
        }
        self.textures.insert(cache_key.to_string(), loaded.clone());
        loaded
    }
}
