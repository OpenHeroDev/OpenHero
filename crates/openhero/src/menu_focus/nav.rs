//! Which target comes next in a direction, and how a held direction repeats.
//!
//! Bevy's own function picks the best rectangle. It weighs the distance
//! between the edges against how well the centres line up. This module decides
//! which rectangles it may choose from, and in what order.

use bevy::math::CompassOctant;
use bevy::prelude::*;
use bevy_input_focus::directional_navigation::{AutoNavigationConfig, FocusableArea};
use bevy_input_focus::navigator::find_best_candidate;

use super::MenuFocusSettings;
use super::targets::{LiveTarget, Name, Neighbour, TargetKey};
use super::windows::{OpenWindow, WindowId};

/// How much of the smaller rectangle has to lie beside the other one for the
/// two to count as lined up.
const LINED_UP: f32 = 0.1;
/// How far a target that is not lined up may lie to the side. It is the
/// cosine of the angle, here about 70 degrees.
const GENERAL_DIRECTION: f32 = 0.35;

/// A direction of the D-pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    pub(crate) const ALL: [Dir; 4] = [Dir::Up, Dir::Down, Dir::Left, Dir::Right];

    fn octant(self) -> CompassOctant {
        match self {
            Dir::Up => CompassOctant::North,
            Dir::Down => CompassOctant::South,
            Dir::Left => CompassOctant::West,
            Dir::Right => CompassOctant::East,
        }
    }

    /// One step on the screen, where down is positive.
    pub(crate) fn step(self) -> Vec2 {
        match self {
            Dir::Up => Vec2::NEG_Y,
            Dir::Down => Vec2::Y,
            Dir::Left => Vec2::NEG_X,
            Dir::Right => Vec2::X,
        }
    }

    pub(crate) fn is_vertical(self) -> bool {
        matches!(self, Dir::Up | Dir::Down)
    }

    /// Down and right are 1, up and left are -1.
    pub(crate) fn sign(self) -> i32 {
        match self {
            Dir::Up | Dir::Left => -1,
            Dir::Down | Dir::Right => 1,
        }
    }
}

/// Where the focus is.
pub(super) struct Origin<'a> {
    pub key: &'a TargetKey,
    pub list: Option<&'a Name>,
    pub rect: Rect,
    /// The window's own choice in this direction.
    pub neighbour: Neighbour,
}

/// What the search may choose from.
pub(super) struct Scope<'a> {
    pub targets: &'a [LiveTarget],
    /// The open windows, the lowest first.
    pub windows: &'a [OpenWindow],
    /// An item is being carried. Passive windows and targets that only take a
    /// dropped item can be reached then.
    pub carrying: bool,
    /// The list goes on in this direction beyond what it shows.
    pub list_goes_on: bool,
}

/// Where a press of the D-pad leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// To the target at this place in [`Scope::targets`].
    To(usize),
    /// The list has to scroll first.
    ScrollList,
    Stay,
}

/// The lowest modal window that the focus may not go below, as a place in the
/// list. Focus stays inside the highest modal window.
pub(super) fn modal_floor(windows: &[OpenWindow]) -> Option<usize> {
    windows.iter().rposition(|w| w.layer.is_modal())
}

fn best(
    from: Rect,
    dir: Dir,
    lined_up: bool,
    candidates: impl Iterator<Item = (usize, Rect)>,
) -> Option<usize> {
    // The function names its candidates by entity. Targets need not be
    // entities, so each one gets its place in the list as a stand-in.
    let name = |i: usize| u32::try_from(i).ok().and_then(Entity::from_raw_u32);
    let areas: Vec<(usize, FocusableArea)> = candidates
        .filter_map(|(i, rect)| {
            let entity = name(i + 1)?;
            let (position, size) = (rect.center(), rect.size());
            Some((
                i,
                FocusableArea {
                    entity,
                    position,
                    size,
                },
            ))
        })
        .collect();
    let origin = FocusableArea {
        entity: name(0)?,
        position: from.center(),
        size: from.size(),
    };
    let only: Vec<FocusableArea> = areas.iter().map(|a| a.1).collect();
    let config = AutoNavigationConfig {
        min_alignment_factor: if lined_up { LINED_UP } else { 0.0 },
        max_search_distance: None,
        prefer_aligned: true,
    };
    let found = find_best_candidate(&origin, dir.octant(), &only, &config)?;
    areas.iter().find(|a| a.1.entity == found).map(|a| a.0)
}

/// Whether `to` lies past the edge of `from` in this direction. Without this
/// a press to the right at the right edge of a grid could reach a target
/// below that is only a little wider.
fn is_past(from: Rect, to: Rect, dir: Dir) -> bool {
    let along = (to.center() - from.center()).dot(dir.step());
    let half = (from.half_size() * dir.step().abs()).element_sum();
    along >= half && along > 0.0
}

fn in_general_direction(from: Rect, to: Rect, dir: Dir) -> bool {
    let way = (to.center() - from.center()).normalize_or_zero();
    way.dot(dir.step()) >= GENERAL_DIRECTION
}

