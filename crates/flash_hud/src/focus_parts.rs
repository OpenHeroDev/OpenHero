//! The parts of one Flash window that a gamepad can focus.
//!
//! SWTOR's movies take clicks through press handlers on movie clips. The
//! handler usually belongs to a component object, which also knows whether
//! the button is disabled. This module walks the display tree the way a click
//! does, so a part is listed only where a click would reach it, and then asks
//! the component what it is.
//!
//! Every position is in logical stage units, the same units as
//! [`crate::UiElement`] and [`crate::WindowHitRect`]. [`crate::Mouse`] takes
//! physical window pixels, so a host converts with [`FlashParts::to_physical`]
//! before it moves the pointer to a part.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use ruffle_core::context::UpdateContext;
use ruffle_core::display_object::{
    BoundsMode, DisplayObject, DisplayObjectPtr, HitTestOptions, TDisplayObject,
    TDisplayObjectContainer,
};
use ruffle_core::external::get_avm1_path;
use ruffle_core::swf::{Point, Rectangle, Twips};

use crate::open_windows::{OpenKind, OpenWindow};
use crate::{FlashHud, Stage};

/// The most clips one walk visits. The whole HUD holds far fewer.
const MOST_CLIPS: usize = 60_000;
/// The most click targets one walk keeps, inside and outside the window.
const MOST_TARGETS: usize = 6_000;
/// The deepest level one walk goes to.
const MOST_LEVELS: usize = 64;

/// The clip that holds the lists that drop down from a window's buttons. It
/// lies outside every window.
const PULLDOWN_LAYER: &str = "_level0.pullDownLayer";
/// The root clip, which is the whole screen of character select and creation.
const ROOT_CLIP: &str = "_level0";

/// Which part of the movie the host wants the parts of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum PartsTarget {
    /// The topmost open window, dialog or context menu the player clicks in.
    /// Character select and creation give their whole screen when nothing
    /// else is open.
    #[default]
    Top,
    /// The open window with this id, such as `Mail`.
    Window(String),
    /// The topmost open dialog.
    Dialog,
    /// The menu a right click opened.
    ContextMenu,
    /// Everything on the stage.
    Screen,
}

/// A rectangle in logical stage units.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PartRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PartRect {
    fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn from_twips(r: &Rectangle<Twips>) -> Option<Self> {
        if !r.is_valid() {
            return None;
        }
        let rect = Self::new(
            r.x_min.to_pixels(),
            r.y_min.to_pixels(),
            (r.x_max - r.x_min).to_pixels(),
            (r.y_max - r.y_min).to_pixels(),
        );
        (!rect.is_empty()).then_some(rect)
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    fn area(&self) -> f64 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    /// The shared area. It is empty when the two do not touch.
    fn and(&self, other: &Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Self::new(
            x,
            y,
            (self.right().min(other.right()) - x).max(0.0),
            (self.bottom().min(other.bottom()) - y).max(0.0),
        )
    }

    fn union(&self, other: &Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }
}

/// What a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Button,
    TextField,
    ListRow,
    /// A slot that holds an item, an ability or another icon.
    Slot,
    ScrollBar,
    Tab,
}

/// How much of a part its masks leave to see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartView {
    Full,
    Partly,
    /// The part is scrolled out of its list or cut away by a mask.
    Hidden,
}

/// One part of a window that a gamepad can focus.
#[derive(Debug, Clone, PartialEq)]
pub struct FlashPart {
    /// Names the same part again after the window changes. The numbers the
    /// movie adds to clips it makes while running are left out, and the
    /// part's text stands in for them.
    pub id: String,
    /// The clip's path in the movie now.
    pub path: String,
    pub kind: PartKind,
    /// The words drawn on the part or beside it. Empty for a bare icon.
    pub text: String,
    /// The part's tooltip, when its component holds one.
    pub hint: String,
    /// The whole part, also where a mask hides it.
    pub rect: PartRect,
    /// What the masks and the stage leave of `rect`.
    pub visible: PartRect,
    /// A point where a click reaches the part. For a hidden or covered part
    /// it is only the middle.
    pub click: (f64, f64),
    pub enabled: bool,
    pub view: PartView,
    /// Something drawn above the part takes every click meant for it.
    pub covered: bool,
    /// The place of the part's scrolling list in [`FlashParts::lists`].
    pub list: Option<usize>,
}

impl FlashPart {
    /// Whether a click on [`FlashPart::click`] works right now.
    pub fn can_click(&self) -> bool {
        self.enabled && !self.covered && self.view != PartView::Hidden
    }
}

/// A list whose content is larger than the space it shows it in. The movies
/// scroll a list when the mouse wheel turns over it.
#[derive(Debug, Clone, PartialEq)]
pub struct FlashList {
    /// The path of the clip that scrolls.
    pub path: String,
    /// The space the list shows its content in.
    pub view: PartRect,
    /// The whole content. A list that makes only the rows it shows gives an
    /// estimate from its number of rows.
    pub content: PartRect,
    pub scroll_bar: Option<PartRect>,
    pub can_scroll_up: bool,
    pub can_scroll_down: bool,
    pub can_scroll_left: bool,
    pub can_scroll_right: bool,
}

/// The parts of one window, as of the last time the HUD thread listed them.
#[derive(Debug, Clone, PartialEq)]
pub struct FlashParts {
    /// Counts up with every published list. Zero means none was made yet.
    pub generation: u64,
    /// What the host asked for. `None` when it has not asked.
    pub target: Option<PartsTarget>,
    /// The window the target stood for. `None` when it is not open, and then
    /// there are no parts.
    pub window: Option<OpenWindow>,
    /// The bounds of the window's visible art.
    pub rect: PartRect,
    /// Physical window pixels for one logical stage unit.
    pub scale_factor: f64,
    /// The parts in drawing order, so a later part lies above an earlier one.
    pub parts: Vec<FlashPart>,
    pub lists: Vec<FlashList>,
    /// The walk stopped at one of its limits, so parts may be missing.
    pub limit_reached: bool,
}

impl Default for FlashParts {
    fn default() -> Self {
        Self {
            generation: 0,
            target: None,
            window: None,
            rect: PartRect::default(),
            scale_factor: 1.0,
            parts: Vec::new(),
            lists: Vec::new(),
            limit_reached: false,
        }
    }
}

impl FlashParts {
    /// A point of this answer in the physical window pixels that
    /// [`crate::Mouse`] takes.
    pub fn to_physical(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (x * self.scale_factor, y * self.scale_factor)
    }

    /// A rectangle of this answer in physical window pixels.
    pub fn rect_to_physical(&self, r: &PartRect) -> PartRect {
        let s = self.scale_factor;
        PartRect::new(r.x * s, r.y * s, r.width * s, r.height * s)
    }

    /// The part an earlier list called `old`, or the nearest usable part of
    /// the same kind when it is gone.
    pub fn follow(&self, old: &FlashPart) -> Option<&FlashPart> {
        let gap = |p: &FlashPart| {
            let ((ax, ay), (bx, by)) = (p.rect.center(), old.rect.center());
            (ax - bx).hypot(ay - by)
        };
        let nearest = |same_kind: bool| {
            self.parts
                .iter()
                .filter(|p| p.can_click() && (!same_kind || p.kind == old.kind))
                .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        };
        self.parts
            .iter()
            .find(|p| p.id == old.id)
            .or_else(|| nearest(true))
            .or_else(|| nearest(false))
    }

    /// Whether both lists say the same, whatever their generation.
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        self.target == other.target
            && self.window == other.window
            && self.rect == other.rect
            && self.scale_factor == other.scale_factor
            && self.parts == other.parts
            && self.lists == other.lists
            && self.limit_reached == other.limit_reached
    }
}

/// Which open window a target stands for.
fn resolve(target: &PartsTarget, open: &[OpenWindow], front_end: bool) -> Option<OpenWindow> {
    let screen = || OpenWindow {
        id: "Screen".to_string(),
        kind: OpenKind::Screen,
        path: ROOT_CLIP.to_string(),
        clicked: true,
    };
    let last = |test: &dyn Fn(&OpenWindow) -> bool| open.iter().rev().find(|w| test(w)).cloned();
    match target {
        PartsTarget::Top => last(&|w| w.clicked).or_else(|| front_end.then(screen)),
        PartsTarget::Window(id) => last(&|w| w.kind == OpenKind::Window && w.id == *id),
        PartsTarget::Dialog => last(&|w| w.kind == OpenKind::Dialog),
        PartsTarget::ContextMenu => last(&|w| w.kind == OpenKind::ContextMenu),
        PartsTarget::Screen => Some(screen()),
    }
}

