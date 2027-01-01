//! The parts that both views of the galaxy map share: the pointer, buttons,
//! scroll bars, text boxes and the tooltip.
//!
//! [`Scene`] holds the clips on the screen and everything the parts need to
//! change them. A part keeps the [`ClipId`]s of its clips and takes the scene
//! with each call.

use std::sync::Arc;

use bevy::math::{Rect, Vec2};

use super::movie::{Library, Symbol};
use super::stage::{ClipId, Frame, Stage};
use super::text::{Align, AutoSize, Fonts, TextContent, TextLayout, TextLook};
use super::types::{Filter, MapAction, Pixels};

pub(super) mod places;

/// Finds a picture by its address, such as `img://gfx/symbols/gm_player.dds`,
/// or a place's picture by its name.
pub(crate) type PictureSource = Arc<dyn Fn(&str) -> Option<Arc<Pixels>> + Send + Sync>;

pub(super) const SOUND_ROLL_OVER: &str = "play_gui_interface_rollover";
pub(super) const SOUND_CLICK: &str = "play_gui_interface_buttonclick";
pub(super) const SOUND_RELEASE: &str = "play_gui_interface_buttonrelease";

/// The empty border inside a text field, on both sides together.
const GUTTERS: f32 = 4.0;
/// The size the window's art was made for.
pub(super) const TARGET: Vec2 = Vec2::new(1920.0, 1080.0);

/// The window's scale, and the size of its virtual stage at that scale.
pub(super) fn virtual_stage(size: Vec2) -> (f32, Vec2) {
    let scale = (size / TARGET).min_element().max(0.01);
    (scale, size / scale)
}

/// The clips on the screen and what the parts of the window share.
pub(super) struct Scene {
    pub(super) stage: Stage,
    pub(super) library: Arc<Library>,
    pub(super) fonts: Arc<Fonts>,
    pub(super) pictures: PictureSource,
    pub(super) actions: Vec<MapAction>,
    /// The window's size in physical pixels.
    pub(super) size: Vec2,
    /// The pointer's place in physical pixels.
    pub(super) mouse: Vec2,
    tooltip: Tooltip,
}

impl Scene {
    pub(super) fn new(
        library: Arc<Library>,
        fonts: Arc<Fonts>,
        pictures: PictureSource,
        seed: u64,
    ) -> Self {
        let mut stage = Stage::new(library.clone(), seed);
        stage.set_fonts(fonts.clone());
        stage.set_pictures(pictures.clone());
        Self {
            stage,
            library,
            fonts,
            pictures,
            actions: Vec::new(),
            size: TARGET,
            mouse: Vec2::ZERO,
            tooltip: Tooltip::default(),
        }
    }

    pub(super) fn sound(&mut self, name: &'static str) {
        self.actions.push(MapAction::Sound(name));
    }

    pub(super) fn find(&self, from: ClipId, path: &str) -> Option<ClipId> {
        self.stage.find(from, path)
    }

    /// Stops a child at a frame. A missing child or frame changes nothing.
    pub(super) fn stop_at(&mut self, from: ClipId, path: &str, frame: Frame) {
        if let Some(clip) = self.find(from, path) {
            self.stage.goto_and_stop(clip, frame);
        }
    }

    pub(super) fn play_from(&mut self, from: ClipId, path: &str, frame: Frame) {
        if let Some(clip) = self.find(from, path) {
            self.stage.goto_and_play(clip, frame);
        }
    }

    pub(super) fn show(&mut self, from: ClipId, path: &str, visible: bool) {
        if let Some(clip) = self.find(from, path) {
            self.stage.set_visible(clip, visible);
        }
    }

    /// Changes only the width of a clip.
    pub(super) fn set_width(&mut self, clip: ClipId, width: f32) {
        let height = self.stage.size(clip).y;
        self.stage.set_size(clip, Vec2::new(width, height));
    }

    /// Writes plain text into a field that keeps the movie's own look.
    pub(super) fn write(&mut self, field: ClipId, text: &str) {
        let look = self.stage.field_look(field);
        self.stage.set_field(
            field,
            TextContent {
                look,
                html: false,
                text: text.to_string(),
            },
        );
    }

    /// Writes plain text into the field at `path`, if the movie has it.
    pub(super) fn write_at(&mut self, from: ClipId, path: &str, text: &str) {
        if let Some(field) = self.find(from, path) {
            self.write(field, text);
        }
    }

    pub(super) fn layout(&self, content: &TextContent) -> TextLayout {
        TextLayout::new(&self.fonts, content, &*self.pictures)
    }

    pub(super) fn symbol(&self, movie: &str, export: &str) -> Option<Symbol> {
        let found = self.library.symbol(movie, export);
        if found.is_none() {
            bevy::log::warn!("galaxy map: {movie} has no clip {export}");
        }
        found
    }

    /// Shows a tooltip at once. Empty text shows none.
    pub(super) fn show_tooltip(&mut self, text: &str, place: TipPlace) {
        self.hide_tooltip();
        if text.is_empty() {
            return;
        }
        let holder = match self.tooltip.holder {
            Some(holder) => holder,
            None => {
                let Some(symbol) = self.symbol("bwaui_tooltip", "tooltipObject") else {
                    return;
                };
                let root = self.stage.root();
                let holder = self.stage.attach_empty(root, "tooltipAttach");
                self.stage.set_hit_test_disabled(holder, true);
                let object = self.stage.attach(holder, &symbol, "tooltip");
                self.tooltip.holder = Some(holder);
                self.tooltip.object = Some(object);
                holder
            }
        };
        self.tooltip.place = Some(place);
        self.stage.set_visible(holder, true);
        self.fill_tooltip(text);
        self.place_tooltip();
    }

    /// Changes the words of the tooltip that is shown.
    pub(super) fn change_tooltip(&mut self, text: &str) {
        if self.tooltip.place.is_none() {
            return;
        }
        if text.is_empty() {
            self.hide_tooltip();
        } else {
            self.fill_tooltip(text);
            self.place_tooltip();
        }
    }

