use super::*;
use crate::menu_focus::symbols::Family;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;
use saber_parts::blade;
use saber_parts::design::Hilt;
use viewer_bodies::WeaponFxSpec;
use viewer_bodies::driven::WeaponFxAnchor;

#[test]
fn the_window_fits_every_screen() {
    for (w, h) in [
        (1280, 720),
        (1280, 800),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        let stage = Vec2::new(w as f32, h as f32);
        for hud in [0.5, 1.0, 1.5] {
            let (size, _) = window_size(stage, hud.into());
            assert!(size.x <= stage.x && size.y <= stage.y, "{size} on {stage}");
            assert!((size.x / size.y - SIZE.x / SIZE.y).abs() < 1e-3);
        }
    }
    assert_eq!(frame_spec(None).id, ID);
}

/// Every colour's button is on the smallest window, in rows of its width.
#[test]
fn all_colours_fit_the_smallest_screen() {
    let (size, _) = window_size(Vec2::new(1280.0, 800.0), 1.0.into());
    let scale = (size / Vec2::new(DESIGN_HEIGHT * 1.7, DESIGN_HEIGHT)).min_element();
    let within = size.x - 2.0 * 16.0 * scale;
    let [wide, tall] = draw::COLOUR;
    let count = draw::IN_ROW as f32;
    let row = count * wide + (count - 1.0) * draw::COLOUR_GAP;
    assert!(row * scale <= within, "{row} at {scale} on {within}");
    // More than the 113 colours there are leave half the window to the rest.
    let rows = 121_f32.div_euclid(count) + 1.0;
    assert!(rows * (tall + draw::COLOUR_GAP) < DESIGN_HEIGHT / 2.0);
}

#[test]
fn keys_and_gamepad_do_the_same() {
    use GamepadButton as B;
    use KeyCode as K;
    let on = |tab, look, accents| At { tab, look, accents };
    for (tab, look) in Tab::ALL.into_iter().flat_map(|t| Look::ALL.map(|l| (t, l))) {
        let at = on(tab, look, false);
        for (key, button) in [
            (K::ArrowUp, B::DPadUp),
            (K::ArrowDown, B::DPadDown),
            (K::ArrowLeft, B::DPadLeft),
            (K::ArrowRight, B::DPadRight),
            (K::KeyQ, B::LeftTrigger),
            (K::KeyE, B::RightTrigger),
            (K::KeyZ, B::LeftTrigger2),
            (K::KeyX, B::RightTrigger2),
            (K::KeyB, B::North),
            (K::KeyC, B::LeftThumb),
            (K::KeyH, B::RightThumb),
            (K::KeyV, B::Select),
            (K::KeyR, B::West),
            (K::KeyF, B::South),
            (K::Escape, B::East),
        ] {
            assert!(key_press(at, key).is_some());
            assert_eq!(key_press(at, key), pad_press(at, button));
        }
    }
    let bench = |at, key| match key_press(at, key) {
        Some(Press::Bench(act)) => act,
        other => panic!("{other:?}"),
    };
    let (colour, effect) = (Look::Colour, Look::Effect);
    let parts = on(Tab::Parts, colour, false);
    assert_eq!(bench(parts, K::ArrowDown), Act::TurnPart(1));
    let accents = on(Tab::Materials, colour, true);
    assert_eq!(bench(accents, K::ArrowDown), Act::Accents(false));
    // The colours are in rows, and the effects are not.
    let row = draw::IN_ROW as i32;
    let colours = on(Tab::Blade, colour, false);
    assert_eq!(bench(colours, K::ArrowRight), Act::TurnLook(1));
    assert_eq!(bench(colours, K::ArrowDown), Act::LookRow(row));
    assert_eq!(bench(colours, K::ArrowUp), Act::LookRow(-row));
    assert_eq!(bench(colours, K::KeyX), Act::TurnSection(1));
    let effects = on(Tab::Blade, effect, false);
    assert_eq!(bench(effects, K::ArrowDown), Act::TurnSection(1));
}

