//! SWTOR's nameplates: the names and bars over the characters of an area.
//!
//! [`place_nameplates`] runs once a frame, after the characters and the camera
//! have moved. For each character on show it does the cheap checks first: its
//! depth, its place on the screen, and whether it has a plate at all. Only
//! then does it check the line of sight and what the plate shows. The kit in
//! `material` draws the result.
//!
//! The rules are those of SWTOR's client, and the arrangement of a plate's
//! parts is that of its nameplate movie. Plates do not fade, and nothing sorts
//! them by distance, as in SWTOR.
//!
//! A plate that stands still and shows the same as before is only compared,
//! and nothing is allocated for it. A plate that moves changes its position
//! and its scale, but not its clips.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Weak};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use play::EntityId;

use super::art::{NAMEPLATE, Picture};
use super::bars::PlateBar;
use super::clips::{ClipId, ClipTree};
use super::data::{
    NameplateView, PlateId, PlateSettings, Relation, ResolveLook, Selection, Toughness,
    UnitFrameData, npc_plate_wanted, unit_plate_wanted,
};
use super::layout::{HudScreen, InterfaceSources, order};
use super::material::{FrameKit, FrameSurface, draw_surfaces};
use super::text::{TextBox, escape};
use crate::PLAYER;
use crate::flash::Overlay;
use crate::hud_bridge::NPC_TARGET_ID_BASE;

/// SWTOR checks the line of sight of one plate at most this often, in seconds.
const SIGHT_INTERVAL: f64 = 0.25;
/// The most plates whose line of sight is checked again in one frame.
const SIGHT_CHECKS: usize = 6;
/// The most characters whose line of sight is checked for the first time in
/// one frame. The others stay without a plate until their turn, so a plate
/// never appears through a wall.
const FIRST_CHECKS: usize = 16;
/// The most plates that get their first contents in one frame. Drawing a name
/// takes much longer than moving a plate, so a crowd that comes into view is
/// spread over a few frames.
const NEW_PLATES: usize = 8;
/// How long a character that lost its plate keeps the plate's clips, in
/// seconds. A short turn of the camera then costs nothing.
const KEEP: f64 = 2.0;
/// The most ability icons that are kept for the next cast.
const ICONS: usize = 64;

/// The space a plate can take around its anchor, in the movie's pixels: to
/// each side, upwards and downwards. A plate farther outside the window than
/// this is not drawn.
const REACH_SIDE: f32 = 320.0;
const REACH_UP: f32 = 220.0;
const REACH_DOWN: f32 = 20.0;

/// How far the health bar, the Resolve bar or the name moves up over the cast
/// bar.
const CAST_BAR_ROW: f32 = 18.0;
/// The space under the name when there is neither a health bar nor a Resolve
/// bar.
const NAME_GAP: f32 = 18.0;
/// The multipliers for the Resolve bar's fill.
const RESOLVE_COLOUR: [f32; 3] = [0.6, 0.57, 0.87];
/// What is added to the Resolve bar's fill while the character is immune.
const IMMUNE_GLOW: [f32; 3] = [50.0; 3];

/// Adds the nameplates. The Flash HUD's plugin adds this only while Bevy draws
/// them.
pub(crate) struct NameplatePlugin;

impl Plugin for NameplatePlugin {
    fn build(&self, app: &mut App) {
        // The plates are placed with this frame's camera and characters, and
        // drawn in the same frame. The interface is laid out after that.
        app.init_resource::<Nameplates>().add_systems(
            PostUpdate,
            place_nameplates
                .run_if(resource_exists::<FrameKit>)
                .run_if(resource_exists::<Overlay>)
                .after(bevy::transform::TransformSystems::Propagate)
                .after(bevy::camera::CameraUpdateSystems)
                .before(draw_surfaces),
        );
    }
}

// ---------------------------------------------------------------------------
// The screen
// ---------------------------------------------------------------------------

/// The scale of SWTOR's interface on a screen of this size in logical pixels.
/// It never goes above 1.
///
/// The player's global interface scale is not part of it. The nameplates are a
/// movie of their own, which sends its scale to the client only when it starts
/// and when the window changes its size, and nothing sets a global scale
/// there.
fn screen_scale((width, height): (f64, f64)) -> f32 {
    (width.min(1920.0) / 1920.0).min(height.min(1080.0) / 1080.0) as f32
}

/// The player's view of the area.
#[derive(Debug, Clone, Copy)]
struct Eye {
    position: Vec3,
    forward: Vec3,
    clip_from_world: Mat4,
    /// The part of the window the area is drawn in, in logical pixels.
    view: Rect,
}

impl Eye {
    fn new(camera: &Camera, at: &GlobalTransform) -> Option<Self> {
        Some(Self {
            position: at.translation(),
            forward: *at.forward(),
            clip_from_world: camera.clip_from_view() * Mat4::from(at.affine().inverse()),
            view: camera.logical_viewport_rect()?,
        })
    }

    /// How far away `point` is along the direction the camera looks. This is
    /// not the straight distance.
    fn depth(&self, point: Vec3) -> f32 {
        (point - self.position).dot(self.forward)
    }

    /// Where `point` is in the window, in logical pixels. A point behind the
    /// camera has no place.
    fn project(&self, point: Vec3) -> Option<Vec2> {
        let clip = self.clip_from_world * point.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let at = Vec2::new(clip.x, -clip.y) / clip.w;
        at.is_finite()
            .then(|| (at + Vec2::ONE) * 0.5 * self.view.size() + self.view.min)
    }
}

/// Where a plate is drawn, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    position: Vec2,
    scale: f32,
}

/// Where the plate of a character is drawn, or `None` when it is too near, too
/// far or outside the window. `shrink` gives the scale for a depth.
fn spot(
    eye: &Eye,
    settings: &PlateSettings,
    at: Standing,
    selection: Selection,
    shrink: impl Fn(f32) -> f32,
) -> Option<Spot> {
    // SWTOR measures the depth of the character's own position.
    let depth = eye.depth(at.feet);
    if !settings.in_range(depth, selection) {
        return None;
    }
    let position = eye.project(at.anchor)?;
    let scale = shrink(depth);
    let around = Rect {
        min: eye.view.min - Vec2::new(REACH_SIDE, REACH_DOWN) * scale,
        max: eye.view.max + Vec2::new(REACH_SIDE, REACH_UP) * scale,
    };
    around
        .contains(position)
        .then_some(Spot { position, scale })
}

// ---------------------------------------------------------------------------
// The characters
// ---------------------------------------------------------------------------

/// Where a character stands, and the point its plate hangs from.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Standing {
    feet: Vec3,
    anchor: Vec3,
}

/// How high the nameplate points of the skeletons are.
///
/// SWTOR hangs a plate from the first of three points that the character's
/// model has. The points are bones of the skeleton. OpenHero gives them no
/// entity, because no mesh hangs from them, so the height of the resting
/// skeleton is used here. A plate therefore stays upright over the character
/// and does not follow a pose or a fall.
#[derive(Default)]
struct PlatePoints {
    /// The heights by the address of the skeleton. The weak reference keeps
    /// the address from being used again.
    heights: HashMap<usize, (Weak<viewer::model::CompiledSkeleton>, Option<f32>)>,
}

impl PlatePoints {
    /// The names of the points in the order SWTOR looks for them, in the lower
    /// case the skeletons are kept in.
    const NAMES: [&str; 3] = ["attach_nameplate", "attach_nameplate_fallback", "nameplate"];

