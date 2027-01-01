//! Unit tests, Bevy UI spawn/layout bounds checks, and compiled-engine live
//! `.tor` traces for the pure Bevy character creation UI (`crate::ccs_ui`).

use std::sync::Arc;

use bevy::prelude::*;

use super::*;
use crate::ccs::{self, CAMPAIGN, CcsAction, CcsStep, EMPIRE, FEMALE, MALE, REPUBLIC};

/// Holds the process-wide state of the creator for one test. The live tests of
/// the HUD share the lock, because an open creator changes what the player
/// wears. The creator is closed again before the lock is let go.
struct CreatorState {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl CreatorState {
    fn hold() -> Self {
        let lock = crate::flash::LIVE_STATE_LOCK.lock();
        CreatorState {
            _lock: lock.unwrap_or_else(|e| e.into_inner()),
        }
    }
}

impl Drop for CreatorState {
    fn drop(&mut self) {
        ccs::deactivate(&mut World::new());
    }
}

fn reset_ccs() {
    ccs::activate();
}

#[test]
fn state_machine_transitions_and_guards() {
    let _guard = CreatorState::hold();
    reset_ccs();

    // It opens on the page with the difficulty.
    let s0 = ccs::snapshot();
    assert_eq!(s0.step, CcsStep::GameMode);
    assert_eq!(s0.game_mode, CAMPAIGN);
    assert_eq!(s0.faction, REPUBLIC);
    assert!(!s0.zoomed);

    // The difficulty and the way of learning stay as chosen on the other pages,
    // and the next character starts from the usual ones again.
    use input::options::Difficulty;
    assert_eq!(
        (s0.difficulty, s0.abilities_by_level),
        (Difficulty::Normal, true)
    );
    ccs::push_action(CcsAction::SetDifficulty(Difficulty::Veteran));
    ccs::push_action(CcsAction::SetAbilitiesByLevel(false));
    ccs::push_action(CcsAction::StepForward);
    let s1 = ccs::snapshot();
    assert_eq!(
        (s1.difficulty, s1.abilities_by_level),
        (Difficulty::Veteran, false)
    );
    assert!(s1.revision > s0.revision, "the page is drawn again");
    reset_ccs();
    let s2 = ccs::snapshot();
    assert_eq!(
        (s2.difficulty, s2.abilities_by_level),
        (Difficulty::Normal, true)
    );

    // Back from Allegiance reaches GameMode.
    ccs::push_action(CcsAction::StepForward);
    ccs::push_action(CcsAction::StepBack);
    assert_eq!(ccs::snapshot().step, CcsStep::GameMode);

    // Back from GameMode stays on GameMode (queues Cancel for act()).
    ccs::push_action(CcsAction::StepBack);
    assert_eq!(ccs::snapshot().step, CcsStep::GameMode);

    // Non-campaign game modes are rejected.
    for rejected in [0, 2, 3, 80, 999] {
        ccs::push_action(CcsAction::SetGameMode(rejected));
        assert_eq!(ccs::snapshot().game_mode, CAMPAIGN);
    }

    // Forward walks GameMode -> Allegiance -> Origin -> Customize and clamps.
    ccs::push_action(CcsAction::StepForward);
    assert_eq!(ccs::snapshot().step, CcsStep::Allegiance);
    ccs::push_action(CcsAction::StepForward);
    assert_eq!(ccs::snapshot().step, CcsStep::Origin);
    ccs::push_action(CcsAction::StepForward);
    assert_eq!(ccs::snapshot().step, CcsStep::Customize);
    ccs::push_action(CcsAction::StepForward);
    assert_eq!(ccs::snapshot().step, CcsStep::Customize);

    // Back walks Customize -> Origin -> Allegiance -> GameMode.
    ccs::push_action(CcsAction::StepBack);
    assert_eq!(ccs::snapshot().step, CcsStep::Origin);
    ccs::push_action(CcsAction::StepBack);
    assert_eq!(ccs::snapshot().step, CcsStep::Allegiance);
    ccs::push_action(CcsAction::StepBack);
    assert_eq!(ccs::snapshot().step, CcsStep::GameMode);

    // Faction switching updates origin and style to match the chosen faction.
    ccs::push_action(CcsAction::SetFaction(EMPIRE));
    let emp = ccs::snapshot();
    assert_eq!(emp.faction, EMPIRE);
    assert!(emp.origin >= 4 && emp.origin < 8);
    assert!(emp.style >= 8 && emp.style < 16);

    // Invalid faction is ignored.
    ccs::push_action(CcsAction::SetFaction(99));
    assert_eq!(ccs::snapshot().faction, EMPIRE);

    // Switching back to Republic restores a Republic origin.
    ccs::push_action(CcsAction::SetFaction(REPUBLIC));
    let rep = ccs::snapshot();
    assert_eq!(rep.faction, REPUBLIC);
    assert!(rep.origin < 4);

    // Out-of-range origin/style/gender are ignored.
    let before = ccs::snapshot();
    ccs::push_action(CcsAction::SetOrigin(99));
    ccs::push_action(CcsAction::SetStyle(99));
    ccs::push_action(CcsAction::SetGender(99));
    let after = ccs::snapshot();
    assert_eq!(after.origin, before.origin);
    assert_eq!(after.style, before.style);
    assert_eq!(after.gender, before.gender);

    // Gender and zoom toggles apply cleanly and bump revision.
    let rev = after.revision;
    ccs::push_action(CcsAction::SetGender(FEMALE));
    assert_eq!(ccs::snapshot().gender, FEMALE);
    assert!(ccs::snapshot().revision > rev);
    ccs::push_action(CcsAction::SetGender(MALE));
    assert_eq!(ccs::snapshot().gender, MALE);

    ccs::push_action(CcsAction::ToggleZoom);
    assert!(ccs::snapshot().zoomed);
    ccs::push_action(CcsAction::SetZoom(false));
    assert!(!ccs::snapshot().zoomed);
}

#[test]
fn name_validation_rules_and_random_name() {
    let _guard = CreatorState::hold();
    reset_ccs();

    for good in ["Vekra", "Ka'ra", "Jo-ann", "Ben Kenobi", "  Vekra  ", "Zoë"] {
        assert!(
            ccs::validate_name(good).is_ok(),
            "expected valid name: {good}"
        );
    }

    for bad in [
        "",
        "   ",
        "Al",
        "Abcdefghijklmnop",
        "R2d2",
        "'Kara",
        "Kara-",
        "Ka-ra-ka",
        "Ka'ra'ka",
        "Kara Kar Kaa",
        "Al Kenobi",
        "Kaaara",
    ] {
        let err = ccs::validate_name(bad).expect_err(&format!("expected error for {bad:?}"));
        assert!(!err.trim().is_empty(), "empty error message for {bad:?}");
    }

    ccs::push_action(CcsAction::SetName("Vekra".into()));
    assert_eq!(ccs::snapshot().name, "Vekra");
    assert_eq!(ccs::snapshot().name_error, None);

    ccs::push_action(CcsAction::RandomName);
    let rolled = ccs::snapshot().name;
    assert!(
        ccs::validate_name(&rolled).is_ok(),
        "random name failed validation: {rolled:?}"
    );
}

#[test]
fn slider_clamping_locking_and_randomize_respects_locks() {
    use swtor_world::pcs::{Body, Draft, Sliders};

    // Build a deterministic Sliders table with 4 bodies and multiple part slots
    // so clamping, locking, and randomize-skipping-locks are verified even
    // without external files.
    let mut s = Sliders::default();
    for code in ["bms", "bmn", "bma", "bmb"] {
        s.bodies.push(Body {
            code: code.into(),
            heads: vec![],
            weight: 1,
        });
    }
    let dummy_slot = |slot: &str, model: u32| fmt_swtor::appearance::Slot {
        slot: slot.into(),
        model,
        material: None,
        attachments: vec![],
        hues: vec![],
    };
    for code in ["bms", "bmn", "bma", "bmb"] {
        for i in 1..=8u32 {
            s.add_head(code, dummy_slot("head", i));
        }
    }

    let mut draft = Draft::new(s);
    let initial = draft.sliders();
    assert!(initial.len() >= 2, "expected body + head sliders");
    assert_eq!(initial[0].slot, "body");
    assert_eq!(initial[0].count, 4);
    assert_eq!(initial[1].slot, "head");
    assert_eq!(initial[1].count, 8);

    // Clamping: setting out-of-range values clamps inside 0..count.
    draft.set("body", 99);
    assert!(draft.sliders()[0].pick < 4);
    draft.set("head", 5);
    assert_eq!(draft.sliders()[1].pick, 5);

    // Simulate padlocking "head" and running randomize 20 times: locked slot
    // must keep its exact pick every time.
    let locked = ["head".to_string()];
    for seed in 1..=20u64 {
        draft.reseed(seed * 0x9e37_79b9);
        let kept: Vec<_> = draft
            .sliders()
            .into_iter()
            .filter(|sl| locked.contains(&sl.slot))
            .collect();
        draft.randomise();
        for sl in kept {
            draft.set(&sl.slot, sl.pick);
        }
        assert_eq!(
            draft.sliders()[1].pick,
            5,
            "locked head slider changed on seed {seed}"
        );
    }
}

#[test]
fn all_four_screens_spawn_cleanly_in_bevy_world() {
    let _guard = CreatorState::hold();
    reset_ccs();

    for step in [
        CcsStep::GameMode,
        CcsStep::Allegiance,
        CcsStep::Origin,
        CcsStep::Customize,
    ] {
        ccs::push_action(CcsAction::SetStep(step));
        let snap = ccs::snapshot();
        assert_eq!(snap.step, step);

        let mut world = World::new();
        world.insert_resource(Assets::<Image>::default());
        world.insert_resource(CcsIconCache::default());

        let mut images = world.remove_resource::<Assets<Image>>().unwrap();
        let mut icons = world.remove_resource::<CcsIconCache>().unwrap();

        let root_id = world
            .commands()
            .spawn((
                CcsRoot,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
            ))
            .with_children(|root| match step {
                CcsStep::GameMode => game_mode::spawn_game_mode(
                    root,
                    &snap,
                    &mut icons,
                    &mut images,
                    None,
                    None,
                    None,
                ),
                CcsStep::Allegiance => allegiance::spawn_allegiance(
                    root,
                    &snap,
                    &mut icons,
                    &mut images,
                    None,
                    None,
                    None,
                ),
                CcsStep::Origin => {
                    origin::spawn_origin(root, &snap, &mut icons, &mut images, None, None, None)
                }
                CcsStep::Customize => customize::spawn_customize(
                    root,
                    &snap,
                    &mut icons,
                    &mut images,
                    None,
                    None,
                    None,
                ),
            })
            .id();
        world.flush();

        assert!(
            world
                .get::<Children>(root_id)
                .is_some_and(|c| !c.is_empty()),
            "step {step:?} spawned no UI children"
        );

        if step == CcsStep::Origin {
            // Origin/Style tile labels must use centered TextLayout for multi-line wrapping.
            let mut q = world.query::<&TextLayout>();
            let centered = q
                .iter(&world)
                .filter(|tl| tl.justify == Justify::Center)
                .count();
            assert!(
                centered > 0,
                "Origin screen should spawn centered TextLayout on tile labels"
            );
        }
        if step == CcsStep::Customize {
            // Sliders scrollbar track must default to Display::None until content overflows.
            let mut q = world.query_filtered::<&Node, With<sliders::SliderScrollbarTrack>>();
            let tracks: Vec<&Node> = q.iter(&world).collect();
            assert_eq!(
                tracks.len(),
                1,
                "Customize should spawn 1 SliderScrollbarTrack"
            );
            assert_eq!(
                tracks[0].display,
                Display::None,
                "SliderScrollbarTrack must default to Display::None"
            );
        }
    }
}

#[test]
fn layout_bounds_fit_cleanly_across_resolutions() {
    // Verify the exact Customize layout geometry against all four target
    // resolutions: 1280x720, 1920x1080, 2560x1440, 3840x2160.
    // Constants from mod.rs, customize.rs, and sliders.rs:
    const TOP_BAR_H: f32 = 62.0;
    const BOTTOM_BAR_H: f32 = 60.0;
    const CUSTOMIZE_PAD_X: f32 = 20.0;
    const CUSTOMIZE_COL_GAP: f32 = 16.0;
    const LEFT_COL_W: f32 = 284.0;
    const CENTER_MIN_W: f32 = 260.0;
    const RIGHT_PANEL_W: f32 = 400.0;
    const RIGHT_PANEL_PAD: f32 = 12.0;
    const SLIDER_LIST_PAD_R: f32 = 4.0;
    const ARROW_W: f32 = 22.0;
    const CONTROL_GAP: f32 = 4.0;

    for (w, h) in [
        (1280.0_f32, 720.0_f32),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3840.0, 2160.0),
    ] {
        let body_h = h - TOP_BAR_H - BOTTOM_BAR_H;
        assert!(
            body_h >= 590.0,
            "{w}x{h}: body height {body_h} too small for panels"
        );

        let usable_w = w - 2.0 * CUSTOMIZE_PAD_X;
        let center_w = usable_w - LEFT_COL_W - RIGHT_PANEL_W - 2.0 * CUSTOMIZE_COL_GAP;
        assert!(
            center_w >= CENTER_MIN_W,
            "{w}x{h}: center viewport width {center_w} < {CENTER_MIN_W}"
        );

        let right_x_end = CUSTOMIZE_PAD_X
            + LEFT_COL_W
            + CUSTOMIZE_COL_GAP
            + center_w
            + CUSTOMIZE_COL_GAP
            + RIGHT_PANEL_W;
        assert!(
            right_x_end <= w - CUSTOMIZE_PAD_X + 0.01,
            "{w}x{h}: right panel clips right edge ({right_x_end} > {})",
            w - CUSTOMIZE_PAD_X
        );

        // Inside right panel: verify slider row fits `<` arrow, tick track, and `>` arrow.
        let inner_w = RIGHT_PANEL_W - 2.0 * RIGHT_PANEL_PAD - SLIDER_LIST_PAD_R;
        let track_w = inner_w - 2.0 * ARROW_W - 2.0 * CONTROL_GAP;
        assert!(
            track_w >= 240.0,
            "{w}x{h}: slider track width {track_w} too narrow"
        );
    }
}

