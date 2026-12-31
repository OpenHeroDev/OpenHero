//! Errors of the sound output in the log.
//!
//! A sound output that is in trouble can report the same error many times a
//! second. The log takes one of them each minute.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use bevy::log::tracing::{Event, Subscriber};
use bevy::log::tracing_subscriber::layer::{Context, Layer};
use bevy::log::{BoxedLayer, tracing_subscriber};
use bevy::prelude::App;

/// Where the audio library reports the errors of its stream.
const STREAM_ERRORS: &str = "rodio::stream";
/// How long the log stays quiet after such an error, in milliseconds.
const QUIET_MS: u64 = 60_000;

struct FewStreamErrors {
    started: Instant,
    /// When the next error may be written, in milliseconds after `started`.
    next: AtomicU64,
}

impl FewStreamErrors {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            next: AtomicU64::new(0),
        }
    }

    /// Whether an error at `now` goes into the log.
    fn takes(&self, now: u64) -> bool {
        self.next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                (now >= next).then_some(now + QUIET_MS)
            })
            .is_ok()
    }
}

impl<S: Subscriber> Layer<S> for FewStreamErrors {
    fn event_enabled(&self, event: &Event<'_>, _: Context<'_, S>) -> bool {
        event.metadata().target() != STREAM_ERRORS
            || self.takes(self.started.elapsed().as_millis() as u64)
    }
}

/// The game's own log layers.
pub(crate) fn layers(app: &mut App) -> Option<BoxedLayer> {
    let few: BoxedLayer = Box::new(FewStreamErrors::new());
    let all: Vec<BoxedLayer> = std::iter::once(few)
        .chain(viewer::crash::log_layer(app))
        .collect();
    Some(tracing_subscriber::Layer::boxed(all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_stream_error_a_minute_is_written() {
        let few = FewStreamErrors::new();
        assert!(few.takes(5));
        assert!(!few.takes(6));
        assert!(!few.takes(60_004));
        assert!(few.takes(60_005));
    }
}