/// An equipped lightsaber with one blade in this colour.
fn saber(hue: &str, hand: &'static str) -> Arc<WornSaber> {
    let fx = WeaponFxSpec {
        fx_spec: "all_lightsaber_dynamic".into(),
        hue_name: Some(hue.into()),
        weapon_color: "blue".into(),
        hand,
        point: "fx_saber".into(),
        saber: true,
        other_hilt: false,
        tuning: None,
    };
    let at = Transform::from_xyz(0.0, 0.1, 0.0);
    Arc::new(WornSaber {
        pieces: Vec::new(),
        blades: Blades {
            blades: vec![(fx, at)],
            points: vec![
                ("fx_saber".into(), at),
                (String::new(), Transform::IDENTITY),
            ],
        },
        low: -0.1,
        high: 0.1,
        lightsaber: true,
    })
}

/// A workbench with a hilt for each hand, and a lightsaber equipped in each.
fn workbench() -> SaberBench {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/saber-parts");
    let catalog = Arc::new(Catalog::read([folder]));
    let hilt = Hilt::single("fusion_emitter", "hex_shroud", "rook_pommel");
    let saved = Design {
        main_hand: Some(hilt.clone()),
        off_hand: Some(hilt),
    };
    SaberBench {
        hands: Hands::open(&catalog, Some(&saved), false),
        saved: Some(saved),
        catalog,
        worn: [Some(saber("RED", "RIGHT")), Some(saber("BLK_RED", "LEFT"))],
        carried: Carried { main: 1, off: 1 },
        ..default()
    }
}

#[test]
fn no_button_covers_another() {
    use crate::flash::window_frame::pad_tests::drawn;
    use bevy::ui::UiGlobalTransform;
    let size = UVec2::new(1224, DESIGN_HEIGHT as u32);
    // The last one is the keyboard.
    for pad in Family::ALL.map(Some).into_iter().chain([None]) {
        let mut state = workbench();
        state.pad = pad.is_some();
        let view = draw::View {
            state: &state,
            family: pad.unwrap_or_default(),
            scale: 1.0,
            font: None,
            bold: None,
        };
        let mut app = drawn(size, |commands| {
            let root = draw::spawn_root(commands);
            let whole = Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            };
            let mut root = commands.entity(root);
            root.insert(whole).with_children(|to| view.draw(to));
        });
        let world = app.world_mut();
        let mut buttons = world.query::<(&Press, &ComputedNode, &UiGlobalTransform)>();
        let buttons: Vec<(Press, Rect)> = buttons
            .iter(world)
            .map(|(press, node, at)| {
                let rect = Rect::from_center_size(at.translation, node.size());
                (*press, rect)
            })
            .collect();
        for (n, (a, first)) in buttons.iter().enumerate() {
            for (b, second) in &buttons[n + 1..] {
                let both = first.intersect(*second).size();
                assert!(both.min_element() < 1.0, "{pad:?}: {a:?} covers {b:?}");
            }
        }
    }
}

/// Does a press as the window does while the equipped lightsaber is shown.
fn press(state: &mut SaberBench, press: Press) {
    match state.press_equipped(press) {
        Some(Press::Bench(act)) => {
            let hands = state.hands.as_mut().unwrap();
            hands.act(&state.catalog, act);
        }
        Some(Press::Hand(side)) => {
            let hands = state.hands.as_mut().unwrap();
            hands.pick(&state.catalog, side);
        }
        _ => {}
    }
}

fn shown(state: &SaberBench) -> (stage::Subject, Option<String>) {
    let (wanted, blades) = state.wanted(None).unwrap().expect("a lightsaber to show");
    let hue = blades.map(|b| b.blades[0].0.hue_name.clone().unwrap_or_default());
    (wanted.subject, hue)
}