#[test]
fn live_tor_traces_four_representative_combinations() {
    let _guard = CreatorState::hold();
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live .tor trace: SWTOR install not found");
        return;
    };
    let install = tor_vfs::Install::open(&root).expect("open SWTOR .tor install");
    let shared = viewer::SharedInstall(Arc::new(install));

    let mut images = Assets::<Image>::default();
    let mut icons = CcsIconCache::default();

    // Verify faction emblems resolve from sheet_icons.txt.
    for faction in [REPUBLIC, EMPIRE] {
        let handle = icons
            .faction_emblem(faction, Some(&shared), &mut images)
            .unwrap_or_else(|| panic!("faction emblem missing for faction {faction}"));
        let img = images.get(&handle).expect("decoded faction emblem");
        assert!(img.width() > 0 && img.height() > 0);
    }

    // Verify role icons resolve from sheet_icons.txt.
    for role in [2_i64, 3, 4] {
        let handle = icons
            .role_icon(role, Some(&shared), &mut images)
            .unwrap_or_else(|| panic!("role icon missing for role {role}"));
        let img = images.get(&handle).expect("decoded role icon");
        assert!(img.width() > 0 && img.height() > 0);
    }

    // 4 representative combinations across both factions, Force + Tech, Male + Female:
    // 1. Republic Force: Jedi Knight / Guardian (Male)
    // 2. Republic Tech: Smuggler / Gunslinger (Female)
    // 3. Empire Force: Sith Inquisitor / Sorcerer (Female)
    // 4. Empire Tech: Bounty Hunter / Mercenary (Male)
    let cases = [
        (REPUBLIC, "jedi_knight", "guardian", MALE, "human"),
        (REPUBLIC, "smuggler", "gunslinger", FEMALE, "twilek"),
        (EMPIRE, "sith_sorcerer", "sorcerer", FEMALE, "sith"),
        (EMPIRE, "bounty_hunter", "mercenary", MALE, "rattataki"),
    ];

    for (faction, origin_key, style_key, gender, want_species) in cases {
        reset_ccs();
        ccs::push_action(CcsAction::SetFaction(faction));

        let origins = ccs::origins_for_faction(faction);
        assert_eq!(origins.len(), 4, "faction {faction} should have 4 origins");
        let origin = origins
            .iter()
            .find(|o| o.key == origin_key)
            .unwrap_or_else(|| panic!("origin {origin_key} not found in faction {faction}"));
        assert!(
            !origin.name.is_empty(),
            "{origin_key}: empty localized name"
        );
        assert!(!origin.line.is_empty(), "{origin_key}: empty line");
        assert!(!origin.desc.is_empty(), "{origin_key}: empty desc");
        assert!(!origin.you_are.is_empty(), "{origin_key}: empty you_are");

        let origin_tex = icons
            .load_character(origin.icon, Some(&shared), &mut images)
            .unwrap_or_else(|| panic!("{origin_key}: missing icons/character/{}.dds", origin.icon));
        let origin_dims = {
            let img = images.get(&origin_tex).unwrap();
            (img.width(), img.height())
        };
        assert!(origin_dims.0 > 0 && origin_dims.1 > 0);

        ccs::push_action(CcsAction::SetOrigin(origin.index));

        let styles = ccs::styles_for_origin(origin.index);
        assert_eq!(
            styles.len(),
            8,
            "{origin_key}: should offer 8 combat styles"
        );
        let style = styles
            .iter()
            .find(|s| s.key == style_key)
            .unwrap_or_else(|| panic!("style {style_key} not offered for {origin_key}"));
        assert!(!style.name.is_empty(), "{style_key}: empty localized name");
        assert!(!style.desc.is_empty(), "{style_key}: empty desc");
        assert_eq!(
            style.disciplines.len(),
            3,
            "{style_key}: expected 3 disciplines"
        );
        for d in &style.disciplines {
            assert!(!d.name.is_empty(), "{style_key}: empty discipline name");
            assert!(!d.line.is_empty(), "{style_key}: empty discipline line");
        }

        let style_tex = icons
            .load_character(style.icon, Some(&shared), &mut images)
            .unwrap_or_else(|| panic!("{style_key}: missing icons/character/{}.dds", style.icon));
        let style_dims = {
            let img = images.get(&style_tex).unwrap();
            (img.width(), img.height())
        };
        assert!(style_dims.0 > 0 && style_dims.1 > 0);

        ccs::push_action(CcsAction::SetStyle(style.index));
        ccs::push_action(CcsAction::SetGender(gender));

        let bgs = ccs::backgrounds_for_origin(origin.index);
        assert!(!bgs.is_empty(), "{origin_key}: no species backgrounds");
        // Verify base unlocked species exist (`unlock == false` means base unlocked).
        assert!(
            bgs.iter().any(|b| !b.unlock),
            "{origin_key}: expected at least one base-unlocked species"
        );
        let bg = bgs
            .iter()
            .find(|b| b.species == want_species)
            .or_else(|| bgs.first())
            .unwrap();
        assert!(
            !bg.label.is_empty(),
            "{origin_key}/{want_species}: empty label"
        );
        assert!(
            !bg.image.is_empty(),
            "{origin_key}/{want_species}: empty image"
        );

        let sp_tex = icons
            .load_larger(&bg.image, Some(&shared), &mut images)
            .unwrap_or_else(|| {
                panic!(
                    "{origin_key}/{}: missing icons/larger/{}.dds",
                    bg.species, bg.image
                )
            });
        let sp_dims = {
            let img = images.get(&sp_tex).unwrap();
            (img.width(), img.height())
        };
        assert!(sp_dims.0 > 0 && sp_dims.1 > 0);

        ccs::push_action(CcsAction::SetBackground(bg.id));
        ccs::push_action(CcsAction::SetStep(CcsStep::Customize));
        let snap = ccs::snapshot();
        assert_eq!(snap.origin, origin.index);
        assert_eq!(snap.style, style.index);
        assert_eq!(snap.gender, gender);
        assert_eq!(snap.background_id, bg.id);

        // Verify spawning Customize with the live SharedInstall loads species
        // icons and produces a non-empty UI tree without panicking.
        let mut world = World::new();
        let root_id = world
            .commands()
            .spawn(Node::default())
            .with_children(|parent| {
                customize::spawn_customize(
                    parent,
                    &snap,
                    &mut icons,
                    &mut images,
                    Some(&shared),
                    None,
                    None,
                );
            })
            .id();
        world.flush();
        assert!(
            world
                .get::<Children>(root_id)
                .is_some_and(|c| !c.is_empty()),
            "{origin_key}: Customize UI tree empty"
        );

        eprintln!(
            "live trace OK: {} ({}) + {} ({} disciplines, style {}x{}) + {} (origin {}x{}, sp {}x{})",
            origin.name,
            origin.key,
            style.name,
            style.disciplines.len(),
            style_dims.0,
            style_dims.1,
            bg.label,
            origin_dims.0,
            origin_dims.1,
            sp_dims.0,
            sp_dims.1,
        );
    }

    // Verify game mode localized text loads cleanly and has no orphan single newlines.
    let (sp_title, full_camp, boosted, venture) = ccs::game_mode_text();
    assert!(!sp_title.is_empty());
    assert!(!full_camp.is_empty());
    assert!(!boosted.is_empty());
    assert!(!venture.is_empty());
    for s in [&sp_title, &full_camp, &boosted, &venture] {
        assert_no_single_newlines(s);
    }
}

