//! The queue of interface sounds asked for by name.
//!
//! Any crate can ask for an interface sound by its Wwise event name with
//! [`request`]. The OpenHero program takes the queue each frame and plays
//! the sounds (`openhero::ui_sound`).

use std::sync::Mutex;
use std::time::Instant;

static INBOX: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// The most requests the queue holds while nothing takes them.
const MOST_QUEUED: usize = 64;

/// Asks for an interface sound by its Wwise event name, such as
/// `play_gui_interface_buttonclick`. A stop event's name works too. A blank
/// name is ignored.
pub fn request(event: &str) {
    let event = event.trim();
    if event.is_empty() {
        return;
    }
    if let Ok(mut inbox) = INBOX.lock()
        && inbox.len() < MOST_QUEUED
    {
        inbox.push((event.to_string(), Instant::now()));
    }
}

/// Takes every queued request, oldest first, with when it was made.
pub fn take() -> Vec<(String, Instant)> {
    INBOX
        .lock()
        .map(|mut inbox| std::mem::take(&mut *inbox))
        .unwrap_or_default()
}

/// Drops the queued requests `keep` refuses.
pub fn retain(keep: impl Fn(&Instant) -> bool) {
    if let Ok(mut inbox) = INBOX.lock() {
        inbox.retain(|(_, at)| keep(at));
    }
}
