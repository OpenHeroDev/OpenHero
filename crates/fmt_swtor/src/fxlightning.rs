//! The look and motion properties of a lightning node, read the way the
//! client reads them.
//!
//! Distances stay in the effect file's own units. The renderer converts them.
//! See `docs/FX-LIGHTNING-SPEC.md` for what each property does.

use std::collections::BTreeMap;

use crate::fxparam::{ColorParam, ScalarParam};

/// A lightning node's properties after the client's defaults are applied.
///
/// A property the file leaves out gets the client's default. A property the
/// file stores as an empty string has no parameter (`None`). The renderer
/// fills four of those when the node starts, as the client does.
#[derive(Debug, Clone, PartialEq)]
pub struct LightningSpec {
    pub max_radius: f32,
    pub min_radius: f32,
    pub envelope_length: f32,
    pub envelope_shape: Option<ScalarParam>,
    pub width_amt: Option<ScalarParam>,
    pub height_amt: Option<ScalarParam>,
    pub depth_amt: Option<ScalarParam>,
    /// The stored tension. The node uses `min(tension^4 + 0.01, 1)`.
    pub tension: f32,
    pub spacing: Option<ScalarParam>,
    pub recreate_time: Option<ScalarParam>,
    pub travel: Option<ScalarParam>,
    pub rotate: Option<ScalarParam>,
    pub rise: Option<ScalarParam>,
    pub simulation_influence: Option<ScalarParam>,
    pub max_width: f32,
    pub min_width: f32,
    pub tessellation_dist: f32,
    pub lightning_shape: Option<ScalarParam>,
    pub random_width_percent: Option<ScalarParam>,
    pub texture: String,
    pub tile_dist: f32,
    pub uv_scroll_rate: Option<ScalarParam>,
    pub texture_anim_timer: Option<ScalarParam>,
    pub light_name: String,
    /// The additional light's length, width and height.
    pub additional_light: [f32; 3],
    pub length_color: Option<ColorParam>,
    pub ramp_start: Option<ScalarParam>,
    pub color_range: Option<ScalarParam>,
    pub dynamic_color: Option<ColorParam>,
    /// 0 is NONE, 1 is LOW, 2 is MEDIUM, 3 is HIGH, 4 is GLOWONLY and 5 is
    /// FULLBASE_MEDIUM.
    pub bloom_mode: u8,
    pub hue_ramp: Option<ColorParam>,
    pub rotate_per_frame: bool,
    pub random_width_per_frame: bool,
    pub tile_texture: bool,
    pub uv_scroll_per_frame: bool,
    pub random_initial_uv: bool,
    pub animate_texture: bool,
    pub reset_dynamic_color_on_regenerate: bool,
    pub alpha_blend: bool,
    pub texture_hueing: bool,
    pub use_hue: bool,
}

/// Reads a bloom mode name. An unknown name gives `None`.
pub fn bloom_mode_from_name(name: &str) -> Option<u8> {
    Some(match name.trim().to_ascii_uppercase().as_str() {
        "NONE" => 0,
        "LOW" => 1,
        "MEDIUM" => 2,
        "HIGH" => 3,
        "GLOWONLY" => 4,
        "FULLBASE_MEDIUM" => 5,
        _ => return None,
    })
}

impl Default for LightningSpec {
    /// A node with no stored properties, which takes every client default.
    fn default() -> Self {
        Self::read(&BTreeMap::new())
    }
}

