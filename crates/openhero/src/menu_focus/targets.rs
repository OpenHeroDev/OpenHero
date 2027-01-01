//! The buttons, slots and rows that the focus can go to.
//!
//! A Bevy node becomes a target with a [`MenuTarget`] component. A window that
//! has no node for a part reports it with [`MenuTargets::report`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedNode, UiGlobalTransform};

use super::nav::Dir;
use super::windows::{MenuWindows, WindowId};

/// The name of a list, a tab or a target. Copies of it are cheap.
pub(crate) type Name = Arc<str>;

/// What a button does to a target, in the player's words, such as "Sell". The
/// hint bar shows it.
pub(crate) type Label = Cow<'static, str>;

/// What a target is called inside its window. It comes from the content, such
/// as `bag/12` for the twelfth slot. It must not come from the entity, because
/// a window that redraws makes new entities.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TargetId(Name);

impl TargetId {
    /// A target of a list, by its number or its name there.
    pub(crate) fn of(list: &str, item: impl std::fmt::Display) -> Self {
        Self(format!("{list}/{item}").into())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for TargetId {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl From<String> for TargetId {
    fn from(name: String) -> Self {
        Self(name.into())
    }
}

/// A target and its window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TargetKey {
    pub window: WindowId,
    pub id: TargetId,
}

/// What the buttons do to a target. A button without a label does nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Actions {
    /// A, the left click.
    pub click: Option<Label>,
    /// X, the right click.
    pub second: Option<Label>,
    /// Y, the list of options.
    pub options: Option<Label>,
    /// It can be picked up. A does that at once if there is no click
    /// ([`Actions::lifts`]). Otherwise the player holds A and presses the
    /// D-pad.
    pub drag: bool,
    /// It is a text field, so A also opens the on-screen keyboard.
    pub text: bool,
    /// It is a slider or a value. The D-pad changes it along this axis, and
    /// moves the focus along the other one.
    pub adjust: Option<Axis>,
}

impl Actions {
    /// Whether a press of A picks the target up. A click would do nothing
    /// there, so the player does not have to hold the button.
    pub(crate) fn lifts(&self) -> bool {
        self.drag && self.click.is_none()
    }
}

/// The two ways a list or a slider can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Across,
    Down,
}

impl Axis {
    pub(crate) fn has(self, dir: Dir) -> bool {
        dir.is_vertical() == (self == Axis::Down)
    }
}

/// Where the D-pad leads from a target in one direction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Neighbour {
    /// The search decides.
    #[default]
    Auto,
    /// Nowhere.
    Stop,
    /// To this target of the same window. The search decides while that
    /// target is not there.
    To(TargetId),
}

/// What a window wants to be different about a target.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Marks {
    /// The focus never goes here.
    pub ignored: bool,
    /// The focus starts here when the window or the tab opens.
    pub first: bool,
    /// B is sent to the window as [`super::MenuAct::TargetCancel`], and
    /// closes nothing.
    pub own_cancel: bool,
    /// The window shows its own list for Y. Without this mark the shared list
    /// of options opens.
    pub own_options: bool,
    /// It only takes a dropped item, so the focus can reach it only while the
    /// player carries one.
    pub drop_only: bool,
    /// It belongs to the window's edge, as the bar for its size does. The
    /// focus goes there only when the player moves it there.
    pub aside: bool,
    pub up: Neighbour,
    pub down: Neighbour,
    pub left: Neighbour,
    pub right: Neighbour,
}

impl Marks {
    pub(crate) fn neighbour(&self, dir: Dir) -> &Neighbour {
        match dir {
            Dir::Up => &self.up,
            Dir::Down => &self.down,
            Dir::Left => &self.left,
            Dir::Right => &self.right,
        }
    }
}

