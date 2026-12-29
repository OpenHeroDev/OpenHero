//! The HUD for the OpenHero program: one model built from the game each
//! frame, and the Bevy UI that draws it.
//!
//! Formatting and the model live here so they can be tested without a
//! window, as `options` and `talk` are. The viewer builds a [`Model`] from
//! its `Game` and calls [`apply`]; [`spawn`] creates the panels once.
//!
//! The HUD shows only what the game already knows: the sim's health,
//! resource, cooldowns and refusals, the rotation's suggestion, the buffs
//! and the enemies' casts. It never changes a rule.
//!
//! [`HudPlugin`] puts the UI scaling and the conversation-choice clicks in
//! the HUD stage, in [`HudSet`], before the program's own HUD system.
//!
//! The program still builds the [`Model`] from its game state, because that
//! gathers abilities, threats and names from many parts of the program.
//! This crate also scales the UI to the window and turns mouse clicks on
//! the conversation choices into a picked reply.

use bevy::prelude::*;
use bevy::ui::UiScale;
use bevy::window::PrimaryWindow;
use viewer::options::ROWS;

mod apply;
mod model;
mod spawn;
mod style;
mod talk;
#[cfg(test)]
mod tests;
pub mod uiart;

pub use apply::apply;
pub use model::{
    CREATOR_ROWS, Cast, CastKind, CreatorPanel, Defeat, Kind, Menu, Model, Part, PickList, Slot,
    SlotState, Talk, TalkChoice, Target, WheelArea,
};
pub use spawn::spawn;
pub use talk::{TalkScene, talk_pointer, wheel_reply};

/// Twelve bar abilities and the basic attack.
pub const SLOTS: usize = 13;

/// Room for options' header, rows and note.
pub const MENU_ROWS: usize = ROWS.len() + 4;

/// The rows the options window shows at once. The list is paged rather than
/// scrolled, so every row can be reached on any screen: at the HUD's scale a
/// 4K screen shows a little over two thirds of the window's rows, and the
/// header keeps its place above the page.
pub const MENU_PAGE: usize = 16;

/// SWTOR's wheel has three wedges. OpenHero mirrors another three on the far
/// side, Mass Effect style, for conversations with more replies.
pub const WHEEL_SIDE: usize = 3;
pub const WHEEL_CHOICES: usize = WHEEL_SIDE * 2;
/// The wheel's on-screen box and the hub's place in it.
pub const WHEEL_BOX: [f32; 2] = [620.0, 148.0];
pub const WHEEL_HUB: [f32; 2] = [310.0, 74.0];

/// The HUD is laid out for 1280×720. Scale it with the window, within
/// limits, so panels keep their proportions on a Steam Deck or a 4K screen.
pub fn hud_scale(width: f32, height: f32) -> f32 {
    (width / 1280.0).min(height / 720.0).clamp(0.5, 4.0)
}

/// The screen the GUI profile places its elements on, and the screen the HUD
/// lays itself out on. Both are 16:9, so an offset or a size the profile gives
/// is two thirds of its number in the layout, and the HUD's own scaling takes
/// it the rest of the way to the window.
pub const PROFILE_SCREEN: (f32, f32) = (1920.0, 1080.0);
pub const LAYOUT_SCREEN: (f32, f32) = (1280.0, 720.0);

/// A length in the profile's pixels, in the HUD's own layout pixels.
pub fn profile_scale() -> f32 {
    LAYOUT_SCREEN.0 / PROFILE_SCREEN.0
}

/// Where an element the profile places sits in the HUD's layout: its left edge
/// and the gap under its bottom edge, in layout pixels. The element is centred
/// on the anchor's x and stands on the anchor's y, so anchor 8 at -245, -41
/// puts a 342 wide frame half of that to the left of the screen's middle, with
/// its bottom edge 41 profile pixels above the bottom of the screen.
pub fn placed(element: &swtor_world::ui::Element, width: f32) -> (f32, f32) {
    let (x, y) = element.place(PROFILE_SCREEN);
    let scale = profile_scale();
    (x * scale - width / 2.0, (PROFILE_SCREEN.1 - y) * scale)
}

/// Formats an ability refusal into a concise player-facing banner line.
pub fn format_refusal_banner(ability: &str, reason: &str) -> String {
    if ability.is_empty() {
        reason.to_string()
    } else {
        format!("{ability}: {reason}")
    }
}

/// Milliseconds as seconds, one decimal.
pub fn seconds(ms: u64) -> String {
    format!("{:.1}", ms as f32 / 1000.0)
}

/// A fraction (0 to 1) as a bar width, clamped.
pub fn fill(fraction: f32) -> f32 {
    fraction.clamp(0.0, 1.0) * 100.0
}

/// Metres between two sim positions (the sim keeps centimetres).
pub fn distance(a: [i32; 3], b: [i32; 3]) -> f32 {
    let d: i64 = (0..3).map(|i| (a[i] as i64 - b[i] as i64).pow(2)).sum();
    (d as f32).sqrt() / 100.0
}

/// The display scale to use in place of the system's `base`, for a window of
/// `width` by `height` real pixels. The windows are laid out for at least
/// `LAYOUT_SCREEN`, so the scale never leaves them less room than that. A
/// Steam Deck's small screen reports about 2, which left 614 by 384.
pub fn display_scale(base: f32, width: f32, height: f32) -> f32 {
    let room = (width / LAYOUT_SCREEN.0).min(height / LAYOUT_SCREEN.1);
    base.min(room.max(1.0))
}

/// Keep the HUD's proportions on any window shape. The layout is drawn for
/// 1280×720; `UiScale` scales its pixels without touching its anchors.
pub fn fit_ui(mut window: Query<&mut Window, With<PrimaryWindow>>, mut scale: ResMut<UiScale>) {
    let Ok(mut window) = window.single_mut() else {
        return;
    };
    let base = window.resolution.base_scale_factor();
    let shown = display_scale(
        base,
        window.physical_width() as f32,
        window.physical_height() as f32,
    );
    // Written only when it changes: a write marks the window as changed.
    let want = (shown < base - 0.001).then_some(shown);
    if window.resolution.scale_factor_override() != want {
        info!("display scale: the system's is {base:.2}, using {shown:.2}");
        window.resolution.set_scale_factor_override(want);
    }
    let target = hud_scale(window.width(), window.height());
    if (scale.0 - target).abs() > 0.001 {
        scale.0 = target;
    }
}

/// The HUD crate's own systems. The program runs its HUD system after them.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HudSet;

/// Puts the UI scaling and the conversation-choice clicks in the HUD stage.
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (fit_ui, talk_pointer)
                .chain()
                .in_set(viewer::Stage::Hud)
                .in_set(HudSet),
        );
    }
}
