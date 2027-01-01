//! The character creator screen: the player picks a body type, a species,
//! a head and its colours, hair and an outfit, and watches their character
//! change as they do.
//!
//! The choices and the saved look are `swtor_world::creator`'s, which is
//! tested without a window. This module opens the screen, feeds it the keys
//! and pad buttons, dresses the preview body and frames it with the camera.
//!
//! The preview is the player's own body. While the screen is open it stands
//! where the player stood, the player's other body is hidden, and the sim
//! gets no input. **Save** writes the look to `character.look` in
//! OpenHero's settings folder and keeps the preview as the player's body,
//! listed in the options screen as "Your character". **Cancel** puts the
//! previous body back.

use super::*;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::AccumulatedMouseScroll;
use swtor_world::creator::{self as model, Creator, Move, Outcome, View};
use viewer::look_swap::{self, LookSwap, Retire, StandsIn};

/// The name the options screen gives the saved character.
pub(crate) const LABEL: &str = viewer_bodies::CREATED_LABEL;

/// How long after the last change the preview is dressed again, in seconds.
/// Holding a key down steps through many faces; only the one it stops on is
/// built.
const SETTLE: f32 = 0.18;

/// Texel budget and handle limits for the character creator's preview library.
const CREATOR_TEXEL_BUDGET: usize = 48 * 1024 * 1024;
const CREATOR_MAX_MATERIALS: usize = 24;
const CREATOR_MAX_IMAGES: usize = 40;

/// Asks for the creator: it opens as soon as an area has loaded, because
/// the preview body is built from the area's install.
pub(crate) use openhero_state::{CreatorRequest, STUDIO_ORIGIN};

/// Mirrors `CreatorScreen` into `openhero_state::CreatorCameraSnapshot` so
/// `viewer_combat::combat_input::sync` can position the player and camera
/// without depending on `creator`.
pub(crate) fn sync_camera_snapshot(
    mut commands: Commands,
    screen: Option<Res<CreatorScreen>>,
    existing: Option<Res<openhero_state::CreatorCameraSnapshot>>,
) {
    if let Some(screen) = screen {
        let next = openhero_state::CreatorCameraSnapshot {
            stand: screen.stand.unwrap_or(STUDIO_ORIGIN),
            hidden: screen.hidden,
            shot: screen.shot,
            fallback_camera: screen.camera(STUDIO_ORIGIN),
        };
        let unchanged = existing.as_deref().is_some_and(|e| {
            e.stand == next.stand
                && e.hidden == next.hidden
                && e.shot == next.shot
                && e.fallback_camera == next.fallback_camera
        });
        if !unchanged {
            commands.insert_resource(next);
        }
    } else if existing.is_some() {
        commands.remove_resource::<openhero_state::CreatorCameraSnapshot>();
    }
}

/// `--create` or `OPENHERO_CREATE=1` asks for the creator at start-up.
pub(crate) fn ask_at_start(mut commands: Commands) {
    let flag = std::env::args().any(|a| a == "--create");
    let env = viewer::run_env::var("OPENHERO_CREATE").is_ok_and(|v| v.trim() == "1");
    if flag || env {
        commands.insert_resource(CreatorRequest);
    }
}

/// The open creator: its model, the preview body and how it is filmed.
/// Hidden studio room origin, far below any area geometry so the creator
/// camera and backdrop are never occluded or tinted by the world.

#[derive(Component)]
pub(crate) struct CreatorStudio;

