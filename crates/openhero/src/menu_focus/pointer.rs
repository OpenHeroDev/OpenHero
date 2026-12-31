//! The pointer that the gamepad moves, and how it presses Bevy's buttons.
//!
//! Every place this module stores or returns is in physical pixels, except
//! where the name says logical. Physical pixels are what
//! `Window::physical_cursor_position` and `ComputedNode` use. Logical pixels
//! are what `Window::cursor_position` and `RustWindowFrames` use.

use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut, Tick};
use bevy::ecs::entity::EntityHashMap;
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::ui::{
    ComputedNode, FocusPolicy, OverrideClip, UiGlobalTransform, UiStack, clip_check_recursive,
};
use bevy::window::PrimaryWindow;

/// One button of the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Edge {
    pub down: bool,
    /// It went down this frame.
    pub pressed: bool,
    /// It came up this frame.
    pub released: bool,
}

impl Edge {
    pub(super) fn press(&mut self) {
        (self.down, self.pressed) = (true, true);
    }

    /// Lets go of the button, if it is down.
    pub(super) fn release(&mut self) {
        if self.down {
            (self.down, self.released) = (false, true);
        }
    }

    fn next_frame(&mut self) {
        (self.pressed, self.released) = (false, false);
    }
}

/// The pointer that all windows share. While the player uses the mouse, its
/// helper functions return the mouse, so a window asks only here.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub(crate) struct MenuPointer {
    /// The gamepad has the pointer, and the real mouse counts for nothing.
    pub(super) pad: bool,
    /// Where it is, in physical pixels. Nowhere while no target is there.
    pub(super) at: Option<Vec2>,
    pub(super) left: Edge,
    pub(super) right: Edge,
    /// Notches of the wheel this frame, up positive.
    pub(super) wheel: f32,
    pub(super) stick: Vec2,
    pub(super) carrying: bool,
    pub(super) cancelled: bool,
    /// The node of the target it stands on, if that has an `Interaction`.
    pub(super) node: Option<Entity>,
    /// Where the free pointer is, in physical pixels, while it is on.
    pub(super) free: Option<Vec2>,
    /// The focus is on a part of the movie. No button of Bevy is meant, even
    /// if one lies over that part.
    pub(super) on_movie: bool,
}

impl MenuPointer {
    pub(super) fn next_frame(&mut self) {
        self.left.next_frame();
        self.right.next_frame();
        (self.wheel, self.cancelled) = (0.0, false);
    }

    /// Whether the gamepad has the pointer now.
    pub(crate) fn is_pad(&self) -> bool {
        self.pad
    }

    /// Whether the mouse cursor should be hidden for the menu focus.
    pub(crate) fn hides_mouse(&self) -> bool {
        self.pad
    }

    /// The pointer or the mouse in physical pixels. It takes the place of
    /// `window.physical_cursor_position()`.
    pub(crate) fn cursor_physical(&self, window: &Window) -> Option<Vec2> {
        if self.pad {
            self.at
        } else {
            window.physical_cursor_position()
        }
    }

    /// The pointer or the mouse in logical pixels. It takes the place of
    /// `window.cursor_position()`.
    pub(crate) fn cursor_logical(&self, window: &Window) -> Option<Vec2> {
        if self.pad {
            self.at.map(|at| at / window.scale_factor())
        } else {
            window.cursor_position()
        }
    }

    /// The gamepad's own button, or `None` while the mouse is in use.
    fn edge(&self, button: MouseButton) -> Option<Edge> {
        self.pad.then(|| match button {
            MouseButton::Left => self.left,
            MouseButton::Right => self.right,
            _ => Edge::default(),
        })
    }

    /// Takes the place of `mouse.pressed(button)`.
    pub(crate) fn pressed(&self, mouse: &ButtonInput<MouseButton>, button: MouseButton) -> bool {
        self.edge(button)
            .map_or_else(|| mouse.pressed(button), |e| e.down)
    }