/// Makes a Bevy node a target. The node's own place and visibility count, so
/// a window only has to add this when it spawns the node.
#[derive(Component, Debug, Clone, PartialEq)]
pub(crate) struct MenuTarget {
    pub key: TargetKey,
    /// The list or grid it belongs to. The search stays in the list first.
    pub list: Option<Name>,
    pub actions: Actions,
    pub marks: Marks,
    /// Where the pointer stands in it, as a part of its size. The middle is
    /// (0.5, 0.5).
    pub aim: Vec2,
}

impl MenuTarget {
    /// A target that A clicks.
    pub(crate) fn new(window: impl Into<WindowId>, id: impl Into<TargetId>) -> Self {
        Self {
            key: TargetKey {
                window: window.into(),
                id: id.into(),
            },
            list: None,
            actions: Actions {
                click: Some("Select".into()),
                ..default()
            },
            marks: Marks::default(),
            aim: Vec2::splat(0.5),
        }
    }

    pub(crate) fn in_list(mut self, list: &str) -> Self {
        self.list = Some(list.into());
        self
    }

    /// The name of what A does.
    pub(crate) fn click(mut self, label: impl Into<Label>) -> Self {
        self.actions.click = Some(label.into());
        self
    }

    /// A does nothing here.
    pub(crate) fn no_click(mut self) -> Self {
        self.actions.click = None;
        self
    }

    /// The name of what X does.
    pub(crate) fn second(mut self, label: impl Into<Label>) -> Self {
        self.actions.second = Some(label.into());
        self
    }

    /// The name of what Y does.
    pub(crate) fn options(mut self, label: impl Into<Label>) -> Self {
        self.actions.options = Some(label.into());
        self
    }

    pub(crate) fn drag(mut self) -> Self {
        self.actions.drag = true;
        self
    }

    /// A text field.
    pub(crate) fn text(mut self) -> Self {
        self.actions.text = true;
        self
    }

    /// A slider or a value. A click would set it to where the pointer stands,
    /// so A does nothing.
    pub(crate) fn adjust(mut self, axis: Axis) -> Self {
        self.actions.adjust = Some(axis);
        self.actions.click = None;
        self
    }

    pub(crate) fn ignored(mut self) -> Self {
        self.marks.ignored = true;
        self
    }

    pub(crate) fn first(mut self) -> Self {
        self.marks.first = true;
        self
    }

    pub(crate) fn own_cancel(mut self) -> Self {
        self.marks.own_cancel = true;
        self
    }

    pub(crate) fn own_options(mut self) -> Self {
        self.marks.own_options = true;
        self
    }

    pub(crate) fn drop_only(mut self) -> Self {
        self.marks.drop_only = true;
        self
    }

    pub(crate) fn aside(mut self) -> Self {
        self.marks.aside = true;
        self
    }

    pub(crate) fn neighbour(mut self, dir: Dir, to: Neighbour) -> Self {
        *match dir {
            Dir::Up => &mut self.marks.up,
            Dir::Down => &mut self.marks.down,
            Dir::Left => &mut self.marks.left,
            Dir::Right => &mut self.marks.right,
        } = to;
        self
    }

    /// Where the pointer stands, as a part of the target's size.
    pub(crate) fn aim(mut self, x: f32, y: f32) -> Self {
        self.aim = Vec2::new(x, y);
        self
    }
}

/// Tells that a list goes on beyond the rows it shows, for a list that draws
/// only those rows. It can be put on any node of the window. A list whose
/// hidden rows exist as clipped nodes does not need it.
#[derive(Component, Debug, Clone, PartialEq)]
pub(crate) struct MenuList {
    pub window: WindowId,
    pub list: Name,
    pub axis: Axis,
    /// There are rows before the first one shown.
    pub before: bool,
    /// There are rows after the last one shown.
    pub after: bool,
}

impl MenuList {
    /// Whether the list goes on in this direction.
    pub(super) fn goes_on(&self, dir: Dir) -> bool {
        self.axis.has(dir)
            && if dir.sign() < 0 {
                self.before
            } else {
                self.after
            }
    }
}