    pub(super) fn hide_tooltip(&mut self) {
        self.tooltip.place = None;
        if let Some(holder) = self.tooltip.holder {
            self.stage.set_visible(holder, false);
        }
    }

    #[cfg(test)]
    pub(super) fn tooltip_text(&self) -> Option<&str> {
        self.tooltip
            .place
            .is_some()
            .then_some(self.tooltip.text.as_str())
    }

    fn fill_tooltip(&mut self, text: &str) {
        self.tooltip.text = text.to_string();
        let Some(object) = self.tooltip.object else {
            return;
        };
        let Some(field) = self.find(object, "mc_textbox.loc_textBox") else {
            return;
        };
        // Only text with closing tags gets the dark edge.
        let shadow = text.contains("</").then(|| text_glow(self.tooltip.shadow));
        let mut content = TextContent {
            look: TextLook {
                multiline: true,
                wrap: false,
                auto_size: AutoSize::None,
                shadow,
                ..self.stage.field_look(field)
            },
            html: true,
            text: text.to_string(),
        };
        let width = (self.layout(&content).size().x + GUTTERS).min(TIP_WIDTH);
        content.look.wrap = true;
        content.look.width = width;
        let height = self.layout(&content).size().y + GUTTERS;
        content.look.height = height;
        self.stage.set_field(field, content);
        self.stage.set_position(field, Vec2::ZERO);
        self.tooltip.size = Vec2::new(width, height) + TIP_BORDER * 2.0;
        if let Some(back) = self.find(object, "mc_background") {
            self.stage.set_position(back, Vec2::ZERO);
            self.stage.set_size(back, self.tooltip.size);
        }
        if let Some(text_box) = self.find(object, "mc_textbox") {
            self.stage.set_position(text_box, TIP_BORDER);
        }
    }

    /// Puts the tooltip at its place. A tooltip that follows the pointer needs
    /// this after every move.
    pub(super) fn place_tooltip(&mut self) {
        let (Some(holder), Some(object), Some(place)) =
            (self.tooltip.holder, self.tooltip.object, self.tooltip.place)
        else {
            return;
        };
        let scale = tooltip_scale(self.size);
        let spot = match place {
            TipPlace::Mouse => tip_by_mouse(self.mouse, self.tooltip.size, scale, self.size),
            TipPlace::Docked(clip) => {
                let width = self.stage.size(clip).x;
                tip_docked(
                    self.stage.to_stage(clip, DOCK_INSET),
                    self.stage
                        .to_stage(clip, Vec2::new(width - DOCK_RIGHT, DOCK_INSET.y)),
                    self.tooltip.size,
                    scale,
                    self.size,
                )
            }
        };
        self.stage.set_scale(holder, Vec2::splat(scale * 100.0));
        self.stage.set_position(holder, spot.holder);
        self.stage.set_position(object, spot.object);
    }

    /// The colour of the tooltip's dark edge.
    pub(super) fn set_tooltip_shadow(&mut self, colour: [u8; 3]) {
        self.tooltip.shadow = colour;
    }
}

/// The dark edge that the game gives its text.
pub(super) fn text_glow(colour: [u8; 3]) -> Filter {
    let [r, g, b] = colour.map(|c| f32::from(c) / 255.0);
    Filter::Shadow {
        colour: [r, g, b, 0.9],
        blur: Vec2::splat(1.5),
        angle: 0.0,
        distance: 0.0,
        strength: 6.0,
        passes: 1,
    }
}

/// Makes a name from the game safe inside markup.
pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Text in the colour and the size of the small tooltips.
pub(super) fn tooltip_markup(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!("<font color=\"#FFBB29\" size=\"12\">{text}</font>")
}

/// Writes a label into the text box clip `holder`. The side of the text that
/// stands at the clip's position is `align`. Returns the width of the text.
pub(super) fn write_label(
    scene: &mut Scene,
    holder: ClipId,
    text: &str,
    size: f32,
    align: Align,
) -> f32 {
    let Some(field) = scene.find(holder, "loc_textBox") else {
        return 0.0;
    };
    let mut content = TextContent {
        look: TextLook {
            size,
            align,
            auto_size: AutoSize::None,
            ..scene.stage.field_look(field)
        },
        html: false,
        text: text.to_string(),
    };
    let text_size = scene.layout(&content).size();
    content.look.width = text_size.x + GUTTERS;
    content.look.height = text_size.y + GUTTERS;
    let x = match align {
        Align::Left => 0.0,
        Align::Center => content.look.width * -0.5,
        Align::Right => -content.look.width,
    };
    scene.stage.set_field(field, content);
    scene.stage.set_position(field, Vec2::new(x, 0.0));
    text_size.x
}

/// Writes centred text into the text box clip `holder`, in a box of 180 by 26
/// pixels from the clip's position.
pub(super) fn write_button_text(scene: &mut Scene, holder: ClipId, text: &str, colour: [u8; 3]) {
    let Some(field) = scene.find(holder, "loc_textBox") else {
        return;
    };
    let [r, g, b] = colour;
    let look = TextLook {
        size: 14.0,
        colour: [r, g, b, 255],
        align: Align::Center,
        auto_size: AutoSize::None,
        shadow: Some(text_glow([0, 0, 0])),
        width: 180.0,
        height: 26.0,
        ..scene.stage.field_look(field)
    };
    scene.stage.set_field(
        field,
        TextContent {
            look,
            html: false,
            text: text.to_string(),
        },
    );
    scene.stage.set_position(field, Vec2::ZERO);
}

// The tooltip.