    /// The height over the feet in metres, before the body's own scale.
    /// `skeleton` is what `compiled` was made from.
    fn height(
        &mut self,
        compiled: &Arc<viewer::model::CompiledSkeleton>,
        skeleton: &fmt_swtor::gr2::Model,
    ) -> Option<f32> {
        let key = Arc::as_ptr(compiled) as usize;
        if let Some((_, height)) = self.heights.get(&key) {
            return *height;
        }
        if self.heights.len() >= 256 {
            self.heights.retain(|_, (kept, _)| kept.strong_count() > 0);
        }
        let height = Self::NAMES
            .iter()
            .find_map(|name| compiled.bone_indices.get(*name))
            .and_then(|&bone| skeleton.world_transforms().get(bone).copied())
            .map(|place| place[3][1] * viewer::model::GR2_TO_METRES)
            .filter(|height| height.is_finite() && *height > 0.1);
        self.heights.insert(key, (Arc::downgrade(compiled), height));
        height
    }
}

/// A number for a name, so that names can be compared from frame to frame
/// without a copy of their text.
fn name_key(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// The characters on show in this frame. The tables keep their memory.
#[derive(Default)]
struct Bodies {
    points: PlatePoints,
    units: HashMap<EntityId, Standing>,
    /// The dressed characters of the area that are not units, by the
    /// [`name_key`] of their spawner.
    area: HashMap<u64, Standing>,
    /// The spawners whose fighter is up. Its plate comes from its unit.
    fighting: HashSet<u64>,
    /// The spawners that have a plate already. Two spawners of one character,
    /// a story's and the area's, stand as one body.
    plated: HashSet<u64>,
}

type BodyParts<'a> = (
    &'a GlobalTransform,
    &'a InheritedVisibility,
    Option<&'a viewer_bodies::SkinnedBody>,
    Option<&'a viewer_bodies::Body>,
);

impl Bodies {
    fn gather<'a>(&mut self, game: &crate::Game, bodies: impl Iterator<Item = BodyParts<'a>>) {
        self.units.clear();
        self.area.clear();
        self.fighting.clear();
        self.plated.clear();
        for (at, shown, skinned, body) in bodies {
            if !shown.get() {
                continue;
            }
            let unit = body.and_then(|body| game.world.unit(body.0));
            let Some(skinned) = skinned else {
                // A stand-in without a skeleton. Its own transform is in its
                // middle, so the unit's position is used.
                if let Some(unit) = unit {
                    let feet = crate::to_bevy(unit.position);
                    self.units.entry(unit.id).or_insert(Standing {
                        feet,
                        anchor: crate::action_hud::plate_anchor(feet, 1.0),
                    });
                }
                continue;
            };
            let feet = at.translation();
            let set = &skinned.set;
            let anchor = match self.points.height(&set.compiled, &set.skeleton) {
                Some(height) => at.transform_point(Vec3::Y * height),
                None => crate::action_hud::plate_anchor(feet, at.scale().y),
            };
            let standing = Standing { feet, anchor };
            if let Some(unit) = unit {
                self.units.insert(unit.id, standing);
            } else if let Some(spawner) = skinned.spawner.as_deref() {
                self.area.insert(name_key(spawner), standing);
            }
        }
        for (id, (spawner, _)) in &game.foe_spawners {
            if game.world.unit(*id).is_some_and(|unit| unit.alive()) {
                self.fighting.insert(name_key(spawner));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The arrangement of a plate
// ---------------------------------------------------------------------------

/// The parts that a plate shows, as far as they move its other parts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Rows {
    cast: bool,
    resolve: bool,
    health: bool,
    named: bool,
    badge: bool,
    arrow: bool,
}

/// The sizes of a plate's parts, in the movie's pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sizes {
    cast_height: f32,
    resolve_height: f32,
    /// The health bar's place before the plate is arranged, and its size.
    health_at: Vec2,
    health: Vec2,
    /// The box of the name, and the width of the text in it.
    name: Vec2,
    text_width: f32,
    rank_height: f32,
    badge_height: f32,
    arrow_height: f32,
}

/// The places of a plate's parts, in the movie's pixels. The plate's anchor is
/// at 0, and y points down.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Places {
    cast_y: Option<f32>,
    resolve_y: Option<f32>,
    health_y: Option<f32>,
    /// The lower left corner of the name's box.
    name: Vec2,
    rank: Vec2,
    arrows_y: f32,
    badge: Vec2,
    looking_for_group: Vec2,
    /// How far the plate reaches over its anchor.
    rise: f32,
}

/// SWTOR's arrangement. The parts stand on each other from the anchor upwards:
/// the cast bar, the Resolve bar, the health bar and the name.
///
/// SWTOR places the arrow by the badge's place from the arrangement before.
/// This uses the badge's new place, which SWTOR reaches one arrangement later.
fn arrange(rows: Rows, sizes: Sizes) -> Places {
    let mut places = Places::default();
    let mut y = 0.0;
    let mut gap = NAME_GAP;
    let mut top: f32 = 0.0;
    if rows.cast {
        places.cast_y = Some(y - sizes.cast_height);
        top = top.min(y - sizes.cast_height);
        y -= CAST_BAR_ROW;
    }
    if rows.resolve {
        y -= sizes.resolve_height;
        places.resolve_y = Some(y);
        top = top.min(y);
        gap = 0.0;
    }
    if rows.health {
        y -= sizes.health.y;
        places.health_y = Some(y);
        top = top.min(y);
        gap = 0.0;
    }
    places.name = Vec2::new(sizes.name.x * -0.5, y - gap);
    let name_top = places.name.y - sizes.name.y;
    let name_right = places.name.x + sizes.name.x;
    places.rank = if rows.named {
        Vec2::new(name_right, name_top)
    } else {
        let health_y = places.health_y.unwrap_or(sizes.health_at.y);
        Vec2::new(
            sizes.health_at.x + sizes.health.x,
            health_y + (sizes.health.y - sizes.rank_height) * 0.5,
        )
    };
    places.badge = Vec2::new(
        places.name.x + sizes.text_width * 0.5,
        name_top - sizes.badge_height * 0.5,
    );
    places.arrows_y = if rows.badge {
        places.badge.y - sizes.badge_height
    } else {
        name_top
    };
    places.looking_for_group = Vec2::new(name_right, name_top);
    if rows.named {
        top = top.min(name_top);
    }
    if rows.badge {
        top = top.min(places.badge.y - sizes.badge_height * 0.5);
    }
    if rows.arrow {
        top = top.min(places.arrows_y - sizes.arrow_height);
    }
    places.rise = -top;
    places
}

// ---------------------------------------------------------------------------
// The contents of a plate
// ---------------------------------------------------------------------------

/// The clips of one plate that the code changes.
#[derive(Debug, Clone, Copy)]
struct Parts {
    name: ClipId,
    health: ClipId,
    health_outline: ClipId,
    health_fill: ClipId,
    health_bar: PlateBar,
    resolve: ClipId,
    resolve_outline: ClipId,
    resolve_fill: ClipId,
    resolve_notches: ClipId,
    resolve_bar: PlateBar,
    cast: ClipId,
    cast_outline: ClipId,
    cast_icon: ClipId,
    cast_bar: PlateBar,
    /// The width of the full cast bar, for the size of its steps.
    cast_width: f32,
    resolve_width: f32,
    arrows: ClipId,
    arrow: ClipId,
    glow: ClipId,
    rank: ClipId,
    badge: ClipId,
    looking_for_group: ClipId,
}

