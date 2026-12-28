//! SWTOR's material files (`resources/art/shaders/materials/*.mat`), and
//! the texture maps they give a KJK mesh.
//!
//! A `.mat` file is XML. Its root element holds a few plain fields and a
//! list of inputs:
//!
//! - `Derived`: the shader the material uses (`Uber`, `Creature`,
//!   `Garment`, `SkinB`, `Eye`, `HairC`, `EmissiveOnly`, `AnimatedUV`, and
//!   others).
//! - `AlphaMode`: `None`, `Test` or `Blend`, and `Full`, which blends too
//!   (Tython's sky mountains, `tyt_skyscene_mountains`, whose cut-out
//!   silhouettes drew as solid cards while `Full` read as opaque). A tested
//!   or blended material takes its opacity from the red channel of its
//!   RotationMap.
//! - `AlphaTestValue`: the cut-off of a tested material.
//! - `IsTwoSided`: whether both faces are drawn.
//! - Each `input` has a `semantic` (its name, such as `DiffuseMap`), a
//!   `type` (`texture`, `float`, a vector, a boolean) and a `value`.
//!   A texture's value is a path under `resources` without the `.dds`
//!   extension, written with backslashes.
//!
//! The layout follows the SWTOR Slicers' wiki, described in our own words.
//! The way vectors are written in `value` is not documented there, so the
//! reader takes numbers split by commas, spaces or both [verify]. The
//! palette inputs' names are also from the wiki's descriptions and are
//! matched without regard to case [verify].
//!
//! [`Material::surface_maps`] gives the mesh's texture maps in the shape of
//! KJK's `asset_odyssey::model::SurfaceMaps`, [`Material::wrinkles`] its
//! animated wrinkle maps, and [`Material::palette`] its recolouring.

use std::fmt;

/// Why a material file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatError(pub String);

impl fmt::Display for MatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "material file: {}", self.0)
    }
}

impl std::error::Error for MatError {}

/// An XML element: its name, its text and its child elements. Attributes
/// are not kept, because `.mat` files keep everything in elements.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub text: String,
    /// The tag's attributes, in the order written, values decoded.
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
}

impl Element {
    /// The first child named `name`, matched without regard to case.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.name.eq_ignore_ascii_case(name))
    }

    /// An attribute's value, matched without regard to case.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The trimmed text of the first child named `name`.
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name).map(|child| child.text.trim())
    }
}

/// Decodes UTF-16LE (with BOM) or UTF-8 (with or without BOM) bytes to text.
pub fn decode_text(bytes: &[u8]) -> Result<String, MatError> {
    if bytes.starts_with(&[0xff, 0xfe]) {
        let body = &bytes[2..];
        if !body.len().is_multiple_of(2) {
            return Err(MatError("a UTF-16 file has an odd length".into()));
        }
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        return String::from_utf16(&units)
            .map_err(|_| MatError("a UTF-16 file is not valid text".into()));
    }
    let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    String::from_utf8(utf8.to_vec())
        .map_err(|_| MatError("a file is neither UTF-16 nor UTF-8".into()))
}

/// Decodes raw XML bytes (UTF-8 or UTF-16LE) and parses the root element.
pub fn read_xml_bytes(bytes: &[u8]) -> Result<Element, MatError> {
    read_xml(&decode_text(bytes)?)
}

/// Reads an XML document into its root element. It understands elements,
/// text, the five named entities and numeric character references,
/// comments, CDATA sections, processing instructions (`<?xml ... ?>`) and
/// a doctype. That is all the material files use.
pub fn read_xml(source: &str) -> Result<Element, MatError> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut rest = source;
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            push_text(&mut stack, rest)?;
            break;
        };
        push_text(&mut stack, &rest[..open])?;
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after
                .find("-->")
                .ok_or_else(|| MatError("a comment is not closed".into()))?;
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after
                .find("]]>")
                .ok_or_else(|| MatError("a CDATA section is not closed".into()))?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&after[..end]);
            }
            rest = &after[end + 3..];
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = rest
                .find('>')
                .ok_or_else(|| MatError("a declaration is not closed".into()))?;
            rest = &rest[end + 1..];
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after
                .find('>')
                .ok_or_else(|| MatError("a closing tag is not closed".into()))?;
            let name = after[..end].trim();
            let done = stack
                .pop()
                .filter(|_| !stack.is_empty())
                .ok_or_else(|| MatError(format!("`</{name}>` closes nothing")))?;
            if done.name != name {
                return Err(MatError(format!(
                    "`<{}>` is closed by `</{name}>`",
                    done.name
                )));
            }
            if let Some(parent) = stack.last_mut() {
                parent.children.push(done);
            }
            rest = &after[end + 1..];
        } else {
            let end = tag_end(rest).ok_or_else(|| MatError("a tag is not closed".into()))?;
            let inside = &rest[1..end];
            let empty = inside.ends_with('/');
            let inside = inside.strip_suffix('/').unwrap_or(inside);
            let name: String = inside.chars().take_while(|c| !c.is_whitespace()).collect();
            if name.is_empty() {
                return Err(MatError("a tag has no name".into()));
            }
            let attributes = attributes(&inside[name.len()..])?;
            let element = Element {
                name,
                attributes,
                ..Element::default()
            };
            if empty {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(element);
                }
            } else {
                stack.push(element);
            }
            rest = &rest[end + 1..];
        }
    }
    if stack.len() != 1 {
        let open = stack.last().map_or("", |element| element.name.as_str());
        return Err(MatError(format!("`<{open}>` is never closed")));
    }
    let document = stack.pop().unwrap_or_default();
    let mut roots = document.children.into_iter();
    match (roots.next(), roots.next()) {
        (Some(root), None) => Ok(root),
        (None, _) => Err(MatError("the document has no element".into())),
        (Some(_), Some(_)) => Err(MatError("the document has more than one root".into())),
    }
}

/// A tag's attributes: `key="value"` or `key='value'` pairs, separated by
/// white space. The `art/dynamic` indexes keep each material's id and file
/// in attributes (`<Material id="1583115" filename="/art/...mat">`).
fn attributes(mut rest: &str) -> Result<Vec<(String, String)>, MatError> {
    let mut out = vec![];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Ok(out);
        }
        let eq = rest
            .find('=')
            .ok_or_else(|| MatError(format!("attribute `{}` has no value", rest.trim())))?;
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
            .ok_or_else(|| MatError(format!("attribute `{key}`'s value is not quoted")))?;
        let body = &after[1..];
        let end = body
            .find(quote)
            .ok_or_else(|| MatError(format!("attribute `{key}`'s value is not closed")))?;
        out.push((key, decode_entities(&body[..end])?));
        rest = &body[end + 1..];
    }
}

/// Where the tag starting `rest` ends: its `>`, outside any quoted
/// attribute value.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (at, c) in rest.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (None, '>') => return Some(at),
            _ => {}
        }
    }
    None
}

fn push_text(stack: &mut [Element], raw: &str) -> Result<(), MatError> {
    if raw.is_empty() {
        return Ok(());
    }
    let text = decode_entities(raw)?;
    if let Some(top) = stack.last_mut() {
        top.text.push_str(&text);
    }
    Ok(())
}

fn decode_entities(raw: &str) -> Result<String, MatError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after
            .find(';')
            .ok_or_else(|| MatError("an entity has no `;`".into()))?;
        let name = &after[..end];
        let c = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = if let Some(hex) = name.strip_prefix("#x").or(name.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    name.strip_prefix('#').and_then(|dec| dec.parse().ok())
                };
                number
                    .and_then(char::from_u32)
                    .ok_or_else(|| MatError(format!("unknown entity `&{name};`")))?
            }
        };
        out.push(c);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// How a material's opacity is decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlphaMode {
    /// Opaque everywhere.
    None,
    /// Opaque where the opacity passes the cut-off, else left out.
    Test,
    /// See-through by the opacity.
    Blend,
    /// A mode the reader does not know, as written.
    Other(String),
}

/// An input's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A texture: its path under `resources`, without `.dds`, as written.
    Texture(String),
    /// One number.
    Float(f32),
    /// Two to four numbers.
    Vector(Vec<f32>),
    Bool(bool),
    /// Anything else, as written. An input whose type is not known, or
    /// whose numbers do not parse, keeps its text here.
    Text(String),
}

/// One `input` of a material.
#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub semantic: String,
    /// Its `type`, as written.
    pub kind: String,
    pub value: Value,
}

/// A material file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// The shader (`Derived`), or empty if the file names none.
    pub derived: String,
    pub alpha_mode: AlphaMode,
    /// The cut-off of a tested material. The game's default is 0.5.
    pub alpha_test: f32,
    pub two_sided: bool,
    /// `PolyType`: what the surface does to walking. `Collide` blocks,
    /// `Walk` is a floor, `Ignore` is passed through. Empty when
    /// the file names none.
    pub poly_type: String,
    /// `Visibility` is `Hidden`: the surface is never drawn (portal cards,
    /// collision shells).
    pub hidden: bool,
    pub inputs: Vec<Input>,
}

/// The game's default cut-off of a tested material.
pub const DEFAULT_ALPHA_TEST: f32 = 0.5;

/// Numbers split by commas, spaces or both, or `None` if any part is not a
/// number.
fn numbers(text: &str) -> Option<Vec<f32>> {
    let parts: Vec<&str> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    parts.iter().map(|part| part.parse().ok()).collect()
}

