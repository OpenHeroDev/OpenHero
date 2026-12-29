//! How finely the HUD and the nameplates are drawn, and what that costs.
//!
//! Each of the two movies has one [`DrawQuality`]. It lowers the anti-aliasing
//! while the movie's picture keeps changing and drawing it is slow, brings it
//! back once the picture rests, and logs every 15 seconds how often the movie
//! was drawn and how long the GPU took.

use std::time::{Duration, Instant};

use ruffle_core::Player;
use ruffle_render::quality::StageQuality;
use ruffle_render_wgpu::backend::DrawnFrame;

use crate::{gpu_blit::GpuBlitter, gpu_clock::GpuClock, hud_quality, hud_renderer};

/// When a movie is drawn with less anti-aliasing: while its picture has kept
/// changing for a while and drawing it is slow. Short changes (a hover, a tick
/// of a number) leave the quality alone, so text does not flicker between the
/// two.
#[derive(Debug)]
pub(crate) struct MotionQuality {
    /// When the running stretch of changing frames began, and its last frame.
    motion: Option<(Instant, Instant)>,
    /// The last frame that followed closely on another one.
    moved: Option<Instant>,
    lowered: bool,
    /// How long the picture must rest before it is sharpened again.
    rest: Duration,
    /// When it was sharpened last.
    sharpened: Option<Instant>,
}

impl Default for MotionQuality {
    fn default() -> Self {
        Self {
            motion: None,
            moved: None,
            lowered: false,
            rest: Self::REST,
            sharpened: None,
        }
    }
}

impl MotionQuality {
    /// The longest gap between two changed frames of one stretch. Changes
    /// further apart, such as a countdown's seconds, are not motion.
    const GAP: Duration = Duration::from_millis(150);
    /// How long the picture must keep changing before the quality drops.
    const SUSTAINED: Duration = Duration::from_millis(500);
    /// How long the picture must rest before it is sharpened again, at first.
    const REST: Duration = Duration::from_secs(1);
    /// The wait doubles up to this each time the quality drops soon after it
    /// was sharpened.
    const LONGEST_REST: Duration = Duration::from_secs(4);
    /// How long after sharpening a drop counts as soon.
    const SOON: Duration = Duration::from_secs(10);

    /// Whether how long the draws take may soon matter: not for a change on
    /// its own, for which the GPU has often slowed its clock.
    pub fn wants_timing(&self, now: Instant) -> bool {
        !self.lowered
            && self
                .motion
                .is_some_and(|(_, last)| now.duration_since(last) < Self::GAP)
    }

    /// A changed frame was drawn, and drawing them is `slow` or not. Answers
    /// whether to lower the quality now.
    pub fn drawn(&mut self, now: Instant, slow: bool) -> bool {
        let since = match self.motion {
            Some((since, last)) if now.duration_since(last) < Self::GAP => {
                self.moved = Some(now);
                since
            }
            _ => now,
        };
        self.motion = Some((since, now));
        let lower = slow && !self.lowered && now.duration_since(since) >= Self::SUSTAINED;
        if lower {
            self.lowered = true;
            let soon = self
                .sharpened
                .is_some_and(|at| now.duration_since(at) < Self::SOON);
            self.rest = if soon {
                (self.rest * 2).min(Self::LONGEST_REST)
            } else {
                Self::REST
            };
        }
        lower
    }

    /// Answers whether the picture has come to rest and is to be drawn once
    /// more at full quality.
    pub fn settled(&mut self, now: Instant) -> bool {
        let rested = self.lowered
            && self
                .moved
                .is_none_or(|moved| now.duration_since(moved) >= self.rest);
        if rested {
            self.lowered = false;
            self.motion = None;
            self.moved = None;
            self.sharpened = Some(now);
        }
        rested
    }
}

/// What was drawn since the last log line.
#[derive(Debug)]
pub(crate) struct RedrawStats {
    since: Instant,
    full: u32,
    partial: u32,
    /// The sum over the redraws of the share of the screen each one covered.
    covered: f64,
    switches: u32,
    /// The measured GPU times, by quality.
    took: Vec<(StageQuality, Vec<Duration>)>,
}

impl RedrawStats {
    const EVERY: Duration = Duration::from_secs(15);

    pub fn new(now: Instant) -> Self {
        Self {
            since: now,
            full: 0,
            partial: 0,
            covered: 0.0,
            switches: 0,
            took: Vec::new(),
        }
    }