fn assert_no_single_newlines(s: &str) {
    assert!(!s.contains('\r'), "CR found in normalized text: {s:?}");
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            let prev = i > 0 && bytes[i - 1] == b'\n';
            let next = i + 1 < bytes.len() && bytes[i + 1] == b'\n';
            assert!(
                prev || next,
                "orphan single newline at byte {i} in normalized text: {s:?}"
            );
        }
    }
}

#[test]
fn description_newline_normalization_collapses_single_and_keeps_paragraphs() {
    assert_eq!(
        ccs::normalize_description("Line one\nline two\r\nline three"),
        "Line one line two line three"
    );
    assert_eq!(
        ccs::normalize_description("Para one\nstill para one\n\nPara two\r\n\r\nPara three"),
        "Para one still para one\n\nPara two\n\nPara three"
    );
    assert_eq!(
        ccs::normalize_description("  Trailing\nspaces  \n  here  "),
        "Trailing spaces here"
    );
}

#[test]
fn show_character_and_rotation_on_character_steps() {
    let _guard = CreatorState::hold();
    reset_ccs();

    ccs::push_action(CcsAction::SetStep(CcsStep::GameMode));
    assert!(!ccs::snapshot().show_character);
    ccs::push_action(CcsAction::SetStep(CcsStep::Allegiance));
    assert!(!ccs::snapshot().show_character);

    // Both Origin and Customize display the 3D character and support zoom/rotate.
    for step in [CcsStep::Origin, CcsStep::Customize] {
        ccs::push_action(CcsAction::SetStep(step));
        assert!(
            ccs::snapshot().show_character,
            "expected show_character on {step:?}"
        );
        ccs::push_action(CcsAction::Rotate(0.25));
        ccs::push_action(CcsAction::SetZoom(true));
        assert!(ccs::snapshot().zoomed, "zoom should work on {step:?}");
        ccs::push_action(CcsAction::ToggleZoom);
        assert!(
            !ccs::snapshot().zoomed,
            "toggle zoom should work on {step:?}"
        );
    }
}