/// How a whole window behaves.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WindowTraits {
    /// The open tab or page. The focus remembers its place on each one.
    pub page: Option<Name>,
    /// The window uses the right stick itself, for a character preview or a
    /// map. It reads [`super::MenuPointer::stick`], and no wheel is sent.
    pub own_stick: bool,
    /// LB and RB do something here. This is for the hint bar.
    pub has_tabs: bool,
    /// LT and RT do something here. This is for the hint bar.
    pub has_pages: bool,
    /// What X does for the whole window, in place of the right click on a
    /// target. The window gets [`super::MenuAct::Second`].
    pub second: Option<Label>,
}

/// A target as it is on the screen this frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LiveTarget {
    pub key: TargetKey,
    pub list: Option<Name>,
    /// Its whole place in physical pixels, also the part that is cut off.
    pub rect: Rect,
    /// What its list or window shows of it, in physical pixels.
    pub clip: Option<Rect>,
    pub actions: Actions,
    pub marks: Marks,
    pub aim: Vec2,
    /// The Bevy node, if it is one.
    pub entity: Option<Entity>,
    /// The node has an `Interaction`, so a press reaches it even while it is
    /// scrolled out of view.
    pub interacts: bool,
}

impl LiveTarget {
    fn aimed(&self) -> Vec2 {
        self.rect.min + self.rect.size() * self.aim
    }

    /// Where the pointer stands on it, in physical pixels.
    pub(crate) fn point(&self) -> Vec2 {
        match self.clip {
            Some(clip) => self.aimed().clamp(clip.min, clip.max.max(clip.min)),
            None => self.aimed(),
        }
    }

    /// Whether the player can see the part that the pointer stands on.
    pub(crate) fn is_shown(&self) -> bool {
        self.clip.is_none_or(|c| c.contains(self.aimed()))
    }

    /// How far the content has to move, in physical pixels, for the target to
    /// be in full view. A target larger than the view shows its start.
    pub(crate) fn out_of_view(&self) -> Option<Vec2> {
        let clip = self.clip?;
        let along = |min: f32, max: f32, from: f32, to: f32| {
            if min < from || max - min > to - from {
                from - min
            } else if max > to {
                to - max
            } else {
                0.0
            }
        };
        let (r, c) = (self.rect, clip);
        let by = Vec2::new(
            along(r.min.x, r.max.x, c.min.x, c.max.x),
            along(r.min.y, r.max.y, c.min.y, c.max.y),
        );
        // Layout rounds to whole pixels.
        (by.abs().max_element() > 1.0).then_some(by)
    }
}

/// A target that is not a Bevy node, such as a part of a Flash window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reported {
    pub target: MenuTarget,
    /// Its place in physical pixels.
    pub rect: Rect,
    /// What is shown of it, in physical pixels, if its list cuts it off.
    pub clip: Option<Rect>,
}

/// Everything the windows reported.
#[derive(Resource, Debug, Default)]
pub(crate) struct MenuTargets {
    pub(super) live: Vec<LiveTarget>,
    pub(super) lists: Vec<MenuList>,
    reported: HashMap<WindowId, (Vec<Reported>, Vec<MenuList>)>,
    traits: HashMap<WindowId, WindowTraits>,
}

impl MenuTargets {
    /// Gives the parts of a window that are not Bevy nodes. They replace the
    /// ones given before, and stay until the next call or until the window
    /// closes. The window of each target has to be `window`.
    pub(crate) fn report(&mut self, window: impl Into<WindowId>, parts: Vec<Reported>) {
        self.reported.entry(window.into()).or_default().0 = parts;
    }

    /// The same for the lists that go on beyond what they show.
    pub(crate) fn report_lists(&mut self, window: impl Into<WindowId>, lists: Vec<MenuList>) {
        self.reported.entry(window.into()).or_default().1 = lists;
    }