/// The clip at a dotted path, with its place in the drawing order. A greater
/// order is drawn later, so it lies above.
pub(crate) fn clip_at<'gc>(
    ctx: &UpdateContext<'gc>,
    path: &str,
) -> Option<(DisplayObject<'gc>, Vec<usize>)> {
    let mut names = path.split('.');
    if names.next() != Some(ROOT_CLIP) {
        return None;
    }
    let mut at = ctx.stage.root_clip()?;
    let mut order = Vec::new();
    for name in names {
        let (i, child) = at
            .as_container()?
            .iter_render_list()
            .enumerate()
            .find(|(_, c)| c.name().is_some_and(|n| n.to_string() == name))?;
        order.push(i);
        at = child;
    }
    Some((at, order))
}

// ---- What a script value says, from the text `get_avm1_path` gives ----

fn defined(value: Option<&str>) -> bool {
    !matches!(value, None | Some("Undefined" | "Null"))
}

fn number(value: Option<&str>) -> Option<f64> {
    value?
        .strip_prefix("Number(")?
        .strip_suffix(')')?
        .parse()
        .ok()
}

/// The text of a string value, with its escapes undone.
pub(crate) fn string(value: Option<&str>) -> Option<String> {
    let inner = value?.strip_prefix("String(\"")?.strip_suffix("\")")?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            'u' => {
                let code: String = chars
                    .by_ref()
                    .skip_while(|c| *c == '{')
                    .take_while(|c| *c != '}')
                    .collect();
                out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// The path of the clip a value points to.
fn clip_path(value: Option<&str>) -> Option<String> {
    let inner = value?
        .strip_prefix("movieclip ref -> resolves (Some(\"")?
        .strip_suffix("\"))")?;
    Some(inner.to_string())
}

// ---- The walk over the display tree ----

/// What one click target of the display tree is to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A clip with a press handler, or a button of the movie.
    Press,
    /// Text the player can type in.
    Field,
    /// It takes clicks but does nothing with them, such as a window's
    /// background.
    Blocker,
}

struct Found<'gc> {
    object: DisplayObject<'gc>,
    /// The clip that takes the clicks in place of `object`.
    hit_area: Option<DisplayObject<'gc>>,
    role: Role,
    /// Only filled for a target inside the window.
    path: String,
    rect: PartRect,
    visible: PartRect,
    inside: bool,
    list: Option<usize>,
}

/// Some text of the window and where it stands.
#[derive(Debug, Clone, PartialEq)]
struct Words {
    text: String,
    rect: PartRect,
    /// The path of the clip that holds it.
    parent: String,
    list: Option<usize>,
    editable: bool,
}

/// The masks that cut the later clips of one parent.
struct DepthMasks {
    base: PartRect,
    masks: Vec<(i32, PartRect, *const DisplayObjectPtr)>,
}

impl DepthMasks {
    fn new(base: PartRect) -> Self {
        Self {
            base,
            masks: Vec::new(),
        }
    }

    /// Takes `child` in when it is a mask, and says so.
    fn take(&mut self, child: DisplayObject<'_>) -> bool {
        let up_to = child.clip_depth();
        if up_to <= 0 {
            return false;
        }
        let rect = PartRect::from_twips(&child.world_bounds(BoundsMode::Engine));
        self.masks
            .push((up_to, rect.unwrap_or_default(), child.as_ptr()));
        true
    }

    /// The space a child at `depth` can show in, and the innermost mask that
    /// cuts it.
    fn space(&self, depth: i32) -> (PartRect, Option<(PartRect, *const DisplayObjectPtr)>) {
        let mut space = self.base;
        let mut mask = None;
        for (up_to, rect, ptr) in &self.masks {
            if depth <= *up_to {
                space = space.and(rect);
                mask = Some((space, *ptr));
            }
        }
        (space, mask)
    }
}

/// Whether the clip shows nothing by itself: it is hidden or it masks another.
fn unseen(d: DisplayObject<'_>) -> bool {
    !d.visible() || d.host_hidden() || d.maskee().is_some()
}

/// The bounds of the art a player sees of `d` within `space`. Hidden children
/// do not count, unlike in `world_bounds`.
fn shown_bounds(d: DisplayObject<'_>, space: PartRect, level: usize) -> Option<PartRect> {
    if level > MOST_LEVELS || unseen(d) || d.clip_depth() > 0 {
        return None;
    }
    let mut space = space;
    if let Some(masker) = d.masker() {
        space = space.and(&PartRect::from_twips(
            &masker.world_bounds(BoundsMode::Engine),
        )?);
    }
    if d.scroll_rect().is_some() {
        space = space.and(&PartRect::from_twips(&d.world_bounds(BoundsMode::Engine))?);
    }
    let Some(children) = d.as_container() else {
        let own = PartRect::from_twips(&d.world_bounds(BoundsMode::Engine))?.and(&space);
        return (!own.is_empty()).then_some(own);
    };
    let own = d.self_bounds(BoundsMode::Engine);
    let mut all = own
        .is_valid()
        .then(|| PartRect::from_twips(&(d.local_to_global_matrix() * own)))
        .flatten()
        .map(|r| r.and(&space))
        .filter(|r| !r.is_empty());
    let mut masks = DepthMasks::new(space);
    for child in children.iter_render_list() {
        if masks.take(child) {
            continue;
        }
        let (space, _) = masks.space(child.depth());
        if let Some(r) = shown_bounds(child, space, level + 1) {
            all = Some(all.map_or(r, |a| a.union(&r)));
        }
    }
    all
}

/// Room for any window, for measuring content that a mask cuts.
const EVERYWHERE: PartRect = PartRect {
    x: -1.0e6,
    y: -1.0e6,
    width: 2.0e6,
    height: 2.0e6,
};

/// The smallest space that counts as a list, and the least its content must
/// stand out. Icons and bars are masked too, by a few units.
const LEAST_LIST_SIDE: f64 = 40.0;
const LEAST_OVERFLOW: f64 = 8.0;

/// How a clip stands in the tree above it.
#[derive(Clone, Copy)]
struct At {
    space: PartRect,
    list: Option<usize>,
    alpha: f64,
    inside: bool,
    /// Below a clip that takes every click itself, so only texts count.
    texts_only: bool,
}

struct Walk<'gc> {
    /// The window's clip, and the layer its lists drop down in.
    window: *const DisplayObjectPtr,
    pulldowns: Option<*const DisplayObjectPtr>,
    found: Vec<Found<'gc>>,
    words: Vec<Words>,
    lists: Vec<FlashList>,
    /// The list each mask makes.
    list_of_mask: HashMap<*const DisplayObjectPtr, usize>,
    clips: usize,
    limit_reached: bool,
}

impl<'gc> Walk<'gc> {
    /// The list `d` scrolls in when `mask` cuts it, if there is more of it
    /// than the mask shows.
    fn list_for(
        &mut self,
        d: DisplayObject<'gc>,
        view: PartRect,
        mask: *const DisplayObjectPtr,
    ) -> Option<usize> {
        if view.width < LEAST_LIST_SIDE || view.height < LEAST_LIST_SIDE {
            return None;
        }
        // The mask on `d` itself must not cut the measure, so its children
        // are measured one by one.
        let content = match d.as_container() {
            Some(c) => c
                .iter_render_list()
                .filter_map(|child| shown_bounds(child, EVERYWHERE, 0))
                .reduce(|a, b| a.union(&b)),
            None => shown_bounds(d, EVERYWHERE, 0),
        }?;
        if let Some(&i) = self.list_of_mask.get(&mask) {
            let list = &mut self.lists[i];
            list.content = list.content.union(&content);
            return Some(i);
        }
        if content.height <= view.height + LEAST_OVERFLOW
            && content.width <= view.width + LEAST_OVERFLOW
        {
            return None;
        }
        self.lists.push(FlashList {
            path: d.path().to_string(),
            view,
            content,
            scroll_bar: None,
            can_scroll_up: false,
            can_scroll_down: false,
            can_scroll_left: false,
            can_scroll_right: false,
        });
        self.list_of_mask.insert(mask, self.lists.len() - 1);
        Some(self.lists.len() - 1)
    }

