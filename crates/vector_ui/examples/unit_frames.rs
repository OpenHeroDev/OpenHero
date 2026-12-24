//! A mockup of the player, cast bar and companion frames drawn only by Bevy:
//! no Flash and no pictures. The shapes are the SVGs in `unit_frames/`.
//!
//! `cargo run -p vector_ui --example unit_frames` opens a window where the
//! bars move. `-- --shot out.png` draws the still instead, without a window;
//! `--hurt` picks the second state, and `--scale 3` a size. `--font file.ttf`
//! uses another font than Bevy's own (the game's is `SWTOREuro`, which only
//! the install has). `--svg file.svg` shows that file alone in place of the
//! frames, to see how a drawing converts.
//!
//! The portraits and ability icons are stand-ins: in the game they are the
//! live portrait and the install's own icons.

use std::path::PathBuf;

use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::window::ExitCondition;
use bevy::winit::WinitPlugin;
use vector_ui::{VectorArt, VectorPlugin, VectorShape};

/// The stage, in the units every position here and in the SVGs is in.
const STAGE: Vec2 = Vec2::new(974.0, 455.0);
const HEALTH: f32 = 18729.0;
const CAST: f32 = 15.0;

const LABEL: Color = Color::srgb(0.70, 0.91, 1.0);

#[derive(Resource, Clone)]
struct Options {
    shot: Option<PathBuf>,
    hurt: bool,
    scale: f32,
    font: Option<PathBuf>,
    svg: Option<VectorArt>,
}

impl Options {
    fn stage(&self) -> Vec2 {
        self.svg.as_ref().map_or(STAGE, VectorArt::size)
    }
}

/// What the frames show.
#[derive(Resource, Clone, Copy)]
struct Vitals {
    health: f32,
    power: f32,
    companion: f32,
    cast: f32,
}

#[derive(Component)]
enum Frame {
    Player,
    PlayerRing,
    Cast,
    Companion,
}

#[derive(Component, Clone, Copy)]
enum Readout {
    Health,
    HealthPercent,
    Power,
    PowerPercent,
    Cast,
}

fn main() {
    let mut options = Options {
        shot: None,
        hurt: false,
        scale: 1.0,
        font: None,
        svg: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--shot" => options.shot = Some(value().into()),
            "--scale" => options.scale = value().parse().expect("--scale needs a number"),
            "--font" => options.font = Some(value().into()),
            "--svg" => {
                let text = std::fs::read_to_string(value()).expect("the --svg file");
                let art = VectorArt::from_svg(&text).unwrap_or_else(|e| panic!("{e}"));
                for warning in art.warnings() {
                    eprintln!("{warning}");
                }
                options.svg = Some(art);
            }
            "--hurt" => options.hurt = true,
            other => panic!("unknown option {other}"),
        }
    }

    let vitals = if options.hurt {
        Vitals {
            health: 0.24,
            power: 0.55,
            companion: 0.62,
            cast: 0.93,
        }
    } else {
        Vitals {
            health: 1.0,
            power: 1.0,
            companion: 1.0,
            cast: 0.7,
        }
    };

    let mut app = App::new();
    if options.shot.is_some() {
        app.add_plugins((
            DefaultPlugins
                .build()
                .disable::<WinitPlugin>()
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                }),
            ScheduleRunnerPlugin::default(),
        ))
        .add_systems(Update, shoot);
    } else {
        let size = (options.stage() * options.scale).as_uvec2();
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Unit frames".into(),
                resolution: (size.x, size.y).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(UiScale(options.scale))
        .add_systems(Update, play.before(show));
    }
    app.add_plugins(VectorPlugin)
        .insert_resource(options)
        .insert_resource(vitals)
        .add_systems(Startup, setup)
        .add_systems(Update, show.run_if(resource_changed::<Vitals>))
        .run();
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(x),
        top: Val::Px(y),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    }
}

fn art(svg: &str) -> VectorArt {
    let art = VectorArt::from_svg(svg).expect("the mockup's own SVG");
    for warning in art.warnings() {
        warn!("{warning}");
    }
    art
}

macro_rules! frame {
    ($name:literal) => {
        VectorShape::new(&art(include_str!(concat!("unit_frames/", $name, ".svg"))))
    };
}

