//! A log of what the cast bars and nameplates show, for checking them without
//! looking at the screen. `OPENHERO_LOG_UNIT_FRAMES=1` turns it on.

use bevy::prelude::*;

use super::cast_bar::CastBar;
use super::data::UnitFrameData;
use super::material::FrameSurface;
use super::nameplates::Nameplates;

/// The time between two entries in the log, in seconds.
const INTERVAL: f32 = 0.1;

pub(crate) struct TracePlugin;

impl Plugin for TracePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("OPENHERO_LOG_UNIT_FRAMES").is_some() {
            app.add_systems(Last, log_unit_frames.run_if(resource_exists::<Nameplates>));
        }
    }
}

type Drawn<'a> = (&'a FrameSurface, &'a ComputedNode, &'a InheritedVisibility);

fn log_unit_frames(
    time: Res<Time<Real>>,
    mut since: Local<f32>,
    data: Res<UnitFrameData>,
    nameplates: Res<Nameplates>,
    bars: Query<(&CastBar, Drawn<'static>)>,
    surfaces: Query<Drawn<'static>>,
) {
    *since += time.delta_secs();
    if *since < INTERVAL {
        return;
    }
    *since = 0.0;
    let place = |(surface, node, seen): Drawn| {
        format!(
            "at {:.1},{:.1} scale {:.3} node {:.0}x{:.0} seen {}",
            surface.position.x,
            surface.position.y,
            surface.scale,
            node.size().x,
            node.size().y,
            seen.get()
        )
    };
    for (bar, drawn) in &bars {
        if !drawn.0.visible {
            continue;
        }
        let track = data.cast(bar.unit());
        info!(
            "cast bar {:?} \"{}\" icon \"{}\" {:?} {}",
            bar.unit(),
            track.name(),
            track.icon(),
            data.look(bar.unit()),
            place(drawn)
        );
    }
    for (entity, height, view) in nameplates.shown() {
        let Ok(drawn) = surfaces.get(entity) else {
            continue;
        };
        info!(
            "nameplate \"{}\" {:?} {:?} {:?} badge {:?} health {:?} cast {:?} anchor {height:.2} m {}",
            view.name,
            view.relation,
            view.selection,
            view.toughness,
            view.class_badge,
            view.health_fill(),
            view.cast_fill(data.clock.ms()),
            place(drawn)
        );
    }
}