#[derive(Resource)]
pub(crate) struct CreatorScreen {
    pub model: Creator,
    /// The preview body, once one has been built.
    body: Option<Entity>,
    /// The body that was the player's before the creator opened, put back
    /// on Cancel.
    before: Option<Entity>,
    /// When the look last changed (seconds since start-up), while the
    /// preview has not caught up with it.
    changed_at: Option<f32>,
    /// The creator's own texture library, so stepping back to a face
    /// already seen decodes nothing, and the area's budget is untouched.
    pub(crate) library: viewer::materials::Library,
    /// What the looks made so far gave `library`.
    made: viewer_bodies::LookCache,
    /// The meshes of the parts worn so far, so a change only builds its own.
    /// `made` knows what is in it, so neither is emptied without the other.
    part_meshes: viewer_bodies::OutfitMeshCache,
    /// The look a worker is making, with the preview still in the last one.
    building: Option<Building>,
    /// What the preview wears.
    worn: Option<Dressing>,
    /// The height of the preview's head above its feet, in metres.
    head_height: f32,
    /// Which way the camera looks from, fixed when the screen opens. The
    /// character turns in front of it.
    pub(crate) yaw: f32,
    /// The camera's distance, as a share of the view's usual one.
    zoom: f32,
    /// Moves still to play from `OPENHERO_CREATOR_MOVES`, and when the last
    /// one was played.
    script: Vec<Move>,
    scripted_at: f32,
    /// The camera looks away from the preview: SWTOR's creator shows only
    /// its own art on its Allegiance page.
    pub(crate) hidden: bool,
    /// A look to dress instead of the model's: SWTOR's creator keeps its
    /// own sliders (`swtor_world::pcs`).
    pub(crate) record_override: Option<fmt_swtor::appearance::Record>,
    /// The camera and its field of view, when the screen films from its
    /// own stage marks (SWTOR's creator).
    pub(crate) shot: Option<(Transform, f32)>,
    /// Where the character stands, when not in the studio (SWTOR's creator
    /// stands them on its stage marks in the front-end area).
    pub(crate) stand: Option<Vec3>,
}

impl CreatorScreen {
    /// Clears the creator's material, look, and outfit mesh caches together so
    /// their invariants stay aligned after an addon hot-reload, and schedules
    /// the preview body to dress again.
    pub(crate) fn clear_caches(&mut self) {
        self.library.clear_all();
        self.made.clear();
        self.part_meshes.clear();
        self.building = None;
        self.worn = None;
        self.changed_at = Some(0.0);
    }
}

/// Everything a preview is dressed from: nothing changes on screen while it
/// stays the same.
#[derive(Clone, PartialEq)]
struct Dressing {
    record: fmt_swtor::appearance::Record,
    /// The record whose weapons the preview carries (`Game::player_weapons`).
    weapons: Option<String>,
}

/// A look being made on a worker.
struct Building {
    record: fmt_swtor::appearance::Record,
    appearance: fmt_swtor::appearance::Appearance,
    task: bevy::tasks::Task<(viewer_bodies::PlayerPrefetch, viewer_bodies::LookCache)>,
}

/// Whether the creator is SWTOR's own screen ([`crate::ccs`]), which
/// drives the model itself and draws its own panel.
pub(crate) fn swtor_screen() -> bool {
    #[cfg(feature = "flash_hud")]
    {
        crate::ccs::active()
    }
    #[cfg(not(feature = "flash_hud"))]
    {
        false
    }
}

/// `OPENHERO_CREATOR_MOVES`: moves for a run with no one at it, one every
/// 0.6 seconds, written as `up`, `down`, `left`, `right`, `select` and
/// `back` separated by commas. A number before a move repeats it, so
/// `2down,3right` moves down twice and then right three times.
fn scripted_moves() -> Vec<Move> {
    let Ok(text) = std::env::var("OPENHERO_CREATOR_MOVES") else {
        return vec![];
    };
    let mut out = vec![];
    for word in text.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let digits: String = word.chars().take_while(char::is_ascii_digit).collect();
        let times = digits.parse::<usize>().unwrap_or(1);
        let m = match &word[digits.len()..] {
            "up" => Move::Up,
            "down" => Move::Down,
            "left" => Move::Left,
            "right" => Move::Right,
            "select" => Move::Select,
            "back" => Move::Back,
            other => {
                eprintln!("OPENHERO_CREATOR_MOVES: unknown move `{other}`");
                continue;
            }
        };
        out.extend(std::iter::repeat_n(m, times));
    }
    out
}