    /// Takes the place of `mouse.just_pressed(button)`.
    pub(crate) fn just_pressed(
        &self,
        mouse: &ButtonInput<MouseButton>,
        button: MouseButton,
    ) -> bool {
        self.edge(button)
            .map_or_else(|| mouse.just_pressed(button), |e| e.pressed)
    }

    /// Takes the place of `mouse.just_released(button)`.
    pub(crate) fn just_released(
        &self,
        mouse: &ButtonInput<MouseButton>,
        button: MouseButton,
    ) -> bool {
        self.edge(button)
            .map_or_else(|| mouse.just_released(button), |e| e.released)
    }

    /// Takes the place of the wheel's resource. The right stick turns the
    /// wheel in whole lines.
    pub(crate) fn scroll(&self, wheel: &AccumulatedMouseScroll) -> AccumulatedMouseScroll {
        if self.pad {
            AccumulatedMouseScroll {
                unit: MouseScrollUnit::Line,
                delta: Vec2::new(0.0, self.wheel),
            }
        } else {
            *wheel
        }
    }

    /// The right stick, up positive. It is centred unless the gamepad has the
    /// pointer. A window that uses it sets `WindowTraits::own_stick`.
    pub(crate) fn stick(&self) -> Vec2 {
        self.stick
    }

    /// Whether the player carries an item with the D-pad.
    pub(crate) fn is_carrying(&self) -> bool {
        self.carrying
    }

    /// Whether a drag was cancelled this frame. The left button also comes up
    /// in this frame, at the place where the drag began.
    pub(crate) fn was_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Where the free pointer is, in physical pixels, while it is on.
    pub(crate) fn free(&self) -> Option<Vec2> {
        self.free
    }

    /// Turns the free pointer on and moves it, or turns it off.
    pub(crate) fn set_free(&mut self, at: Option<Vec2>) {
        self.free = at;
    }
}

/// The pointer and the real mouse together, as one system parameter. It works
/// without the plugin too, and is then the mouse.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct MenuHand<'w, 's> {
    pointer: Option<Res<'w, MenuPointer>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    wheel: Res<'w, AccumulatedMouseScroll>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

impl MenuHand<'_, '_> {
    /// In physical pixels.
    pub(crate) fn cursor_physical(&self) -> Option<Vec2> {
        let window = self.windows.single().ok()?;
        match self.pointer.as_deref() {
            Some(pointer) => pointer.cursor_physical(window),
            None => window.physical_cursor_position(),
        }
    }

    /// In logical pixels.
    pub(crate) fn cursor_logical(&self) -> Option<Vec2> {
        let window = self.windows.single().ok()?;
        match self.pointer.as_deref() {
            Some(pointer) => pointer.cursor_logical(window),
            None => window.cursor_position(),
        }
    }

    pub(crate) fn pressed(&self, button: MouseButton) -> bool {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.pressed(&self.mouse, button),
            None => self.mouse.pressed(button),
        }
    }

    pub(crate) fn just_pressed(&self, button: MouseButton) -> bool {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.just_pressed(&self.mouse, button),
            None => self.mouse.just_pressed(button),
        }
    }

    pub(crate) fn just_released(&self, button: MouseButton) -> bool {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.just_released(&self.mouse, button),
            None => self.mouse.just_released(button),
        }
    }

    pub(crate) fn scroll(&self) -> AccumulatedMouseScroll {
        match self.pointer.as_deref() {
            Some(pointer) => pointer.scroll(&self.wheel),
            None => *self.wheel,
        }
    }

    pub(crate) fn stick(&self) -> Vec2 {
        self.pointer.as_deref().map_or(Vec2::ZERO, |p| p.stick())
    }
}

/// What the nodes' `Interaction` was before Bevy's own mouse check, and which
/// nodes this module has set.
#[derive(Resource, Default)]
pub(super) struct KeptInteractions {
    before: EntityHashMap<(Interaction, Tick)>,
    pressed: Vec<Entity>,
    lit: Vec<Entity>,
}

