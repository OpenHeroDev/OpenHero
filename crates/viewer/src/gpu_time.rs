//! The GPU's time for each frame, measured without ever waiting for the GPU.
//!
//! While [`MeasureGpuTime`] is on, the GPU writes one timestamp before the
//! frame's first render pass and one after its last. The difference reaches
//! the main world a few frames later in [`GpuFrameTime`].
//!
//! The two timestamps sit in command buffers of their own. The first joins
//! Bevy's `PendingCommandBuffers` in `RenderGraphSystems::Begin`, before any
//! camera has drawn. The second is pushed as an unfinished encoder after
//! `RenderGraphSystems::Render`, and Bevy puts unfinished encoders behind
//! every finished buffer. Bevy then hands the whole list to the GPU in one
//! submission.
//!
//! The time includes:
//! - every pass of every camera, which covers the shadow maps, the 3D world,
//!   the post-processing, the upscaler, portraits and Bevy's UI
//! - drawing the finished HUD picture into the window, as Bevy's UI does that
//!
//! The time does not include:
//! - The Flash HUD's own drawing. `flash_hud` draws on a thread of its own
//!   and submits to the same queue by itself, both through Ruffle and in
//!   `gpu_blit.rs`, `live_image.rs` and `gpu_clock.rs`. Its work runs before
//!   the first timestamp or after the second one, never between them. A
//!   slow HUD can therefore hold the frame rate down while the measured time
//!   stays low. `flash_hud::gpu_ms_per_second` tells what Ruffle's drawing of
//!   the HUD and the nameplates costs, and dynamic resolution adds it.
//! - Uploads through `RenderQueue::write_buffer` and `write_texture`. wgpu
//!   runs them ahead of the submission's command buffers.
//! - Work that Bevy submits by itself. This covers sparse buffer updates,
//!   growing its mesh and storage buffers, clearing a window without a
//!   camera, screenshots and GPU readbacks.
//! - Presenting the picture. On Vulkan the wait for the window's next image
//!   is over before the first timestamp is written.
//!
//! A GPU with little to do lowers its clock speed, and the same frame then
//! takes longer. A reader must not take the time for a fixed cost.
//!
//! The measurement needs Vulkan or DX12. OpenGL may read a query back by
//! waiting for it. Bevy turned encoder timestamps off on macOS because they
//! made the picture flicker.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bevy::prelude::*;
use bevy::render::render_resource::{
    Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, MapMode, WgpuFeatures,
};
use bevy::render::renderer::{
    PendingCommandBuffers, RenderAdapterInfo, RenderDevice, RenderGraph, RenderGraphSystems,
    RenderQueue,
};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, RenderApp};
use wgpu::{Backend, QuerySet, QuerySetDescriptor, QueryType};

/// How many measurements may be on their way back at once. The GPU runs two
/// or three frames behind, and a result is read one frame after it arrives.
const SLOTS: usize = 6;
/// The size of the two timestamps, at eight bytes each.
const BYTES: u64 = 16;
/// The longest time taken for a real frame, in milliseconds. Windows resets
/// a GPU that does not answer for two seconds.
const LONGEST_MS: f64 = 1000.0;

/// Measures each frame's GPU time while [`MeasureGpuTime`] is on. It must be
/// added after Bevy's `RenderPlugin`.
pub struct GpuTimePlugin;

/// Whether the GPU time is measured. It is off by default. While it is off,
/// no timestamps are written and no buffers are mapped.
#[derive(Resource, Default)]
pub struct MeasureGpuTime(pub bool);

/// The newest measured GPU time of a frame. It is updated in `PreUpdate`.
#[derive(Resource, Default, Clone, Copy)]
pub struct GpuFrameTime {
    /// The time in milliseconds. It is `None` while measuring is off, before
    /// the first result arrives, and when the GPU cannot be measured.
    pub ms: Option<f32>,
    /// Goes up by one for each new measured frame. When it stays the same,
    /// `ms` is still the older measurement.
    pub serial: u64,
}

impl Plugin for GpuTimePlugin {
    fn build(&self, app: &mut App) {
        let mailbox = Mailbox::default();
        app.init_resource::<MeasureGpuTime>()
            .init_resource::<GpuFrameTime>()
            .init_resource::<Epoch>()
            .insert_resource(mailbox.clone())
            .add_systems(PreUpdate, publish);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        // `init_gpu_resource` makes the timer again for every new render
        // device, so no query or buffer of a lost device is kept.
        render_app
            .insert_resource(mailbox)
            .init_resource::<Measuring>()
            .init_gpu_resource::<GpuTimer>()
            .add_systems(ExtractSchedule, extract_measuring)
            .add_systems(
                RenderGraph,
                (
                    begin_frame.in_set(RenderGraphSystems::Begin),
                    end_frame
                        .after(RenderGraphSystems::Render)
                        .before(RenderGraphSystems::Submit),
                ),
            );
    }
}