impl CreatorScreen {
    /// The look changed: dress the preview again once it settles.
    pub(crate) fn touch(&mut self, now: f32) {
        self.changed_at = Some(now);
    }

    /// The look the choices ask for now.
    fn record(&self) -> fmt_swtor::appearance::Record {
        self.record_override
            .clone()
            .unwrap_or_else(|| self.model.record())
    }

    /// Whether the preview has yet to catch up with the choices.
    fn waiting(&self) -> bool {
        self.changed_at.is_some() || self.building.is_some()
    }

    /// Where the camera stands: in front of the character, at its face or
    /// far enough back for the whole body. It looks a little to the left of
    /// the character, so the character stands right of centre, clear of the
    /// panel down the left side.
    pub(crate) fn camera(&self, feet: Vec3) -> Transform {
        // The body is turned by `-facing + PI` about the up axis (see
        // `sync`), and that turn takes -Z to the way the character faces.
        // Checked on a headless shot, which showed the back of the head with
        // +Z.
        let toward_camera = Quat::from_rotation_y(-self.yaw + std::f32::consts::PI) * Vec3::NEG_Z;
        let (height, distance) = match (self.model.view, swtor_screen()) {
            (View::Face, false) => (self.head_height, 0.95),
            (View::Body, false) => (self.head_height * 0.55, 3.2),
            // SWTOR's pages film the character in the middle: Origin from
            // the head to below the knees, Customize the head and chest.
            (View::Face, true) => (self.head_height - 0.3, 1.45),
            (View::Body, true) => (self.head_height * 0.6, 2.5),
        };
        let distance = distance * self.zoom;
        let target = feet + Vec3::Y * height;
        let eye = target + toward_camera * distance;
        if self.hidden {
            // Away from the character, at the studio's dark wall.
            return Transform::from_translation(eye).looking_at(eye + toward_camera, Vec3::Y);
        }
        let right = (target - eye).normalize_or_zero().cross(Vec3::Y);
        let aside = if swtor_screen() { 0.0 } else { 0.3 };
        let aim = target - right * distance * aside;
        Transform::from_translation(eye).looking_at(aim, Vec3::Y)
    }

    /// The panel the HUD draws.
    pub(crate) fn panel(&self) -> hud::CreatorPanel {
        let waiting = if self.waiting() {
            "Dressing the preview..."
        } else {
            ""
        };
        let note = if self.model.note.is_empty() {
            waiting.to_string()
        } else {
            self.model.note.clone()
        };
        hud::CreatorPanel {
            title: "CHARACTER CREATOR".into(),
            rows: self.model.lines(),
            note,
            hint: "Up and Down choose a row. Left and Right change it. \
Enter or A uses Random face, Save or Cancel.\n\
Drag with the left mouse button, press Q and E, or use the right stick to turn the character. \
The mouse wheel zooms. Esc or B cancels."
                .into(),
        }
    }
}

/// The mesh, material and image stores, in one parameter.
#[derive(SystemParam)]
pub(crate) struct Stores<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

/// The keys, buttons and pads the creator reads.
#[derive(SystemParam)]
pub(crate) struct Controls<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    scroll: Res<'w, AccumulatedMouseScroll>,
    gate: Option<Res<'w, openhero_state::MenuPadGate>>,
    pads: Query<'w, 's, &'static Gamepad>,
}

impl Controls<'_, '_> {
    /// The gamepads, or none in a frame whose presses went to a menu above
    /// the creator. One press would act twice otherwise.
    fn pads(&self) -> impl Iterator<Item = &Gamepad> {
        let taken = self.gate.as_ref().is_some_and(|g| g.menus_had_presses());
        self.pads.iter().filter(move |_| !taken)
    }
}

