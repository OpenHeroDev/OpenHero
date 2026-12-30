//! The five cast bars: the player's, the target's, the target's target's, the
//! focus target's and the companion's.
//!
//! Each bar is one entity that stays for the whole run. [`show_cast_bars`]
//! writes the cast of its unit into the bar's clips once a frame, and the kit
//! in `material` draws them. A hidden bar costs one comparison.
//!
//! The clips and all numbers are those of SWTOR's own cast bar. A mirrored
//! bar has its icon on the right side, and its texts change sides with it. Its
//! fill still grows from the left to the right, as in SWTOR.

use std::sync::Arc;

use bevy::prelude::*;

use super::art::{CASTBAR, Picture, log_once};
use super::bars::BarWithTail;
use super::clips::{ClipId, ClipTree};
use super::data::{
    CastEnd, CastKey, CastLook, CastUnit, UnitFrameData, cast_time_text, update_unit_frame_data,
};
use super::layout::{
    FrameLayout, HudScreen, InterfaceSources, Placement, castbar_order, follow_profile,
};
use super::material::{FrameKit, FrameSurface};
use super::text::{Align, BoxWidth, FontStyle, TextBox, Vertical, escape};
use crate::flash::{FlashSet, Overlay, docks};

/// The width of the full fill.
const BAR_WIDTH: f32 = 216.0;
/// The width of the box for the ability's name. A longer name is cut.
const NAME_WIDTH: f32 = 150.0;
/// The letter size of the ability's name and of the time.
const TEXT_SIZE: f32 = 10.0;
/// The letter size of the word that says why a cast ended.
const WORD_SIZE: f32 = 12.0;
/// Where the bar's own origin is in its window. The background reaches a
/// little past the window's top left corner. The clip in [`CASTBAR`] is the
/// bar without the window around it, so this has to be added here.
const ORIGIN_IN_WINDOW: f64 = -5.0;

/// Adds the cast bars. The Flash HUD's plugin adds this only while Bevy draws
/// the cast bars.
pub(crate) struct CastBarPlugin;

impl Plugin for CastBarPlugin {
    fn build(&self, app: &mut App) {
        // The kit's drawing system runs later, in `PostUpdate`, so a change
        // reaches the screen in the same frame.
        app.add_systems(
            Update,
            (
                spawn_cast_bars
                    .run_if(resource_exists::<FrameKit>)
                    .run_if(not(any_with_component::<CastBar>)),
                show_cast_bars.run_if(any_with_component::<CastBar>),
            )
                .chain()
                .in_set(FlashSet)
                .after(update_unit_frame_data)
                .after(follow_profile)
                .after(docks::step_aside),
        );
    }
}

/// Where the parts of a cast bar are, in the movie's pixels.
#[derive(Debug, PartialEq)]
struct Sides {
    /// 1, or -1 for pictures that are mirrored left to right.
    mirror: f32,
    /// The background and the finish glow.
    background: Vec2,
    bar: Vec2,
    cancel_glow: Vec2,
    word: Vec2,
    name: Vec2,
    name_align: Align,
    time: Vec2,
    time_width: BoxWidth,
    /// The icon and the cross over it.
    icon: Vec2,
}

/// The icon is on the left.
const NORMAL: Sides = Sides {
    mirror: 1.0,
    background: Vec2::ZERO,
    bar: Vec2::new(46.0, 8.0),
    cancel_glow: Vec2::new(60.0, -11.0),
    word: Vec2::new(164.0, 14.0),
    name: Vec2::new(46.0, 17.0),
    name_align: Align::Left,
    time: Vec2::new(255.0, 17.0),
    time_width: BoxWidth::GrowLeft,
    icon: Vec2::new(22.0, 9.0),
};

/// The icon is on the right. The player's bar is mirrored by default.
const MIRRORED: Sides = Sides {
    mirror: -1.0,
    background: Vec2::new(272.0, 0.0),
    bar: Vec2::new(10.0, 8.0),
    cancel_glow: Vec2::new(212.0, -11.0),
    word: Vec2::new(108.0, 14.0),
    name: Vec2::new(75.0, 17.0),
    name_align: Align::Right,
    time: Vec2::new(17.0, 17.0),
    time_width: BoxWidth::GrowRight,
    icon: Vec2::new(228.0, 9.0),
};

