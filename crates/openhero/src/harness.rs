//! Screenshot, console, crash breadcrumb, demo, scripted run, and animation tests.

use super::*;
use viewer::options::CombatStyle;

#[derive(Resource)]
pub(crate) struct Shot {
    pub(crate) path: String,
    pub(crate) frame: u32,
    /// The frame the screenshot is taken at. `OPENHERO_SHOT_FRAME` moves it,
    /// which is how a still of the opening view is taken.
    pub(crate) at: u32,
    /// When frame 60 began, and the processor time used by then, for the
    /// averages printed at the shot.
    pub(crate) started: Option<(std::time::Instant, Option<f32>)>,
}

/// `frame_007.png` for a numbered frame of a sequence, keeping the extension.
pub(crate) fn numbered(path: &str, index: u32) -> String {
    let (stem, extension) = match path.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (path, String::new()),
    };
    format!("{stem}_{index:03}{extension}")
}

/// The processor time this process has used, in seconds, from Linux's
/// `/proc/self/stat`. `None` elsewhere.
pub(crate) fn cpu_seconds() -> Option<f32> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The command name may hold spaces, so the fields are counted from the
    // closing bracket after it; user and system time are fields 14 and 15.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let user: f32 = fields.get(11)?.parse().ok()?;
    let system: f32 = fields.get(12)?.parse().ok()?;
    // Linux counts them in ticks of 1/100 s on every common configuration.
    Some((user + system) / 100.0)
}

/// `OPENHERO_TALK_PICKS=1,2,...`: a screenshot run moves an open
/// conversation on by itself, once every 90 frames (1.5 s at 60 frames a
/// second). Each step picks the next number's reply (1 is the first) at a
/// choice, and continues a line that has no choice. When the numbers run
/// out it keeps picking the first reply.
///
/// With `OPENHERO_TALK_WAIT=1` as well, the run keeps the conversation's own
/// timing instead. Lines play to their end and move on by themselves, as they
/// do for a player, and a reply is picked only after the dialogue wheel has
/// been showing for 60 frames. A run like this can be compared frame by
/// frame with a recording of the game.
pub(crate) fn shot_talk(mut game: ResMut<Game>, mut step: Local<(u32, usize)>) {
    let Ok(text) = std::env::var("OPENHERO_TALK_PICKS") else {
        return;
    };
    let Some(t) = &mut game.talk else { return };
    if std::env::var_os("OPENHERO_TALK_WAIT").is_some() {
        if !t.wheel_visible() {
            step.0 = 0;
            return;
        }
        step.0 += 1;
        if step.0 < 60 {
            return;
        }
        step.0 = 0;
        let picks: Vec<usize> = text
            .split(',')
            .filter_map(|n| n.trim().parse::<usize>().ok())
            .collect();
        let pick = picks.get(step.1).copied().unwrap_or(1).saturating_sub(1);
        step.1 += 1;
        if t.walk.pick_for(&t.class, t.female, pick) {
            t.walk.skip_silent_routing(&t.class, t.female);
        }
        t.selected = 0;
        return;
    }
    step.0 += 1;
    if !step.0.is_multiple_of(90) || t.walk.ended() {
        return;
    }
    let picks: Vec<usize> = text
        .split(',')
        .filter_map(|n| n.trim().parse::<usize>().ok())
        .collect();
    if t.walk.is_choice_for(&t.class, t.female) {
        let pick = picks.get(step.1).copied().unwrap_or(1).saturating_sub(1);
        step.1 += 1;
        t.walk.pick_for(&t.class, t.female, pick);
        t.walk.skip_silent_routing(&t.class, t.female);
    } else {
        t.walk.pick_for(&t.class, t.female, 0);
        t.walk.skip_silent_routing(&t.class, t.female);
    }
    t.selected = 0;
}