/// Opens the creator when it was asked for, takes its input, dresses the
/// preview once the choices settle, and saves or cancels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    mut commands: Commands,
    mut game: ResMut<Game>,
    request: Option<Res<CreatorRequest>>,
    mut screen: Option<ResMut<CreatorScreen>>,
    mut players: Option<ResMut<TestPlayers>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<AreaMaterials>>,
    mut stores: Stores,
    bodies: Query<(Entity, &Body, Has<StandsIn>)>,
    studio_entities: Query<Entity, With<CreatorStudio>>,
    controls: Controls,
    time: Res<Time>,
) {
    let g = &mut *game;
    let now = time.elapsed_secs();
    let Some(screen) = screen.as_deref_mut() else {
        if request.is_some() {
            open(
                &mut commands,
                g,
                builder.as_deref(),
                area.as_deref(),
                &bodies,
                &mut stores,
                now,
            );
        }
        return;
    };
    let mut outcome = Outcome::Stay;
    // SWTOR's screen moves the model itself.
    let mut pressed = if swtor_screen() {
        vec![]
    } else {
        moves(&controls)
    };
    // A scripted move waits for the preview to catch up with the last one,
    // so a screenshot shows each step.
    if !screen.script.is_empty() && !screen.waiting() && now - screen.scripted_at >= 0.6 {
        pressed.push(screen.script.remove(0));
        screen.scripted_at = now;
    }
    for m in pressed {
        match screen.model.nav(m) {
            Outcome::Changed => {
                screen.changed_at = Some(now);
                outcome = Outcome::Changed;
            }
            Outcome::Stay | Outcome::Reframed => {}
            done @ (Outcome::Save | Outcome::Cancel) => {
                outcome = done;
                break;
            }
        }
    }
    if !swtor_screen() {
        turn_and_zoom(g, screen, &controls, time.delta_secs());
    }

    let settled = screen.changed_at.is_some_and(|at| now - at >= SETTLE);
    let saving = outcome == Outcome::Save;
    if let (Some(builder), Some(area)) = (builder.as_deref_mut(), area.as_deref()) {
        if saving && screen.waiting() {
            // The saved character is the preview, so it is dressed at once.
            screen.changed_at = None;
            screen.building = None;
            screen.made = Default::default();
            screen.part_meshes = Default::default();
            if let Some((record, appearance)) = wanted(screen) {
                dress(
                    &mut commands,
                    g,
                    screen,
                    builder,
                    area,
                    &mut stores,
                    &bodies,
                    (record, appearance),
                    None,
                );
            }
        } else if let Some(building) = screen.building.as_mut() {
            // One look at a time: a change made meanwhile is next.
            if let Some((made, cache)) =
                bevy::tasks::block_on(bevy::tasks::poll_once(&mut building.task))
                && let Some(built) = screen.building.take()
            {
                screen.made = cache;
                dress(
                    &mut commands,
                    g,
                    screen,
                    builder,
                    area,
                    &mut stores,
                    &bodies,
                    (built.record, built.appearance),
                    Some(made),
                );
            }
        } else if settled {
            screen.changed_at = None;
            let worn = Dressing {
                record: screen.record(),
                weapons: g.player_weapons.clone(),
            };
            // Turning a page in SWTOR's creator asks again for the same look.
            if screen.worn.as_ref() != Some(&worn) {
                start_look(screen, builder, area);
            }
        }
    }
    match outcome {
        Outcome::Save => {
            save(&mut commands, g, screen, players.as_deref_mut());
            close(&mut commands, g, &studio_entities);
        }
        Outcome::Cancel => {
            if let Some(preview) = screen.body.take() {
                look_swap::discard(&mut commands, preview);
            }
            if let Some(before) = screen.before {
                commands
                    .entity(before)
                    .insert((Body(PLAYER), Visibility::Inherited));
            }
            g.log.push("character creator: cancelled".into());
            close(&mut commands, g, &studio_entities);
        }
        _ => {}
    }
}