fn sides(mirrored: bool) -> &'static Sides {
    if mirrored { &MIRRORED } else { &NORMAL }
}

/// The clips of one cast bar.
#[derive(Debug, Clone, Copy)]
struct Parts {
    background: ClipId,
    finish_glow: ClipId,
    bar: BarWithTail,
    cancel_glow: ClipId,
    word: ClipId,
    name: ClipId,
    time: ClipId,
    icon: ClipId,
    /// The cross over the icon.
    cross: ClipId,
}

impl Parts {
    fn new(tree: &mut ClipTree) -> Self {
        Self {
            background: tree.find("mc_castBarBG"),
            finish_glow: tree.find("mc_additive_frame"),
            bar: BarWithTail::new(tree, "mc_castBar", BAR_WIDTH),
            cancel_glow: tree.find("mc_cancelGlow"),
            word: tree.find("mc_cancelTextbox"),
            name: tree.find("mc_nameTextbox"),
            time: tree.find("mc_countdownTextbox"),
            icon: tree.find("mc_iconAttach"),
            cross: tree.find("mc_icon_cancel"),
        }
    }

    /// Put every part in its place. The widths of the background and the
    /// finish glow stay as the movie has them. The red glow is set to exactly
    /// 1 sideways, as SWTOR does, and keeps its height.
    fn arrange(&self, tree: &mut ClipTree, sides: &Sides) {
        for clip in [self.background, self.finish_glow] {
            let drawn = tree.scale(clip);
            tree.set_scale(clip, Vec2::new(drawn.x.abs() * sides.mirror, drawn.y));
            tree.set_position(clip, sides.background);
        }
        tree.set_scale(self.bar.clip(), Vec2::ONE);
        tree.set_position(self.bar.clip(), sides.bar);
        let height = tree.scale(self.cancel_glow).y;
        tree.set_scale(self.cancel_glow, Vec2::new(sides.mirror, height));
        tree.set_position(self.cancel_glow, sides.cancel_glow);
        tree.set_position(self.word, sides.word);
        tree.set_position(self.name, sides.name);
        tree.set_position(self.time, sides.time);
        tree.set_position(self.icon, sides.icon);
        tree.set_position(self.cross, sides.icon);
    }
}

/// The colours of the texts, from the game's own colour table.
#[derive(Debug, Clone, Copy)]
struct Colours {
    /// The name and the time.
    text: [u8; 3],
    /// The name and the time after a cast was stopped.
    stopped: [u8; 3],
    /// The word that says why a cast ended.
    word: [u8; 3],
}

/// The words for the ways a cast can fail, in the game's language.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Words {
    cancelled: String,
    interrupted: String,
    missed: String,
}

impl Words {
    /// Reads the words from SWTOR's `portraitbar` string table. `read` returns
    /// a file of the installation. A word that `language` lacks is taken from
    /// the English table. The words typed here are used only when neither
    /// table can be read.
    fn read(language: &str, read: impl Fn(&str) -> Option<Vec<u8>>) -> Self {
        const ENGLISH: &str = "en-us";
        let mut languages = vec![language];
        if language != ENGLISH {
            languages.push(ENGLISH);
        }
        let files: Vec<Vec<u8>> = languages
            .iter()
            .filter_map(|language| read(&fmt_swtor::stb::path(language, "gui.portraitbar")))
            .collect();
        let entries: Vec<_> = files
            .iter()
            .filter_map(|file| fmt_swtor::stb::read(file).ok())
            .flatten()
            .collect();
        let word = |end: CastEnd, typed: &str| {
            // The tables number their strings in the low half of each id.
            let found = entries
                .iter()
                .find(|e| Some(e.id as u32) == end.word_id() && !e.text.trim().is_empty());
            found.map_or_else(
                || {
                    log_once(format!("the string table has no word for {end:?}"));
                    typed.to_string()
                },
                |e| e.text.trim_end().to_string(),
            )
        };
        Self {
            cancelled: word(CastEnd::Cancelled, "CANCELED"),
            interrupted: word(CastEnd::Interrupted, "INTERRUPTED"),
            missed: word(CastEnd::Missed, "FAILED"),
        }
    }