impl LightningSpec {
    pub fn read(m: &BTreeMap<&str, &str>) -> Self {
        let scalar = |key: &str, default: &str| -> Option<ScalarParam> {
            ScalarParam::parse(m.get(key).copied().unwrap_or(default))
        };
        let color = |key: &str, default: &str| -> Option<ColorParam> {
            ColorParam::parse(m.get(key).copied().unwrap_or(default))
        };
        let num = |key: &str, default: f32| -> f32 {
            m.get(key)
                .and_then(|s| s.trim().parse::<f32>().ok())
                .unwrap_or(default)
        };
        let flag = |key: &str, default: bool| -> bool {
            match m.get(key).map(|s| s.trim()) {
                Some(s) if s.eq_ignore_ascii_case("true") => true,
                Some(s) if s.eq_ignore_ascii_case("false") => false,
                _ => default,
            }
        };
        let text = |key: &str| m.get(key).map(|s| s.trim().to_string()).unwrap_or_default();
        Self {
            max_radius: num("_fxEnvelopeMaxRadius", 0.5),
            min_radius: num("_fxEnvelopeMinRadius", 0.1),
            envelope_length: num("_fxEnvelopeLength", 5.0),
            envelope_shape: scalar("_fxEnvelopeShape", "0"),
            width_amt: scalar("_fxEnvelopeWidthAmt", "1"),
            height_amt: scalar("_fxEnvelopeHeightAmt", "1"),
            depth_amt: scalar("_fxEnvelopeDepthAmt", "1"),
            tension: num("_fxCPointTension", 1.0),
            spacing: scalar("_fxCPointSpacing", "1"),
            recreate_time: scalar("_fxCPointRecreateTime", "0"),
            travel: scalar("_fxCPointTravelDistPerSec", "0"),
            rotate: scalar("_fxCPointRotateDegPerSec", "0"),
            rise: scalar("_fxCPointRisePerSec", "0"),
            simulation_influence: scalar("_fxCPointSimulationInfluence", "1"),
            max_width: num("_fxLightningMaxWidth", 0.05),
            min_width: num("_fxLightningMinWidth", 0.025),
            tessellation_dist: num("_fxTessellationDist", 0.1),
            lightning_shape: scalar("_fxLightningShape", "1"),
            random_width_percent: scalar("_fxLightningRandomWidthPercent", "0"),
            texture: text("_fxTextureName"),
            tile_dist: num("_fxTextureTileDist", 1.0),
            uv_scroll_rate: scalar("_fxUVScrollRate", "0"),
            texture_anim_timer: scalar("_fxTextureAnimationTimer", "0"),
            light_name: text("_fxLightName"),
            additional_light: [
                num("_fxAdditionalLightLength", 0.0),
                num("_fxAdditionalLightWidth", 0.0),
                num("_fxAdditionalLightHeight", 0.0),
            ],
            length_color: color("_fxLightningLengthColor", "<1,1,1>"),
            ramp_start: scalar("_fxLightningLengthColorRampStart", "0"),
            color_range: scalar("_fxLightningLengthColorRange", "1"),
            dynamic_color: color("_fxLightningDynamicColor", "<1,1,1>"),
            bloom_mode: m
                .get("_fxBloomMode")
                .and_then(|s| bloom_mode_from_name(s))
                .unwrap_or(3),
            hue_ramp: m
                .get("_fxTextureHueRamp")
                .and_then(|s| ColorParam::parse(s)),
            rotate_per_frame: flag("_fxEvalCPointRotatePerFrame", true),
            random_width_per_frame: flag("_fxEvalLightningRandomWidthPerFrame", true),
            tile_texture: flag("_fxTileTexture", true),
            uv_scroll_per_frame: flag("_fxEvalUVScrollRatePerFrame", true),
            random_initial_uv: flag("_fxRandomInitialUV", true),
            animate_texture: flag("_fxAnimateTexture", false),
            reset_dynamic_color_on_regenerate: flag(
                "_fxResetDynamicColorAtCPointRegenerate",
                false,
            ),
            alpha_blend: flag("_fxUseAlphaBlend", false),
            texture_hueing: flag("_fxUseTextureHueing", false),
            use_hue: flag("_fxUseHue", false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_properties_take_client_defaults_and_empty_ones_take_none() {
        let mut m = BTreeMap::new();
        m.insert("_fxCPointRotateDegPerSec", "");
        let s = LightningSpec::read(&m);
        assert_eq!(s.max_radius, 0.5);
        assert_eq!(s.envelope_length, 5.0);
        assert_eq!(s.bloom_mode, 3);
        assert!(s.rotate.is_none());
        assert!(s.spacing.is_some());
        assert!(s.rotate_per_frame && s.random_initial_uv && !s.alpha_blend);
    }

    #[test]
    fn reads_shapes_perlin_axes_additional_light_and_hue_flags() {
        let mut m = BTreeMap::new();
        m.insert("_fxEnvelopeShape", "[0:0.1:L][1:1.0:L]O");
        m.insert(
            "_fxLightningShape",
            "P(2)<0.2,0.8,T(1.0),X(0.5),Y(0.25),0.0>",
        );
        m.insert("_fxAdditionalLightLength", "1.5");
        m.insert("_fxAdditionalLightWidth", "0.75");
        m.insert("_fxAdditionalLightHeight", "0.5");
        m.insert("_fxTileTexture", "false");
        m.insert("_fxUseAlphaBlend", "true");
        m.insert("_fxUseHue", "true");
        m.insert("_fxUseTextureHueing", "true");
        m.insert("_fxTextureHueRamp", "[0:#0,0,1,1:L][1:#1,1,1,1:L]O");
        let s = LightningSpec::read(&m);
        assert!(s.envelope_shape.is_some());
        match &s.lightning_shape {
            Some(ScalarParam::Perlin(p)) => {
                assert_eq!(p.octaves, 2);
                assert_eq!(p.use_time, [true, false, false]);
                assert_eq!(p.scale, [1.0, 0.5, 0.25]);
            }
            other => panic!("expected Perlin lightning_shape, got {other:?}"),
        }
        assert_eq!(s.additional_light, [1.5, 0.75, 0.5]);
        assert!(!s.tile_texture);
        assert!(s.alpha_blend);
        assert!(s.use_hue);
        assert!(s.texture_hueing);
        assert!(s.hue_ramp.is_some());
    }
}
