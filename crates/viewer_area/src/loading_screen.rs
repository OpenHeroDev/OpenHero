//! The game's own loading screen, rebuilt in Bevy UI from its parts.
//!
//! The interface movie `bwaui_loading_screen` draws on a 1600 x 1200 stage:
//! the area's picture (`swtor_world::loading`) at 1600 x 692 from y 254,
//! frame strips along it, side borders, a header, a tip panel, a progress
//! bar and a spinner, each cut from one of the interface's picture atlases
//! (`tor gfx bwaui_loading_screen --layout` lists every cut). The movie
//! itself is not run: its script needs the game's loading callbacks. The
//! pieces are placed where its layout puts them, scaled with the window.
//! Which atlas holds a piece, and where, is read from the movie: a game
//! update packs the atlases anew.
//!
//! The run's first load shows the game's key art instead, as SWTOR's does
//! ([`spawn_boot`]).

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;

/// Set on a loading screen once its pictures are in.
#[derive(Component)]
pub struct Dressed;

/// The tip's line pitch in ems: SWTOREuro's ascent, descent and leading
/// (0.993 + 0.25 + 0.243), which Scaleform spaces lines by.
const TIP_LINE_HEIGHT: f32 = 1.486;

/// The stage the pieces are laid out on.
const STAGE: (f32, f32) = (1600.0, 1200.0);

/// One piece: where the movie puts it on the stage (x, y, w, h), which tells
/// it from the movie's others, where it goes on ours, and whether it is
/// mirrored across and down.
struct Cut {
    movie: [f32; 4],
    to: [f32; 4],
    flip: (bool, bool),
}

/// The movie with the screen's pieces.
const MOVIE: &str = "/resources/gfx/gfx_production/bwaui_loading_screen.gfx";

/// A piece's atlas file and its rectangle there.
type Source = (String, Rect);

/// Where each of the movie's pieces is cut from.
fn read_movie(install: &tor_vfs::Install) -> Option<fmt_swtor::gfx::Movie> {
    let bytes = install.read(MOVIE)?.ok()?;
    fmt_swtor::gfx::read(&bytes).ok()
}

/// The atlas and the rectangle `movie` cuts the piece it puts at `stage`
/// from; `None` when it puts nothing there (within two pixels).
fn source_of(movie: &fmt_swtor::gfx::Movie, stage: [f32; 4]) -> Option<Source> {
    let cut = movie.cuts.iter().find(|c| {
        [c.stage.x, c.stage.y, c.stage.width, c.stage.height]
            .iter()
            .zip(stage)
            .all(|(a, b)| (a - b).abs() <= 2.0)
    })?;
    let from = cut.source.rounded();
    let rect = Rect::new(from.x, from.y, from.x + from.width, from.y + from.height);
    Some((movie.image_of(cut)?.file.clone(), rect))
}

/// Where the movie puts the frame's strip, its top left.
const STRIP: [f32; 4] = [-1.0, 227.0, 801.0, 51.0];

/// The movie's frame: one 800-wide strip cut, laid four times, mirrored, to
/// run the picture's full width along its top and its bottom (as the game
/// shows it; the layout lists the cut twice, its mirrors being transforms).
const CUTS: &[Cut] = &[
    // The halves overlap at the middle: the strip's inner end thins out,
    // and laid edge to edge they left a gap the game's frame does not have.
    Cut {
        movie: STRIP,
        to: [0.0, 227.0, 820.0, 51.0],
        flip: (false, false),
    },
    Cut {
        movie: STRIP,
        to: [780.0, 227.0, 820.0, 51.0],
        flip: (true, false),
    },
    Cut {
        movie: STRIP,
        to: [0.0, 922.0, 820.0, 51.0],
        flip: (false, true),
    },
    Cut {
        movie: STRIP,
        to: [780.0, 922.0, 820.0, 51.0],
        flip: (true, true),
    },
    // Header.
    Cut {
        movie: [501.0, 21.0, 586.0, 190.0],
        to: [501.0, 21.0, 586.0, 190.0],
        flip: (false, false),
    },
];

