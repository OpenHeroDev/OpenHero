//! OpenHero patch: pictures inside a line of text, tried on the text that SWTOR
//! makes for a reply in a conversation.

use super::*;
use crate::font::{FontDescriptor, FontFileData};
use crate::string::WString;
use flate2::read::DeflateDecoder;
use gc_arena::{Mutation, arena::rootless_mutate};
use ruffle_common::tag_utils::SwfMovieData;
use std::io::Read;

const DEVICE_FONT: &[u8] = include_bytes!("../../../assets/notosans.subset.ttf.gz");
const DARK_SIDE: &str =
    "<img src='img://gfx/symbols/dark_side.dds' vspace='-16' width='32' height='32'/>";

/// One font for everything, and a picture for every address.
struct Host<'gc> {
    mc: &'gc Mutation<'gc>,
    font: Font<'gc>,
    asked: Vec<String>,
}

impl<'gc> LayoutContext<'gc> for Host<'gc> {
    fn gc(&self) -> &'gc Mutation<'gc> {
        self.mc
    }

    fn get_embedded_font_by_name(
        &self,
        _name: &str,
        _font_type: FontType,
        _is_bold: bool,
        _is_italic: bool,
        _movie: Option<SwfMovie<'gc>>,
    ) -> Option<Font<'gc>> {
        Some(self.font)
    }

    fn default_font(&mut self, _: DefaultFont, _: bool, _: bool) -> Vec<Font<'gc>> {
        vec![self.font]
    }

    fn get_or_sort_device_fonts(&mut self, _: &str, _: bool, _: bool) -> Vec<Font<'gc>> {
        vec![self.font]
    }

    fn picture(&mut self, address: &str) -> Option<BitmapData<'gc>> {
        self.asked.push(address.to_string());
        Some(BitmapData::new(self.mc, 32, 32, true, 0))
    }

    fn scaleform_load_order(&self) -> bool {
        true
    }
}

/// Lays out `html` at 16 pixels, in lines of `width` pixels when there is one,
/// and hands it to `check` with the addresses of the pictures it asked for.
fn laid_out(
    html: &str,
    align: swf::TextAlign,
    width: Option<f64>,
    check: impl for<'gc> FnOnce(&Layout<'gc>, &[String]),
) {
    rootless_mutate(|mc| {
        let mut data = Vec::new();
        DeflateDecoder::new(DEVICE_FONT)
            .read_to_end(&mut data)
            .expect("the font is unpacked");
        let descriptor = FontDescriptor::from_parts("Noto Sans", false, false);
        let data = FontFileData::new(data);
        let font = Font::from_font_file(mc, descriptor, data, 0, FontType::Embedded).unwrap();
        let mut host = Host {
            mc,
            font,
            asked: Vec::new(),
        };
        let format = TextFormat {
            size: Some(16.0),
            align: Some(align),
            ..Default::default()
        };
        let html = WString::from_utf8(html);
        let spans = FormatSpans::from_html(&html, format, None, false, false, 8);
        let params = LayoutParams {
            movie: SwfMovie::new(mc, SwfMovieData::empty(8, None)),
            is_input: false,
            is_word_wrap: width.is_some(),
            font_type: FontType::Embedded,
        };
        let width = width.map(Twips::from_pixels);
        let layout = lower_from_text_spans(&spans, &mut host, params, width);
        check(&layout, &host.asked);
    })
}

/// Where the character at `position` starts, in pixels.
fn start_of(layout: &Layout<'_>, position: usize) -> f64 {
    let place = layout.char_bounds(position).expect("the text has it");
    place.x_min.to_pixels()
}