/// The widest text of a tooltip.
const TIP_WIDTH: f32 = 300.0;
/// From the tooltip's edge to its text.
const TIP_BORDER: Vec2 = Vec2::new(13.0, 11.0);
/// How far a tooltip stands to the right of the pointer.
const TIP_OFFSET: f32 = 15.0;
/// Where a docked tooltip meets its button, from the button's corners.
const DOCK_INSET: Vec2 = Vec2::new(5.0, 5.0);
const DOCK_RIGHT: f32 = 15.0;

/// Where a tooltip stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum TipPlace {
    /// Beside the pointer. It follows the pointer.
    Mouse,
    /// Above this clip.
    Docked(ClipId),
}

#[derive(Default)]
struct Tooltip {
    holder: Option<ClipId>,
    object: Option<ClipId>,
    /// `None` while no tooltip is shown.
    place: Option<TipPlace>,
    text: String,
    size: Vec2,
    shadow: [u8; 3],
}

/// A tooltip's clip, and the box inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TipSpot {
    holder: Vec2,
    object: Vec2,
}

/// Tooltips get smaller on small screens, and never larger on large ones.
fn tooltip_scale(screen: Vec2) -> f32 {
    (screen / TARGET).min_element().min(1.0)
}

fn tip_by_mouse(mouse: Vec2, size: Vec2, scale: f32, screen: Vec2) -> TipSpot {
    let shown = size * scale;
    let grows_right = mouse.x < screen.x * 0.5;
    let mut holder = mouse;
    if grows_right {
        holder.x -= (mouse.x + shown.x - screen.x).max(0.0);
    } else {
        holder.x -= (mouse.x - shown.x).min(0.0);
    }
    holder.y -= (mouse.y + shown.y - screen.y).max(0.0);
    TipSpot {
        holder,
        object: Vec2::new(if grows_right { TIP_OFFSET } else { -size.x }, 0.0),
    }
}

/// `left` and `right` are the button's two dock points.
fn tip_docked(left: Vec2, right: Vec2, size: Vec2, scale: f32, screen: Vec2) -> TipSpot {
    let grows_right = right.x < screen.x * 0.5;
    let mut holder = if grows_right { right } else { left };
    holder.y = holder.y.max(size.y * scale);
    TipSpot {
        holder,
        object: Vec2::new(if grows_right { 0.0 } else { -size.x }, -size.y),
    }
}

// The pointer.

/// What the pointer did to one part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerEvent {
    RollOver,
    RollOut,
    Press,
    Release,
    ReleaseOutside,
    DragOut,
    DragOver,
}

/// The pointer's state, with Flash's rules for the left button. The part under
/// a press keeps the pointer until the release, and no other part takes notice
/// of it in between.
#[derive(Debug)]
pub(super) struct Pointer<T> {
    over: Option<T>,
    held: bool,
    /// The part that was pressed, and whether the pointer is over it now.
    pressed: Option<(T, bool)>,
}

impl<T> Default for Pointer<T> {
    fn default() -> Self {
        Self {
            over: None,
            held: false,
            pressed: None,
        }
    }
}

impl<T: Copy + PartialEq> Pointer<T> {
    /// The pointer is over `under` now.
    pub(super) fn moved(&mut self, under: Option<T>) -> Vec<(T, PointerEvent)> {
        if self.held {
            let Some((part, inside)) = &mut self.pressed else {
                return Vec::new();
            };
            let now = under == Some(*part);
            if now == *inside {
                return Vec::new();
            }
            *inside = now;
            let event = if now {
                PointerEvent::DragOver
            } else {
                PointerEvent::DragOut
            };
            return vec![(*part, event)];
        }
        if self.over == under {
            return Vec::new();
        }
        let old = std::mem::replace(&mut self.over, under);
        old.map(|part| (part, PointerEvent::RollOut))
            .into_iter()
            .chain(under.map(|part| (part, PointerEvent::RollOver)))
            .collect()
    }

    pub(super) fn press(&mut self, under: Option<T>) -> Vec<(T, PointerEvent)> {
        let mut events = self.moved(under);
        if !self.held {
            self.held = true;
            self.pressed = under.map(|part| (part, true));
            events.extend(under.map(|part| (part, PointerEvent::Press)));
        }
        events
    }

    /// The part under the pointer gets its roll over from the next
    /// [`Self::moved`].
    pub(super) fn release(&mut self, under: Option<T>) -> Vec<(T, PointerEvent)> {
        let mut events = self.moved(under);
        self.held = false;
        if let Some((part, inside)) = self.pressed.take() {
            self.over = inside.then_some(part);
            events.push((
                part,
                if inside {
                    PointerEvent::Release
                } else {
                    PointerEvent::ReleaseOutside
                },
            ));
        }
        events
    }

    /// Forgets every part that `gone` names, without an event.
    pub(super) fn forget(&mut self, gone: impl Fn(T) -> bool) {
        self.over = self.over.filter(|part| !gone(*part));
        self.pressed = self.pressed.filter(|(part, _)| !gone(*part));
    }
}

// The map's own buttons.

/// The sounds of a button. `None` is silent.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sounds {
    pub(super) roll_over: Option<&'static str>,
    pub(super) press: Option<&'static str>,
    pub(super) release: Option<&'static str>,
    pub(super) release_outside: Option<&'static str>,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            roll_over: Some(SOUND_ROLL_OVER),
            press: Some(SOUND_CLICK),
            release: None,
            release_outside: Some(SOUND_RELEASE),
        }
    }
}

/// A button whose states are frames of the clip `m_buttonMC`.
#[derive(Debug)]
pub(super) struct Button {
    pub(super) clip: ClipId,
    /// The clip that takes the pointer.
    pub(super) hotspot: Option<ClipId>,
    art: Option<ClipId>,
    pressed: bool,
    over: bool,
    pub(super) selected: bool,
    pub(super) disabled: bool,
    pub(super) sounds: Sounds,
    pub(super) tooltip: String,
    disabled_tooltip: Option<String>,
    /// Whether tooltips stand above the button instead of by the pointer.
    pub(super) docked: bool,
}