fn boolean(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

impl Value {
    fn read(kind: &str, text: &str) -> Value {
        let text = text.trim();
        let lower = kind.to_ascii_lowercase();
        let parsed = if lower == "texture" {
            Some(Value::Texture(text.to_string()))
        } else if lower == "float" || lower == "single" {
            text.parse().ok().map(Value::Float)
        } else if lower.starts_with("vector") || lower.starts_with("float") {
            numbers(text).map(Value::Vector)
        } else if lower == "bool" || lower == "boolean" {
            boolean(text).map(Value::Bool)
        } else {
            None
        };
        parsed.unwrap_or_else(|| Value::Text(text.to_string()))
    }

    /// The value as numbers: a float is one, a vector its own, and a text
    /// that reads as numbers those.
    pub fn numbers(&self) -> Option<Vec<f32>> {
        match self {
            Value::Float(x) => Some(vec![*x]),
            Value::Vector(v) => Some(v.clone()),
            Value::Text(text) => numbers(text),
            _ => None,
        }
    }
}

impl Material {
    /// Reads a `.mat` file's text.
    pub fn read(source: &str) -> Result<Material, MatError> {
        let root = read_xml(source)?;
        let alpha_mode = match root.child_text("AlphaMode") {
            None => AlphaMode::None,
            Some(mode) if mode.eq_ignore_ascii_case("none") || mode.is_empty() => AlphaMode::None,
            Some(mode) if mode.eq_ignore_ascii_case("test") => AlphaMode::Test,
            Some(mode)
                if mode.eq_ignore_ascii_case("blend") || mode.eq_ignore_ascii_case("full") =>
            {
                AlphaMode::Blend
            }
            Some(mode) => AlphaMode::Other(mode.to_string()),
        };
        let alpha_test = root
            .child_text("AlphaTestValue")
            .and_then(|text| text.parse().ok())
            .unwrap_or(DEFAULT_ALPHA_TEST);
        let two_sided = root
            .child_text("IsTwoSided")
            .and_then(boolean)
            .unwrap_or(false);
        let mut inputs = Vec::new();
        for input in root
            .children
            .iter()
            .filter(|child| child.name.eq_ignore_ascii_case("input"))
        {
            let Some(semantic) = input.child_text("semantic").filter(|s| !s.is_empty()) else {
                continue;
            };
            let kind = input.child_text("type").unwrap_or("").to_string();
            let value = Value::read(&kind, input.child_text("value").unwrap_or(""));
            inputs.push(Input {
                semantic: semantic.to_string(),
                kind,
                value,
            });
        }
        Ok(Material {
            derived: root.child_text("Derived").unwrap_or("").to_string(),
            alpha_mode,
            alpha_test,
            two_sided,
            poly_type: root.child_text("PolyType").unwrap_or("").to_string(),
            hidden: root
                .child_text("Visibility")
                .is_some_and(|v| v.eq_ignore_ascii_case("hidden")),
            inputs,
        })
    }

    /// The input named `semantic`, matched without regard to case.
    pub fn input(&self, semantic: &str) -> Option<&Input> {
        self.inputs
            .iter()
            .find(|input| input.semantic.eq_ignore_ascii_case(semantic))
    }

    /// The texture of the input named `semantic`, if it names one. An
    /// empty path counts as none.
    pub fn texture(&self, semantic: &str) -> Option<&str> {
        match &self.input(semantic)?.value {
            Value::Texture(path) if !path.is_empty() => Some(path),
            _ => None,
        }
    }

    /// Every texture the material names, as (semantic, path as written),
    /// in file order and with empty paths left out. This is what the
    /// viewer's library loads and what `tor materials` counts, so a
    /// coverage report sees exactly the files a run would read.
    pub fn textures(&self) -> Vec<(&str, &str)> {
        self.inputs
            .iter()
            .filter_map(|input| match &input.value {
                Value::Texture(path) if !path.is_empty() => {
                    Some((input.semantic.as_str(), path.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    /// The texture of the first of `semantics` that names one.
    fn first_texture(&self, semantics: &[&str]) -> Option<&str> {
        semantics.iter().find_map(|semantic| self.texture(semantic))
    }

    /// The numbers of the input named `semantic`, padded or cut to `N`
    /// with `fill`.
    pub fn vector<const N: usize>(&self, semantic: &str, fill: f32) -> Option<[f32; N]> {
        let found = self.input(semantic)?.value.numbers()?;
        let mut out = [fill; N];
        for (slot, value) in out.iter_mut().zip(found) {
            *slot = value;
        }
        Some(out)
    }

    /// The one number of the input named `semantic`.
    pub fn float(&self, semantic: &str) -> Option<f32> {
        self.vector::<1>(semantic, 0.0).map(|[x]| x)
    }

    /// The boolean value of the input named `semantic`.
    pub fn flag(&self, semantic: &str) -> Option<bool> {
        match &self.input(semantic)?.value {
            Value::Bool(value) => Some(*value),
            Value::Text(text) => boolean(text),
            _ => None,
        }
    }

    /// Whether the material marks self-illuminating texels (either through
    /// `EmissiveMap` or through the blue channel of `RotationMap1`).
    pub fn uses_emissive(&self) -> bool {
        self.flag("UsesEmissive").unwrap_or(false)
    }

    /// Whether the material enables soft grazing fur shading (`UsesFur` / `#usesFur`).
    pub fn uses_fur(&self) -> bool {
        self.flag("UsesFur").unwrap_or(false)
    }

    /// `AtlasHead` normal detail smoothing factor (`skinDetailSmoothing`).
    pub fn skin_detail_smoothing(&self) -> f32 {
        self.float("skinDetailSmoothing")
            .unwrap_or(0.0)
            .clamp(0.0, 1.0)
    }

    /// `UberHueable` primary hue tint (`hue1`).
    pub fn hue1(&self) -> Option<[f32; 4]> {
        self.vector::<4>("hue1", 0.0)
    }

    /// `UberHueable` secondary hue tint (`hue2`).
    pub fn hue2(&self) -> Option<[f32; 4]> {
        self.vector::<4>("hue2", 0.0)
    }

    /// `GarmentScrolling` / `AtlasBody` scrolling overlay texture (`AnimatedTexture1`).
    pub fn animated_texture1(&self) -> Option<&str> {
        self.texture("AnimatedTexture1")
    }

    /// `GarmentScrolling` / `AtlasBody` UV scroll speed for `AnimatedTexture1`.
    pub fn scrolling_uv_speed(&self) -> [f32; 2] {
        self.uv_pair("animTexUVScrollSpeed0")
            .or_else(|| self.uv_pair("animTexUVScrollSpeed1"))
            .or_else(|| self.vector::<2>("scrollingOffsetParams", 0.0))
            .unwrap_or([0.0, 0.0])
    }

    /// The explicit emissive texture when the material names a real one
    /// (ignoring the default all-black placeholder).
    pub fn emissive_map(&self) -> Option<&str> {
        let path = self.texture("EmissiveMap")?;
        let lower = path.replace('\\', "/").to_ascii_lowercase();
        if lower.ends_with("/defaultassets/black") || lower == "art/defaultassets/black" {
            return None;
        }
        Some(path)
    }

    /// Whether the material reflects the room's environment cubemap.
    pub fn uses_reflection(&self) -> bool {
        self.flag("UsesReflection").unwrap_or(false)
    }

    /// Strength of the material's environment reflection (`ReflectionIntensity`).
    pub fn reflection_intensity(&self) -> f32 {
        self.float("ReflectionIntensity").unwrap_or(0.0).max(0.0)
    }

    /// `ReflectionBlurIntensity` scalar controlling how soft environment
    /// reflections appear on glossy and metallic props.
    pub fn reflection_blur_intensity(&self) -> f32 {
        self.float("ReflectionBlurIntensity")
            .unwrap_or(0.0)
            .max(0.0)
    }

    /// `ReflectionContrast` scalar controlling reflection intensity contrast.
    /// Zero leaves the sampled environment colour unmodified, while one suppresses it.
    pub fn reflection_contrast(&self) -> f32 {
        self.float("ReflectionContrast").unwrap_or(0.0).max(0.0)
    }

    /// `ReflectionSpecInfluence` scalar weighting specular reflection strength.
    pub fn reflection_spec_influence(&self) -> f32 {
        self.float("ReflectionSpecInfluence")
            .unwrap_or(1.0)
            .max(0.0)
    }

    /// Whether the material blends additively (`AlphaMode = Add` or additive
    /// effect shader without `AlphaMode = Blend` / `None`).
    pub fn additive(&self) -> bool {
        if self.is(&[
            "AnimatedVFXAlphaBlend",
            "AnimatedVFXAlphaBlendHueable",
            "AnimatedUVAlphaBlend",
            "AnimatedUVAlphaBlendHueable",
            "AnimatedFlipbookAlphaBlend",
            "AnimatedFlipbookAlphaBlendHueable",
        ]) {
            return false;
        }
        if matches!(&self.alpha_mode, AlphaMode::Other(kind) if kind.eq_ignore_ascii_case("add")) {
            return true;
        }
        self.is(&[
            "AnimatedVFX",
            "AnimatedVFXHueable",
            "AnimatedUV",
            "AnimatedUVHueable",
            "AnimatedFlipbook",
            "AnimatedFlipbookHueable",
        ]) && !matches!(self.alpha_mode, AlphaMode::Blend | AlphaMode::None)
    }

    /// Whether the material multiplies into what is behind it
    /// (`AlphaMode = Multiply`): baked ambient-occlusion decals laid over a
    /// floor (`tyt_arch_jedi_temple_lobby_ao`, a `NoShadeTexFogged` decal),
    /// which darken it and never draw on their own.
    pub fn multiply(&self) -> bool {
        matches!(&self.alpha_mode, AlphaMode::Other(kind) if kind.eq_ignore_ascii_case("multiply"))
    }

    /// Three-layer `AnimatedVFX*` effect settings, or `None` for other shaders.
    pub fn anim_vfx(&self) -> Option<AnimVfx> {
        if !self.is(&[
            "AnimatedVFX",
            "AnimatedVFXAlphaBlend",
            "AnimatedVFXHueable",
            "AnimatedVFXAlphaBlendHueable",
        ]) {
            return None;
        }
        let layer = |idx: usize, enable: bool| AnimVfxLayer {
            enable,
            hsla: self
                .vector::<4>(&format!("Layer{idx}HSLA"), 1.0)
                .unwrap_or([0.0, 1.0, 1.0, 1.0]),
            pan: self
                .vector::<4>(&format!("Layer{idx}Pan"), 0.0)
                .unwrap_or([0.0; 4]),
            rot: self
                .vector::<4>(&format!("Layer{idx}Rot"), 0.0)
                .unwrap_or([0.5, 0.5, 0.0, 0.0]),
            tint_dist: self
                .vector::<4>(&format!("Layer{idx}TintDistortionStrength"), 0.0)
                .unwrap_or([1.0, 1.0, 1.0, 0.0]),
            tint_only: self.flag(&format!("Layer{idx}TintOnly")).unwrap_or(false),
            alpha_invert: self
                .flag(&format!("Layer{idx}AlphaInvert"))
                .unwrap_or(false),
            ignore_alpha: self
                .flag(&format!("Layer{idx}IgnoreAlpha"))
                .unwrap_or(false),
        };
        let mut bloom = self
            .vector::<2>("BloomMaterialParams", 0.0)
            .unwrap_or([1.0, 0.0]);
        if bloom[0] == 0.0 && bloom[1] == 0.0 {
            bloom = [1.0, 0.0];
        }
        Some(AnimVfx {
            is_alpha_blend: self.is(&["AnimatedVFXAlphaBlend", "AnimatedVFXAlphaBlendHueable"]),
            is_hueable: self.is(&["AnimatedVFXHueable", "AnimatedVFXAlphaBlendHueable"]),
            diffuse_map: self.texture("DiffuseMap").map(full_path),
            rotation_map1: self.texture("RotationMap1").map(full_path),
            animated_texture1: self.texture("AnimatedTexture1").map(full_path),
            animated_texture2: self.texture("AnimatedTexture2").map(full_path),
            layers: [
                layer(1, true),
                layer(2, self.flag("Layer2Enable").unwrap_or(false)),
                layer(3, self.flag("Layer3Enable").unwrap_or(false)),
            ],
            layer1_tile: self.vector::<4>("Layer1Tile", 1.0).unwrap_or([1.0; 4]),
            layer3_tile: self.vector::<4>("Layer3Tile", 1.0).unwrap_or([1.0; 4]),
            distortion_enable: self.flag("DistortionEnable").unwrap_or(false),
            distortion_pan: self.vector::<4>("DistortionPan", 0.0).unwrap_or([0.0; 4]),
            distortion_rot: self
                .vector::<4>("DistortionRot", 0.0)
                .unwrap_or([0.5, 0.5, 0.0, 0.0]),
            projection_modes: self
                .vector::<4>("TextureProjectionModes", 1.0)
                .unwrap_or([1.0; 4]),
            layer_blend_modes: self
                .vector::<4>("LayerBlendModes", 0.0)
                .unwrap_or([1.0, 0.0, 1.0, 0.0]),
            fresnel_enable: self.flag("FresnelEnable").unwrap_or(false),
            fresnel_params: self
                .vector::<4>("FresnelParams", 0.0)
                .unwrap_or([0.0, 1.0, 1.0, 0.0]),
            fresnel_blend_modes: self
                .vector::<4>("FresnelBlendModes", 0.0)
                .unwrap_or([0.0; 4]),
            fresnel_hue0: self.vector::<4>("animFresnelHue0", 1.0).unwrap_or([1.0; 4]),
            fresnel_hue1: self.vector::<4>("animFresnelHue1", 1.0).unwrap_or([1.0; 4]),
            diffuse_alpha_max: self.float("DiffuseTextureAlphaMax").unwrap_or(1.0),
            alpha_ref: self.float("AlphaRef").unwrap_or(0.0),
            fog_enable: self.flag("FogEnable").unwrap_or(false),
            bloom,
            clock_random_offset: self
                .vector::<4>("ClockRandomOffset", 0.0)
                .unwrap_or([0.0; 4]),
        })
    }

    fn particle_hues_3(&self, is_hueable: bool) -> Option<[[f32; 4]; 3]> {
        let h0 = self.vector::<4>("ParticleHue0", 0.0);
        let h1 = self.vector::<4>("ParticleHue1", 0.0);
        let h2 = self.vector::<4>("ParticleHue2", 0.0);
        if is_hueable || h0.is_some() || h1.is_some() || h2.is_some() {
            Some([
                h0.unwrap_or([0.0, 0.0, 0.0, 0.0]),
                h1.unwrap_or([0.3, 0.3, 0.3, 0.3]),
                h2.unwrap_or([0.6, 0.6, 0.6, 0.6]),
            ])
        } else {
            None
        }
    }

    /// Flipbook shader settings for `AnimatedFlipbook*` materials, or `None`
    /// for other shaders.
    pub fn anim_flipbook(&self) -> Option<AnimFlipbook> {
        if !self.is(&[
            "AnimatedFlipbook",
            "AnimatedFlipbookAlphaBlend",
            "AnimatedFlipbookHueable",
            "AnimatedFlipbookAlphaBlendHueable",
        ]) {
            return None;
        }
        let is_alpha_blend = self.is(&[
            "AnimatedFlipbookAlphaBlend",
            "AnimatedFlipbookAlphaBlendHueable",
        ]);
        let is_hueable = self.is(&[
            "AnimatedFlipbookHueable",
            "AnimatedFlipbookAlphaBlendHueable",
        ]);
        let mut bloom = self
            .vector::<2>("BloomMaterialParams", 0.0)
            .unwrap_or([1.0, 0.0]);
        if bloom[0] == 0.0 && bloom[1] == 0.0 {
            bloom = [1.0, 0.0];
        }
        Some(AnimFlipbook {
            is_alpha_blend,
            is_hueable,
            diffuse_map: self.texture("DiffuseMap").map(full_path),
            params: self
                .vector::<4>("AnimatedFlipbookParams", 0.0)
                .unwrap_or([1.0, 1.0, 0.0, 0.0]),
            cross_fade_blend: self.flag("CrossFadeBlend").unwrap_or(false),
            start_frame: self.float("FlipbookStartFrame").unwrap_or(0.0),
            random_start_frame: self.flag("FlipbookUsingRandomStartFrame").unwrap_or(false),
            enable_looping: self.flag("FlipbookEnableLooping").unwrap_or(false),
            using_range_filter: self.flag("FlipbookUsingRangeFilter").unwrap_or(false),
            filter_range_begin: self.float("FlipbookFilterRangeBegin").unwrap_or(0.0),
            filter_range_end: self.float("FlipbookFilterRangeEnd").unwrap_or(0.0),
            render_start_time: self.float("FlipbookRenderStartTime").unwrap_or(0.0),
            tint_color: self
                .vector::<4>("FlipbookTintColor", 1.0)
                .unwrap_or([1.0; 4]),
            flat_color: self
                .vector::<4>("diffuseFlatColorProp", 1.0)
                .unwrap_or([1.0; 4]),
            alpha_ref: self.float("AlphaRef").unwrap_or(0.0),
            diffuse_alpha_max: self.float("DiffuseTextureAlphaMax").unwrap_or(1.0),
            bloom,
            particle_hues: self.particle_hues_3(is_hueable),
        })
    }

    /// The layers of an `AnimatedUV*` effect (a light's fog, a god ray, a
    /// starry sky) that draws more than its diffuse: `AnimatedTexture1`
    /// and `AnimatedTexture2`, each with its own tint and scroll, and the
    /// `FresnelGradient` between `animFresnelHue0` and `animFresnelHue1`.
    /// `None` for one that names no `AnimatedTexture1` (a plain screen).
    pub fn anim_layers(&self) -> Option<AnimLayers> {
        if !self.is(&[
            "AnimatedUV",
            "AnimatedUVAlphaBlend",
            "AnimatedUVHueable",
            "AnimatedUVAlphaBlendHueable",
        ]) {
            return None;
        }
        let is_alpha_blend = self.is(&["AnimatedUVAlphaBlend", "AnimatedUVAlphaBlendHueable"]);
        let is_hueable = self.is(&["AnimatedUVHueable", "AnimatedUVAlphaBlendHueable"]);
        let layer1 = full_path(self.texture("AnimatedTexture1")?);
        let scroll = |n: usize| {
            self.uv_pair(&format!("animTexUVScrollSpeed{n}"))
                .unwrap_or([0.0, 0.0])
        };
        // `animTexTint1` is one number (a strength), the others colours.
        let tint1 = self
            .vector::<4>("animTexTint1", 1.0)
            .map(
                |v| match self.input("animTexTint1").and_then(|i| i.value.numbers()) {
                    Some(n) if n.len() == 1 => [v[0]; 4],
                    _ => v,
                },
            )
            .unwrap_or([1.0; 4]);
        Some(AnimLayers {
            is_alpha_blend,
            is_hueable,
            layer1,
            layer2: self.texture("AnimatedTexture2").map(full_path),
            fresnel: self.texture("FresnelGradient").map(full_path),
            tints: [
                self.vector::<4>("animTexTint0", 1.0).unwrap_or([1.0; 4]),
                tint1,
                self.vector::<4>("animTexTint2", 1.0)
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]),
            ],
            scrolls: [scroll(0), scroll(1), scroll(2)],
            rotation_speeds: [0, 1, 2].map(|n| {
                self.float(&format!("animTexRotationSpeed{n}"))
                    .unwrap_or(0.0)
            }),
            rotation_pivots: [0, 1, 2].map(|n| {
                self.uv_pair(&format!("animTexRotationPivot{n}"))
                    .unwrap_or([0.5, 0.5])
            }),
            uses_uniform_clock: self.flag("UsesUniformClock").unwrap_or(false),
            alpha_ref: self.float("AlphaRef").unwrap_or(0.0),
            diffuse_alpha_max: self.float("DiffuseTextureAlphaMax").unwrap_or(1.0),
            hues: [
                self.vector::<4>("animFresnelHue0", 1.0).unwrap_or([1.0; 4]),
                self.vector::<4>("animFresnelHue1", 1.0).unwrap_or([1.0; 4]),
            ],
            particle_hues: self.particle_hues_3(is_hueable),
            bloom: self
                .vector::<2>("BloomMaterialParams", 0.0)
                .unwrap_or([1.0, 0.0]),
        })
    }

    /// Animated-screen settings for `AnimatedUV*` materials: tint colour, UV
    /// scroll velocity (cycles per second), and bloom gain.
    pub fn anim_uv(&self) -> Option<AnimUv> {
        if !self.is(&[
            "AnimatedUV",
            "AnimatedUVAlphaBlend",
            "AnimatedUVHueable",
            "AnimatedUVAlphaBlendHueable",
        ]) {
            return None;
        }
        let tint = self.vector::<4>("animTexTint0", 1.0).unwrap_or([1.0; 4]);
        let scroll = [
            "animTexUVScrollSpeed0",
            "animTexUVScrollSpeed1",
            "animTexUVScrollSpeed2",
        ]
        .iter()
        .find_map(|sem| {
            let v = self.uv_pair(sem)?;
            (v[0].abs() > 1e-5 || v[1].abs() > 1e-5).then_some(v)
        })
        .unwrap_or([0.0, 0.0]);
        let bloom_gain = self
            .vector::<4>("BloomMaterialParams", 0.0)
            .map(|p| p[0].max(0.5))
            .unwrap_or(1.1);
        let rotation_speed = self.float("animTexRotationSpeed0").unwrap_or(0.0);
        let rotation_pivot = self.uv_pair("animTexRotationPivot0").unwrap_or([0.5, 0.5]);
        Some(AnimUv {
            tint,
            scroll,
            bloom_gain,
            rotation_speed,
            rotation_pivot,
        })
    }

    /// Optional UV tiling scale from `UvScaling` or `UVScaling`.
    pub fn uv_scale(&self) -> Option<[f32; 2]> {
        let pair = self
            .uv_pair("UvScaling")
            .or_else(|| self.uv_pair("UVScaling"))?;
        if pair[0].is_finite()
            && pair[1].is_finite()
            && pair[0].abs() > 1e-4
            && pair[1].abs() > 1e-4
            && ((pair[0] - 1.0).abs() > 1e-3 || (pair[1] - 1.0).abs() > 1e-3)
        {
            Some(pair)
        } else {
            None
        }
    }

    /// Parses a comma-separated 2D vector such as `"0.02,0"` from a uvscale
    /// or vector input.
    fn uv_pair(&self, semantic: &str) -> Option<[f32; 2]> {
        match &self.input(semantic)?.value {
            Value::Vector(nums) if nums.len() >= 2 => Some([nums[0], nums[1]]),
            Value::Text(text) => {
                let mut parts = text.split([',', ' ']).filter(|s| !s.is_empty());
                let x = parts.next()?.trim().parse().ok()?;
                let y = parts.next()?.trim().parse().ok()?;
                Some([x, y])
            }
            _ => None,
        }
    }

    /// Whether the shader is one of `names`, matched without regard to
    /// case.
    pub fn is(&self, names: &[&str]) -> bool {
        names
            .iter()
            .any(|name| self.derived.eq_ignore_ascii_case(name))
    }

    /// The mesh's diffuse texture.
    pub fn diffuse(&self) -> Option<&str> {
        self.texture("DiffuseMap")
    }

    /// The texture maps this material gives a mesh, in the shape of KJK's
    /// `SurfaceMaps`. The names are KJK resource names ([`texture_name`]).
    ///
    /// - The RotationMap (`_n`, the semantic `RotationMap1`, or
    ///   `RotationMap`) is the normal map, in the packed layout with green
    ///   down.
    /// - The GlossMap (`_s`) is the gloss map.
    /// - There is no separate glow map. The RotationMap's blue channel is
    ///   the glow, which KJK reads from a packed normal map. An
    ///   `EmissiveOnly` material glows whole instead
    ///   ([`MaterialLook::glows`]).
    /// - There is no bump map.
    pub fn surface_maps(&self) -> SurfaceMaps {
        let normal = self
            .first_texture(&["RotationMap1", "RotationMap"])
            .map(texture_name);
        SurfaceMaps {
            normal,
            normal_layout: NormalLayout::Packed,
            green_down: true,
            bump: None,
            gloss: self.texture("GlossMap").map(texture_name),
            glow: None,
            wrinkle: self.texture("AnimatedWrinkleMap").map(texture_name),
            wrinkle_mask: self.texture("AnimatedWrinkleMask").map(texture_name),
            recolour: self.palette().and_then(|recolour| {
                let palette = |p: &Palette| SurfacePalette {
                    hue: p.hsbc[0],
                    saturation: p.hsbc[1],
                    brightness: p.hsbc[2],
                    contrast: p.hsbc[3],
                    specular: [p.specular[0], p.specular[1], p.specular[2]],
                    metallic_specular: [
                        p.metallic_specular[0],
                        p.metallic_specular[1],
                        p.metallic_specular[2],
                    ],
                    car_paint: p.car_paint,
                    metallic_adjust: p.metallic_adjust,
                    env_map_adjust: p.env_map_adjust,
                };
                Some(SurfaceRecolour {
                    // The install needs the whole path, not the KJK name: a
                    // head's mask sits in `…\___psd` while its diffuse sits
                    // in `…\___psd\modernization`, and every material that
                    // shares `art\defaultassets\black` names it that way.
                    palette_map: full_path(self.texture("PaletteMap")?),
                    mask_map: full_path(self.texture("PaletteMaskMap")?),
                    palettes: recolour.palettes.each_ref().map(palette),
                    skin: self.is(&["SkinB"]),
                })
            }),
            ..SurfaceMaps::default()
        }
    }

    /// What else the material asks of the mesh's look.
    pub fn look(&self) -> MaterialLook {
        MaterialLook {
            cut: match self.alpha_mode {
                AlphaMode::Test => Some(self.alpha_test),
                _ => None,
            },
            blended: self.alpha_mode == AlphaMode::Blend,
            two_sided: self.two_sided,
            glows: self.is(&[
                "EmissiveOnly",
                "Skydome",
                "AnimatedUV",
                "AnimatedUVAlphaBlend",
                "AnimatedUVHueable",
                "AnimatedUVAlphaBlendHueable",
                "AnimatedVFX",
                "AnimatedVFXAlphaBlend",
                "AnimatedVFXHueable",
                "AnimatedVFXAlphaBlendHueable",
                "AnimatedFlipbook",
                "AnimatedFlipbookAlphaBlend",
                "AnimatedFlipbookHueable",
                "AnimatedFlipbookAlphaBlendHueable",
            ]),
            recoloured: self.is(&["Garment", "SkinB", "Eye", "HairC"]),
        }
    }

    /// The animated wrinkle maps of a head's material, if it names the
    /// wrinkle map. The `.mat` names the maps `AnimatedWrinkleMap` and
    /// `AnimatedWrinkleMask`, and the numbers `animatedWrinkleIntensity`,
    /// `animatedWrinkleMult1` and `animatedWrinkleMult2`. A missing number
    /// takes the value that leaves the wrinkles as the face graph drives
    /// them (an intensity of 1, multipliers of 1).
    pub fn wrinkles(&self) -> Option<Wrinkles> {
        let map = self.texture("AnimatedWrinkleMap").map(texture_name)?;
        Some(Wrinkles {
            map,
            mask: self.texture("AnimatedWrinkleMask").map(texture_name),
            intensity: self.float("animatedWrinkleIntensity").unwrap_or(1.0),
            mult1: self.vector("animatedWrinkleMult1", 1.0).unwrap_or([1.0; 4]),
            mult2: self.vector("animatedWrinkleMult2", 1.0).unwrap_or([1.0; 4]),
        })
    }

    /// The recolouring of a recolourable material (`Garment`, `SkinB`,
    /// `Eye`, `HairC`), with its default palettes. A character's own
    /// colours (its skin, its dyes) come from other game data, which
    /// replaces these.
    pub fn palette(&self) -> Option<Recolour> {
        let palette_map = self.texture("PaletteMap").map(texture_name)?;
        let palette = |n: u32| Palette {
            hsbc: self.vector(&format!("palette{n}"), 0.0).unwrap_or([0.0; 4]),
            specular: self
                .vector(&format!("palette{n}Specular"), 1.0)
                .unwrap_or([1.0; 4]),
            metallic_specular: self
                .vector(&format!("palette{n}MetallicSpecular"), 1.0)
                .unwrap_or([1.0; 4]),
            car_paint: self
                .vector(&format!("palette{n}CarPaintColor"), 0.0)
                .unwrap_or([0.0; 4]),
            metallic_adjust: self
                .vector(&format!("palette{n}MetallicAdjust"), 0.0)
                .unwrap_or([0.0, 1.0, 0.0, 1.0]),
            env_map_adjust: self
                .vector(&format!("palette{n}EnvMapAdjust"), 0.0)
                .unwrap_or([0.0, 1.0, 0.0, 1.0]),
        };
        Some(Recolour {
            palette_map,
            mask_map: self.texture("PaletteMaskMap").map(texture_name),
            palettes: [palette(1), palette(2)],
            complexion: self.texture("ComplexionMap").map(texture_name),
            facepaint: self.texture("FacepaintMap").map(texture_name),
            age: self.texture("AgeMap").map(texture_name),
            direction: self.texture("DirectionMap").map(texture_name),
        })
    }
}

/// The KJK resource name of a texture path from a `.mat` file: its last
/// part, lower case, without any extension. KJK finds textures by that
/// name, so the SWTOR layer serves each `.dds` under it. Two textures with
/// the same last part in different folders would share a name, so the
/// layer must check for that when it lists them ([`full_path`] gives the
/// file to read).
pub fn texture_name(path: &str) -> String {
    let last = path
        .rsplit(['\\', '/'])
        .find(|part| !part.is_empty())
        .unwrap_or("");
    let stem = last.strip_suffix(".dds").unwrap_or(last);
    stem.to_ascii_lowercase()
}

/// The file a `.mat` texture path names inside the extracted or archived
/// resources: `resources/` before it, forward slashes, and `.dds` after
/// it, all in lower case.
pub fn full_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim_start_matches('/');
    let path = path.strip_prefix("resources/").unwrap_or(path);
    let mut full = format!("resources/{path}");
    if !full.to_ascii_lowercase().ends_with(".dds") {
        full.push_str(".dds");
    }
    full.to_ascii_lowercase()
}

/// The install path of a material a model names. A `.gr2` keeps its
/// material names as paths under `resources/art/shaders/materials`, with
/// either separator and with or without `.mat`; a name that is only a file
/// name gets that folder in front. [verify] the shape of the real names: a
/// name this resolves wrongly is reported as missing, never read as
/// something else.
pub fn install_path(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let path = name.replace('\\', "/");
    let lower = path.trim_start_matches('/').to_ascii_lowercase();
    let path = lower.strip_prefix("resources/").unwrap_or(&lower);
    let mut path = path.to_string();
    if !path.ends_with(".mat") {
        path.push_str(".mat");
    }
    if !path.contains('/') {
        path = format!("art/shaders/materials/{path}");
    }
    Some(format!("resources/{path}"))
}

/// Whether the engine reads a material input today: the diffuse, the packed
/// rotation map as the normal map, the gloss, the wrinkle maps and their
/// numbers, and a recolourable material's palette and masks. Everything else
/// a `.mat` names — a lightmap, an environment map, a glow map, a specular
/// colour — is kept in [`Material::inputs`] and listed by `tor lights`, so a
/// map the files hold for lighting is named rather than silently dropped.
pub fn reads_input(semantic: &str) -> bool {
    let name = semantic.to_ascii_lowercase();
    name.starts_with("palette")
        || matches!(
            name.as_str(),
            "diffusemap"
                | "rotationmap"
                | "rotationmap1"
                | "glossmap"
                | "emissivemap"
                | "usesemissive"
                | "usesreflection"
                | "reflectionintensity"
                | "animatedwrinklemap"
                | "animatedwrinklemask"
                | "animatedwrinkleintensity"
                | "animatedwrinklemult1"
                | "animatedwrinklemult2"
        )
}

/// How a normal map stores its normal (KJK's `NormalLayout`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalLayout {
    Rgb,
    Packed,
}

/// A mesh's texture maps beyond its diffuse, field for field as KJK's
/// `asset_odyssey::model::SurfaceMaps` has them. The layer copies each
/// field across.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceMaps {
    pub normal: Option<String>,
    pub normal_layout: NormalLayout,
    pub green_down: bool,
    pub bump: Option<String>,
    pub gloss: Option<String>,
    pub glow: Option<String>,
    /// The wrinkle map (`_w`): four height layers, one a channel.
    pub wrinkle: Option<String>,
    /// The wrinkle mask (`_wm`), which scales each layer.
    pub wrinkle_mask: Option<String>,
    /// A wrinkle layer's height in metres at full white and full weight.
    pub wrinkle_height: f32,
    /// The recolouring, where the material has a palette map and a mask
    /// map.
    pub recolour: Option<SurfaceRecolour>,
    /// The normal map's turn, the bump map's height in metres at full
    /// white, the gloss and the glow.
    pub strength: [f32; 4],
}

impl Default for SurfaceMaps {
    fn default() -> SurfaceMaps {
        SurfaceMaps {
            normal: None,
            normal_layout: NormalLayout::Rgb,
            green_down: false,
            bump: None,
            gloss: None,
            glow: None,
            wrinkle: None,
            wrinkle_mask: None,
            wrinkle_height: 0.002,
            recolour: None,
            strength: [1.0, 0.005, 1.0, 1.0],
        }
    }
}

/// A recolouring, field for field as KJK's
/// `asset_odyssey::model::Recolour` has it.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceRecolour {
    /// The palette map, as the install path the `.mat` names.
    pub palette_map: String,
    /// The mask map, as the install path the `.mat` names.
    pub mask_map: String,
    pub palettes: [SurfacePalette; 2],
    /// Skin's saturation rule (a `SkinB` material).
    pub skin: bool,
}

/// A palette, field for field as KJK's `asset_odyssey::model::Palette` has
/// it, plus garment car-paint, metallic-adjust, and environment-map-adjust
/// vectors read from `.mat` and `<Palette>` dye files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfacePalette {
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub specular: [f32; 3],
    pub metallic_specular: [f32; 3],
    /// `palette{1,2}CarPaintColor` RGBA (alpha gates the blend; default 0).
    pub car_paint: [f32; 4],
    /// `palette{1,2}MetallicAdjust` `[rgb_offset, rgb_scale, a_offset, a_scale]`.
    pub metallic_adjust: [f32; 4],
    /// `palette{1,2}EnvMapAdjust` `[unused_x, unused_y, metal_offset, metal_scale]`.
    pub env_map_adjust: [f32; 4],
}