    /// Says how a window behaves. It stays until the next call or until the
    /// window closes.
    pub(crate) fn set_traits(&mut self, window: impl Into<WindowId>, traits: WindowTraits) {
        self.traits.insert(window.into(), traits);
    }

    pub(crate) fn traits(&self, window: &WindowId) -> Option<&WindowTraits> {
        self.traits.get(window)
    }

    /// The targets on the screen, sorted by window and place.
    pub(crate) fn live(&self) -> &[LiveTarget] {
        &self.live
    }

    pub(crate) fn find(&self, key: &TargetKey) -> Option<&LiveTarget> {
        self.live.iter().find(|t| t.key == *key)
    }

    pub(super) fn list_goes_on(&self, target: &LiveTarget, dir: Dir) -> bool {
        self.lists.iter().any(|l| {
            l.window == target.key.window && Some(&l.list) == target.list.as_ref() && l.goes_on(dir)
        })
    }

    pub(super) fn forget(&mut self, closed: &[WindowId]) {
        for id in closed {
            self.reported.remove(id);
            self.traits.remove(id);
        }
    }

    /// Puts the targets of the open windows together with the reported ones.
    pub(super) fn gather(
        &mut self,
        windows: &MenuWindows,
        nodes: impl Iterator<Item = LiveTarget>,
        lists: impl Iterator<Item = MenuList>,
    ) {
        let is_open = |id: &WindowId| windows.is_open(id.as_str());
        self.live.clear();
        self.live.extend(nodes.filter(|t| is_open(&t.key.window)));
        self.lists.clear();
        self.lists.extend(lists.filter(|l| is_open(&l.window)));
        for (window, (parts, lists)) in &self.reported {
            if !is_open(window) {
                continue;
            }
            self.live.extend(parts.iter().map(|p| LiveTarget {
                key: p.target.key.clone(),
                list: p.target.list.clone(),
                rect: p.rect,
                clip: p.clip,
                actions: p.target.actions.clone(),
                marks: p.target.marks.clone(),
                aim: p.target.aim,
                entity: None,
                interacts: false,
            }));
            self.lists.extend(lists.iter().cloned());
        }
        // Bevy gives the nodes in no fixed order. A fixed one keeps the choice
        // between two equally good targets the same from frame to frame.
        self.live.sort_by(|a, b| {
            a.key
                .window
                .as_str()
                .cmp(b.key.window.as_str())
                .then(a.rect.min.y.total_cmp(&b.rect.min.y))
                .then(a.rect.min.x.total_cmp(&b.rect.min.x))
        });
    }
}

/// Reads the nodes that are targets now. Their places come from the last
/// frame's layout, which is also what the player sees and what Bevy's own
/// mouse check uses.
pub(super) fn collect(
    mut targets: ResMut<MenuTargets>,
    windows: Res<MenuWindows>,
    nodes: Query<(
        Entity,
        &MenuTarget,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&CalculatedClip>,
        Has<Interaction>,
    )>,
    lists: Query<(&MenuList, Option<&InheritedVisibility>)>,
) {
    targets.forget(windows.closed());
    if windows.list().is_empty() {
        targets.live.clear();
        targets.lists.clear();
        return;
    }
    let live = nodes
        .iter()
        .filter(|(_, _, node, _, seen, ..)| seen.get() && node.size().min_element() > 0.0)
        .map(
            |(entity, target, node, place, _, clip, interacts)| LiveTarget {
                key: target.key.clone(),
                list: target.list.clone(),
                rect: Rect::from_center_size(place.translation, node.size()),
                clip: clip.map(|c| c.clip),
                actions: target.actions.clone(),
                marks: target.marks.clone(),
                aim: target.aim,
                entity: Some(entity),
                interacts,
            },
        );
    let lists = lists
        .iter()
        .filter(|(_, seen)| seen.is_none_or(|s| s.get()))
        .map(|(list, _)| list.clone());
    targets.gather(&windows, live, lists);
}
