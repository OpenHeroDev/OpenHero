//! Counts what the HUD's movies hold, to find lists that keep growing.

use std::sync::Mutex;
use std::time::Instant;

use ruffle_core::Player;
use ruffle_core::display_object::{
    DisplayObject, TDisplayObject as _, TDisplayObjectContainer as _,
};

/// Every 15 seconds with `OPENHERO_RENDER_STATS=1`: how many display objects
/// the HUD holds, and which containers have the most children. The HUD's step
/// visits all of them, so its time follows this number.
pub(crate) fn log(player: &mut Player) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !std::env::var("OPENHERO_RENDER_STATS").is_ok_and(|v| v == "1") {
        return;
    }
    let Ok(mut last) = LAST.lock() else { return };
    if last.is_some_and(|t| t.elapsed().as_secs() < 15) {
        return;
    }
    *last = Some(Instant::now());
    fn walk(
        object: DisplayObject<'_>,
        total: &mut usize,
        counts: &mut Vec<(usize, String)>,
    ) -> usize {
        *total += 1;
        let mut below = 1;
        if let Some(container) = object.as_container() {
            let children = container.num_children();
            for child in container.iter_render_list() {
                below += walk(child, total, counts);
            }
            if children >= 25 || below >= 400 {
                counts.push((
                    below,
                    format!("{} ({children} children, {below} in all)", object.path()),
                ));
            }
        }
        below
    }
    player.mutate_with_update_context(|context| {
        let (mut total, mut counts) = (0, Vec::new());
        for level in context.stage.iter_render_list() {
            walk(level, &mut total, &mut counts);
        }
        counts.sort_by_key(|(below, _)| std::cmp::Reverse(*below));
        let list: Vec<String> = counts.into_iter().take(14).map(|(_, text)| text).collect();
        eprintln!("hud objects: {total}; {}", list.join("; "));
    });
}
