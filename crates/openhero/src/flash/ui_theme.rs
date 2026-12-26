//! Shared SWTOR-modern glass UI theme for docked Bevy panels.
//!
//! Provides a unified deep-navy translucent glass palette, soft vertical and
//! radial [`BackgroundGradient`] presets, subtle [`BoxShadow`] glows, rounded
//! corner radii, reusable button, pill, input, divider, and typography helpers,
//! plus the [`SwtorWidgetMaterial`] SDF/UV shader resource for all Bevy panels
//! docked inside SWTOR Flash windows.

use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Deep translucent navy-black backdrop for docked panel interiors.
pub(crate) const PANEL_BG: Color = Color::srgba(0.012, 0.030, 0.058, 0.84);
/// Elevated translucent card and sub-panel fill.
pub(crate) const CARD_BG: Color = Color::srgba(0.018, 0.044, 0.084, 0.86);
/// Dark footer bar beneath item tiles and preview cards.
pub(crate) const CARD_FOOTER_BG: Color = Color::srgba(0.008, 0.020, 0.042, 0.90);
/// Recessed dark input field background (subtly translucent for open dropdowns).
pub(crate) const INPUT_BG: Color = Color::srgba(0.006, 0.016, 0.034, 0.88);
/// Slightly brighter input background while focused.
pub(crate) const INPUT_FOCUS_BG: Color = Color::srgba(0.014, 0.042, 0.080, 0.94);
/// Inactive filter pill / recessed tab background.
pub(crate) const PILL_BG: Color = Color::srgba(0.010, 0.024, 0.046, 0.90);
/// Active filter pill background (paired with [`pill_active_gradient`]).
pub(crate) const PILL_ACTIVE_BG: Color = Color::srgba(0.070, 0.290, 0.480, 0.94);
/// Standard list row fill.
pub(crate) const ROW_BG: Color = Color::srgba(0.014, 0.036, 0.070, 0.82);
/// Hovered list row fill.
pub(crate) const ROW_HOVER_BG: Color = Color::srgba(0.045, 0.145, 0.250, 0.90);
/// Selected list row fill (paired with [`selected_row_gradient`]).
pub(crate) const ROW_SELECTED_BG: Color = Color::srgba(0.080, 0.280, 0.460, 0.92);
/// Deep recessed well behind empty slots, scroll tracks, and socket cutouts.
pub(crate) const WELL: Color = Color::srgba(0.004, 0.010, 0.022, 0.90);

// ---------------------------------------------------------------------------
// Borders
// ---------------------------------------------------------------------------

/// Hairline separator and inactive divider color.
pub(crate) const BORDER_SUBTLE: Color = Color::srgba(0.16, 0.44, 0.66, 0.30);
/// Standard 1px steel-cyan border around cards and sub-panels.
pub(crate) const BORDER_PANEL: Color = Color::srgba(0.18, 0.54, 0.80, 0.55);
/// Luminous cyan border for active controls and focused inputs.
pub(crate) const BORDER_ACCENT: Color = Color::srgba(0.38, 0.84, 1.00, 0.90);
/// Highlighted border on pointer hover.
pub(crate) const BORDER_HOVER: Color = Color::srgba(0.58, 0.92, 1.00, 0.95);
/// Warm amber-gold border for selected outfits, primary actions, and equipped items.
pub(crate) const BORDER_GOLD: Color = Color::srgba(0.98, 0.72, 0.16, 0.92);
/// Muted crimson border for destructive actions and locked/error states.
pub(crate) const BORDER_DANGER: Color = Color::srgba(0.90, 0.34, 0.32, 0.78);
/// Hairline edge color for empty inventory/equipment slot frames.
pub(crate) const SLOT_EDGE: Color = Color::srgba(0.14, 0.42, 0.58, 0.55);
/// Dimmed slate border for disabled controls.
pub(crate) const BORDER_DISABLED: Color = Color::srgba(0.22, 0.28, 0.34, 0.45);

// ---------------------------------------------------------------------------
// Typography colors
// ---------------------------------------------------------------------------

