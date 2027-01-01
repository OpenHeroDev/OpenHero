//! The galaxy map on a gamepad.
//!
//! The focus goes to the regions, the places, the landing zones and the
//! buttons of the map. A presses the one with the focus. The right stick zooms
//! the galaxy, and B zooms it out before it goes back or closes the map. The
//! free pointer works as the mouse does, in `flash::input::map_pointer`.
//!
//! With `OPENHERO_FLASH_GALAXY_MAP=1` SWTOR's own movie shows the map, and
//! `flash.rs` has its parts.

use bevy::prelude::*;

use super::{
    MenuAct, MenuFocus, MenuFocusSet, MenuPointer, MenuPress, MenuTarget, MenuTargets, Name,
    Reported, TargetId, WindowTraits, ids,
};
use crate::flash::galaxy_map::{MapTarget, MapTargetId, MapTargetKind, MapView, MapWindow};
use crate::flash::input::PadOnMap;

/// Notches a second that the right stick zooms the map by.
const ZOOM_SPEED: f32 = 4.0;
/// The most notches the galaxy can be zoomed in.
const ZOOM_NOTCHES: f32 = 3.0;

pub(super) struct GalaxyMapPadPlugin;

impl Plugin for GalaxyMapPadPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PadOnMap>().add_systems(
            PreUpdate,
            (
                report.before(super::windows::collect),
                act.after(super::close_windows),
            )
                .in_set(MenuFocusSet::Read),
        );
    }
}

/// What the focus calls a part of the map. It comes from the part's own id, so
/// the focus stays on a place while the map moves.
fn name_of(id: &MapTargetId) -> TargetId {
    TargetId::of("map", format_args!("{id:?}"))
}

/// The page of the window. The focus remembers its place on the galaxy while
/// the player looks at a planet.
fn page_of(view: MapView) -> Name {
    match view {
        MapView::Galaxy { .. } => "galaxy".into(),
        MapView::Place { area, .. } => format!("place/{area}").into(),
    }
}

/// Turns the parts of the map into targets.
fn targets_of(view: MapView, parts: Vec<MapTarget>) -> Vec<Reported> {
    let (zoomed, moving) = match view {
        MapView::Galaxy { zoomed, moving } => (zoomed, moving),
        MapView::Place { .. } => (false, false),
    };
    let convert = |part: MapTarget| {
        let mut target = MenuTarget::new(ids::GALAXY_MAP, name_of(&part.id));
        target = match (part.id, part.kind) {
            (MapTargetId::Travel, _) => target.click("Travel").first(),
            // B does the same from everywhere.
            (MapTargetId::Exit, _) => target.ignored(),
            (_, MapTargetKind::Region) => target.click("Zoom in"),
            (_, MapTargetKind::Place) => target.click("Show"),
            _ => target,
        };
        if part.disabled || moving {
            // By the time of a press the part would be elsewhere.
            target = target.no_click();
        }
        if zoomed {
            // B zooms out before it closes the map.
            target = target.own_cancel();
        }
        Reported {
            target,
            rect: part.rect,
            clip: None,
        }
    };
    parts.into_iter().map(convert).collect()
}

/// Reports the parts of the map. It runs before the windows are collected, as
/// `flash.rs` does it for the movie.
fn report(map: Option<Res<MapWindow>>, mut targets: ResMut<MenuTargets>) {
    let Some(map) = map else { return };
    let Some(view) = map.view() else { return };
    targets.report(ids::GALAXY_MAP, targets_of(view, map.targets()));
    targets.set_traits(
        ids::GALAXY_MAP,
        WindowTraits {
            page: Some(page_of(view)),
            own_stick: true,
            ..default()
        },
    );
}

/// The right stick's way to the next notch.
#[derive(Debug, Default)]
struct Turn(f32);

impl Turn {
    /// The notch that the stick zooms by now, if any. The first one comes at
    /// once.
    fn step(&mut self, tilt: f32, seconds: f32) -> Option<f32> {
        if tilt == 0.0 {
            self.0 = 0.0;
            return None;
        }
        let way = tilt.signum();
        if self.0 == 0.0 || self.0.signum() != way {
            self.0 = way;
        } else {
            self.0 += tilt * ZOOM_SPEED * seconds;
        }
        if self.0.abs() < 1.0 {
            return None;
        }
        // Not to nothing, which would start over with a notch at once.
        self.0 = way * f32::EPSILON;
        Some(way)
    }
}

