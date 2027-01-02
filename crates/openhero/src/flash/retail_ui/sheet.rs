//! The sheets that hold the pictures of all parts in all states.
//!
//! A worker reads the movies, puts each clip on a stage in each state, and
//! collects what it draws at its place on the sheet. The galaxy map's drawing
//! code then draws the sheet once. After that only the finished picture stays.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::math::{Affine2, Rect, UVec2, Vec2};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::window::{PrimaryWindow, RequestRedraw};

use super::super::galaxy_map::movie::{Library, Symbol};
use super::super::galaxy_map::render::{SheetPicture, SheetSurface, sheet_image};
use super::super::galaxy_map::stage::{ClipId, Frame, Stage};
use super::super::galaxy_map::text::Fonts;
use super::super::galaxy_map::types::{ColourChange, DrawList, DrawOp};
use super::parts::{Art, Face, Group, Look, Part, Pose};

/// SWTOR's interface movies run at this speed.
const FRAMES_A_SECOND: f32 = 30.0;
/// The most frames that a clip may need to come to rest.
const MOST_TICKS: u32 = 40;
/// How many clear pixels are between two pictures at least. Without them a
/// picture would get a rim from its neighbour.
const GAP: u32 = 2;
/// How many sheet pixels a design pixel can have.
pub(super) const STEPS: [f32; 4] = [1.0, 1.5, 2.0, 3.0];

/// The first step that is not below the real scale.
pub(super) fn step_for(scale: f32) -> f32 {
    STEPS
        .into_iter()
        // A scale such as 1.0000001 comes from rounding.
        .find(|step| *step + 0.001 >= scale)
        .unwrap_or(STEPS[STEPS.len() - 1])
}

/// The finest sheet that a screen of this height in pixels gets. That is enough
/// for controls twice as large as the normal ones.
pub(super) fn finest_for(height: f32) -> f32 {
    step_for(height / 1080.0 * 2.0)
}

/// The picture of a part in one state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cell {
    /// Its place on the sheet, in the sheet's pixels.
    pub(super) rect: Rect,
    /// Nothing shows in this state.
    pub(super) blank: bool,
    /// How long the change to this state takes, in seconds.
    pub(super) fade: f32,
}

/// The pictures of a part and a look, in the order of [`Face::ALL`].
pub(super) type Cells = HashMap<(Part, Look), [Cell; 8]>;

/// One picture that has to be drawn.
pub(super) struct Piece {
    pub(super) part: Part,
    pub(super) look: Look,
    art: Art,
    pub(super) pose: Pose,
    /// The states that show it.
    pub(super) faces: Vec<usize>,
    /// Its left top corner on the sheet.
    pub(super) at: UVec2,
    /// Its size on the sheet, rounded up.
    pub(super) size: UVec2,
}

/// Where everything goes.
pub(super) struct Layout {
    pub(super) pieces: Vec<Piece>,
    pub(super) size: UVec2,
    step: f32,
}

/// Put boxes into rows, the highest first. Gives their places and the height of
/// the sheet.
pub(super) fn pack(sizes: &[UVec2], width: u32) -> (Vec<UVec2>, u32) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse((sizes[*i].y, sizes[*i].x)));
    let mut places = vec![UVec2::ZERO; sizes.len()];
    let (mut at, mut row) = (UVec2::splat(GAP), 0);
    for i in order {
        let size = sizes[i];
        if at.x + size.x + GAP > width && at.x > GAP {
            at = UVec2::new(GAP, at.y + row + GAP);
            row = 0;
        }
        places[i] = at;
        at.x += size.x + GAP;
        row = row.max(size.y);
    }
    (places, at.y + row + GAP)
}