/// High-contrast pale ice-cyan readout body text (`lightestCyan` / `fontWhite`).
pub(crate) const TEXT_PRIMARY: Color = Color::srgb(0.81, 0.95, 1.00);
/// Bright steel-cyan section headers (`lightCyan`).
pub(crate) const TEXT_HEADER_CYAN: Color = Color::srgb_u8(0x71, 0xD9, 0xFF);
/// Warm SWTOR amber-gold titles, credits, and highlighted headers (`lightAmber`).
pub(crate) const TEXT_HEADER_GOLD: Color = Color::srgb_u8(0xF5, 0xC5, 0x42);
/// Secondary labels, hints, and inactive items.
pub(crate) const TEXT_MUTED: Color = Color::srgb(0.50, 0.66, 0.78);
/// Subtle numeric counters and pagination readouts.
pub(crate) const TEXT_COUNT: Color = Color::srgb(0.62, 0.80, 0.92);
/// Error, locked-style, and unaffordable warnings.
pub(crate) const TEXT_DANGER: Color = Color::srgb(0.98, 0.46, 0.42);
/// Positive status and confirmation feedback.
pub(crate) const TEXT_SUCCESS: Color = Color::srgb(0.42, 0.88, 0.58);
/// Trivial / easy difficulty or favorable stat delta readout.
pub(crate) const TEXT_EASY: Color = Color::srgb_u8(0x63, 0xF5, 0x78);
/// Credit / currency amount text.
pub(crate) const TEXT_MONEY: Color = Color::srgb_u8(0x33, 0xFF, 0x4E);

// ---------------------------------------------------------------------------
// Corner radii & typography helpers
// ---------------------------------------------------------------------------

pub(crate) const RADIUS_SM: f32 = 3.0;
pub(crate) const RADIUS_MD: f32 = 5.0;
#[allow(dead_code)]
pub(crate) const RADIUS_LG: f32 = 7.0;
/// Minimum SWTOR Style Guide readable UI font size in logical pixels.
pub(crate) const MIN_FONT_SIZE: f32 = 14.0;

/// Clamps `px` to at least [`MIN_FONT_SIZE`] for SWTOR body/readout legibility.
pub(crate) fn font_size_clamped(px: f32) -> f32 {
    px.max(MIN_FONT_SIZE)
}

/// Builds a uniform [`BorderRadius`] in logical pixels.
pub(crate) fn radius(px: f32) -> BorderRadius {
    BorderRadius::all(Val::Px(px))
}

/// Builds a Bevy 0.19 [`TextFont`] using an optional game UI font handle.
pub(crate) fn text_font(font: Option<&Handle<Font>>, size: f32) -> TextFont {
    let mut tf = TextFont {
        font_size: FontSize::Px(size),
        ..default()
    };
    if let Some(handle) = font {
        tf.font = FontSource::Handle(handle.clone());
    }
    tf
}

/// SWTOR's subtle dark drop shadow behind UI text (`Outer glow 75% #000000`).
pub(crate) fn text_shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.0),
        color: Color::srgba(0.0, 0.0, 0.0, 0.82),
    }
}

// ---------------------------------------------------------------------------
// Button kinds & color tables
// ---------------------------------------------------------------------------

/// Semantic visual variants for buttons in docked Bevy panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    /// Highlighted steel-cyan action button.
    Primary,
    /// Standard dark-navy steel button.
    Secondary,
    /// Low-emphasis translucent button for pagination and inline icons.
    Ghost,
    /// Warm gold-accented confirmation button (Apply, New Save, Commit).
    Gold,
    /// Destructive action button (Delete, Remove, Clear).
    Danger,
}

/// Returns `(background, border, text)` colors for a [`ButtonKind`].
pub(crate) fn button_colors(kind: ButtonKind, enabled: bool) -> (Color, Color, Color) {
    if !enabled {
        return (
            Color::srgba(0.02, 0.04, 0.06, 0.65),
            BORDER_DISABLED,
            Color::srgba(0.42, 0.48, 0.54, 0.60),
        );
    }
    match kind {
        ButtonKind::Primary => (
            Color::srgba(0.03, 0.11, 0.20, 0.94),
            BORDER_ACCENT,
            TEXT_PRIMARY,
        ),
        ButtonKind::Secondary => (
            Color::srgba(0.012, 0.032, 0.060, 0.90),
            BORDER_PANEL,
            TEXT_PRIMARY,
        ),
        ButtonKind::Ghost => (
            Color::srgba(0.010, 0.026, 0.050, 0.72),
            BORDER_SUBTLE,
            TEXT_COUNT,
        ),
        ButtonKind::Gold => (
            Color::srgba(0.11, 0.085, 0.025, 0.94),
            BORDER_GOLD,
            TEXT_HEADER_GOLD,
        ),
        ButtonKind::Danger => (
            Color::srgba(0.24, 0.055, 0.065, 0.92),
            BORDER_DANGER,
            Color::srgb(1.00, 0.86, 0.85),
        ),
    }
}