/// Builds the creator from the install the area was read from, and opens
/// it on the saved character when there is one.
fn open(
    commands: &mut Commands,
    g: &mut Game,
    builder: Option<&TestBodyBuilder>,
    area: Option<&AreaMaterials>,
    bodies: &Query<(Entity, &Body, Has<StandsIn>)>,
    stores: &mut Stores,
    now: f32,
) {
    let (Some(builder), Some(area)) = (builder, area) else {
        // The request waits for an area. Say so once, not every frame.
        const WAITING: &str = "character creator: waiting for an area to load";
        if g.log.last().map(String::as_str) != Some(WAITING) {
            g.log.push(WAITING.into());
        }
        return;
    };
    if bodies.iter().any(|(_, _, stands_in)| stands_in) {
        // The player's look is changing, which takes a moment. The request
        // waits, so that cancelling goes back to the new look.
        return;
    }
    commands.remove_resource::<CreatorRequest>();
    let install = &area.install;
    let (catalog, problems) = model::Catalog::read(install);
    for problem in problems {
        g.log.push(format!("character creator: {problem}"));
    }
    let mut outfits = vec![];
    match builder.catalog.fields_by_name(install, "appdefaultparts") {
        Ok(fields) => outfits.extend(model::Outfit::undersuit(&model::read_undersuit(&fields))),
        Err(e) => g
            .log
            .push(format!("character creator: no undersuit table: {e}")),
    }
    for (label, record) in TEST_PLAYERS {
        match viewer::appearance::appearance_for_record(install, &builder.catalog, record) {
            Ok(appearance) => outfits.push(model::Outfit::from_appearance(
                &format!("{label}'s clothes"),
                &appearance.slots,
            )),
            Err(e) => g
                .log
                .push(format!("character creator: {label}'s clothes: {e}")),
        }
    }
    let mut creator = Creator::new(catalog, outfits);
    creator.reseed(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64),
    );
    // A new character in SWTOR's creator starts from the default face.
    if let Some(path) = character_file().filter(|p| p.is_file() && !swtor_screen()) {
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| fmt_swtor::appearance::parse(&text).map_err(|e| e.to_string()))
        {
            Ok(record) => {
                creator.load(&record);
                creator.note = "Opened on your saved character.".into();
            }
            Err(e) => g
                .log
                .push(format!("character creator: {}: {e}", path.display())),
        }
    }
    let before = bodies
        .iter()
        .find(|(_, body, _)| body.0 == PLAYER)
        .map(|(entity, _, _)| entity);
    // Let go of everything held, as the options screen does, so the player
    // does not keep running while the creator is open.
    g.mapper.release_all();
    let _ = g.mapper.finish(0.0);
    g.movement = (0.0, 0.0);
    g.creating = true;
    g.log.push("character creator: open".into());
    if !swtor_screen() || !crate::ccs::stage_in_place() {
        spawn_studio(commands, stores);
    }
    commands.insert_resource(CreatorScreen {
        model: creator,
        body: None,
        before,
        // Dress the first preview straight away, unless SWTOR's screen is
        // about to choose its own face for it.
        changed_at: Some(if swtor_screen() { now } else { now - SETTLE }),
        library: viewer::materials::Library::with_budget(CREATOR_TEXEL_BUDGET),
        made: Default::default(),
        part_meshes: Default::default(),
        building: None,
        worn: None,
        head_height: 1.65,
        yaw: g.facing,
        zoom: 1.0,
        script: scripted_moves(),
        scripted_at: now,
        hidden: swtor_screen(),
        record_override: None,
        shot: None,
        stand: None,
    });
}

fn spawn_studio(commands: &mut Commands, stores: &mut Stores) {
    let floor_mat = stores.materials.add(StandardMaterial {
        base_color: Color::srgb(0.09, 0.12, 0.17),
        perceptual_roughness: 0.78,
        reflectance: 0.25,
        ..default()
    });
    let wall_mat = stores.materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.11, 0.17),
        perceptual_roughness: 0.92,
        reflectance: 0.1,
        double_sided: true,
        cull_mode: None,
        ..default()
    });
    let floor_mesh = stores.meshes.add(Cylinder::new(8.0, 0.1));
    let wall_mesh = stores.meshes.add(Cylinder::new(12.0, 14.0));
    commands.spawn((
        CreatorStudio,
        Mesh3d(floor_mesh),
        MeshMaterial3d(floor_mat),
        Transform::from_translation(STUDIO_ORIGIN - Vec3::Y * 0.05),
        bevy::light::NotShadowCaster,
    ));
    commands.spawn((
        CreatorStudio,
        Mesh3d(wall_mesh),
        MeshMaterial3d(wall_mat),
        Transform::from_translation(STUDIO_ORIGIN + Vec3::Y * 5.0),
        bevy::light::NotShadowCaster,
    ));
}