impl Default for SurfacePalette {
    fn default() -> Self {
        Self {
            hue: 0.0,
            saturation: 0.5,
            brightness: 0.0,
            contrast: 1.0,
            specular: [1.0; 3],
            metallic_specular: [1.0; 3],
            car_paint: [0.0; 4],
            metallic_adjust: [0.0, 1.0, 0.0, 1.0],
            env_map_adjust: [0.0, 1.0, 0.0, 1.0],
        }
    }
}

/// One layer's animation, HSLA, tint, and alpha settings in [`AnimVfx`].
#[derive(Debug, Clone, PartialEq)]
pub struct AnimVfxLayer {
    pub enable: bool,
    pub hsla: [f32; 4],
    pub pan: [f32; 4],
    pub rot: [f32; 4],
    pub tint_dist: [f32; 4],
    pub tint_only: bool,
    pub alpha_invert: bool,
    pub ignore_alpha: bool,
}

/// Three-layer `AnimatedVFX*` shader parameters ([`Material::anim_vfx`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimVfx {
    pub is_alpha_blend: bool,
    pub is_hueable: bool,
    pub diffuse_map: Option<String>,
    pub rotation_map1: Option<String>,
    pub animated_texture1: Option<String>,
    pub animated_texture2: Option<String>,
    pub layers: [AnimVfxLayer; 3],
    pub layer1_tile: [f32; 4],
    pub layer3_tile: [f32; 4],
    pub distortion_enable: bool,
    pub distortion_pan: [f32; 4],
    pub distortion_rot: [f32; 4],
    pub projection_modes: [f32; 4],
    pub layer_blend_modes: [f32; 4],
    pub fresnel_enable: bool,
    pub fresnel_params: [f32; 4],
    pub fresnel_blend_modes: [f32; 4],
    pub fresnel_hue0: [f32; 4],
    pub fresnel_hue1: [f32; 4],
    pub diffuse_alpha_max: f32,
    pub alpha_ref: f32,
    /// Whether an opaque effect fades into the distance fog. A see-through one
    /// always does.
    pub fog_enable: bool,
    pub bloom: [f32; 2],
    pub clock_random_offset: [f32; 4],
}