    fn keep(&mut self, found: Found<'gc>) {
        if self.found.len() >= MOST_TARGETS {
            self.limit_reached = true;
        } else {
            self.found.push(found);
        }
    }

    fn visit(
        &mut self,
        ctx: &mut UpdateContext<'gc>,
        d: DisplayObject<'gc>,
        mut at: At,
        level: usize,
    ) {
        if unseen(d) {
            return;
        }
        if level > MOST_LEVELS || self.clips >= MOST_CLIPS {
            self.limit_reached = true;
            return;
        }
        self.clips += 1;
        at.inside |= d.as_ptr() == self.window || Some(d.as_ptr()) == self.pulldowns;
        at.alpha *= d.alpha();
        // Outside the window only the clips that can cover it matter, and
        // those never include the content below another button.
        if at.texts_only && !at.inside {
            return;
        }
        if let Some(masker) = d.masker() {
            let mask = PartRect::from_twips(&masker.world_bounds(BoundsMode::Engine));
            at.space = at.space.and(&mask.unwrap_or_default());
            if at.inside
                && let Some(list) = self.list_for(d, at.space, masker.as_ptr())
            {
                at.list = Some(list);
            }
        }
        if d.scroll_rect().is_some() {
            let area = PartRect::from_twips(&d.world_bounds(BoundsMode::Engine));
            at.space = at.space.and(&area.unwrap_or_default());
        }

        if let Some(field) = d.as_edit_text() {
            let Some(rect) = PartRect::from_twips(&d.world_bounds(BoundsMode::Engine)) else {
                return;
            };
            let text = field.text().to_string();
            let editable = field.is_editable() && field.is_selectable();
            if at.inside && at.alpha > 0.05 && (editable || !text.trim().is_empty()) {
                self.words.push(Words {
                    text: text.split_whitespace().collect::<Vec<_>>().join(" "),
                    rect,
                    parent: d.parent().map(|p| p.path().to_string()).unwrap_or_default(),
                    list: at.list,
                    editable,
                });
            }
            if !at.texts_only && field.is_selectable() {
                self.keep(Found {
                    object: d,
                    hit_area: None,
                    role: if editable { Role::Field } else { Role::Blocker },
                    path: if at.inside {
                        d.path().to_string()
                    } else {
                        String::new()
                    },
                    rect,
                    visible: rect.and(&at.space),
                    inside: at.inside,
                    list: at.list,
                });
            }
            return;
        }
        if let Some(text) = d.as_text() {
            if at.inside
                && at.alpha > 0.05
                && let Some(rect) = PartRect::from_twips(&d.world_bounds(BoundsMode::Engine))
                && let Some(text) = text.text(ctx).map(|t| t.to_string())
                && !text.trim().is_empty()
            {
                self.words.push(Words {
                    text: text.split_whitespace().collect::<Vec<_>>().join(" "),
                    rect,
                    parent: d.parent().map(|p| p.path().to_string()).unwrap_or_default(),
                    list: at.list,
                    editable: false,
                });
            }
            return;
        }

        let mut after_children = None;
        if !at.texts_only {
            let button = d.as_avm1_button().is_some();
            let (takes_mouse, press) = match d.as_movie_clip() {
                Some(clip) => (clip.is_button_mode(ctx), clip.has_press_handler(ctx)),
                None => (button, button),
            };
            if takes_mouse {
                let path = if at.inside {
                    d.path().to_string()
                } else {
                    String::new()
                };
                // A press handler may give its clicks to another clip, which
                // can be a hidden one.
                let hit_area = (press && at.inside && !button)
                    .then(|| clip_path(get_avm1_path(ctx, &path, "hitArea").as_deref()))
                    .flatten()
                    .and_then(|area| clip_at(ctx, &area))
                    .map(|(area, _)| area);
                let rect = match hit_area {
                    Some(area) => PartRect::from_twips(&area.world_bounds(BoundsMode::Engine)),
                    None if button => PartRect::from_twips(&d.world_bounds(BoundsMode::Engine)),
                    None => shown_bounds(d, EVERYWHERE, level),
                };
                if let Some(rect) = rect {
                    let found = Found {
                        object: d,
                        hit_area,
                        role: if press { Role::Press } else { Role::Blocker },
                        path,
                        rect,
                        visible: rect.and(&at.space),
                        inside: at.inside,
                        list: at.list,
                    };
                    // Children outside the clip's hit area still take their
                    // own clicks. Inside it the clip comes first, so it is
                    // kept above them.
                    if hit_area.is_some() {
                        after_children = Some(found);
                    } else {
                        self.keep(found);
                        at.texts_only = press;
                    }
                }
            }
        }

        if let Some(children) = d.as_container() {
            let mut masks = DepthMasks::new(at.space);
            for child in children.iter_render_list() {
                if masks.take(child) {
                    continue;
                }
                let (space, mask) = masks.space(child.depth());
                let mut next = At { space, ..at };
                if at.inside
                    && let Some((view, mask)) = mask
                    && !unseen(child)
                    && let Some(list) = self.list_for(child, view, mask)
                {
                    next.list = Some(list);
                }
                self.visit(ctx, child, next, level + 1);
            }
        }
        if let Some(found) = after_children {
            self.keep(found);
        }
    }

    /// Whether a click at `point` lands on the shape of target `i`.
    fn hits(&self, ctx: &mut UpdateContext<'gc>, i: usize, point: (f64, f64)) -> bool {
        let found = &self.found[i];
        if !found.visible.contains(point) {
            return false;
        }
        let at = Point::from_pixels(point.0, point.1);
        match found.hit_area {
            Some(area) => area.hit_test_shape(ctx, at, HitTestOptions::SKIP_MASK),
            None if found.object.as_avm1_button().is_some() => true,
            None => found.object.hit_test_shape(
                ctx,
                at,
                HitTestOptions::SKIP_INVISIBLE | HitTestOptions::SKIP_MASK,
            ),
        }
    }

    /// A point where a click reaches target `i`, and whether everything it
    /// shows is covered.
    fn click_point(&self, ctx: &mut UpdateContext<'gc>, i: usize) -> ((f64, f64), bool) {
        let visible = self.found[i].visible;
        if visible.is_empty() {
            return (self.found[i].rect.center(), false);
        }
        let above: Vec<usize> = (i + 1..self.found.len())
            .filter(|&j| !self.found[j].visible.and(&visible).is_empty())
            .collect();
        let mut has_shape = false;
        for (fx, fy) in CLICK_TRIES {
            let point = (
                visible.x + visible.width * fx,
                visible.y + visible.height * fy,
            );
            if !self.hits(ctx, i, point) {
                continue;
            }
            has_shape = true;
            if !above.iter().any(|&j| self.hits(ctx, j, point)) {
                return (point, false);
            }
        }
        (visible.center(), has_shape)
    }
}

/// Where a click is tried on a part, as shares of its width and height.
const CLICK_TRIES: [(f64, f64); 9] = [
    (0.5, 0.5),
    (0.25, 0.5),
    (0.75, 0.5),
    (0.5, 0.25),
    (0.5, 0.75),
    (0.1, 0.5),
    (0.9, 0.5),
    (0.2, 0.2),
    (0.8, 0.8),
];

// ---- What the component behind a part says ----

/// What the script behind a click target says of it.
#[derive(Debug, Default, PartialEq)]
struct Script {
    kind: Option<PartKind>,
    disabled: bool,
    hint: String,
    /// The target only drags its window or fills its background.
    decoration: bool,
    /// The list that owns this row, with its scroll state.
    owner: Option<RowOwner>,
}

/// A list that makes only the rows it shows.
#[derive(Debug, Clone, PartialEq)]
struct RowOwner {
    path: String,
    position: f64,
    shown: f64,
    total: f64,
}

