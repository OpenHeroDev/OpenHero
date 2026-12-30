use super::*;
use bevy::ecs::world::World;
use saber_parts::bench::Look;
use saber_parts::design::Hilt;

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
            let size = window_size(stage, hud);
            assert!(size.x <= stage.x && size.y <= stage.y, "{size} on {stage}");
            assert!((size.x / size.y - SIZE.x / SIZE.y).abs() < 1e-3);
        }
    }
    assert_eq!(frame_spec(None).id, ID);
}

#[test]
fn a_crystals_own_colour_is_shown() {
    for (hue, plain, like) in [
        ("LTBLUE", "blue", "cyan"),
        ("MAGENTA", "purple", "magenta"),
        ("BLK_RED", "red", "black-red"),
        ("RED", "red", "red"),
    ] {
        let like = picked_glow(blade::find(like).unwrap());
        assert_eq!(own_glow(Some(hue), plain), Some(like), "{hue}");
    }
    // One the workbench does not offer has its plain colour.
    let green = own_glow(Some("BLK_GREEN"), "green").unwrap();
    assert!(green.dark);
    assert_eq!(green.colour, own_glow(None, "green").unwrap().colour);
}

#[test]
fn keys_and_gamepad_do_the_same() {
    use GamepadButton as B;
    use KeyCode as K;
    for tab in Tab::ALL {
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
            (K::KeyR, B::West),
            (K::KeyF, B::South),
            (K::Escape, B::East),
        ] {
            assert_eq!(key_press(tab, false, key), pad_press(tab, false, button));
        }
    }
    assert_eq!(
        key_press(Tab::Parts, false, K::ArrowDown),
        Some(Press::Bench(Act::TurnPart(1)))
    );
    assert_eq!(
        key_press(Tab::Blade, false, K::ArrowRight),
        Some(Press::Bench(Act::TurnLook(1)))
    );
    assert_eq!(
        key_press(Tab::Blade, false, K::ArrowDown),
        Some(Press::Bench(Act::TurnSection(1)))
    );
    assert_eq!(
        key_press(Tab::Materials, true, K::ArrowDown),
        Some(Press::Bench(Act::Accents(false)))
    );
}

#[test]
fn only_the_players_own_sabers_are_the_ones_carried() {
    use bevy::ecs::system::RunSystemOnce;
    use viewer_bodies::driven::hand_of;
    let mut world = World::new();
    let mut dress = |id: play::EntityId, sabers: &[(&str, usize, &str)]| {
        let body = world.spawn(Body(id)).id();
        for (slot, blades, colour) in sabers {
            let hand = world.spawn(ChildOf(body)).id();
            for _ in 0..*blades {
                let hand_name = hand_of(slot);
                let blade =
                    WeaponFxAnchor::new("saber".into(), None, colour.to_string(), hand_name);
                world.spawn((blade, ChildOf(hand)));
            }
        }
    };
    let other = play::EntityId(viewer::PLAYER.0 + 1);
    dress(other, &[("mainhand", 1, "red"), ("offhand", 2, "blue")]);
    let own = [("offhand", 1, "red"), ("mainhand", 2, "green")];
    dress(viewer::PLAYER, &own);
    // The same body, being dressed again.
    dress(viewer::PLAYER, &own);
    let (has, colours) = world
        .run_system_once(
            |blades: Blades, parents: Query<&'static ChildOf>, bodies: Query<&'static Body>| {
                carried(&blades, &parents, &bodies)
            },
        )
        .unwrap();
    assert_eq!(has, Carried { main: 2, off: 1 });
    for (colour, name) in colours.iter().zip(["green", "red"]) {
        assert_eq!(
            Some(colour.colour),
            swtor_world::appearance::saber_colour_from_name(name)
        );
    }
}

/// Draws the window to pictures, one for each tab, without the game: to look
/// at, not to pass or fail.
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
        own: [own_glow(Some("BLUE"), "blue").unwrap(); 2],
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
            let bench = state.hands.as_ref().unwrap().bench();
            if let Ok(node) = viewport.single() {
                state.stage.update(
                    &mut commands,
                    stage::Wanted {
                        show: bench.show(&state.catalog).unwrap(),
                        tab: bench.tab,
                        blade: state.glow(),
                    },
                    node.size().as_uvec2(),
                    &state.catalog,
                    &mut stores,
                );
            }
            let view = draw::View {
                state,
                scale: TALL as f32 / DESIGN_HEIGHT,
                font: words.0.clone(),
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