    /// A redraw of the whole picture (`None`) or of a share of it.
    pub fn redrawn(&mut self, share: Option<f64>) {
        match share {
            None => self.full += 1,
            Some(_) => self.partial += 1,
        }
        self.covered += share.unwrap_or(1.0);
    }

    pub fn switched(&mut self) {
        self.switches += 1;
    }

    pub fn timed(&mut self, quality: StageQuality, took: Duration) {
        match self.took.iter_mut().find(|(q, _)| *q == quality) {
            Some((_, times)) => times.push(took),
            None => self.took.push((quality, vec![took])),
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= Self::EVERY
    }

    /// The log line for the time up to `now`, after which counting starts
    /// over.
    pub fn report(&mut self, name: &str, quality: StageQuality, now: Instant) -> String {
        let mut stats = std::mem::replace(self, Self::new(now));
        let seconds = now.duration_since(stats.since).as_secs_f64().max(0.001);
        let redraws = stats.full + stats.partial;
        let mut line = format!(
            "{name} was redrawn {:.1} times a second over {seconds:.0} seconds: {} full redraws \
             and {} partial ones, covering {:.0}% of the screen on average. The quality changed \
             {} times and is {quality} now.",
            f64::from(redraws) / seconds,
            stats.full,
            stats.partial,
            100.0 * stats.covered / f64::from(redraws.max(1)),
            stats.switches,
        );
        for (quality, times) in &mut stats.took {
            times.sort();
            let ms = |took: Duration| took.as_secs_f64() * 1000.0;
            line += &format!(
                " At {quality} quality a redraw took the GPU {:.2} ms (median) and {:.2} ms at \
                 worst, from {} measured.",
                ms(times[times.len() / 2]),
                ms(times[times.len() - 1]),
                times.len(),
            );
        }
        if stats.took.is_empty() {
            line += " No GPU time was measured.";
        }
        line
    }
}

/// One movie's quality rule, GPU clock and statistics.
pub(crate) struct DrawQuality {
    name: &'static str,
    /// Whether `OPENHERO_HUD_QUALITY` fixes the quality.
    fixed: bool,
    /// The quality at rest, the one while the picture moves, and the one now.
    resting: StageQuality,
    moving: StageQuality,
    current: StageQuality,
    motion: MotionQuality,
    /// `None` when the GPU cannot tell how long a draw takes.
    clock: Option<GpuClock>,
    stats: RedrawStats,
}

impl DrawQuality {
    /// For `player`, which is put at the quality it has at rest.
    pub fn new(name: &'static str, player: &mut Player, blitter: Option<&GpuBlitter>) -> Self {
        let resting = hud_quality();
        player.set_quality(resting);
        // Two samples a pixel keep small text readable. Few devices lack them.
        let moving = match hud_renderer(player) {
            Some(renderer) if renderer.supports_sample_count(2) => StageQuality::Medium,
            _ => StageQuality::Low,
        };
        Self {
            name,
            fixed: std::env::var_os("OPENHERO_HUD_QUALITY").is_some(),
            resting,
            moving,
            current: resting,
            motion: MotionQuality::default(),
            clock: blitter.and_then(GpuBlitter::clock),
            stats: RedrawStats::new(Instant::now()),
        }
    }

    /// Before each draw on the shared GPU: has it timed now and then.
    pub fn start(&mut self, player: &mut Player) {
        let wanted = !self.fixed && self.motion.wants_timing(Instant::now());
        if let Some(clock) = &mut self.clock
            && let Some(renderer) = hud_renderer(player)
        {
            clock.start(renderer, self.current, wanted);
        }
    }

    /// After each draw. The quality drops only while `may_lower`. Answers
    /// whether it did, and the whole picture must then be drawn again.
    pub fn drawn(&mut self, player: &mut Player, may_lower: bool) -> bool {
        let Some(renderer) = hud_renderer(player) else {
            return false;
        };
        if let Some(clock) = &mut self.clock {
            clock.stop(renderer);
        }
        // The host may only have been handed the old picture again.
        let Some(frame) = renderer.take_drawn_frame() else {
            return false;
        };
        let size = renderer.target().size;
        self.stats.redrawn(match frame {
            DrawnFrame::Full => None,
            DrawnFrame::Part([_, _, w, h]) => Some(
                f64::from(w) * f64::from(h)
                    / (f64::from(size.width) * f64::from(size.height)).max(1.0),
            ),
        });
        // Without a clock the movie plays it safe.
        let slow = self.clock.as_ref().is_none_or(GpuClock::is_slow);
        let lower = may_lower && !self.fixed && self.motion.drawn(Instant::now(), slow);
        if lower {
            self.change_to(player, self.moving);
        }
        lower
    }