/// Returns `(background, border, text)` colors for a toggle/filter pill.
pub(crate) fn pill_colors(active: bool) -> (Color, Color, Color) {
    if active {
        (PILL_ACTIVE_BG, BORDER_ACCENT, TEXT_PRIMARY)
    } else {
        (PILL_BG, BORDER_PANEL, TEXT_COUNT)
    }
}

/// Returns `(background, border)` colors for a text input box.
pub(crate) fn input_colors(focused: bool) -> (Color, Color) {
    if focused {
        (INPUT_FOCUS_BG, BORDER_ACCENT)
    } else {
        (INPUT_BG, BORDER_PANEL)
    }
}

// ---------------------------------------------------------------------------
// Gradients
// ---------------------------------------------------------------------------

/// Translucent deep navy-black vertical gradient for docked panel roots.
pub(crate) fn panel_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.016, 0.042, 0.078, 0.84), 0.0),
        ColorStop::percent(Color::srgba(0.011, 0.028, 0.054, 0.86), 55.0),
        ColorStop::percent(Color::srgba(0.008, 0.020, 0.040, 0.88), 100.0),
    ]))
}

/// Subtle translucent vertical gradient for inner cards and column panels.
pub(crate) fn card_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.024, 0.058, 0.106, 0.85), 0.0),
        ColorStop::percent(Color::srgba(0.014, 0.036, 0.070, 0.87), 100.0),
    ]))
}

/// Soft vertical header gradient tinted subtly with `accent`.
pub(crate) fn card_header_gradient(accent: Color) -> BackgroundGradient {
    let top = accent.with_alpha(0.20);
    let bottom = Color::srgba(0.012, 0.030, 0.058, 0.88);
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(top, 0.0),
        ColorStop::percent(bottom, 100.0),
    ]))
}

/// Soft radial top-center light for item tiles and 3D character preview backdrops.
pub(crate) fn tile_backdrop_gradient() -> BackgroundGradient {
    BackgroundGradient::from(RadialGradient::new(
        UiPosition::TOP,
        RadialGradientShape::FarthestCorner,
        vec![
            ColorStop::percent(Color::srgba(0.060, 0.180, 0.300, 0.88), 0.0),
            ColorStop::percent(Color::srgba(0.022, 0.060, 0.112, 0.90), 52.0),
            ColorStop::percent(Color::srgba(0.010, 0.024, 0.048, 0.92), 100.0),
        ],
    ))
}

/// Inverted SWTOR active-tab gradient that brightens toward the bottom lip.
pub(crate) fn pill_active_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.03, 0.12, 0.22, 0.94), 0.0),
        ColorStop::percent(Color::srgba(0.18, 0.56, 0.80, 0.96), 100.0),
    ]))
}

/// Vertical metallic-glass button gradient for each [`ButtonKind`].
pub(crate) fn button_gradient(kind: ButtonKind) -> BackgroundGradient {
    let (top, bottom) = match kind {
        ButtonKind::Primary => (
            Color::srgba(0.03, 0.11, 0.20, 0.94),
            Color::srgba(0.06, 0.22, 0.36, 0.96),
        ),
        ButtonKind::Secondary => (
            Color::srgba(0.012, 0.032, 0.060, 0.90),
            Color::srgba(0.022, 0.056, 0.104, 0.92),
        ),
        ButtonKind::Ghost => (
            Color::srgba(0.010, 0.026, 0.050, 0.74),
            Color::srgba(0.018, 0.042, 0.078, 0.78),
        ),
        ButtonKind::Gold => (
            Color::srgba(0.12, 0.09, 0.025, 0.94),
            Color::srgba(0.22, 0.16, 0.04, 0.96),
        ),
        ButtonKind::Danger => (
            Color::srgba(0.26, 0.065, 0.075, 0.92),
            Color::srgba(0.15, 0.035, 0.045, 0.94),
        ),
    };
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(top, 0.0),
        ColorStop::percent(bottom, 100.0),
    ]))
}