impl Button {
    pub(super) fn new(scene: &mut Scene, clip: ClipId) -> Self {
        for art in ["m_buttonBG", "m_buttonMC"] {
            if let Some(art) = scene.find(clip, art) {
                scene.stage.set_hit_test_disabled(art, true);
            }
        }
        let button = Self {
            clip,
            hotspot: scene.find(clip, "m_hotspot"),
            art: scene.find(clip, "m_buttonMC"),
            pressed: false,
            over: false,
            selected: false,
            disabled: false,
            sounds: Sounds::default(),
            tooltip: String::new(),
            disabled_tooltip: None,
            docked: true,
        };
        button.update_art(scene);
        button
    }

    pub(super) fn state_frame(&self) -> &'static str {
        if self.disabled {
            "disabledState"
        } else if self.selected {
            "selectedState"
        } else if self.pressed {
            "pressState"
        } else if self.over {
            "hoverState"
        } else {
            "defaultState"
        }
    }

    pub(super) fn update_art(&self, scene: &mut Scene) {
        if let Some(art) = self.art {
            scene
                .stage
                .goto_and_stop(art, Frame::Label(self.state_frame()));
        }
    }

    pub(super) fn set_disabled(&mut self, scene: &mut Scene, disabled: bool) {
        if self.disabled != disabled {
            self.disabled = disabled;
            self.update_art(scene);
        }
    }

    /// Sets the reason why the button is off. A tooltip that shows the old
    /// reason changes with it.
    pub(super) fn set_disabled_tooltip(&mut self, scene: &mut Scene, text: &str) {
        self.disabled_tooltip = Some(text.to_string());
        if self.over && self.disabled {
            scene.change_tooltip(&tooltip_markup(&escape(text)));
        }
    }

    /// Shows the look and makes the sound of a pointer over the button, without
    /// its tooltip. Nothing changes on a button that is off.
    pub(super) fn highlight(&mut self, scene: &mut Scene) {
        self.over = true;
        if self.disabled {
            return;
        }
        self.update_art(scene);
        if let Some(sound) = self.sounds.roll_over {
            scene.sound(sound);
        }
    }

    /// Forgets the pointer, for a button that stops taking it.
    pub(super) fn forget_pointer(&mut self, scene: &mut Scene) {
        self.over = false;
        self.update_art(scene);
    }

    fn show_tooltip(&self, scene: &mut Scene, text: &str) {
        if !text.is_empty() {
            let place = if self.docked {
                TipPlace::Docked(self.clip)
            } else {
                TipPlace::Mouse
            };
            scene.show_tooltip(&tooltip_markup(&escape(text)), place);
        }
    }

    /// Handles a pointer event. Returns whether the button's owner should act
    /// on it, which is never the case while the button is off.
    pub(super) fn pointer(&mut self, scene: &mut Scene, event: PointerEvent) -> bool {
        let acts = !self.disabled;
        let mut sound = None;
        match event {
            PointerEvent::RollOver | PointerEvent::DragOver => {
                self.over = true;
                let text = if acts {
                    Some(&self.tooltip)
                } else {
                    // Only a roll over falls back to the normal tooltip.
                    self.disabled_tooltip
                        .as_ref()
                        .or_else(|| (event == PointerEvent::RollOver).then_some(&self.tooltip))
                };
                if let Some(text) = text {
                    self.show_tooltip(scene, text);
                }
                if event == PointerEvent::RollOver {
                    sound = self.sounds.roll_over;
                }
            }
            PointerEvent::RollOut | PointerEvent::DragOut => {
                self.over = false;
                scene.hide_tooltip();
            }
            PointerEvent::Press => {
                self.pressed = acts;
                sound = self.sounds.press;
            }
            PointerEvent::Release => {
                self.pressed = false;
                sound = self.sounds.release;
            }
            PointerEvent::ReleaseOutside => {
                self.pressed = false;
                self.over = false;
                sound = self.sounds.release_outside;
            }
        }
        self.update_art(scene);
        if acts && let Some(sound) = sound {
            scene.sound(sound);
        }
        acts
    }
}

// The buttons, scroll bars and lists that SWTOR's newer windows use too.

/// What a [`ClikButton`] tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClikEvent {
    Press,
    Click,
}

/// How long the button has to be held before it clicks again and again, and
/// the time between two of these clicks, in milliseconds.
const REPEAT_DELAY: f64 = 200.0;
const REPEAT_EVERY: f64 = 40.0;

/// A button whose states are parts of its own timeline. It moves from one
/// state to the next with an animation.
#[derive(Debug)]
pub(super) struct ClikButton {
    pub(super) clip: ClipId,
    label: Option<String>,
    /// The field that shows the label now. A change of the frame can put
    /// another field in its place.
    field: Option<ClipId>,
    pub(super) disabled: bool,
    /// Whether the button keeps its pressed look while the pointer leaves it.
    pub(super) locked: bool,
    /// Whether the button clicks again while it is held.
    pub(super) repeats: bool,
    /// The time until the next of these clicks.
    repeat_in: Option<f64>,
}

impl ClikButton {
    pub(super) fn new(clip: ClipId) -> Self {
        Self {
            clip,
            label: None,
            field: None,
            disabled: false,
            locked: false,
            repeats: false,
            repeat_in: None,
        }
    }

    pub(super) fn with_label(scene: &mut Scene, clip: ClipId, label: &str) -> Self {
        let mut button = Self::new(clip);
        button.label = Some(label.to_uppercase());
        button.keep_label(scene);
        button
    }

    /// Writes the label again when the timeline has put a new field on the
    /// button.
    pub(super) fn keep_label(&mut self, scene: &mut Scene) {
        let Some(label) = &self.label else { return };
        let field = scene.find(self.clip, "textField");
        if field != self.field
            && let Some(field) = field
        {
            scene.write(field, label);
        }
        self.field = field;
    }