/// Asks the component behind the clip at `path`. `get(path, name)` reads one
/// script value as text.
fn read_script(path: &str, mut get: impl FnMut(&str, &str) -> Option<String>) -> Script {
    // The game's handlers are bound to a component object. A handler that is
    // not leaves the clip itself as the component.
    let component = ["onRelease", "onPress"]
        .into_iter()
        .map(|event| format!("{path}.{event}"))
        .find(|handler| defined(get(handler, "target").as_deref()))
        .map_or_else(|| path.to_string(), |handler| format!("{handler}.target"));
    let name = path.rsplit('.').next().unwrap_or_default();
    let mut script = Script::default();

    let is = |value: Option<String>, wanted: &str| value.as_deref() == Some(wanted);
    script.disabled = is(get(&component, "m_isDisabled"), "Bool(true)")
        || is(get(&component, "_disabled"), "Bool(true)")
        || is(get(&component, "m_isEnabled"), "Bool(false)")
        || is(get(&component, "m_enabled"), "Bool(false)")
        || is(get(path, "enabled"), "Bool(false)");
    script.hint = string(get(&component, "m_toolTipText").as_deref())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.starts_with("loc:"))
        .unwrap_or_default();

    if defined(get(&component, "m_windowDragEnabled").as_deref()) {
        script.decoration = ["m_dragAreaMC", "m_depthMovieClip", "m_backgroundMC"]
            .into_iter()
            .any(|part| clip_path(get(&component, part).as_deref()).as_deref() == Some(path));
    } else if let Some((parent, "hit")) = path.rsplit_once('.') {
        script.decoration = defined(get(parent, "handleTitleDragStart").as_deref());
    }

    // Some rows take the click on a child, and the row itself knows its list.
    let row = if name.starts_with("renderer") {
        Some(path)
    } else {
        path.strip_suffix(".ir")
            .filter(|row| split_path(row).1.starts_with("renderer"))
    };
    if let Some(row) = row
        && let Some(owner) = clip_path(get(row, "owner").as_deref())
    {
        script.kind = Some(PartKind::ListRow);
        if let (Some(position), Some(shown), Some(total)) = (
            number(get(&owner, "_scrollPosition").as_deref()),
            number(get(&owner, "totalRenderers").as_deref()),
            number(get(&format!("{owner}._dataProvider"), "length").as_deref()),
        ) {
            script.owner = Some(RowOwner {
                path: owner,
                position,
                shown,
                total,
            });
        }
    } else if defined(get(&component, "m_tabStyle").as_deref()) {
        script.kind = Some(PartKind::Tab);
    } else if defined(get(&component, "m_iconButtonID").as_deref())
        || defined(get(&component, "m_iconButton").as_deref())
    {
        script.kind = Some(PartKind::Slot);
    } else if defined(get(&component, "m_distFromTreeLeft").as_deref()) {
        script.kind = Some(PartKind::ListRow);
    }
    script
}

// ---- Turning the click targets into parts ----

fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('.').unwrap_or(("", path))
}

/// The kind the names of a clip and its parent give away, for a part whose
/// component says nothing.
fn kind_by_name(path: &str) -> Option<PartKind> {
    let (parent, name) = split_path(path);
    // A component keeps its handlers on a child with one of these names, and
    // then the component's own clip has the telling name.
    let name = match name {
        "m_hotspot" | "mc_hotspot" | "mcHitArea" | "mc_icon" => split_path(parent).1,
        name => name,
    }
    .to_ascii_lowercase();
    let name = name.strip_prefix("mc_").unwrap_or(&name);
    if name.starts_with("tab") && !name.starts_with("tabl") {
        Some(PartKind::Tab)
    } else if name.contains("slot") {
        Some(PartKind::Slot)
    } else {
        None
    }
}

/// The name without the running number the movie gave it, and whether it had
/// one. Short numbers on hand-made names, such as `mc_button0`, stay.
fn stable_name(name: &str) -> (&str, bool) {
    if name.starts_with("_level") {
        return (name, false);
    }
    let bare = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = name.len() - bare.len();
    if digits == 0 {
        return (name, false);
    }
    let by_hand = ["mc_", "m_", "btn", "tab", "slot", "renderer"]
        .iter()
        .any(|start| name.starts_with(start));
    if by_hand && digits <= 2 {
        (name, false)
    } else {
        (bare, true)
    }
}

/// Gives every part an id that stays the same while the part does.
fn name_parts(parts: &mut [FlashPart]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for part in parts {
        let mut generated = false;
        let mut id = String::new();
        for name in part.path.split('.') {
            let (name, number) = stable_name(name);
            generated |= number;
            if !id.is_empty() {
                id.push('.');
            }
            id.push_str(name);
        }
        // What the player types in a field changes, so it is no name.
        if generated && part.kind != PartKind::TextField && !part.text.is_empty() {
            id.push('|');
            id.push_str(&part.text);
        }
        let count = seen.entry(id.clone()).or_default();
        *count += 1;
        if *count > 1 {
            id.push_str(&format!("~{count}"));
        }
        part.id = id;
    }
}

/// The words on a part in reading order, or the label that stands beside it.
fn text_for(path: &str, rect: &PartRect, list: Option<usize>, words: &[Words]) -> String {
    let parent = split_path(path).0;
    let mut on: Vec<&Words> = words
        .iter()
        .filter(|w| w.list == list && rect.contains(w.rect.center()))
        .collect();
    // A list that drops down over the window has the window's texts below it.
    // The part's own texts share its parent, so they win over the others.
    let below_parent = format!("{parent}.");
    let own = |w: &Words| w.parent == parent || w.parent.starts_with(&below_parent);
    if on.iter().any(|w| own(w)) {
        on.retain(|w| own(w));
    }
    if !on.is_empty() {
        on.sort_by(|a, b| a.rect.center().1.total_cmp(&b.rect.center().1));
        // Texts whose middles are this close stand on one line.
        let mut line = (0, on[0].rect.center().1);
        let mut placed: Vec<(usize, &Words)> = Vec::with_capacity(on.len());
        for words in on {
            let y = words.rect.center().1;
            if y - line.1 > 4.0 {
                line = (line.0 + 1, y);
            }
            placed.push((line.0, words));
        }
        placed.sort_by(|(m, a), (n, b)| m.cmp(n).then(a.rect.x.total_cmp(&b.rect.x)));
        let texts: Vec<&str> = placed
            .iter()
            .map(|(_, w)| w.text.as_str())
            .filter(|t| !t.is_empty())
            .collect();
        return texts.join(" ");
    }
    // A check box has its label beside its box, in the same clip.
    let gap = |w: &Words| {
        (w.rect.x - rect.right())
            .max(rect.x - w.rect.right())
            .max(0.0)
    };
    words
        .iter()
        .filter(|w| {
            let y = w.rect.center().1;
            w.parent == parent
                && !w.editable
                && y >= rect.y
                && y <= rect.bottom()
                && gap(w) <= rect.height * 1.5
        })
        .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        .map(|w| w.text.clone())
        .unwrap_or_default()
}

/// The names of the knob of a scroll bar, and of its other pieces.
const SCROLL_KNOBS: &[&str] = &["m_slider", "mc_slider", "thumb"];
const SCROLL_PIECES: &[&str] = &[
    "m_background",
    "mc_background",
    "track",
    "upArrow",
    "downArrow",
    "mc_upArrow",
    "mc_downArrow",
];