#[test]
fn a_sign_stands_in_front_of_the_words_and_does_not_make_the_line_higher() {
    let left = swf::TextAlign::Left;
    let mut plain = None;
    laid_out("&nbsp;Fine, then.", left, None, |layout, asked| {
        assert!(layout.pictures().is_empty() && asked.is_empty());
        let line = &layout.lines()[0];
        plain = Some((layout.text_size(), line.ascent(), start_of(layout, 1)));
    });
    let (size, ascent, first) = plain.unwrap();

    let html = format!("{DARK_SIDE}&nbsp;Fine, then.");
    laid_out(&html, left, None, |layout, asked| {
        // It is measured twice, because the field is as wide as its text.
        assert!(!asked.is_empty());
        for address in asked {
            assert_eq!(address, "img://gfx/symbols/dark_side.dds:32,32");
        }
        // The sign takes the 32 pixels of its width in front of the words.
        assert_eq!(start_of(layout, 0), 0.0);
        assert_eq!(start_of(layout, 1), 32.0);
        assert!((start_of(layout, 2) - first - 32.0).abs() < 0.1);
        let wider = layout.text_size().width() - size.width();
        assert!((wider.to_pixels() - 32.0).abs() < 0.1);
        assert_eq!(layout.text_size().height(), size.height());
        assert_eq!(layout.lines()[0].ascent(), ascent);

        // Its middle is on the middle of the line, so it is larger than that.
        let pictures = layout.pictures();
        let [(_, place)] = pictures.as_slice() else {
            panic!("{} pictures", pictures.len());
        };
        let line = layout.lines()[0].bounds();
        assert_eq!(place.x_min, Twips::ZERO);
        assert_eq!(place.width().to_pixels(), 32.0);
        assert_eq!(place.height().to_pixels(), 32.0);
        let off = (place.y_min + place.y_max) - (line.offset_y() + line.extent_y());
        assert!(off.get().abs() <= 1, "{off:?}");
        assert!(place.y_min < line.offset_y() && line.extent_y() < place.y_max);
    });
}

#[test]
fn only_the_two_signs_are_drawn() {
    let icon = "<img src='img://gfx/icons/heal.dds' width='32' height='32'/>Fine";
    laid_out(icon, swf::TextAlign::Left, None, |layout, asked| {
        assert!(layout.pictures().is_empty() && asked.is_empty());
        // The space that stands for it is that of a tiny font.
        assert!(start_of(layout, 1) < 1.0);
    });
    let sign = "<img src='img://gfx/symbols/Light_Side.dds' width='20' height='20'/>Fine";
    laid_out(sign, swf::TextAlign::Left, None, |layout, _| {
        assert_eq!(layout.pictures().len(), 1);
        assert_eq!(start_of(layout, 1), 20.0);
    });
}

#[test]
fn a_reply_of_two_lines_keeps_the_height_of_its_lines() {
    let html = format!("{DARK_SIDE}&nbsp;Fine, then. Have it your way.");
    laid_out(&html, swf::TextAlign::Left, Some(120.0), |layout, _| {
        let lines = layout.lines();
        assert!(lines.len() >= 2, "{} lines", lines.len());
        let height = lines[0].bounds().height();
        assert!(height.to_pixels() > 16.0);
        for line in lines {
            assert_eq!(line.bounds().height(), height);
        }
        assert!(lines[1].offset_y() >= lines[0].extent_y());
        // The sign stays with the first line.
        let pictures = layout.pictures();
        assert_eq!(pictures.len(), 1);
        assert!(pictures[0].1.y_min < lines[0].offset_y());
    });
}

#[test]
fn a_centred_line_counts_the_sign() {
    let centre = swf::TextAlign::Center;
    let html = format!("{DARK_SIDE}Fine");
    laid_out(&html, centre, Some(200.0), |layout, _| {
        let (left, right) = (start_of(layout, 0), layout.bounds().extent_x().to_pixels());
        assert!((left + right - 200.0).abs() < 0.2, "{left} to {right}");
        assert_eq!(start_of(layout, 1), left + 32.0);
        assert_eq!(layout.pictures()[0].1.x_min.to_pixels(), left);
    });
}