/// Where a line of text's given x is.
#[derive(Clone, Copy)]
enum Side {
    Left,
    Middle,
    Right,
}

struct Pen {
    font: FontSource,
}

impl Pen {
    /// One line with its middle at height `y`, with a dark outline.
    fn write(
        &self,
        to: &mut ChildSpawnerCommands,
        (x, y): (f32, f32),
        side: Side,
        text: &str,
        size: f32,
        color: Color,
        readout: Option<Readout>,
    ) {
        const WIDTH: f32 = 300.0;
        let (left, justify) = match side {
            Side::Left => (x, JustifyContent::FlexStart),
            Side::Middle => (x - WIDTH / 2.0, JustifyContent::Center),
            Side::Right => (x - WIDTH, JustifyContent::FlexEnd),
        };
        let outline = (0..8).map(|i| {
            let away = Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4) * 1.3;
            (away, Color::srgba(0.0, 0.02, 0.05, 0.75))
        });
        for (away, color) in outline.chain([(Vec2::ZERO, color)]) {
            to.spawn(Node {
                justify_content: justify,
                align_items: AlignItems::Center,
                ..at(left + away.x, y - 20.0 + away.y, WIDTH, 40.0)
            })
            .with_children(|line| {
                let mut line = line.spawn((
                    Text::new(text),
                    TextFont {
                        font: self.font.clone(),
                        font_size: FontSize::Px(size),
                        ..default()
                    },
                    TextColor(color),
                    TextLayout::no_wrap(),
                ));
                if let Some(readout) = readout {
                    line.insert(readout);
                }
            });
        }
    }
}

/// A stand-in icon: a lit tile with a plain sign on it.
fn icon(to: &mut ChildSpawnerCommands, place: Node, light: &str, dark: &str, sign: &str) {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48">
        <radialGradient id="l" cx=".5" cy=".4" r=".75"><stop offset="0" stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></radialGradient>
        <rect x="1" y="1" width="46" height="46" rx="4" fill="url(#l)" stroke="#5aa9cf" stroke-width="1.5"/>
        {sign}</svg>"##
    );
    to.spawn((place, VectorShape::new(&art(&svg))));
}

const HAND: &str = r##"<path d="M4 38 L18 26 L36 14 L40 17 L30 25 L41 23 L42 27 L28 32 L14 44Z" fill="#1b1408"/>"##;
const FIGURE: &str = r##"<circle cx="24" cy="13" r="6" fill="#160a1c"/><path d="M12 42 L16 23 Q24 17 32 23 L36 42 H28 L24 34 L20 42Z" fill="#160a1c"/>"##;
const MONK: &str = r##"<path d="M24 5 Q14 8 14 20 L7 43 H41 L34 20 Q34 8 24 5Z" fill="#6a5a44"/><ellipse cx="24" cy="17" rx="5.5" ry="7" fill="#c9a184"/><path d="M24 24 L19 36 H29Z" fill="#d8b79c"/>"##;
const BLADE: &str = r##"<path d="M8 38 L36 8 L40 12 L12 42Z" fill="#dff3ff"/><path d="M7 32 L16 41 L12 45 L3 36Z" fill="#26384a"/>"##;
const BURST: &str = r##"<path d="M24 5 L28 18 L42 14 L32 24 L43 33 L29 31 L24 43 L19 31 L5 33 L16 24 L6 14 L20 18Z" fill="#fff" fill-opacity=".8"/>"##;