/// The spinner's ring, turned while the screen is up.
const SPINNER: Cut = Cut {
    movie: [1473.0, 1088.0, 77.0, 77.0],
    to: [1473.0, 1088.0, 77.0, 77.0],
    flip: (false, false),
};
/// The spinner's still layers: its glow behind the ring and the emblem in
/// its middle (the movie's three spinner cuts, only the ring turning).
const SPINNER_GLOW: Cut = Cut {
    movie: [1463.0, 1078.0, 97.0, 97.0],
    to: [1463.0, 1078.0, 97.0, 97.0],
    flip: (false, false),
};
const SPINNER_EMBLEM: Cut = Cut {
    movie: [1491.0, 1106.0, 41.0, 41.0],
    to: [1491.0, 1106.0, 41.0, 41.0],
    flip: (false, false),
};
/// The bar's fill, stretched to the bar's progress.
const BAR_FILL: Cut = Cut {
    movie: [454.0, 1156.0, 262.0, 10.0],
    to: [453.0, 1167.0, 703.0, 8.0],
    flip: (false, false),
};

/// The spinner's ring.
#[derive(Component)]
pub struct Spin;

/// The progress bar's fill, and when the screen went up.
#[derive(Component)]
pub struct Progress(std::time::Instant);

fn place(to: [f32; 4]) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(to[0] / STAGE.0 * 100.0),
        top: Val::Percent(to[1] / STAGE.1 * 100.0),
        width: Val::Percent(to[2] / STAGE.0 * 100.0),
        height: Val::Percent(to[3] / STAGE.1 * 100.0),
        ..default()
    }
}