/// Changes whenever measuring is off, in the main world. Each measurement
/// carries the epoch it was started in. A result from before a pause thus
/// never counts after it.
#[derive(Resource, Default)]
struct Epoch(u64);

/// The render world's copy of the switch and of the epoch. It is the epoch
/// to measure in, or `None` while measuring is off.
#[derive(Resource, Default)]
struct Measuring(Option<u64>);

/// What the render world measured since the main world last looked.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Measured {
    epoch: u64,
    /// The newest frame's time.
    ms: f32,
    /// How many frames were measured, the newest one included.
    frames: u64,
}

/// Carries results from the render world to the main world, which may run at
/// the same time on another thread.
#[derive(Resource, Default, Clone)]
struct Mailbox(Arc<Mutex<Option<Measured>>>);

impl Mailbox {
    fn post(&self, epoch: u64, ms: f32) {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let before = waiting
            .filter(|measured| measured.epoch == epoch)
            .map_or(0, |measured| measured.frames);
        *waiting = Some(Measured {
            epoch,
            ms,
            frames: before + 1,
        });
    }

    /// Empties the mailbox. Results of another epoch are thrown away.
    fn take(&self, epoch: u64) -> Option<Measured> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .filter(|measured| measured.epoch == epoch)
    }
}

/// Hands the newest measurement to the main world.
fn publish(
    measure: Res<MeasureGpuTime>,
    mailbox: Res<Mailbox>,
    mut epoch: ResMut<Epoch>,
    mut time: ResMut<GpuFrameTime>,
) {
    if !measure.0 {
        epoch.0 += 1;
        if time.ms.is_some() {
            time.ms = None;
        }
        return;
    }
    if let Some(measured) = mailbox.take(epoch.0) {
        time.ms = Some(measured.ms);
        time.serial += measured.frames;
    }
}

fn extract_measuring(
    measure: Extract<Res<MeasureGpuTime>>,
    epoch: Extract<Res<Epoch>>,
    mut measuring: ResMut<Measuring>,
) {
    measuring.0 = measure.0.then_some(epoch.0);
}

/// The state of a [`Slot`]. A free slot can take a measurement.
const FREE: u8 = 0;
/// The slot's measurement is on its way back from the GPU.
const WAITING: u8 = 1;
/// The slot's buffer is mapped and can be read.
const READY: u8 = 2;
/// The slot's buffer could not be mapped. The slot is not used again, because
/// wgpu panics when a buffer is mapped again after a failure, and unmapping
/// it reports an error.
const FAILED: u8 = 3;

/// The bookkeeping for one readback buffer.
#[derive(Default)]
struct Slot {
    /// wgpu's map callback sets this, on whichever thread it runs.
    state: Arc<AtomicU8>,
    epoch: u64,
    /// The measurement's place in the order of all measurements.
    order: u64,
}

/// Tracks which readback buffers are in use. It holds no GPU objects.
#[derive(Default)]
struct Ring {
    slots: [Slot; SLOTS],
    sent: u64,
}

impl Ring {
    /// A slot that can take a measurement, or `None` when all are in use.
    fn free(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.state.load(Ordering::Acquire) == FREE)
    }

    /// Marks a slot as waiting. The map callback reports to the returned
    /// state.
    fn send(&mut self, index: usize, epoch: u64) -> Arc<AtomicU8> {
        let slot = &mut self.slots[index];
        slot.epoch = epoch;
        slot.order = self.sent;
        self.sent += 1;
        slot.state.store(WAITING, Ordering::Release);
        slot.state.clone()
    }

    /// The oldest measurement that has come back.
    fn oldest_ready(&self) -> Option<usize> {
        (0..SLOTS)
            .filter(|&index| self.slots[index].state.load(Ordering::Acquire) == READY)
            .min_by_key(|&index| self.slots[index].order)
    }

    /// Frees a slot that has been read.
    fn release(&mut self, index: usize) {
        self.slots[index].state.store(FREE, Ordering::Release);
    }
}

/// The two timestamps in a readback buffer.
fn timestamps(bytes: &[u8]) -> Option<(u64, u64)> {
    match bytes.as_chunks::<8>().0 {
        [begin, end, ..] => Some((u64::from_le_bytes(*begin), u64::from_le_bytes(*end))),
        _ => None,
    }
}

/// The milliseconds between two timestamps, where one tick takes `period_ns`
/// nanoseconds. It is `None` when the result cannot be a frame's time. The
/// GPU's counter can start over between the two timestamps, for example.
fn elapsed_ms(begin: u64, end: u64, period_ns: f32) -> Option<f32> {
    let ticks = end.checked_sub(begin)?;
    let ms = ticks as f64 * f64::from(period_ns) / 1e6;
    (ms.is_finite() && ms > 0.0 && ms <= LONGEST_MS).then_some(ms as f32)
}