/// SWTOR cyan-white horizontal sweep gradient for selected list and slot rows.
pub(crate) fn selected_row_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::percent(Color::srgba(0.06, 0.18, 0.30, 0.88), 0.0),
        ColorStop::percent(Color::srgba(0.16, 0.52, 0.76, 0.94), 28.0),
        ColorStop::percent(Color::srgba(0.07, 0.22, 0.36, 0.88), 70.0),
        ColorStop::percent(Color::srgba(0.02, 0.07, 0.13, 0.82), 100.0),
    ]))
}

/// Warm amber vertical bevel gradient for checked checkboxes and active knobs.
pub(crate) fn amber_bevel_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(1.00, 0.86, 0.42, 0.98), 0.0),
        ColorStop::percent(Color::srgba(0.95, 0.66, 0.14, 0.96), 55.0),
        ColorStop::percent(Color::srgba(0.62, 0.38, 0.06, 0.96), 100.0),
    ]))
}

/// Ice-white-to-cyan horizontal gradient for glowing vertical scrollbar thumbs.
pub(crate) fn scrollbar_thumb_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::percent(Color::srgba(0.24, 0.72, 0.96, 0.88), 0.0),
        ColorStop::percent(Color::srgba(0.84, 0.97, 1.00, 0.98), 50.0),
        ColorStop::percent(Color::srgba(0.24, 0.72, 0.96, 0.88), 100.0),
    ]))
}

// ---------------------------------------------------------------------------
// Shadows & glows
// ---------------------------------------------------------------------------

/// Subtle cyan outer glow for active filter pills and highlighted controls.
pub(crate) fn active_pill_shadow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.28, 0.74, 0.98, 0.32),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(1.0),
        Val::Px(6.0),
    )
}

/// Soft grounding drop shadow for cards and elevated containers.
pub(crate) fn card_shadow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.0, 0.01, 0.03, 0.45),
        Val::Px(0.0),
        Val::Px(2.0),
        Val::Px(0.0),
        Val::Px(6.0),
    )
}

/// Warm subtle gold glow for selected gold-accented buttons or tiles.
pub(crate) fn gold_glow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.95, 0.78, 0.32, 0.30),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(1.0),
        Val::Px(6.0),
    )
}

/// Crisp luminous cyan outer glow for focused inputs and active tabs.
pub(crate) fn cyan_glow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.32, 0.82, 1.00, 0.36),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(1.0),
        Val::Px(7.0),
    )
}

/// Restrained steel-cyan ambient glow for resting cards and secondary panels.
pub(crate) fn muted_cyan_glow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.18, 0.54, 0.80, 0.22),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(5.0),
    )
}

/// Soft vertical cyan bloom around glowing scrollbar thumbs.
pub(crate) fn scrollbar_glow() -> BoxShadow {
    BoxShadow::new(
        Color::srgba(0.45, 0.88, 1.00, 0.42),
        Val::Px(0.0),
        Val::Px(0.0),
        Val::Px(1.0),
        Val::Px(5.0),
    )
}

// ---------------------------------------------------------------------------
// Dividers
// ---------------------------------------------------------------------------

/// Crisp 1px horizontal divider spanning full width.
pub(crate) fn divider_node() -> (Node, BackgroundColor) {
    (
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(BORDER_SUBTLE),
    )
}

/// Crisp 1px horizontal divider that fades softly at both ends with `color`.
pub(crate) fn accent_divider_node(color: Color) -> (Node, BackgroundGradient) {
    let clear = color.with_alpha(0.0);
    (
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundGradient::from(LinearGradient::to_right(vec![
            ColorStop::percent(clear, 0.0),
            ColorStop::percent(color, 20.0),
            ColorStop::percent(color, 80.0),
            ColorStop::percent(clear, 100.0),
        ])),
    )
}

// ---------------------------------------------------------------------------
// Reusable WGSL SWTOR widget material
// ---------------------------------------------------------------------------

/// Reusable SDF/UV [`UiMaterial`] backed by `swtor_widget.wgsl`.
///
/// `params.x` selects the shader mode (`0` notched card, `1` selection
/// sweep, `2` empty item slot, `3` amber checkbox, `4` amber slider thumb) and
/// `params.y` is `1` for a checked checkbox. The rest is unused.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, PartialEq)]
pub(crate) struct SwtorWidgetMaterial {
    #[uniform(0)]
    pub color: LinearRgba,
    #[uniform(1)]
    pub border_color: LinearRgba,
    #[uniform(2)]
    pub params: Vec4,
}