fn setup(
    mut commands: Commands,
    options: Res<Options>,
    mut fonts: ResMut<Assets<Font>>,
    mut images: ResMut<Assets<Image>>,
) {
    let mut camera = commands.spawn((Camera2d, IsDefaultUiCamera));
    if options.shot.is_some() {
        let size = (options.stage() * options.scale).as_uvec2();
        let image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        let target = RenderTarget::Image(ImageRenderTarget {
            handle: images.add(image),
            scale_factor: options.scale,
        });
        camera.insert(target.clone());
        commands.insert_resource(Canvas(target));
    }

    if let Some(art) = &options.svg {
        let size = art.size();
        commands.spawn((at(0.0, 0.0, size.x, size.y), VectorShape::new(art)));
        return;
    }

    let pen = Pen {
        font: options
            .font
            .as_ref()
            .map(|path| {
                let bytes = std::fs::read(path).expect("the --font file");
                FontSource::Handle(fonts.add(Font::from_bytes(bytes)))
            })
            .unwrap_or_default(),
    };

    commands
        .spawn((
            at(0.0, 0.0, STAGE.x, STAGE.y),
            // A floor to judge the glass and glow against.
            BackgroundGradient::from(LinearGradient::new(
                0.6,
                vec![
                    ColorStop::percent(Color::srgb(0.17, 0.10, 0.06), 0.0),
                    ColorStop::percent(Color::srgb(0.36, 0.22, 0.14), 55.0),
                    ColorStop::percent(Color::srgb(0.24, 0.14, 0.09), 100.0),
                ],
            )),
        ))
        .with_children(|stage| {
            cast_bar(stage, &pen);
            player(stage, &pen);
            companion(stage, &pen);
        });
}

fn cast_bar(stage: &mut ChildSpawnerCommands, pen: &Pen) {
    stage.spawn((
        Frame::Cast,
        at(312.0, 42.0, 558.0, 92.0),
        frame!("cast_bar"),
    ));
    icon(
        stage,
        at(776.0, 67.0, 41.0, 41.0),
        "#4fc3e8",
        "#14486b",
        MONK,
    );
    pen.write(
        stage,
        (355.0, 100.0),
        Side::Left,
        "",
        21.0,
        LABEL,
        Some(Readout::Cast),
    );
    pen.write(
        stage,
        (763.0, 99.0),
        Side::Right,
        "Meditation",
        24.0,
        LABEL,
        None,
    );
}

fn player(stage: &mut ChildSpawnerCommands, pen: &Pen) {
    let place = || at(225.0, 115.0, 736.0, 215.0);
    stage.spawn((Frame::Player, place(), frame!("player_frame")));
    stage.spawn((place(), frame!("player_portrait")));
    stage.spawn((Frame::PlayerRing, place(), frame!("player_ring")));

    let name = Color::srgb(0.66, 0.84, 0.95);
    pen.write(stage, (453.0, 177.0), Side::Middle, "50", 29.0, LABEL, None);
    pen.write(stage, (528.0, 159.0), Side::Left, "RAE", 22.0, name, None);
    pen.write(
        stage,
        (528.0, 184.0),
        Side::Left,
        "Jedi Shadow",
        20.0,
        name,
        None,
    );

    let health = Color::srgb(1.0, 0.70, 0.66);
    let power = Color::srgb(1.0, 0.87, 0.58);
    pen.write(
        stage,
        (452.0, 214.5),
        Side::Left,
        "",
        16.0,
        health,
        Some(Readout::Health),
    );
    pen.write(
        stage,
        (918.0, 214.5),
        Side::Right,
        "",
        16.0,
        health,
        Some(Readout::HealthPercent),
    );
    pen.write(
        stage,
        (452.0, 239.0),
        Side::Left,
        "",
        16.0,
        power,
        Some(Readout::Power),
    );
    pen.write(
        stage,
        (918.0, 239.0),
        Side::Right,
        "",
        16.0,
        power,
        Some(Readout::PowerPercent),
    );

    for (x, key, light, dark, sign) in [
        (673.0, "s+Q", "#4d7a24", "#142008", FIGURE),
        (738.0, "F6", "#5b5148", "#14100d", BURST),
        (803.0, "s+E", "#7a6420", "#1d1605", BLADE),
    ] {
        icon(stage, at(x, 128.0, 61.0, 61.0), light, dark, sign);
        // Greyed: not usable now.
        let shade = Node {
            border_radius: BorderRadius::all(Val::Px(5.0)),
            ..at(x, 128.0, 61.0, 61.0)
        };
        stage.spawn((shade, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45))));
        pen.write(
            stage,
            (x + 5.0, 142.0),
            Side::Left,
            key,
            14.0,
            Color::srgb(0.30, 0.66, 0.70),
            None,
        );
    }
    for (i, (light, dark, sign)) in [
        ("#ffe45c", "#a87c00", HAND),
        ("#3d9fd8", "#0b2c4c", BLADE),
        ("#e4574c", "#5c1420", BURST),
        ("#4fc3e8", "#14486b", MONK),
        ("#e58cff", "#5a1392", FIGURE),
        ("#c06cf0", "#3c0f6e", FIGURE),
    ]
    .into_iter()
    .enumerate()
    {
        let (column, row) = ((i % 5) as f32, (i / 5) as f32);
        let place = at(419.0 + 50.5 * column, 279.0 + 50.5 * row, 48.0, 48.0);
        icon(stage, place, light, dark, sign);
    }
}

