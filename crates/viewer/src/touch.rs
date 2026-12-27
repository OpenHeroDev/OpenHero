//! Turns touch screen taps into left clicks.
//!
//! On X11, winit moves the cursor to the first finger but drops the button
//! press that X makes out of the touch, and reports a touch instead. The game
//! reads only mouse buttons, so without this a tap points at a button and
//! never presses it. SteamOS's Game Mode runs games on X11, and it passes
//! touches on unchanged when Steam asks it to.

use std::collections::HashSet;

use bevy::input::ButtonState;
use bevy::input::InputSystems;
use bevy::input::mouse::MouseButtonInput;
use bevy::input::touch::{TouchInput, TouchPhase};
use bevy::prelude::*;

/// How far the cursor may be from the finger, in points, for a tap to click.
/// Where the platform does not move the cursor to the finger, a click would
/// land on whatever the cursor was last over.
const REACH: f32 = 2.0;

/// The fingers on the screen, and the one that holds the left button.
#[derive(Default)]
struct Fingers {
    down: HashSet<u64>,
    holding: Option<u64>,
}

/// Sends a left mouse button press and release for the first finger down.
pub struct TouchClickPlugin;

impl Plugin for TouchClickPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreUpdate, touch_clicks.before(InputSystems));
    }
}

fn touch_clicks(
    mut touches: MessageReader<TouchInput>,
    mut clicks: MessageWriter<MouseButtonInput>,
    windows: Query<&Window>,
    mut fingers: Local<Fingers>,
) {
    if touches.is_empty() {
        return;
    }
    let batch: Vec<&TouchInput> = touches.read().collect();
    for (i, touch) in batch.iter().enumerate() {
        let state = match touch.phase {
            TouchPhase::Started => {
                let first = fingers.down.is_empty();
                fingers.down.insert(touch.id);
                // The window holds the cursor's place at the end of the
                // frame, so it is compared with the finger's last one.
                let last = batch[i..]
                    .iter()
                    .rfind(|t| t.id == touch.id)
                    .map_or(touch.position, |t| t.position);
                let under_cursor = windows
                    .get(touch.window)
                    .ok()
                    .and_then(Window::cursor_position)
                    .is_some_and(|cursor| cursor.distance(last) <= REACH);
                if !first || !under_cursor {
                    continue;
                }
                fingers.holding = Some(touch.id);
                ButtonState::Pressed
            }
            TouchPhase::Moved => continue,
            TouchPhase::Ended | TouchPhase::Canceled => {
                fingers.down.remove(&touch.id);
                if fingers.holding != Some(touch.id) {
                    continue;
                }
                fingers.holding = None;
                ButtonState::Released
            }
        };
        clicks.write(MouseButtonInput {
            button: MouseButton::Left,
            state,
            window: touch.window,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::InputPlugin;

    fn app_with_cursor(at: Option<Vec2>) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((InputPlugin, TouchClickPlugin));
        let mut window = Window::default();
        window.set_cursor_position(at);
        let window = app.world_mut().spawn(window).id();
        (app, window)
    }

    fn touch(app: &mut App, window: Entity, id: u64, phase: TouchPhase, position: Vec2) {
        app.world_mut().write_message(TouchInput {
            phase,
            position,
            window,
            force: None,
            id,
        });
    }

    fn left(app: &App) -> (bool, bool, bool) {
        let mouse = app.world().resource::<ButtonInput<MouseButton>>();
        (
            mouse.just_pressed(MouseButton::Left),
            mouse.pressed(MouseButton::Left),
            mouse.just_released(MouseButton::Left),
        )
    }

    const AT: Vec2 = Vec2::new(300.0, 200.0);

    #[test]
    fn a_tap_presses_and_releases_the_left_button() {
        let (mut app, window) = app_with_cursor(Some(AT));
        touch(&mut app, window, 7, TouchPhase::Started, AT);
        app.update();
        assert_eq!(left(&app), (true, true, false));
        app.update();
        assert_eq!(left(&app), (false, true, false));
        touch(&mut app, window, 7, TouchPhase::Ended, AT);
        app.update();
        assert_eq!(left(&app), (false, false, true));
    }

    #[test]
    fn a_tap_within_one_frame_still_clicks() {
        let (mut app, window) = app_with_cursor(Some(AT));
        touch(&mut app, window, 7, TouchPhase::Started, AT - 30.0);
        touch(&mut app, window, 7, TouchPhase::Moved, AT);
        touch(&mut app, window, 7, TouchPhase::Ended, AT);
        app.update();
        assert_eq!(left(&app), (true, false, true));
    }

    #[test]
    fn only_the_first_finger_clicks() {
        let (mut app, window) = app_with_cursor(Some(AT));
        touch(&mut app, window, 1, TouchPhase::Started, AT);
        app.update();
        touch(&mut app, window, 2, TouchPhase::Started, AT);
        touch(&mut app, window, 2, TouchPhase::Ended, AT);
        app.update();
        assert_eq!(left(&app), (false, true, false));
        touch(&mut app, window, 1, TouchPhase::Canceled, AT);
        app.update();
        assert_eq!(left(&app), (false, false, true));
    }

    #[test]
    fn a_touch_away_from_the_cursor_does_not_click() {
        for cursor in [None, Some(AT + 50.0)] {
            let (mut app, window) = app_with_cursor(cursor);
            touch(&mut app, window, 7, TouchPhase::Started, AT);
            touch(&mut app, window, 7, TouchPhase::Ended, AT);
            app.update();
            assert_eq!(left(&app), (false, false, false));
        }
    }
}