/// Whether a window above the target's own hides it.
fn is_covered(target: &LiveTarget, windows: &[OpenWindow]) -> bool {
    let own = windows.iter().position(|w| w.id == target.key.window);
    let above = own.map_or(0, |i| i + 1);
    windows[above..]
        .iter()
        .filter_map(|w| w.rect)
        .any(|r| r.contains(target.point()))
}

/// Whether an OpenHero window hides a part of the movie. The movie is always
/// drawn below those windows, so its part cannot be clicked there. A target of
/// an OpenHero window is no such part, because its window can come to the
/// front. Only OpenHero's windows have a `rect`.
pub(super) fn is_buried(target: &LiveTarget, windows: &[OpenWindow]) -> bool {
    let own = windows.iter().find(|w| w.id == target.key.window);
    own.is_some_and(|w| w.rect.is_none())
        && target.entity.is_none()
        && windows
            .iter()
            .filter_map(|w| w.rect)
            .any(|r| r.contains(target.point()))
}

/// The windows the focus may go to.
fn reachable<'a>(windows: &'a [OpenWindow], carrying: bool) -> Vec<&'a WindowId> {
    let floor = modal_floor(windows);
    windows
        .iter()
        .enumerate()
        .filter(|(i, w)| match floor {
            Some(modal) => *i == modal,
            None => carrying || !w.is_passive(),
        })
        .map(|(_, w)| &w.id)
        .collect()
}

/// The next target. The search looks in the same list, in the same window, in
/// the other windows, and last for the closest target in the general
/// direction.
pub(super) fn next(from: &Origin, dir: Dir, scope: &Scope) -> Step {
    let targets = scope.targets;
    let own_window = |t: &LiveTarget| t.key.window == from.key.window;
    let free = |t: &LiveTarget| {
        t.key != *from.key
            && !t.marks.ignored
            && (scope.carrying || !t.marks.drop_only)
            && !is_buried(t, scope.windows)
    };
    match &from.neighbour {
        Neighbour::Stop => return Step::Stay,
        Neighbour::To(id) => {
            let named = targets
                .iter()
                .position(|t| own_window(t) && t.key.id == *id && free(t));
            if let Some(i) = named {
                return Step::To(i);
            }
        }
        Neighbour::Auto => {}
    }
    let pick = |lined_up: bool, allow: &dyn Fn(&LiveTarget) -> bool| {
        let candidates = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| free(t) && allow(t))
            .map(|(i, t)| (i, t.rect));
        best(from.rect, dir, lined_up, candidates)
    };

    // 1. The same list. The last row of a grid can be short, so a target past
    // the edge counts there even if it is not lined up.
    if let Some(list) = from.list {
        let same = |t: &LiveTarget| own_window(t) && t.list.as_ref() == Some(list);
        if let Some(i) = pick(true, &same) {
            return Step::To(i);
        }
        if scope.list_goes_on {
            return Step::ScrollList;
        }
        if let Some(i) = pick(false, &|t| same(t) && is_past(from.rect, t.rect, dir)) {
            return Step::To(i);
        }
    }
    // 2. The same window.
    if let Some(i) = pick(true, &own_window) {
        return Step::To(i);
    }
    // 3. The other windows, unless a modal one is open.
    let windows = reachable(scope.windows, scope.carrying);
    let other = |t: &LiveTarget| {
        !own_window(t) && windows.contains(&&t.key.window) && !is_covered(t, scope.windows)
    };
    if let Some(i) = pick(true, &other) {
        return Step::To(i);
    }
    // 4. The closest one in the general direction.
    let near = |t: &LiveTarget| {
        (own_window(t) || other(t))
            && is_past(from.rect, t.rect, dir)
            && in_general_direction(from.rect, t.rect, dir)
    };
    pick(false, &near).map_or(Step::Stay, Step::To)
}

/// Repeats a held direction.
#[derive(Debug, Clone, Default)]
pub(super) struct Repeat {
    dir: Option<Dir>,
    wait: f32,
}

impl Repeat {
    /// The move for this frame, if there is one. `pressed` went down this
    /// frame. Only a direction whose press was seen here repeats.
    pub(super) fn step(
        &mut self,
        pressed: Option<Dir>,
        held: impl Fn(Dir) -> bool,
        seconds: f32,
        settings: &MenuFocusSettings,
    ) -> Option<Dir> {
        if let Some(dir) = pressed {
            self.dir = Some(dir);
            self.wait = settings.repeat_delay.max(0.0);
            return Some(dir);
        }
        let dir = self.dir?;
        if !held(dir) {
            self.dir = None;
            return None;
        }
        self.wait -= seconds;
        if self.wait > 0.0 {
            return None;
        }
        // A slow frame gives one move and not several at once.
        let every = 1.0 / settings.repeat_speed.max(0.5);
        self.wait = (self.wait + every).max(0.0);
        Some(dir)
    }

    pub(super) fn stop(&mut self) {
        self.dir = None;
    }
}