/// Plan the sheet of a group. `has` says whether a part's clip has a label.
/// States of a part that show the same share one picture.
pub(super) fn plan(group: Group, step: f32, has: &dyn Fn(Part, &Art, &str) -> bool) -> Layout {
    let mut pieces: Vec<Piece> = Vec::new();
    for part in Part::all() {
        for look in part.looks() {
            let art = part.art(look);
            if art.group != group {
                continue;
            }
            let first = pieces.len();
            for face in Face::ALL {
                let pose = art.states.pose(face, &|label| has(part, &art, label));
                let known = pieces[first..].iter().position(|piece| piece.pose == pose);
                match known {
                    Some(known) => pieces[first + known].faces.push(face.index()),
                    None => pieces.push(Piece {
                        part,
                        look,
                        art,
                        size: match pose {
                            Pose::Blank => UVec2::ZERO,
                            Pose::Labels { .. } => (art.drawn_size() * step).ceil().as_uvec2(),
                        },
                        pose,
                        faces: vec![face.index()],
                        at: UVec2::ZERO,
                    }),
                }
            }
        }
    }
    // A blank state takes no room.
    let drawn: Vec<usize> = (0..pieces.len())
        .filter(|i| pieces[*i].size != UVec2::ZERO)
        .collect();
    let sizes: Vec<UVec2> = drawn.iter().map(|i| pieces[*i].size).collect();
    let width = if step > 2.0 { 4096 } else { 2048 };
    let (places, height) = pack(&sizes, width);
    for (i, place) in drawn.into_iter().zip(places) {
        pieces[i].at = place;
    }
    Layout {
        pieces,
        size: UVec2::new(width, height),
        step,
    }
}

/// A sheet that is ready for the graphics card.
pub(super) struct Drawing {
    pub(super) library: Arc<Library>,
    pub(super) list: DrawList,
    pub(super) size: UVec2,
    pub(super) cells: Cells,
    /// The parts whose art could not be read.
    pub(super) missing: Vec<String>,
}

/// The clips that the parts of a group are made from.
pub(super) fn clips_of(group: Group) -> Vec<(&'static str, &'static str)> {
    let mut clips = Vec::new();
    for part in Part::all() {
        let art = part.art(Look::Normal);
        let clip = (art.movie, art.export);
        if art.group == group && !clips.contains(&clip) {
            clips.push(clip);
        }
    }
    clips
}

fn symbol_of(library: &Library, art: &Art) -> Option<Symbol> {
    let whole = if art.export.is_empty() {
        library.root(art.movie)
    } else {
        library.symbol(art.movie, art.export)
    }?;
    library.nested(&whole, art.path)
}

/// A clip inside another one, as the clips show it now. A step of the path is a
/// name, or `#` and a depth.
fn inside(stage: &Stage, clip: ClipId, path: &str) -> Option<ClipId> {
    match path.strip_prefix('#') {
        Some(depth) => stage.child_at_depth(clip, depth.parse().ok()?),
        None => stage.find(clip, path),
    }
}

/// Bring a clip into a state. Gives the number of frames that this took.
fn settle(stage: &mut Stage, clip: ClipId, art: &Art, pose: &Pose) -> u32 {
    let Pose::Labels { own, plays, clips } = pose else {
        return 0;
    };
    let set_labels = |stage: &mut Stage| {
        for (path, label) in art.poses.iter().chain(clips) {
            if let Some(child) = inside(stage, clip, path) {
                stage.goto_and_stop(child, Frame::Label(label));
            }
        }
    };
    if let Some(label) = own {
        if *plays {
            stage.goto_and_play(clip, Frame::Label(label));
        } else {
            stage.goto_and_stop(clip, Frame::Label(label));
        }
    }
    set_labels(stage);
    let mut ticks = 0;
    if *plays && own.is_some() {
        while ticks < MOST_TICKS && stage.is_playing(clip) {
            stage.tick();
            ticks += 1;
        }
    }
    for _ in 0..art.ticks {
        stage.tick();
    }
    // The timeline can put clips there on a later frame.
    set_labels(stage);
    stage.hide_fields(clip);
    for path in art.hide {
        if let Some(child) = inside(stage, clip, path) {
            stage.set_visible(child, false);
        }
    }
    // A clip that code has placed no longer follows the timeline, so this comes
    // last.
    for (path, [left, top, right, bottom]) in art.fits {
        if let Some(child) = inside(stage, clip, path)
            && stage.size(child).min_element() > 0.0
        {
            stage.set_position(child, Vec2::new(*left, *top));
            stage.set_size(child, Vec2::new(right - left, bottom - top));
        }
    }
    ticks
}

fn moved(at: Affine2, area: Rect) -> Rect {
    let corners = [
        area.min,
        area.max,
        Vec2::new(area.min.x, area.max.y),
        Vec2::new(area.max.x, area.min.y),
    ]
    .map(|corner| at.transform_point2(corner));
    corners[1..]
        .iter()
        .fold(Rect::from_corners(corners[0], corners[0]), |all, corner| {
            all.union_point(*corner)
        })
}

