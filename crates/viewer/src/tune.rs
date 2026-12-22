//! The viewer's side of `tuning`: each set of settings as a Bevy resource,
//! read again when its file in `data/tuning` changes.
//!
//! A system that reads a set takes `Res<Tuned<T>>` and can ask
//! `is_changed()` to apply new values to things it has already spawned. Code
//! that is not a system reads `T::current()`.

use bevy::prelude::*;
use std::ops::Deref;
use tuning::{Report, Watched};

pub use tuning::Tunable;
pub use tuning::sets::{ActionMode, Animation, Lighting, Movement, Music, Talk};

/// How often the files are checked for changes, in seconds.
const CHECK_EVERY: f32 = 0.5;

/// One set of settings, as the systems see it.
#[derive(Resource)]
pub struct Tuned<T: Tunable> {
    watched: Watched<T>,
}

impl<T: Tunable> Deref for Tuned<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.watched.value()
    }
}

/// Reads every set at startup and checks the files while the viewer runs.
pub struct TuningPlugin;

impl Plugin for TuningPlugin {
    fn build(&self, app: &mut App) {
        let folder = tuning::folder();
        add::<Lighting>(app, &folder);
        add::<Animation>(app, &folder);
        add::<Talk>(app, &folder);
        add::<Music>(app, &folder);
        add::<Movement>(app, &folder);
        add::<ActionMode>(app, &folder);
    }
}

fn add<T: Tunable>(app: &mut App, folder: &std::path::Path) {
    let (watched, report) = Watched::<T>::load(folder);
    // At startup only the problems and a missing file are worth a line; the
    // values that differ from the built-in ones are listed once as well, so
    // a run's log says what it was tuned with.
    log(&report);
    T::publish(watched.value().clone());
    app.insert_resource(Tuned { watched })
        .add_systems(First, check::<T>);
}

fn log(report: &Report) {
    for line in report.lines() {
        info!("{line}");
    }
}

fn check<T: Tunable>(time: Res<Time>, mut since: Local<f32>, mut tuned: ResMut<Tuned<T>>) {
    *since += time.delta_secs();
    if *since < CHECK_EVERY {
        return;
    }
    *since = 0.0;
    // Only a real change marks the resource changed, so systems that apply
    // new values do nothing on the checks in between.
    let Some(report) = tuned.bypass_change_detection().watched.poll() else {
        return;
    };
    log(&report);
    if report.changes.is_empty() {
        return;
    }
    T::publish(tuned.watched.value().clone());
    tuned.set_changed();
}
