//! The free pointer. A click of the right stick turns it on, and the stick
//! then moves it like a mouse. It reaches what the focus cannot, such as a
//! spot on the galaxy map.
//!
//! This file moves the pointer and draws it. [`super::MenuFocus`] does the
//! rest with [`MenuPointer::free`]: A and X click where the pointer stands,
//! holding A drags, and B or the D-pad goes back to the focus.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use super::ring::RING_ID;
use super::wheel_edit::WHEEL_EDIT_ID;
use super::{MenuAct, MenuFocusSettings, MenuPointer, MenuPress};

/// How much faster the pointer gets while the stick stays tilted, and how
/// many seconds that takes.
const FASTEST: f32 = 1.8;
const GAINING: f32 = 0.7;
/// The least tilt that keeps the pointer gaining speed.
const FAR: f32 = 0.6;

/// The drawing's size, in logical pixels on a screen 1080 pixels high.
const SIZE: f32 = 26.0;
/// Over the focus marker, the hints and every window.
const LAYER: i32 = 70;

#[derive(Component)]
struct Drawing;

/// The pointer's run in one go.
#[derive(Default)]
struct Run {
    /// How long the stick has been tilted far, in seconds.
    far: f32,
}

impl Run {
    /// How far the pointer moves in this frame, in physical pixels. `speed` is
    /// in screen heights for a second. The stick is up positive.
    fn step(&mut self, stick: Vec2, speed: f32, height: f32, seconds: f32) -> Vec2 {
        let tilt = stick.length().min(1.0);
        self.far = if tilt >= FAR {
            (self.far + seconds).min(GAINING)
        } else {
            0.0
        };
        // The square of the tilt makes small moves exact.
        let faster = 1.0 + (FASTEST - 1.0) * self.far / GAINING;
        let way = stick.normalize_or_zero() * Vec2::new(1.0, -1.0);
        way * tilt * tilt * speed * faster * height * seconds
    }
}

/// The last pixel on each side still belongs to the screen.
fn inside(at: Vec2, screen: Vec2) -> Vec2 {
    at.clamp(Vec2::ZERO, (screen - 1.0).max(Vec2::ZERO))
}

pub(crate) struct FreePointerPlugin;

impl Plugin for FreePointerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (steer, draw).chain().run_if(resource_exists::<UiScale>),
        );
    }
}