/// Does what the gamepad asked of the map. It runs after the focus has moved
/// and before `flash::input::map_pointer` hands the pointer on.
#[allow(clippy::too_many_arguments)]
fn act(
    map: Option<ResMut<MapWindow>>,
    time: Res<Time<Real>>,
    focus: Res<MenuFocus>,
    pointer: Res<MenuPointer>,
    targets: Res<MenuTargets>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut on_map: ResMut<PadOnMap>,
    mut presses: MessageReader<MenuPress>,
    mut turn: Local<Turn>,
) {
    let has_focus = focus.window().is_some_and(|w| *w == *ids::GALAXY_MAP);
    let Some(mut map) = map.filter(|map| map.is_open() && has_focus) else {
        on_map.set_if_neq(PadOnMap(false));
        presses.clear();
        *turn = Turn::default();
        return;
    };
    let target = focus
        .target()
        .filter(|_| pointer.is_pad() && pointer.free().is_none())
        .and_then(|key| targets.find(key));
    on_map.set_if_neq(PadOnMap(target.is_some()));
    for press in presses.read() {
        if press.is_for(ids::GALAXY_MAP) && press.act == MenuAct::TargetCancel {
            map.zoom(-ZOOM_NOTCHES);
        }
    }
    if let Some(target) = target.filter(|t| t.actions.click.is_some())
        && pointer.just_pressed(&mouse, MouseButton::Left)
    {
        let all = map.targets();
        if let Some(part) = all.iter().find(|part| name_of(&part.id) == target.key.id) {
            map.activate(&part.id);
        }
    }
    let seconds = time.delta_secs().min(0.25);
    if pointer.free().is_none()
        && let Some(notch) = turn.step(pointer.stick().y, seconds)
    {
        map.zoom(notch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: MapTargetId, kind: MapTargetKind) -> MapTarget {
        MapTarget {
            id,
            label: String::new(),
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            disabled: false,
            kind,
        }
    }

    fn place() -> MapTarget {
        part(MapTargetId::Place(7), MapTargetKind::Place)
    }

    fn galaxy(zoomed: bool, moving: bool) -> MapView {
        MapView::Galaxy { zoomed, moving }
    }

    #[test]
    fn b_zooms_out_only_where_the_galaxy_is_enlarged() {
        let cancels = |view| targets_of(view, vec![place()])[0].target.marks.own_cancel;
        assert!(cancels(galaxy(true, false)));
        assert!(!cancels(galaxy(false, false)));
        assert!(!cancels(MapView::Place {
            area: 7,
            zone: None
        }));
    }

    #[test]
    fn a_moving_map_keeps_its_targets_and_takes_no_press() {
        let still = &targets_of(galaxy(true, false), vec![place()])[0].target;
        let moving = &targets_of(galaxy(true, true), vec![place()])[0].target;
        assert_eq!(still.key, moving.key);
        assert!(still.actions.click.is_some() && moving.actions.click.is_none());
    }

    #[test]
    fn a_disabled_travel_button_keeps_the_focus_and_offers_nothing() {
        let view = MapView::Place {
            area: 7,
            zone: Some(7),
        };
        let mut travel = part(MapTargetId::Travel, MapTargetKind::Button);
        travel.disabled = true;
        let exit = part(MapTargetId::Exit, MapTargetKind::Button);
        let all = targets_of(view, vec![travel, exit]);
        assert!(all[0].target.marks.first);
        assert_eq!(all[0].target.actions, Default::default());
        assert!(all[1].target.marks.ignored);
    }

    #[test]
    fn two_parts_never_share_a_name() {
        // A planet and its landing zone have the same id.
        let ids = [
            MapTargetId::Place(7),
            MapTargetId::Zone(7),
            MapTargetId::Region(7),
            MapTargetId::Region(-7),
        ];
        let names: std::collections::HashSet<_> = ids.iter().map(name_of).collect();
        assert_eq!(names.len(), ids.len());
    }

    #[test]
    fn the_right_stick_zooms_in_steps() {
        let mut turn = Turn::default();
        assert_eq!(turn.step(1.0, 0.1), Some(1.0));
        assert_eq!(turn.step(1.0, 0.1), None);
        assert_eq!(turn.step(1.0, 0.2), Some(1.0));
        assert_eq!(turn.step(-0.5, 0.1), Some(-1.0));
        assert_eq!(turn.step(0.0, 0.1), None);
    }
}