impl Parts {
    /// Find the clips and hide what a new plate does not show.
    fn new(tree: &mut ClipTree) -> Self {
        // OpenHero has no flair and no guild heraldry. The movie would draw an
        // empty ring for the heraldry.
        for path in ["mc_flair", "mc_heraldryContainer"] {
            let clip = tree.find(path);
            tree.set_visible(clip, false);
        }
        let health_fill = tree.find("mc_healthBarContainer.mc_hpBar");
        let health_back = tree.find("mc_healthBarContainer.mc_hpBarBG");
        let resolve_fill = tree.find("mc_staminaBarContainer.mc_staminaBar");
        let resolve_back = tree.find("mc_staminaBarContainer.mc_staminaBarBG");
        let cast_fill = tree.find("mc_castBarContainer.mc_castBar");
        let cast_back = tree.find("mc_castBarContainer.mc_castBarBG");
        let parts = Self {
            name: tree.find("mc_nameTextbox"),
            health: tree.find("mc_healthBarContainer"),
            health_outline: tree.find("mc_healthBarContainer.mc_hpBarBGOutline"),
            health_fill,
            health_bar: PlateBar::health(tree, health_fill, health_back),
            resolve: tree.find("mc_staminaBarContainer"),
            resolve_outline: tree.find("mc_staminaBarContainer.mc_staminaBarBGOutline"),
            resolve_fill,
            resolve_notches: tree.find("mc_staminaBarContainer.mc_staminaBarNotches"),
            resolve_bar: PlateBar::health(tree, resolve_fill, resolve_back),
            cast: tree.find("mc_castBarContainer"),
            cast_outline: tree.find("mc_castBarContainer.mc_castBarBGOutline"),
            cast_icon: tree.find("mc_castBarContainer.mc_iconAttachPoint"),
            cast_bar: PlateBar::cast(tree, cast_fill, cast_back),
            cast_width: tree.size(cast_back).x,
            resolve_width: tree.size(resolve_back).x,
            arrows: tree.find("mc_arrows"),
            arrow: tree.find("mc_arrows.mc_selectedArrow"),
            glow: tree.find("mc_arrows.mc_selectedGlow"),
            rank: tree.find("mc_toughnessIndicator"),
            badge: tree.find("mc_classIndicatorMC"),
            looking_for_group: tree.find("mc_LFG"),
        };
        for hidden in [
            parts.health,
            parts.resolve,
            parts.cast,
            parts.arrow,
            parts.glow,
            parts.badge,
            parts.looking_for_group,
        ] {
            tree.set_visible(hidden, false);
        }
        parts
    }

    fn sizes(&self, tree: &ClipTree) -> Sizes {
        Sizes {
            cast_height: tree.size(self.cast).y,
            resolve_height: tree.size(self.resolve).y,
            health_at: tree.position(self.health),
            health: tree.size(self.health),
            name: tree.size(self.name),
            text_width: tree.text_size(self.name).x,
            rank_height: tree.size(self.rank).y,
            badge_height: tree.size(self.badge).y,
            arrow_height: tree.size(self.arrow).y,
        }
    }
}

/// The words of a plate and their colour.
#[derive(Debug, Default, PartialEq)]
struct Words {
    name: String,
    title: String,
    legacy_title: String,
    relation: Option<Relation>,
}

impl Words {
    /// Take over the words of `view`. Answers whether any are different.
    fn follow(&mut self, view: &NameplateView) -> bool {
        let same = self.relation == Some(view.relation)
            && self.name == view.name
            && self.title == view.title
            && self.legacy_title == view.legacy_title;
        if !same {
            self.name.clone_from(&view.name);
            self.title.clone_from(&view.title);
            self.legacy_title.clone_from(&view.legacy_title);
            self.relation = Some(view.relation);
        }
        !same
    }

    /// SWTOR's markup: the name, the legacy title and the title in angle
    /// brackets, each on its own line. A plate without a name has no text.
    fn markup(&self) -> String {
        let mut text = String::new();
        if self.name.is_empty() {
            return text;
        }
        let _ = write!(text, "<font size='24'>{}</font>", escape(&self.name));
        if !self.legacy_title.is_empty() {
            let legacy = escape(&self.legacy_title);
            let _ = write!(text, "<br><font size='18'>{legacy}</font>");
        }
        if !self.title.is_empty() {
            let title = escape(&self.title);
            let _ = write!(text, "<br><font size='16'>&lt;{title}&gt;</font>");
        }
        text
    }
}

/// The parts of a plate that decide its arrangement, other than the words.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    rows: Rows,
    rank: Toughness,
    badge: Option<u8>,
    selection: Selection,
}

/// A plate's clips, and what they show now.
#[derive(Debug)]
struct Contents {
    parts: Parts,
    words: Words,
    icon: String,
    cast: Option<f32>,
    resolve: Option<ResolveLook>,
    shape: Option<Shape>,
    /// How far the plate reaches over its anchor, in the movie's pixels.
    rise: f32,
}

impl Contents {
    fn new(tree: &mut ClipTree) -> Self {
        Self {
            parts: Parts::new(tree),
            words: Words::default(),
            icon: String::new(),
            cast: None,
            resolve: None,
            shape: None,
            rise: 0.0,
        }
    }

    /// Bring the clips up to date. `changed` says whether `view` is different
    /// from the last time, `clock` is the time to draw the bars at, and
    /// `pixels` is the number of screen pixels for each of the movie's.
    fn update(
        &mut self,
        tree: &mut ClipTree,
        view: &NameplateView,
        changed: bool,
        clock: f64,
        pixels: f32,
        icon: impl FnOnce(&str) -> Option<Arc<Picture>>,
    ) {
        let parts = self.parts;
        // These two bars move by themselves.
        let cast = view
            .cast_fill(clock)
            .map(|fill| in_steps(fill, parts.cast_width * pixels));
        if cast != self.cast {
            self.cast = cast;
            tree.set_visible(parts.cast, cast.is_some());
            if let Some(fill) = cast {
                parts.cast_bar.set(tree, fill);
            }
        }
        let resolve = view.resolve.look(clock).map(|look| ResolveLook {
            fill: in_steps(look.fill, parts.resolve_width * pixels),
            ..look
        });
        if resolve != self.resolve {
            self.resolve = resolve;
            self.show_resolve(tree);
        }
        let mut arranged = true;
        if changed || self.shape.is_none() {
            arranged = !self.write(tree, view);
        }
        if view.cast.is_some() && view.cast_icon != self.icon {
            self.icon.clone_from(&view.cast_icon);
            let picture = (!self.icon.is_empty()).then(|| icon(&self.icon)).flatten();
            tree.set_picture(parts.cast_icon, picture);
        }
        let shape = Shape {
            rows: Rows {
                cast: self.cast.is_some(),
                resolve: self.resolve.is_some(),
                health: tree.is_visible(parts.health),
                named: !self.words.name.is_empty(),
                badge: view.class_badge.is_some(),
                arrow: view.selection.arrow_frame().is_some(),
            },
            rank: view.toughness,
            badge: view.class_badge,
            selection: view.selection,
        };
        if !arranged || self.shape != Some(shape) {
            self.shape = Some(shape);
            self.place(tree, shape.rows);
        }
    }

