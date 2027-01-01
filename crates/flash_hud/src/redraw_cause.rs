//! Names the display objects that make a movie redraw its picture.
//!
//! This is a diagnostic. It runs all the time with
//! `OPENHERO_HUD_REDRAW_CAUSE=1`. Without it, it runs for one log line now and
//! then while the redraws are costly (see [`RedrawCause::look_into`]), because
//! it has to visit every visible object of the movie. It then checks
//! one redraw about twice a second. A check has two halves. After one redraw
//! it notes the state of every visible object. After the very next redraw it
//! looks at the same objects again. Nothing was drawn in between, so an object
//! whose state differs is what the second redraw was for.
//!
//! A redraw can cover up to four separate rectangles. Only changes that touch one
//! of them count, and each rectangle is explained on its own.
//!
//! When no object is seen to differ, the check falls back to the rectangles
//! that were redrawn and names the objects that fit them. The log line says when
//! a name was only guessed that way.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use ruffle_core::Player;
use ruffle_core::context::UpdateContext;
use ruffle_core::display_object::{
    BoundsMode, DisplayObject, TDisplayObject as _, TDisplayObjectContainer as _,
};
use ruffle_core::swf::{ColorTransform, Rectangle, Twips};
use ruffle_render::blend::ExtendedBlendMode;
use ruffle_render::matrix::Matrix;
use ruffle_render_wgpu::backend::DrawnFrame;

/// A rectangle in physical pixels, as its left, top, right and bottom edges.
type Rect = [f32; 4];

/// The renderer grows the rectangle of a changed object by this many pixels.
const PAD: f32 = 4.0;
/// It grows the rectangle by this many pixels inside blends and masks.
const WIDE_PAD: f32 = 24.0;
/// How far an edge may be from where it is expected. Rounding, and letters
/// that reach a little outside their text field, account for it.
const SLACK: f32 = 3.0;

fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn joined(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    }
}

fn intersects(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

/// Whether `outer`, grown by the widest padding, covers all of `inner`.
fn covers(outer: Rect, inner: Rect) -> bool {
    let grow = WIDE_PAD + SLACK;
    outer[0] - grow <= inner[0]
        && outer[1] - grow <= inner[1]
        && outer[2] + grow >= inner[2]
        && outer[3] + grow >= inner[3]
}

fn area(rect: Rect) -> f32 {
    (rect[2] - rect[0]).max(0.0) * (rect[3] - rect[1]).max(0.0)
}

/// The part of `rect` that is on the screen.
fn on_screen(rect: Rect, screen: [f32; 2]) -> Rect {
    [
        rect[0].clamp(0.0, screen[0]),
        rect[1].clamp(0.0, screen[1]),
        rect[2].clamp(0.0, screen[0]),
        rect[3].clamp(0.0, screen[1]),
    ]
}

/// Which edges of `object` lie where the renderer's padding would put the
/// edges of `drawn`. An edge that was cut off at the screen's border fits too.
fn fitting_edges(object: Rect, drawn: Rect, screen: [f32; 2]) -> [bool; 4] {
    let fits = |pad: f32, edge: usize| {
        let grown = on_screen(
            [
                object[0] - pad,
                object[1] - pad,
                object[2] + pad,
                object[3] + pad,
            ],
            screen,
        );
        (grown[edge] - drawn[edge]).abs() <= SLACK
    };
    std::array::from_fn(|edge| fits(PAD, edge) || fits(WIDE_PAD, edge))
}

/// Everything about one object that decides how it is drawn and that can be
/// read cheaply. Its children are not part of it.
#[derive(Clone, Debug, PartialEq)]
struct State {
    matrix: Matrix,
    colour: ColorTransform,
    /// The frame a movie clip shows.
    frame: u16,
    /// How far a morph shape has changed into its second shape.
    ratio: u16,
    /// A hash of a text field's text and of how far it is scrolled.
    text: u64,
    /// The address of the shape the renderer made from what scripts drew.
    drawing: Option<usize>,
    blend: ExtendedBlendMode,
    scroll_rect: Option<Rectangle<Twips>>,
}

/// One visible object as a check saw it.
#[derive(Clone, Debug)]
struct Seen {
    /// The key of the parent, which is 0 for the stage.
    parent: usize,
    /// The number of its symbol. It tells a new object from an old one that
    /// lay at the same address.
    symbol: u16,
    /// Whether the timeline of its parent placed it and no script moved it.
    by_timeline: bool,
    state: State,
    /// What it covers together with its visible children, or `None` when it
    /// draws nothing.
    rect: Option<Rect>,
}

/// The visible objects by their addresses.
type Snapshot = HashMap<usize, Seen>;

/// What was seen to happen to an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum What {
    Moved,
    Recoloured,
    Text,
    Drawing,
    Morphed,
    Other,
    Appeared,
    ChildVanished,
    Timeline,
    /// Nothing was seen to happen. The object fits the redrawn rectangle.
    FitsRect,
    /// Nothing was seen to happen. The object lies at an edge of the rectangle.
    AtEdge,
}