fn close(
    commands: &mut Commands,
    g: &mut Game,
    studio_entities: &Query<Entity, With<CreatorStudio>>,
) {
    g.creating = false;
    for entity in studio_entities {
        commands.entity(entity).despawn();
    }
    commands.remove_resource::<CreatorScreen>();
}

/// The moves pressed this frame, from the arrow keys and Enter or the pad's
/// d-pad and face buttons.
fn moves(controls: &Controls) -> Vec<Move> {
    let mut out = vec![];
    for k in controls.keys.get_just_pressed() {
        out.extend(match k {
            KeyCode::ArrowUp | KeyCode::KeyW => Some(Move::Up),
            KeyCode::ArrowDown | KeyCode::KeyS => Some(Move::Down),
            KeyCode::ArrowLeft | KeyCode::KeyA => Some(Move::Left),
            KeyCode::ArrowRight | KeyCode::KeyD => Some(Move::Right),
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Some(Move::Select),
            KeyCode::Escape => Some(Move::Back),
            _ => None,
        });
    }
    for pad in controls.pads() {
        for b in pad.digital().get_just_pressed() {
            out.extend(match b {
                GamepadButton::DPadUp => Some(Move::Up),
                GamepadButton::DPadDown => Some(Move::Down),
                GamepadButton::DPadLeft => Some(Move::Left),
                GamepadButton::DPadRight => Some(Move::Right),
                GamepadButton::South => Some(Move::Select),
                GamepadButton::East => Some(Move::Back),
                _ => None,
            });
        }
    }
    out
}

/// The way a character faces after a turn by `by` radians in front of the
/// creator's camera. A positive turn takes the side that faces the player to
/// the right, as the hand does that drags it. A facing angle grows the other
/// way round.
pub(crate) fn turned_facing(facing: f32, by: f32) -> f32 {
    (facing - by).rem_euclid(std::f32::consts::TAU)
}

/// Turns the character (left mouse drag, Q and E, the right stick) and
/// zooms the camera (the mouse wheel, the triggers).
fn turn_and_zoom(g: &mut Game, screen: &mut CreatorScreen, controls: &Controls, dt: f32) {
    let mut turn = 0.0;
    if controls.mouse.pressed(MouseButton::Left) {
        turn += controls.motion.delta.x * 0.01;
    }
    let keys = &controls.keys;
    turn +=
        (keys.pressed(KeyCode::KeyE) as i32 - keys.pressed(KeyCode::KeyQ) as i32) as f32 * 2.0 * dt;
    let mut zoom = -controls.scroll.delta.y * 0.08;
    for pad in controls.pads() {
        let x = pad.get(GamepadAxis::RightStickX).unwrap_or(0.0);
        if x.abs() > 0.2 {
            turn += x * 2.5 * dt;
        }
        let out = pad.get(GamepadButton::LeftTrigger2).unwrap_or(0.0);
        let inward = pad.get(GamepadButton::RightTrigger2).unwrap_or(0.0);
        zoom += (out - inward) * dt;
    }
    g.facing = turned_facing(g.facing, turn);
    screen.zoom = (screen.zoom + zoom).clamp(0.5, 2.5);
}

/// The look the choices ask for and what it is made of; a note on the screen
/// when it cannot be built.
fn wanted(
    screen: &mut CreatorScreen,
) -> Option<(
    fmt_swtor::appearance::Record,
    fmt_swtor::appearance::Appearance,
)> {
    let record = screen.record();
    match record.appearance() {
        Ok(appearance) => Some((record, appearance)),
        Err(e) => {
            screen.model.note = format!("This look cannot be built: {e}.");
            None
        }
    }
}