/// Flipbook parameters for `AnimatedFlipbook*` shaders ([`Material::anim_flipbook`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimFlipbook {
    pub is_alpha_blend: bool,
    pub is_hueable: bool,
    pub diffuse_map: Option<String>,
    /// `AnimatedFlipbookParams`: `[columns, rows, variable_fps_mode, fps]`.
    pub params: [f32; 4],
    pub cross_fade_blend: bool,
    pub start_frame: f32,
    pub random_start_frame: bool,
    pub enable_looping: bool,
    pub using_range_filter: bool,
    pub filter_range_begin: f32,
    pub filter_range_end: f32,
    pub render_start_time: f32,
    pub tint_color: [f32; 4],
    pub flat_color: [f32; 4],
    pub alpha_ref: f32,
    pub diffuse_alpha_max: f32,
    pub bloom: [f32; 2],
    /// Optional 3-stop hue ramp (`ParticleHue0..2`) for `*Hueable` variants.
    pub particle_hues: Option<[[f32; 4]; 3]>,
}

/// The layers of an `AnimatedUV*` effect ([`Material::anim_layers`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimLayers {
    pub is_alpha_blend: bool,
    pub is_hueable: bool,
    /// `AnimatedTexture1`'s install path.
    pub layer1: String,
    pub layer2: Option<String>,
    pub fresnel: Option<String>,
    /// `animTexTint0` (the diffuse's), `animTexTint1` (a strength, written
    /// out to all four), `animTexTint2`.
    pub tints: [[f32; 4]; 3],
    /// Each texture's scroll, in repeats a second.
    pub scrolls: [[f32; 2]; 3],
    /// Each texture's turn, in radians a second.
    pub rotation_speeds: [f32; 3],
    /// The point each texture turns around, in its own UVs.
    pub rotation_pivots: [[f32; 2]; 3],
    /// Every copy moves in step. Otherwise each copy has its own clock offset.
    pub uses_uniform_clock: bool,
    /// A texel whose tinted opacity is under this is cut away.
    pub alpha_ref: f32,
    /// The most opaque the effect gets.
    pub diffuse_alpha_max: f32,
    /// The colours the fresnel gradient runs between (`animFresnelHue0`, `animFresnelHue1`).
    pub hues: [[f32; 4]; 2],
    /// Optional 3-stop hue ramp (`ParticleHue0..2`) for `*Hueable` variants.
    pub particle_hues: Option<[[f32; 4]; 3]>,
    /// `BloomMaterialParams`' first two numbers: how much of its colour the
    /// game draws on screen and how much into the bloom it blurs and adds
    /// (`0, 2` on a light's fog, which shows only as glow; `0.35, 0` on a
    /// sky).
    pub bloom: [f32; 2],
}