#[test]
fn the_equipped_lightsaber_takes_the_place_of_the_built_hilt() {
    let mut state = workbench();
    let built = shown(&state);
    assert!(matches!(built, (stage::Subject::Built(_), None)));
    let design = |s: &SaberBench| {
        let hands = s.hands.as_ref().unwrap();
        hands.design(&s.catalog, s.saved.as_ref())
    };
    let before = design(&state);

    state.equipped = true;
    let is = |s: &SaberBench, off: usize, lit: Option<&str>| {
        let own = stage::Subject::Worn(s.worn[off].clone().unwrap());
        let (subject, hue) = shown(s);
        assert!(subject == own);
        assert_eq!(hue.as_deref(), lit);
    };
    is(&state, 0, None);
    press(&mut state, Press::Bench(Act::Blade));
    is(&state, 0, Some("RED"));
    press(&mut state, Press::Hand(Side::Off));
    is(&state, 1, Some("BLK_RED"));
    // Nothing changes the hilt that is not in sight.
    for other in [
        Press::Bench(Act::Colour(Some(3))),
        Press::Bench(Act::TurnPart(1)),
        Press::Random,
        Press::Save,
        Press::Restore,
    ] {
        assert_eq!(state.press_equipped(other), None);
    }
    assert!(state.equipped);
    assert_eq!(design(&state), before);

    // The tabs lead back to it.
    press(&mut state, Press::Bench(Act::Tab(Tab::Blade)));
    assert!(!state.equipped);
    assert!(matches!(shown(&state).0, stage::Subject::Built(_)));

    // Without a lightsaber in the hand there are words in its place.
    state.equipped = true;
    state.worn[1] = None;
    assert!(state.wanted(None).unwrap().is_none());
    assert!(state.worn().is_err_and(|why| why.contains("off hand")));
    // A weapon with an effect on it is not yet a lightsaber.
    press(&mut state, Press::Hand(Side::Main));
    Arc::get_mut(state.worn[0].as_mut().unwrap())
        .unwrap()
        .lightsaber = false;
    assert!(state.worn().is_err());
}

#[test]
fn a_built_blade_is_lit_in_the_picked_colour() {
    let mut state = workbench();
    let act = |state: &mut SaberBench, act| {
        let hands = state.hands.as_mut().unwrap();
        hands.act(&state.catalog, act);
    };
    // With both hands picked, both would get the colour.
    let hands = state.hands.as_mut().unwrap();
    hands.pick(&state.catalog, Side::Main);
    // The tab lights the blade.
    act(&mut state, Act::Tab(Tab::Blade));
    // Before one is picked it is the equipped saber's own.
    assert_eq!(shown(&state).1.as_deref(), Some("RED"));
    act(&mut state, Act::Colour(Some(3)));
    assert_eq!(shown(&state).1.as_deref(), Some("GREEN"));
    // The off hand has its own saber, and its own hilt.
    let hands = state.hands.as_mut().unwrap();
    hands.pick(&state.catalog, Side::Off);
    assert_eq!(shown(&state).1.as_deref(), Some("BLK_RED"));
    act(&mut state, Act::Blade);
    assert_eq!(shown(&state).1, None);
}

/// Runs the stage for some frames, as the window does.
fn frames(world: &mut World, count: usize) {
    for _ in 0..count {
        world
            .run_system_once(
                |mut commands: Commands,
                 mut state: ResMut<SaberBench>,
                 mut stores: stage::Stores| {
                    let state = &mut *state;
                    match state.wanted(None).unwrap() {
                        Some((wanted, blades)) => state.stage.update(
                            &mut commands,
                            wanted,
                            blades,
                            UVec2::new(400, 100),
                            &state.catalog,
                            &mut stores,
                        ),
                        None => state.stage.put_out(&mut commands),
                    }
                },
            )
            .unwrap();
    }
}