impl SwtorWidgetMaterial {
    /// Mode `0`: notched card / stepped row with a cut bottom-right corner and `border`.
    pub(crate) fn notched_card(border: Color) -> Self {
        Self {
            color: CARD_BG.into(),
            border_color: border.into(),
            params: Vec4::new(0.0, 1.0, 1.0, 0.0),
        }
    }

    /// Mode `1`: SWTOR horizontal cyan selection sweep.
    pub(crate) fn row_sweep() -> Self {
        Self {
            color: Color::srgba(0.14, 0.56, 0.84, 0.92).into(),
            border_color: Color::srgba(0.84, 0.97, 1.00, 1.0).into(),
            params: Vec4::new(1.0, 1.0, 1.0, 0.0),
        }
    }

    /// Mode `2`: recessed empty item slot with 4-corner inward bracket reticle.
    pub(crate) fn empty_slot() -> Self {
        Self {
            color: WELL.into(),
            border_color: SLOT_EDGE.into(),
            params: Vec4::new(2.0, 1.0, 1.0, 0.0),
        }
    }

    /// Mode `3`: inset checkbox frame, filled with an amber bevel when `checked`.
    pub(crate) fn checkbox(checked: bool) -> Self {
        Self {
            color: Color::srgba(0.96, 0.68, 0.16, 0.98).into(),
            border_color: if checked { BORDER_GOLD } else { BORDER_PANEL }.into(),
            params: Vec4::new(3.0, if checked { 1.0 } else { 0.0 }, 1.0, 0.0),
        }
    }

    /// Mode `4`: glowing circular amber slider thumb with bright center dot.
    pub(crate) fn slider_thumb() -> Self {
        Self {
            color: Color::srgba(0.98, 0.68, 0.16, 0.98).into(),
            border_color: Color::srgba(1.00, 0.96, 0.76, 1.0).into(),
            params: Vec4::new(4.0, 1.0, 1.0, 0.0),
        }
    }
}

impl UiMaterial for SwtorWidgetMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/flash/swtor_widget.wgsl".into()
    }
}

/// Shared handles to pre-built [`SwtorWidgetMaterial`] presets.
#[derive(Resource, Default, Clone)]
pub(crate) struct SwtorWidgetHandles {
    pub card_notched: Handle<SwtorWidgetMaterial>,
    pub card_notched_hover: Handle<SwtorWidgetMaterial>,
    pub row_sweep: Handle<SwtorWidgetMaterial>,
    pub empty_slot: Handle<SwtorWidgetMaterial>,
    pub checkbox_on: Handle<SwtorWidgetMaterial>,
    pub checkbox_off: Handle<SwtorWidgetMaterial>,
    pub slider_thumb: Handle<SwtorWidgetMaterial>,
}

impl SwtorWidgetHandles {
    /// The notched card, with a bright outline under the pointer.
    pub(crate) fn card(&self, lit: bool) -> &Handle<SwtorWidgetMaterial> {
        if lit {
            &self.card_notched_hover
        } else {
            &self.card_notched
        }
    }
}

/// Populates [`SwtorWidgetHandles`] once during `Startup`.
pub(crate) fn setup_widget_handles(
    mut commands: Commands,
    mut materials: ResMut<Assets<SwtorWidgetMaterial>>,
) {
    commands.insert_resource(SwtorWidgetHandles {
        card_notched: materials.add(SwtorWidgetMaterial::notched_card(BORDER_PANEL)),
        card_notched_hover: materials.add(SwtorWidgetMaterial::notched_card(BORDER_HOVER)),
        row_sweep: materials.add(SwtorWidgetMaterial::row_sweep()),
        empty_slot: materials.add(SwtorWidgetMaterial::empty_slot()),
        checkbox_on: materials.add(SwtorWidgetMaterial::checkbox(true)),
        checkbox_off: materials.add(SwtorWidgetMaterial::checkbox(false)),
        slider_thumb: materials.add(SwtorWidgetMaterial::slider_thumb()),
    });
}

