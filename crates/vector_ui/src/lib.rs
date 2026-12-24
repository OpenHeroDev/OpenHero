//! Vector shapes drawn live by Bevy UI.
//!
//! [`VectorArt::from_svg`] reads an SVG into flat outlines, and a node with a
//! [`VectorShape`] draws them in a fragment shader (`vector.wgsl`) from the
//! distance to those outlines. There is no texture: edges and glows are worked
//! out for each screen pixel, so a shape is sharp at every size, and its parts
//! can be tinted, hidden, glowed or partly revealed while it is on screen.
//!
//! ```ignore
//! let art = VectorArt::from_svg(include_str!("health_bar.svg"))?;
//! commands.spawn((Node { width: px(400), height: px(24), ..default() }, VectorShape::new(&art)));
//! // later, with `id="fill"` on a path in the SVG:
//! shape.reveal("fill", 0.0, health / max_health);
//! ```
//!
//! Read: paths and every basic shape, transforms, groups with ids, solid,
//! linear and radial paints, strokes, opacity, and `feDropShadow` for glows.
//! What else an SVG holds is listed in [`VectorArt::warnings`]. Stroke joins
//! and ends are always round.

mod svg;

use std::sync::Arc;

use bevy::asset::embedded_asset;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;

pub use svg::SvgError;

/// The most colour stops one gradient keeps.
const MAX_STOPS: usize = 8;
/// In place of a paint's number: this part has none.
const NO_PAINT: u32 = u32::MAX;
const EVEN_ODD: u32 = 1;

/// A solid colour or gradient, as the shader reads it.
#[derive(ShaderType, Clone, Debug)]
struct Paint {
    /// Turns a point into gradient space: `row.xyz` against `(x, y, 1)`.
    /// `row_x.w` is 1 for a radial gradient, `row_y.w` the number of stops.
    row_x: Vec4,
    row_y: Vec4,
    /// sRGB, alpha not multiplied in.
    colors: [Vec4; MAX_STOPS],
    offsets: [Vec4; MAX_STOPS / 4],
}

/// One path of the picture, as the shader reads it.
#[derive(ShaderType, Clone, Debug)]
struct Part {
    /// Left, top, right and bottom of all it may colour, its glow included.
    bounds: Vec4,
    /// sRGB, multiplied into the paints.
    tint: Vec4,
    glow_color: Vec4,
    /// The glow's offset and its blur's standard deviation.
    glow: Vec4,
    /// The span of x it shows in, half the stroke's width, and its opacity.
    reveal: Vec4,
    /// First segment, end of the stroked ones, end of all, flags. The ones
    /// past the stroked end only close open outlines for the fill.
    range: UVec4,
    /// The fill's and the stroke's paint.
    paints: UVec4,
}

impl Part {
    fn fit_bounds(&mut self, outline: Rect) {
        // Past three deviations a blur is invisible; one unit more for the
        // smoothed edge.
        let blur = if self.glow_color.w > 0.0 {
            self.glow.z * 3.0
        } else {
            0.0
        };
        let grown = outline.inflate(self.reveal.z + blur + 1.0);
        let shift = self.glow.xy();
        let min = grown.min + shift.min(Vec2::ZERO);
        let max = grown.max + shift.max(Vec2::ZERO);
        self.bounds = Vec4::new(min.x, min.y, max.x, max.y);
    }
}

/// What does not change after reading: shared by every shape showing it.
#[derive(Debug)]
struct Outlines {
    size: Vec2,
    /// Start and end points.
    segments: Vec<Vec4>,
    paints: Vec<Paint>,
    /// For each part, the ids it answers to: its own and its groups'.
    ids: Vec<Vec<String>>,
    /// For each part, its outline's box without stroke or glow.
    boxes: Vec<Rect>,
    warnings: Vec<String>,
}

/// A vector picture read from an SVG. Cheap to clone.
#[derive(Clone, Debug)]
pub struct VectorArt {
    outlines: Arc<Outlines>,
    parts: Vec<Part>,
}

impl VectorArt {
    pub fn from_svg(text: &str) -> Result<Self, SvgError> {
        svg::read(text)
    }

    /// Its own width and height, in SVG pixels.
    pub fn size(&self) -> Vec2 {
        self.outlines.size
    }

    /// What the SVG asked for that this cannot draw.
    pub fn warnings(&self) -> &[String] {
        &self.outlines.warnings
    }

    /// Every id the SVG names a path or group with.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.outlines.ids.iter().flatten().map(String::as_str)
    }
}

