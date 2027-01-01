//! Shared SWTOR-modern glass UI theme for docked Bevy panels.
//!
//! Provides a unified dark-navy glass palette, soft vertical and radial
//! [`BackgroundGradient`] presets, subtle [`BoxShadow`] glows, rounded corner
//! radii, and reusable button, pill, input, divider, and typography helpers for
//! all Bevy panels docked inside SWTOR Flash windows.

use bevy::prelude::*;

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Deep translucent navy backdrop for docked panel interiors.
pub(crate) const PANEL_BG: Color = Color::srgba(0.028, 0.062, 0.108, 0.96);
/// Elevated card and sub-panel fill.
pub(crate) const CARD_BG: Color = Color::srgba(0.044, 0.094, 0.156, 0.94);
/// Dark footer bar beneath item tiles and preview cards.
pub(crate) const CARD_FOOTER_BG: Color = Color::srgba(0.018, 0.042, 0.078, 0.96);
/// Recessed dark input field background.
pub(crate) const INPUT_BG: Color = Color::srgba(0.014, 0.032, 0.060, 0.96);
/// Slightly brighter input background while focused.
pub(crate) const INPUT_FOCUS_BG: Color = Color::srgba(0.022, 0.056, 0.102, 0.98);
/// Inactive filter pill background.
pub(crate) const PILL_BG: Color = Color::srgba(0.052, 0.112, 0.184, 0.92);
/// Active filter pill background (paired with [`pill_active_gradient`]).
pub(crate) const PILL_ACTIVE_BG: Color = Color::srgba(0.105, 0.295, 0.455, 0.96);
/// Standard list row fill.
pub(crate) const ROW_BG: Color = Color::srgba(0.042, 0.088, 0.146, 0.88);
/// Hovered list row fill.
pub(crate) const ROW_HOVER_BG: Color = Color::srgba(0.072, 0.156, 0.248, 0.94);
/// Selected list row fill (paired with [`selected_row_gradient`]).
pub(crate) const ROW_SELECTED_BG: Color = Color::srgba(0.115, 0.285, 0.435, 0.96);

// ---------------------------------------------------------------------------
// Borders
// ---------------------------------------------------------------------------

/// Hairline separator and inactive divider color.
pub(crate) const BORDER_SUBTLE: Color = Color::srgba(0.24, 0.48, 0.70, 0.26);
/// Standard 1px steel-cyan border around cards and sub-panels.
pub(crate) const BORDER_PANEL: Color = Color::srgba(0.25, 0.56, 0.80, 0.48);
/// Luminous cyan border for active controls and focused inputs.
pub(crate) const BORDER_ACCENT: Color = Color::srgba(0.36, 0.78, 0.98, 0.82);
/// Highlighted border on pointer hover.
pub(crate) const BORDER_HOVER: Color = Color::srgba(0.48, 0.84, 1.00, 0.88);
/// Warm gold border for selected outfits, primary actions, and equipped items.
pub(crate) const BORDER_GOLD: Color = Color::srgba(0.92, 0.76, 0.34, 0.84);
/// Muted crimson border for destructive actions and locked/error states.
pub(crate) const BORDER_DANGER: Color = Color::srgba(0.90, 0.34, 0.32, 0.78);

// ---------------------------------------------------------------------------
// Typography colors
// ---------------------------------------------------------------------------

/// High-contrast primary body text.
pub(crate) const TEXT_PRIMARY: Color = Color::srgb(0.93, 0.97, 1.00);
/// Bright steel-cyan section headers.
pub(crate) const TEXT_HEADER_CYAN: Color = Color::srgb(0.54, 0.84, 0.98);
/// Warm SWTOR gold titles, credits, and highlighted headers.
pub(crate) const TEXT_HEADER_GOLD: Color = Color::srgb(0.95, 0.81, 0.38);
/// Secondary labels, hints, and inactive items.
pub(crate) const TEXT_MUTED: Color = Color::srgb(0.54, 0.66, 0.76);
/// Subtle numeric counters and pagination readouts.
pub(crate) const TEXT_COUNT: Color = Color::srgb(0.64, 0.78, 0.90);
/// Error, locked-style, and unaffordable warnings.
pub(crate) const TEXT_DANGER: Color = Color::srgb(0.98, 0.46, 0.42);
/// Positive status and confirmation feedback.
pub(crate) const TEXT_SUCCESS: Color = Color::srgb(0.42, 0.88, 0.58);

// ---------------------------------------------------------------------------
// The two sides of the Force
// ---------------------------------------------------------------------------

/// Light side standing and choices.
pub(crate) const LIGHT_SIDE: Color = Color::srgb(0.15, 0.50, 0.95);
/// Dark side standing and choices.
pub(crate) const DARK_SIDE: Color = Color::srgb(0.88, 0.16, 0.18);

// ---------------------------------------------------------------------------
// Corner radii (logical px)
// ---------------------------------------------------------------------------