/// Makes one part of the pieces of each scroll bar. A bar that shows no knob
/// has nothing to scroll and goes away.
fn merge_scroll_bars(parts: &mut Vec<FlashPart>) {
    let is_bar = |parent: &str| split_path(parent).1.to_ascii_lowercase().contains("scroll");
    let piece_of = |part: &FlashPart, parent: &str| {
        let (p, name) = split_path(&part.path);
        p == parent && (SCROLL_KNOBS.contains(&name) || SCROLL_PIECES.contains(&name))
    };
    let mut parents: Vec<String> = Vec::new();
    for part in parts.iter() {
        let (parent, name) = split_path(&part.path);
        let has_track = || {
            parts
                .iter()
                .any(|p| split_path(&p.path) == (parent, "track"))
        };
        let named = SCROLL_KNOBS.contains(&name) || SCROLL_PIECES.contains(&name);
        if named
            && (is_bar(parent) || (name == "thumb" && has_track()))
            && !parents.iter().any(|p| p == parent)
        {
            parents.push(parent.to_string());
        }
    }
    for parent in parents {
        let pieces: Vec<FlashPart> = parts
            .iter()
            .filter(|p| piece_of(p, &parent))
            .cloned()
            .collect();
        let first = parts.iter().position(|p| piece_of(p, &parent));
        parts.retain(|p| !piece_of(p, &parent));
        let knob = pieces
            .iter()
            .find(|p| SCROLL_KNOBS.contains(&split_path(&p.path).1));
        let (Some(first), Some(knob)) = (first, knob) else {
            continue;
        };
        let join = |rect: fn(&FlashPart) -> PartRect| {
            pieces
                .iter()
                .map(rect)
                .filter(|r| !r.is_empty())
                .reduce(|a, b| a.union(&b))
                .unwrap_or_default()
        };
        let bar = FlashPart {
            path: parent,
            kind: PartKind::ScrollBar,
            text: String::new(),
            rect: join(|p| p.rect),
            visible: join(|p| p.visible),
            ..knob.clone()
        };
        parts.insert(first, bar);
    }
}

/// Drops the parts that are only there for the look: backdrops that hold
/// other parts, and clips that only wrap a part of the same size.
fn drop_backdrops(parts: &mut Vec<FlashPart>) {
    let keep: Vec<bool> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let mut holds = 0;
            for above in &parts[i + 1..] {
                // A row that is scrolled away lies over whatever is beside its
                // list, but nobody sees it there.
                let scrolled_away = above.view == PartView::Hidden && above.list != part.list;
                if scrolled_away || !part.rect.contains(above.rect.center()) {
                    continue;
                }
                // The slot's own background, or a wrapper.
                let kin = split_path(&above.path).0 == split_path(&part.path).0
                    || above.path.starts_with(&format!("{}.", part.path))
                    || part.path.starts_with(&format!("{}.", above.path));
                let most_of_it = above.rect.and(&part.rect).area() >= part.rect.area() * 0.6;
                let same = (above.rect.x - part.rect.x).abs() <= 2.0
                    && (above.rect.y - part.rect.y).abs() <= 2.0
                    && (above.rect.right() - part.rect.right()).abs() <= 2.0
                    && (above.rect.bottom() - part.rect.bottom()).abs() <= 2.0;
                if same || (kin && most_of_it) {
                    return false;
                }
                holds += 1;
            }
            if part.kind != PartKind::Button {
                return true;
            }
            let name = split_path(&part.path).1.to_ascii_lowercase();
            let by_name = ["background", "backdrop", "drag"]
                .iter()
                .any(|word| name.contains(word));
            holds < if by_name { 1 } else { 2 }
        })
        .collect();
    let mut keep = keep.into_iter();
    parts.retain(|_| keep.next().unwrap_or(true));
}

/// Gives each scroll bar its list, and drops the masks that only cut a
/// picture.
fn settle_lists(parts: &mut [FlashPart], lists: &mut Vec<FlashList>) {
    for bar in parts.iter_mut().filter(|p| p.kind == PartKind::ScrollBar) {
        let gap = |list: &FlashList| {
            (list.view.x - bar.rect.right())
                .max(bar.rect.x - list.view.right())
                .max(0.0)
        };
        let nearest = lists
            .iter()
            .enumerate()
            .filter(|(_, list)| {
                let shared =
                    bar.rect.bottom().min(list.view.bottom()) - bar.rect.y.max(list.view.y);
                list.scroll_bar.is_none()
                    && shared >= bar.rect.height.min(list.view.height) * 0.5
                    && gap(list) <= 60.0
            })
            .min_by(|(_, a), (_, b)| gap(a).total_cmp(&gap(b)))
            .map(|(i, _)| i);
        bar.list = nearest;
        if let Some(i) = nearest {
            lists[i].scroll_bar = Some(bar.rect);
        }
    }
    let mut new_place = vec![None; lists.len()];
    let mut kept = Vec::new();
    for (i, list) in lists.drain(..).enumerate() {
        let rows = parts.iter().filter(|p| p.list == Some(i)).count();
        if list.scroll_bar.is_some() || rows >= 2 {
            new_place[i] = Some(kept.len());
            kept.push(list);
        }
    }
    *lists = kept;
    for part in parts {
        part.list = part.list.and_then(|i| new_place[i]);
        // A plain button that fills the width of its list is one of its rows.
        if part.kind == PartKind::Button
            && let Some(i) = part.list
            && part.rect.width >= lists[i].view.width * 0.7
            && part.rect.height <= lists[i].view.height * 0.5
        {
            part.kind = PartKind::ListRow;
        }
    }
}

/// Says which ways a masked list can still scroll.
fn note_directions(list: &mut FlashList) {
    list.can_scroll_up = list.content.y < list.view.y - 1.0;
    list.can_scroll_down = list.content.bottom() > list.view.bottom() + 1.0;
    list.can_scroll_left = list.content.x < list.view.x - 1.0;
    list.can_scroll_right = list.content.right() > list.view.right() + 1.0;
}

/// The scrolling list of an owner that makes only the rows it shows.
fn owned_list(owner: &RowOwner, view: PartRect) -> Option<FlashList> {
    if owner.shown < 1.0 || owner.total <= owner.shown {
        return None;
    }
    let row = view.height / owner.shown;
    Some(FlashList {
        path: owner.path.clone(),
        view,
        content: PartRect::new(
            view.x,
            view.y - row * owner.position,
            view.width,
            row * owner.total,
        ),
        scroll_bar: None,
        can_scroll_up: owner.position > 0.0,
        can_scroll_down: owner.position < owner.total - owner.shown,
        can_scroll_left: false,
        can_scroll_right: false,
    })
}

fn view_of(rect: &PartRect, visible: &PartRect) -> PartView {
    let share = visible.area() / rect.area().max(f64::MIN_POSITIVE);
    if visible.width < 1.0 || visible.height < 1.0 || share < 0.05 {
        PartView::Hidden
    } else if share < 0.98 {
        PartView::Partly
    } else {
        PartView::Full
    }
}

/// Lists the parts of the window at `window.path`.
fn list_parts<'gc>(ctx: &mut UpdateContext<'gc>, window: &OpenWindow) -> Option<FlashParts> {
    let (clip, _) = clip_at(ctx, &window.path)?;
    let pulldowns = (window.kind != OpenKind::ContextMenu)
        .then(|| clip_at(ctx, PULLDOWN_LAYER))
        .flatten()
        .map(|(layer, _)| layer.as_ptr());
    let (width, height) = ctx.stage.stage_size();
    let stage = PartRect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut walk = Walk {
        window: clip.as_ptr(),
        pulldowns,
        found: Vec::new(),
        words: Vec::new(),
        lists: Vec::new(),
        list_of_mask: HashMap::new(),
        clips: 0,
        limit_reached: false,
    };
    let start = At {
        space: stage,
        list: None,
        alpha: 1.0,
        inside: false,
        texts_only: false,
    };
    let root = ctx.stage.into();
    walk.visit(ctx, root, start, 0);
    let mut lists = std::mem::take(&mut walk.lists);
    lists.iter_mut().for_each(note_directions);

    let mut owned: HashMap<String, Option<usize>> = HashMap::new();
    let mut parts = Vec::new();
    for i in 0..walk.found.len() {
        let found = &walk.found[i];
        if !found.inside || found.role == Role::Blocker {
            continue;
        }
        if found.rect.width < 2.0 || found.rect.height < 2.0 {
            continue;
        }
        let script = read_script(&found.path, |path, name| get_avm1_path(ctx, path, name));
        if script.decoration {
            continue;
        }
        let mut list = found.list;
        if let Some(owner) = &script.owner {
            let place = *owned.entry(owner.path.clone()).or_insert_with(|| {
                let (clip, _) = clip_at(ctx, &owner.path)?;
                let view = shown_bounds(clip, stage, 0)?;
                lists.push(owned_list(owner, view)?);
                Some(lists.len() - 1)
            });
            list = place.or(list);
        }
        // A text box of the movie's own kit takes the press itself and hands
        // the typing to the field inside it.
        let holds_field = walk.words.iter().any(|w| {
            w.editable
                && found.rect.contains(w.rect.center())
                && w.rect.and(&found.rect).area() >= found.rect.area() * 0.4
        });
        let kind = if found.role == Role::Field || holds_field {
            PartKind::TextField
        } else {
            script
                .kind
                .or_else(|| kind_by_name(&found.path))
                .unwrap_or(PartKind::Button)
        };
        let (click, covered) = walk.click_point(ctx, i);
        parts.push(FlashPart {
            id: String::new(),
            path: found.path.clone(),
            kind,
            text: text_for(&found.path, &found.rect, found.list, &walk.words),
            hint: script.hint,
            rect: found.rect,
            visible: found.visible,
            click,
            enabled: !script.disabled,
            view: view_of(&found.rect, &found.visible),
            covered,
            list,
        });
    }
    merge_scroll_bars(&mut parts);
    drop_backdrops(&mut parts);
    settle_lists(&mut parts, &mut lists);
    name_parts(&mut parts);
    Some(FlashParts {
        window: Some(window.clone()),
        rect: shown_bounds(clip, stage, 0).unwrap_or_default(),
        parts,
        lists,
        limit_reached: walk.limit_reached,
        ..FlashParts::default()
    })
}