    fn show_resolve(&self, tree: &mut ClipTree) {
        let parts = self.parts;
        tree.set_visible(parts.resolve, self.resolve.is_some());
        let Some(look) = self.resolve else { return };
        tree.set_visible(parts.resolve_notches, !look.immune);
        tree.set_visible(parts.resolve_fill, look.fill > 0.0);
        parts.resolve_bar.set(tree, look.fill);
        if look.immune {
            tree.set_colour(parts.resolve_fill, [1.0; 3], IMMUNE_GLOW);
        } else {
            tree.set_colour(parts.resolve_fill, RESOLVE_COLOUR, [0.0; 3]);
        }
    }

    /// Write everything that changes only with the view. Answers whether the
    /// words are different, because their size moves the other parts.
    fn write(&mut self, tree: &mut ClipTree, view: &NameplateView) -> bool {
        let parts = self.parts;
        let colour = view.relation.rgb();
        let new_words = self.words.follow(view);
        if new_words {
            // SWTOR cuts the fractions of the colour's numbers off.
            let ink = colour.map(|c| (c * 255.0).min(255.0) as u8);
            let text = self.words.markup();
            tree.set_text(parts.name, &TextBox::nameplate(ink), &text);
        }
        // The movie colours these clips, and no others.
        for clip in [
            parts.health_outline,
            parts.health_fill,
            parts.cast_outline,
            parts.arrow,
            parts.resolve_outline,
        ] {
            tree.set_colour(clip, colour, [0.0; 3]);
        }
        let health = view.health_fill();
        tree.set_visible(parts.health, health.is_some());
        if let Some(fill) = health {
            parts.health_bar.set(tree, fill);
        }
        let arrow = view.selection.arrow_frame();
        tree.set_visible(parts.arrow, arrow.is_some());
        tree.set_visible(parts.glow, view.selection.glow());
        if let Some(frame) = arrow {
            tree.goto(parts.arrow, frame);
        }
        tree.goto(parts.rank, view.toughness.plate_frame());
        tree.set_visible(parts.badge, view.class_badge.is_some());
        if let Some(number) = view.class_badge {
            tree.goto(parts.badge, &format!("Class_{number}"));
            let add = view.class_color.map(|c| (c - 1.0) * 255.0);
            tree.set_colour(parts.badge, [1.0; 3], add);
        }
        tree.set_visible(parts.looking_for_group, view.looking_for_group);
        new_words
    }

    /// Put every part in its place.
    fn place(&mut self, tree: &mut ClipTree, rows: Rows) {
        let parts = self.parts;
        let places = arrange(rows, parts.sizes(tree));
        let mut set_y = |clip: ClipId, y: f32| {
            let x = tree.position(clip).x;
            tree.set_position(clip, Vec2::new(x, y));
        };
        for (clip, y) in [
            (parts.cast, places.cast_y),
            (parts.resolve, places.resolve_y),
            (parts.health, places.health_y),
            (parts.arrows, Some(places.arrows_y)),
        ] {
            if let Some(y) = y {
                set_y(clip, y);
            }
        }
        tree.set_position(parts.name, places.name);
        tree.set_position(parts.rank, places.rank);
        tree.set_position(parts.badge, places.badge);
        tree.set_position(parts.looking_for_group, places.looking_for_group);
        self.rise = places.rise;
    }
}

/// Round a part of a bar to a quarter of a screen pixel. `width` is the bar's
/// width on the screen. A smaller change cannot be seen, and each change of a
/// bar sends the whole plate to the graphics card again.
fn in_steps(part: f32, width: f32) -> f32 {
    let steps = (width * 4.0).ceil().max(1.0);
    (part * steps).round() / steps
}

// ---------------------------------------------------------------------------
// The plates
// ---------------------------------------------------------------------------

/// A plate's entity on the screen with its clips.
#[derive(Debug)]
struct Surface {
    entity: Entity,
    /// The frame it was made in. It can be written from the next one on.
    made: u64,
    contents: Contents,
}

/// The last check of a character's line of sight.
#[derive(Debug, Clone, Copy)]
struct Sight {
    clear: bool,
    at: f64,
}

/// One character's plate.
#[derive(Debug, Default)]
struct Plate {
    view: NameplateView,
    surface: Option<Surface>,
    /// Whether the entity is shown now.
    shown: bool,
    sight: Option<Sight>,
    /// The last frame, and the last time in seconds, at which the character
    /// was to have a plate on the screen.
    asked: u64,
    asked_at: f64,
    /// The scale in logical pixels.
    scale: f32,
    /// How far the anchor is over the character's feet, in metres.
    height: f32,
}

impl Plate {
    fn hide(&mut self, surfaces: &mut Query<&mut FrameSurface>) {
        if !std::mem::take(&mut self.shown) {
            return;
        }
        if let Some(surface) = &self.surface
            && let Ok(mut frame) = surfaces.get_mut(surface.entity)
        {
            frame.visible = false;
        }
    }
}

/// Every nameplate, and the entities that no plate uses now.
#[derive(Resource, Default)]
pub(crate) struct Nameplates {
    plates: HashMap<PlateId, Plate>,
    spare: Vec<Surface>,
    bodies: Bodies,
    icons: HashMap<String, Option<Arc<Picture>>>,
    /// The memory that names are written to.
    scratch: String,
    /// Whether the interface shows nameplates now.
    on: bool,
    frame: u64,
    now: f64,
    /// How many plates were to be on the screen in this frame.
    asked: usize,
    checks: usize,
    first_checks: usize,
    new: usize,
    /// How old a line of sight can be before it is checked again.
    interval: f64,
}

impl Nameplates {
    /// How far the plate with this id reaches over its anchor, in window
    /// pixels, or `None` when the character has no plate. The id is the
    /// unit's, or [`NPC_TARGET_ID_BASE`] and the character's place in
    /// `Game::npcs`. A plate that a wall hides for a moment counts, so that
    /// what hangs over it does not jump.
    pub(crate) fn rise(&self, id: u64) -> Option<f32> {
        let plate = self.plate(id)?;
        let surface = plate.surface.as_ref()?;
        Some(surface.contents.rise * plate.scale)
    }

    /// How far the anchor of the plate with this id is over the character's
    /// feet, in metres.
    pub(crate) fn height(&self, id: u64) -> Option<f32> {
        self.plate(id).map(|plate| plate.height)
    }

    /// The plates on the screen: each one's entity, the height of its anchor in
    /// metres and what it shows.
    pub(crate) fn shown(&self) -> impl Iterator<Item = (Entity, f32, &NameplateView)> {
        self.plates
            .values()
            .filter(|plate| plate.shown)
            .filter_map(|plate| {
                let surface = plate.surface.as_ref()?;
                Some((surface.entity, plate.height, &plate.view))
            })
    }

    fn plate(&self, id: u64) -> Option<&Plate> {
        self.plates
            .get(&plate_id(id)?)
            .filter(|plate| self.on && plate.asked == self.frame)
    }

    /// Start a frame. `now` and `step` are in seconds.
    fn begin(&mut self, now: f64, step: f64) {
        self.on = true;
        self.frame += 1;
        self.now = now;
        // In a crowd every plate waits a little longer, so that each one gets
        // its turn with no more than `SIGHT_CHECKS` checks a frame.
        let turns = self.asked as f64 / SIGHT_CHECKS as f64;
        self.interval = SIGHT_INTERVAL.max(turns * step);
        (self.asked, self.checks, self.first_checks, self.new) = (0, 0, 0, 0);
    }