impl What {
    /// The rest of a sentence that begins with the object.
    fn words(self) -> &'static str {
        match self {
            Self::Moved => "was moved, turned or resized",
            Self::Recoloured => "changed its colour or opacity",
            Self::Text => "changed its text or was scrolled",
            Self::Drawing => "had its shape drawn again by a script",
            Self::Morphed => "changed the form of its shape",
            Self::Other => "changed its blending or its visible window",
            Self::Appeared => "appeared",
            Self::ChildVanished => "lost or hid an object inside it",
            Self::Timeline => "moved to another frame of its timeline, which changed its picture",
            Self::FitsRect => "was guessed from its position, because it fits the redrawn area",
            Self::AtEdge => {
                "was guessed from its position, because it lies at an edge of the redrawn area"
            }
        }
    }
}

/// An object that changed, by its key, and the area this concerns.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Change {
    key: usize,
    what: What,
    rect: Rect,
}

/// What differs between two objects' states. The frame of a movie clip is left
/// out, because a new frame often draws the same picture.
fn difference(old: &State, new: &State) -> Option<What> {
    if old.drawing != new.drawing {
        Some(What::Drawing)
    } else if old.text != new.text {
        Some(What::Text)
    } else if old.matrix != new.matrix {
        Some(What::Moved)
    } else if old.colour != new.colour {
        Some(What::Recoloured)
    } else if old.ratio != new.ratio {
        Some(What::Morphed)
    } else if old.blend != new.blend || old.scroll_rect != new.scroll_rect {
        Some(What::Other)
    } else {
        None
    }
}

/// The changes between two checks that touch `drawn`, the largest one first.
/// `drawn` holds the redrawn rectangles. Every change counts when the whole
/// picture was drawn (`None`).
///
/// A change that the timeline made is put down to the clip whose timeline it
/// is. Only the topmost object of a group that came or went is named.
fn changes(old: &Snapshot, new: &Snapshot, drawn: Option<&[Rect]>) -> Vec<Change> {
    let same = |a: &Seen, b: &Seen| a.parent == b.parent && a.symbol == b.symbol;
    let is_there = |snapshot: &Snapshot, key: usize| key == 0 || snapshot.contains_key(&key);
    let new_frame = |key: usize| match (old.get(&key), new.get(&key)) {
        (Some(a), Some(b)) => a.state.frame != b.state.frame,
        _ => false,
    };
    let mut found: HashMap<(usize, What), Rect> = HashMap::new();
    let mut add = |key: usize, what: What, rect: Option<Rect>| {
        let Some(rect) = rect else { return };
        if drawn.is_some_and(|drawn| !drawn.iter().any(|drawn| intersects(rect, *drawn))) {
            return;
        }
        found
            .entry((key, what))
            .and_modify(|all| *all = union(*all, rect))
            .or_insert(rect);
    };
    for (&key, now) in new {
        let before = old.get(&key).filter(|before| same(before, now));
        let (what, rect) = match before {
            Some(before) => match difference(&before.state, &now.state) {
                Some(what) => (what, joined(before.rect, now.rect)),
                None => continue,
            },
            None if is_there(old, now.parent) => (What::Appeared, now.rect),
            None => continue,
        };
        let timeline_can = matches!(
            what,
            What::Moved | What::Recoloured | What::Morphed | What::Appeared
        );
        if timeline_can && now.by_timeline && new_frame(now.parent) {
            add(now.parent, What::Timeline, rect);
        } else {
            add(key, what, rect);
        }
    }
    for (key, before) in old {
        if new.get(key).is_some_and(|now| same(before, now)) || !is_there(new, before.parent) {
            continue;
        }
        let what = if before.by_timeline && new_frame(before.parent) {
            What::Timeline
        } else {
            What::ChildVanished
        };
        add(before.parent, what, before.rect);
    }
    let mut changes: Vec<Change> = found
        .into_iter()
        .map(|((key, what), rect)| Change { key, what, rect })
        .collect();
    changes.sort_by(|a, b| {
        area(b.rect)
            .total_cmp(&area(a.rect))
            .then(a.what.cmp(&b.what))
            .then(a.key.cmp(&b.key))
    });
    changes
}

