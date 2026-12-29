//! Times on the GPU itself what the HUD draws, on the device it shares with
//! the game. How long the HUD's thread takes says nothing about that, and how
//! long a frame takes to come back counts the game's own work in front of it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use ruffle_render::quality::StageQuality;
use ruffle_render_wgpu::{backend::WgpuRenderBackend, target::TextureTarget, wgpu};

/// How much GPU time one HUD frame may take before the HUD gives up
/// anti-aliasing for a moving picture: a fifth of a frame at 60 fps.
const BUDGET: Duration = Duration::from_millis(3);
/// How many draws a verdict takes, and the time from one to the next. They fit
/// in the half second a picture must move before the quality may drop. The
/// game can get its own work in between, so the middle one counts.
const SAMPLES: usize = 5;
const EVERY: Duration = Duration::from_millis(60);
/// The time between two measurements that are only for the log.
const EVERY_FOR_LOG: Duration = Duration::from_millis(250);

const IDLE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

pub(crate) struct GpuClock {
    device: wgpu::Device,
    queue: wgpu::Queue,
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Where the one measurement at a time stands.
    state: Arc<AtomicU8>,
    started: bool,
    /// The quality of the draw being measured, and whether it counts for the
    /// verdict.
    quality: StageQuality,
    for_verdict: bool,
    last: Option<Instant>,
    took: VecDeque<Duration>,
    /// Every measurement not yet handed to the log.
    measured: Vec<(StageQuality, Duration)>,
}

impl GpuClock {
    /// `None` when the device cannot tell the time.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let needed =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(needed) {
            return None;
        }
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flash_hud_clock"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("flash_hud_clock"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            device: device.clone(),
            queue: queue.clone(),
            state: Arc::new(AtomicU8::new(IDLE)),
            started: false,
            quality: StageQuality::High,
            for_verdict: false,
            last: None,
            took: VecDeque::new(),
            measured: Vec::new(),
        })
    }

    /// Before each draw by `renderer`, at `quality`. Measures one now and then:
    /// often if a verdict is `wanted`, and otherwise only for the log.
    pub fn start(
        &mut self,
        renderer: &mut WgpuRenderBackend<TextureTarget>,
        quality: StageQuality,
        wanted: bool,
    ) {
        self.collect();
        let every = if wanted { EVERY } else { EVERY_FOR_LOG };
        self.started = self.state.load(Ordering::Acquire) == IDLE
            && self.last.is_none_or(|last| last.elapsed() >= every);
        if self.started {
            (self.quality, self.for_verdict) = (quality, wanted);
        }
        renderer.time_next_frame(self.started.then(|| self.queries.clone()));
    }

    /// After the draw. One that left the picture as it was is not measured.
    pub fn stop(&mut self, renderer: &WgpuRenderBackend<TextureTarget>) {
        if !std::mem::take(&mut self.started) || renderer.is_frame_timer_waiting() {
            return;
        }
        self.last = Some(Instant::now());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.read, 0, 16);
        self.queue.submit(Some(encoder.finish()));
        self.state.store(WAITING, Ordering::Release);
        let state = self.state.clone();
        self.read
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let now = if result.is_ok() { READY } else { FAILED };
                state.store(now, Ordering::Release);
            });
    }

    /// Takes in a measurement that has come back, without waiting for one.
    fn collect(&mut self) {
        match self.state.load(Ordering::Acquire) {
            READY => {}
            FAILED => return self.state.store(IDLE, Ordering::Release),
            _ => return,
        }
        let ticks = {
            let bytes = self.read.slice(..).get_mapped_range();
            let (at, _) = bytes.as_chunks::<8>();
            u64::from_le_bytes(at[1]).saturating_sub(u64::from_le_bytes(at[0]))
        };
        self.read.unmap();
        self.state.store(IDLE, Ordering::Release);
        let nanos = ticks as f64 * f64::from(self.queue.get_timestamp_period());
        let took = Duration::from_nanos(nanos as u64);
        self.measured.push((self.quality, took));
        if !self.for_verdict {
            return;
        }
        self.took.push_back(took);
        if self.took.len() > SAMPLES {
            self.took.pop_front();
        }
    }

    /// The measurements that came back since this was asked last.
    pub fn take_measured(&mut self) -> Vec<(StageQuality, Duration)> {
        self.collect();
        std::mem::take(&mut self.measured)
    }

    /// How long a draw takes, once enough of them were measured.
    pub fn typical(&self) -> Option<Duration> {
        let mut took: Vec<_> = self.took.iter().copied().collect();
        took.sort();
        (took.len() == SAMPLES).then(|| took[SAMPLES / 2])
    }

    pub fn is_slow(&self) -> bool {
        self.typical().is_some_and(|took| took > BUDGET)
    }

    /// Forgets the verdict: the quality is another now. A measurement still on
    /// its way belongs to the old quality and goes only to the log.
    pub fn reset(&mut self) {
        self.took.clear();
        self.for_verdict = false;
    }
}