/// Settings for an `AnimatedUV` screen or hologram material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimUv {
    pub tint: [f32; 4],
    pub scroll: [f32; 2],
    pub bloom_gain: f32,
    pub rotation_speed: f32,
    pub rotation_pivot: [f32; 2],
}

/// What a material asks of a mesh's look, beyond its texture maps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialLook {
    /// A tested material's cut-off. Its opacity is the RotationMap's red
    /// channel read the other way round, where 0 is opaque and 1 is
    /// see-through, so a texel is kept where `1 - red` passes the cut-off.
    /// That direction is what four real materials require; see
    /// `dds::with_opacity`.
    pub cut: Option<f32>,
    /// It is see-through by that opacity.
    pub blended: bool,
    pub two_sided: bool,
    /// An `EmissiveOnly` material: holograms, signs, glass. It is drawn
    /// unlit at full brightness.
    pub glows: bool,
    /// A recolourable material ([`Material::palette`]).
    pub recoloured: bool,
}

/// A head material's animated wrinkle maps.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrinkles {
    /// `AnimatedWrinkleMap` (`_w`).
    pub map: String,
    /// `AnimatedWrinkleMask` (`_wm`).
    pub mask: Option<String>,
    pub intensity: f32,
    pub mult1: [f32; 4],
    pub mult2: [f32; 4],
}