/// How well the changes that were seen account for the redrawn rectangle, from
/// the best to the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// One change reaches all of its edges.
    One,
    /// Only several changes together reach all of its edges.
    Several,
    /// The changes leave a part of it without a cause.
    Partly,
}

fn fit(changes: &[Change], drawn: Rect, screen: [f32; 2]) -> Fit {
    let mut all = None;
    for change in changes {
        let rect = on_screen(change.rect, screen);
        if covers(rect, drawn) {
            return Fit::One;
        }
        all = joined(all, Some(rect));
    }
    if all.is_some_and(|all| covers(all, drawn)) {
        Fit::Several
    } else {
        Fit::Partly
    }
}

/// The worst fit of all the redrawn rectangles. Each one is only compared with
/// the changes that touch it.
fn worst_fit(changes: &[Change], drawn: &[Rect], screen: [f32; 2]) -> Option<Fit> {
    drawn
        .iter()
        .map(|drawn| {
            let touching: Vec<Change> = changes
                .iter()
                .copied()
                .filter(|change| intersects(change.rect, *drawn))
                .collect();
            fit(&touching, *drawn, screen)
        })
        .max()
}

/// Guesses from positions alone. `objects` holds the depth, the key and the
/// area of each object. The answer is the deepest object that fits `drawn`.
/// When none does, it is the smallest object at each of its four edges.
fn guess(objects: &[(usize, usize, Rect)], drawn: Rect, screen: [f32; 2]) -> Vec<Change> {
    let fits: Vec<(usize, usize, Rect, [bool; 4])> = objects
        .iter()
        .filter(|(_, _, rect)| intersects(*rect, drawn) && covers(drawn, on_screen(*rect, screen)))
        .map(|&(depth, key, rect)| (depth, key, rect, fitting_edges(rect, drawn, screen)))
        .collect();
    if let Some(&(_, key, rect, _)) = fits
        .iter()
        .filter(|(.., edges)| edges.iter().all(|fits| *fits))
        .max_by_key(|(depth, ..)| *depth)
    {
        return vec![Change {
            key,
            what: What::FitsRect,
            rect,
        }];
    }
    let mut named: Vec<Change> = Vec::new();
    for edge in 0..4 {
        let smallest = fits
            .iter()
            .filter(|(.., edges)| edges[edge])
            .min_by(|a, b| area(a.2).total_cmp(&area(b.2)).then(b.0.cmp(&a.0)));
        if let Some(&(_, key, rect, _)) = smallest
            && named.iter().all(|change| change.key != key)
        {
            named.push(Change {
                key,
                what: What::AtEdge,
                rect,
            });
        }
    }
    named
}

/// How often one cause was seen, and the largest area it had in pixels.
#[derive(Clone, Copy, Debug)]
struct Tally {
    checks: u32,
    size: [f32; 2],
}

/// The causes found since the last log line.
#[derive(Debug, Default)]
struct Causes {
    checks: u32,
    /// How many of the checks met a redraw of the whole picture.
    full: u32,
    /// Checks in which no object was seen to change.
    unseen: u32,
    /// Checks in which only several changes together explain the rectangle.
    several: u32,
    /// Checks in which a part of the rectangle stayed without a cause.
    partly: u32,
    tallies: HashMap<(String, What), Tally>,
    /// The processor time the diagnostic itself took.
    took: Duration,
}

impl Causes {
    /// How many causes the log line names.
    const NAMED: usize = 3;

    /// Counts the named causes of one check. Two objects with the same name
    /// and the same change count once.
    fn add(&mut self, named: Vec<(String, What, Rect)>) {
        let mut once: HashMap<(String, What), Rect> = HashMap::new();
        for (name, what, rect) in named {
            once.entry((name, what))
                .and_modify(|all| {
                    if area(rect) > area(*all) {
                        *all = rect;
                    }
                })
                .or_insert(rect);
        }
        for (cause, rect) in once {
            let size = [rect[2] - rect[0], rect[3] - rect[1]];
            let tally = self
                .tallies
                .entry(cause)
                .or_insert(Tally { checks: 0, size });
            tally.checks += 1;
            if size[0] * size[1] > tally.size[0] * tally.size[1] {
                tally.size = size;
            }
        }
    }