fn steer(
    mut presses: MessageReader<MenuPress>,
    mut pointer: ResMut<MenuPointer>,
    settings: Res<MenuFocusSettings>,
    time: Res<Time<Real>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut run: Local<Run>,
) {
    let clicks = presses
        .read()
        .filter(|p| {
            p.act == MenuAct::FreePointer && ![RING_ID, WHEEL_EDIT_ID].iter().any(|id| p.is_for(id))
        })
        .count();
    if clicks == 0 && pointer.free().is_none() {
        run.far = 0.0;
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let screen = Vec2::new(
        window.physical_width() as f32,
        window.physical_height() as f32,
    );
    if clicks % 2 == 1 {
        let next = match pointer.free() {
            Some(_) => None,
            // It starts where the focus is.
            None => Some(inside(pointer.at.unwrap_or(screen * 0.5), screen)),
        };
        pointer.set_free(next);
        run.far = 0.0;
        return;
    }
    let seconds = time.delta_secs().min(0.1);
    let by = run.step(
        pointer.stick(),
        settings.free_pointer_speed,
        screen.y,
        seconds,
    );
    if let Some(at) = pointer.free() {
        // A window that became smaller can leave it outside, too.
        let next = inside(at + by, screen);
        if next != at {
            pointer.set_free(Some(next));
        }
    }
}

/// A bright ring with a dot in its middle, which is where it clicks.
fn draw(
    mut commands: Commands,
    pointer: Res<MenuPointer>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    mut drawings: Query<(Entity, &mut Node), With<Drawing>>,
) {
    let at = pointer.free().zip(windows.single().ok());
    let Some((at, window)) = at else {
        for (entity, _) in &drawings {
            commands.entity(entity).despawn();
        }
        return;
    };
    let ui = ui_scale.0.max(0.01);
    let at = at / window.scale_factor() / ui;
    let size = SIZE * (window.height() / 1080.0).clamp(0.85, 3.0) / ui;
    let (left, top) = (Val::Px(at.x - size * 0.5), Val::Px(at.y - size * 0.5));
    if let Some((_, mut node)) = drawings.iter_mut().next() {
        if (node.left, node.top) != (left, top) {
            (node.left, node.top) = (left, top);
        }
        return;
    }
    let round = |size: f32, border: f32| Node {
        width: Val::Px(size),
        height: Val::Px(size),
        border: UiRect::all(Val::Px(border)),
        border_radius: BorderRadius::MAX,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    };
    let bright = Color::srgb(1.0, 0.90, 0.55);
    let dark = Color::BLACK.with_alpha(0.75);
    commands
        .spawn((
            Drawing,
            Node {
                position_type: PositionType::Absolute,
                left,
                top,
                ..round(size, (size * 0.1).max(2.0))
            },
            BorderColor::all(bright),
            Outline::new(Val::Px(1.0), Val::ZERO, dark),
            GlobalZIndex(LAYER),
        ))
        .with_children(|b| {
            b.spawn((
                round(size * 0.22, 0.0),
                BackgroundColor(bright),
                Outline::new(Val::Px(1.0), Val::ZERO, dark),
            ));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    #[test]
    fn the_stick_moves_it_and_a_held_tilt_makes_it_faster() {
        let mut run = Run::default();
        let first = run.step(Vec2::Y, 0.8, 1000.0, FRAME);
        assert!(first.y < 0.0 && first.x == 0.0, "up is up on the screen");
        let mut last = first;
        for _ in 0..60 {
            last = run.step(Vec2::Y, 0.8, 1000.0, FRAME);
        }
        assert!((last.y / first.y) > 1.5, "{first} {last}");
        assert!((last.length() - 0.8 * 1000.0 * FASTEST * FRAME).abs() < 0.01);
        // A small tilt is slow and starts over.
        let small = run.step(Vec2::new(0.3, 0.0), 0.8, 1000.0, FRAME);
        assert!(small.x > 0.0 && small.length() < first.length() * 0.2);
        assert_eq!(run.far, 0.0);
        assert_eq!(run.step(Vec2::ZERO, 0.8, 1000.0, FRAME), Vec2::ZERO);
    }

    #[test]
    fn it_stays_on_the_screen() {
        let deck = Vec2::new(1280.0, 800.0);
        assert_eq!(inside(Vec2::new(-5.0, 900.0), deck), Vec2::new(0.0, 799.0));
        assert_eq!(inside(Vec2::new(640.0, 1.0), deck), Vec2::new(640.0, 1.0));
        assert_eq!(inside(Vec2::ONE, Vec2::ZERO), Vec2::ZERO);
    }

    fn app(resolution: (u32, u32)) -> App {
        let mut app = App::new();
        app.init_resource::<MenuPointer>()
            .init_resource::<MenuFocusSettings>()
            .init_resource::<UiScale>()
            .init_resource::<Time<Real>>()
            .add_message::<MenuPress>()
            .add_plugins(FreePointerPlugin);
        let window = Window {
            resolution: resolution.into(),
            ..default()
        };
        app.world_mut().spawn((window, PrimaryWindow));
        app
    }

    fn click(app: &mut App) {
        app.world_mut().write_message(MenuPress {
            window: None,
            target: None,
            act: MenuAct::FreePointer,
        });
        app.update();
    }

    fn drawings(app: &mut App) -> usize {
        let mut q = app.world_mut().query_filtered::<(), With<Drawing>>();
        q.iter(app.world()).count()
    }

    #[test]
    fn a_click_of_the_stick_turns_it_on_and_off() {
        let mut app = app((1280, 800));
        let free = |app: &App| app.world().resource::<MenuPointer>().free();
        app.update();
        assert_eq!((free(&app), drawings(&mut app)), (None, 0));
        app.world_mut().resource_mut::<MenuPointer>().at = Some(Vec2::new(30.0, 40.0));
        click(&mut app);
        assert_eq!(free(&app), Some(Vec2::new(30.0, 40.0)));
        assert_eq!(drawings(&mut app), 1);
        click(&mut app);
        assert_eq!(free(&app), None);
        app.update();
        assert_eq!(drawings(&mut app), 0);
        // With no target anywhere it starts in the middle.
        app.world_mut().resource_mut::<MenuPointer>().at = None;
        click(&mut app);
        assert_eq!(free(&app), Some(Vec2::new(640.0, 400.0)));
    }

    #[test]
    fn a_smaller_window_brings_it_back_inside() {
        let mut app = app((640, 480));
        let mut pointer = app.world_mut().resource_mut::<MenuPointer>();
        pointer.set_free(Some(Vec2::new(1900.0, 1000.0)));
        app.update();
        let free = app.world().resource::<MenuPointer>().free();
        assert_eq!(free, Some(Vec2::new(639.0, 479.0)));
    }
}
