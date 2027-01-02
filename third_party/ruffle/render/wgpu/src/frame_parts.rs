//! OpenHero patch: one frame is recorded with several encoders.
//!
//! wgpu gives every render pass two command buffers, and a third one to the
//! copies before the pass. It never frees them. When the GPU is done with an
//! encoder, its command buffers wait for the next encoder that is made on the
//! same device, and the host may draw everything else on that device too. So
//! all encoders in use grow to the size of the largest one. AMD's driver on
//! Linux sets 80 KB aside for each command buffer, and a redraw of an interface
//! can have more than a hundred passes.

use ruffle_render::filters::Filter;
use std::mem;

/// The most render passes in one encoder. With the two command buffers that
/// wgpu adds for the submit, they need 32.
const MOST_PASSES: u32 = 10;

/// The encoders of a frame that are finished and wait for the submit.
pub struct FrameParts {
    finished: Vec<wgpu::CommandBuffer>,
    /// The most passes that the open encoder can have so far.
    passes: u32,
    most_passes: u32,
    /// The number of encoders in the last submit.
    #[cfg(test)]
    pub last_count: usize,
}

impl Default for FrameParts {
    fn default() -> Self {
        Self {
            finished: Vec::new(),
            passes: 0,
            // A debug group has to end in the encoder in which it began, and
            // the profiler's groups are open here.
            most_passes: if cfg!(feature = "render_debug_labels") {
                u32::MAX
            } else {
                MOST_PASSES
            },
            #[cfg(test)]
            last_count: 0,
        }
    }
}

impl FrameParts {
    /// Has to be called before up to `passes` render passes are recorded. It
    /// puts another encoder in the place of `encoder` when that one is full.
    pub fn make_room(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        passes: u32,
    ) {
        if self.passes > 0 && self.passes.saturating_add(passes) > self.most_passes {
            let next = device.create_command_encoder(&Default::default());
            self.finished.push(mem::replace(encoder, next).finish());
            self.passes = 0;
        }
        self.passes = self.passes.saturating_add(passes);
    }

    /// Ends the frame with its last encoder, and answers everything that has to
    /// be submitted, in this order and in one submit.
    pub fn finish(&mut self, last: wgpu::CommandEncoder) -> Vec<wgpu::CommandBuffer> {
        self.passes = 0;
        let mut parts = mem::take(&mut self.finished);
        parts.push(last.finish());
        #[cfg(test)]
        {
            self.last_count = parts.len();
        }
        parts
    }

    #[cfg(test)]
    pub fn never_split(&mut self) {
        self.most_passes = u32::MAX;
    }
}

/// The most render passes that `Filters::apply` records for `filter`.
pub fn passes_of(filter: &Filter) -> u32 {
    let blurs = match filter {
        Filter::BlurFilter(filter) => filter.num_passes(),
        Filter::GlowFilter(filter) => filter.num_passes(),
        Filter::DropShadowFilter(filter) => filter.num_passes(),
        Filter::BevelFilter(filter) => filter.num_passes(),
        _ => 0,
    };
    // Each blur goes across and then down. One pass more puts the blurred
    // picture to use, and one may clear a target that nothing was drawn to.
    2 * u32::from(blurs) + 2
}