fn picture(
    install: &tor_vfs::Install,
    path: &str,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let bytes = install.read(path)?.ok()?;
    let d = fmt_swtor::dds::read(&bytes).ok()?;
    let image = Image::new(
        bevy::render::render_resource::Extent3d {
            width: d.width,
            height: d.height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        d.rgba,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    Some(images.add(image))
}

/// The dressed loading screen's 4:3 stage, sized to the window.
#[derive(Component)]
pub struct LoadingStage;

/// The largest 4:3 (`STAGE`) box the window holds, in logical pixels.
fn stage_size(w: f32, h: f32) -> (f32, f32) {
    let h = h.min(w * STAGE.1 / STAGE.0);
    (h * STAGE.0 / STAGE.1, h)
}

/// The stage node, in the interface's units (`UiScale`).
fn stage_node(windows: &Query<&Window>, ui_scale: &UiScale) -> Node {
    let (w, h) = windows
        .iter()
        .next()
        .map_or(STAGE, |w| (w.width(), w.height()));
    let (w, h) = stage_size(w, h);
    let scale = ui_scale.0.max(0.1);
    Node {
        width: Val::Px(w / scale),
        height: Val::Px(h / scale),
        flex_shrink: 0.0,
        position_type: PositionType::Relative,
        ..default()
    }
}

/// Puts the game's pictures into a loading screen the frame after it goes
/// up: the area's own picture and nameplate when the game has them, and
/// the movie's frame around them.
pub fn dress(
    mut commands: Commands,
    mut screens: Query<
        (Entity, &Children, &mut Node),
        (With<crate::LoadingScreen>, Without<Dressed>, Without<Boot>),
    >,
    titles: Query<&Text, With<crate::LoadingTitle>>,
    choice: Option<Res<crate::AreaChoice>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window>,
    ui_scale: Res<UiScale>,
) {
    let Some((screen, children, mut screen_node)) = screens.iter_mut().next() else {
        return;
    };
    commands.entity(screen).insert(Dressed);
    let Some(install) = crate::open_or_shared_install(&mut commands, shared_install.as_deref())
    else {
        return;
    };
    // The area's picture, matched by its own name and its title.
    let title = children
        .iter()
        .find_map(|c| titles.get(c).ok())
        .map(|t| t.0.clone())
        .unwrap_or_default();
    let screen_name = match choice.as_deref() {
        Some(crate::AreaChoice { id, .. }) => install
            .read(&format!("{}/area.dat", swtor_world::areas::area_folder(id)))
            .and_then(Result::ok)
            .and_then(|dat| fmt_swtor::area::internal_name(&dat))
            .and_then(|own| {
                let table = swtor_world::loading::screen_names(&install);
                swtor_world::loading::screen_for(&table, &[own.as_str(), title.as_str()])
            }),
        _ => None,
    };
    let backdrop = screen_name.as_deref().and_then(|n| {
        picture(
            &install,
            &swtor_world::loading::picture_path(n),
            &mut images,
        )
    });
    let nameplate = screen_name.as_deref().and_then(|n| {
        picture(
            &install,
            &swtor_world::loading::picture_path(&format!("{n}_text")),
            &mut images,
        )
    });
    if let Some(n) = &screen_name {
        info!(
            "loading screen: {n} (picture {}, nameplate {})",
            backdrop.is_some(),
            nameplate.is_some()
        );
    }
    let movie = read_movie(&install);
    if movie.is_none() {
        warn!("loading screen: {MOVIE} did not read; its frame is left out");
    }
    let mut atlases: std::collections::HashMap<String, Option<Handle<Image>>> = Default::default();
    // A piece's atlas and its rectangle there.
    let mut source_for = |cut: &Cut, images: &mut Assets<Image>| {
        let Some((file, rect)) = source_of(movie.as_ref()?, cut.movie) else {
            warn!("loading screen: the movie has no piece at {:?}", cut.movie);
            return None;
        };
        let atlas = atlases
            .entry(file)
            .or_insert_with_key(|file| {
                picture(
                    &install,
                    &format!("/resources/gfx/gfx_production/{file}"),
                    images,
                )
            })
            .clone()?;
        Some((atlas, rect))
    };
    // Remove the fallback text children from layout so they do not push the stage down.
    for child in children.iter() {
        commands.entity(child).despawn();
    }
    screen_node.row_gap = Val::Px(0.0);
    let stage = commands
        .spawn((stage_node(&windows, &ui_scale), LoadingStage))
        .id();
    commands
        .entity(screen)
        .insert(BackgroundColor(Color::BLACK))
        .add_child(stage);
    // A tip for the panel (`swtor_world::loading::tips`), else the name.
    let tip = swtor_world::loading::random_tip(&install).unwrap_or_else(|| {
        let name = title.trim_start_matches("Loading ").trim_end_matches("...");
        if name.is_empty() || name.starts_with("area ") || name.chars().all(|c| c.is_ascii_digit())
        {
            "Loading...".to_string()
        } else {
            name.to_string()
        }
    });
    let tip_px = windows
        .iter()
        .next()
        .map_or(11.0, |w| tip_size(w, ui_scale.0));
    let mut pieces = Vec::new();
    if let Some(image) = backdrop {
        pieces.push(
            commands
                .spawn((place([0.0, 254.0, 1600.0, 692.0]), ImageNode::new(image)))
                .id(),
        );
    }
    let cut_node = |cut: &Cut, (atlas, rect): (Handle<Image>, Rect)| {
        let mut node = ImageNode::new(atlas);
        node.rect = Some(rect);
        node.flip_x = cut.flip.0;
        node.flip_y = cut.flip.1;
        // Fill the box: the default keeps the cut's own shape and centres
        // it, which left gaps in the frame and a bar filling from its middle.
        node.image_mode = bevy::ui::widget::NodeImageMode::Stretch;
        node
    };
    for cut in CUTS {
        let Some(source) = source_for(cut, &mut images) else {
            continue;
        };
        pieces.push(commands.spawn((place(cut.to), cut_node(cut, source))).id());
    }
    // The tip panel: dark, with a thin teal edge, as the game draws it.
    pieces.push(
        commands
            .spawn((
                Node {
                    border: UiRect::all(Val::Px(1.0)),
                    padding: UiRect::axes(Val::Percent(1.0), Val::Percent(1.2)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..place([442.0, 1003.0, 726.0, 129.0])
                },
                BackgroundColor(Color::srgba(0.01, 0.03, 0.05, 0.92)),
                BorderColor::all(Color::srgba(0.16, 0.45, 0.55, 0.8)),
                children![(
                    LoadingTip,
                    Text::new(tip),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(tip_px),
                        ..default()
                    },
                    // The movie's tip: cream (0xFFF8C6), its lines as far
                    // apart as SWTOREuro's own ascent, descent and leading.
                    TextColor(Color::srgb_u8(0xFF, 0xF8, 0xC6)),
                    bevy::text::LineHeight::RelativeToFont(TIP_LINE_HEIGHT),
                )],
            ))
            .id(),
    );
    // The bar's trough, the game's fill in it.
    pieces.push(
        commands
            .spawn((
                Node {
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..place([449.0, 1164.0, 711.0, 14.0])
                },
                BackgroundColor(Color::srgba(0.02, 0.05, 0.08, 0.95)),
                BorderColor::all(Color::srgba(0.18, 0.42, 0.55, 0.7)),
            ))
            .id(),
    );
    if let Some(source) = source_for(&BAR_FILL, &mut images) {
        let mut node = place(BAR_FILL.to);
        node.width = Val::Percent(0.0);
        pieces.push(
            commands
                .spawn((
                    node,
                    cut_node(&BAR_FILL, source),
                    Progress(std::time::Instant::now()),
                ))
                .id(),
        );
    }
    if let Some(source) = source_for(&SPINNER_GLOW, &mut images) {
        pieces.push(
            commands
                .spawn((place(SPINNER_GLOW.to), cut_node(&SPINNER_GLOW, source)))
                .id(),
        );
    }
    if let Some(source) = source_for(&SPINNER, &mut images) {
        pieces.push(
            commands
                .spawn((
                    place(SPINNER.to),
                    cut_node(&SPINNER, source),
                    UiTransform::IDENTITY,
                    Spin,
                ))
                .id(),
        );
    }
    if let Some(source) = source_for(&SPINNER_EMBLEM, &mut images) {
        pieces.push(
            commands
                .spawn((place(SPINNER_EMBLEM.to), cut_node(&SPINNER_EMBLEM, source)))
                .id(),
        );
    }
    if let Some(image) = nameplate {
        // Over the picture's top left, at the nameplate's own size.
        pieces.push(
            commands
                .spawn((
                    place([40.0, 280.0, 364.0 * 1.4, 32.0 * 1.4]),
                    ImageNode::new(image),
                ))
                .id(),
        );
    }
    commands.entity(stage).add_children(&pieces);
}

/// The loading tip's text, sized from the window each frame.
#[derive(Component)]
pub struct LoadingTip;

/// The tip's text is small in the game: about a 75th of the stage's
/// height, the stage being the largest 4:3 box the window holds. The
/// interface's own scale (`UiScale`, the window against the 1280x720 the
/// layout is drawn for) multiplies every font size, so it is taken back
/// out: counted twice, the tip came out half as large again at 1080p.
fn tip_size(w: &Window, ui_scale: f32) -> f32 {
    let on_screen = (w.height().min(w.width() * STAGE.1 / STAGE.0) / 75.0).clamp(9.0, 22.0);
    on_screen / ui_scale.max(0.1)
}

/// Fills the bar while the screen is drawn (toward 90%: how far a load has
/// come is not reported, and the build itself holds the frame) and turns
/// the spinner. The tip follows the window's size and the interface scale
/// as they are now, so a resize while loading keeps it right.
pub fn animate(
    time: Res<Time>,
    mut bars: Query<(&mut Node, &Progress), Without<LoadingStage>>,
    mut stages: Query<&mut Node, (With<LoadingStage>, Without<Progress>)>,
    mut spinners: Query<&mut UiTransform, With<Spin>>,
    windows: Query<&Window>,
    ui_scale: Res<UiScale>,
    mut tips: Query<&mut TextFont, With<LoadingTip>>,
) {
    let want_stage = stage_node(&windows, &ui_scale);
    for mut node in &mut stages {
        if node.width != want_stage.width || node.height != want_stage.height {
            *node = want_stage.clone();
        }
    }
    if let Some(w) = windows.iter().next() {
        let px = tip_size(w, ui_scale.0);
        for mut font in &mut tips {
            let bevy::text::FontSize::Px(now) = font.font_size else {
                continue;
            };
            if (now - px).abs() > 0.01 {
                font.font_size = bevy::text::FontSize::Px(px);
            }
        }
    }
    for (mut node, progress) in &mut bars {
        let t = progress.0.elapsed().as_secs_f32();
        let share = 0.9 * (1.0 - (-t / 1.5).exp());
        node.width = Val::Percent(BAR_FILL.to[2] / STAGE.0 * 100.0 * share);
    }
    for mut spin in &mut spinners {
        spin.rotation *= Rot2::radians(time.delta_secs() * 2.5);
    }
}

/// Where the first load's pictures are, loose files beside the client.
const BOOT_FOLDER: &str = "swtor/retailclient/LoadingScreens";
const BOOT_PICTURE: &str = "LoadingScreen.jpg";
const BOOT_SPINNER: &str = "LoadingIconAnim.dds";

/// The first load's pictures, decoded.
struct BootArt {
    picture: Image,
    /// The spinner's parts ([`SPINNER_PARTS`]); without them the picture is
    /// shown alone.
    spinner: Option<Image>,
}

/// What [`read_boot`]'s thread made of them: `None` when they do not read.
static BOOT_ART: OnceLock<std::sync::Mutex<Option<BootArt>>> = OnceLock::new();

/// Whether the run's first load is still to come or on screen, and has its
/// picture.
static BOOTING: AtomicBool = AtomicBool::new(false);

/// Held by every test that changes [`BOOTING`], because tests run at the same
/// time.
#[cfg(test)]
pub(crate) static BOOT_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The HUD is still to be filled for the first time.
static HUD_WAIT: AtomicBool = AtomicBool::new(false);

/// How long the loading screen waits at most for [`hud_waiting`].
pub const HUD_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Says whether a HUD has started that is not filled yet. Its first filling
/// reads the player's gear, disciplines and statistics in one frame of about
/// 600 ms, which belongs behind the loading screen.
pub fn set_hud_waiting(waiting: bool) {
    HUD_WAIT.store(waiting, Ordering::Relaxed);
}

/// Whether the loading screen should stay for the HUD.
pub fn hud_waiting() -> bool {
    HUD_WAIT.load(Ordering::Relaxed)
}

pub fn booting() -> bool {
    BOOTING.load(Ordering::Relaxed)
}

/// The first load is done: every later one shows the usual screen.
pub fn boot_over() {
    BOOTING.store(false, Ordering::Relaxed);
}

/// Starts decoding the first load's pictures on a thread of their own, at
/// the top of the run. With no picture in the install, the first load shows
/// the usual screen.
pub fn read_boot() {
    let Some(folder) = tor_vfs::Install::find().map(|root| root.join(BOOT_FOLDER)) else {
        return;
    };
    if !folder.join(BOOT_PICTURE).is_file() {
        return;
    }
    BOOTING.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let art = boot_art(&folder);
        eprintln!(
            "loading screen: the first load's picture {} in {:.0} ms",
            if art.is_ok() { "read" } else { "did not read" },
            started.elapsed().as_secs_f32() * 1000.0
        );
        if let Err(why) = &art {
            eprintln!("loading screen: {why}");
        }
        let _ = BOOT_ART.set(std::sync::Mutex::new(art.ok()));
    });
}