/// The box around everything that the steps draw. Nothing visible gives `None`.
fn ink(library: &Library, ops: &[DrawOp]) -> Option<Rect> {
    let seen = |colour: &ColourChange| colour.mul[3] > 0.0 || colour.add[3] > 0.0;
    ops.iter()
        .filter_map(|op| match op {
            DrawOp::Shape {
                shape, at, colour, ..
            } if seen(colour) => {
                let mesh = library.mesh(*shape);
                (!mesh.clear).then(|| moved(*at, mesh.bounds))
            }
            DrawOp::Pixels { at, colour, .. } if seen(colour) => {
                Some(moved(*at, Rect::from_corners(Vec2::ZERO, Vec2::ONE)))
            }
            _ => None,
        })
        .reduce(|all, one| all.union(one))
}

/// A step that draws somewhere else.
fn carried(mut op: DrawOp, by: Affine2) -> DrawOp {
    match &mut op {
        DrawOp::Shape { at, .. } | DrawOp::Pixels { at, .. } => *at = by * *at,
        DrawOp::BeginLayer { area } | DrawOp::BeginCut { area } => *area = moved(by, *area),
        _ => {}
    }
    op
}

/// Lay out a group and collect everything that its sheet draws.
pub(super) fn draw_group(
    library: Arc<Library>,
    fonts: &Arc<Fonts>,
    group: Group,
    step: f32,
) -> Drawing {
    let mut symbols: HashMap<Part, Option<Symbol>> = HashMap::new();
    for part in Part::all() {
        let art = part.art(Look::Normal);
        if art.group == group {
            symbols.insert(part, symbol_of(&library, &art));
        }
    }
    let layout = plan(group, step, &|part, _, label| {
        symbols[&part].is_some_and(|symbol| library.has_label(&symbol, label))
    });

    let mut stage = Stage::new(library.clone(), 0);
    stage.set_fonts(fonts.clone());
    let root = stage.root();
    let holder = stage.attach_empty(root, "sheet");
    stage.set_scale(holder, Vec2::splat(step * 100.0));

    let mut ops: Vec<DrawOp> = Vec::new();
    let mut cells = Cells::new();
    let mut missing = Vec::new();
    for piece in &layout.pieces {
        let art = &piece.art;
        let Some(symbol) = symbols[&piece.part] else {
            let why = format!(
                "{:?}: {} has no clip {} {}",
                piece.part, art.movie, art.export, art.path
            );
            if !missing.contains(&why) {
                missing.push(why);
            }
            continue;
        };
        if let Pose::Labels {
            own: Some(label), ..
        } = &piece.pose
            && !library.has_label(&symbol, label)
        {
            missing.push(format!(
                "{:?}: {} has no label {label}",
                piece.part, art.export
            ));
            continue;
        }
        let corner = piece.at.as_vec2();
        let rect = Rect::from_corners(corner, corner + art.drawn_size() * layout.step);
        let mut cell = Cell {
            rect,
            blank: true,
            fade: 0.0,
        };
        if piece.pose != Pose::Blank {
            let clip = stage.attach(holder, &symbol, "part");
            let ticks = settle(&mut stage, clip, art, &piece.pose);
            let area = Vec2::new(art.area[0], art.area[1]);
            stage.set_position(clip, corner / layout.step - area);
            let list = stage.draw(fonts);
            let pieces = art.pieces();
            for (from, to) in &pieces {
                let place = |at: Vec2| corner + at * layout.step;
                let squeeze = Affine2::from_translation(place(to.min))
                    * Affine2::from_scale(to.size() / from.size())
                    * Affine2::from_translation(-place(from.min));
                ops.push(DrawOp::BeginCut {
                    area: Rect::from_corners(place(to.min), place(to.max)),
                });
                ops.extend(list.ops.iter().cloned().map(|op| carried(op, squeeze)));
                ops.push(DrawOp::EndCut);
            }
            stage.remove(clip);
            cell.fade = ticks as f32 / FRAMES_A_SECOND;
            if let Some(ink) = ink(&library, &list.ops) {
                cell.blank = false;
                // Squeezed art is there already, piece by piece.
                if pieces.is_empty() {
                    // The smooth edge of a shape may use the gap. Anything
                    // larger is cut off, so that it does not reach the next
                    // picture.
                    let room = rect.inflate(1.0);
                    let fits = room.contains(ink.min) && room.contains(ink.max);
                    let area = if fits { room } else { rect };
                    ops.push(DrawOp::BeginCut { area });
                    ops.extend(list.ops);
                    ops.push(DrawOp::EndCut);
                }
            }
        }
        let entry = cells.entry((piece.part, piece.look)).or_insert([cell; 8]);
        for face in &piece.faces {
            entry[*face] = cell;
        }
    }
    Drawing {
        library,
        list: DrawList { ops, revision: 1 },
        size: layout.size,
        cells,
        missing,
    }
}