/// How far below the root the clips outside the window are looked at for a
/// change. A new window or popup shows up within these levels.
const OUTSIDE_LEVELS: usize = 3;

/// Folds what a player can see change of `d` into `hash`. The walk outside
/// the window stops at the window, which is folded in by itself.
fn mark<'gc>(
    d: DisplayObject<'gc>,
    window: *const DisplayObjectPtr,
    pulldowns: Option<*const DisplayObjectPtr>,
    (mut inside, level): (bool, usize),
    clips: &mut usize,
    hash: &mut DefaultHasher,
) {
    if *clips >= MOST_CLIPS || level > MOST_LEVELS || (!inside && d.as_ptr() == window) {
        return;
    }
    inside |= Some(d.as_ptr()) == pulldowns;
    *clips += 1;
    d.as_ptr().hash(hash);
    let seen = !unseen(d);
    seen.hash(hash);
    if !seen {
        return;
    }
    let m = d.base().matrix();
    for v in [m.a, m.b, m.c, m.d] {
        v.to_bits().hash(hash);
    }
    (m.tx.get(), m.ty.get(), d.depth()).hash(hash);
    if inside {
        d.alpha().to_bits().hash(hash);
        if let Some(r) = d.scroll_rect() {
            (r.x_min.get(), r.y_min.get()).hash(hash);
        }
        if let Some(text) = d.as_edit_text() {
            text.text().to_string().hash(hash);
        }
        // A playing clip is an animation, which moves no part by itself.
        if let Some(clip) = d.as_movie_clip()
            && !clip.playing()
        {
            clip.current_frame().hash(hash);
        }
    }
    if (inside || level < OUTSIDE_LEVELS)
        && let Some(children) = d.as_container()
    {
        for child in children.iter_render_list() {
            mark(child, window, pulldowns, (inside, level + 1), clips, hash);
        }
    }
}

impl FlashHud {
    /// Lists the parts of `target` that a gamepad can focus. `open` is what
    /// [`FlashHud::open_windows`] says. The generation is left at zero; the
    /// HUD thread counts it.
    pub fn focus_parts(&mut self, target: &PartsTarget, open: &[OpenWindow]) -> FlashParts {
        let scale_factor = self.scale_factor;
        let window = self.parts_window(target, open);
        let listed = window.and_then(|window| {
            let mut player = self.player.lock().ok()?;
            player.mutate_with_update_context(|ctx| list_parts(ctx, &window))
        });
        FlashParts {
            target: Some(target.clone()),
            scale_factor,
            ..listed.unwrap_or_default()
        }
    }

    /// A number that changes when the parts of `target` may have changed. It
    /// is much cheaper than listing them.
    pub(crate) fn parts_mark(&mut self, target: &PartsTarget, open: &[OpenWindow]) -> u64 {
        let mut hash = DefaultHasher::new();
        self.scale_factor.to_bits().hash(&mut hash);
        let window = self.parts_window(target, open);
        window.hash(&mut hash);
        if let Some(window) = window
            && let Ok(mut player) = self.player.lock()
        {
            player.mutate_with_update_context(|ctx| {
                ctx.stage.stage_size().hash(&mut hash);
                let Some((clip, _)) = clip_at(ctx, &window.path) else {
                    return;
                };
                let layer = clip_at(ctx, PULLDOWN_LAYER).map(|(layer, _)| layer.as_ptr());
                // A parent that moves takes the window along.
                let m = clip.local_to_global_matrix();
                (m.a.to_bits(), m.d.to_bits(), m.tx.get(), m.ty.get()).hash(&mut hash);
                let mut clips = 0;
                mark(clip, clip.as_ptr(), layer, (true, 0), &mut clips, &mut hash);
                if let Some(root) = ctx.stage.root_clip() {
                    mark(
                        root,
                        clip.as_ptr(),
                        layer,
                        (false, 0),
                        &mut clips,
                        &mut hash,
                    );
                }
            });
        }
        hash.finish()
    }

    fn parts_window(&self, target: &PartsTarget, open: &[OpenWindow]) -> Option<OpenWindow> {
        if self.stage() != Stage::Ready {
            return None;
        }
        let front_end = crate::front_end::chosen_root() != crate::HUD_ROOT;
        resolve(target, open, front_end)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
    use ruffle_core::external::{call_avm1_path, set_avm1_path};
    use ruffle_core::tag_utils::SwfMovieData;
    use ruffle_core::{Player, PlayerBuilder, StageAlign, StageScaleMode};

    use super::*;
    use crate::Value;

    fn part(path: &str, kind: PartKind, (x, y, w, h): (f64, f64, f64, f64)) -> FlashPart {
        let rect = PartRect::new(x, y, w, h);
        FlashPart {
            id: String::new(),
            path: path.to_string(),
            kind,
            text: String::new(),
            hint: String::new(),
            rect,
            visible: rect,
            click: rect.center(),
            enabled: true,
            view: PartView::Full,
            covered: false,
            list: None,
        }
    }

    fn paths(parts: &[FlashPart]) -> Vec<&str> {
        parts.iter().map(|p| p.path.as_str()).collect()
    }

    fn mail() -> OpenWindow {
        OpenWindow {
            id: "Mail".to_string(),
            kind: OpenKind::Window,
            path: "_level0.win".to_string(),
            clicked: true,
        }
    }

    // ---- A movie made by hand ----

    fn movie() -> Arc<Mutex<Player>> {
        let bytes = crate::manifest_swf::build_widget_manifest_swf();
        let movie = SwfMovieData::from_data(&bytes, "file:///focus_parts.swf".into(), None, None)
            .expect("parse SWF");
        let executor = NullExecutor::new();
        let navigator =
            NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor).expect("base");
        PlayerBuilder::new()
            .with_navigator(navigator)
            .with_movie(movie)
            .with_viewport_dimensions(400, 300, 1.0)
            .with_scale_mode(StageScaleMode::NoScale, true)
            .with_align(StageAlign::TOP | StageAlign::LEFT, true)
            .build()
    }

    /// Adds a clip under `parent` and fills this rectangle in it.
    fn clip(
        ctx: &mut UpdateContext<'_>,
        parent: &str,
        name: &str,
        depth: i32,
        (x, y, w, h): (f64, f64, f64, f64),
    ) -> String {
        call_avm1_path(
            ctx,
            parent,
            "createEmptyMovieClip",
            vec![Value::String(name.into()), Value::Number(depth.into())],
        );
        let path = format!("{parent}.{name}");
        if w > 0.0 {
            call_avm1_path(ctx, &path, "beginFill", vec![Value::Number(255.0)]);
            for (method, x, y) in [
                ("moveTo", x, y),
                ("lineTo", x + w, y),
                ("lineTo", x + w, y + h),
                ("lineTo", x, y + h),
                ("lineTo", x, y),
            ] {
                call_avm1_path(ctx, &path, method, vec![x.into(), y.into()]);
            }
            call_avm1_path(ctx, &path, "endFill", Vec::new());
        }
        path
    }