    /// Note that a character is to have a plate in this frame.
    fn ask(&mut self, id: PlateId, at: Standing, scale: f32) -> &mut Plate {
        self.asked += 1;
        let (frame, now) = (self.frame, self.now);
        let plate = self.plates.entry(id).or_default();
        plate.asked = frame;
        plate.asked_at = now;
        plate.scale = scale;
        plate.height = at.anchor.y - at.feet.y;
        plate
    }

    /// Whether the camera sees the character. `blocked` casts the ray. A
    /// character without a result counts as unseen until its first check.
    fn sees(&mut self, id: PlateId, blocked: impl FnOnce() -> bool) -> bool {
        let Some(plate) = self.plates.get_mut(&id) else {
            return false;
        };
        if let Some(last) = plate.sight {
            if self.now - last.at < self.interval || self.checks >= SIGHT_CHECKS {
                return last.clear;
            }
            self.checks += 1;
        } else {
            if self.first_checks >= FIRST_CHECKS {
                return false;
            }
            self.first_checks += 1;
        }
        let clear = !blocked();
        plate.sight = Some(Sight {
            clear,
            at: self.now,
        });
        clear
    }

    /// End a frame: hide the plates that were not asked for, and take the
    /// entities back from characters that have been gone for a while.
    fn end(&mut self, mut hide: impl FnMut(&mut Plate)) {
        let (frame, now, spare) = (self.frame, self.now, &mut self.spare);
        self.plates.retain(|_, plate| {
            if plate.asked == frame {
                return true;
            }
            hide(plate);
            if now - plate.asked_at < KEEP {
                return true;
            }
            spare.extend(plate.surface.take());
            false
        });
    }
}

/// The plate behind an id of a target frame.
fn plate_id(id: u64) -> Option<PlateId> {
    match id.checked_sub(NPC_TARGET_ID_BASE) {
        Some(index) => usize::try_from(index).ok().map(PlateId::Npc),
        None => u32::try_from(id).ok().map(|id| PlateId::Unit(EntityId(id))),
    }
}

/// What drawing one plate needs besides the plate itself.
struct Stage<'a, 'w, 's, 'q> {
    commands: Commands<'a, 'a>,
    kit: &'a FrameKit,
    surfaces: &'a mut Query<'w, 's, &'q mut FrameSurface>,
    /// The time to draw the bars at.
    clock: f64,
    /// Physical pixels for each logical one.
    factor: f32,
}

impl Nameplates {
    /// Show the plate of a character that can be seen. `read` fills the view
    /// and answers whether anything in it changed.
    fn show(
        &mut self,
        id: PlateId,
        spot: Spot,
        stage: &mut Stage,
        read: impl FnOnce(&mut NameplateView, &mut String) -> bool,
    ) {
        let Some(plate) = self.plates.get_mut(&id) else {
            return;
        };
        if plate.view.id.is_none() {
            if self.new >= NEW_PLATES {
                return;
            }
            self.new += 1;
        }
        let frame = self.frame;
        let surface = plate.surface.get_or_insert_with(|| {
            self.spare.pop().unwrap_or_else(|| {
                let mut tree = stage.kit.tree(NAMEPLATE);
                let contents = Contents::new(&mut tree);
                let (layer, place) = order::NAMEPLATES;
                let bundle = FrameSurface::bundle(tree, layer, place, true);
                Surface {
                    entity: stage.commands.spawn(bundle).id(),
                    made: frame,
                    contents,
                }
            })
        });
        let Ok(mut drawn) = stage.surfaces.get_mut(surface.entity) else {
            // A new entity can be written in the next frame. An older one that
            // is not there was removed by somebody else.
            if surface.made != frame {
                plate.surface = None;
                plate.view = NameplateView::default();
                plate.shown = false;
            }
            return;
        };
        let drawn = &mut *drawn;
        let changed = read(&mut plate.view, &mut self.scratch);
        let icons = &mut self.icons;
        let scale = spot.scale * stage.factor;
        surface.contents.update(
            &mut drawn.tree,
            &plate.view,
            changed,
            stage.clock,
            scale,
            |name| {
                if let Some(known) = icons.get(name) {
                    return known.clone();
                }
                if icons.len() >= ICONS {
                    icons.clear();
                }
                let icon = stage.kit.icon(name);
                icons.insert(name.to_string(), icon.clone());
                icon
            },
        );
        drawn.position = spot.position * stage.factor;
        drawn.scale = scale;
        drawn.visible = true;
        plate.shown = true;
    }
}

/// Places and fills the plate of every character on show.
pub(crate) fn place_nameplates(
    mut commands: Commands,
    mut nameplates: ResMut<Nameplates>,
    (kit, overlay): (Res<FrameKit>, Res<Overlay>),
    game: Res<crate::Game>,
    data: Res<UnitFrameData>,
    interface: InterfaceSources,
    creating: Option<Res<crate::creator::CreatorScreen>>,
    walk: Option<Res<viewer::Walk>>,
    time: Res<Time<Real>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    // The player's view: portraits film with cameras of their own.
    cameras: Query<(&Camera, &GlobalTransform), With<viewer::MainCamera>>,
    bodies: Query<
        BodyParts<'static>,
        Or<(With<viewer_bodies::SkinnedBody>, With<viewer_bodies::Body>)>,
    >,
    mut surfaces: Query<&mut FrameSurface>,
) {
    let plates = &mut *nameplates;
    // The conditions are those of the cast bars. The character creator hides
    // the plates even while the preferences are open over it.
    let shown = interface.state().shows_castbars() && creating.is_none() && !crate::ccs::active();
    let eye = cameras
        .single()
        .ok()
        .filter(|_| shown)
        .and_then(|(camera, at)| Eye::new(camera, at));
    let (Some(eye), Ok(window)) = (eye, windows.single()) else {
        if std::mem::take(&mut plates.on) {
            for plate in plates.plates.values_mut() {
                plate.hide(&mut surfaces);
            }
        }
        return;
    };
    let screen = HudScreen {
        physical: (window.physical_width(), window.physical_height()),
        scale_factor: f64::from(window.scale_factor()),
    };
    let base = screen_scale(screen.size());
    let game = &*game;
    let options = &game.menu.gameplay;
    let settings = PlateSettings::default();
    let shrink = |depth: f32| settings.scale(depth, options) * base;
    let blocked = |to: Vec3| {
        walk.as_deref().is_some_and(|walk| {
            let v = |p: Vec3| fmt_swtor::math::V3::new(p.x, p.y, p.z);
            walk.collision.segment_blocked(v(eye.position), v(to))
        })
    };
    let mut stage = Stage {
        commands: commands.reborrow(),
        kit: &kit,
        surfaces: &mut surfaces,
        clock: data.clock.ms(),
        factor: window.scale_factor(),
    };

    plates.begin(time.elapsed_secs_f64(), time.delta_secs_f64());
    plates.bodies.gather(game, bodies.iter());
    let target = game.world.unit(PLAYER).and_then(|me| me.target);
    for unit in &game.world.units {
        let Some(&at) = plates.bodies.units.get(&unit.id) else {
            continue;
        };
        let selection = if target == Some(unit.id) {
            Selection::Target
        } else if game.focus_target == Some(unit.id) {
            Selection::Focus
        } else {
            Selection::None
        };
        let Some(spot) = spot(&eye, &settings, at, selection, shrink) else {
            continue;
        };
        if !unit_plate_wanted(game, unit) {
            continue;
        }
        let id = PlateId::Unit(unit.id);
        plates.ask(id, at, spot.scale);
        // The tactical style's selector shows the same in the plate's place.
        let replaced = selection == Selection::Target && overlay.tactical_plate;
        if !replaced && plates.sees(id, || blocked(at.anchor)) {
            plates.show(id, spot, &mut stage, |view, scratch| {
                view.read_unit(game, unit, scratch)
            });
        } else if let Some(plate) = plates.plates.get_mut(&id) {
            plate.hide(stage.surfaces);
        }
    }
    for (index, npc) in game.npcs.iter().enumerate() {
        if !npc_plate_wanted(game, index) {
            continue;
        }
        let key = name_key(&npc.name);
        let Some(&at) = plates.bodies.area.get(&key) else {
            continue;
        };
        if plates.bodies.fighting.contains(&name_key(&npc.record))
            || !plates.bodies.plated.insert(key)
        {
            continue;
        }
        let selection = if target.is_none() && game.picked_npc == Some(index) {
            Selection::Target
        } else {
            Selection::None
        };
        let Some(spot) = spot(&eye, &settings, at, selection, shrink) else {
            continue;
        };
        let id = PlateId::Npc(index);
        plates.ask(id, at, spot.scale);
        if plates.sees(id, || blocked(at.anchor)) {
            plates.show(id, spot, &mut stage, |view, _| view.read_npc(game, index));
        } else if let Some(plate) = plates.plates.get_mut(&id) {
            plate.hide(stage.surfaces);
        }
    }
    plates.end(|plate| plate.hide(stage.surfaces));
}