/// Which face graph nodes drive which wrinkle layer. SWTOR's face graphs
/// have material target nodes (`facefx::material_values`) whose names are
/// not documented. Each entry here names a node, the layer it raises (0 to
/// 3, the wrinkle map's red, green, blue and alpha), and which of the
/// material's two multipliers scales it (`Wrinkles::mult1` or `mult2`).
/// [verify] the names and layers on a real head: play one expression at a
/// time and see which folds come up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WrinkleChannels {
    pub nodes: Vec<WrinkleNode>,
}

/// One face graph node's part in the wrinkles.
#[derive(Debug, Clone, PartialEq)]
pub struct WrinkleNode {
    pub name: String,
    /// The wrinkle map's channel it raises, 0 to 3.
    pub layer: usize,
    /// It is scaled by `mult2` rather than `mult1`.
    pub second: bool,
}

impl WrinkleChannels {
    /// The first eight of `names`, in order: the first four each raise one
    /// layer scaled by `mult1`, the next four the same layers scaled by
    /// `mult2`. A guess to start from, when nothing better is known.
    pub fn in_order<S: AsRef<str>>(names: &[S]) -> WrinkleChannels {
        WrinkleChannels {
            nodes: names
                .iter()
                .take(8)
                .enumerate()
                .map(|(i, name)| WrinkleNode {
                    name: name.as_ref().to_string(),
                    layer: i % 4,
                    second: i >= 4,
                })
                .collect(),
        }
    }

    /// The four layers' weights this frame, from the material target
    /// nodes' values (`facefx::material_values`, by node name): each
    /// node's value times its multiplier's channel, summed per layer, times
    /// the material's intensity, and kept from 0 to 1. This is what KJK's
    /// `Animated::wrinkle` takes.
    pub fn weights(&self, wrinkles: &Wrinkles, values: &[(String, f32)]) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for node in &self.nodes {
            let Some(layer) = out.get_mut(node.layer) else {
                continue;
            };
            let Some((_, value)) = values
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&node.name))
            else {
                continue;
            };
            let mult = if node.second {
                wrinkles.mult2
            } else {
                wrinkles.mult1
            };
            *layer += value * mult[node.layer];
        }
        out.map(|weight| (weight * wrinkles.intensity).clamp(0.0, 1.0))
    }
}

/// One recolouring palette: a hue, saturation, brightness and contrast
/// change, and the shine's colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Hue, saturation, brightness and contrast (the `.mat`'s x, y, z and
    /// w).
    pub hsbc: [f32; 4],
    pub specular: [f32; 4],
    pub metallic_specular: [f32; 4],
    pub car_paint: [f32; 4],
    pub metallic_adjust: [f32; 4],
    pub env_map_adjust: [f32; 4],
}

/// A recolourable material's maps and default palettes.
#[derive(Debug, Clone, PartialEq)]
pub struct Recolour {
    /// `PaletteMap` (`_h`): ambient occlusion, hue, saturation and
    /// lightness.
    pub palette_map: String,
    /// `PaletteMaskMap` (`_m`): the two palettes' masks and the metallic
    /// mask.
    pub mask_map: Option<String>,
    pub palettes: [Palette; 2],
    pub complexion: Option<String>,
    pub facepaint: Option<String>,
    pub age: Option<String>,
    /// A hair material's `DirectionMap`, a lookup table for its shine.
    pub direction: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light's fog, made here in the shape of `standard_light_fog_box_suv`.
    const FOG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Material>
  <Derived>AnimatedUV</Derived>
  <AlphaMode>Add</AlphaMode>
  <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fx\texture\gradient\edge</value></input>
  <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>\art\fx\texture\smoke\fog</value></input>
  <input><semantic>AnimatedTexture2</semantic><type>texture</type><value>\art\fx\texture\wave</value></input>
  <input><semantic>animTexTint1</semantic><type>float</type><value>1.64</value></input>
  <input><semantic>animTexTint2</semantic><type>vector4</type><value>1,1,1,0.85</value></input>
  <input><semantic>animTexUVScrollSpeed1</semantic><type>uvscale</type><value>0.15,-0.65</value></input>
  <input><semantic>animFresnelHue1</semantic><type>vector4</type><value>0,0,0,1</value></input>
</Material>"#;

    #[test]
    fn an_effect_reads_its_layers() {
        let m = Material::read(FOG).unwrap();
        let l = m.anim_layers().unwrap();
        assert_eq!(l.layer1, "resources/art/fx/texture/smoke/fog.dds");
        assert_eq!(
            l.layer2.as_deref(),
            Some("resources/art/fx/texture/wave.dds")
        );
        assert_eq!(l.fresnel, None);
        assert_eq!(l.tints[0], [1.0; 4]);
        assert_eq!(l.tints[1], [1.64; 4]);
        assert_eq!(l.tints[2], [1.0, 1.0, 1.0, 0.85]);
        assert_eq!(l.scrolls, [[0.0, 0.0], [0.15, -0.65], [0.0, 0.0]]);
        assert_eq!(l.hues, [[1.0; 4], [0.0, 0.0, 0.0, 1.0]]);
        assert_eq!(l.bloom, [1.0, 0.0]);
        // The diffuse stays the gradient.
        assert_eq!(m.diffuse(), Some(r"\art\fx\texture\gradient\edge"));
    }

    #[test]
    fn an_effect_reads_its_motion_and_its_alpha_limits() {
        let still = Material::read(FOG).unwrap().anim_layers().unwrap();
        assert_eq!(still.rotation_speeds, [0.0; 3]);
        assert_eq!(still.rotation_pivots, [[0.5, 0.5]; 3]);
        assert!(!still.uses_uniform_clock);
        assert_eq!((still.alpha_ref, still.diffuse_alpha_max), (0.0, 1.0));

        let input = |name: &str, kind: &str, value: &str| {
            format!(
                "<input><semantic>{name}</semantic><type>{kind}</type><value>{value}</value></input>"
            )
        };
        let fields = [
            input("animTexRotationSpeed0", "float", "0.5"),
            input("animTexRotationSpeed2", "float", "-2"),
            input("animTexRotationPivot2", "uvscale", "0.25,0.75"),
            input("UsesUniformClock", "bool", "true"),
            input("AlphaRef", "float", "0.3"),
            input("DiffuseTextureAlphaMax", "float", "0.8"),
        ]
        .concat();
        let moving = FOG.replace("</Material>", &format!("{fields}</Material>"));
        let l = Material::read(&moving).unwrap().anim_layers().unwrap();
        assert_eq!(l.rotation_speeds, [0.5, 0.0, -2.0]);
        assert_eq!(l.rotation_pivots, [[0.5, 0.5], [0.5, 0.5], [0.25, 0.75]]);
        assert!(l.uses_uniform_clock);
        assert_eq!((l.alpha_ref, l.diffuse_alpha_max), (0.3, 0.8));
    }