fn boot_art(folder: &Path) -> Result<BootArt, String> {
    let bytes = std::fs::read(folder.join(BOOT_PICTURE)).map_err(|e| e.to_string())?;
    let picture = image::load_from_memory(&bytes)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    let spinner = std::fs::read(folder.join(BOOT_SPINNER))
        .ok()
        .and_then(|b| fmt_swtor::dds::read(&b).ok())
        .filter(|d| d.width == 1024 && d.height == 128)
        .map(|d| ui_image(d.width, d.height, 1, d.rgba));
    let (w, h) = picture.dimensions();
    // Mipped, so the 4K key art stays smooth in a small window.
    let (data, levels) = viewer::mips::chain(w, h, picture.as_raw(), false);
    Ok(BootArt {
        picture: ui_image(w, h, levels, data),
        spinner,
    })
}

fn ui_image(width: u32, height: u32, levels: u32, data: Vec<u8>) -> Image {
    use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    let mut image = Image::new_uninit(
        bevy::render::render_resource::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mipmap_filter: ImageFilterMode::Linear,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// The picture's height the spinner is placed on, and the spinner's centre
/// there, from the bottom right corner: measured on the real game at
/// 1920x1080, where its parts are drawn at their own size.
const BOOT_HEIGHT: f32 = 1080.0;
const BOOT_SPINNER_AT: (f32, f32) = (144.0, 81.0);

/// The spinner's parts in `LoadingIconAnim.dds`, back to front: x, size, and
/// how fast each turns, radians a second. A dark disc, three rings and the
/// emblem. The file holds no timing and the speeds are not known: estimates,
/// each ring apart from the others, as their angles are in the real game.
const SPINNER_PARTS: [(f32, f32, f32); 5] = [
    (0.0, 128.0, 0.0),
    (128.0, 128.0, 1.0),
    (256.0, 128.0, -1.6),
    (384.0, 128.0, 2.4),
    (512.0, 64.0, 0.0),
];

/// Set on the first load's screen, with the title the usual one would have.
#[derive(Component)]
pub struct Boot(String);

/// A part of the first load's spinner, and how fast it turns.
#[derive(Component)]
pub struct BootSpin(f32);

/// Puts up the first load's screen: black until its picture is decoded.
pub fn spawn_boot(commands: &mut Commands, camera: Entity, title: String) -> Entity {
    commands
        .spawn((
            crate::LoadingScreen,
            Boot(title),
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::BLACK),
            GlobalZIndex(900),
        ))
        .id()
}

/// Puts the key art and its spinner into the first load's screen once they
/// are decoded, whole and centred in the window: a window of another shape
/// shows black beside it, so the art's own frame and logos are never cut.
/// Art that does not read gives way to the usual screen.
pub fn dress_boot(
    mut commands: Commands,
    screens: Query<(Entity, &Boot, &UiTargetCamera), Without<Dressed>>,
    mut images: ResMut<Assets<Image>>,
    mut shown: Local<Option<(Handle<Image>, Option<Handle<Image>>)>>,
    windows: Query<&Window>,
    ui_scale: Res<UiScale>,
) {
    if screens.is_empty() {
        return;
    }
    let Some(art) = BOOT_ART.get() else { return };
    if shown.is_none()
        && let Some(art) = art.lock().ok().and_then(|mut a| a.take())
    {
        *shown = Some((images.add(art.picture), art.spinner.map(|s| images.add(s))));
    }
    for (screen, boot, camera) in &screens {
        let Some((picture, spinner)) = shown.as_ref() else {
            boot_over();
            commands.entity(screen).despawn();
            crate::area_stream::spawn_usual_screen(&mut commands, camera.0, boot.0.clone());
            continue;
        };
        commands
            .entity(screen)
            .insert(Dressed)
            .with_children(|parent| {
                parent
                    .spawn((
                        ImageNode::new(picture.clone()),
                        art_node(&windows, &ui_scale),
                        BootPicture,
                    ))
                    .with_children(|art| {
                        let Some(spinner) = spinner else { return };
                        for (x, size, turn) in SPINNER_PARTS {
                            art.spawn((
                                ImageNode::new(spinner.clone()).with_rect(Rect::new(
                                    x,
                                    0.0,
                                    x + size,
                                    size,
                                )),
                                spinner_node(size),
                                UiTransform::default(),
                                BootSpin(turn),
                            ));
                        }
                    });
            });
    }
}

/// The first load's picture, which follows the window's size.
#[derive(Component)]
pub struct BootPicture;

/// The largest 16:9 box the window holds, in the interface's units.
fn art_node(windows: &Query<&Window>, ui_scale: &UiScale) -> Node {
    let (w, h) = windows
        .iter()
        .next()
        .map_or((1920.0, 1080.0), |w| (w.width(), w.height()));
    let (w, h) = art_size(w, h);
    let scale = ui_scale.0.max(0.1);
    Node {
        width: Val::Px(w / scale),
        height: Val::Px(h / scale),
        flex_shrink: 0.0,
        ..default()
    }
}

fn art_size(w: f32, h: f32) -> (f32, f32) {
    let h = h.min(w * 9.0 / 16.0);
    (h * 16.0 / 9.0, h)
}

/// Where a spinner part goes on the picture, as shares of it.
fn spinner_node(size: f32) -> Node {
    let width = BOOT_HEIGHT * 16.0 / 9.0;
    Node {
        position_type: PositionType::Absolute,
        right: Val::Percent((BOOT_SPINNER_AT.0 - size / 2.0) / width * 100.0),
        bottom: Val::Percent((BOOT_SPINNER_AT.1 - size / 2.0) / BOOT_HEIGHT * 100.0),
        width: Val::Percent(size / width * 100.0),
        height: Val::Percent(size / BOOT_HEIGHT * 100.0),
        ..default()
    }
}

/// Turns the first load's spinner and keeps its picture fitted to the
/// window.
pub fn animate_boot(
    time: Res<Time>,
    mut parts: Query<(&mut UiTransform, &BootSpin)>,
    mut pictures: Query<&mut Node, With<BootPicture>>,
    windows: Query<&Window>,
    ui_scale: Res<UiScale>,
) {
    for (mut transform, spin) in &mut parts {
        if spin.0 != 0.0 {
            transform.rotation *= Rot2::radians(time.delta_secs() * spin.0);
        }
    }
    for mut node in &mut pictures {
        let want = art_node(&windows, &ui_scale);
        if node.width != want.width || node.height != want.height {
            *node = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every piece is in the install's own movie, on an atlas that reads and
    /// holds its rectangle.
    #[test]
    fn the_movie_places_every_piece() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let movie = read_movie(&install).expect("the loading screen's movie");
        let pieces = CUTS
            .iter()
            .chain([&SPINNER, &SPINNER_GLOW, &SPINNER_EMBLEM, &BAR_FILL]);
        for cut in pieces {
            let (file, rect) = source_of(&movie, cut.movie)
                .unwrap_or_else(|| panic!("no piece at {:?}", cut.movie));
            let bytes = install
                .read(&format!("/resources/gfx/gfx_production/{file}"))
                .unwrap_or_else(|| panic!("no {file}"))
                .expect("read the atlas");
            let atlas = fmt_swtor::dds::read(&bytes).expect("decode the atlas");
            assert!(rect.width() > 0.0 && rect.height() > 0.0);
            assert!(
                rect.max.x <= atlas.width as f32 && rect.max.y <= atlas.height as f32,
                "{file}: {rect:?} is outside it"
            );
        }
    }

    /// With no picture, or one that does not read, there is no art and the
    /// usual screen shows.
    #[test]
    fn a_missing_or_broken_picture_is_no_art() {
        let dir = std::env::temp_dir().join(format!("oh-boot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(boot_art(&dir).is_err());
        std::fs::write(dir.join(BOOT_PICTURE), b"not a picture").unwrap();
        assert!(boot_art(&dir).is_err());
        // A picture alone does: it is shown with no spinner.
        image::RgbImage::from_pixel(32, 18, image::Rgb([200, 100, 50]))
            .save(dir.join(BOOT_PICTURE))
            .unwrap();
        let art = boot_art(&dir).expect("a picture that reads");
        assert!(art.spinner.is_none());
        assert!(art.picture.texture_descriptor.mip_level_count > 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The key art is the run's first load's only; with it decoded or not,
    /// a screen put up after that load is the usual one.
    #[test]
    fn only_the_first_load_shows_the_key_art() {
        let _alone = BOOT_TEST.lock().unwrap_or_else(|e| e.into_inner());
        fn put_up(world: &mut World) -> Entity {
            let camera = world.spawn_empty().id();
            let screen = crate::area_stream::spawn_loading_screen(
                &mut world.commands(),
                camera,
                "Loading Tython...".into(),
            );
            world.flush();
            screen
        }
        let mut world = World::new();
        BOOTING.store(true, Ordering::Relaxed);
        let first = put_up(&mut world);
        assert!(world.entity(first).contains::<Boot>());
        boot_over();
        let later = put_up(&mut world);
        assert!(world.entity(later).contains::<crate::LoadingScreen>());
        assert!(!world.entity(later).contains::<Boot>());
        assert!(world.entity(later).contains::<Children>());
    }

    #[test]
    fn the_key_art_is_never_stretched() {
        assert_eq!(art_size(1920.0, 1080.0), (1920.0, 1080.0));
        assert_eq!(art_size(2560.0, 1080.0), (1920.0, 1080.0));
        assert_eq!(art_size(1600.0, 1200.0), (1600.0, 900.0));
    }

    #[test]
    fn the_stage_keeps_its_four_by_three_shape() {
        assert_eq!(stage_size(1920.0, 1080.0), (1440.0, 1080.0));
        let (w, h) = stage_size(2000.0, 1045.0);
        assert!((w - 1045.0 * 4.0 / 3.0).abs() < 0.01);
        assert_eq!(h, 1045.0);
        assert_eq!(stage_size(1600.0, 1200.0), (1600.0, 1200.0));
        assert_eq!(stage_size(800.0, 1000.0), (800.0, 600.0));
    }
}