    /// The word for an end, or `None` for an end that shows no word.
    fn of(&self, end: CastEnd) -> Option<&str> {
        match end {
            CastEnd::Finished | CastEnd::Stopped => None,
            CastEnd::Cancelled => Some(&self.cancelled),
            CastEnd::Interrupted => Some(&self.interrupted),
            CastEnd::Missed => Some(&self.missed),
        }
    }
}

/// One of the five cast bars. Its picture is the [`FrameSurface`] beside it.
#[derive(Component)]
pub(crate) struct CastBar {
    unit: CastUnit,
    parts: Parts,
    colours: Colours,
    words: Arc<Words>,
    /// The side the parts were last arranged for.
    mirrored: Option<bool>,
    /// The cast whose icon is on the bar.
    icon_of: Option<CastKey>,
    /// What the name was last written for: the cast, whether the bar was
    /// mirrored, and whether the cast had been stopped.
    named: Option<(CastKey, bool, bool)>,
}

impl CastBar {
    fn new(unit: CastUnit, tree: &mut ClipTree, colours: Colours, words: Arc<Words>) -> Self {
        Self {
            unit,
            parts: Parts::new(tree),
            colours,
            words,
            mirrored: None,
            icon_of: None,
            named: None,
        }
    }

    /// Whose casts the bar shows.
    pub(crate) fn unit(&self) -> CastUnit {
        self.unit
    }

    fn name_box(sides: &Sides, colour: [u8; 3]) -> TextBox {
        TextBox {
            align: sides.name_align,
            width: BoxWidth::Fixed(NAME_WIDTH),
            ..TextBox::new(Some(TEXT_SIZE), colour)
        }
    }

    fn time_box(sides: &Sides, colour: [u8; 3]) -> TextBox {
        TextBox {
            width: sides.time_width,
            ..TextBox::new(Some(TEXT_SIZE), colour)
        }
    }

    fn word_box(colour: [u8; 3]) -> TextBox {
        TextBox {
            width: BoxWidth::GrowBoth,
            vertical: Vertical::Center,
            ..TextBox::new(Some(WORD_SIZE), colour)
        }
    }

    /// Put the icon of `cast` on the bar. `load` is called once for each cast,
    /// because it can read the installation.
    fn set_icon(
        &mut self,
        tree: &mut ClipTree,
        cast: CastKey,
        load: impl FnOnce() -> Option<Arc<Picture>>,
    ) {
        if self.icon_of == Some(cast) {
            return;
        }
        self.icon_of = Some(cast);
        tree.set_picture(self.parts.icon, load());
    }

    /// Write one moment of a cast into the clips. `alpha` is the window's own
    /// alpha from the profile. The clips ignore a value they already have, so
    /// a bar where nothing moved is not drawn again.
    fn show(
        &mut self,
        tree: &mut ClipTree,
        cast: CastKey,
        name: &str,
        look: &CastLook,
        mirrored: bool,
        alpha: f32,
    ) {
        let parts = self.parts;
        let sides = sides(mirrored);
        if self.mirrored != Some(mirrored) {
            self.mirrored = Some(mirrored);
            parts.arrange(tree, sides);
        }
        // The word goes with the red glow, the cross and the red texts.
        let word = look.end.and_then(|end| self.words.of(end));
        let stopped = word.is_some();
        tree.set_visible(parts.finish_glow, look.end == Some(CastEnd::Finished));
        tree.set_visible(parts.cancel_glow, stopped);
        tree.set_visible(parts.cross, stopped);
        tree.set_visible(parts.word, stopped);
        tree.set_visible(parts.bar.clip(), !stopped);
        if let Some(word) = word {
            tree.set_text(parts.word, &Self::word_box(self.colours.word), word);
        } else {
            parts.bar.set(tree, look.fill);
        }
        let colour = if stopped {
            self.colours.stopped
        } else {
            self.colours.text
        };
        let wanted = Some((cast, mirrored, stopped));
        if self.named != wanted {
            self.named = wanted;
            tree.set_text(parts.name, &Self::name_box(sides, colour), &escape(name));
        }
        // The time has one decimal, so this text is a new one only ten times a
        // second. The tree keeps the picture of a text that stayed the same.
        let time = cast_time_text(look);
        tree.set_text(parts.time, &Self::time_box(sides, colour), &time);
        tree.set_alpha(ClipId::ROOT, look.alpha * alpha);
    }
}

