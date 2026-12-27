//! Effect hue table (`/resources/server/tbl/fxhuecolors.tbl`) and gradient
//! conversion to the four `ParticleHue0..3` shader constants.

use std::collections::HashMap;

use fmt_swtor::fxspec::{Curve, parse_color_curve};

/// Archive path for SWTOR's effect hue table.
pub const FX_HUE_COLORS_PATH: &str = "/resources/server/tbl/fxhuecolors.tbl";

/// Named effect hue curves loaded from `fxhuecolors.tbl`.
#[derive(Debug, Clone, Default)]
pub struct FxHueTable {
    by_name: HashMap<String, Curve<[f32; 4]>>,
}

impl FxHueTable {
    /// Loads `/resources/server/tbl/fxhuecolors.tbl` from the install, returning
    /// an empty table if the file is absent or cannot be read.
    pub fn load(install: &tor_vfs::Install) -> Self {
        let Some(Ok(bytes)) = install.read(FX_HUE_COLORS_PATH) else {
            return Self::default();
        };
        Self::parse(&bytes)
    }

    /// Parses the UTF-16LE or UTF-8 XML body of `fxhuecolors.tbl`.
    pub fn parse(bytes: &[u8]) -> Self {
        let text = decode_tbl_text(bytes);
        let mut by_name = HashMap::new();
        let mut rest = text.as_str();
        while let Some(row_start) = rest.find("<Row>") {
            let after_start = &rest[row_start + 5..];
            let Some(row_end) = after_start.find("</Row>") else {
                break;
            };
            let row = &after_start[..row_end];
            if let (Some(name), Some(grad)) =
                (tag_text(row, "HueName"), tag_text(row, "HueGradient"))
                && let Some(curve) = parse_color_curve(grad.trim())
            {
                by_name.insert(name.trim().to_ascii_uppercase(), curve);
            }
            rest = &after_start[row_end + 6..];
        }
        Self { by_name }
    }

    /// Looks up a hue gradient by name (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&Curve<[f32; 4]>> {
        let key = name.trim().to_ascii_uppercase();
        self.by_name.get(&key)
    }

    /// Returns the number of parsed hue entries.
    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// Returns true if the table contains no entries.
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// Converts a hue gradient curve into the four `[r, g, b, t]` stops used by
/// `ParticleHue0..3`. When the curve has more than four keyframes, the first
/// keyframe is skipped and stops are kept strictly increasing in `t`.
pub fn gradient_to_particle_hues(curve: &Curve<[f32; 4]>) -> [[f32; 4]; 4] {
    if curve.keys.is_empty() {
        return [
            [0.0, 0.0, 0.0, 0.0],
            [0.25, 0.25, 0.25, 0.25],
            [0.5, 0.5, 0.5, 0.5],
            [0.75, 0.75, 0.75, 0.75],
        ];
    }
    let keys = if curve.keys.len() > 4 {
        &curve.keys[1..]
    } else {
        &curve.keys[..]
    };
    let mut out = [[0.0f32; 4]; 4];
    let mut prev_t = -1.0f32;
    let mut last = keys[0];
    for (i, slot) in out.iter_mut().enumerate() {
        let kf = keys.get(i).copied().unwrap_or(last);
        last = kf;
        let mut t = kf.t;
        if i == 0 {
            if t <= -1.0 {
                t = -0.999;
            }
        } else if t <= prev_t {
            t = (f64::from(prev_t) + 0.001) as f32;
        }
        prev_t = t;
        *slot = [kf.value[0], kf.value[1], kf.value[2], t];
    }
    out
}

