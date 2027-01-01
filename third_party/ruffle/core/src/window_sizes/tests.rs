//! The sizes of windows, tried on a movie with SWTOR's classes and names on a
//! screen of 1280 by 800.

use super::*;
use crate::config::ScaleformConfig;
use crate::external::set_avm1_path;
use crate::player::Player;
use crate::swtor_test_movie::deck_with;
use std::sync::{Arc, Mutex};

/// The mission log is open, as large as SWTOR draws it on a Steam Deck.
fn deck() -> Arc<Mutex<Player>> {
    let player = deck_with(Vec::new());
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(lay_out_again);
    player
}

fn want(player: &Mutex<Player>, all: Option<u32>, own: &[(&str, u32)]) {
    let mut player = player.lock().unwrap();
    let window_sizes = WindowSizes {
        all,
        own: own.iter().map(|(w, n)| (w.to_string(), *n)).collect(),
    };
    player.set_scaleform_config(ScaleformConfig {
        window_sizes,
        ..Default::default()
    });
    player.mutate_with_update_context(lay_out_again);
}

fn open(player: &Mutex<Player>) -> Vec<SizedWindow> {
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(sized_windows)
}

/// The size, the usual size and the most of the only window, in percent.
fn percents(player: &Mutex<Player>) -> [f64; 3] {
    let open = open(player);
    assert_eq!(open.len(), 1, "{open:?}");
    let w = &open[0];
    [w.now, w.usual, w.most].map(|n| (n * 1000.0).round() / 10.0)
}

fn show(player: &Mutex<Player>, window: &str, on: bool) {
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            let on = crate::external::Value::Bool(on);
            assert!(set_avm1_path(
                context,
                &format!("_root.{window}"),
                "_visible",
                on
            ));
        });
}

#[test]
fn a_window_has_the_size_the_player_wants_and_never_a_larger_one_than_the_screen() {
    let player = deck();
    // 800 pixels are 81.2% of the log's 985 units.
    assert_eq!(percents(&player), [80.0, 80.0, 81.2]);
    want(&player, None, &[("LogWindow", 60)]);
    assert_eq!(percents(&player), [60.0, 80.0, 81.2]);
    want(&player, None, &[("LogWindow", 130)]);
    assert_eq!(percents(&player), [81.2, 80.0, 81.2]);
    want(&player, Some(100), &[]);
    assert_eq!(percents(&player), [81.2, 81.2, 81.2]);
    want(&player, Some(70), &[("LogWindow", 55), ("ShipWindow", 90)]);
    assert_eq!(percents(&player), [55.0, 70.0, 81.2]);
    want(&player, Some(70), &[]);
    assert_eq!(percents(&player), [70.0, 70.0, 81.2]);
    // Without a wish it is as SWTOR and the small screen have it.
    want(&player, None, &[]);
    assert_eq!(percents(&player), [80.0, 80.0, 81.2]);
}

#[test]
fn the_bar_finds_the_close_button() {
    let player = deck();
    want(&player, None, &[("LogWindow", 50)]);
    let open = open(&player);
    let [left, top, right, bottom] = open[0].close.map(f64::round);
    // 30 units wide and high, 45 from the right edge of 1387 and 6 from the top.
    assert_eq!((left, right), (100.0 + 671.0, 100.0 + 686.0));
    assert_eq!((top, bottom), (60.0 + 3.0, 60.0 + 18.0));
}

#[test]
fn only_windows_the_player_can_size_and_see_have_a_bar() {
    let player = deck();
    let names = |player: &Mutex<Player>| -> Vec<String> {
        open(player).into_iter().map(|w| w.name).collect()
    };
    assert_eq!(names(&player), ["LogWindow"]);
    // The ship window is in front of the log, but not over its close button.
    show(&player, "ship", true);
    assert_eq!(names(&player), ["LogWindow", "ShipWindow"]);
    // Large enough it is, and the log's bar would lie on it.
    want(&player, None, &[("LogWindow", 50), ("ShipWindow", 160)]);
    assert_eq!(names(&player), ["ShipWindow"]);
    show(&player, "ship", false);
    assert_eq!(names(&player), ["LogWindow"]);
    // SWTOR's own Preferences window sizes itself.
    show(&player, "options", true);
    assert!(!names(&player).contains(&"PreferencesWindow".to_string()));
}

#[test]
fn a_window_that_grows_over_the_edge_comes_back_once() {
    let player = deck();
    let move_to = |x: f64| {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(|context| {
                let x = crate::external::Value::Number(x);
                assert!(set_avm1_path(context, "_root.log", "_x", x));
            });
    };
    // The player had put it to the right, where it fitted while it was small.
    want(&player, None, &[("LogWindow", 50)]);
    move_to(560.0);
    assert!(open(&player)[0].close[2] < 1280.0);
    want(&player, None, &[("LogWindow", 80)]);
    assert!(open(&player)[0].close[2] > 1280.0);
    assert!(open(&player)[0].close[2] < 1280.0);
    // Where the player puts it afterwards is theirs to choose.
    move_to(500.0);
    open(&player);
    assert!(open(&player)[0].close[2] > 1280.0);
}

/// The clips around a window can scale it too, which nobody can know before it
/// is on the screen.
#[test]
fn a_window_that_came_out_at_another_size_is_laid_out_again() {
    let player = deck();
    want(&player, None, &[("LogWindow", 60)]);
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            for side in ["_xscale", "_yscale"] {
                let smaller = crate::external::Value::Number(80.0);
                assert!(set_avm1_path(context, "_root.log.window", side, smaller));
            }
        });
    assert!((open(&player)[0].now - 0.48).abs() < 1e-3);
    assert!((open(&player)[0].now - 0.6).abs() < 1e-3);
    // It stays so when SWTOR lays it out by itself.
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(lay_out_again);
    assert!((open(&player)[0].now - 0.6).abs() < 1e-3);
}

#[test]
fn a_windows_own_size_counts_before_that_of_all() {
    let mut sizes = WindowSizes::default();
    assert_eq!(sizes.wanted("LogWindow"), None);
    sizes.all = Some(90);
    sizes.own.insert("LogWindow".into(), 120);
    assert_eq!(sizes.wanted("LogWindow"), Some(1.2));
    assert_eq!(sizes.wanted("ShipWindow"), Some(0.9));
}

#[test]
fn a_window_never_gets_larger_than_the_screen() {
    let deck = (1280.0, 800.0);
    let unit = guessed_unit(deck);
    assert!((unit - 2.0 / 3.0).abs() < 1e-9);
    // The mission log at SWTOR's own size on a Steam Deck.
    let log = (1387.0 * unit, 985.0 * unit);
    let scale = |wanted: f64| scale_for(Some(wanted), unit, log, deck).unwrap();
    for wanted in [0.5, 0.7, 0.8] {
        assert!((scale(wanted) * unit - wanted).abs() < 1e-9);
    }
    for wanted in [0.9, 1.0, 2.0] {
        assert!((log.1 * scale(wanted) - deck.1).abs() < 1e-9, "{wanted}");
    }
    // Without a wish SWTOR's own size stays, unless the screen is too small.
    assert_eq!(scale_for(None, unit, log, deck), None);
    assert_eq!(scale_for(None, 1.0, (900.0, 1000.0), deck), Some(0.8));
    // Nothing is known of a window that has not loaded.
    assert_eq!(scale_for(Some(1.0), unit, (0.0, 0.0), deck), None);
}