/// Read a group's movies and collect its sheet. It takes a while, so it runs on
/// a worker.
pub(super) fn read_group(
    install: Arc<tor_vfs::Install>,
    group: Group,
    step: f32,
) -> Result<Drawing, String> {
    let game = flash_hud::GameData::from_install(install);
    let library = Library::load_clips(&|name| game.movie(name), &clips_of(group));
    let fonts = game
        .font_library_arc()
        .ok_or_else(|| "the font library is missing".to_string())
        .and_then(|bytes| Fonts::read(&bytes))?;
    game.clear_startup_caches();
    Ok(draw_group(Arc::new(library), &Arc::new(fonts), group, step))
}

/// A finished sheet.
pub(super) struct Sheet {
    pub(super) image: Handle<Image>,
    pub(super) step: f32,
    pub(super) cells: Cells,
    /// Different for every sheet.
    pub(super) number: u32,
}

#[derive(Default)]
enum Work {
    #[default]
    Nothing,
    Reading(Task<Result<Drawing, String>>, f32),
    /// The graphics card draws it. It becomes the group's sheet afterwards.
    Drawing(Arc<SheetPicture>, Sheet),
}

#[derive(Default)]
struct GroupSheet {
    sheet: Option<Sheet>,
    work: Work,
    /// The step that the nodes need. Without one, no node needs the group.
    wanted: Option<f32>,
    /// It could not be read, so it is not tried again.
    failed: bool,
}

/// The sheets of both groups.
#[derive(Resource, Default)]
pub(crate) struct RetailSheets {
    groups: [GroupSheet; 2],
    sheets_made: u32,
}

impl RetailSheets {
    pub(super) fn sheet(&self, group: Group) -> Option<&Sheet> {
        self.groups[group as usize].sheet.as_ref()
    }

    /// The picture of a part in a state, and the sheet it is on.
    pub(super) fn cell(&self, part: Part, look: Look, face: Face) -> Option<(&Sheet, Cell)> {
        let part = part.drawn_as();
        let look = part.known_look(look);
        let sheet = self.sheet(part.art(look).group)?;
        let cells = sheet.cells.get(&(part, look))?;
        Some((sheet, cells[face.index()]))
    }

    /// Ask for a group at this many physical pixels for each design pixel, but
    /// for no more than `finest`. A sheet never becomes coarser on the same
    /// screen. Otherwise the large slots of the ability wheel and the smaller
    /// controls of a window would have it drawn again by turns.
    pub(super) fn want(&mut self, group: Group, scale: f32, finest: f32) {
        let step = step_for(scale).min(finest);
        let group = &mut self.groups[group as usize];
        let has = match &group.work {
            Work::Reading(_, step) => Some(*step),
            Work::Drawing(_, sheet) => Some(sheet.step),
            Work::Nothing => group.sheet.as_ref().map(|sheet| sheet.step),
        };
        let fits = has.is_some_and(|has| has >= step && has <= finest);
        if !fits {
            group.wanted = Some(step);
        } else if group.wanted.is_some_and(|wanted| wanted != step) {
            group.wanted = has;
        }
    }

    /// Whether every sheet that was asked for is there or could not be read.
    #[cfg(test)]
    pub(crate) fn settled(&self) -> bool {
        self.groups.iter().all(|group| {
            matches!(group.work, Work::Nothing)
                && (group.failed
                    || group.wanted.is_none()
                    || group.wanted == group.sheet.as_ref().map(|sheet| sheet.step))
        })
    }