    /// The causes, the most frequent one first and then the largest one.
    fn ranked(&self) -> Vec<(&str, What, Tally)> {
        let mut ranked: Vec<(&str, What, Tally)> = self
            .tallies
            .iter()
            .map(|((name, what), tally)| (name.as_str(), *what, *tally))
            .collect();
        ranked.sort_by(|a, b| {
            let area = |tally: &Tally| tally.size[0] * tally.size[1];
            b.2.checks
                .cmp(&a.2.checks)
                .then(area(&b.2).total_cmp(&area(&a.2)))
                .then(a.0.cmp(b.0))
                .then(a.1.cmp(&b.1))
        });
        ranked
    }

    fn report(&self, movie: &str) -> String {
        if self.checks == 0 {
            return format!(
                "No redraw of the {movie} was checked for its cause since the last report."
            );
        }
        let checks = self.checks;
        let mut line = format!(
            "The causes of {checks} redraws of the {movie} were checked. {} of them redrew the \
             whole picture.",
            self.full
        );
        let ranked = self.ranked();
        let places = ["most", "second most", "third most"];
        for (place, (name, what, tally)) in places.iter().take(Self::NAMED).zip(ranked.iter()) {
            line += &format!(
                " The {place} frequent cause is {name}. It covers {:.0} by {:.0} pixels. It {} in \
                 {} of the {checks} checks, which is {:.0}%.",
                tally.size[0],
                tally.size[1],
                what.words(),
                tally.checks,
                100.0 * f64::from(tally.checks) / f64::from(checks),
            );
        }
        let others = ranked.len().saturating_sub(Self::NAMED);
        if others > 0 {
            line += &format!(" {others} less frequent causes are not listed.");
        }
        if self.several > 0 {
            line += &format!(
                " In {} checks the redrawn rectangle joined several separate changes.",
                self.several
            );
        }
        if self.partly > 0 {
            line += &format!(
                " In {} checks the changes that were found explain only a part of the redrawn \
                 rectangle.",
                self.partly
            );
        }
        if self.unseen > 0 {
            line += &format!(
                " In {} checks no object was seen to change. The redrawn rectangle can then be \
                 one change that this check cannot see, or several separate ones joined together.",
                self.unseen
            );
        }
        line += &format!(
            " These checks took {:.1} ms of processor time in all.",
            self.took.as_secs_f64() * 1000.0
        );
        line
    }
}

/// Watches the redraws of one movie. It does nothing unless
/// `OPENHERO_HUD_REDRAW_CAUSE=1` was set when the movie was made, or the
/// redraws are so costly that their cause belongs in the log.
pub(crate) struct RedrawCause {
    enabled: bool,
    /// Whether it runs until the next log line.
    looking: bool,
    /// When it last ran for that reason.
    looked: Option<Instant>,
    /// The objects right after the redraw before this one, while a check runs.
    before: Option<Snapshot>,
    /// When the last check ended.
    checked: Option<Instant>,
    causes: Causes,
}

impl RedrawCause {
    /// The shortest time between the end of a check and the start of the next.
    const EVERY: Duration = Duration::from_millis(500);
    /// How many changes of one check are named, the largest ones first.
    const NAMED_PER_CHECK: usize = 12;
    /// The shortest time from one costly stretch that is looked into to the
    /// next.
    const LOOK_EVERY: Duration = Duration::from_secs(60);

    pub fn from_env() -> Self {
        Self {
            enabled: std::env::var("OPENHERO_HUD_REDRAW_CAUSE").is_ok_and(|v| v == "1"),
            looking: false,
            looked: None,
            before: None,
            checked: None,
            causes: Causes::default(),
        }
    }

    /// The redraws since the last log line were costly. The next line names what
    /// they are for, unless one did so lately.
    pub fn look_into(&mut self, now: Instant) {
        let lately = self
            .looked
            .is_some_and(|looked| now.duration_since(looked) < Self::LOOK_EVERY);
        if !self.enabled && !lately {
            self.looking = true;
            self.looked = Some(now);
        }
    }

    /// After each redraw, before anything else changes the movie. `screen` is
    /// the size of the picture in physical pixels.
    pub fn drawn(&mut self, player: &mut Player, frame: DrawnFrame, screen: [u32; 2]) {
        if !self.enabled && !self.looking {
            return;
        }
        let now = Instant::now();
        if let Some(before) = self.before.take() {
            self.check(player, &before, frame, screen.map(|side| side as f32));
            self.checked = Some(now);
        } else if self
            .checked
            .is_none_or(|checked| now.duration_since(checked) >= Self::EVERY)
        {
            self.before = Some(player.mutate_with_update_context(|context| look(context).0));
        } else {
            return;
        }
        self.causes.took += now.elapsed();
    }