    /// Brings the quality back once the picture rests. Answers whether it
    /// did, and the whole picture must then be drawn again.
    pub fn settle(&mut self, player: &mut Player) -> bool {
        let rested = self.motion.settled(Instant::now());
        if rested {
            self.change_to(player, self.resting);
        }
        rested
    }

    fn change_to(&mut self, player: &mut Player, quality: StageQuality) {
        if let Some(clock) = &mut self.clock {
            clock.reset();
        }
        self.current = quality;
        self.stats.switched();
        player.set_quality(quality);
    }

    /// Logs the statistics every 15 seconds.
    pub fn log(&mut self) {
        if let Some(clock) = &mut self.clock {
            for (quality, took) in clock.take_measured() {
                self.stats.timed(quality, took);
            }
        }
        let now = Instant::now();
        if self.stats.is_due(now) {
            eprintln!("{}", self.stats.report(self.name, self.current, now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes every 33 ms from `from` until the quality drops, and when.
    fn move_until_lower(motion: &mut MotionQuality, start: Instant, from: u64) -> u64 {
        (0..60)
            .map(|i| from + i * 33)
            .find(|ms| motion.drawn(start + Duration::from_millis(*ms), true))
            .expect("two seconds of slow motion lower the quality")
    }

    /// The first whole tenth of a second after `from` at which it settles.
    fn rest_after(motion: &mut MotionQuality, start: Instant, from: u64) -> u64 {
        (1..100)
            .map(|i| i * 100)
            .find(|ms| motion.settled(start + Duration::from_millis(from + ms)))
            .expect("it settles")
    }

    #[test]
    fn the_rest_grows_while_the_quality_keeps_dropping() {
        let start = Instant::now();
        let mut motion = MotionQuality::default();
        let mut now = 0;
        let mut rests = Vec::new();
        for _ in 0..4 {
            now = move_until_lower(&mut motion, start, now);
            let rest = rest_after(&mut motion, start, now);
            rests.push(rest);
            now += rest + 1000;
        }
        assert_eq!(rests, [1000, 2000, 4000, 4000]);
        // Sharp for longer than ten seconds: the wait is short again.
        now = move_until_lower(&mut motion, start, now + 11_000);
        assert_eq!(rest_after(&mut motion, start, now), 1000);
    }

    #[test]
    fn a_countdown_does_not_hold_the_quality_down() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionQuality::default();
        let low = move_until_lower(&mut motion, start, 0);
        assert!(!motion.drawn(at(low + 400), true));
        assert!(!motion.settled(at(low + 900)));
        assert!(!motion.drawn(at(low + 950), true));
        assert!(motion.settled(at(low + 1000)));
    }

    #[test]
    fn the_log_line_counts_redraws_and_times() {
        let start = Instant::now();
        let mut stats = RedrawStats::new(start);
        assert!(!stats.is_due(start + Duration::from_secs(14)));
        let now = start + Duration::from_secs(15);
        assert!(stats.is_due(now));
        stats.redrawn(None);
        stats.redrawn(Some(0.5));
        stats.redrawn(Some(0.0));
        stats.switched();
        for ms in [9, 2, 3] {
            stats.timed(StageQuality::High, Duration::from_millis(ms));
        }
        stats.timed(StageQuality::Medium, Duration::from_millis(1));
        let line = stats.report("The HUD", StageQuality::High, now);
        assert!(line.contains("0.2 times a second"), "{line}");
        assert!(line.contains("1 full redraws and 2 partial ones"), "{line}");
        assert!(line.contains("50% of the screen"), "{line}");
        assert!(line.contains("changed 1 times"), "{line}");
        assert!(
            line.contains("high quality a redraw took the GPU 3.00 ms (median) and 9.00 ms"),
            "{line}"
        );
        assert!(line.contains("At medium quality"), "{line}");
        // It starts over.
        let next = stats.report("The HUD", StageQuality::High, now + Duration::from_secs(15));
        assert!(next.contains("0 full redraws and 0 partial ones"), "{next}");
        assert!(next.contains("No GPU time was measured."), "{next}");
    }
}
