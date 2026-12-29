use super::*;
use crate::style::{WHEEL_SIZE, wheel_rgba};

#[test]
fn seconds_show_one_decimal() {
    assert_eq!(seconds(0), "0.0");
    assert_eq!(seconds(1_500), "1.5");
    assert_eq!(seconds(60), "0.1");
}

#[test]
fn a_point_maps_to_the_nearest_wedge() {
    assert_eq!(wheel_reply([100.0, -100.0], 6), Some(0));
    assert_eq!(wheel_reply([100.0, 0.0], 6), Some(1));
    assert_eq!(wheel_reply([100.0, 100.0], 6), Some(2));
    assert_eq!(wheel_reply([-100.0, -100.0], 6), Some(3));
    assert_eq!(wheel_reply([-100.0, 0.0], 6), Some(4));
    assert_eq!(wheel_reply([-100.0, 100.0], 6), Some(5));
    assert_eq!(wheel_reply([0.0, 0.0], 6), None);
    assert_eq!(wheel_reply([-100.0, 0.0], 3), None);
}

#[test]
fn the_hud_scales_with_the_window() {
    assert_eq!(hud_scale(1280.0, 720.0), 1.0);
    assert_eq!(hud_scale(1920.0, 1080.0), 1.5);
    assert_eq!(hud_scale(3840.0, 2160.0), 3.0);
    assert_eq!(hud_scale(1280.0, 800.0), 1.0);
    assert_eq!(hud_scale(640.0, 360.0), 0.5);
}

#[test]
fn the_display_scale_leaves_the_windows_their_room() {
    // A Steam Deck reports 25/12 or 27/12 for its small screen.
    assert_eq!(display_scale(25.0 / 12.0, 1280.0, 800.0), 1.0);
    assert_eq!(display_scale(2.25, 1280.0, 800.0), 1.0);
    // Screens with the room keep the scale the player chose.
    assert_eq!(display_scale(1.5, 1920.0, 1080.0), 1.5);
    assert_eq!(display_scale(2.0, 3840.0, 2160.0), 2.0);
    assert_eq!(display_scale(1.0, 1920.0, 1080.0), 1.0);
    // A small window is never scaled down below its real pixels.
    assert_eq!(display_scale(1.0, 800.0, 600.0), 1.0);
}

#[test]
fn a_profile_offset_scales_to_the_layout() {
    // 1920 by 1080 in the profile is 1280 by 720 on the HUD's own grid.
    assert!((profile_scale() - 2.0 / 3.0).abs() < 1e-6);
}

#[test]
fn the_player_frame_lands_where_the_profile_says() {
    let element = swtor_world::ui::Element {
        name: "PlayerPortrait".to_string(),
        alignment: 8,
        x: -245.0,
        y: -41.0,
        width: 0.0,
        height: 0.0,
        scale: 1.0,
        alpha: 100.0,
        enabled: true,
        numbers: Vec::new(),
    };
    // 342 profile pixels wide, so 228 on the layout's grid.
    let (left, bottom) = placed(&element, 228.0);
    // The anchor point is 715 across and 1039 down at 1920 by 1080; the
    // frame is centred on it and stands on the bottom edge.
    assert!((left - 362.667).abs() < 0.01, "{left}");
    assert!((bottom - 27.333).abs() < 0.01, "{bottom}");
}

#[test]
fn bars_clamp() {
    assert_eq!(fill(-1.0), 0.0);
    assert_eq!(fill(0.5), 50.0);
    assert_eq!(fill(2.0), 100.0);
}

#[test]
fn distance_is_metres() {
    assert_eq!(distance([0, 0, 0], [300, 400, 0]), 5.0);
    assert_eq!(distance([0, 0, 0], [0, 0, 0]), 0.0);
}

#[test]
fn the_wheel_has_gold_wedges_a_blue_hub_and_clear_corners() {
    let sample = |six: bool, x: usize, y: usize| {
        let data = wheel_rgba(six);
        let i = (y * WHEEL_SIZE as usize + x) * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    let gold = sample(false, 218, 128);
    assert!(gold[0] > 150 && gold[1] > 100 && gold[2] < 120, "{gold:?}");
    let hub = sample(false, 128, 128);
    assert!(hub[2] > hub[0], "{hub:?}");
    let crescent = sample(false, 30, 128);
    assert_eq!(crescent[3], 70, "{crescent:?}");
    assert_eq!(sample(false, 2, 2)[3], 0);
    // The far side is blue on a three-choice wheel, gold on a six.
    let far_short = sample(false, 38, 128);
    let far_six = sample(true, 38, 128);
    assert_eq!(far_short[3], 70, "{far_short:?}");
    assert!(far_six[0] > 150 && far_six[3] == 255, "{far_six:?}");
}

#[test]
fn a_slot_reads_key_name_cost_and_time() {
    let slot = Slot {
        key: "1".into(),
        name: "strike".into(),
        cost: 3,
        cooldown: Some((1_500, 15_000)),
        state: SlotState::Cooling,
        suggested: false,
    };
    assert_eq!(seconds(slot.cooldown.unwrap().0), "1.5");
    assert_eq!(slot.cost, 3);
}
