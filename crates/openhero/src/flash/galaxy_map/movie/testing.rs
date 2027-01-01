//! Small movies for the tests.

use std::sync::Arc;

use swf::{
    Color, FillStyle, Fixed16, LineStyle, PlaceObject, PlaceObjectAction, Point, PointDelta,
    Rectangle, Shape, ShapeFlag, ShapeRecord, ShapeStyles, Sprite, StyleChangeData, SwfStr, Tag,
    Twips,
};

use super::Library;

pub(in super::super) const RED: Color = Color::from_rgb(0xff0000, 255);
pub(in super::super) const CLEAR: Color = Color::from_rgb(0xff0000, 0);

/// Write a movie with these tags.
pub(in super::super) fn movie(tags: &[Tag]) -> Arc<Vec<u8>> {
    let mut out = Vec::new();
    swf::write_swf(&swf::Header::default_with_swf_version(8), tags, &mut out).unwrap();
    Arc::new(out)
}

/// Load one movie, named `test`.
pub(in super::super) fn library(tags: &[Tag]) -> Arc<Library> {
    let bytes = movie(tags);
    let read = |name: &str| (name == "test").then(|| bytes.clone());
    Arc::new(Library::load(&read, &["test"]))
}

pub(in super::super) fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rectangle<Twips> {
    Rectangle {
        x_min: Twips::from_pixels(x0),
        y_min: Twips::from_pixels(y0),
        x_max: Twips::from_pixels(x1),
        y_max: Twips::from_pixels(y1),
    }
}

/// The records of a closed outline through these points.
pub(in super::super) fn outline(points: &[(f64, f64)], fill: u32, line: u32) -> Vec<ShapeRecord> {
    let mut records = vec![ShapeRecord::StyleChange(Box::new(StyleChangeData {
        move_to: Some(Point::from_pixels(points[0].0, points[0].1)),
        fill_style_0: None,
        fill_style_1: (fill > 0).then_some(fill),
        line_style: (line > 0).then_some(line),
        new_styles: None,
    }))];
    for i in 0..points.len() {
        let (from, to) = (points[i], points[(i + 1) % points.len()]);
        records.push(ShapeRecord::StraightEdge {
            delta: PointDelta::from_pixels(to.0 - from.0, to.1 - from.1),
        });
    }
    records
}

pub(in super::super) fn shape(
    id: u16,
    bounds: Rectangle<Twips>,
    fills: Vec<FillStyle>,
    lines: Vec<LineStyle>,
    records: Vec<ShapeRecord>,
) -> Tag<'static> {
    Tag::DefineShape(Box::new(Shape {
        version: 3,
        id,
        shape_bounds: bounds.clone(),
        edge_bounds: bounds,
        flags: ShapeFlag::empty(),
        styles: ShapeStyles {
            fill_styles: fills,
            line_styles: lines,
        },
        shape: records,
    }))
}

/// A box of one colour.
pub(in super::super) fn block(
    id: u16,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    c: Color,
) -> Tag<'static> {
    let points = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    shape(
        id,
        rect(x0, y0, x1, y1),
        vec![FillStyle::Color(c)],
        vec![],
        outline(&points, 1, 0),
    )
}

/// A box of 10 by 10 pixels from the corner.
pub(in super::super) fn unit(id: u16) -> Tag<'static> {
    block(id, 0.0, 0.0, 10.0, 10.0, RED)
}

fn place_object(depth: u16, action: PlaceObjectAction) -> PlaceObject<'static> {
    PlaceObject {
        version: 3,
        action,
        depth,
        matrix: None,
        color_transform: None,
        ratio: None,
        name: None,
        clip_depth: None,
        class_name: None,
        filters: None,
        background_color: None,
        blend_mode: None,
        clip_actions: None,
        has_image: false,
        is_bitmap_cached: None,
        is_visible: None,
        amf_data: None,
    }
}

pub(in super::super) fn place(depth: u16, id: u16) -> PlaceObject<'static> {
    place_object(depth, PlaceObjectAction::Place(id))
}