#[test]
fn a_lit_blade_leaves_nothing_behind() {
    let mut world = World::new();
    world.init_resource::<Assets<Mesh>>();
    world.init_resource::<Assets<StandardMaterial>>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<Assets<crate::portrait::PreviewPicture>>();
    let mut state = workbench();
    state.equipped = true;
    world.insert_resource(state);
    frames(&mut world, 2);
    let anchors = |world: &mut World| {
        let mut all = world.query::<(&WeaponFxAnchor, &custom_saber::DrawnApart)>();
        let hues = all.iter(world).map(|(a, _)| a.hue_name.clone().unwrap());
        hues.collect::<Vec<_>>()
    };
    let press = |world: &mut World, p| press(&mut world.resource_mut::<SaberBench>(), p);
    let entities = |world: &World| world.resource::<SaberBench>().stage.blade_entities();
    let gone = |world: &World, all: &[Entity]| {
        assert!(!all.is_empty());
        assert!(all.iter().all(|e| world.get_entity(*e).is_err()));
    };
    assert!(anchors(&mut world).is_empty());

    // Turned on, it is there once, and stays the same one.
    press(&mut world, Press::Bench(Act::Blade));
    frames(&mut world, 1);
    let lit = entities(&world);
    frames(&mut world, 3);
    assert_eq!(anchors(&mut world), ["RED"]);
    assert_eq!(entities(&world), lit);

    // The other hand's blade takes its place.
    press(&mut world, Press::Hand(Side::Off));
    frames(&mut world, 1);
    gone(&world, &lit);
    assert_eq!(anchors(&mut world), ["BLK_RED"]);

    // Turned off, it is gone.
    let lit = entities(&world);
    press(&mut world, Press::Bench(Act::Blade));
    frames(&mut world, 1);
    gone(&world, &lit);
    assert!(anchors(&mut world).is_empty());

    // So it is without a saber in the hand, and when the window closes.
    press(&mut world, Press::Bench(Act::Blade));
    frames(&mut world, 1);
    let lit = entities(&world);
    let saber = world.resource_mut::<SaberBench>().worn[1].take();
    frames(&mut world, 1);
    gone(&world, &lit);
    world.resource_mut::<SaberBench>().worn[1] = saber;
    frames(&mut world, 1);
    let lit = entities(&world);
    world
        .run_system_once(|mut commands: Commands, mut state: ResMut<SaberBench>| {
            state.stage.clear(&mut commands);
        })
        .unwrap();
    gone(&world, &lit);
    assert!(anchors(&mut world).is_empty());
    let mut cameras = world.query::<&Camera>();
    assert_eq!(cameras.iter(&world).count(), 0);
}