/// Spawns an absolute `100% x 100%` [`MaterialNode`] overlay when `handle` is
/// `Some`, allowing UI panels and unit tests without [`SwtorWidgetHandles`] to
/// skip material overlays safely.
pub(crate) fn overlay_material(
    parent: &mut ChildSpawnerCommands,
    handle: Option<&Handle<SwtorWidgetMaterial>>,
) {
    let Some(handle) = handle else { return };
    if *handle == Handle::default() {
        return;
    }
    parent.spawn((
        MaterialNode(handle.clone()),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetId;
    use bevy::asset::uuid::Uuid;
    use bevy::render::render_resource::DownlevelFlags;
    use bevy::render::settings::WgpuFeatures;
    use bevy::shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ValidateShader};

    #[test]
    fn gradients_and_shadows_are_non_empty() {
        for g in [
            panel_gradient(),
            card_gradient(),
            card_header_gradient(TEXT_HEADER_CYAN),
            tile_backdrop_gradient(),
            pill_active_gradient(),
            button_gradient(ButtonKind::Primary),
            button_gradient(ButtonKind::Secondary),
            button_gradient(ButtonKind::Ghost),
            button_gradient(ButtonKind::Gold),
            button_gradient(ButtonKind::Danger),
            selected_row_gradient(),
            amber_bevel_gradient(),
            scrollbar_thumb_gradient(),
        ] {
            assert!(!g.0.is_empty());
            assert!(!g.0[0].is_empty());
        }
        assert!(!active_pill_shadow().0.is_empty());
        assert!(!card_shadow().0.is_empty());
        assert!(!gold_glow().0.is_empty());
        assert!(!cyan_glow().0.is_empty());
        assert!(!muted_cyan_glow().0.is_empty());
        assert!(!scrollbar_glow().0.is_empty());
    }

    #[test]
    fn button_pill_and_input_color_helpers_distinguish_states() {
        assert_ne!(
            button_colors(ButtonKind::Primary, true),
            button_colors(ButtonKind::Primary, false)
        );
        assert_ne!(pill_colors(true), pill_colors(false));
        assert_ne!(input_colors(true), input_colors(false));
        assert_eq!(radius(RADIUS_MD), BorderRadius::all(Val::Px(RADIUS_MD)));
    }

    #[test]
    fn small_text_is_raised_to_the_readable_minimum() {
        assert_eq!(font_size_clamped(10.0), MIN_FONT_SIZE);
        assert_eq!(font_size_clamped(18.0), 18.0);
    }

    #[test]
    fn a_card_under_the_pointer_looks_different() {
        let mut app = App::new();
        app.init_resource::<Assets<SwtorWidgetMaterial>>();
        app.add_systems(Startup, setup_widget_handles);
        app.update();
        let handles = app.world().resource::<SwtorWidgetHandles>();
        let assets = app.world().resource::<Assets<SwtorWidgetMaterial>>();
        let outline = |lit| assets.get(handles.card(lit)).unwrap().border_color;
        assert_eq!(outline(false), BORDER_PANEL.into());
        assert_eq!(outline(true), BORDER_HOVER.into());
    }

    #[test]
    fn swtor_widget_wgsl_compiles_and_validates() {
        fn load_stub(
            _: &(),
            source: ShaderCacheSource<'_>,
            _: &ValidateShader,
        ) -> Result<(), ShaderCacheError> {
            let ShaderCacheSource::Naga(module) = source else {
                panic!("the cache is expected to hand over assembled modules");
            };
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("invalid swtor_widget.wgsl: {}", e.emit_to_string("")));
            Ok(())
        }

        let mut cache = ShaderCache::new(
            (),
            WgpuFeatures::empty(),
            DownlevelFlags::empty(),
            load_stub,
        );
        let stub_id = AssetId::Uuid {
            uuid: Uuid::from_u128(0x5075_0000_0000_4000_8000_0000_0000_0001),
        };
        cache.set_shader(
            stub_id,
            Shader::from_wgsl(
                r#"
#define_import_path bevy_ui::ui_vertex_output
struct UiVertexOutput {
    @location(0) uv: vec2<f32>,
    @location(3) @interpolate(flat) size: vec2<f32>,
};
"#,
                "bevy_ui::ui_vertex_output",
            ),
        );
        let widget_id = AssetId::Uuid {
            uuid: Uuid::from_u128(0x5075_0000_0000_4000_8000_0000_0000_0002),
        };
        cache.set_shader(
            widget_id,
            Shader::from_wgsl(
                include_str!("swtor_widget.wgsl"),
                "openhero/flash/swtor_widget.wgsl",
            ),
        );
        if let Err(err) = cache.get(0, widget_id, &[]) {
            panic!("WGSL validation failed for swtor_widget.wgsl: {err:?}");
        }
    }
}