/// Has a worker read, decode and build the look the choices ask for, so the
/// frame that dresses the preview only takes it. The preview keeps its last
/// look until then.
fn start_look(screen: &mut CreatorScreen, builder: &TestBodyBuilder, area: &AreaMaterials) {
    let Some((record, appearance)) = wanted(screen) else {
        return;
    };
    let mut cache = std::mem::take(&mut screen.made);
    let (install, catalog) = (area.install.clone(), builder.catalog.clone());
    let wears = appearance.clone();
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let mut look = viewer_bodies::player_look(&install, &catalog, &wears);
        let made = viewer_bodies::prefetch_player_beyond(&install, &mut look, &mut cache);
        info!(
            "perf: character creator look made in {:.0} ms on a worker",
            started.elapsed().as_secs_f64() * 1000.0
        );
        (made, cache)
    });
    screen.building = Some(Building {
        record,
        appearance,
        task,
    });
}

/// Dresses a new preview from the draft and shows it as the player's body.
/// A look that cannot be built leaves the last preview standing, and the
/// panel says why.
fn dress(
    commands: &mut Commands,
    g: &mut Game,
    screen: &mut CreatorScreen,
    builder: &mut TestBodyBuilder,
    area: &AreaMaterials,
    stores: &mut Stores,
    bodies: &Query<(Entity, &Body, Has<StandsIn>)>,
    (record, appearance): (
        fmt_swtor::appearance::Record,
        fmt_swtor::appearance::Appearance,
    ),
    made: Option<viewer_bodies::PlayerPrefetch>,
) {
    let TestBodyBuilder {
        catalog,
        sets,
        clip_names,
        ..
    } = builder;
    let started = std::time::Instant::now();
    let Some(entity) = dress_player_as(
        commands,
        g,
        &area.install,
        catalog,
        sets,
        clip_names,
        &mut screen.library,
        &mut stores.meshes,
        &mut stores.materials,
        &mut stores.images,
        "character creator",
        &appearance,
        made,
        &mut screen.part_meshes,
    ) else {
        screen.model.note =
            "This look could not be dressed; the log says why. The last one stays.".into();
        return;
    };
    screen.worn = Some(Dressing {
        record,
        weapons: g.player_weapons.clone(),
    });
    // The last look stays until this one can be drawn. The first preview
    // replaces the body from before the creator, which is kept for a cancel.
    let last = screen.body.replace(entity);
    let old = last.or(screen.before);
    if let Some(old) = old {
        let retire = if last.is_some() {
            Retire::Despawn
        } else {
            Retire::Hide
        };
        LookSwap::new(entity, old, retire).start::<Body>(commands);
    }
    if screen.library.cached_materials() > CREATOR_MAX_MATERIALS
        || screen.library.cached_images() > CREATOR_MAX_IMAGES
        || screen.library.texels() >= CREATOR_TEXEL_BUDGET / 2
    {
        screen.library = viewer::materials::Library::with_budget(CREATOR_TEXEL_BUDGET);
        screen.made.library_replaced();
    }
    // Every other body that was the player's is hidden, as the options
    // screen's model switch does. The new body is spawned as the player's.
    // The old look and one that stands in for it are left to `LookSwap`.
    for (other, body, stands_in) in bodies {
        if body.0 == PLAYER && other != entity && Some(other) != old && !stands_in {
            commands.entity(other).remove::<Body>();
            commands.entity(other).try_insert(Visibility::Hidden);
        }
    }
    if let Some(head) = head_height(sets, &appearance.body_type) {
        screen.head_height = head;
    }
    g.log.push(format!(
        "character creator: dressed {} in {} ms",
        appearance.body_type,
        started.elapsed().as_millis()
    ));
}

