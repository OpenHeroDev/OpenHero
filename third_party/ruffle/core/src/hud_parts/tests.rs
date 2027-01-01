use super::*;
use crate::swtor_test_movie::{Code, area, at, call, deck_with, object, push, real, set, text};
use swf::avm1::types::Action;

#[test]
fn the_parts_of_the_hud_are_found_by_their_names() {
    let manager = "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager";
    let frame = format!("{manager}.m_layoutFrames.0");
    let mut script: Code = Vec::new();
    // A quickbar, which SWTOR keeps with the parts of the HUD.
    script.extend(call(
        "_root",
        "createEmptyMovieClip",
        &[text("bar"), real(50.0)],
    ));
    script.extend(area("bar", 40.0, 40.0));
    script.extend(set(
        manager,
        "m_layoutFrames",
        [
            push(swf::avm1::types::Value::Int(0)),
            vec![Action::InitArray],
        ]
        .concat(),
    ));
    script.extend(set(&format!("{manager}.m_layoutFrames"), "0", object()));
    script.extend(set(&frame, "m_bucketName", text("QuickBar1")));
    script.extend(set(&frame, "m_window", object()));
    script.extend(set(&format!("{frame}.m_window"), "m_movieClip", at("bar")));
    let player = deck_with(script);
    let shown = || {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(shown_hud_parts)
    };
    assert_eq!(shown(), ["QuickBar1"]);
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| hide_hud_parts(context, &["QuickBar1".to_string()]));
    assert!(shown().is_empty());
}