/// `OPENHERO_SHOT_CAMERA="x y z tx ty tz"`: a screenshot run films from the
/// eye at (x, y, z) towards (tx, ty, tz), in Bevy's metres with y up,
/// instead of from the camera the game moves. This is how a still of one
/// part of a scene is taken, such as a skinned look's face, on a machine
/// with no one at it.
pub(crate) fn shot_camera(
    mut camera: Query<&mut Transform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform), Without<MainCamera>>,
) {
    // `OPENHERO_SHOT_FACE=<metres>` films the player's face from that far in
    // front of them, at head height, for judging skin and eyes.
    if let Ok(text) = std::env::var("OPENHERO_SHOT_FACE") {
        let mut parts = text.split(',').map(|part| part.trim().parse::<f32>().ok());
        let distance = parts.next().flatten().unwrap_or(0.8);
        let height = parts.next().flatten().unwrap_or(1.72);
        if let Some((_, at)) = bodies.iter().find(|(body, _)| body.0 == PLAYER) {
            let (_, rotation, feet) = at.to_scale_rotation_translation();
            let front = rotation * Vec3::Z;
            let head = feet + Vec3::Y * height;
            for mut transform in &mut camera {
                *transform = Transform::from_translation(head + front * distance + Vec3::Y * 0.02)
                    .looking_at(head, Vec3::Y);
            }
        }
        return;
    }
    // `OPENHERO_SHOT_ORBIT=<degrees>,<metres>,<height>` films the player from
    // that angle around their facing (0 in front, 90 on their left), that far
    // away, looking at that height above the feet. It is for judging a grip
    // or a swing from the side.
    if let Ok(text) = std::env::var("OPENHERO_SHOT_ORBIT") {
        let mut parts = text.split(',').map(|part| part.trim().parse::<f32>().ok());
        let angle = parts.next().flatten().unwrap_or(90.0).to_radians();
        let distance = parts.next().flatten().unwrap_or(2.5);
        let height = parts.next().flatten().unwrap_or(1.2);
        if let Some((_, at)) = bodies.iter().find(|(body, _)| body.0 == PLAYER) {
            let (_, rotation, feet) = at.to_scale_rotation_translation();
            let way = rotation * Quat::from_rotation_y(angle) * Vec3::Z;
            let focus = feet + Vec3::Y * height;
            for mut transform in &mut camera {
                *transform =
                    Transform::from_translation(focus + way * distance).looking_at(focus, Vec3::Y);
            }
        }
        return;
    }
    let Ok(text) = std::env::var("OPENHERO_SHOT_CAMERA") else {
        return;
    };
    let numbers: Vec<f32> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|part| part.parse().ok())
        .collect();
    let [x, y, z, tx, ty, tz] = numbers[..] else {
        return;
    };
    for mut transform in &mut camera {
        *transform = Transform::from_xyz(x, y, z).looking_at(Vec3::new(tx, ty, tz), Vec3::Y);
    }
}

/// Active camera override set by a `console` `camera` command, held until
/// another `camera` command replaces it.
#[derive(Resource, Default)]
pub(crate) struct ConsoleCamera(pub(crate) Option<console::CameraPose>);

/// Reads `--cmds <script>` from the command line, or `OPENHERO_CMDS` from the
/// environment, and parses it into console commands.
pub(crate) fn console_commands() -> Option<Vec<console::Command>> {
    let args: Vec<String> = std::env::args().collect();
    let script = args
        .windows(2)
        .find(|w| w[0] == "--cmds")
        .map(|w| w[1].clone())
        .or_else(|| std::env::var("OPENHERO_CMDS").ok())?;
    match console::parse(&script) {
        Ok(commands) => Some(commands),
        Err(error) => {
            eprintln!("invalid --cmds script: {error}");
            std::process::exit(2);
        }
    }
}

/// Where `--cmds` writes screenshots and dumps: `--run-dir <path>`, else
/// `OPENHERO_RUN_DIR`, else the current directory.
pub(crate) fn console_run_folder() -> std::path::PathBuf {
    let args: Vec<String> = std::env::args().collect();
    args.windows(2)
        .find(|w| w[0] == "--run-dir")
        .map(|w| std::path::PathBuf::from(&w[1]))
        .or_else(|| std::env::var("OPENHERO_RUN_DIR").ok().map(Into::into))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Publishes world readiness, simulation clock, and dump facts for `console`.
pub(crate) fn sync_console_state(
    g: Res<Game>,
    mut states: ResMut<console::States>,
    mut world_tick: ResMut<console::WorldTick>,
    mut game_clock: ResMut<console::GameClock>,
    mut facts: ResMut<console::DumpFacts>,
) {
    states.0.insert("world".into(), true);
    let tick = g.world.now / sim::TICK;
    world_tick.0 = Some(tick);
    game_clock.0 = Some(g.world.now as f64);
    if facts.wanted() {
        facts.0.insert("tick".into(), serde_json::json!(tick));
        facts
            .0
            .insert("now_ms".into(), serde_json::json!(g.world.now));
        facts
            .0
            .insert("world_hash".into(), serde_json::json!(g.world.hash()));
        facts.0.insert(
            "camera_mode".into(),
            serde_json::json!(match g.rig.mode {
                Mode::Classic => "classic",
                Mode::Action => "action",
            }),
        );
    }
}

/// Applies camera and animation-time overrides requested by `console`.
pub(crate) fn apply_console_requests(
    mut request: ResMut<console::CameraRequest>,
    mut active: ResMut<ConsoleCamera>,
    anim_time: Res<console::AnimationTime>,
    mut clock: ResMut<ClipClock>,
    mut camera: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    if let Some(pose) = request.0.take() {
        active.0 = Some(pose);
    }
    if let Some(pose) = active.0 {
        let [x, y, z] = pose.position;
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            pose.yaw.to_radians(),
            pose.pitch.to_radians(),
            0.0,
        );
        for (mut transform, mut projection) in &mut camera {
            transform.translation = Vec3::new(x, y, z);
            transform.rotation = rotation;
            if let Some(fov) = pose.fov
                && let Projection::Perspective(ref mut perspective) = *projection
            {
                perspective.fov = fov.to_radians();
            }
        }
    }
    if let Some(seconds) = anim_time.0 {
        clock.phase = seconds;
        clock.face = seconds;
    }
}

