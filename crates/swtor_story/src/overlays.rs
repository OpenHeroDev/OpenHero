//! The game's full-screen interface overlays (a security camera's frame, a
//! sniper scope, a fire or poison-gas haze, a newscast), as conversations
//! name them in `Fade to Overlay` / `Fade from Overlay`.
//!
//! Two tables in the install hold them: `guiOverlayScreens_Prototype` maps a
//! screen's name (`Security_Cam_Cinematic`) to its overlay type and either a
//! cinematic flag or a priority, and `guiOverlayTypes_Prototype` maps the
//! type to the movie it shows, `bwaui_overlay_<name>` (`securitycam`). The
//! HUD's overlay window loads that movie when it is turned on.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Field, Value};

/// The screens map in `guiOverlayScreens_Prototype`.
const SCREENS: u64 = 0x4000_004e_2d65_180c;
/// A screen's name, overlay type, priority and cinematic flag.
const SCREEN_NAME: u64 = 0x4000_004e_2d65_180d;
const SCREEN_TYPE: u64 = 0x4000_004e_2d65_180f;
const SCREEN_PRIORITY: u64 = 0x4000_004e_2d65_1810;
const SCREEN_CINEMATIC: u64 = 0x4000_004e_2d65_1811;
/// The type-to-movie map in `guiOverlayTypes_Prototype`.
const TYPES: u64 = 0x4000_004e_44f9_5179;

/// One overlay a conversation can fade to.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayScreen {
    /// The overlay type the HUD keys it by.
    pub kind: i64,
    /// The movie's name after `bwaui_overlay_` (`securitycam`).
    pub swf: String,
    /// Shown over a cinematic (a conversation) rather than gameplay.
    pub cinematic: bool,
    /// A gameplay overlay's priority; 0 for a cinematic one.
    pub priority: i64,
}

/// The install's overlay screens, by name, case-insensitively.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayTable {
    screens: HashMap<String, OverlayScreen>,
}

impl OverlayTable {
    /// Reads the two prototypes' fields; a screen whose type names no
    /// movie is left out.
    pub fn from_fields(screens: &[Field], types: &[Field]) -> Self {
        let mut movies = HashMap::new();
        for field in types.iter().filter(|f| f.id == TYPES) {
            if let Value::Map(entries) = &field.value {
                for (key, value) in entries {
                    if let (Value::Enum(kind) | Value::Int(kind), Value::Str(swf)) = (key, value) {
                        movies.insert(*kind, swf.clone());
                    }
                }
            }
        }
        let mut out = HashMap::new();
        for field in screens.iter().filter(|f| f.id == SCREENS) {
            let Value::Map(entries) = &field.value else {
                continue;
            };
            for (_, value) in entries {
                let Value::Object(fields) = value else {
                    continue;
                };
                let get = |id: u64| fields.iter().find(|f| f.id == id).map(|f| &f.value);
                let Some(Value::Str(name)) = get(SCREEN_NAME) else {
                    continue;
                };
                let Some(Value::Enum(kind) | Value::Int(kind)) = get(SCREEN_TYPE) else {
                    continue;
                };
                let Some(swf) = movies.get(kind) else {
                    continue;
                };
                let cinematic = matches!(get(SCREEN_CINEMATIC), Some(Value::Bool(true)));
                let priority = match get(SCREEN_PRIORITY) {
                    Some(Value::Int(p)) => *p,
                    _ => 0,
                };
                out.insert(
                    name.to_ascii_lowercase(),
                    OverlayScreen {
                        kind: *kind,
                        swf: swf.clone(),
                        cinematic,
                        priority,
                    },
                );
            }
        }
        Self { screens: out }
    }

    /// Reads both prototypes from the install.
    pub fn load(
        catalog: &swtor_world::catalog::PrototypeCatalog,
        install: &tor_vfs::Install,
    ) -> Self {
        let screens = catalog
            .fields_by_name(install, "guiOverlayScreens_Prototype")
            .map(|f| f.fields)
            .unwrap_or_default();
        let types = catalog
            .fields_by_name(install, "guiOverlayTypes_Prototype")
            .map(|f| f.fields)
            .unwrap_or_default();
        Self::from_fields(&screens, &types)
    }

    /// A table of the given screens, by name.
    pub fn from_screens(screens: impl IntoIterator<Item = (String, OverlayScreen)>) -> Self {
        Self {
            screens: screens
                .into_iter()
                .map(|(name, screen)| (name.to_ascii_lowercase(), screen))
                .collect(),
        }
    }

    /// The overlay a screen name (`Security_Cam_Cinematic`) shows.
    pub fn screen(&self, name: &str) -> Option<&OverlayScreen> {
        self.screens.get(&name.trim().to_ascii_lowercase())
    }

    pub fn len(&self) -> usize {
        self.screens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn a_screen_names_its_type_and_movie() {
        let screens = vec![field(
            SCREENS,
            Value::Map(vec![
                (
                    Value::Ref(1),
                    Value::Object(vec![
                        field(SCREEN_NAME, Value::Str("Security_Cam_Cinematic".into())),
                        field(SCREEN_TYPE, Value::Enum(7)),
                        field(SCREEN_CINEMATIC, Value::Bool(true)),
                    ]),
                ),
                (
                    Value::Ref(2),
                    Value::Object(vec![
                        field(SCREEN_NAME, Value::Str("Fire_Gameplay".into())),
                        field(SCREEN_TYPE, Value::Enum(22)),
                        field(SCREEN_PRIORITY, Value::Int(5)),
                    ]),
                ),
            ]),
        )];
        let types = vec![field(
            TYPES,
            Value::Map(vec![
                (Value::Enum(7), Value::Str("securitycam".into())),
                (Value::Enum(22), Value::Str("fire".into())),
            ]),
        )];
        let t = OverlayTable::from_fields(&screens, &types);
        assert_eq!(t.len(), 2);
        let cam = t.screen("security_cam_cinematic").unwrap();
        assert_eq!(
            (cam.kind, cam.swf.as_str(), cam.cinematic),
            (7, "securitycam", true)
        );
        let fire = t.screen("Fire_Gameplay").unwrap();
        assert_eq!((fire.cinematic, fire.priority), (false, 5));
        assert!(t.screen("Nothing").is_none());
    }
}