/// The render world's timer. It is empty when the GPU cannot be measured.
#[derive(Resource)]
struct GpuTimer(Option<Clock>);

/// The GPU objects of the measurement. They all belong to one render device.
struct Clock {
    period_ns: f32,
    /// The begin and end timestamps. Every frame uses the same two. The queue
    /// runs in order, so a frame's result is copied out before the next frame
    /// writes them again.
    queries: QuerySet,
    resolved: Buffer,
    readback: [Buffer; SLOTS],
    ring: Ring,
    /// The slot and epoch of the frame being recorded.
    open: Option<(usize, u64)>,
}

impl FromWorld for GpuTimer {
    fn from_world(world: &mut World) -> Self {
        let clock = Clock::new(
            world.resource::<RenderDevice>(),
            world.resource::<RenderQueue>(),
            world.resource::<RenderAdapterInfo>(),
        );
        Self(clock)
    }
}

impl Clock {
    /// `None` when this device cannot time a frame.
    fn new(
        device: &RenderDevice,
        queue: &RenderQueue,
        adapter: &RenderAdapterInfo,
    ) -> Option<Self> {
        let needed = WgpuFeatures::TIMESTAMP_QUERY | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let backend = adapter.backend;
        if !matches!(backend, Backend::Vulkan | Backend::Dx12)
            || !device.features().contains(needed)
        {
            info!("GPU frame time: this GPU cannot be measured with {backend:?}");
            return None;
        }
        let buffer = |label, usage| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            period_ns: queue.get_timestamp_period(),
            queries: device.wgpu_device().create_query_set(&QuerySetDescriptor {
                label: Some("gpu_time_queries"),
                ty: QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(
                "gpu_time_resolved",
                BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
            ),
            readback: std::array::from_fn(|_| {
                buffer(
                    "gpu_time_readback",
                    BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                )
            }),
            ring: Ring::default(),
            open: None,
        })
    }

    /// Reads every measurement that has come back, oldest first.
    fn collect(&mut self, mailbox: &Mailbox) {
        while let Some(index) = self.ring.oldest_ready() {
            let buffer = &self.readback[index];
            // The view must be gone before the buffer is unmapped.
            let stamps = {
                let view = buffer.slice(..).get_mapped_range();
                timestamps(&view)
            };
            buffer.unmap();
            let epoch = self.ring.slots[index].epoch;
            self.ring.release(index);
            if let Some(ms) = stamps.and_then(|(begin, end)| elapsed_ms(begin, end, self.period_ns))
            {
                mailbox.post(epoch, ms);
            }
        }
    }
}

/// Collects finished measurements and writes the frame's first timestamp.
/// Collecting goes on while measuring is off, so that the last buffers are
/// unmapped. A frame that finds no free slot is not measured.
fn begin_frame(
    mut timer: ResMut<GpuTimer>,
    measuring: Res<Measuring>,
    mailbox: Res<Mailbox>,
    device: Res<RenderDevice>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let Some(clock) = &mut timer.0 else { return };
    clock.collect(&mailbox);
    clock.open = measuring
        .0
        .and_then(|epoch| clock.ring.free().map(|index| (index, epoch)));
    if clock.open.is_none() {
        return;
    }
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("gpu_time_begin"),
    });
    encoder.write_timestamp(&clock.queries, 0);
    // The encoder is finished here, because Bevy's list puts unfinished
    // encoders after every finished buffer.
    pending.push([encoder.finish()]);
}