    /// Put a sheet there without drawing it.
    #[cfg(test)]
    pub(super) fn put(&mut self, group: Group, step: f32, cells: Cells) {
        self.sheets_made += 1;
        self.groups[group as usize] = GroupSheet {
            sheet: Some(Sheet {
                image: Handle::default(),
                step,
                cells,
                number: self.sheets_made,
            }),
            wanted: Some(step),
            ..Default::default()
        };
    }
}

/// For how many frames a window keeps its height before its art is made.
const STEADY_FRAMES: u32 = 5;

/// Ask for both sheets as soon as the program runs, and again when the screen
/// gets another height. They are then ready before the first window opens, and
/// no window has to ask for a finer one.
pub(super) fn want_early(
    mut sheets: ResMut<RetailSheets>,
    install: Option<Res<viewer::SharedInstall>>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut asked: Local<f32>,
    mut steady: Local<(f32, u32)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok(window) = window.single() else {
        return;
    };
    let height = window.physical_height() as f32;
    // A minimized window has no height.
    if install.is_none() || height <= 0.0 {
        return;
    }
    let finest = finest_for(height);
    if *asked == finest {
        return;
    }
    // The system can change the size of a new window a few times. Only the last
    // size counts.
    if steady.0 != height {
        *steady = (height, 0);
    }
    steady.1 += 1;
    if steady.1 < STEADY_FRAMES {
        redraw.write(RequestRedraw);
        return;
    }
    *asked = finest;
    let sheets = sheets.bypass_change_detection();
    for group in [Group::Controls, Group::Frames] {
        sheets.want(group, finest, finest);
    }
}

/// Read and draw the sheets that are needed. It only changes the resource when
/// something happens, because the nodes are dressed anew then.
pub(super) fn make_sheets(
    mut sheets: ResMut<RetailSheets>,
    install: Option<Res<viewer::SharedInstall>>,
    surface: Option<ResMut<SheetSurface>>,
    images: Option<ResMut<Assets<Image>>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let (Some(install), Some(mut surface), Some(mut images)) = (install, surface, images) else {
        return;
    };
    let RetailSheets {
        groups,
        sheets_made,
    } = sheets.bypass_change_detection();
    let mut changed = false;
    for (group, held) in [Group::Controls, Group::Frames].into_iter().zip(groups) {
        match std::mem::take(&mut held.work) {
            Work::Nothing => {
                let has = held.sheet.as_ref().map(|sheet| sheet.step);
                if let Some(step) = held.wanted
                    && !held.failed
                    && has != Some(step)
                {
                    let install = install.0.clone();
                    let task = AsyncComputeTaskPool::get()
                        .spawn(async move { read_group(install, group, step) });
                    held.work = Work::Reading(task, step);
                }
            }
            Work::Reading(mut task, step) => match block_on(poll_once(&mut task)) {
                None => held.work = Work::Reading(task, step),
                Some(Err(why)) => {
                    warn!("SWTOR's interface art could not be read: {why}");
                    held.failed = true;
                }
                Some(Ok(drawing)) => {
                    for why in &drawing.missing {
                        // A sheet of another step has the same gaps.
                        if held.sheet.is_none() {
                            warn!("interface art is missing. {why}");
                        }
                    }
                    info!(
                        "interface art: {group:?} is {} by {} at {step} pixels",
                        drawing.size.x, drawing.size.y
                    );
                    *sheets_made += 1;
                    let image = images.add(sheet_image(drawing.size));
                    let picture = Arc::new(SheetPicture {
                        library: drawing.library,
                        list: drawing.list,
                        image: image.clone(),
                        drawn: AtomicBool::new(false),
                    });
                    surface.0.push(picture.clone());
                    let sheet = Sheet {
                        image,
                        step,
                        cells: drawing.cells,
                        number: *sheets_made,
                    };
                    held.work = Work::Drawing(picture, sheet);
                }
            },
            Work::Drawing(picture, sheet) => {
                if picture.drawn.load(Ordering::Relaxed) {
                    surface.0.retain(|other| !Arc::ptr_eq(other, &picture));
                    held.sheet = Some(sheet);
                    changed = true;
                } else {
                    held.work = Work::Drawing(picture, sheet);
                }
            }
        }
        if !matches!(held.work, Work::Nothing) {
            // A program that only draws when something happens would never see
            // the sheet.
            redraw.write(RequestRedraw);
        }
    }
    if changed {
        sheets.set_changed();
        redraw.write(RequestRedraw);
    }
}