    /// A head material made here, in the shape the wiki shows.
    const HEAD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- made for the tests -->
<Material>
  <Derived>SkinB</Derived>
  <AlphaMode>Test</AlphaMode>
  <AlphaTestValue>0.25</AlphaTestValue>
  <IsTwoSided>False</IsTwoSided>
  <input>
    <semantic>DiffuseMap</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\head_test_d</value>
    <variable>art\dynamic\head\texture\other_d</variable>
  </input>
  <input>
    <semantic>RotationMap1</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\Head_Test_N</value>
    <variable></variable>
  </input>
  <input>
    <semantic>GlossMap</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\head_test_s</value>
  </input>
  <input>
    <semantic>PaletteMap</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\head_test_h</value>
  </input>
  <input>
    <semantic>PaletteMaskMap</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\head_test_m</value>
  </input>
  <input>
    <semantic>AnimatedWrinkleMap</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\wrinkles_test_w</value>
  </input>
  <input>
    <semantic>AnimatedWrinkleMask</semantic>
    <type>texture</type>
    <value>\art\dynamic\head\texture\wrinkles_test_wm</value>
  </input>
  <input>
    <semantic>animatedWrinkleIntensity</semantic>
    <type>float</type>
    <value>0.75</value>
  </input>
  <input>
    <semantic>animatedWrinkleMult1</semantic>
    <type>vector4</type>
    <value>1,0.5,0.25,0</value>
  </input>
  <input>
    <semantic>animatedWrinkleMult2</semantic>
    <type>vector4</type>
    <value>2 2 2</value>
  </input>
  <input>
    <semantic>palette1</semantic>
    <type>vector4</type>
    <value>0.1, 0.2, 0.3, 0.4</value>
  </input>
  <input>
    <semantic>palette1Specular</semantic>
    <type>vector3</type>
    <value>0.5,0.5,0.5</value>
  </input>
  <input>
    <semantic>FlushTone</semantic>
    <type>vector4</type>
    <value>not, numbers</value>
  </input>
</Material>
"#;

    #[test]
    fn reads_the_plain_fields() {
        let mat = Material::read(HEAD).unwrap();
        assert_eq!(mat.derived, "SkinB");
        assert_eq!(mat.alpha_mode, AlphaMode::Test);
        assert_eq!(mat.alpha_test, 0.25);
        assert!(!mat.two_sided);
        assert_eq!(mat.inputs.len(), 13);
        assert_eq!(
            mat.diffuse(),
            Some(r"\art\dynamic\head\texture\head_test_d")
        );
    }

    #[test]
    fn surface_maps_take_the_rotation_and_gloss_maps() {
        let maps = Material::read(HEAD).unwrap().surface_maps();
        assert_eq!(maps.normal.as_deref(), Some("head_test_n"));
        assert_eq!(maps.normal_layout, NormalLayout::Packed);
        assert!(maps.green_down);
        assert_eq!(maps.gloss.as_deref(), Some("head_test_s"));
        assert_eq!(maps.bump, None);
        assert_eq!(maps.glow, None);
    }

    #[test]
    fn every_named_texture_is_listed() {
        let mat = Material::read(HEAD).unwrap();
        let textures = mat.textures();
        assert_eq!(textures.len(), 7, "{textures:?}");
        assert_eq!(textures[0].0, "DiffuseMap");
        assert_eq!(textures[0].1, r"\art\dynamic\head\texture\head_test_d");
        assert!(
            textures.iter().all(|(_, path)| !path.is_empty()),
            "empty paths are left out"
        );
        assert!(Material::read("<Material/>").unwrap().textures().is_empty());
    }

    #[test]
    fn a_material_without_maps_gives_none() {
        let mat = Material::read("<Material><Derived>Uber</Derived></Material>").unwrap();
        let maps = mat.surface_maps();
        assert_eq!(maps.normal, None);
        assert_eq!(maps.gloss, None);
        assert_eq!(mat.alpha_mode, AlphaMode::None);
        assert_eq!(mat.alpha_test, DEFAULT_ALPHA_TEST);
        assert_eq!(mat.wrinkles(), None);
        assert_eq!(mat.palette(), None);
    }

    #[test]
    fn a_full_alpha_mode_blends() {
        let mat = Material::read(
            "<Material><Derived>Uber</Derived><AlphaMode>Full</AlphaMode></Material>",
        )
        .unwrap();
        assert_eq!(mat.alpha_mode, AlphaMode::Blend);
    }

    #[test]
    fn an_empty_texture_path_counts_as_none() {
        let mat = Material::read(
            "<Material><input><semantic>GlossMap</semantic><type>texture</type><value></value></input></Material>",
        )
        .unwrap();
        assert_eq!(mat.surface_maps().gloss, None);
    }

    #[test]
    fn the_older_rotation_map_name_is_read_too() {
        let mat = Material::read(
            r"<Material><input><semantic>RotationMap</semantic><type>texture</type><value>\a\b_n</value></input></Material>",
        )
        .unwrap();
        assert_eq!(mat.surface_maps().normal.as_deref(), Some("b_n"));
    }

    #[test]
    fn wrinkles_read_their_maps_and_numbers() {
        let wrinkles = Material::read(HEAD).unwrap().wrinkles().unwrap();
        assert_eq!(wrinkles.map, "wrinkles_test_w");
        assert_eq!(wrinkles.mask.as_deref(), Some("wrinkles_test_wm"));
        assert_eq!(wrinkles.intensity, 0.75);
        assert_eq!(wrinkles.mult1, [1.0, 0.5, 0.25, 0.0]);
        // Three numbers, the fourth filled with 1.
        assert_eq!(wrinkles.mult2, [2.0, 2.0, 2.0, 1.0]);
    }

    #[test]
    fn surface_maps_name_the_wrinkle_maps() {
        let maps = Material::read(HEAD).unwrap().surface_maps();
        assert_eq!(maps.wrinkle.as_deref(), Some("wrinkles_test_w"));
        assert_eq!(maps.wrinkle_mask.as_deref(), Some("wrinkles_test_wm"));
        assert_eq!(maps.wrinkle_height, 0.002);
    }

    #[test]
    fn surface_maps_carry_the_recolouring() {
        let recolour = Material::read(HEAD)
            .unwrap()
            .surface_maps()
            .recolour
            .unwrap();
        // The surface keeps the path the `.mat` names, because that is
        // the folder the file is in.
        assert_eq!(
            recolour.palette_map,
            "resources/art/dynamic/head/texture/head_test_h.dds"
        );
        assert_eq!(
            recolour.mask_map,
            "resources/art/dynamic/head/texture/head_test_m.dds"
        );
        assert!(recolour.skin);
        assert_eq!(recolour.palettes[0].hue, 0.1);
        assert_eq!(recolour.palettes[0].contrast, 0.4);
        assert_eq!(recolour.palettes[0].specular, [0.5; 3]);
        // A palette map without a mask map gives no recolouring.
        let unmasked = Material::read(
            r"<Material><input><semantic>PaletteMap</semantic><type>texture</type><value>_h</value></input></Material>",
        )
        .unwrap();
        assert!(unmasked.palette().is_some());
        assert_eq!(unmasked.surface_maps().recolour, None);
    }

    #[test]
    fn wrinkle_weights_follow_the_nodes() {
        let wrinkles = Material::read(HEAD).unwrap().wrinkles().unwrap();
        // intensity 0.75, mult1 (1, 0.5, 0.25, 0), mult2 (2, 2, 2, 1)
        let channels = WrinkleChannels::in_order(&["brow", "smile", "squint", "none", "brow_up"]);
        assert_eq!(channels.nodes[4].layer, 0);
        assert!(channels.nodes[4].second);
        let values = vec![
            ("Brow".to_string(), 0.4),
            ("smile".to_string(), 1.0),
            ("brow_up".to_string(), 0.1),
            ("unused".to_string(), 1.0),
        ];
        let weights = channels.weights(&wrinkles, &values);
        // Layer 0: (0.4 × 1 + 0.1 × 2) × 0.75 = 0.45.
        assert!((weights[0] - 0.45).abs() < 1e-6);
        // Layer 1: 1 × 0.5 × 0.75 = 0.375.
        assert!((weights[1] - 0.375).abs() < 1e-6);
        // Layer 2 has no value this frame, and layer 3's multiplier is 0.
        assert_eq!(weights[2], 0.0);
        assert_eq!(weights[3], 0.0);
        let strong = vec![("brow".to_string(), 5.0)];
        assert_eq!(channels.weights(&wrinkles, &strong)[0], 1.0);
    }