    /// Goes to a state. Later labels win over earlier ones that the button
    /// does not have.
    fn go(&mut self, scene: &mut Scene, labels: &[&str]) {
        for label in labels {
            scene.stage.goto_and_play(self.clip, Frame::Label(label));
        }
        self.keep_label(scene);
    }

    pub(super) fn set_disabled(&mut self, scene: &mut Scene, disabled: bool) {
        if self.disabled != disabled {
            self.disabled = disabled;
            self.repeat_in = None;
            self.go(scene, &[if disabled { "disabled" } else { "up" }]);
        }
    }

    pub(super) fn pointer(&mut self, scene: &mut Scene, event: PointerEvent) -> Option<ClikEvent> {
        if matches!(event, PointerEvent::DragOut | PointerEvent::ReleaseOutside) {
            self.repeat_in = None;
        }
        if self.disabled {
            return None;
        }
        match event {
            PointerEvent::RollOver => {
                self.go(scene, &["over"]);
                scene.sound(SOUND_ROLL_OVER);
            }
            PointerEvent::RollOut => self.go(scene, &["up", "out"]),
            PointerEvent::DragOver if !self.locked => self.go(scene, &["over"]),
            PointerEvent::DragOut if !self.locked => self.go(scene, &["up", "out"]),
            PointerEvent::DragOver | PointerEvent::DragOut => {}
            PointerEvent::Press => {
                self.go(scene, &["down"]);
                scene.sound(SOUND_CLICK);
                self.repeat_in = self.repeats.then_some(REPEAT_DELAY + REPEAT_EVERY);
                return Some(ClikEvent::Press);
            }
            PointerEvent::Release => {
                self.repeat_in = None;
                self.go(scene, &["over", "release"]);
                scene.sound(SOUND_CLICK);
                return Some(ClikEvent::Click);
            }
            PointerEvent::ReleaseOutside => {
                if self.locked {
                    self.go(scene, &["up", "out"]);
                }
            }
        }
        None
    }

    /// How often the button clicked by itself in the last `ms` milliseconds.
    /// Each of these clicks makes its sound.
    pub(super) fn tick(&mut self, scene: &mut Scene, ms: f64) -> usize {
        self.keep_label(scene);
        let Some(left) = &mut self.repeat_in else {
            return 0;
        };
        *left -= ms;
        let mut clicks = 0;
        // A long frame does not make up for more than a few clicks.
        while *left <= 0.0 && clicks < 8 {
            *left += REPEAT_EVERY;
            clicks += 1;
            scene.sound(SOUND_CLICK);
        }
        *left = left.max(0.0);
        clicks
    }
}

/// The smallest height of a scroll bar's thumb.
const THUMB_MIN: f32 = 30.0;

/// The numbers of a scroll bar. Positions count whole steps.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScrollRange {
    /// How many steps the shown part is long.
    page: i32,
    min: i32,
    max: i32,
    position: i32,
}

impl ScrollRange {
    /// Whether there is anything to scroll.
    fn scrolls(self) -> bool {
        self.max > 0 && self.max != self.min
    }

    fn thumb_height(self, track: f32) -> f32 {
        let all = (self.max - self.min + self.page).max(1) as f32;
        (self.page as f32 / all * track).min(track).max(THUMB_MIN)
    }

    /// From the top of the track to the top of the thumb.
    fn thumb_top(self, track: f32) -> f32 {
        let room = track - self.thumb_height(track);
        let part = (self.position - self.min) as f32 / (self.max - self.min).max(1) as f32;
        (part * room).min(room).max(0.0)
    }

    /// The position that puts the thumb's top at `top`.
    fn position_at(self, top: f32, track: f32) -> i32 {
        let room = track - self.thumb_height(track);
        if room <= 0.0 {
            return self.min;
        }
        let steps = (self.max - self.min) as f32;
        (top / room * steps).round() as i32 + self.min
    }

    fn clamp(self, position: i32) -> i32 {
        position.min(self.max).max(self.min)
    }
}

/// A part of a scroll bar that takes the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BarPart {
    Thumb,
    Track,
}

/// A scroll bar with a thumb and a track, and no arrows.
#[derive(Debug)]
pub(super) struct ScrollBar {
    clip: ClipId,
    thumb: ClikButton,
    track: ClikButton,
    track_top: f32,
    track_height: f32,
    range: ScrollRange,
    /// How many steps a click on the track moves.
    page_step: i32,
    /// From the thumb's top to the pointer while the thumb is dragged.
    drag: Option<f32>,
    /// Where the last press on the track wants to go.
    track_goal: i32,
    visible: bool,
}

impl ScrollBar {
    /// The bar keeps its height on the screen. Its parts lose the stretch that
    /// the movie gives them.
    pub(super) fn new(scene: &mut Scene, clip: ClipId) -> Option<Self> {
        let thumb = scene.find(clip, "thumb")?;
        let track = scene.find(clip, "track")?;
        let wanted = scene.stage.size(clip).y;
        scene.stage.set_scale(clip, Vec2::splat(100.0));
        let natural = scene.stage.size(clip).y;
        let track_size = scene.stage.size(track);
        let track_height = (track_size.y + wanted - natural).max(THUMB_MIN);
        scene
            .stage
            .set_size(track, Vec2::new(track_size.x, track_height));
        let mut thumb = ClikButton::new(thumb);
        thumb.locked = true;
        let mut track = ClikButton::new(track);
        track.repeats = true;
        let mut bar = Self {
            clip,
            track_top: scene.stage.position(track.clip).y,
            track_height,
            thumb,
            track,
            range: ScrollRange {
                page: 0,
                min: 0,
                max: 0,
                position: 0,
            },
            page_step: 1,
            drag: None,
            track_goal: 0,
            visible: true,
        };
        bar.place_thumb(scene);
        Some(bar)
    }

    fn set_range(&mut self, scene: &mut Scene, range: ScrollRange, page_step: i32) {
        self.range = range;
        self.range.position = range.clamp(range.position);
        self.page_step = page_step;
        self.place_thumb(scene);
    }