/// Draws a [`VectorArt`] over its whole node, with its own live state.
///
/// Every change is by an id from the SVG; a group's id reaches all of its
/// paths. An unknown id changes nothing, and the method returns false.
#[derive(Component, Clone, Debug)]
#[require(Node)]
pub struct VectorShape(VectorArt);

impl VectorShape {
    pub fn new(art: &VectorArt) -> Self {
        Self(art.clone())
    }

    fn each(&mut self, id: &str, mut change: impl FnMut(&mut Part, Rect)) -> bool {
        let outlines = &self.0.outlines;
        let mut found = false;
        for (i, part) in self.0.parts.iter_mut().enumerate() {
            if outlines.ids[i].iter().any(|own| own == id) {
                change(part, outlines.boxes[i]);
                found = true;
            }
        }
        found
    }

    /// Shows only from `from` to `to` of the width, each 0 to 1: a bar's fill.
    pub fn reveal(&mut self, id: &str, from: f32, to: f32) -> bool {
        self.each(id, |part, outline| {
            let at = |t: f32| outline.min.x + outline.width() * t;
            // A full side also lets the stroke and glow past it.
            part.reveal.x = if from <= 0.0 { f32::MIN } else { at(from) };
            part.reveal.y = if to >= 1.0 { f32::MAX } else { at(to) };
        })
    }

    /// Multiplies a colour into the paints. White is the SVG's own look, and
    /// no alpha hides the part.
    pub fn tint(&mut self, id: &str, color: impl Into<Color>) -> bool {
        let tint = srgb(color.into());
        self.each(id, |part, _| part.tint = tint)
    }

    /// Replaces the glow around the part. `blur` is the standard deviation in
    /// SVG pixels.
    pub fn glow(&mut self, id: &str, color: impl Into<Color>, blur: f32) -> bool {
        let color = srgb(color.into());
        self.each(id, |part, outline| {
            part.glow_color = color;
            part.glow = Vec4::new(0.0, 0.0, blur.max(0.01), 0.0);
            part.fit_bounds(outline);
        })
    }
}

fn srgb(color: Color) -> Vec4 {
    let c = color.to_srgba();
    Vec4::new(c.red, c.green, c.blue, c.alpha)
}

/// What the shader is given. [`VectorPlugin`] makes and fills it.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct VectorMaterial {
    #[uniform(0)]
    size: Vec4,
    #[storage(1, read_only)]
    segments: Handle<ShaderBuffer>,
    #[storage(2, read_only)]
    paints: Handle<ShaderBuffer>,
    #[storage(3, read_only)]
    parts: Handle<ShaderBuffer>,
}

impl UiMaterial for VectorMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://vector_ui/vector.wgsl".into()
    }
}

/// Needed once for [`VectorShape`] nodes to draw.
pub struct VectorPlugin;

impl Plugin for VectorPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "vector.wgsl");
        app.add_plugins(UiMaterialPlugin::<VectorMaterial>::default())
            .add_systems(PostUpdate, upload);
    }
}

/// Hands changed shapes to the GPU. Only the parts can change on a shape that
/// is already there, so that is all that is sent again.
fn upload(
    mut commands: Commands,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VectorMaterial>>,
    shapes: Query<
        (
            Entity,
            Ref<VectorShape>,
            Option<&MaterialNode<VectorMaterial>>,
        ),
        Changed<VectorShape>,
    >,
) {
    for (entity, shape, material) in &shapes {
        let VectorArt { outlines, parts } = &shape.0;
        if !shape.is_added()
            && let Some(material) = material.and_then(|m| materials.get(&m.0))
            && let Some(mut buffer) = buffers.get_mut(&material.parts)
        {
            buffer.set_data(parts.clone());
            continue;
        }
        let material = VectorMaterial {
            size: outlines.size.extend(0.0).extend(0.0),
            segments: buffers.add(ShaderBuffer::from(outlines.segments.clone())),
            paints: buffers.add(ShaderBuffer::from(outlines.paints.clone())),
            parts: buffers.add(ShaderBuffer::from(parts.clone())),
        };
        commands
            .entity(entity)
            .insert(MaterialNode(materials.add(material)));
    }
}

#[cfg(test)]
mod tests {
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    #[test]
    fn the_shader_is_valid() {
        // Bevy's one import, by hand.
        let source = include_str!("vector.wgsl").replace(
            "#import bevy_ui::ui_vertex_output::UiVertexOutput",
            "struct UiVertexOutput { @location(0) uv: vec2<f32> }",
        );
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }
}