/// Keeps crash breadcrumbs current with the simulation tick and active screen.
pub(crate) fn update_crash_breadcrumbs(g: Res<Game>, area: Option<Res<AreaPlay>>) {
    let tick = g.world.now / sim::TICK;
    let screen = if g.menu.open {
        Some("options".to_string())
    } else if g.creating {
        Some("character creator".to_string())
    } else {
        None
    };
    let area_id = area.as_ref().map(|a| a.id.clone()).unwrap_or_default();
    viewer::crash::note(|crumbs| {
        crumbs.tick = tick;
        crumbs.area = area_id;
        crumbs.screen = screen;
    });
}

/// Where the rules allow blocking, raise a block when a heavy blow is coming
/// and lower it once none is. Whether it did either.
pub(crate) fn block_heavy_blows(g: &mut Game) -> bool {
    let blocking = g.world.unit(PLAYER).is_some_and(|u| u.blocking);
    let threats = threats(&g.world);
    if g.world.rules.block && !blocking && threats.iter().any(|t| t.contains("BLOCK")) {
        g.queued.push(Intent::Block(true));
        true
    } else if blocking && threats.is_empty() {
        g.queued.push(Intent::Block(false));
        true
    } else {
        false
    }
}

/// `--demo` (or `OPENHERO_DEMO=1`): a tour that plays itself, looping
/// through what the viewer can do, each part captioned in the log. Style
/// changes it makes are not saved.
#[derive(Resource, Default)]
pub(crate) struct Demo {
    pub(crate) part: Option<usize>,
    pub(crate) since: f32,
    pub(crate) beat: f32,
}

pub(crate) const DEMO_PART_SECONDS: f32 = 20.0;
pub(crate) const DEMO_PARTS: [&str; 4] = [
    "Demo 1/4: SWTOR's own combat. Classic camera, Tab targeting, and the one-button rotation (R) choosing each ability.",
    "Demo 2/4: the opt-in action style. The crosshair picks the target, the attack button repeats while it is held, and a melee character blocks a heavy blow to stagger the attacker.",
    "Demo 3/4: the options screen. Every binding for keyboard, mouse and gamepad, and the combat style switch.",
    "Demo 4/4: the player and the original mannequin on the game's skeleton, playing real animation clips from your install (OPENHERO_IDLE_CLIP and OPENHERO_WALK_CLIP, or OPENHERO_CLIP for both), if given.",
];

pub(crate) fn demo(
    time: Res<Time>,
    mut demo: ResMut<Demo>,
    mut game: ResMut<Game>,
    animation: Option<Res<AnimationSet>>,
) {
    let now = time.elapsed_secs();
    let part = (now / DEMO_PART_SECONDS) as usize % DEMO_PARTS.len();
    let g = &mut *game;
    if demo.part != Some(part) {
        // Leaving the options screen part: close it.
        if demo.part == Some(2) && g.menu.open {
            g.menu.toggle();
        }
        demo.part = Some(part);
        demo.since = now;
        demo.beat = now;
        g.caption = DEMO_PARTS[part].to_string();
        match part {
            0 => {
                set_style(g, CombatStyle::Classic, false);
                act(
                    g,
                    &Frame {
                        pressed: vec![Action::TargetNearest],
                        ..default()
                    },
                );
            }
            1 => {
                set_style(g, CombatStyle::Action, false);
                g.rig.pitch = -0.12;
                g.repeat.press();
            }
            2 => {
                set_style(g, CombatStyle::Classic, false);
                if !g.menu.open {
                    g.menu.toggle();
                }
            }
            _ => {
                if animation.is_none() {
                    g.log.push(
                        "  (no clip given: set OPENHERO_GAME_DIR and OPENHERO_IDLE_CLIP / OPENHERO_WALK_CLIP to see it)"
                            .to_string(),
                    );
                }
            }
        }
    }
    let beat = match part {
        0 => 1.0,
        2 => 0.8,
        _ => 0.25,
    };
    if now - demo.beat < beat {
        return;
    }
    demo.beat = now;
    match part {
        0 => act(
            g,
            &Frame {
                pressed: vec![Action::TargetNearest, Action::Rotation],
                ..default()
            },
        ),
        1 => {
            block_heavy_blows(g);
        }
        2 => {
            g.menu.nav(Nav::Down, &mut g.mapper.profiles);
        }
        _ => {}
    }
}