    #[test]
    fn palette_reads_the_maps_and_the_defaults() {
        let recolour = Material::read(HEAD).unwrap().palette().unwrap();
        assert_eq!(recolour.palette_map, "head_test_h");
        assert_eq!(recolour.mask_map.as_deref(), Some("head_test_m"));
        assert_eq!(recolour.palettes[0].hsbc, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(recolour.palettes[0].specular, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(recolour.palettes[0].metallic_specular, [1.0; 4]);
        assert_eq!(recolour.palettes[1].hsbc, [0.0; 4]);
        assert_eq!(recolour.complexion, None);
    }

    #[test]
    fn numbers_that_do_not_parse_stay_text() {
        let mat = Material::read(HEAD).unwrap();
        assert_eq!(
            mat.input("flushtone").unwrap().value,
            Value::Text("not, numbers".into())
        );
        assert_eq!(mat.vector::<4>("FlushTone", 0.0), None);
    }

    #[test]
    fn look_follows_the_shader_and_alpha() {
        let look = Material::read(HEAD).unwrap().look();
        assert_eq!(look.cut, Some(0.25));
        assert!(!look.blended && !look.two_sided && !look.glows && look.recoloured);
        let glass = Material::read(
            "<Material><Derived>EmissiveOnly</Derived><AlphaMode>Blend</AlphaMode><IsTwoSided>True</IsTwoSided></Material>",
        )
        .unwrap()
        .look();
        assert!(glass.blended && glass.two_sided && glass.glows && !glass.recoloured);
        assert_eq!(glass.cut, None);
    }

    #[test]
    fn unknown_alpha_modes_are_kept() {
        let mat = Material::read("<Material><AlphaMode>Additive</AlphaMode></Material>").unwrap();
        assert_eq!(mat.alpha_mode, AlphaMode::Other("Additive".into()));
    }

    #[test]
    fn texture_names_and_paths() {
        assert_eq!(texture_name(r"\art\x\Head_Test_D"), "head_test_d");
        assert_eq!(texture_name("art/x/y_s.dds"), "y_s");
        assert_eq!(texture_name(r"\art\x\"), "x");
        assert_eq!(
            full_path(r"\art\Dynamic\x_d"),
            "resources/art/dynamic/x_d.dds"
        );
        assert_eq!(full_path("resources/art/x_d.DDS"), "resources/art/x_d.dds");
    }

    #[test]
    fn xml_reads_entities_cdata_and_empty_tags() {
        let root = read_xml(
            "\u{feff}<a x=\"1 > 0\"><b>&lt;&amp;&#65;&#x42;</b><c/><d><![CDATA[<raw>]]></d></a>",
        )
        .unwrap();
        assert_eq!(root.name, "a");
        assert_eq!(root.child_text("b"), Some("<&AB"));
        assert!(root.child("c").is_some());
        assert_eq!(root.child_text("d"), Some("<raw>"));
    }

    #[test]
    fn xml_refuses_broken_documents() {
        assert!(read_xml("<a><b></a>").is_err());
        assert!(read_xml("<a>").is_err());
        assert!(read_xml("</a>").is_err());
        assert!(read_xml("<a/><b/>").is_err());
        assert!(read_xml("").is_err());
        assert!(read_xml("<a>&bogus;</a>").is_err());
    }

    #[test]
    fn material_names_become_install_paths() {
        assert_eq!(
            install_path(r"\art\shaders\materials\props\Ship_Hull"),
            Some("resources/art/shaders/materials/props/ship_hull.mat".into())
        );
        assert_eq!(
            install_path("resources/art/x/Y.mat"),
            Some("resources/art/x/y.mat".into())
        );
        // A name with no folder is looked for in the materials folder.
        assert_eq!(
            install_path("loose_name"),
            Some("resources/art/shaders/materials/loose_name.mat".into())
        );
        assert_eq!(install_path("  "), None);
    }

    #[test]
    fn poly_type_and_visibility() {
        let m = Material::read(
            "<Material><PolyType>Ignore</PolyType><Visibility>Hidden</Visibility></Material>",
        )
        .unwrap();
        assert_eq!(m.poly_type, "Ignore");
        assert!(m.hidden);
        let plain = Material::read("<Material><Derived>Uber</Derived></Material>").unwrap();
        assert!(plain.poly_type.is_empty() && !plain.hidden);
    }

    #[test]
    fn anim_vfx_parses_layers_and_modes() {
        let src = r#"<Material>
            <Derived>AnimatedVFXAlphaBlend</Derived>
            <AlphaMode>Blend</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>art\fx\tex\a</value></input>
            <input><semantic>RotationMap1</semantic><type>texture</type><value>art\fx\tex\rot</value></input>
            <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>art\fx\tex\b</value></input>
            <input><semantic>Layer1Tile</semantic><type>vector4</type><value>1,2,3,4</value></input>
            <input><semantic>Layer3Tile</semantic><type>vector4</type><value>5,6,7,8</value></input>
            <input><semantic>LayerBlendModes</semantic><type>vector4</type><value>2,1,4,0</value></input>
            <input><semantic>FresnelEnable</semantic><type>bool</type><value>true</value></input>
            <input><semantic>FresnelParams</semantic><type>vector4</type><value>0,0.35,0.9,0.2</value></input>
            <input><semantic>Layer2Enable</semantic><type>bool</type><value>true</value></input>
        </Material>"#;
        let m = Material::read(src).unwrap();
        assert!(!m.additive());
        let vfx = m.anim_vfx().expect("anim_vfx");
        assert!(vfx.is_alpha_blend);
        assert!(!vfx.is_hueable);
        assert_eq!(
            vfx.rotation_map1.as_deref(),
            Some("resources/art/fx/tex/rot.dds")
        );
        assert_eq!(vfx.layer1_tile, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(vfx.layer3_tile, [5.0, 6.0, 7.0, 8.0]);
        assert_eq!(vfx.layer_blend_modes, [2.0, 1.0, 4.0, 0.0]);
        assert!(vfx.fresnel_enable);
        assert_eq!(vfx.fresnel_params, [0.0, 0.35, 0.9, 0.2]);
        assert!(vfx.layers[0].enable && vfx.layers[1].enable && !vfx.layers[2].enable);
        assert_eq!(vfx.clock_random_offset, [0.0; 4]);
        assert!(!vfx.fog_enable);
        let fogged = src.replace(
            "</Material>",
            "<input><semantic>FogEnable</semantic><type>bool</type><value>true</value></input></Material>",
        );
        let fogged = Material::read(&fogged).unwrap().anim_vfx().unwrap();
        assert!(fogged.fog_enable);
    }

    #[test]
    fn anim_flipbook_and_expanded_anim_uv_variants() {
        let fb_src = r#"<Material>
            <Derived>AnimatedFlipbookHueable</Derived>
            <AlphaMode>Add</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>art\fx\tex\atlas</value></input>
            <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,4,0,12</value></input>
            <input><semantic>CrossFadeBlend</semantic><type>bool</type><value>true</value></input>
            <input><semantic>FlipbookStartFrame</semantic><type>float</type><value>2</value></input>
            <input><semantic>FlipbookUsingRandomStartFrame</semantic><type>bool</type><value>true</value></input>
            <input><semantic>FlipbookEnableLooping</semantic><type>bool</type><value>true</value></input>
            <input><semantic>FlipbookTintColor</semantic><type>vector4</type><value>0.8,0.9,1.0,0.75</value></input>
            <input><semantic>AlphaRef</semantic><type>float</type><value>0.1</value></input>
            <input><semantic>DiffuseTextureAlphaMax</semantic><type>float</type><value>0.9</value></input>
            <input><semantic>BloomMaterialParams</semantic><type>vector2</type><value>0.5,1.2</value></input>
            <input><semantic>diffuseFlatColorProp</semantic><type>vector4</type><value>0.5,0.6,0.7,0.8</value></input>
            <input><semantic>ParticleHue0</semantic><type>vector4</type><value>0,0,0,0</value></input>
            <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.5,0.2,0.1,0.5</value></input>
            <input><semantic>ParticleHue2</semantic><type>vector4</type><value>1,1,1,1</value></input>
        </Material>"#;
        let fb_mat = Material::read(fb_src).unwrap();
        assert!(fb_mat.additive());
        assert!(fb_mat.look().glows);
        let fb = fb_mat.anim_flipbook().expect("anim_flipbook");
        assert!(!fb.is_alpha_blend);
        assert!(fb.is_hueable);
        assert_eq!(
            fb.diffuse_map.as_deref(),
            Some("resources/art/fx/tex/atlas.dds")
        );
        assert_eq!(fb.params, [4.0, 4.0, 0.0, 12.0]);
        assert!(fb.cross_fade_blend);
        assert_eq!(fb.start_frame, 2.0);
        assert!(fb.random_start_frame);
        assert!(fb.enable_looping);
        assert_eq!(fb.tint_color, [0.8, 0.9, 1.0, 0.75]);
        assert_eq!(fb.flat_color, [0.5, 0.6, 0.7, 0.8]);
        assert_eq!(fb.alpha_ref, 0.1);
        assert_eq!(fb.diffuse_alpha_max, 0.9);
        assert_eq!(fb.bloom, [0.5, 1.2]);
        assert!(fb.particle_hues.is_some());

        let fb_ab = Material::read(
            "<Material><Derived>AnimatedFlipbookAlphaBlendHueable</Derived><AlphaMode>Add</AlphaMode></Material>",
        )
        .unwrap();
        assert!(!fb_ab.additive());
        assert!(fb_ab.anim_flipbook().unwrap().is_alpha_blend);

        let uv_ab_hue = Material::read(r#"<Material>
            <Derived>AnimatedUVAlphaBlendHueable</Derived>
            <AlphaMode>Add</AlphaMode>
            <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>art\fx\tex\scroll</value></input>
            <input><semantic>animFresnelHue0</semantic><type>vector4</type><value>0.1,0.2,0.3,1</value></input>
            <input><semantic>animFresnelHue1</semantic><type>vector4</type><value>0.4,0.5,0.6,1</value></input>
            <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.2,0.4,0.8,0.5</value></input>
        </Material>"#).unwrap();
        assert!(!uv_ab_hue.additive());
        assert!(uv_ab_hue.look().glows);
        let layers = uv_ab_hue.anim_layers().expect("anim_layers");
        assert!(layers.is_alpha_blend);
        assert!(layers.is_hueable);
        assert_eq!(layers.hues[0], [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(layers.hues[1], [0.4, 0.5, 0.6, 1.0]);
        let hues = layers.particle_hues.expect("particle_hues");
        assert_eq!(hues[1], [0.2, 0.4, 0.8, 0.5]);

        let uv_hue = Material::read(
            "<Material><Derived>AnimatedUVHueable</Derived><AlphaMode>Test</AlphaMode></Material>",
        )
        .unwrap();
        assert!(uv_hue.additive());
        let uv_none = Material::read(
            "<Material><Derived>AnimatedUV</Derived><AlphaMode>None</AlphaMode></Material>",
        )
        .unwrap();
        assert!(!uv_none.additive());
    }
}