    fn check(
        &mut self,
        player: &mut Player,
        before: &Snapshot,
        frame: DrawnFrame,
        screen: [f32; 2],
    ) {
        let drawn: Option<Vec<Rect>> = match frame {
            DrawnFrame::Full => None,
            DrawnFrame::Part(parts) => Some(
                parts
                    .as_slice()
                    .iter()
                    .map(|&[x, y, w, h]| [x, y, x + w, y + h].map(|edge| edge as f32))
                    .collect(),
            ),
        };
        let drawn = drawn.as_deref();
        let (seen, fit, named) = player.mutate_with_update_context(|context| {
            let (after, objects) = look(context);
            let mut found = changes(before, &after, drawn);
            let seen = !found.is_empty();
            let fit = drawn
                .filter(|_| seen)
                .and_then(|drawn| worst_fit(&found, drawn, screen));
            if let Some(drawn) = drawn
                && !seen
            {
                let areas: Vec<(usize, usize, Rect)> = objects
                    .iter()
                    .filter_map(|(depth, object)| {
                        let key = key(*object);
                        Some((*depth, key, after.get(&key)?.rect?))
                    })
                    .collect();
                for drawn in drawn {
                    for change in guess(&areas, *drawn, screen) {
                        if found.iter().all(|other| other.key != change.key) {
                            found.push(change);
                        }
                    }
                }
            }
            found.truncate(Self::NAMED_PER_CHECK);
            let named: Vec<(String, What, Rect)> = found
                .iter()
                .map(|change| {
                    let object = objects
                        .iter()
                        .find(|(_, object)| key(*object) == change.key)
                        .map(|(_, object)| *object);
                    let name =
                        object.map_or_else(|| "the stage itself".into(), |o| describe(context, o));
                    (name, change.what, change.rect)
                })
                .collect();
            (seen, fit, named)
        });
        self.causes.checks += 1;
        self.causes.full += u32::from(drawn.is_none());
        self.causes.unseen += u32::from(!seen);
        self.causes.several += u32::from(fit == Some(Fit::Several));
        self.causes.partly += u32::from(fit == Some(Fit::Partly));
        self.causes.add(named);
    }

    /// The log line for the time since the last one, after which counting
    /// starts over. It is `None` while the diagnostic is off.
    pub fn report(&mut self, movie: &str) -> Option<String> {
        let was_looking = std::mem::take(&mut self.looking);
        if !self.enabled {
            self.before = None;
        }
        (self.enabled || was_looking).then(|| std::mem::take(&mut self.causes).report(movie))
    }
}

fn key(object: DisplayObject<'_>) -> usize {
    object.as_ptr() as usize
}