pub(crate) const RADIUS_SM: f32 = 3.0;
pub(crate) const RADIUS_MD: f32 = 5.0;
#[allow(dead_code)]
pub(crate) const RADIUS_LG: f32 = 7.0;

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
            Color::srgba(0.032, 0.064, 0.104, 0.72),
            Color::srgba(0.24, 0.44, 0.62, 0.22),
            Color::srgba(0.50, 0.60, 0.70, 0.55),
        );
    }
    match kind {
        ButtonKind::Primary => (
            Color::srgba(0.11, 0.30, 0.47, 0.96),
            BORDER_ACCENT,
            TEXT_PRIMARY,
        ),
        ButtonKind::Secondary => (
            Color::srgba(0.062, 0.136, 0.224, 0.94),
            BORDER_PANEL,
            TEXT_PRIMARY,
        ),
        ButtonKind::Ghost => (
            Color::srgba(0.038, 0.082, 0.138, 0.78),
            BORDER_SUBTLE,
            TEXT_COUNT,
        ),
        ButtonKind::Gold => (
            Color::srgba(0.19, 0.17, 0.09, 0.96),
            BORDER_GOLD,
            TEXT_HEADER_GOLD,
        ),
        ButtonKind::Danger => (
            Color::srgba(0.28, 0.085, 0.095, 0.94),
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

/// Soft vertical dark-navy to deep-slate gradient for docked panel roots.
pub(crate) fn panel_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.038, 0.086, 0.148, 0.97), 0.0),
        ColorStop::percent(Color::srgba(0.024, 0.056, 0.100, 0.97), 55.0),
        ColorStop::percent(Color::srgba(0.016, 0.038, 0.072, 0.98), 100.0),
    ]))
}

/// Subtle top-lit vertical gradient for inner cards and column panels.
pub(crate) fn card_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.056, 0.122, 0.198, 0.94), 0.0),
        ColorStop::percent(Color::srgba(0.034, 0.076, 0.132, 0.94), 100.0),
    ]))
}

/// Soft vertical header gradient tinted subtly with `accent`.
pub(crate) fn card_header_gradient(accent: Color) -> BackgroundGradient {
    let top = accent.with_alpha(0.20);
    let bottom = Color::srgba(0.028, 0.064, 0.112, 0.92);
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
            ColorStop::percent(Color::srgba(0.11, 0.25, 0.40, 0.92), 0.0),
            ColorStop::percent(Color::srgba(0.048, 0.108, 0.178, 0.94), 52.0),
            ColorStop::percent(Color::srgba(0.022, 0.050, 0.092, 0.96), 100.0),
        ],
    ))
}

/// Luminous cyan-navy gradient for active filter pills and selected tabs.
pub(crate) fn pill_active_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(Color::srgba(0.16, 0.42, 0.62, 0.96), 0.0),
        ColorStop::percent(Color::srgba(0.09, 0.25, 0.40, 0.96), 100.0),
    ]))
}

/// Vertical metallic-glass button gradient for each [`ButtonKind`].
pub(crate) fn button_gradient(kind: ButtonKind) -> BackgroundGradient {
    let (top, bottom) = match kind {
        ButtonKind::Primary => (
            Color::srgba(0.15, 0.39, 0.59, 0.96),
            Color::srgba(0.08, 0.22, 0.36, 0.96),
        ),
        ButtonKind::Secondary => (
            Color::srgba(0.084, 0.176, 0.280, 0.95),
            Color::srgba(0.048, 0.108, 0.184, 0.95),
        ),
        ButtonKind::Ghost => (
            Color::srgba(0.052, 0.108, 0.176, 0.80),
            Color::srgba(0.030, 0.066, 0.114, 0.80),
        ),
        ButtonKind::Gold => (
            Color::srgba(0.28, 0.24, 0.11, 0.96),
            Color::srgba(0.14, 0.12, 0.06, 0.96),
        ),
        ButtonKind::Danger => (
            Color::srgba(0.36, 0.11, 0.12, 0.95),
            Color::srgba(0.20, 0.06, 0.07, 0.95),
        ),
    };
    BackgroundGradient::from(LinearGradient::to_bottom(vec![
        ColorStop::percent(top, 0.0),
        ColorStop::percent(bottom, 100.0),
    ]))
}

/// Soft left-to-right highlight gradient for selected list and slot rows.
pub(crate) fn selected_row_gradient() -> BackgroundGradient {
    BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::percent(Color::srgba(0.15, 0.38, 0.58, 0.96), 0.0),
        ColorStop::percent(Color::srgba(0.09, 0.24, 0.38, 0.94), 65.0),
        ColorStop::percent(Color::srgba(0.06, 0.16, 0.26, 0.92), 100.0),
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

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            assert!(!g.0.is_empty());
            assert!(!g.0[0].is_empty());
        }
        assert!(!active_pill_shadow().0.is_empty());
        assert!(!card_shadow().0.is_empty());
        assert!(!gold_glow().0.is_empty());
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
}