#[cfg(test)]
mod tests {
    use super::super::art::{Character, Placement, Sprite};
    use super::super::clips::View;
    use super::super::clips::tests::{picture_shape, placement, sprite, tree};
    use super::super::data::{CastKey, CastSource, PlateResolve, RunningCast};
    use super::*;

    /// A camera at the origin that looks along -Z on a screen of 1920 by 1080,
    /// with a field of view of 90 degrees up and down.
    fn eye() -> Eye {
        let lens = std::f32::consts::FRAC_PI_2;
        Eye {
            position: Vec3::ZERO,
            forward: Vec3::NEG_Z,
            clip_from_world: Mat4::perspective_infinite_reverse_rh(lens, 16.0 / 9.0, 0.1),
            view: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        }
    }

    fn standing(at: Vec3) -> Standing {
        Standing {
            feet: at,
            anchor: at + Vec3::Y * 2.0,
        }
    }

    #[test]
    fn the_depth_is_measured_along_the_view() {
        let eye = eye();
        assert_eq!(eye.depth(Vec3::new(30.0, 4.0, -10.0)), 10.0);
        assert_eq!(eye.depth(Vec3::new(0.0, 0.0, 10.0)), -10.0);
        let middle = eye.project(Vec3::new(0.0, 0.0, -10.0)).unwrap();
        assert!(middle.distance(Vec2::new(960.0, 540.0)) < 1e-2);
        let top = eye.project(Vec3::new(0.0, 10.0, -10.0)).unwrap();
        assert!(top.distance(Vec2::new(960.0, 0.0)) < 1e-2);
        assert_eq!(eye.project(Vec3::new(0.0, 0.0, 10.0)), None);
    }