    /// Without anything to scroll, the thumb is gone and the track is off.
    fn place_thumb(&mut self, scene: &mut Scene) {
        let thumb = self.thumb.clip;
        let scrolls = self.range.scrolls();
        scene.stage.set_visible(thumb, scrolls);
        self.track.set_disabled(scene, !scrolls);
        if !scrolls {
            return;
        }
        let size = scene.stage.size(thumb);
        let height = self.range.thumb_height(self.track_height);
        scene.stage.set_size(thumb, Vec2::new(size.x, height));
        let x = scene.stage.position(thumb).x;
        let y = self.track_top + self.range.thumb_top(self.track_height);
        scene.stage.set_position(thumb, Vec2::new(x, y));
    }

    fn set_visible(&mut self, scene: &mut Scene, visible: bool) {
        self.visible = visible;
        scene.stage.set_visible(self.clip, visible);
    }

    fn targets(&self) -> Vec<(ClipId, BarPart)> {
        if !self.visible || !self.range.scrolls() {
            return Vec::new();
        }
        vec![
            (self.thumb.clip, BarPart::Thumb),
            (self.track.clip, BarPart::Track),
        ]
    }

    fn mouse_y(&self, scene: &Scene) -> f32 {
        scene.stage.from_stage(self.clip, scene.mouse).y - self.track_top
    }

    /// Handles a pointer event. Returns the position that it asks for.
    fn pointer(&mut self, scene: &mut Scene, part: BarPart, event: PointerEvent) -> Option<i32> {
        match part {
            BarPart::Thumb => {
                if self.thumb.pointer(scene, event) == Some(ClikEvent::Press) {
                    let top = self.range.thumb_top(self.track_height);
                    self.drag = Some(self.mouse_y(scene) - top);
                }
                None
            }
            BarPart::Track => match self.track.pointer(scene, event)? {
                ClikEvent::Press => {
                    let half = self.range.thumb_height(self.track_height) * 0.5;
                    self.track_goal = self
                        .range
                        .position_at(self.mouse_y(scene) - half, self.track_height);
                    None
                }
                ClikEvent::Click => self.step_towards_goal(),
            },
        }
    }

    /// One step of a click on the track. It never goes past the pointer.
    fn step_towards_goal(&self) -> Option<i32> {
        let now = self.range.position;
        if self.drag.is_some() || now == self.track_goal {
            return None;
        }
        Some(self.range.clamp(if now < self.track_goal {
            (now + self.page_step).min(self.track_goal)
        } else {
            (now - self.page_step).max(self.track_goal)
        }))
    }

    /// The position that a drag of the thumb asks for.
    fn dragged(&self, scene: &Scene) -> Option<i32> {
        let top = self.mouse_y(scene) - self.drag?;
        Some(
            self.range
                .clamp(self.range.position_at(top, self.track_height)),
        )
    }

    fn tick(&mut self, scene: &mut Scene, ms: f64) -> Option<i32> {
        self.thumb.tick(scene, ms);
        let mut moved = None;
        for _ in 0..self.track.tick(scene, ms) {
            if let Some(to) = self.step_towards_goal() {
                self.range.position = to;
                moved = Some(to);
            }
        }
        moved
    }

    fn holds(&self, scene: &Scene, at: Vec2) -> bool {
        self.visible && covers(scene, self.clip, at)
    }
}

/// Whether the box around a clip holds a point of the window.
pub(super) fn covers(scene: &Scene, clip: ClipId, at: Vec2) -> bool {
    scene
        .stage
        .bounds(clip, scene.stage.root())
        .is_some_and(|area: Rect| area.contains(at))
}

/// A field of text that scrolls by lines, with its scroll bar.
#[derive(Debug)]
pub(super) struct TextArea {
    clip: ClipId,
    field: ClipId,
    look: TextLook,
    bar: Option<ScrollBar>,
    /// How many lines are scrolled past, and the most that can be.
    first: usize,
    last: usize,
}

impl TextArea {
    /// The field takes the size that the movie stretches it to. The letters
    /// are not stretched.
    pub(super) fn new(scene: &mut Scene, clip: ClipId, bar: Option<ClipId>) -> Option<Self> {
        let field = scene.find(clip, "textField")?;
        let stretch = scene.stage.scale(clip) * 0.01;
        scene.stage.set_scale(clip, Vec2::splat(100.0));
        let mut look = scene.stage.field_look(field);
        look.width *= stretch.x;
        look.height *= stretch.y;
        look.multiline = true;
        look.wrap = true;
        let bar = bar.and_then(|bar| ScrollBar::new(scene, bar));
        let mut area = Self {
            clip,
            field,
            look,
            bar,
            first: 0,
            last: 0,
        };
        area.set_markup(scene, "");
        Some(area)
    }

    /// Shows a new text. It stays scrolled as far as the new text allows.
    pub(super) fn set_markup(&mut self, scene: &mut Scene, text: &str) {
        let content = TextContent {
            look: self.look.clone(),
            html: true,
            text: text.to_string(),
        };
        let layout = scene.layout(&content);
        scene.stage.set_field(self.field, content);
        self.last = scene.stage.text_scroll_max(self.field);
        self.first = self.first.min(self.last);
        scene.stage.set_text_scroll(self.field, self.first);
        let page = layout.visible_lines(self.first).saturating_sub(1) as i32;
        if let Some(bar) = &mut self.bar {
            // The bar counts lines from 1.
            let range = ScrollRange {
                page,
                min: 1,
                max: self.last as i32 + 1,
                position: self.first as i32 + 1,
            };
            bar.set_range(scene, range, 1);
            bar.set_visible(scene, self.last > 0);
        }
    }

