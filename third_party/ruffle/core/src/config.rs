use std::fmt;
use std::str::FromStr;

/// Controls whether the content is letterboxed or pillarboxed when the
/// player's aspect ratio does not match the movie's aspect ratio.
///
/// When letterboxed, black bars will be rendered around the exterior
/// margins of the content.
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename = "letterbox")
)]
pub enum Letterbox {
    /// The content will never be letterboxed.
    #[cfg_attr(feature = "serde", serde(rename = "off"))]
    Off,

    /// The content will only be letterboxed if the content is running fullscreen.
    #[cfg_attr(feature = "serde", serde(rename = "fullscreen"))]
    Fullscreen,

    /// The content will always be letterboxed.
    #[cfg_attr(feature = "serde", serde(rename = "on"))]
    On,
}

impl fmt::Display for Letterbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Letterbox::Off => "off",
            Letterbox::Fullscreen => "fullscreen",
            Letterbox::On => "on",
        })
    }
}

pub struct ParseEnumError;

impl FromStr for Letterbox {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let letterbox = match s {
            "off" => Letterbox::Off,
            "fullscreen" => Letterbox::Fullscreen,
            "on" => Letterbox::On,
            _ => return Err(ParseEnumError),
        };
        Ok(letterbox)
    }
}

/// The networking API access mode of the Ruffle player.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NetworkingAccessMode {
    /// All networking APIs are permitted in the SWF file.
    #[cfg_attr(feature = "serde", serde(rename = "all"))]
    All,

    /// The SWF file may not call browser navigation or browser interaction APIs.
    ///
    /// The APIs getURL(), navigateToURL(), fscommand() and ExternalInterface.call()
    /// are prevented in this mode.
    #[cfg_attr(feature = "serde", serde(rename = "internal"))]
    Internal,

    /// The SWF file may not call browser navigation or browser interaction APIs
    /// and it cannot use any SWF-to-SWF communication APIs.
    ///
    /// Additionally to the ones in internal mode, the APIs sendToURL(),
    /// FileReference.download(), FileReference.upload(), Loader.load(),
    /// LocalConnection.connect(), LocalConnection.send(), NetConnection.connect(),
    /// NetStream.play(), Security.loadPolicyFile(), SharedObject.getLocal(),
    /// SharedObject.getRemote(), Socket.connect(), Sound.load(), URLLoader.load(),
    /// URLStream.load() and XMLSocket.connect() are prevented in this mode.
    ///
    /// This mode is not implemented yet.
    #[cfg_attr(feature = "serde", serde(rename = "none"))]
    None,
}

/// Per-Player Scaleform GFx compatibility switches (FA-41).
/// Replaces process-wide `SCALEFORM_*` statics so concurrent `Player` instances
/// (such as character select, HUD, nameplates, and custom menus) never interfere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScaleformConfig {
    /// Run a loaded AVM1 movie's first frame before `onLoadComplete` (Scaleform load order).
    pub load_order: bool,
    /// Exclude invisible children from `_width` / `_height` bounds measurement globally.
    pub visible_bounds: bool,
    /// Instance names measured with visible-only bounds when `visible_bounds` is false.
    pub visible_bounds_clips: Vec<String>,
    /// Composite cached filtered groups whose content is all-additive using Add blend.
    pub additive_groups: bool,
    /// Capture Multiply-blended shapes/clips into the per-Player multiply tint instead of drawing them.
    pub multiply_to_host: bool,
    /// Preserve destination alpha on `BlendMode::Add` draws (passed to `RenderBackend`).
    pub add_keeps_alpha: bool,
    /// How large the player wants SWTOR's own windows.
    pub window_sizes: crate::window_sizes::WindowSizes,
}

impl ScaleformConfig {
    /// Returns whether a clip of `name` should exclude invisible children from bounds.
    pub fn measures_visible_only(&self, name: Option<&ruffle_wstr::WStr>) -> bool {
        if self.visible_bounds {
            return true;
        }
        if self.visible_bounds_clips.is_empty() {
            return false;
        }
        let Some(name) = name else {
            return false;
        };
        self.visible_bounds_clips
            .iter()
            .any(|n| name == ruffle_wstr::WStr::from_units(n.as_bytes()))
    }
}
