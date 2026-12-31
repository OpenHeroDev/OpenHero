//! The steps of a long loading frame, each with the memory in use after it.
//!
//! A step can be slow because it has much to do. It can also be slow because
//! the system had moved its memory to the swap space. The major page faults
//! tell the two apart: each is a wait for the disk.

use std::time::{Duration, Instant};

/// A frame shorter than this is not reported.
const SLOW: Duration = Duration::from_millis(500);

/// What the system says about this process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Memory {
    /// Memory in RAM, in kB.
    resident_kb: u64,
    /// Memory in the swap space, in kB.
    swap_kb: u64,
    /// How many page faults have waited for the disk since the start.
    major_faults: u64,
}

impl Memory {
    /// `None` on a system without `/proc`.
    fn now() -> Option<Self> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        Self::parse(&status, &stat)
    }

    fn parse(status: &str, stat: &str) -> Option<Self> {
        let kb = |name: &str| -> Option<u64> {
            let rest = status.lines().find_map(|line| line.strip_prefix(name))?;
            rest.split_whitespace().next()?.parse().ok()
        };
        // The program's name stands in brackets and may hold spaces. The
        // major faults are the tenth field after it.
        let after_name = stat.rsplit_once(')')?.1;
        Some(Self {
            resident_kb: kb("VmRSS:")?,
            swap_kb: kb("VmSwap:").unwrap_or(0),
            major_faults: after_name.split_whitespace().nth(9)?.parse().ok()?,
        })
    }
}

struct Step {
    name: &'static str,
    took: Duration,
    memory: Option<Memory>,
}

/// The steps of one frame.
pub struct LoadMarks {
    started: Instant,
    last: Instant,
    at_start: Option<Memory>,
    steps: Vec<Step>,
    notes: Vec<(&'static str, Duration)>,
}

impl LoadMarks {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last: now,
            at_start: Memory::now(),
            steps: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Ends the step called `name` and starts the next one.
    pub fn mark(&mut self, name: &'static str) {
        let took = self.last.elapsed();
        self.steps.push(Step {
            name,
            took,
            memory: Memory::now(),
        });
        self.last = Instant::now();
    }

    /// Notes how long one kind of work took in all, inside other steps.
    pub fn note(&mut self, name: &'static str, took: Duration) {
        self.notes.push((name, took));
    }

    /// The line for the log, when the frame was slow.
    pub fn slow_line(&self, what: &str) -> Option<String> {
        let took = self.started.elapsed();
        (took >= SLOW).then(|| self.line(what, took))
    }

    fn line(&self, what: &str, took: Duration) -> String {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        let mut before = self.at_start;
        let mut parts = Vec::new();
        for step in &self.steps {
            let mut part = format!("{} {:.0} ms", step.name, ms(step.took));
            if let Some(memory) = step.memory {
                let faults =
                    before.map_or(0, |b| memory.major_faults.saturating_sub(b.major_faults));
                part.push_str(&format!(
                    " [{} MB in memory, {} MB swapped, {faults} major faults]",
                    memory.resident_kb / 1024,
                    memory.swap_kb / 1024
                ));
                before = Some(memory);
            }
            parts.push(part);
        }
        for (name, time) in &self.notes {
            parts.push(format!("of that {name} {:.0} ms", ms(*time)));
        }
        format!(
            "perf: {what} in steps, {:.0} ms: {}",
            ms(took),
            parts.join(", ")
        )
    }
}

/// Runs `work` and adds the time it took to `total`.
pub fn timed<R>(total: &mut Duration, work: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let made = work();
    *total += started.elapsed();
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str =
        "Name:\topen hero\nVmPeak:\t 9000 kB\nVmRSS:\t 4096 kB\nVmSwap:\t 2048 kB\n";
    const STAT: &str = "17 (open (h) ero) S 1 2 3 4 5 6 700 8 91 10 11 12";

    #[test]
    fn the_memory_is_read_from_the_two_files() {
        assert_eq!(
            Memory::parse(STATUS, STAT),
            Some(Memory {
                resident_kb: 4096,
                swap_kb: 2048,
                major_faults: 91,
            })
        );
        assert_eq!(Memory::parse("", STAT), None);
        assert_eq!(Memory::parse(STATUS, ""), None);
    }

    #[test]
    fn a_line_names_each_step_with_its_own_faults() {
        let memory = |major_faults| {
            Some(Memory {
                resident_kb: 3 * 1024,
                swap_kb: 1024,
                major_faults,
            })
        };
        let mut marks = LoadMarks::new();
        marks.at_start = memory(10);
        marks.steps = vec![
            Step {
                name: "levels",
                took: Duration::from_millis(20),
                memory: memory(15),
            },
            Step {
                name: "walls",
                took: Duration::from_millis(5),
                memory: memory(15),
            },
        ];
        marks.note("sky materials", Duration::from_millis(3));
        assert_eq!(
            marks.line("a frame", Duration::from_millis(25)),
            "perf: a frame in steps, 25 ms: \
             levels 20 ms [3 MB in memory, 1 MB swapped, 5 major faults], \
             walls 5 ms [3 MB in memory, 1 MB swapped, 0 major faults], \
             of that sky materials 3 ms"
        );
    }

    #[test]
    fn a_short_frame_gives_no_line() {
        let mut marks = LoadMarks::new();
        marks.mark("nothing");
        assert_eq!(marks.slow_line("a frame"), None);
    }
}