/// How high a body type's head is in its idle pose, from the skeleton's
/// `Head` bone.
fn head_height(
    sets: &std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    body_type: &str,
) -> Option<f32> {
    let set = sets.get(body_type)?.as_ref()?;
    let head = set
        .skeleton
        .skeleton
        .iter()
        .position(|bone| bone.name.eq_ignore_ascii_case("Head"))?;
    let rest = viewer::model::joint_transforms(&viewer::model::pose_world(
        &set.skeleton,
        &set.idle,
        &set.idle_bone,
        0.0,
    ));
    rest.get(head).map(|at| at.translation.y)
}

/// Writes the look and keeps the preview as the player's body, listed in
/// the options screen as [`LABEL`].
fn save(
    commands: &mut Commands,
    g: &mut Game,
    screen: &mut CreatorScreen,
    players: Option<&mut TestPlayers>,
) {
    let Some(path) = character_file() else {
        g.log
            .push("character creator: no settings folder to save into".into());
        return;
    };
    let text = format!(
        "# The player's own character, saved by OpenHero's character creator.\n{}",
        screen.model.record().write()
    );
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, text));
    match written {
        Ok(()) => {
            g.log
                .push(format!("character creator: saved {}", path.display()));
        }
        Err(e) => {
            g.log
                .push(format!("character creator: {}: {e}", path.display()));
            return;
        }
    }
    // The previous body stays hidden; the preview is the player now.
    let Some(preview) = screen.body.take() else {
        return;
    };
    let Some(players) = players else {
        return;
    };
    let record = format!("{LOOK_PREFIX}{}", path.display());
    let index = match players.slots.iter().position(|slot| slot.record == record) {
        Some(index) => {
            if let Some(old) = players.slots[index].body.replace(preview)
                && old != preview
            {
                look_swap::let_go(commands, old);
            }
            index
        }
        None => {
            players.slots.insert(
                0,
                TestSlot {
                    label: LABEL.into(),
                    record,
                    body: Some(preview),
                },
            );
            g.menu.players.insert(0, LABEL.into());
            0
        }
    };
    players.active = Some(index);
    g.menu.player = index;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use openhero_state::MenuPadGate;

    #[test]
    fn a_character_turns_the_way_the_player_pushes() {
        // How the game places a body that faces this way (`combat_input`).
        let body = |facing: f32| Quat::from_rotation_y(-facing + std::f32::consts::PI);
        for facing in [0.0, 1.2, 4.0] {
            // The camera in front of them, and where the side that faced it
            // is in the picture after a turn, to the right of the middle.
            let front = body(facing) * Vec3::Z;
            let view = Transform::from_translation(front * 3.0).looking_at(Vec3::ZERO, Vec3::Y);
            let side = |by| {
                let now = body(turned_facing(facing, by)) * Vec3::Z;
                (view.rotation.inverse() * now).x
            };
            assert!(side(0.0).abs() < 1e-5);
            assert!(side(0.3) > 0.2, "to the right");
            assert!(side(-0.3) < -0.2, "to the left");
        }
    }

    #[test]
    fn a_press_that_a_menu_had_does_nothing_here() {
        let mut world = bevy::prelude::World::new();
        world.init_resource::<ButtonInput<KeyCode>>();
        world.init_resource::<ButtonInput<MouseButton>>();
        world.init_resource::<AccumulatedMouseMotion>();
        world.init_resource::<AccumulatedMouseScroll>();
        world.init_resource::<MenuPadGate>();
        let mut pad = Gamepad::default();
        pad.digital_mut().press(GamepadButton::East);
        world.spawn(pad);
        let read = |controls: Controls| moves(&controls);
        assert_eq!(world.run_system_once(read).unwrap(), [Move::Back]);

        // The window above the creator closes with this press of B.
        let mut gate = world.resource_mut::<MenuPadGate>();
        gate.owns_pad = true;
        gate.read(std::iter::empty(), false);
        assert!(world.run_system_once(read).unwrap().is_empty());
        // The keyboard goes on working.
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowDown);
        assert_eq!(world.run_system_once(read).unwrap(), [Move::Down]);
    }
}