/// The bar's origin on the screen and its scale, both in physical pixels.
///
/// The profile's rule gives logical pixels, and [`FrameSurface`] wants
/// physical ones, so both are multiplied by the window's scale factor.
/// `UiScale` is left out on purpose. The Flash HUD ignores it, and the kit
/// divides it out again when it writes the node. For the same reason
/// `Placement::node`, which also divides by it, must not be used here.
fn on_screen(placed: &Placement, scale_factor: f64) -> (Vec2, f32) {
    let edge = |at: f64| ((at + ORIGIN_IN_WINDOW * placed.scale) * scale_factor) as f32;
    (
        Vec2::new(edge(placed.left), edge(placed.top)),
        (placed.scale * scale_factor) as f32,
    )
}

/// Makes the five bars once the kit has read the artwork. They start hidden.
fn spawn_cast_bars(
    mut commands: Commands,
    kit: Res<FrameKit>,
    install: Option<Res<viewer::SharedInstall>>,
) {
    let words = Arc::new(Words::read(&crate::armory::active_lang(), |path| {
        let file = install.as_ref()?.0.read(path)?.ok()?;
        Some(file.into_owned())
    }));
    let colours = Colours {
        text: kit.colour(FontStyle::CastText),
        stopped: kit.colour(FontStyle::CastStopped),
        word: kit.colour(FontStyle::CastWord),
    };
    for unit in CastUnit::ALL {
        let mut tree = kit.tree(CASTBAR);
        let bar = CastBar::new(unit, &mut tree, colours, words.clone());
        let (GlobalZIndex(layer), ZIndex(order)) = castbar_order(unit.window());
        commands.spawn((bar, FrameSurface::bundle(tree, layer, order, false)));
    }
}