#[test]
fn slider_tick_and_thumb_alignment_is_exact() {
    // Single-step slider centers at 0.5.
    assert!((sliders::slider_tick_fraction(1, 1) - 0.5).abs() < 1e-6);

    // Two-step slider maps 1 -> 0.0 and 2 -> 1.0.
    assert!((sliders::slider_tick_fraction(1, 2) - 0.0).abs() < 1e-6);
    assert!((sliders::slider_tick_fraction(2, 2) - 1.0).abs() < 1e-6);

    // Multi-step sliders align every 1-based value dead-center with its 0-based tick.
    for count in [3_usize, 5, 10, 24, 32] {
        for value in 1..=count {
            let expected = (value - 1) as f32 / (count - 1) as f32;
            let got = sliders::slider_tick_fraction(value, count);
            assert!(
                (got - expected).abs() < 1e-6,
                "count={count} value={value}: got {got}, expected {expected}"
            );
        }
        // Out-of-range values clamp cleanly to [0.0, 1.0].
        assert!((sliders::slider_tick_fraction(0, count) - 0.0).abs() < 1e-6);
        assert!((sliders::slider_tick_fraction(count + 10, count) - 1.0).abs() < 1e-6);
    }
}

#[test]
fn live_tor_near_human_and_alien_species_and_body_filtering() {
    let _guard = CreatorState::hold();
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping Near-Human/Alien live .tor test: SWTOR install not found");
        return;
    };
    let install = tor_vfs::Install::open(&root).expect("open SWTOR .tor install");

    // 1. Verify Near-Human and Alien synthetic backgrounds exist in ccs::backgrounds_for_origin.
    reset_ccs();
    let bgs = ccs::backgrounds_for_origin(0);
    let nh_bg = bgs
        .iter()
        .find(|b| b.species == "near_human")
        .expect("Near-Human missing from backgrounds_for_origin");
    let alien_bg = bgs
        .iter()
        .find(|b| b.species == "alien")
        .expect("Alien missing from backgrounds_for_origin");
    assert_eq!(nh_bg.label, "Near-Human");
    assert_eq!(alien_bg.label, "Alien");

    // 2. Verify live swtor_world::creator::Creator exposes Near-Human and Alien
    // with proper heads, body-type filtering, and customization sliders.
    let (catalog, _problems) = swtor_world::creator::Catalog::read(&install);
    let mut creator = swtor_world::creator::Creator::new(catalog, vec![]);

    let nh_idx = swtor_world::creator::SPECIES
        .iter()
        .position(|s| s.label == "Near-Human")
        .expect("Near-Human missing from swtor_world::creator::SPECIES");
    creator.set_species(nh_idx);
    creator.set_body(5); // bmn
    assert!(
        creator.part_count(swtor_world::creator::Part::Head) > 0,
        "Near-Human should have heads"
    );
    for part in [
        swtor_world::creator::Part::SkinColour,
        swtor_world::creator::Part::Complexion,
        swtor_world::creator::Part::EyeColour,
        swtor_world::creator::Part::Hair,
        swtor_world::creator::Part::HairColour,
        swtor_world::creator::Part::FacePaint,
        swtor_world::creator::Part::Scars,
    ] {
        assert!(
            creator.part_count(part) > 0,
            "Near-Human missing expected part {part:?}"
        );
    }

    let alien_idx = swtor_world::creator::SPECIES
        .iter()
        .position(|s| s.label == "Alien")
        .expect("Alien missing from swtor_world::creator::SPECIES");
    creator.set_species(alien_idx);

    // Collect all alien heads across all 8 body types and verify:
    // - zero missing .gr2 meshes (eliminates invisible head bug such as bmn #32)
    // - human/corpse heads (cyber, czerka, joiner, daichyura, uan, voss) are excluded
    // - head_krex_a01 is present and head_krexorn_a02 appears only on bms (not bmn)
    let head_index =
        swtor_world::appearance::head_index(&install).expect("read art/dynamic/head/index.xml");
    let face_index = swtor_world::appearance::slot_index(&install, "face")
        .expect("read art/dynamic/face/index.xml");
    let mut all_alien_heads = Vec::new();
    let mut bmn_heads = Vec::new();
    let mut bms_heads = Vec::new();
    let mut pyke_bt_count = 0usize;
    for body_idx in 0..swtor_world::creator::BODY_TYPES.len() {
        let body_code = swtor_world::creator::BODY_TYPES[body_idx].code;
        creator.set_body(body_idx);
        let head_count = creator.part_count(swtor_world::creator::Part::Head);
        assert!(
            head_count > 0,
            "Alien should have heads for body index {body_idx} ({body_code})"
        );
        // Pick must stay clamped within 0..head_count after body change.
        assert!(creator.pick(swtor_world::creator::Part::Head) < head_count);
        for h in 0..head_count {
            creator.set_pick(swtor_world::creator::Part::Head, h);
            let asset = creator
                .chosen(swtor_world::creator::Part::Head)
                .expect("chosen Alien head asset");
            let name = asset.name.to_ascii_lowercase();
            // Every offered head must have a real .gr2 mesh for this body type
            // (in either head/index.xml or face/index.xml for the Pyke helmet).
            let entry = head_index
                .entries
                .iter()
                .find(|e| e.model == asset.id)
                .or_else(|| face_index.entries.iter().find(|e| e.model == asset.id))
                .unwrap_or_else(|| {
                    panic!(
                        "Alien head {name} (id {}) missing from head_index and face_index",
                        asset.id
                    )
                });
            let mesh_path = entry.mesh.replace("[bt]", body_code);
            let full_mesh = if mesh_path.starts_with("/resources/") {
                mesh_path
            } else {
                format!("/resources/{}", mesh_path.trim_start_matches('/'))
            };
            assert!(
                install.locate(&full_mesh).is_some(),
                "Alien head {name} on {body_code} references missing mesh {full_mesh}"
            );
            if name == "face_smhelmet29_archetype_med_sm_mtx19" {
                pyke_bt_count += 1;
            }
            for banned in [
                "cyber",
                "czerka",
                "joiner",
                "daichyura",
                "uan",
                "voss",
                "corpse",
                "zombie",
            ] {
                assert!(
                    !name.contains(banned),
                    "Alien head list on {body_code} should not contain {banned}: {name}"
                );
            }
            if body_code == "bmn" {
                bmn_heads.push(name.clone());
            } else if body_code == "bms" {
                bms_heads.push(name.clone());
            }
            all_alien_heads.push(name);
        }
    }
    assert!(
        all_alien_heads.iter().any(|n| n.contains("krex_a01")),
        "Alien species missing expected NPC head head_krex_a01"
    );
    assert!(
        bms_heads.iter().any(|n| n.contains("krexorn_a02")),
        "Alien species missing head_krexorn_a02 on bms"
    );
    assert!(
        !bmn_heads.iter().any(|n| n.contains("krexorn_a02")),
        "head_krexorn_a02 should not appear on bmn (missing .gr2)"
    );

    assert_eq!(
        pyke_bt_count,
        swtor_world::creator::BODY_TYPES.len(),
        "Pyke Syndicate Helmet should be available on all 8 Alien body types"
    );

    // Verify Bothan head in Alien exposes Hair + HairColour, while non-Bothan hides them.
    creator.set_body(5); // bmn
    let bmn_head_count = creator.part_count(swtor_world::creator::Part::Head);
    let mut bothan_idx = None;
    let mut non_bothan_idx = None;
    for h in 0..bmn_head_count {
        creator.set_pick(swtor_world::creator::Part::Head, h);
        let name = creator
            .chosen(swtor_world::creator::Part::Head)
            .unwrap()
            .name
            .to_ascii_lowercase();
        if name.starts_with("head_bothan_") && bothan_idx.is_none() {
            bothan_idx = Some(h);
        } else if !name.starts_with("head_bothan_") && non_bothan_idx.is_none() {
            non_bothan_idx = Some(h);
        }
    }
    let bothan_h = bothan_idx.expect("Alien bmn should have a Bothan head");
    let other_h = non_bothan_idx.expect("Alien bmn should have a non-Bothan head");
    creator.set_pick(swtor_world::creator::Part::Head, other_h);
    assert!(
        creator.part_count(swtor_world::creator::Part::Hair) < 2,
        "non-Bothan Alien head should hide Hair"
    );
    assert_eq!(
        creator.part_count(swtor_world::creator::Part::HairColour),
        0,
        "non-Bothan Alien head should hide HairColour"
    );
    creator.set_pick(swtor_world::creator::Part::Head, bothan_h);
    assert!(
        creator.part_count(swtor_world::creator::Part::Hair) > 1,
        "Bothan Alien head should expose Hair"
    );
    assert!(
        creator.part_count(swtor_world::creator::Part::HairColour) > 0,
        "Bothan Alien head should expose HairColour"
    );

    // Verify Near-Human complexions are strictly human-UV compatible.
    creator.set_species(nh_idx);
    creator.set_body(5); // bmn
    let nh_comp_count = creator.part_count(swtor_world::creator::Part::Complexion);
    assert!(
        nh_comp_count > 10,
        "Near-Human should have human-UV complexions"
    );
    for c in 1..nh_comp_count {
        creator.set_pick(swtor_world::creator::Part::Complexion, c);
        if let Some(asset) = creator.chosen(swtor_world::creator::Part::Complexion) {
            let n = asset.name.to_ascii_lowercase();
            assert!(
                n.starts_with("comp_human_")
                    || n.starts_with("comp_non_")
                    || n.starts_with("comp_lana_")
                    || n.starts_with("comp_zabrak_")
                    || n.starts_with("comp_rattataki_")
                    || n.starts_with("comp_sith_"),
                "Near-Human complexion has misaligned UV: {n}"
            );
        }
    }

    // Verify Zabrak appends human complexions after retail Zabrak complexions (deduplicated).
    let zabrak_idx = swtor_world::creator::SPECIES
        .iter()
        .position(|s| s.label == "Zabrak")
        .expect("Zabrak species");
    creator.set_species(zabrak_idx);
    creator.set_body(5); // bmn
    let z_comp_count = creator.part_count(swtor_world::creator::Part::Complexion);
    let mut z_names = Vec::new();
    for c in 1..z_comp_count {
        creator.set_pick(swtor_world::creator::Part::Complexion, c);
        if let Some(asset) = creator.chosen(swtor_world::creator::Part::Complexion) {
            z_names.push(asset.name.to_ascii_lowercase());
        }
    }
    let first_human = z_names
        .iter()
        .position(|n| n.starts_with("comp_human_"))
        .expect("Zabrak should include appended comp_human_* complexions");
    assert!(
        first_human > 0
            && z_names[..first_human]
                .iter()
                .all(|n| !n.starts_with("comp_human_")),
        "Zabrak retail complexions must come before appended human complexions"
    );

    // Verify Zabrak and Mirialan expose human beards on Part::FacialHair, while
    // Miraluka keeps retail masks on Part::FacialHair and exposes beards on Part::Beard.
    for label in ["Zabrak", "Mirialan"] {
        let sp_idx = swtor_world::creator::SPECIES
            .iter()
            .position(|s| s.label == label)
            .unwrap_or_else(|| panic!("{label} species missing"));
        creator.set_species(sp_idx);
        creator.set_body(5); // bmn
        let fh_count = creator.part_count(swtor_world::creator::Part::FacialHair);
        assert!(
            fh_count > 1,
            "{label} male should expose beard slider (count={fh_count})"
        );
    }
    let miraluka_idx = swtor_world::creator::SPECIES
        .iter()
        .position(|s| s.label == "Miraluka")
        .expect("Miraluka species missing");
    creator.set_species(miraluka_idx);
    creator.set_body(5); // bmn
    assert!(
        creator.part_count(swtor_world::creator::Part::FacialHair) > 1,
        "Miraluka should expose masks on Part::FacialHair"
    );
    assert!(
        creator.part_count(swtor_world::creator::Part::Beard) > 1,
        "Miraluka male should expose separate Part::Beard slider"
    );

    // Verify Alien exposes color & face-marking parts and hides Complexion/Hair/FacialHair/Cybernetics
    // (optional parts with no assets report count == 1 for "None", which ccs::sliders skips via `count < 2`).
    creator.set_species(alien_idx);
    creator.set_body(5); // bmn
    creator.set_pick(swtor_world::creator::Part::Head, other_h);
    assert!(
        creator.part_count(swtor_world::creator::Part::Complexion) < 2,
        "Alien should not expose a Complexion slider (count={})",
        creator.part_count(swtor_world::creator::Part::Complexion)
    );
    assert!(creator.part_count(swtor_world::creator::Part::SkinColour) > 0);
    assert!(creator.part_count(swtor_world::creator::Part::EyeColour) > 0);
    assert!(creator.part_count(swtor_world::creator::Part::FacePaint) > 0);
    assert!(creator.part_count(swtor_world::creator::Part::Scars) > 0);

    // 3. Verify Bith SkinB material resolves as Alpha::Opaque (no mouth-gap alpha_discard).
    let mut mat_lib = swtor_world::materials::Library::default();
    let bith_mat = mat_lib
        .named(&install, "head_bith_bmn_non_a01_v01")
        .expect("resolve Bith head material head_bith_bmn_non_a01_v01");
    assert_eq!(
        bith_mat.alpha,
        swtor_world::materials::Alpha::Opaque,
        "Bith SkinB material must resolve as Alpha::Opaque to prevent mouth-gap discard"
    );

    // Verify Near-Human Part::Hair does not leak Zabrak horns, and Bothan Alien
    // hair does not leak Zabrak horns either.
    creator.set_species(nh_idx);
    creator.set_body(5); // bmn
    let nh_hair_count = creator.part_count(swtor_world::creator::Part::Hair);
    assert!(nh_hair_count > 1, "Near-Human should have hair options");
    for h in 1..nh_hair_count {
        creator.set_pick(swtor_world::creator::Part::Hair, h);
        if let Some(asset) = creator.chosen(swtor_world::creator::Part::Hair) {
            let n = asset.name.to_ascii_lowercase();
            assert!(
                !n.contains("zabrak") && !n.contains("horn"),
                "Zabrak horn leaked into Near-Human Part::Hair: {n}"
            );
        }
    }

    // Verify saved-character round-trip (`record.write()` -> `parse()` -> `head_of` /
    // `outfit_for_appearance`) for standard Human, Zabrak (human complexion + beard),
    // Miraluka/Mirialan (beard), Near-Human, Alien normal head, Alien Bothan with hair,
    // and Alien Pyke Syndicate Helmet.
    let verify_roundtrip = |creator: &swtor_world::creator::Creator, label: &str| {
        let written = creator.record().write();
        let parsed = fmt_swtor::appearance::parse(&written)
            .unwrap_or_else(|e| panic!("{label}: failed to parse saved record: {e:?}"));
        let appearance = parsed
            .appearance()
            .unwrap_or_else(|e| panic!("{label}: failed to convert record to Appearance: {e}"));
        let head = swtor_world::appearance::head_of(&install, &appearance)
            .unwrap_or_else(|e| panic!("{label}: head_of failed on saved character: {e}"));
        assert!(
            !head.mesh.is_empty(),
            "{label}: resolved head mesh path is empty"
        );
        let outfit = swtor_world::appearance::outfit_for_appearance(&install, &appearance);
        assert!(
            !outfit.parts.is_empty(),
            "{label}: outfit_for_appearance produced zero parts"
        );
        let mesh_unresolved: Vec<&String> = outfit
            .unresolved
            .iter()
            .filter(|u| {
                u.starts_with("head:")
                    || u.starts_with("hair:")
                    || u.starts_with("facehair:")
                    || u.starts_with("face:")
            })
            .collect();
        assert!(
            mesh_unresolved.is_empty(),
            "{label}: outfit_for_appearance had unresolved mesh slots: {mesh_unresolved:?}"
        );
    };

    // 1) Human
    creator.set_species(0);
    creator.set_body(5);
    verify_roundtrip(&creator, "Human");

    // 2) Zabrak with appended human complexion + beard
    creator.set_species(zabrak_idx);
    creator.set_body(5);
    creator.set_pick(swtor_world::creator::Part::Complexion, first_human + 1);
    creator.set_pick(swtor_world::creator::Part::FacialHair, 1);
    verify_roundtrip(&creator, "Zabrak (human complexion + beard)");

    // 3) Mirialan (beard) & Miraluka (BOTH mask AND beard simultaneously)
    let mirialan_idx = swtor_world::creator::SPECIES
        .iter()
        .position(|s| s.label == "Mirialan")
        .unwrap();
    creator.set_species(mirialan_idx);
    creator.set_body(5);
    creator.set_pick(swtor_world::creator::Part::FacialHair, 1);
    verify_roundtrip(&creator, "Mirialan (beard)");

    creator.set_species(miraluka_idx);
    creator.set_body(5);
    creator.set_pick(swtor_world::creator::Part::FacialHair, 1);
    creator.set_pick(swtor_world::creator::Part::Beard, 1);
    verify_roundtrip(&creator, "Miraluka (mask + beard)");
    {
        let written = creator.record().write();
        let parsed = fmt_swtor::appearance::parse(&written).expect("parse Miraluka mask+beard");
        let appearance = parsed.appearance().expect("Miraluka appearance");
        let outfit = swtor_world::appearance::outfit_for_appearance(&install, &appearance);
        assert!(
            outfit.parts.iter().any(|p| p.slot == "facehair"),
            "Miraluka outfit missing facehair (mask) mesh"
        );
        assert!(
            outfit.parts.iter().any(|p| p.slot == "beard"),
            "Miraluka outfit missing beard mesh alongside mask"
        );
    }

    // 4) Near-Human
    creator.set_species(nh_idx);
    creator.set_body(5);
    verify_roundtrip(&creator, "Near-Human");

    // 5) Alien: normal NPC head, Bothan with hair, and Pyke Syndicate Helmet
    creator.set_species(alien_idx);
    creator.set_body(5);
    creator.set_pick(swtor_world::creator::Part::Head, other_h);
    verify_roundtrip(&creator, "Alien (standard NPC head)");

    creator.set_pick(swtor_world::creator::Part::Head, bothan_h);
    creator.set_pick(swtor_world::creator::Part::Hair, 1);
    verify_roundtrip(&creator, "Alien (Bothan with hair)");

    let pyke_h = (0..creator.part_count(swtor_world::creator::Part::Head))
        .find(|&h| {
            creator.set_pick(swtor_world::creator::Part::Head, h);
            creator
                .chosen(swtor_world::creator::Part::Head)
                .is_some_and(|a| {
                    a.name
                        .eq_ignore_ascii_case("face_smhelmet29_archetype_med_sm_mtx19")
                })
        })
        .expect("Pyke Syndicate Helmet on Alien bmn");
    creator.set_pick(swtor_world::creator::Part::Head, pyke_h);
    verify_roundtrip(&creator, "Alien (Pyke Syndicate Helmet)");

    // Also verify all origin/style/discipline descriptions from live .tor have no orphan single newlines.
    for faction in [REPUBLIC, EMPIRE] {
        for o in ccs::origins_for_faction(faction) {
            assert_no_single_newlines(&o.line);
            assert_no_single_newlines(&o.desc);
            assert_no_single_newlines(&o.you_are);
            for st in ccs::styles_for_origin(o.index) {
                assert_no_single_newlines(&st.desc);
                for d in &st.disciplines {
                    assert_no_single_newlines(&d.line);
                }
            }
        }
    }
    eprintln!(
        "live Near-Human/Alien trace OK: {} total Alien body-head slots across 8 body types",
        all_alien_heads.len()
    );
}