/// Samples a representative RGB light color from a hue gradient.
///
/// Standard crystal gradients have their colored aura around `t = 0.5`.
/// Black-core and black-outline crystals place `[0, 0, 0]` near the middle of
/// the curve, so when `t = 0.5` is dark (`max < 0.25`) we pick the brightest
/// sample along the gradient instead of casting zero light.
pub fn gradient_light_rgb(curve: &Curve<[f32; 4]>) -> [f32; 3] {
    let mid = curve.sample(0.5);
    let mid_rgb = [mid[0].max(0.0), mid[1].max(0.0), mid[2].max(0.0)];
    let mid_peak = mid_rgb[0].max(mid_rgb[1]).max(mid_rgb[2]);
    if mid_peak >= 0.25 {
        return mid_rgb;
    }
    let mut best = mid_rgb;
    let mut best_peak = mid_peak;
    for t in [0.05, 0.15, 0.25, 0.35, 0.65, 0.75, 0.85, 0.95] {
        let s = curve.sample(t);
        let rgb = [s[0].max(0.0), s[1].max(0.0), s[2].max(0.0)];
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if peak > best_peak {
            best_peak = peak;
            best = rgb;
        }
    }
    best
}

fn tag_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

fn decode_tbl_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fxhuecolors_rows_and_packs_four_stops() {
        let xml = r#"<DataTable><Table><Rows>
            <Row><HueName>AMETHYST</HueName><HueGradient>[.0:#.222,.005,.455,1.0:O][.256:#.367,.312,.568,1.0:L][.567:#.619,.432,.988,1.0:L][1.0:#1.0,1.0,1.0,1.0:L]O</HueGradient></Row>
            <Row><HueName>FIVE_STOPS</HueName><HueGradient>[.0:#0.1,0.0,0.0,1.0:L][.2:#0.2,0.0,0.0,1.0:L][.5:#0.5,0.0,0.0,1.0:L][.8:#0.8,0.0,0.0,1.0:L][1.0:#1.0,1.0,1.0,1.0:L]O</HueGradient></Row>
        </Rows></Table></DataTable>"#;
        let tbl = FxHueTable::parse(xml.as_bytes());
        assert_eq!(tbl.len(), 2);

        let amethyst = tbl.get("amethyst").expect("AMETHYST present");
        let stops = gradient_to_particle_hues(amethyst);
        assert!((stops[0][0] - 0.222).abs() < 1e-4);
        assert!((stops[0][3] - 0.0).abs() < 1e-4);
        assert!((stops[1][3] - 0.256).abs() < 1e-4);
        assert!((stops[2][3] - 0.567).abs() < 1e-4);
        assert!((stops[3][3] - 1.0).abs() < 1e-4);

        let five = tbl.get("FIVE_STOPS").expect("FIVE_STOPS present");
        let five_stops = gradient_to_particle_hues(five);
        // More than 4 keyframes skips the first keyframe (.0) and starts at .2.
        assert!((five_stops[0][3] - 0.2).abs() < 1e-4);
        assert!((five_stops[3][3] - 1.0).abs() < 1e-4);

        // Negative stop-0 values stay negative (clamped only above -1.0) and duplicate times step by +0.001.
        let neg_curve = fmt_swtor::fxspec::parse_color_curve(
            "[-1.0:#0.1,0.2,0.3,1.0:L][-0.5:#0.4,0.5,0.6,1.0:L][-0.5:#0.7,0.8,0.9,1.0:L][1.0:#1.0,1.0,1.0,1.0:L]O",
        )
        .expect("parse negative-stop curve");
        let neg_stops = gradient_to_particle_hues(&neg_curve);
        assert!(
            (neg_stops[0][3] - (-0.999)).abs() < 1e-5,
            "got {}",
            neg_stops[0][3]
        );
        assert!(
            (neg_stops[1][3] - (-0.5)).abs() < 1e-5,
            "got {}",
            neg_stops[1][3]
        );
        assert!(
            (neg_stops[2][3] - (-0.499)).abs() < 1e-5,
            "expected -0.499, got {}",
            neg_stops[2][3]
        );
        assert!((neg_stops[3][3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn loads_live_fxhuecolors_table() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let tbl = FxHueTable::load(&install);
        assert!(
            tbl.len() >= 150,
            "expected >=150 hue rows, got {}",
            tbl.len()
        );
        assert!(tbl.get("AMETHYST").is_some());
        assert!(tbl.get("RED").is_some());
        assert!(tbl.get("BLUE").is_some());
    }
}