/// Draws the window to pictures, one for each tab, without the game: to look
/// at, not to pass or fail. A blade that is on is not in them, because its
/// effect comes from the game's files.
///
/// `SABER_PARTS=<saber-parts folder> SABER_OUT=<folder> cargo test -p openhero
/// saber_bench_pictures -- --ignored`
///
/// The game's own font is in its files. `SABER_FONT=<a .ttf file>` draws the
/// words in another.
#[test]
#[ignore = "draws pictures; needs a folder of parts and a graphics driver"]
fn saber_bench_pictures() {
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};

    let folder = std::env::var("SABER_PARTS").expect("SABER_PARTS");
    let out = std::env::var("SABER_OUT").expect("SABER_OUT");
    let catalog = Arc::new(Catalog::read([folder]));
    let mut hilt = Hilt::single("fusion_emitter", "hex_shroud", "rook_pommel");
    hilt = hilt.finished("black", "brass");

    #[derive(Resource)]
    struct Picture(Handle<Image>);
    #[derive(Resource)]
    struct Words(Option<Handle<Font>>);
    const WIDE: u32 = 1960;
    const TALL: u32 = 1100;

    let mut app = App::new();
    #[cfg(target_os = "linux")]
    crate::insert_dlss_project_id(&mut app);
    app.add_plugins(
        DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>(),
    )
    .add_plugins((
        viewer::uber::UberPlugin,
        viewer::uber_hueable::UberHueablePlugin,
        UiMaterialPlugin::<crate::portrait::PreviewPicture>::default(),
    ));
    crate::portrait::embed_picture_shader(&mut app);
    let font = std::env::var("SABER_FONT").ok().map(|path| {
        let font = Font::from_bytes(std::fs::read(path).expect("the font"));
        app.world_mut().resource_mut::<Assets<Font>>().add(font)
    });
    app.insert_resource(Words(font));
    let saved = Design {
        main_hand: Some(hilt.clone()),
        off_hand: Some(hilt),
    };
    app.insert_resource(SaberBench {
        hands: Hands::open(&catalog, Some(&saved), false),
        saved: Some(saved),
        catalog,
        carried: Carried { main: 1, off: 1 },
        ..default()
    })
    .add_systems(
        Startup,
        |mut commands: Commands, mut images: ResMut<Assets<Image>>| {
            let mut image =
                Image::new_target_texture(WIDE, TALL, TextureFormat::Rgba8UnormSrgb, None);
            image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
            let image = images.add(image);
            commands.insert_resource(Picture(image.clone()));
            commands.spawn((
                Camera2d,
                bevy::camera::RenderTarget::Image(image.into()),
                IsDefaultUiCamera,
            ));
        },
    )
    .add_systems(
        Update,
        |mut commands: Commands,
         mut state: ResMut<SaberBench>,
         viewport: Query<&ComputedNode, With<Viewport>>,
         mut root: Query<(&mut Node, &mut Visibility), With<BenchRoot>>,
         words: Res<Words>,
         mut stores: stage::Stores| {
            let state = &mut *state;
            let root_id = *state
                .root
                .get_or_insert_with(|| draw::spawn_root(&mut commands));
            if let Ok((mut node, mut seen)) = root.single_mut() {
                node.width = Val::Percent(100.0);
                node.height = Val::Percent(100.0);
                *seen = Visibility::Visible;
            }
            if let Ok(node) = viewport.single()
                && let Some((wanted, blades)) = state.wanted(None).unwrap()
            {
                state.stage.update(
                    &mut commands,
                    wanted,
                    blades,
                    node.size().as_uvec2(),
                    &state.catalog,
                    &mut stores,
                );
            }
            let view = draw::View {
                state,
                family: Family::SteamDeck,
                scale: TALL as f32 / DESIGN_HEIGHT,
                font: words.0.clone(),
                bold: None,
            };
            let now = view.fingerprint();
            if now != state.drawn {
                commands
                    .entity(root_id)
                    .despawn_children()
                    .with_children(|to| view.draw(to));
                state.drawn = now;
            }
        },
    );
    app.finish();
    app.cleanup();
    let steps: [(&str, &[Act]); 9] = [
        ("parts", &[]),
        ("shroud", &[Act::TurnSection(1)]),
        ("materials", &[Act::Tab(Tab::Materials), Act::Blade]),
        ("blade", &[Act::Tab(Tab::Blade)]),
        ("blade_green", &[Act::Colour(Some(3))]),
        ("blade_black_red", &[Act::Colour(Some(10))]),
        ("effect", &[Act::Look(Look::Effect), Act::TurnLook(2)]),
        ("tuning", &[Act::Look(Look::Tuning), Act::TurnLook(1)]),
        (
            "double",
            &[
                Act::Double(true),
                Act::Blade,
                Act::Tab(Tab::Materials),
                Act::Blade,
            ],
        ),
    ];
    for (name, acts) in steps {
        {
            let mut state = app.world_mut().resource_mut::<SaberBench>();
            let state = &mut *state;
            for act in acts {
                state.hands.as_mut().unwrap().act(&state.catalog, *act);
            }
        }
        for _ in 0..40 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert_eq!(app.world().resource::<SaberBench>().stage.problem, None);
        let picture = app.world().resource::<Picture>().0.clone();
        let to = format!("{out}/bench_{name}.png");
        app.world_mut()
            .spawn(Screenshot::image(picture))
            .observe(save_to_disk(to));
        for _ in 0..12 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
}