/// Shows each unit's cast on its bar.
fn show_cast_bars(
    data: Res<UnitFrameData>,
    layout: Res<FrameLayout>,
    kit: Res<FrameKit>,
    overlay: Option<Res<Overlay>>,
    sources: InterfaceSources,
    mut bars: Query<(&mut CastBar, &mut FrameSurface)>,
) {
    // What the interface shows is looked up only when somebody casts.
    let mut state = None;
    for (mut bar, mut surface) in &mut bars {
        let window = bar.unit.window();
        let look = data
            .look(bar.unit)
            .filter(|_| layout.visible(window, state.get_or_insert_with(|| sources.state())));
        let track = data.cast(bar.unit);
        let (Some(look), Some(cast), Some(overlay), Some(options)) = (
            look,
            track.key(),
            overlay.as_deref(),
            layout.options(window),
        ) else {
            if surface.visible {
                surface.visible = false;
            }
            continue;
        };
        let screen = HudScreen::of(overlay);
        let Some(placed) = layout.place(window, &screen) else {
            continue;
        };
        let surface = &mut *surface;
        (surface.position, surface.scale) = on_screen(&placed, screen.scale_factor);
        surface.visible = true;
        let tree = &mut surface.tree;
        bar.set_icon(tree, cast, || {
            // An object in the world has no icon.
            let name = track.icon();
            (!name.is_empty()).then(|| kit.icon(name)).flatten()
        });
        let mirrored = options.flip_horizontal;
        bar.show(tree, cast, track.name(), &look, mirrored, placed.alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::super::clips::View;
    use super::super::clips::tests::{picture_shape, placement, sprite, tree};
    use super::super::data::CastSource;
    use super::*;

    /// SWTOR's cast bar clip, with the real names, sizes and scales.
    fn cast_bar_tree() -> ClipTree {
        let mut mask = placement(1, 1, "mc_mask");
        mask.mask_to = Some(5);
        let part = |depth, character, name: &str, offset: (f32, f32), scale: (f32, f32)| {
            let mut part = placement(depth, character, name);
            part.offset = Vec2::from(offset);
            part.scale = Vec2::from(scale);
            part
        };
        let wide = (2.9899, 1.0);
        let characters = vec![
            picture_shape(9.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            picture_shape(262.0, 10.0),
            sprite(vec![placement(1, 2, "")]),
            picture_shape(66.0, 10.0),
            sprite(vec![placement(1, 4, "")]),
            sprite(vec![
                mask,
                placement(3, 3, "mc_bar"),
                placement(9, 5, "mc_tail"),
                placement(14, 3, "mc_hotspot"),
            ]),
            picture_shape(91.0, 39.0),
            sprite(vec![placement(1, 7, "")]),
            picture_shape(198.0, 41.0),
            sprite(vec![placement(1, 9, "")]),
            // The text boxes and the place for the icon are empty.
            sprite(Vec::new()),
            picture_shape(50.0, 50.0),
            sprite(vec![placement(1, 12, "")]),
            sprite(vec![
                part(1, 8, "mc_castBarBG", (0.0, 0.0), wide),
                part(3, 8, "mc_additive_frame", (0.0, 0.0), wide),
                part(5, 6, "mc_castBar", (46.0, 8.0), (1.0, 1.0)),
                part(6, 10, "mc_cancelGlow", (60.0, -11.0), (1.01, 1.5366)),
                part(8, 11, "mc_cancelTextbox", (164.0, 14.0), (1.0, 1.0163)),
                part(9, 11, "mc_nameTextbox", (48.0, 16.0), (1.0, 1.0)),
                part(10, 11, "mc_countdownTextbox", (254.95, 23.0), (1.0, 1.0)),
                part(11, 11, "mc_iconAttach", (22.0, 9.0), (0.4231, 0.4231)),
                part(13, 13, "mc_icon_cancel", (22.6, 9.6), (0.44, 0.44)),
            ]),
        ];
        tree(characters, 14)
    }

    const COLOURS: Colours = Colours {
        text: [178, 234, 255],
        stopped: [255, 78, 78],
        word: [255, 167, 158],
    };

    fn bar() -> (CastBar, ClipTree) {
        let mut tree = cast_bar_tree();
        let words = Words {
            cancelled: "C".into(),
            interrupted: "I".into(),
            missed: "M".into(),
        };
        let bar = CastBar::new(CastUnit::Player, &mut tree, COLOURS, Arc::new(words));
        (bar, tree)
    }

    const KEY: CastKey = CastKey {
        source: CastSource::Object(1),
        started: 100,
        channel: false,
    };

    fn look(value: f64, end: Option<CastEnd>) -> CastLook {
        CastLook {
            fill: (value / 3.0) as f32,
            value,
            total: 3.0,
            channel: false,
            end,
            alpha: 1.0,
        }
    }

    fn close(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    fn view() -> View {
        View {
            scale: 1.0,
            origin: Vec2::ZERO,
        }
    }

    #[test]
    fn both_directions_have_swtors_places() {
        // Whether the bar is mirrored, then the places of the background, the
        // fill, the red glow, the word, the name, the time and the icon.
        let want = [
            (
                false,
                [
                    (0.0, 0.0),
                    (46.0, 8.0),
                    (60.0, -11.0),
                    (164.0, 14.0),
                    (46.0, 17.0),
                    (255.0, 17.0),
                    (22.0, 9.0),
                ],
            ),
            (
                true,
                [
                    (272.0, 0.0),
                    (10.0, 8.0),
                    (212.0, -11.0),
                    (108.0, 14.0),
                    (75.0, 17.0),
                    (17.0, 17.0),
                    (228.0, 9.0),
                ],
            ),
        ];
        let (mut bar, mut tree) = bar();
        // The last round checks that a bar turned twice is as it was.
        for (mirrored, places) in [&want[0], &want[1], &want[0]] {
            bar.show(&mut tree, KEY, "Name", &look(1.0, None), *mirrored, 1.0);
            let p = bar.parts;
            let clips = [
                p.background,
                p.bar.clip(),
                p.cancel_glow,
                p.word,
                p.name,
                p.time,
                p.icon,
            ];
            for (clip, place) in clips.into_iter().zip(places) {
                assert_eq!(tree.position(clip), Vec2::from(*place));
            }
            assert_eq!(tree.position(p.finish_glow), tree.position(p.background));
            assert_eq!(tree.position(p.cross), tree.position(p.icon));
            let sign = if *mirrored { -1.0 } else { 1.0 };
            for clip in [p.background, p.finish_glow] {
                assert!(close(tree.scale(clip), Vec2::new(sign * 2.9899, 1.0)));
            }
            assert!(close(tree.scale(p.cancel_glow), Vec2::new(sign, 1.5366)));
            assert_eq!(tree.scale(p.bar.clip()), Vec2::ONE);
        }
    }

    #[test]
    fn the_texts_change_sides_with_the_bar() {
        let colour = [255; 3];
        assert_eq!(CastBar::name_box(&NORMAL, colour).align, Align::Left);
        assert_eq!(CastBar::name_box(&MIRRORED, colour).align, Align::Right);
        assert_eq!(CastBar::time_box(&NORMAL, colour).width, BoxWidth::GrowLeft);
        assert_eq!(
            CastBar::time_box(&MIRRORED, colour).width,
            BoxWidth::GrowRight
        );
        let (mut bar, mut tree) = bar();
        bar.show(&mut tree, KEY, "Name", &look(1.0, None), false, 1.0);
        assert!((tree.size(bar.parts.name).x - NAME_WIDTH).abs() < 1e-3);
    }

    #[test]
    fn each_state_shows_its_own_clips() {
        // The end, then the finish glow, the fill, and the three red parts.
        let states = [
            (None, false, true, false),
            (Some(CastEnd::Finished), true, true, false),
            (Some(CastEnd::Cancelled), false, false, true),
            (Some(CastEnd::Interrupted), false, false, true),
            (Some(CastEnd::Missed), false, false, true),
            // A new cast on the same bar clears the red parts again.
            (None, false, true, false),
        ];
        let (mut bar, mut tree) = bar();
        for (end, finished, filled, red) in states {
            bar.show(&mut tree, KEY, "Name", &look(1.5, end), true, 1.0);
            let p = bar.parts;
            assert_eq!(tree.is_visible(p.finish_glow), finished, "{end:?}");
            assert_eq!(tree.is_visible(p.bar.clip()), filled, "{end:?}");
            for clip in [p.cancel_glow, p.cross, p.word] {
                assert_eq!(tree.is_visible(clip), red, "{end:?}");
            }
            for clip in [p.background, p.name, p.time, p.icon] {
                assert!(tree.is_visible(clip), "{end:?}");
            }
        }
    }

    #[test]
    fn the_fill_follows_the_cast() {
        let (mut bar, mut tree) = bar();
        let mask = tree.find("mc_castBar.mc_mask");
        bar.show(&mut tree, KEY, "Name", &look(1.5, None), false, 1.0);
        assert!((tree.size(mask).x - 108.0).abs() < 1e-3);
        bar.show(&mut tree, KEY, "Name", &look(3.0, None), false, 1.0);
        assert!((tree.size(mask).x - BAR_WIDTH).abs() < 1e-3);
    }

    #[test]
    fn a_text_is_drawn_again_only_when_it_changes() {
        let (mut bar, mut tree) = bar();
        let ids = |tree: &mut ClipTree| -> Vec<u64> {
            tree.paint(view()).pictures.iter().map(|p| p.id).collect()
        };
        bar.show(&mut tree, KEY, "Name", &look(1.0, None), false, 1.0);
        let first = ids(&mut tree);
        assert_eq!(first.len(), 2);
        // Nothing changed at all.
        bar.show(&mut tree, KEY, "Name", &look(1.0, None), false, 1.0);
        assert!(!tree.is_dirty());
        // The fill moved, and the time still reads the same.
        bar.show(&mut tree, KEY, "Name", &look(1.01, None), false, 1.0);
        assert!(tree.is_dirty());
        assert_eq!(ids(&mut tree), first);
        // The time changed, and the name did not.
        bar.show(&mut tree, KEY, "Name", &look(1.1, None), false, 1.0);
        let later = ids(&mut tree);
        assert_eq!(later[0], first[0]);
        assert_ne!(later[1], first[1]);
        // A stopped cast turns both texts red and adds its word.
        let stopped = look(1.1, Some(CastEnd::Interrupted));
        bar.show(&mut tree, KEY, "Name", &stopped, false, 1.0);
        let red = ids(&mut tree);
        assert_eq!(red.len(), 3);
        assert!(red.iter().all(|id| !later.contains(id)));
    }

    #[test]
    fn an_icon_is_loaded_once_for_each_cast() {
        let (mut bar, mut tree) = bar();
        let icon = || Some(Arc::new(Picture::new(52, 52, Vec::new())));
        let mut loads = 0;
        let next = CastKey {
            started: 200,
            ..KEY
        };
        for key in [KEY, KEY, next, next] {
            bar.set_icon(&mut tree, key, || {
                loads += 1;
                icon()
            });
        }
        assert_eq!(loads, 2);
        // The icon of 52 pixels fills the 22 pixels of its place.
        let size = tree.size(bar.parts.icon);
        assert!((size - 22.0).length() < 0.01);
        bar.set_icon(&mut tree, KEY, || None);
        assert_eq!(tree.size(bar.parts.icon), Vec2::ZERO);
    }

    #[test]
    fn the_fade_and_the_windows_alpha_multiply() {
        let (mut bar, mut tree) = bar();
        let fading = CastLook {
            alpha: 0.5,
            ..look(3.0, Some(CastEnd::Finished))
        };
        bar.show(&mut tree, KEY, "Name", &fading, false, 0.6);
        let list = tree.paint(view());
        assert!(!list.items.is_empty());
        for item in &list.items {
            assert!((item.mul.w - 0.3).abs() < 1e-6);
        }
    }

    #[test]
    fn the_bar_lands_on_physical_pixels() {
        let placed = Placement {
            left: 829.0,
            top: 780.0,
            scale: 1.0,
            alpha: 1.0,
        };
        let (at, scale) = on_screen(&placed, 1.0);
        assert!(close(at, Vec2::new(824.0, 775.0)));
        assert_eq!(scale, 1.0);
        let (at, scale) = on_screen(&placed, 1.5);
        assert!(close(at, Vec2::new(1236.0, 1162.5)));
        assert_eq!(scale, 1.5);
        // The step from the window to the bar grows with the window's scale.
        let small = Placement {
            scale: 0.6,
            ..placed
        };
        let (at, scale) = on_screen(&small, 1.5);
        assert!(close(at, Vec2::new(1239.0, 1165.5)));
        assert!((scale - 0.9).abs() < 1e-6);
    }

    /// A string table with these low halves of the ids.
    fn table(texts: &[(u64, &str)]) -> Vec<u8> {
        let mut out = vec![1, 0, 0];
        out.extend((texts.len() as u32).to_le_bytes());
        let mut offset = 7 + texts.len() * 26;
        for (id, text) in texts {
            out.extend(((7 << 32) | *id).to_le_bytes());
            out.extend([0; 6]);
            let length = text.len() as u32;
            out.extend(length.to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            out.extend(length.to_le_bytes());
            offset += text.len();
        }
        for (_, text) in texts {
            out.extend(text.as_bytes());
        }
        out
    }

    #[test]
    fn the_words_come_from_the_games_language_first() {
        let read = |path: &str| match path {
            "/resources/de-de/str/gui/portraitbar.stb" => {
                Some(table(&[(51, "eins"), (52, "zwei")]))
            }
            "/resources/en-us/str/gui/portraitbar.stb" => {
                Some(table(&[(51, "one"), (52, "two"), (53, "three")]))
            }
            _ => None,
        };
        let german = Words::read("de-de", read);
        assert_eq!(german.of(CastEnd::Cancelled), Some("eins"));
        assert_eq!(german.of(CastEnd::Interrupted), Some("zwei"));
        assert_eq!(german.of(CastEnd::Missed), Some("three"));
        assert_eq!(german.of(CastEnd::Finished), None);
        assert_eq!(german.of(CastEnd::Stopped), None);
        // Without any table the bar still says something.
        let typed = Words::read("en-us", |_| None);
        assert_eq!(typed.of(CastEnd::Interrupted), Some("INTERRUPTED"));
    }

    #[test]
    fn a_mirrored_background_covers_the_same_place() {
        let (mut bar, mut tree) = bar();
        let mut covered = Vec::new();
        for mirrored in [false, true] {
            bar.show(&mut tree, KEY, "Name", &look(1.0, None), mirrored, 1.0);
            let list = tree.paint(view());
            assert_eq!(list.items[0].flip, [mirrored, false]);
            covered.push(list.items[0].rect);
        }
        assert!((covered[0].min - covered[1].min).length() < 0.1);
        assert!((covered[0].max - covered[1].max).length() < 0.1);
    }
}