/// Runs before Bevy's mouse check. It notes every `Interaction`, or clears
/// the ones the gamepad set once the mouse is in use again.
pub(super) fn keep_interactions(
    pointer: Res<MenuPointer>,
    mut kept: ResMut<KeptInteractions>,
    mut nodes: Query<(Entity, &mut Interaction)>,
) {
    let kept = &mut *kept;
    kept.before.clear();
    if pointer.pad {
        let now = nodes.iter_mut();
        kept.before
            .extend(now.map(|(e, i)| (e, (*i, i.last_changed()))));
        return;
    }
    kept.pressed.clear();
    for entity in kept.lit.drain(..) {
        if let Ok((_, mut interaction)) = nodes.get_mut(entity) {
            interaction.set_if_neq(Interaction::None);
        }
    }
}

/// The nodes under the pointer, as Bevy's mouse check finds them: from the
/// highest down to the first one that lets nothing through.
fn under(
    at: Vec2,
    stack: &UiStack,
    places: &Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&FocusPolicy>,
    )>,
    clips: &Query<(&ComputedNode, &UiGlobalTransform, &Node)>,
    parents: &Query<&ChildOf, Without<OverrideClip>>,
) -> Vec<Entity> {
    let mut found = Vec::new();
    for entity in stack.uinodes.iter().rev().copied() {
        let Ok((node, place, seen, policy)) = places.get(entity) else {
            continue;
        };
        if !seen.get()
            || !node.contains_point(*place, at)
            || !clip_check_recursive(at, entity, clips, parents)
        {
            continue;
        }
        found.push(entity);
        if policy.is_none_or(|p| *p == FocusPolicy::Block) {
            break;
        }
    }
    found
}

/// Runs after Bevy's mouse check and gives the buttons the state the gamepad's
/// pointer means. A button counts as changed only when its state differs from
/// the frame before, so a press reaches `Changed<Interaction>` once.
pub(super) fn set_interactions(
    pointer: Res<MenuPointer>,
    mut kept: ResMut<KeptInteractions>,
    stack: Option<Res<UiStack>>,
    mut nodes: Query<(Entity, &mut Interaction)>,
    places: Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&FocusPolicy>,
    )>,
    clips: Query<(&ComputedNode, &UiGlobalTransform, &Node)>,
    parents: Query<&ChildOf, Without<OverrideClip>>,
) {
    if !pointer.pad {
        return;
    }
    let kept = &mut *kept;
    let hovered = match (pointer.node, pointer.at, stack.as_deref()) {
        (Some(node), _, _) => vec![node],
        (None, Some(at), Some(stack)) if !pointer.on_movie => {
            under(at, stack, &places, &clips, &parents)
        }
        _ => Vec::new(),
    };
    if pointer.left.pressed {
        kept.pressed.clone_from(&hovered);
    } else if !pointer.left.down {
        kept.pressed.clear();
    } else {
        // The window ended this press itself.
        let before = &kept.before;
        kept.pressed.retain(|e| {
            before
                .get(e)
                .is_some_and(|(was, _)| *was == Interaction::Pressed)
        });
    }
    kept.lit.clear();
    for (entity, mut interaction) in &mut nodes {
        let want = if kept.pressed.contains(&entity) {
            Interaction::Pressed
        } else if hovered.contains(&entity) {
            Interaction::Hovered
        } else {
            Interaction::None
        };
        if want != Interaction::None {
            kept.lit.push(entity);
        }
        match kept.before.get(&entity) {
            Some((was, changed)) if *was == want => {
                // Bevy may have changed it for the resting mouse. Its state
                // and the time of its last real change are put back.
                if interaction.last_changed() != *changed {
                    *interaction.bypass_change_detection() = want;
                    interaction.set_last_changed(*changed);
                }
            }
            _ => {
                interaction.set_if_neq(want);
            }
        }
    }
}
