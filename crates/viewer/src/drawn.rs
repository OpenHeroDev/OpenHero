//! Counts the frames the renderer has drawn completely.
//!
//! Bevy compiles its shaders in the background. Until a shader is ready,
//! whatever needs it is left out of the frame, so the first frames of a run
//! can come out empty. [`DrawnFrames`] counts the frames that were drawn
//! while no shader was still waiting. The loading screen uses it to start a
//! long piece of work only after the screen has really been drawn.

use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::core_pipeline::prepass::{AlphaMask3dPrepass, Opaque3dPrepass};
use bevy::prelude::*;
use bevy::render::render_phase::{BinnedPhaseItem, ViewBinnedRenderPhases, ViewSortedRenderPhases};
use bevy::render::render_resource::PipelineCache;
use bevy::render::{Render, RenderApp, RenderSystems};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// How many frames have been drawn with every shader they needed ready,
/// plus the latest render-world draw call count.
#[derive(Resource, Clone, Default)]
pub struct DrawnFrames {
    count: Arc<AtomicU32>,
    last_draw_calls: Arc<AtomicU32>,
}

impl DrawnFrames {
    /// The count of complete frames drawn so far.
    pub fn count(&self) -> u32 {
        self.count.load(Ordering::Relaxed)
    }

    /// Counts one more complete frame.
    pub fn add_one(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    /// The total draw call count observed in the most recent render frame.
    pub fn last_draw_calls(&self) -> u32 {
        self.last_draw_calls.load(Ordering::Relaxed)
    }
}

/// Adds [`DrawnFrames`] and the render system that counts them.
pub struct DrawnFramesPlugin;

impl Plugin for DrawnFramesPlugin {
    fn build(&self, app: &mut App) {
        let drawn = DrawnFrames::default();
        app.insert_resource(drawn.clone());
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(drawn)
                .add_systems(Render, count_drawn.in_set(RenderSystems::Cleanup));
        }
    }
}

fn binned_draw_count<P: BinnedPhaseItem>(phases: Option<Res<ViewBinnedRenderPhases<P>>>) -> usize {
    phases.map_or(0, |phases| {
        phases
            .values()
            .map(|phase| {
                phase.batchable_meshes.len()
                    + phase.multidrawable_meshes.len()
                    + phase
                        .unbatchable_meshes
                        .values()
                        .map(|unbatched| unbatched.entities.len())
                        .sum::<usize>()
            })
            .sum()
    })
}

/// Runs after the frame has been drawn. A frame drawn while no shader was
/// still waiting held everything that was asked for.
#[allow(clippy::too_many_arguments)]
fn count_drawn(
    cache: Res<PipelineCache>,
    drawn: Res<DrawnFrames>,
    opaque: Option<Res<ViewBinnedRenderPhases<Opaque3d>>>,
    mask: Option<Res<ViewBinnedRenderPhases<AlphaMask3d>>>,
    opaque_prepass: Option<Res<ViewBinnedRenderPhases<Opaque3dPrepass>>>,
    mask_prepass: Option<Res<ViewBinnedRenderPhases<AlphaMask3dPrepass>>>,
    transparent: Option<Res<ViewSortedRenderPhases<Transparent3d>>>,
) {
    if cache.waiting_pipelines().next().is_none() {
        drawn.add_one();
    }
    let transparent_draws = transparent.map_or(0, |phases| {
        phases.values().map(|phase| phase.items.len()).sum()
    });
    let total_draws = binned_draw_count(opaque)
        + binned_draw_count(mask)
        + binned_draw_count(opaque_prepass)
        + binned_draw_count(mask_prepass)
        + transparent_draws;
    drawn
        .last_draw_calls
        .store(total_draws.min(u32::MAX as usize) as u32, Ordering::Relaxed);
}