    /// Makes a clip take clicks. Any value counts as a handler.
    fn takes_clicks(ctx: &mut UpdateContext<'_>, path: &str) {
        assert!(set_avm1_path(ctx, path, "onRelease", Value::Bool(true)));
    }

    #[test]
    fn the_walk_lists_what_a_click_reaches() {
        let player = movie();
        let mut player = player.lock().expect("player lock");
        player.mutate_with_update_context(|ctx| {
            clip(ctx, "_level0", "win", 10, (0.0, 0.0, 0.0, 0.0));
            clip(ctx, "_level0.win", "art", 1, (0.0, 0.0, 200.0, 200.0));
            let free = clip(ctx, "_level0.win", "mc_free", 2, (10.0, 10.0, 40.0, 20.0));
            let under = clip(ctx, "_level0.win", "mc_under", 3, (60.0, 10.0, 40.0, 20.0));
            let off = clip(ctx, "_level0.win", "mc_off", 4, (110.0, 10.0, 40.0, 20.0));
            let gone = clip(ctx, "_level0.win", "mc_gone", 5, (10.0, 50.0, 40.0, 20.0));
            // A clip outside the window that lies over one of its buttons.
            let above = clip(ctx, "_level0", "other", 20, (55.0, 5.0, 50.0, 30.0));
            for path in [&free, &under, &off, &gone, &above] {
                takes_clicks(ctx, path);
            }
            // A child of a button never gets a click of its own.
            let child = clip(ctx, &free, "child", 1, (12.0, 12.0, 10.0, 10.0));
            takes_clicks(ctx, &child);
            set_avm1_path(ctx, &off, "enabled", Value::Bool(false));
            set_avm1_path(ctx, &gone, "_visible", Value::Bool(false));

            let list = list_parts(ctx, &mail()).expect("the window is there");
            assert_eq!(paths(&list.parts), [&free, &under, &off]);
            assert!(list.parts[0].can_click());
            assert_eq!(list.parts[0].click, (30.0, 20.0));
            assert!(list.parts[1].covered && !list.parts[1].can_click());
            assert!(!list.parts[2].enabled && !list.parts[2].covered);
            assert_eq!(list.rect, PartRect::new(0.0, 0.0, 200.0, 200.0));
            assert!(!list.limit_reached && list.lists.is_empty());
        });
    }

    #[test]
    fn rows_below_a_mask_are_hidden_and_know_their_list() {
        let player = movie();
        let mut player = player.lock().expect("player lock");
        player.mutate_with_update_context(|ctx| {
            clip(ctx, "_level0", "win", 10, (0.0, 0.0, 0.0, 0.0));
            clip(ctx, "_level0.win", "rows", 1, (0.0, 0.0, 0.0, 0.0));
            clip(ctx, "_level0.win", "mask", 2, (0.0, 0.0, 100.0, 50.0));
            for i in 0..4 {
                let y = f64::from(i) * 20.0;
                let name = format!("mc_row{i}");
                let row = clip(ctx, "_level0.win.rows", &name, i, (0.0, y, 100.0, 18.0));
                takes_clicks(ctx, &row);
            }
            let masked = call_avm1_path(
                ctx,
                "_level0.win.rows",
                "setMask",
                vec![Value::String("_level0.win.mask".into())],
            );
            assert_eq!(masked, Some(Value::Bool(true)));

            let list = list_parts(ctx, &mail()).expect("the window is there");
            let views: Vec<_> = list.parts.iter().map(|p| p.view).collect();
            assert_eq!(
                views,
                [
                    PartView::Full,
                    PartView::Full,
                    PartView::Partly,
                    PartView::Hidden
                ]
            );
            assert!(list.parts.iter().all(|p| p.list == Some(0)));
            assert!(list.parts.iter().all(|p| p.kind == PartKind::ListRow));
            assert_eq!(list.lists.len(), 1);
            assert_eq!(list.lists[0].view, PartRect::new(0.0, 0.0, 100.0, 50.0));
            assert!(list.lists[0].can_scroll_down && !list.lists[0].can_scroll_up);
        });
    }

    #[test]
    fn a_window_that_is_not_there_gives_no_list() {
        let player = movie();
        let mut player = player.lock().expect("player lock");
        player.mutate_with_update_context(|ctx| assert!(list_parts(ctx, &mail()).is_none()));
    }

    // ---- The rules on their own ----

    #[test]
    fn a_target_stands_for_the_topmost_match() {
        let window = |id: &str, kind, clicked| OpenWindow {
            id: id.to_string(),
            kind,
            path: String::new(),
            clicked,
        };
        let open = [
            window("Mail", OpenKind::Window, true),
            window("Quit", OpenKind::Dialog, true),
            window("ConversationTitleCardManager", OpenKind::Window, false),
        ];
        let id = |target, open: &[OpenWindow], front| resolve(&target, open, front).map(|w| w.id);
        assert_eq!(id(PartsTarget::Top, &open, false).as_deref(), Some("Quit"));
        let mail = PartsTarget::Window("Mail".to_string());
        assert_eq!(id(mail, &open, false).as_deref(), Some("Mail"));
        assert_eq!(id(PartsTarget::ContextMenu, &open, false), None);
        assert_eq!(id(PartsTarget::Top, &[], false), None);
        assert_eq!(id(PartsTarget::Top, &[], true).as_deref(), Some("Screen"));
    }