/// The scripted run for `OPENHERO_SHOT`: target, hold attack, press the
/// rotation each GCD, then a screenshot and exit.
pub(crate) fn scripted(
    mut commands: Commands,
    mut shot: ResMut<Shot>,
    mut game: ResMut<Game>,
    mut exit: MessageWriter<AppExit>,
) {
    shot.frame += 1;
    let g = &mut *game;
    match shot.frame {
        2 => {
            if g.style == CombatStyle::Action {
                g.rig.pitch = -0.12;
            } else {
                g.rig.yaw = 0.0;
            }
            if g.rig.mode == Mode::Classic {
                act(
                    g,
                    &Frame {
                        pressed: vec![Action::TargetNearest],
                        ..default()
                    },
                );
            }
            if g.style == CombatStyle::Action && std::env::var("OPENHERO_SHOT_SLOT").is_err() {
                g.repeat.press();
            }
        }
        // Block a heavy blow aimed at us, to show the stagger.
        3..=400 if block_heavy_blows(g) => {}
        25 if std::env::var("OPENHERO_SHOT_SLOT").is_ok() => {
            act(
                g,
                &Frame {
                    pressed: vec![Action::TargetNearest],
                    ..default()
                },
            );
        }
        30 if std::env::var("OPENHERO_SHOT_SLOT").is_ok() => {
            if let Ok(slot) = std::env::var("OPENHERO_SHOT_SLOT")
                .unwrap_or_default()
                .trim()
                .parse::<usize>()
                && slot >= 1
            {
                act(
                    g,
                    &Frame {
                        pressed: vec![Action::Slot {
                            bar: 0,
                            slot: (slot - 1) as u8,
                        }],
                        ..default()
                    },
                );
            }
        }
        3..=400
            if std::env::var("OPENHERO_SHOT_SLOT").is_err() && shot.frame.is_multiple_of(20) =>
        {
            act(
                g,
                &Frame {
                    pressed: vec![Action::Rotation],
                    ..default()
                },
            );
        }
        _ => {}
    }
    // `OPENHERO_SHOT_WALK=1`: hold movement away from the camera, so the shot
    // shows the walk clip and the body stays in front of the boom.
    if std::env::var("OPENHERO_SHOT_WALK").is_ok_and(|v| v == "1") && shot.frame > 4 {
        g.movement = (0.0, 1.0);
    }
    // `OPENHERO_SHOT_RUN=1`: the same hold with the sprint toggle on, so a
    // still shows the run clip.
    if std::env::var("OPENHERO_SHOT_RUN").is_ok_and(|v| v == "1") && shot.frame > 4 {
        g.sprinting = true;
        g.movement = (0.0, 1.0);
    }
    // `OPENHERO_SHOT_BACK=1`: hold movement toward the camera, which is the
    // backpedal in the action style. The boom may pull into the head at a
    // wall, so use a short run.
    if std::env::var("OPENHERO_SHOT_BACK").is_ok_and(|v| v == "1") && shot.frame > 4 {
        g.movement = (0.0, -1.0);
    }
    // `OPENHERO_SHOT_STRAFE=1`: leave the doorway first, then move to the
    // right of the camera, where there is room for the action camera's boom.
    if std::env::var("OPENHERO_SHOT_STRAFE").is_ok_and(|v| v == "1") && shot.frame > 4 {
        g.movement = if shot.frame < 45 {
            (0.0, 1.0)
        } else {
            (1.0, 0.0)
        };
    }
    // `OPENHERO_SHOT_DIAGONAL=1`: leave the doorway, then move forward and
    // right at once, the direction only the blended clips can draw.
    if std::env::var("OPENHERO_SHOT_DIAGONAL").is_ok_and(|v| v == "1") && shot.frame > 4 {
        g.movement = if shot.frame < 45 {
            (0.0, 1.0)
        } else {
            (
                std::f32::consts::FRAC_1_SQRT_2,
                std::f32::consts::FRAC_1_SQRT_2,
            )
        };
    }
    // `OPENHERO_SHOT_JUMP=<frame>`: jump on that frame, so a still or a
    // sequence shows the driver's take-off, air and landing clips.
    if let Some(at) = std::env::var("OPENHERO_SHOT_JUMP")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        && shot.frame == at
    {
        act(
            g,
            &Frame {
                pressed: vec![Action::Jump],
                ..default()
            },
        );
    }
    // `OPENHERO_SHOT_MENU=1`: show the options screen, cursor on a binding.
    if shot.frame == 410 && std::env::var("OPENHERO_SHOT_MENU").is_ok_and(|v| v == "1") {
        g.menu.toggle();
        for _ in 0..5 {
            g.menu.nav(Nav::Down, &mut g.mapper.profiles);
        }
    }
    // The frames' own times between frame 60 and the shot, printed with it,
    // so a slower build shows as a number rather than a feeling.
    // The processor time is printed too, because a window the desktop hides
    // or leaves unfocused is drawn less often, which makes the wall-clock
    // time say little about the viewer's own cost.
    if shot.frame == 60 {
        shot.started = Some((std::time::Instant::now(), cpu_seconds()));
    }
    if shot.frame == shot.at
        && let Some((started, cpu)) = shot.started
        && shot.at > 60
    {
        let frames = (shot.at - 60) as f32;
        let processor = match (cpu, cpu_seconds()) {
            (Some(then), Some(now)) => format!(
                ", {:.2} ms of processor time a frame",
                (now - then) * 1000.0 / frames
            ),
            _ => String::new(),
        };
        println!(
            "frame time: {:.1} ms on average over {frames} frames{processor}",
            started.elapsed().as_secs_f32() * 1000.0 / frames
        );
    }
    // `OPENHERO_SHOT_SEQ=n` saves n frames in a row from `OPENHERO_SHOT_FRAME`
    // on, numbered from `path`, instead of the one still. Comparing them is how
    // a flicker is measured rather than guessed at: a still camera in a still
    // scene gives the same picture twice unless something is moving.
    let sequence: u32 = std::env::var("OPENHERO_SHOT_SEQ")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    // `OPENHERO_SHOT_STEP=k` keeps only every k-th frame of the sequence, so
    // n stills cover n times k frames, such as every shot of a conversation.
    let step: u32 = std::env::var("OPENHERO_SHOT_STEP")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(1)
        .max(1);
    let span = sequence * step;
    if shot.frame >= shot.at
        && (sequence == 0
            || (shot.frame < shot.at + span && (shot.frame - shot.at).is_multiple_of(step)))
    {
        let path = if sequence == 0 {
            shot.path.clone()
        } else {
            numbered(&shot.path, (shot.frame - shot.at) / step)
        };
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }
    let last = if sequence == 0 { 40 } else { span + 2 };
    if shot.frame == shot.at + last {
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;

    #[test]
    fn a_sequence_frame_keeps_its_folder_and_extension() {
        assert_eq!(numbered("/tmp/shot.png", 7), "/tmp/shot_007.png");
        assert_eq!(numbered("shot", 12), "shot_012");
    }

    #[test]
    fn a_path_mover_passes_its_points_and_loops() {
        let points = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ([10.0, 0.0, 0.0], [0.0, 90.0, 0.0]),
            ([10.0, 0.0, 10.0], [0.0, 180.0, 0.0]),
        ];
        let seg = PATH_SEGMENT_SECONDS;
        for (k, (at, _)) in points.iter().enumerate() {
            let (pos, _) = path_pose(&points, seg * k as f32);
            assert!(pos.distance(Vec3::from(*at)) < 1e-4, "point {k}: {pos}");
        }
        // After the last point it comes back round to the first.
        let (pos, _) = path_pose(&points, seg * 3.0);
        assert!(pos.distance(Vec3::ZERO) < 1e-4);
        // Halfway along a segment the turn is halfway between its ends.
        let (_, turn) = path_pose(&points, seg * 0.5);
        let want = viewer::model::placement_rotation([0.0, 45.0, 0.0]);
        assert!(turn.angle_between(want) < 1e-3);
    }
}