/// Writes the frame's last timestamp and asks for both to be sent back.
fn end_frame(
    mut timer: ResMut<GpuTimer>,
    device: Res<RenderDevice>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let Some(clock) = &mut timer.0 else { return };
    let Some((index, epoch)) = clock.open.take() else {
        return;
    };
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("gpu_time_end"),
    });
    encoder.write_timestamp(&clock.queries, 1);
    encoder.resolve_query_set(&clock.queries, 0..2, &clock.resolved, 0);
    encoder.copy_buffer_to_buffer(&clock.resolved, 0, &clock.readback[index], 0, BYTES);
    // The callback runs during a later submission, once the GPU is done.
    // Nothing here waits for it.
    let state = clock.ring.send(index, epoch);
    encoder.map_buffer_on_submit(&clock.readback[index], MapMode::Read, .., move |result| {
        match result {
            Ok(()) => state.store(READY, Ordering::Release),
            Err(error) => {
                warn!("GPU frame time: a measurement was lost: {error}");
                state.store(FAILED, Ordering::Release);
            }
        }
    });
    pending.push_encoder(encoder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_become_milliseconds() {
        assert_eq!(elapsed_ms(1_000, 8_001_000, 1.0), Some(8.0));
        // DX12 often counts at 10 MHz, which is 100 ns a tick.
        assert_eq!(elapsed_ms(0, 50_000, 100.0), Some(5.0));
        // Large counter values keep their precision.
        let start = u64::MAX - 4_000_000;
        assert_eq!(elapsed_ms(start, start + 4_000_000, 1.0), Some(4.0));
    }

    #[test]
    fn impossible_times_are_dropped() {
        assert_eq!(elapsed_ms(2, 1, 1.0), None);
        assert_eq!(elapsed_ms(5, 5, 1.0), None);
        assert_eq!(elapsed_ms(0, u64::MAX, 1.0), None);
        assert_eq!(elapsed_ms(0, 1_000, 0.0), None);
        assert_eq!(elapsed_ms(0, 1_000, -1.0), None);
        assert_eq!(elapsed_ms(0, 1_000, f32::NAN), None);
        assert_eq!(elapsed_ms(0, 1_000, f32::INFINITY), None);
        assert_eq!(elapsed_ms(0, 1_000_000_000, 1.0), Some(1000.0));
        assert_eq!(elapsed_ms(0, 1_001_000_000, 1.0), None);
    }

    #[test]
    fn timestamps_are_read_in_order() {
        let mut bytes = [0; BYTES as usize];
        bytes[..8].copy_from_slice(&7u64.to_le_bytes());
        bytes[8..].copy_from_slice(&9u64.to_le_bytes());
        assert_eq!(timestamps(&bytes), Some((7, 9)));
        assert_eq!(timestamps(&bytes[..12]), None);
    }

    #[test]
    fn a_full_ring_takes_no_more_until_one_is_read() {
        let mut ring = Ring::default();
        let mut states = Vec::new();
        while let Some(index) = ring.free() {
            states.push((index, ring.send(index, 0)));
        }
        assert_eq!(states.len(), SLOTS);
        assert_eq!(ring.oldest_ready(), None);
        states[2].1.store(READY, Ordering::Release);
        assert_eq!(ring.free(), None);
        assert_eq!(ring.oldest_ready(), Some(states[2].0));
        ring.release(states[2].0);
        assert_eq!(ring.oldest_ready(), None);
        assert_eq!(ring.free(), Some(states[2].0));
    }

    #[test]
    fn measurements_are_read_oldest_first() {
        let mut ring = Ring::default();
        let first = ring.send(0, 0);
        let second = ring.send(1, 0);
        first.store(READY, Ordering::Release);
        ring.release(0);
        // Slot 0 now holds a newer measurement than slot 1.
        let third = ring.send(0, 0);
        third.store(READY, Ordering::Release);
        second.store(READY, Ordering::Release);
        assert_eq!(ring.oldest_ready(), Some(1));
        ring.release(1);
        assert_eq!(ring.oldest_ready(), Some(0));
    }

    #[test]
    fn a_failed_slot_is_not_used_again() {
        let mut ring = Ring::default();
        ring.send(0, 0).store(FAILED, Ordering::Release);
        assert_eq!(ring.oldest_ready(), None);
        assert_eq!(ring.free(), Some(1));
    }

    /// The plugin in an app without a renderer, with measuring turned on.
    fn measuring_app() -> App {
        let mut app = App::new();
        app.add_plugins(GpuTimePlugin);
        app.world_mut().resource_mut::<MeasureGpuTime>().0 = true;
        app.update();
        app
    }

    fn time(app: &App) -> (Option<f32>, u64) {
        let time = app.world().resource::<GpuFrameTime>();
        (time.ms, time.serial)
    }

    #[test]
    fn the_serial_counts_every_measured_frame() {
        let mut app = measuring_app();
        assert_eq!(time(&app), (None, 0));
        let mailbox = app.world().resource::<Mailbox>().clone();
        mailbox.post(0, 5.0);
        app.update();
        assert_eq!(time(&app), (Some(5.0), 1));
        app.update();
        assert_eq!(time(&app), (Some(5.0), 1));
        mailbox.post(0, 6.0);
        mailbox.post(0, 7.0);
        app.update();
        assert_eq!(time(&app), (Some(7.0), 3));
    }

    #[test]
    fn a_result_from_before_a_pause_is_dropped() {
        let mut app = measuring_app();
        let mailbox = app.world().resource::<Mailbox>().clone();
        mailbox.post(0, 5.0);
        app.update();
        app.world_mut().resource_mut::<MeasureGpuTime>().0 = false;
        app.update();
        assert_eq!(time(&app), (None, 1));
        app.world_mut().resource_mut::<MeasureGpuTime>().0 = true;
        mailbox.post(0, 9.0);
        app.update();
        assert_eq!(time(&app), (None, 1));
        let epoch = app.world().resource::<Epoch>().0;
        mailbox.post(epoch, 4.0);
        app.update();
        assert_eq!(time(&app), (Some(4.0), 2));
    }
}