    #[test]
    fn the_screen_scale_never_enlarges_a_plate() {
        assert_eq!(screen_scale((1920.0, 1080.0)), 1.0);
        assert_eq!(screen_scale((3840.0, 2160.0)), 1.0);
        assert!((screen_scale((1280.0, 720.0)) - 2.0 / 3.0).abs() < 1e-6);
        assert!((screen_scale((1280.0, 800.0)) - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(screen_scale((3840.0, 540.0)), 0.5);
    }

    #[test]
    fn plates_vanish_outside_the_limits_and_the_window() {
        let (eye, settings) = (eye(), PlateSettings::default());
        let options = input::options::Gameplay::default();
        let shrink = |depth: f32| settings.scale(depth, &options) * 0.5;
        let at = |place: Vec3, selection: Selection| {
            spot(&eye, &settings, standing(place), selection, shrink)
        };
        let ahead = |depth: f32| Vec3::new(0.0, 0.0, -depth);
        // Half of the full size at 30 metres, on a small screen.
        let near = at(ahead(30.0), Selection::None).unwrap();
        assert!((near.scale - 0.25).abs() < 1e-5);
        assert!((near.position.x - 960.0).abs() < 1e-2);
        assert!((near.position.y - 504.0).abs() < 1e-2);
        // The smallest scale is 20 percent.
        let far = at(ahead(200.0), Selection::None).unwrap();
        assert!((far.scale - 0.1).abs() < 1e-5);
        assert_eq!(at(ahead(0.4), Selection::None), None);
        assert_eq!(at(ahead(-5.0), Selection::Target), None);
        assert_eq!(at(ahead(301.0), Selection::None), None);
        assert!(at(ahead(301.0), Selection::Target).is_some());
        assert!(at(ahead(301.0), Selection::Focus).is_some());
        // The edge of the window is 53.3 metres to the side here.
        assert!(at(Vec3::new(55.0, 0.0, -30.0), Selection::None).is_some());
        assert_eq!(at(Vec3::new(70.0, 0.0, -30.0), Selection::None), None);
    }

    #[test]
    fn a_plate_hangs_from_the_first_point_its_skeleton_has() {
        use fmt_swtor::gr2;
        let bone = |name: &str, parent: Option<u32>, y: f32| {
            let mut local = Mat4::IDENTITY.to_cols_array_2d();
            local[3][1] = y;
            gr2::Bone {
                name: name.into(),
                parent,
                local,
                inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
            }
        };
        let model = |skeleton: Vec<gr2::Bone>| gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton,
            attachments: vec![],
        };
        let mut points = PlatePoints::default();
        let mut height = |skeleton: gr2::Model| {
            let compiled = Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
            let first = points.height(&compiled, &skeleton);
            assert_eq!(points.height(&compiled, &skeleton), first);
            first
        };
        let person = model(vec![
            bone("Bip01", None, 0.0),
            bone("NamePlate", Some(0), 0.177),
            bone("attach_nameplate_fallback", Some(1), 0.05),
        ]);
        assert!((height(person).unwrap() - 2.27).abs() < 1e-4);
        let droid = model(vec![
            bone("Bip01", None, 0.0),
            bone("NamePlate", Some(0), 0.13),
        ]);
        assert!((height(droid).unwrap() - 1.3).abs() < 1e-4);
        assert_eq!(height(model(vec![bone("Bip01", None, 0.0)])), None);
    }

    /// The sizes of the movie's own parts, with a name of one line.
    fn sizes() -> Sizes {
        Sizes {
            cast_height: 35.0,
            resolve_height: 14.0,
            health_at: Vec2::new(-80.0, 0.0),
            health: Vec2::new(160.0, 14.0),
            name: Vec2::new(104.0, 32.0),
            text_width: 100.0,
            rank_height: 28.0,
            badge_height: 40.0,
            arrow_height: 43.0,
        }
    }

    #[test]
    fn the_rows_stack_upwards_from_the_anchor() {
        // The cast bar, the Resolve bar and the health bar, and then the y of
        // each one and of the name's lower edge.
        let table = [
            ([false, false, false], [None, None, None], -18.0),
            ([false, false, true], [None, None, Some(-14.0)], -14.0),
            ([false, true, false], [None, Some(-14.0), None], -14.0),
            ([false, true, true], [None, Some(-14.0), Some(-28.0)], -28.0),
            ([true, false, false], [Some(-35.0), None, None], -36.0),
            ([true, false, true], [Some(-35.0), None, Some(-32.0)], -32.0),
            ([true, true, false], [Some(-35.0), Some(-32.0), None], -32.0),
            (
                [true, true, true],
                [Some(-35.0), Some(-32.0), Some(-46.0)],
                -46.0,
            ),
        ];
        for ([cast, resolve, health], rows_y, name_y) in table {
            let rows = Rows {
                cast,
                resolve,
                health,
                named: true,
                ..Rows::default()
            };
            let places = arrange(rows, sizes());
            let found = [places.cast_y, places.resolve_y, places.health_y];
            assert_eq!(found, rows_y, "{rows:?}");
            assert_eq!(places.name, Vec2::new(-52.0, name_y), "{rows:?}");
            assert_eq!(places.rank, Vec2::new(52.0, name_y - 32.0));
            assert_eq!(places.looking_for_group, places.rank);
            assert_eq!(places.arrows_y, name_y - 32.0);
            assert_eq!(places.rise, 32.0 - name_y);
        }
    }

    #[test]
    fn the_badge_and_the_arrow_stand_over_the_name() {
        let mut rows = Rows {
            health: true,
            named: true,
            arrow: true,
            ..Rows::default()
        };
        // The name's upper edge is 46 pixels over the anchor.
        assert_eq!(arrange(rows, sizes()).rise, 46.0 + 43.0);
        rows.badge = true;
        let places = arrange(rows, sizes());
        assert_eq!(places.badge, Vec2::new(-2.0, -66.0));
        assert_eq!(places.arrows_y, -106.0);
        assert_eq!(places.rise, 106.0 + 43.0);
        rows.arrow = false;
        assert_eq!(arrange(rows, sizes()).rise, 86.0);
    }

    #[test]
    fn a_plate_without_a_name_keeps_its_rank_beside_the_health_bar() {
        let rows = Rows {
            health: true,
            ..Rows::default()
        };
        let places = arrange(rows, sizes());
        assert_eq!(places.rank, Vec2::new(80.0, -21.0));
        assert_eq!(places.rise, 14.0);
        assert_eq!(arrange(Rows::default(), sizes()).rise, 0.0);
    }

    /// A clip whose labels each show one frame.
    fn labelled(frames: Vec<(&str, Vec<Placement>)>) -> Character {
        let labels = frames
            .iter()
            .enumerate()
            .map(|(number, (label, _))| (label.to_string(), number))
            .collect();
        let frames = frames
            .into_iter()
            .enumerate()
            .map(|(number, (_, mut list))| {
                for part in &mut list {
                    part.placed_at = number as u16;
                }
                list.into()
            })
            .collect();
        Character::Sprite(Sprite {
            frames,
            labels,
            grid: None,
        })
    }

    /// SWTOR's nameplate with plain pictures of the real sizes.
    fn plate_tree() -> ClipTree {
        let show = |picture: u32| vec![placement(1, picture, "")];
        let part = |depth: u16, character: u32, name: &str, y: f32| {
            let mut part = placement(depth, character, name);
            part.offset.y = y;
            part
        };
        let mut health = placement(2, 6, "mc_healthBarContainer");
        health.offset.x = -80.0;
        let characters = vec![
            picture_shape(160.0, 14.0),
            sprite(show(0)),
            picture_shape(160.0, 12.0),
            labelled(vec![("notFullState", show(2)), ("fullState", show(2))]),
            picture_shape(196.0, 35.0),
            sprite(show(4)),
            // 6: the health bar.
            sprite(vec![
                part(1, 1, "mc_hpBarBGOutline", 0.0),
                part(3, 1, "mc_hpBarBG", 0.0),
                part(5, 3, "mc_hpBar", 1.0),
            ]),
            // 7: the Resolve bar.
            sprite(vec![
                part(1, 1, "mc_staminaBarBGOutline", 0.0),
                part(3, 1, "mc_staminaBarBG", 0.0),
                part(5, 3, "mc_staminaBar", 1.0),
                part(7, 9, "mc_staminaBarNotches", 3.0),
            ]),
            // 8: the cast bar.
            sprite(vec![
                part(1, 5, "mc_castBarBGOutline", 0.0),
                part(3, 5, "mc_castBarBG", 0.0),
                part(5, 3, "mc_castBar", 21.0),
                part(7, 9, "mc_iconAttachPoint", 4.0),
            ]),
            sprite(show(10)),
            picture_shape(8.0, 8.0),
            // 11: the arrow, and 12 the arrow with its glow.
            labelled(vec![
                ("default", show(10)),
                ("hollow", show(10)),
                ("hint", show(10)),
            ]),
            sprite(vec![
                part(1, 11, "mc_selectedArrow", 0.0),
                part(3, 9, "mc_selectedGlow", 0.0),
            ]),
            // 13: the rank, and 14 the badge.
            labelled(vec![("default", vec![]), ("elite", show(10))]),
            labelled(vec![("Class_0", show(10)), ("Class_5", show(10))]),
            sprite(vec![]),
            sprite(vec![
                placement(1, 15, "mc_nameTextbox"),
                health,
                placement(8, 8, "mc_castBarContainer"),
                placement(16, 7, "mc_staminaBarContainer"),
                placement(24, 12, "mc_arrows"),
                placement(28, 13, "mc_toughnessIndicator"),
                placement(31, 9, "mc_LFG"),
                placement(33, 15, "mc_flair"),
                placement(34, 9, "mc_heraldryContainer"),
                placement(37, 14, "mc_classIndicatorMC"),
            ]),
        ];
        tree(characters, 16)
    }

    fn view() -> NameplateView {
        NameplateView {
            name: "ab".into(),
            health: 50.0,
            max_health: 100.0,
            relation: Relation::DarkBlue,
            ..NameplateView::default()
        }
    }

    const PAINT: View = View {
        scale: 1.0,
        origin: Vec2::ZERO,
    };

    #[test]
    fn a_plate_shows_what_its_view_says() {
        let mut tree = plate_tree();
        let mut plate = Contents::new(&mut tree);
        let parts = plate.parts;
        let mut view = view();
        let no_icon = |_: &str| None;
        plate.update(&mut tree, &view, true, 0.0, 1.0, no_icon);
        for (clip, shown) in [
            (parts.health, true),
            (parts.resolve, false),
            (parts.cast, false),
            (parts.arrow, false),
            (parts.glow, false),
            (parts.badge, false),
            (parts.looking_for_group, false),
            (tree.find("mc_flair"), false),
            (tree.find("mc_heraldryContainer"), false),
        ] {
            assert_eq!(tree.is_visible(clip), shown, "{clip:?}");
        }
        // The box of "ab" is 30 by 28.
        assert_eq!(tree.position(parts.name), Vec2::new(-15.0, -14.0));
        assert_eq!(tree.position(parts.health), Vec2::new(-80.0, -14.0));
        assert!((tree.size(parts.health_fill).x - 83.0).abs() < 1e-3);
        assert!((plate.rise - 42.0).abs() < 1e-3);

        // Nothing is drawn again when nothing is different.
        tree.paint(PAINT);
        plate.update(&mut tree, &view, false, 16.0, 1.0, no_icon);
        plate.update(&mut tree, &view, true, 32.0, 1.0, no_icon);
        assert!(!tree.is_dirty());

        view.selection = Selection::Focus;
        view.class_badge = Some(5);
        view.toughness = Toughness::Boss1;
        plate.update(&mut tree, &view, true, 0.0, 1.0, no_icon);
        assert!(tree.is_visible(parts.arrow) && tree.is_visible(parts.badge));
        assert!(!tree.is_visible(parts.glow));
        assert_eq!(tree.position(parts.rank), Vec2::new(15.0, -42.0));
        view.selection = Selection::Target;
        plate.update(&mut tree, &view, true, 0.0, 1.0, no_icon);
        assert!(tree.is_visible(parts.glow));
    }

    #[test]
    fn the_cast_bar_and_the_resolve_bar_move_without_a_new_view() {
        let mut tree = plate_tree();
        let mut plate = Contents::new(&mut tree);
        let parts = plate.parts;
        let mut view = view();
        view.cast = Some(RunningCast {
            key: CastKey {
                source: CastSource::Object(1),
                started: 0,
                channel: false,
            },
            ends: 2_000,
            length: 2_000,
        });
        view.cast_icon = "icon".into();
        view.resolve = PlateResolve {
            points: 500.0,
            threshold: 1_000.0,
            decay: 100.0,
            ..PlateResolve::default()
        };
        let mut asked = 0;
        for clock in [0.0, 1_000.0] {
            plate.update(&mut tree, &view, clock == 0.0, clock, 1.0, |_| {
                asked += 1;
                None
            });
        }
        assert_eq!(asked, 1, "the icon is read once for each cast");
        assert_eq!(plate.cast, Some(0.5));
        assert_eq!(tree.position(parts.cast).y, -35.0);
        assert_eq!(tree.position(parts.resolve).y, -32.0);
        assert_eq!(tree.position(parts.health).y, -46.0);
        assert!(tree.is_visible(parts.resolve_notches));

        // The immunity hides the notches. The end of the cast moves the rest
        // of the plate down.
        view.resolve.immune_until = 6_000;
        plate.update(&mut tree, &view, true, 2_000.0, 1.0, |_| None);
        assert!(!tree.is_visible(parts.cast));
        assert!(!tree.is_visible(parts.resolve_notches));
        assert_eq!(tree.position(parts.health).y, -28.0);
    }

    #[test]
    fn small_changes_of_a_bar_draw_nothing() {
        assert_eq!(in_steps(0.5, 100.0), in_steps(0.5005, 100.0));
        assert_ne!(in_steps(0.5, 100.0), in_steps(0.51, 100.0));
        assert_eq!(in_steps(1.0, 33.3), 1.0);
        assert_eq!(in_steps(0.0, 0.0), 0.0);
    }

    #[test]
    fn the_words_are_in_swtors_order_and_safe() {
        let mut words = Words::default();
        let mut view = NameplateView {
            name: "A<b".into(),
            title: "T".into(),
            legacy_title: "L".into(),
            ..NameplateView::default()
        };
        assert!(words.follow(&view));
        assert!(!words.follow(&view));
        assert_eq!(
            words.markup(),
            "<font size='24'>A&lt;b</font><br><font size='18'>L</font>\
             <br><font size='16'>&lt;T&gt;</font>"
        );
        view.name.clear();
        assert!(words.follow(&view));
        assert_eq!(words.markup(), "");
    }

    /// A surface with an entity that no world draws.
    fn surface(world: &mut World) -> Surface {
        Surface {
            entity: world.spawn_empty().id(),
            made: 0,
            contents: Contents::new(&mut plate_tree()),
        }
    }

    #[test]
    fn a_plate_keeps_its_entity_for_a_moment_and_then_returns_it() {
        let mut world = World::new();
        let mut plates = Nameplates::default();
        let id = PlateId::Unit(EntityId(7));
        let at = standing(Vec3::ZERO);
        plates.begin(0.0, 0.01);
        plates.ask(id, at, 1.0).surface = Some(surface(&mut world));
        let entity = plates.plates[&id].surface.as_ref().unwrap().entity;
        plates.end(|_| panic!("the plate is wanted"));

        // It is hidden at once, but it keeps its entity.
        let mut hidden = 0;
        plates.begin(1.0, 0.01);
        plates.end(|_| hidden += 1);
        assert_eq!(hidden, 1);
        assert!(plates.plates[&id].surface.is_some() && plates.spare.is_empty());

        // The entity goes back when the character has been gone for a while.
        plates.begin(KEEP + 0.5, 0.01);
        plates.end(|_| {});
        assert!(plates.plates.is_empty());
        assert_eq!(plates.spare.len(), 1);
        assert_eq!(plates.spare[0].entity, entity);
    }

    #[test]
    fn the_line_of_sight_is_checked_rarely_and_every_plate_gets_its_turn() {
        let mut plates = Nameplates::default();
        let at = standing(Vec3::ZERO);
        let ids: Vec<PlateId> = (0..200).map(PlateId::Npc).collect();
        let step = 1.0 / 60.0;
        let mut frame = |number: u32, blocked: bool| {
            plates.begin(f64::from(number) * step, step);
            let mut cast = Vec::new();
            for &id in &ids {
                plates.ask(id, at, 1.0);
                plates.sees(id, || {
                    cast.push(id);
                    blocked
                });
            }
            plates.end(|_| {});
            cast
        };
        // New characters get their first check within a few frames.
        let mut first = HashSet::new();
        for number in 0..13 {
            let cast = frame(number, false);
            assert!(cast.len() <= FIRST_CHECKS);
            first.extend(cast);
        }
        assert_eq!(first.len(), 200);
        let mut seen = HashSet::new();
        for number in 13..90 {
            let cast = frame(number, true);
            assert!(cast.len() <= SIGHT_CHECKS);
            seen.extend(cast);
        }
        assert_eq!(seen.len(), 200);
        assert!(plates.plates.values().all(|p| !p.sight.unwrap().clear));
    }

    #[test]
    fn the_rise_is_found_by_the_target_frames_ids() {
        let mut world = World::new();
        let mut plates = Nameplates::default();
        assert_eq!(plates.rise(7), None);
        plates.begin(0.0, 0.01);
        for id in [PlateId::Unit(EntityId(7)), PlateId::Npc(3)] {
            let mut surface = surface(&mut world);
            surface.contents.rise = 60.0;
            plates.ask(id, standing(Vec3::Y), 0.5).surface = Some(surface);
        }
        assert_eq!(plates.rise(7), Some(30.0));
        assert_eq!(plates.rise(NPC_TARGET_ID_BASE + 3), Some(30.0));
        assert_eq!(plates.height(7), Some(2.0));
        assert_eq!(plates.rise(8), None);
        assert_eq!(plates.rise(NPC_TARGET_ID_BASE), None);
        // A character that lost its plate has no rise.
        plates.begin(0.01, 0.01);
        assert_eq!(plates.rise(7), None);
        // Neither has one while the interface is hidden.
        plates.ask(PlateId::Npc(3), standing(Vec3::Y), 0.5);
        plates.on = false;
        assert_eq!(plates.rise(NPC_TARGET_ID_BASE + 3), None);
    }
}