fn companion(stage: &mut ChildSpawnerCommands, pen: &Pen) {
    let place = || at(14.0, 252.0, 406.0, 162.0);
    stage.spawn((Frame::Companion, place(), frame!("companion_frame")));
    stage.spawn((place(), frame!("companion_portrait")));
    stage.spawn((place(), frame!("companion_ring")));
    pen.write(stage, (162.0, 380.0), Side::Middle, "50", 18.0, LABEL, None);
    for (x, light, dark, sign) in [
        (149.0, "#c65fae", "#4a1545", HAND),
        (189.5, "#e4574c", "#5c1420", BURST),
        (230.0, "#ffe45c", "#a87c00", HAND),
    ] {
        icon(stage, at(x, 320.5, 38.5, 38.5), light, dark, sign);
    }
}

/// Moves the bars in the window, to see that they are live.
fn play(time: Res<Time>, mut vitals: ResMut<Vitals>) {
    let t = time.elapsed_secs();
    vitals.cast = (t / CAST * 3.0 + 0.7).fract();
    vitals.health = 0.55 + 0.45 * (t * 0.5).cos();
    vitals.power = 0.65 + 0.35 * (t * 1.1).cos();
    vitals.companion = 0.7 + 0.3 * (t * 0.8).cos();
}

/// Puts the numbers on the shapes and in the text.
fn show(
    vitals: Res<Vitals>,
    mut frames: Query<(&Frame, &mut VectorShape)>,
    mut texts: Query<(&Readout, &mut Text)>,
) {
    for (frame, mut shape) in &mut frames {
        match frame {
            Frame::Player => {
                shape.reveal("health", 0.0, vitals.health);
                shape.reveal("power", 0.0, vitals.power);
            }
            // The ring turns red as health runs out.
            Frame::PlayerRing => {
                let danger = ((0.35 - vitals.health) / 0.1).clamp(0.0, 1.0);
                let calm = Color::srgb(0.12, 0.64, 1.0);
                shape.glow("ring", calm.mix(&Color::srgb(1.0, 0.1, 0.05), danger), 4.0);
                shape.tint(
                    "ring",
                    Color::WHITE.mix(&Color::srgb(2.4, 0.38, 0.22), danger),
                );
            }
            Frame::Cast => {
                shape.reveal("cast", 0.0, vitals.cast);
            }
            Frame::Companion => {
                shape.reveal("health", 0.0, vitals.companion);
            }
        }
    }
    let percent = |part: f32| format!("{:.0}%", part * 100.0);
    for (readout, mut text) in &mut texts {
        text.0 = match readout {
            Readout::Health => format!("{:.0}/{HEALTH}", HEALTH * vitals.health),
            Readout::HealthPercent => percent(vitals.health),
            Readout::Power => format!("{:.0}/110", 110.0 * vitals.power),
            Readout::PowerPercent => percent(vitals.power),
            Readout::Cast => format!("{:.1}/{CAST:.1}", CAST * vitals.cast),
        };
    }
}

/// What `--shot` draws on.
#[derive(Resource)]
struct Canvas(RenderTarget);

/// Takes the still once shaders and text have settled, then leaves.
fn shoot(
    mut commands: Commands,
    mut frames: Local<u32>,
    options: Res<Options>,
    canvas: Res<Canvas>,
) {
    *frames += 1;
    if *frames == 60 {
        let path = options.shot.clone().expect("only runs for a still");
        commands
            .spawn(Screenshot(canvas.0.clone()))
            .observe(save_to_disk(path))
            .observe(
                |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                    exit.write(AppExit::Success);
                },
            );
    }
}