pub(in super::super) fn named(depth: u16, id: u16, name: &'static str) -> PlaceObject<'static> {
    PlaceObject {
        name: Some(SwfStr::from_utf8_str(name)),
        ..place(depth, id)
    }
}

pub(in super::super) fn change(depth: u16) -> PlaceObject<'static> {
    place_object(depth, PlaceObjectAction::Modify)
}

pub(in super::super) fn replace(depth: u16, id: u16) -> PlaceObject<'static> {
    place_object(depth, PlaceObjectAction::Replace(id))
}

pub(in super::super) fn tag(place: PlaceObject<'static>) -> Tag<'static> {
    Tag::PlaceObject(Box::new(place))
}

pub(in super::super) fn remove(depth: u16) -> Tag<'static> {
    Tag::RemoveObject(swf::RemoveObject {
        depth,
        character_id: None,
    })
}

pub(in super::super) fn label(name: &'static str) -> Tag<'static> {
    Tag::FrameLabel(swf::FrameLabel {
        label: SwfStr::from_utf8_str(name),
        is_anchor: false,
    })
}

pub(in super::super) fn matrix(numbers: [f32; 4], x: f64, y: f64) -> Option<swf::Matrix> {
    Some(swf::Matrix {
        a: Fixed16::from_f32(numbers[0]),
        b: Fixed16::from_f32(numbers[1]),
        c: Fixed16::from_f32(numbers[2]),
        d: Fixed16::from_f32(numbers[3]),
        tx: Twips::from_pixels(x),
        ty: Twips::from_pixels(y),
    })
}

pub(in super::super) fn at(x: f64, y: f64) -> Option<swf::Matrix> {
    matrix([1.0, 0.0, 0.0, 1.0], x, y)
}

pub(in super::super) fn sprite(id: u16, tags: Vec<Tag<'static>>) -> Tag<'static> {
    let frames = tags.iter().filter(|t| matches!(t, Tag::ShowFrame)).count();
    Tag::DefineSprite(Sprite {
        id,
        num_frames: frames as u16,
        tags,
    })
}

pub(in super::super) fn export(id: u16, name: &'static str) -> Tag<'static> {
    Tag::ExportAssets(vec![swf::ExportedAsset {
        id,
        name: SwfStr::from_utf8_str(name),
    }])
}

/// Bytecode for the tests.
pub(in super::super) mod code {
    use swf::Tag;

    pub(crate) const PLAY: &[u8] = &[0x06];
    pub(crate) const STOP: &[u8] = &[0x07];
    pub(crate) const MULTIPLY: &[u8] = &[0x0c];
    pub(crate) const GET: &[u8] = &[0x1c];
    pub(crate) const SET: &[u8] = &[0x1d];
    pub(crate) const RANDOM: &[u8] = &[0x30];
    pub(crate) const ADD: &[u8] = &[0x47];
    pub(crate) const GET_MEMBER: &[u8] = &[0x4e];
    pub(crate) const SET_MEMBER: &[u8] = &[0x4f];
    pub(crate) const CALL_METHOD: &[u8] = &[0x52];
    /// Go to the frame on the stack and stop.
    pub(crate) const GOTO_VALUE: &[u8] = &[0x9f, 1, 0, 0];

    fn long(code: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![code];
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    pub(crate) fn text(value: &str) -> Vec<u8> {
        let mut data = vec![0];
        data.extend_from_slice(value.as_bytes());
        data.push(0);
        long(0x96, &data)
    }

    pub(crate) fn number(value: i32) -> Vec<u8> {
        let mut data = vec![7];
        data.extend_from_slice(&value.to_le_bytes());
        long(0x96, &data)
    }

    /// Go to a frame, counted from 0, and stop.
    pub(crate) fn goto(frame: u16) -> Vec<u8> {
        long(0x81, &frame.to_le_bytes())
    }

    pub(crate) fn goto_label(label: &str) -> Vec<u8> {
        let mut data = label.as_bytes().to_vec();
        data.push(0);
        long(0x8c, &data)
    }

    /// The bytes of a whole script. The tests keep them until they end.
    pub(crate) fn bytes(parts: &[&[u8]]) -> &'static [u8] {
        let mut all = parts.concat();
        all.push(0);
        all.leak()
    }

    pub(crate) fn script(parts: &[&[u8]]) -> Tag<'static> {
        Tag::DoAction(bytes(parts))
    }
}