    fn scroll_to(&mut self, scene: &mut Scene, line: i32) {
        let line = (line.max(0) as usize).min(self.last);
        if line == self.first {
            return;
        }
        self.first = line;
        scene.stage.set_text_scroll(self.field, line);
        if let Some(bar) = &mut self.bar {
            bar.range.position = line as i32 + 1;
            bar.place_thumb(scene);
        }
    }

    pub(super) fn targets(&self) -> Vec<(ClipId, BarPart)> {
        self.bar
            .as_ref()
            .map(ScrollBar::targets)
            .unwrap_or_default()
    }

    pub(super) fn pointer(&mut self, scene: &mut Scene, part: BarPart, event: PointerEvent) {
        let to = self
            .bar
            .as_mut()
            .and_then(|bar| bar.pointer(scene, part, event));
        if let Some(to) = to {
            self.scroll_to(scene, to - 1);
        }
    }

    pub(super) fn mouse_moved(&mut self, scene: &mut Scene) {
        if let Some(to) = self.bar.as_ref().and_then(|bar| bar.dragged(scene)) {
            self.scroll_to(scene, to - 1);
        }
    }

    pub(super) fn mouse_released(&mut self) {
        if let Some(bar) = &mut self.bar {
            bar.drag = None;
        }
    }

    pub(super) fn tick(&mut self, scene: &mut Scene, ms: f64) {
        let to = self.bar.as_mut().and_then(|bar| bar.tick(scene, ms));
        if let Some(to) = to {
            self.scroll_to(scene, to - 1);
        }
    }

    /// Scrolls with the wheel if the pointer is over the text or the bar.
    /// The wheel works the other way round over the bar, as in SWTOR.
    pub(super) fn wheel(&mut self, scene: &mut Scene, at: Vec2, notches: f32) -> bool {
        let Some(steps) = wheel_steps(scene, self.clip, self.bar.as_ref(), at, notches) else {
            return false;
        };
        self.scroll_to(scene, self.first as i32 + steps);
        true
    }
}

/// How many steps the wheel scrolls down, or `None` when the pointer is over
/// neither the clip nor its bar.
fn wheel_steps(
    scene: &Scene,
    clip: ClipId,
    bar: Option<&ScrollBar>,
    at: Vec2,
    notches: f32,
) -> Option<i32> {
    if bar.is_some_and(|bar| bar.holds(scene, at)) {
        Some(notches.round() as i32)
    } else if covers(scene, clip, at) {
        Some(-notches.round() as i32)
    } else {
        None
    }
}

/// The empty border of a list.
const LIST_MARGIN: f32 = 2.0;

/// A list with rows of one height. It makes only as many rows as fit.
#[derive(Debug)]
pub(super) struct List {
    clip: ClipId,
    pub(super) rows: Vec<ClipId>,
    bar: Option<ScrollBar>,
    /// The item in the first row.
    pub(super) first: usize,
    items: usize,
}

impl List {
    /// The rows are clips of `row`, and the owner fills them.
    pub(super) fn new(scene: &mut Scene, clip: ClipId, bar: Option<ClipId>, row: &Symbol) -> Self {
        let height = scene.stage.size(clip).y;
        scene.stage.set_scale(clip, Vec2::splat(100.0));
        let holder = scene.stage.attach_empty(clip, "container");
        let mut rows = vec![scene.stage.attach(holder, row, "renderer0")];
        let row_height = scene.stage.size(rows[0]).y;
        for i in 1..rows_that_fit(height, row_height) {
            let name = format!("renderer{i}");
            rows.push(scene.stage.attach(holder, row, &name));
        }
        for (i, row) in rows.iter().enumerate() {
            let at = Vec2::new(LIST_MARGIN, LIST_MARGIN + i as f32 * row_height);
            scene.stage.set_position(*row, at);
            scene.stage.set_visible(*row, false);
        }
        let bar = bar.and_then(|bar| ScrollBar::new(scene, bar));
        Self {
            clip,
            rows,
            bar,
            first: 0,
            items: 0,
        }
    }

    pub(super) fn set_items(&mut self, scene: &mut Scene, items: usize) {
        self.items = items;
        self.first = self.first.min(self.last());
        self.update_bar(scene);
    }

    fn last(&self) -> usize {
        self.items.saturating_sub(self.rows.len())
    }

    /// The list shows its bar even when everything fits. The bar has no thumb
    /// then.
    fn update_bar(&mut self, scene: &mut Scene) {
        let range = ScrollRange {
            page: self.rows.len() as i32,
            min: 0,
            max: self.last() as i32,
            position: self.first as i32,
        };
        let step = self.rows.len().max(1) as i32;
        if let Some(bar) = &mut self.bar {
            bar.set_range(scene, range, step);
        }
    }

    /// Returns whether the rows show other items now.
    fn scroll_to(&mut self, scene: &mut Scene, item: i32) -> bool {
        let item = (item.max(0) as usize).min(self.last());
        if item == self.first {
            return false;
        }
        self.first = item;
        self.update_bar(scene);
        true
    }

    pub(super) fn targets(&self) -> Vec<(ClipId, BarPart)> {
        self.bar
            .as_ref()
            .map(ScrollBar::targets)
            .unwrap_or_default()
    }

    /// This and the next calls return whether the rows show other items now.
    pub(super) fn pointer(
        &mut self,
        scene: &mut Scene,
        part: BarPart,
        event: PointerEvent,
    ) -> bool {
        let to = self
            .bar
            .as_mut()
            .and_then(|bar| bar.pointer(scene, part, event));
        to.is_some_and(|to| self.scroll_to(scene, to))
    }

    pub(super) fn mouse_moved(&mut self, scene: &mut Scene) -> bool {
        let to = self.bar.as_ref().and_then(|bar| bar.dragged(scene));
        to.is_some_and(|to| self.scroll_to(scene, to))
    }

    pub(super) fn mouse_released(&mut self) {
        if let Some(bar) = &mut self.bar {
            bar.drag = None;
        }
    }