    #[test]
    fn script_values_are_read_from_their_text() {
        assert_eq!(number(Some("Number(3.5)")), Some(3.5));
        assert_eq!(string(Some(r#"String("a \"b\"\n")"#)).unwrap(), "a \"b\"\n");
        assert_eq!(string(Some(r#"String("\u{e9}t")"#)).unwrap(), "\u{e9}t");
        assert_eq!(string(Some("Undefined")), None);
        assert_eq!(
            clip_path(Some(r#"movieclip ref -> resolves (Some("_level0.a"))"#)).unwrap(),
            "_level0.a"
        );
        assert!(!defined(None) && !defined(Some("Null")) && defined(Some("Bool(false)")));
    }

    /// Reads a script from (path, name, value) lines.
    fn script(path: &str, values: &[(&str, &str, &str)]) -> Script {
        read_script(path, |at, name| {
            values
                .iter()
                .find(|(p, n, _)| *p == at && *n == name)
                .map(|(_, _, value)| (*value).to_string())
        })
    }

    #[test]
    fn a_component_says_what_its_hotspot_is() {
        let hotspot = "_level0.w.b.m_hotspot";
        let component = "_level0.w.b.m_hotspot.onRelease.target";
        let bound = ("_level0.w.b.m_hotspot.onRelease", "target", "Object(1)");
        let off = script(
            hotspot,
            &[
                bound,
                (component, "m_isDisabled", "Bool(true)"),
                (component, "m_toolTipText", "String(\"Repair\")"),
            ],
        );
        assert!(off.disabled && !off.decoration && off.kind.is_none());
        assert_eq!(off.hint, "Repair");
        let tab = script(hotspot, &[bound, (component, "m_tabStyle", "Number(1.0)")]);
        assert_eq!(tab.kind, Some(PartKind::Tab));
        let drag = script(
            hotspot,
            &[
                bound,
                (component, "m_windowDragEnabled", "Bool(true)"),
                (
                    component,
                    "m_dragAreaMC",
                    "movieclip ref -> resolves (Some(\"_level0.w.b.m_hotspot\"))",
                ),
            ],
        );
        assert!(drag.decoration);
        assert_eq!(script(hotspot, &[]), Script::default());
    }

    #[test]
    fn a_row_that_takes_the_click_on_a_child_is_still_a_row() {
        let owner = "movieclip ref -> resolves (Some(\"_level0.w.list\"))";
        let row = script(
            "_level0.w.list.renderer2.ir",
            &[
                ("_level0.w.list.renderer2", "owner", owner),
                ("_level0.w.list", "_scrollPosition", "Number(0.0)"),
                ("_level0.w.list", "totalRenderers", "Number(8.0)"),
                ("_level0.w.list._dataProvider", "length", "Number(12.0)"),
            ],
        );
        assert_eq!(row.kind, Some(PartKind::ListRow));
        assert_eq!(row.owner.map(|o| o.path).as_deref(), Some("_level0.w.list"));
    }

    #[test]
    fn a_list_that_makes_its_rows_reports_its_scroll_state() {
        let owner = "movieclip ref -> resolves (Some(\"_level0.w.list\"))";
        let row = script(
            "_level0.w.list.renderer2",
            &[
                ("_level0.w.list.renderer2", "owner", owner),
                ("_level0.w.list", "_scrollPosition", "Number(5.0)"),
                ("_level0.w.list", "totalRenderers", "Number(10.0)"),
                ("_level0.w.list._dataProvider", "length", "Number(15.0)"),
            ],
        );
        assert_eq!(row.kind, Some(PartKind::ListRow));
        let owner = row.owner.expect("the row has an owner");
        let list = owned_list(&owner, PartRect::new(0.0, 100.0, 80.0, 200.0)).unwrap();
        assert!(list.can_scroll_up && !list.can_scroll_down);
        assert_eq!(list.content, PartRect::new(0.0, 0.0, 80.0, 300.0));
        let short = RowOwner {
            total: 8.0,
            ..owner
        };
        assert!(owned_list(&short, PartRect::new(0.0, 0.0, 80.0, 200.0)).is_none());
    }

    #[test]
    fn ids_outlive_the_running_numbers_of_the_movie() {
        let mut before = vec![
            part(
                "_level0.w.Row812.mc_button0",
                PartKind::Button,
                (0.0, 0.0, 9.0, 9.0),
            ),
            part(
                "_level0.w.Row813.mc_button0",
                PartKind::Button,
                (0.0, 9.0, 9.0, 9.0),
            ),
        ];
        before[0].text = "Accept".to_string();
        before[1].text = "Decline".to_string();
        let mut after = before.clone();
        after[0].path = "_level0.w.Row990.mc_button0".to_string();
        after[1].path = "_level0.w.Row991.mc_button0".to_string();
        name_parts(&mut before);
        name_parts(&mut after);
        assert_eq!(before[0].id, "_level0.w.Row.mc_button0|Accept");
        assert_eq!(before[0].id, after[0].id);
        assert_eq!(before[1].id, after[1].id);

        let mut twins = vec![before[0].clone(), before[0].clone()];
        name_parts(&mut twins);
        assert_ne!(twins[0].id, twins[1].id);
        assert_eq!(stable_name("mc_button1"), ("mc_button1", false));
        assert_eq!(stable_name("instance42"), ("instance", true));
    }

    #[test]
    fn a_scroll_bar_is_one_part_and_finds_its_list() {
        let mut parts = vec![
            part(
                "_level0.w.mc_scrollbar.m_background",
                PartKind::Button,
                (105.0, 0.0, 10.0, 100.0),
            ),
            part(
                "_level0.w.mc_scrollbar.m_slider",
                PartKind::Button,
                (105.0, 0.0, 10.0, 30.0),
            ),
            part(
                "_level0.w.idle_scrollbar.m_background",
                PartKind::Button,
                (300.0, 0.0, 10.0, 90.0),
            ),
        ];
        merge_scroll_bars(&mut parts);
        assert_eq!(paths(&parts), ["_level0.w.mc_scrollbar"]);
        assert_eq!(parts[0].kind, PartKind::ScrollBar);
        assert_eq!(parts[0].rect, PartRect::new(105.0, 0.0, 10.0, 100.0));
        assert_eq!(parts[0].click, (110.0, 15.0));

        let list = |x| FlashList {
            path: String::new(),
            view: PartRect::new(x, 0.0, 100.0, 100.0),
            content: PartRect::new(x, 0.0, 100.0, 300.0),
            scroll_bar: None,
            can_scroll_up: false,
            can_scroll_down: true,
            can_scroll_left: false,
            can_scroll_right: false,
        };
        // The first list is far away and holds nothing, so it goes.
        let mut lists = vec![list(500.0), list(0.0)];
        settle_lists(&mut parts, &mut lists);
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].view.x, 0.0);
        assert_eq!(parts[0].list, Some(0));
        assert_eq!(lists[0].scroll_bar, Some(parts[0].rect));
    }

    #[test]
    fn backdrops_and_wrappers_are_dropped() {
        let button = PartKind::Button;
        let mut parts = vec![
            part("_level0.w.back", button, (0.0, 0.0, 200.0, 200.0)),
            part("_level0.w.wrap", button, (10.0, 10.0, 40.0, 20.0)),
            part("_level0.w.wrap.inner", button, (10.0, 10.0, 40.0, 20.0)),
            part(
                "_level0.w.row",
                PartKind::ListRow,
                (0.0, 100.0, 200.0, 20.0),
            ),
            part("_level0.w.row.expand", button, (5.0, 102.0, 10.0, 10.0)),
        ];
        drop_backdrops(&mut parts);
        assert_eq!(
            paths(&parts),
            [
                "_level0.w.wrap.inner",
                "_level0.w.row",
                "_level0.w.row.expand"
            ]
        );
    }

    #[test]
    fn a_row_scrolled_over_a_button_does_not_make_it_a_backdrop() {
        let mut parts = vec![part(
            "_level0.w.ok",
            PartKind::Button,
            (0.0, 100.0, 80.0, 40.0),
        )];
        for y in [105.0, 120.0] {
            let mut row = part("_level0.w.l.row", PartKind::ListRow, (0.0, y, 80.0, 12.0));
            row.view = PartView::Hidden;
            row.list = Some(0);
            parts.push(row);
        }
        drop_backdrops(&mut parts);
        assert_eq!(parts.len(), 3);
    }

    #[test]
    fn a_part_reads_its_own_words_or_the_label_beside_it() {
        let words = |text: &str, parent: &str, (x, y, w, h): (f64, f64, f64, f64)| Words {
            text: text.to_string(),
            rect: PartRect::new(x, y, w, h),
            parent: parent.to_string(),
            list: None,
            editable: false,
        };
        let all = [
            words("price", "_level0.w.row", (60.0, 0.0, 20.0, 10.0)),
            words("Name", "_level0.w.row", (0.0, 0.0, 40.0, 10.0)),
            words("Below", "_level0.x", (0.0, 0.0, 40.0, 10.0)),
            words("Show helmet", "_level0.w.check", (15.0, 50.0, 60.0, 10.0)),
        ];
        let row = PartRect::new(0.0, 0.0, 100.0, 12.0);
        assert_eq!(
            text_for("_level0.w.row.mc_hotspot", &row, None, &all),
            "Name price"
        );
        let check = PartRect::new(0.0, 50.0, 10.0, 10.0);
        assert_eq!(
            text_for("_level0.w.check.box", &check, None, &all),
            "Show helmet"
        );
        assert_eq!(text_for("_level0.w.other.box", &check, None, &all), "");
    }

    #[test]
    fn a_part_is_followed_by_id_and_then_by_place() {
        let button = PartKind::Button;
        let mut old = vec![part("_level0.w.mc_a", button, (0.0, 0.0, 10.0, 10.0))];
        name_parts(&mut old);
        let mut parts = vec![
            part("_level0.w.mc_b", button, (90.0, 0.0, 10.0, 10.0)),
            part("_level0.w.mc_c", button, (20.0, 0.0, 10.0, 10.0)),
            part("_level0.w.mc_t", PartKind::Tab, (0.0, 0.0, 10.0, 10.0)),
        ];
        name_parts(&mut parts);
        let mut list = FlashParts {
            parts,
            ..FlashParts::default()
        };
        assert_eq!(list.follow(&old[0]).unwrap().path, "_level0.w.mc_c");
        list.parts[0].id = old[0].id.clone();
        assert_eq!(list.follow(&old[0]).unwrap().path, "_level0.w.mc_b");
    }

    #[test]
    fn a_click_goes_to_the_mouse_in_physical_pixels() {
        let list = FlashParts {
            scale_factor: 1.5,
            ..FlashParts::default()
        };
        assert_eq!(list.to_physical((100.0, 40.0)), (150.0, 60.0));
    }
}