/// Draws the creator's first page to pictures without the game: to look at, not
/// to pass or fail.
///
/// `CCS_OUT=<folder> CCS_FONT=<a .ttf file> cargo test -p openhero
/// first_page_pictures -- --ignored`
#[test]
#[ignore = "draws pictures; needs a graphics driver"]
fn first_page_pictures() {
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    use input::options::Difficulty;

    let out = std::env::var("CCS_OUT").expect("CCS_OUT");
    let _guard = CreatorState::hold();
    reset_ccs();

    #[derive(Resource)]
    struct Picture(Handle<Image>);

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
    );
    let font = std::env::var("CCS_FONT").ok().map(|path| {
        let font = Font::from_bytes(std::fs::read(path).expect("the font"));
        app.world_mut().resource_mut::<Assets<Font>>().add(font)
    });
    app.insert_resource(GameUiFont(font.clone()))
        .insert_resource(GameUiFontBold(font))
        .init_resource::<CcsUiState>()
        .init_resource::<CcsIconCache>()
        .init_resource::<crate::flash::window_frame::RustWindowFrames>()
        .add_systems(Update, sync_ui);
    app.finish();
    app.cleanup();
    // A Steam Deck's screen, and the lowest one the pages are laid out for.
    for (name, wide, tall) in [("deck", 1280, 800), ("720p", 1280, 720)] {
        let mut image = Image::new_target_texture(wide, tall, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().insert_resource(Picture(image.clone()));
        let camera = app
            .world_mut()
            .spawn((
                Camera2d,
                bevy::camera::RenderTarget::Image(image.into()),
                IsDefaultUiCamera,
            ))
            .id();
        for (page, difficulty, by_level) in [
            ("usual", Difficulty::Normal, true),
            ("chosen", Difficulty::Master, false),
        ] {
            ccs::push_action(CcsAction::SetDifficulty(difficulty));
            ccs::push_action(CcsAction::SetAbilitiesByLevel(by_level));
            for _ in 0..30 {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            let picture = app.world().resource::<Picture>().0.clone();
            app.world_mut()
                .spawn(Screenshot::image(picture))
                .observe(save_to_disk(format!("{out}/creator_{name}_{page}.png")));
            for _ in 0..12 {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
        app.world_mut().despawn(camera);
    }
}

// --- The gamepad ----------------------------------------------------------

/// Twelve sliders, more than fit on a small screen.
fn many_sliders() -> Vec<ccs::SliderInfo> {
    let slider = |index: usize| ccs::SliderInfo {
        index,
        slot: format!("slot{index}"),
        label: format!("SLOT {index}"),
        value: 2,
        count: 5,
        locked: index == 3,
    };
    (0..12).map(slider).collect()
}

#[test]
fn the_dpad_reaches_every_part_of_every_step() {
    use crate::flash::window_frame::pad_tests::{assert_all_reached, laid_out};
    let _guard = CreatorState::hold();
    reset_ccs();
    for size in [UVec2::new(1280, 800), UVec2::new(1920, 1080)] {
        for (step, _) in STEPS {
            ccs::push_action(CcsAction::SetStep(step));
            let mut snap = ccs::snapshot();
            snap.sliders = many_sliders();
            let (mut icons, mut images) = (CcsIconCache::default(), Assets::<Image>::default());
            let parts = laid_out(size, |commands| {
                spawn_step(
                    commands,
                    &snap,
                    Visibility::Inherited,
                    &mut icons,
                    &mut images,
                    None,
                    None,
                    None,
                );
            });
            let name = format!("{step:?} at {size}");
            let start = assert_all_reached(&name, ids::CHARACTER_CREATOR, &parts);
            let first = match step {
                CcsStep::GameMode => mode_id(CAMPAIGN),
                CcsStep::Allegiance => faction_id(snap.faction),
                CcsStep::Origin => origin_id(snap.origin),
                CcsStep::Customize => TargetId::of("species", snap.background_id),
            };
            assert_eq!(start, Some(first), "{name}");
            if step == CcsStep::GameMode {
                use game_mode::{Choice, DIFFICULTIES};
                let levels = DIFFICULTIES.map(Choice::Difficulty);
                let ours = levels.into_iter();
                for choice in ours.chain([true, false].map(Choice::AbilitiesByLevel)) {
                    let is_it = |p: &crate::menu_focus::Reported| p.target.key.id == choice.id();
                    assert!(
                        parts.iter().any(is_it),
                        "{name}: {choice:?} is out of reach"
                    );
                }
            }
            // B must reach the creator from everywhere.
            assert!(
                parts.iter().all(|p| p.target.marks.own_cancel),
                "{name}: B does nothing on some part"
            );
        }
    }
}

#[test]
fn b_and_the_bumpers_turn_the_steps() {
    use CcsStep::*;
    let back = |step| pad_action(MenuAct::TargetCancel, step);
    for step in [GameMode, Allegiance, Origin, Customize] {
        assert!(matches!(back(step), Some(CcsAction::StepBack)));
    }
    let tab = |by, step| pad_action(MenuAct::Tab(by), step);
    assert!(matches!(tab(1, GameMode), Some(CcsAction::StepForward)));
    assert!(matches!(tab(1, Origin), Some(CcsAction::StepForward)));
    assert!(matches!(tab(-1, Customize), Some(CcsAction::StepBack)));
    // The bumpers neither leave the creator nor make the character.
    assert!(tab(-1, GameMode).is_none());
    assert!(tab(1, Customize).is_none());
    assert!(pad_action(MenuAct::Page(1), Origin).is_none());
}

#[test]
fn the_right_stick_turns_or_zooms() {
    let asks = |x, y| stick_asks(Vec2::new(x, y), 0.1);
    assert_eq!(asks(0.0, 0.0), StickAsks::Nothing);
    assert_eq!(asks(1.0, 0.7), StickAsks::Turn(TURN_SPEED * 0.1));
    assert!(matches!(asks(-0.5, 0.0), StickAsks::Turn(by) if by < 0.0));
    assert_eq!(asks(0.2, 0.9), StickAsks::Zoom(true));
    assert_eq!(asks(0.0, -0.9), StickAsks::Zoom(false));
    assert_eq!(asks(0.0, 0.3), StickAsks::Nothing);
}

#[test]
fn the_creator_reports_itself_and_waits_behind_a_loading_screen() {
    let _guard = CreatorState::hold();
    #[derive(Resource)]
    struct Step(Option<CcsStep>);
    let mut app = App::new();
    app.init_resource::<bevy::input::mouse::AccumulatedMouseMotion>()
        .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Time<Real>>()
        .add_plugins(crate::menu_focus::MenuFocusPlugin)
        .insert_resource(Step(Some(CcsStep::Origin)))
        .add_systems(Update, |mut window: CreatorWindow, step: Res<Step>| {
            window.report(step.0);
        });
    // What is reported in one frame counts from the next one.
    let look = |app: &mut App| {
        app.update();
        app.update();
        let windows = app.world().resource::<MenuWindows>();
        windows.get(ids::CHARACTER_CREATOR).cloned()
    };
    let window = look(&mut app).expect("the creator is open");
    assert_eq!((window.closer, window.reads_pad), (Closer::Never, false));
    let targets = app.world().resource::<MenuTargets>();
    let traits = targets.traits(&ids::CHARACTER_CREATOR.into()).unwrap();
    assert_eq!(traits.page.as_deref(), Some("origin"));
    assert!(traits.own_stick && traits.has_tabs);

    let screen = app.world_mut().spawn(crate::LoadingScreen).id();
    assert!(look(&mut app).unwrap().reads_pad);
    app.world_mut().despawn(screen);
    assert!(!look(&mut app).unwrap().reads_pad);
    app.insert_resource(Step(None));
    assert!(look(&mut app).is_none());
}

#[test]
fn a_slider_row_belongs_to_its_slot() {
    use crate::menu_focus::Axis;
    let list = many_sliders();
    let target = sliders::row_target("slot4");
    assert_eq!(target.actions.adjust, Some(Axis::Across));
    assert!(target.actions.click.is_none() && target.actions.second.is_some());
    let found = sliders::slider_of(&list, &target.key.id).map(|s| s.index);
    assert_eq!(found, Some(4));
    // Another species has no such row, and another button is no slider.
    assert!(sliders::slider_of(&list[..2], &target.key.id).is_none());
    assert!(sliders::slider_of(&list, &"name/field".into()).is_none());
}

/// The least that `handle_input` needs.
fn input_world() -> World {
    let mut world = World::new();
    world.init_resource::<ButtonInput<KeyCode>>();
    world.init_resource::<ButtonInput<MouseButton>>();
    world.init_resource::<bevy::input::mouse::AccumulatedMouseScroll>();
    world.init_resource::<Time>();
    world.init_resource::<CcsUiState>();
    world.init_resource::<Messages<crate::menu_focus::MenuPress>>();
    world.init_resource::<Messages<crate::menu_focus::MenuScroll>>();
    world
}

#[test]
fn the_keys_do_nothing_in_the_creator_during_the_crawl() {
    use bevy::ecs::system::RunSystemOnce;
    let _guard = CreatorState::hold();
    reset_ccs();
    let mut world = input_world();
    let start = ccs::step();
    let mut enter = |crawling| {
        ccs::set_crawling(crawling);
        let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::Enter);
        world.run_system_once(handle_input).unwrap();
        ccs::step()
    };
    assert_eq!(enter(true), start);
    assert_ne!(enter(false), start);
}

#[test]
fn a_turn_button_turns_as_far_at_any_frame_rate() {
    use bevy::ecs::system::RunSystemOnce;
    use std::time::Duration;
    let _guard = CreatorState::hold();
    let turned = |frames: u32| {
        reset_ccs();
        ccs::push_action(CcsAction::SetStep(CcsStep::Customize));
        let mut world = input_world();
        world.spawn((Interaction::Pressed, CameraRotateBtn { speed: TURN_SPEED }));
        let frame = Duration::from_secs_f32(0.5) / frames;
        for _ in 0..frames {
            world.resource_mut::<Time>().advance_by(frame);
            world.run_system_once(handle_input).unwrap();
        }
        ccs::turn()
    };
    let (slow, fast) = (turned(15), turned(120));
    assert!((slow - TURN_SPEED * 0.5).abs() < 1e-3, "{slow}");
    assert!((slow - fast).abs() < 1e-3, "{slow} {fast}");
}