/// The state of every visible object, and the objects with their depths in the
/// order they are drawn.
fn look<'gc>(context: &UpdateContext<'gc>) -> (Snapshot, Vec<(usize, DisplayObject<'gc>)>) {
    let mut snapshot = Snapshot::new();
    let mut objects = Vec::new();
    let view = context.stage.view_matrix();
    for level in context.stage.iter_render_list() {
        visit(level, 0, 0, view, false, &mut snapshot, &mut objects);
    }
    (snapshot, objects)
}

/// Notes `object` and everything visible inside it. `outer` leads from its
/// parent to physical pixels. The answer is the area they cover.
fn visit<'gc>(
    object: DisplayObject<'gc>,
    parent: usize,
    depth: usize,
    outer: Matrix,
    in_mask: bool,
    snapshot: &mut Snapshot,
    objects: &mut Vec<(usize, DisplayObject<'gc>)>,
) -> Option<Rect> {
    // A mask shapes the picture even when it is hidden, and so does everything
    // inside it.
    let in_mask = in_mask || object.clip_depth() > 0 || object.maskee().is_some();
    if !object.visible() && !in_mask {
        return None;
    }
    let state = state(object);
    let matrix = outer * state.matrix;
    let bounds = matrix * object.self_bounds(BoundsMode::Engine);
    let mut rect = bounds.is_valid().then(|| {
        [bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max].map(|edge| edge.to_pixels() as f32)
    });
    let key = key(object);
    objects.push((depth, object));
    if let Some(container) = object.as_container() {
        let inner = match state.scroll_rect {
            Some(scrolled) => matrix * Matrix::translate(-scrolled.x_min, -scrolled.y_min),
            None => matrix,
        };
        for child in container.iter_render_list() {
            let covered = visit(child, key, depth + 1, inner, in_mask, snapshot, objects);
            rect = joined(rect, covered);
        }
    }
    snapshot.insert(
        key,
        Seen {
            parent,
            symbol: object.id(),
            by_timeline: object.instantiated_by_timeline() && !object.transformed_by_script(),
            state,
            rect,
        },
    );
    rect
}

fn state(object: DisplayObject<'_>) -> State {
    let clip = object.as_movie_clip();
    let text = object.as_edit_text().map_or(0, |field| {
        let mut hasher = DefaultHasher::new();
        field.text().hash(&mut hasher);
        field.scroll().hash(&mut hasher);
        field.hscroll().to_bits().hash(&mut hasher);
        hasher.finish()
    });
    State {
        matrix: object.base().matrix(),
        colour: object.base().color_transform(),
        frame: clip.map_or(0, |clip| clip.current_frame()),
        ratio: object.ratio(),
        text,
        drawing: clip.and_then(|clip| clip.drawing().and_then(|drawn| drawn.shape_address())),
        blend: object.blend_mode(),
        scroll_rect: object.scroll_rect(),
    }
}

/// The path of `object` from the root, with the name of its symbol and the
/// file that holds the symbol when they are known.
fn describe<'gc>(context: &UpdateContext<'gc>, object: DisplayObject<'gc>) -> String {
    let kind = match object {
        DisplayObject::EditText(_) => "text field",
        DisplayObject::Text(_) | DisplayObject::TextLine(_) => "text",
        DisplayObject::Graphic(_) | DisplayObject::MorphShape(_) => "shape",
        DisplayObject::Bitmap(_) => "picture",
        DisplayObject::Avm1Button(_) | DisplayObject::Avm2Button(_) => "button",
        DisplayObject::Video(_) => "video",
        _ => "clip",
    };
    let has_name = object.name().is_some_and(|name| !name.is_empty());
    let mut text = match object.avm1_parent() {
        Some(parent) if !has_name => format!("a {kind} without a name in {}", parent.path()),
        _ => format!("the {kind} {}", object.path()),
    };
    let movie = object.movie();
    let id = object.id();
    let symbol = context
        .library
        .library_for_movie(movie)
        .and_then(|library| {
            library
                .export_characters()
                .iter()
                .find(|(_, exported)| **exported == id)
                .map(|(name, _)| name.to_string())
        });
    let url = movie.url();
    let file = url.rsplit('/').next().unwrap_or(url);
    match symbol {
        Some(symbol) => text += &format!(" (symbol {symbol} of {file})"),
        None if !file.is_empty() => text += &format!(" (symbol number {id} of {file})"),
        None => {}
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [f32; 2] = [1000.0, 500.0];

    fn seen(parent: usize, rect: Rect) -> Seen {
        Seen {
            parent,
            symbol: 7,
            by_timeline: false,
            state: State {
                matrix: Matrix::IDENTITY,
                colour: ColorTransform::default(),
                frame: 1,
                ratio: 0,
                text: 0,
                drawing: None,
                blend: ExtendedBlendMode::Normal,
                scroll_rect: None,
            },
            rect: Some(rect),
        }
    }

    /// A clip (1) with a bar (2) and a label (3) in it, and another clip (4).
    fn scene() -> Snapshot {
        HashMap::from([
            (1, seen(0, [100.0, 100.0, 200.0, 150.0])),
            (2, seen(1, [100.0, 100.0, 200.0, 120.0])),
            (3, seen(1, [100.0, 130.0, 160.0, 150.0])),
            (4, seen(0, [800.0, 400.0, 900.0, 450.0])),
        ])
    }

    fn found(old: &Snapshot, new: &Snapshot, drawn: Option<Rect>) -> Vec<(usize, What)> {
        changes(old, new, drawn.as_ref().map(std::slice::from_ref))
            .iter()
            .map(|change| (change.key, change.what))
            .collect()
    }

    #[test]
    fn only_the_object_that_changed_is_named() {
        let old = scene();
        assert!(changes(&old, &old, None).is_empty());
        let mut new = scene();
        new.get_mut(&3).unwrap().state.text = 5;
        new.get_mut(&4).unwrap().state.matrix = Matrix::scale(2.0, 1.0);
        assert_eq!(found(&old, &new, None), [(4, What::Moved), (3, What::Text)]);
        // The other change lies outside what was drawn.
        let drawn = Some([96.0, 126.0, 164.0, 154.0]);
        assert_eq!(found(&old, &new, drawn), [(3, What::Text)]);
    }

    #[test]
    fn costly_redraws_are_looked_into_once_a_minute() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut cause = RedrawCause {
            enabled: false,
            ..RedrawCause::from_env()
        };
        assert!(cause.report("The movie").is_none());
        cause.look_into(start);
        assert!(cause.report("The movie").is_some());
        assert!(cause.report("The movie").is_none(), "only for one line");
        for (seconds, looks) in [(15, false), (45, false), (61, true), (76, false)] {
            cause.look_into(after(seconds));
            assert_eq!(cause.report("The movie").is_some(), looks, "{seconds} s");
        }
    }

    #[test]
    fn a_new_frame_counts_only_when_it_changes_the_picture() {
        let old = scene();
        let mut new = scene();
        new.get_mut(&1).unwrap().state.frame = 2;
        assert!(changes(&old, &new, None).is_empty());
        let bar = new.get_mut(&2).unwrap();
        bar.state.matrix = Matrix::scale(2.0, 1.0);
        assert_eq!(found(&old, &new, None), [(2, What::Moved)], "by a script");
        new.get_mut(&2).unwrap().by_timeline = true;
        assert_eq!(found(&old, &new, None), [(1, What::Timeline)]);
    }

    #[test]
    fn only_the_top_of_a_group_that_comes_or_goes_is_named() {
        let whole = scene();
        let mut without = scene();
        without.retain(|key, _| *key == 4);
        assert_eq!(found(&without, &whole, None), [(1, What::Appeared)]);
        assert_eq!(found(&whole, &without, None), [(0, What::ChildVanished)]);
        // Another object at the same address is a new one.
        let mut other = scene();
        other.get_mut(&2).unwrap().symbol = 8;
        let mut both = found(&whole, &other, None);
        both.sort();
        assert_eq!(both, [(1, What::ChildVanished), (2, What::Appeared)]);
    }

    #[test]
    fn separate_changes_are_told_from_one() {
        let change = |rect| Change {
            key: 1,
            what: What::Moved,
            rect,
        };
        let left = change([100.0, 100.0, 200.0, 120.0]);
        let right = change([700.0, 100.0, 800.0, 120.0]);
        let drawn = [96.0, 96.0, 804.0, 124.0];
        assert_eq!(fit(&[left, right], drawn, SCREEN), Fit::Several);
        assert_eq!(fit(&[left], drawn, SCREEN), Fit::Partly);
        assert_eq!(
            fit(&[left, right], [96.0, 96.0, 204.0, 124.0], SCREEN),
            Fit::One
        );
    }

    #[test]
    fn each_redrawn_rectangle_is_explained_on_its_own() {
        let mut new = scene();
        new.get_mut(&2).unwrap().state.matrix = Matrix::scale(2.0, 1.0);
        new.get_mut(&3).unwrap().state.text = 5;
        new.get_mut(&4).unwrap().state.text = 5;
        let bar = [96.0, 96.0, 204.0, 124.0];
        let clip = [796.0, 396.0, 904.0, 454.0];
        let found = changes(&scene(), &new, Some(&[bar, clip]));
        let keys: Vec<usize> = found.iter().map(|change| change.key).collect();
        assert_eq!(keys, [4, 2], "the label lies in neither");
        assert_eq!(worst_fit(&found, &[bar, clip], SCREEN), Some(Fit::One));
        let whole = [96.0, 96.0, 904.0, 454.0];
        assert_eq!(worst_fit(&found, &[whole], SCREEN), Some(Fit::Several));
        assert_eq!(
            worst_fit(&found[..1], &[bar, clip], SCREEN),
            Some(Fit::Partly)
        );
    }

    #[test]
    fn a_guess_takes_the_deepest_object_that_fits() {
        let bar = [100.0, 100.0, 200.0, 120.0];
        let objects = [
            (0, 1, [0.0, 0.0, 1000.0, 500.0]),
            (1, 2, bar),
            (2, 3, bar),
            (3, 4, [140.0, 105.0, 150.0, 115.0]),
        ];
        for pad in [PAD, WIDE_PAD] {
            let drawn = [100.0 - pad, 100.0 - pad, 200.0 + pad, 120.0 + pad];
            let guessed = guess(&objects, drawn, SCREEN);
            assert_eq!(guessed.len(), 1);
            assert_eq!((guessed[0].key, guessed[0].what), (3, What::FitsRect));
        }
        // An object that reaches past the screen's border is cut off there.
        let objects = [(1, 5, [-50.0, 10.0, 60.0, 40.0])];
        let guessed = guess(&objects, [0.0, 6.0, 64.0, 44.0], SCREEN);
        assert_eq!(guessed[0].what, What::FitsRect);
    }

    #[test]
    fn a_guess_names_the_objects_at_the_edges_when_none_fits() {
        let objects = [
            (0, 1, [0.0, 0.0, 1000.0, 500.0]),
            (1, 2, [100.0, 100.0, 150.0, 120.0]),
            (1, 3, [700.0, 300.0, 800.0, 350.0]),
            (1, 4, [400.0, 200.0, 420.0, 220.0]),
        ];
        let guessed = guess(&objects, [96.0, 96.0, 804.0, 354.0], SCREEN);
        let named: Vec<_> = guessed.iter().map(|c| (c.key, c.what)).collect();
        assert_eq!(named, [(2, What::AtEdge), (3, What::AtEdge)]);
    }

    #[test]
    fn the_report_names_the_three_most_frequent_causes() {
        let mut causes = Causes::default();
        let rect = [0.0, 0.0, 40.0, 30.0];
        for check in 0..4 {
            causes.checks += 1;
            let mut named = vec![
                // The same cause twice in one check counts once.
                ("the clip _level0.glow".to_string(), What::Timeline, rect),
                ("the clip _level0.glow".to_string(), What::Timeline, rect),
            ];
            if check < 3 {
                named.push(("the clip _level0.bar".into(), What::Moved, rect));
            }
            if check < 2 {
                named.push(("the text field _level0.clock".into(), What::Text, rect));
            }
            if check < 1 {
                named.push(("the clip _level0.rare".into(), What::Moved, rect));
            }
            causes.add(named);
        }
        causes.several = 2;
        let line = causes.report("SWTOR HUD");
        for part in [
            "The causes of 4 redraws of the SWTOR HUD were checked. 0 of them",
            "The most frequent cause is the clip _level0.glow. It covers 40 by 30 pixels.",
            "in 4 of the 4 checks, which is 100%.",
            "The second most frequent cause is the clip _level0.bar.",
            "It was moved, turned or resized in 3 of the 4 checks, which is 75%.",
            "The third most frequent cause is the text field _level0.clock.",
            "1 less frequent causes are not listed.",
            "In 2 checks the redrawn rectangle joined several separate changes.",
        ] {
            assert!(line.contains(part), "{part} is missing from {line}");
        }
        assert!(!line.contains("_level0.rare"), "{line}");
        assert!(!line.contains("no object was seen"), "{line}");
        let empty = Causes::default().report("SWTOR HUD");
        assert!(empty.starts_with("No redraw of the SWTOR HUD"), "{empty}");
    }

    /// Runs the HUD of the installed game for 33 seconds without a window, at
    /// the size of a 4K screen, and prints the two log lines twice. It needs
    /// the game's files and a GPU. The game itself sends the HUD far more than
    /// this test does, so only what the HUD redraws by itself shows up here.
    #[test]
    #[ignore = "needs the installed game and takes over 33 seconds"]
    fn live_the_causes_of_the_idle_huds_redraws() {
        use crate::{FlashHud, Stage, Value};

        let root = tor_vfs::Install::find().expect("no SWTOR install found");
        let install = tor_vfs::Install::open(&root).expect("the install opens");
        let mut hud = FlashHud::new(install, 3840, 2160).expect("the HUD starts");
        hud.draw_quality.cause.enabled = true;
        let step = Duration::from_secs_f64(1.0 / 30.0);
        for _ in 0..300 {
            hud.tick(step);
            if matches!(hud.stage(), Stage::Ready) {
                break;
            }
        }
        assert!(matches!(hud.stage(), Stage::Ready), "the HUD is not ready");
        let player = Value::Number(1001.0);
        hud.invoke("setPlayerId", vec![player.clone()]);
        for (name, value) in [
            ("setCharacterName", Value::String("Hero".into())),
            ("setCharacterLevel", Value::Number(2.0)),
            ("setCharacterMaxHealth", Value::Number(520.0)),
            ("setCharacterHealth", Value::Number(520.0)),
            ("setCharacterClass", Value::String("Jedi Guardian".into())),
        ] {
            hud.invoke(name, vec![player.clone(), value]);
        }
        let started = Instant::now();
        let mut pixels = Vec::new();
        let mut redraws = 0;
        while started.elapsed() < Duration::from_secs(33) {
            let frame = Instant::now();
            hud.tick(step);
            redraws += u32::from(hud.render_into(&mut pixels, true).is_some());
            std::thread::sleep(step.saturating_sub(frame.elapsed()));
        }
        eprintln!("The HUD was redrawn {redraws} times in 33 seconds.");
    }
}