    pub(super) fn tick(&mut self, scene: &mut Scene, ms: f64) -> bool {
        let to = self.bar.as_mut().and_then(|bar| bar.tick(scene, ms));
        to.is_some_and(|to| self.scroll_to(scene, to))
    }

    pub(super) fn wheel(&mut self, scene: &mut Scene, at: Vec2, notches: f32) -> bool {
        wheel_steps(scene, self.clip, self.bar.as_ref(), at, notches)
            .is_some_and(|steps| self.scroll_to(scene, self.first as i32 + steps))
    }
}

fn rows_that_fit(height: f32, row: f32) -> usize {
    if row <= 0.0 {
        return 1;
    }
    (((height - LIST_MARGIN * 2.0 + 0.05) / row).max(1.0) as usize).min(64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PointerEvent::*;

    #[test]
    fn a_pressed_part_keeps_the_pointer_until_the_release() {
        let mut pointer = Pointer::default();
        assert_eq!(pointer.moved(Some('a')), [('a', RollOver)]);
        assert_eq!(pointer.moved(Some('a')), []);
        assert_eq!(pointer.press(Some('a')), [('a', Press)]);
        assert_eq!(pointer.moved(Some('b')), [('a', DragOut)]);
        assert_eq!(pointer.moved(None), []);
        assert_eq!(pointer.moved(Some('a')), [('a', DragOver)]);
        assert_eq!(pointer.release(Some('a')), [('a', Release)]);
        assert_eq!(pointer.moved(Some('b')), [('a', RollOut), ('b', RollOver)]);
    }

    #[test]
    fn a_release_outside_lets_the_next_part_roll_over() {
        let mut pointer = Pointer::default();
        assert_eq!(pointer.press(Some('a')), [('a', RollOver), ('a', Press)]);
        assert_eq!(
            pointer.release(Some('b')),
            [('a', DragOut), ('a', ReleaseOutside)]
        );
        assert_eq!(pointer.moved(Some('b')), [('b', RollOver)]);
    }

    #[test]
    fn a_press_on_nothing_keeps_every_part_quiet() {
        let mut pointer = Pointer::default();
        assert_eq!(pointer.press(None), []);
        assert_eq!(pointer.moved(Some('a')), []);
        assert_eq!(pointer.release(Some('a')), []);
        assert_eq!(pointer.moved(Some('a')), [('a', RollOver)]);
    }

    #[test]
    fn a_forgotten_part_gets_no_more_events() {
        let mut pointer = Pointer::default();
        pointer.press(Some('a'));
        pointer.forget(|part| part == 'a');
        assert_eq!(pointer.release(None), []);
        assert_eq!(pointer.moved(None), []);
    }

    #[test]
    fn a_tooltip_grows_towards_the_middle() {
        let size = Vec2::new(200.0, 100.0);
        let left = tip_by_mouse(Vec2::new(100.0, 50.0), size, 1.0, TARGET);
        assert_eq!(left.holder, Vec2::new(100.0, 50.0));
        assert_eq!(left.object, Vec2::new(15.0, 0.0));
        let right = tip_by_mouse(Vec2::new(1_800.0, 50.0), size, 1.0, TARGET);
        assert_eq!(right.object, Vec2::new(-200.0, 0.0));
    }

    #[test]
    fn a_tooltip_stays_on_the_screen() {
        let size = Vec2::new(200.0, 100.0);
        let low = tip_by_mouse(Vec2::new(100.0, 1_070.0), size, 1.0, TARGET);
        assert_eq!(low.holder.y, 980.0);
        // A narrow screen can be too small on the left of the pointer.
        let narrow = tip_by_mouse(Vec2::new(160.0, 0.0), size, 1.0, Vec2::new(300.0, 500.0));
        assert_eq!(narrow.holder.x, 200.0);
        let docked = tip_docked(
            Vec2::new(5.0, 20.0),
            Vec2::new(90.0, 20.0),
            size,
            1.0,
            TARGET,
        );
        assert_eq!(docked.holder, Vec2::new(90.0, 100.0));
        assert_eq!(docked.object, Vec2::new(0.0, -100.0));
    }

    #[test]
    fn tooltips_never_grow_past_their_size() {
        assert_eq!(tooltip_scale(Vec2::new(3_840.0, 2_160.0)), 1.0);
        assert_eq!(tooltip_scale(Vec2::new(1_920.0, 540.0)), 0.5);
    }

    fn range(page: i32, min: i32, max: i32, position: i32) -> ScrollRange {
        ScrollRange {
            page,
            min,
            max,
            position,
        }
    }

    #[test]
    fn the_thumb_shows_the_part_that_is_seen() {
        let half = range(10, 1, 11, 1);
        assert_eq!(half.thumb_height(200.0), 100.0);
        assert_eq!(half.thumb_top(200.0), 0.0);
        assert_eq!(range(10, 1, 11, 11).thumb_top(200.0), 100.0);
        assert_eq!(half.position_at(50.0, 200.0), 6);
        // A very long text still has a thumb that can be caught.
        assert_eq!(range(1, 1, 1_000, 1).thumb_height(200.0), 30.0);
    }

    #[test]
    fn nothing_to_scroll_means_no_thumb() {
        assert!(!range(4, 0, 0, 0).scrolls());
        assert!(!range(11, 1, 1, 1).scrolls());
        assert!(range(11, 1, 2, 1).scrolls());
    }

    #[test]
    fn a_list_has_only_whole_rows() {
        assert_eq!(rows_that_fit(164.0, 40.0), 4);
        assert_eq!(rows_that_fit(163.0, 40.0), 3);
        assert_eq!(rows_that_fit(10.0, 40.0), 1);
        assert_eq!(rows_that_fit(10.0, 0.0), 1);
    }

    #[test]
    fn markup_is_safe() {
        assert_eq!(escape("A & <B>"), "A &amp; &lt;B&gt;");
        assert_eq!(tooltip_markup(""), "");
    }
}
