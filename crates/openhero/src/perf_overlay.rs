//! Optional on-screen performance overlay showing FPS, frame time, CPU,
//! RAM, and GPU/VRAM usage. Toggled with `Ctrl+Shift+F` and saved in
//! `gameplay.txt` (`show_perf_overlay`).

use std::thread::JoinHandle;
use std::time::Duration;

use bevy::prelude::*;

use crate::{Game, config};

#[derive(Component)]
pub(crate) struct PerfOverlayRoot;

#[derive(Component)]
pub(crate) struct PerfOverlayText;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GpuSample {
    pub util_pct: u32,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
    /// What the graphics card has of the computer's own memory. A Steam Deck
    /// sets only 1 GB aside for it, so most of what the game draws is here.
    pub shared_mb: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CpuTicks {
    proc_ticks: u64,
    sys_total: u64,
    sys_idle: u64,
}

#[derive(Default)]
pub(crate) struct PerfOverlayState {
    accum_secs: f64,
    accum_frames: u64,
    prev_cpu: Option<CpuTicks>,
    last_gpu_poll_secs: f64,
    gpu_sample: Option<GpuSample>,
    gpu_task: Option<JoinHandle<Option<GpuSample>>>,
    last_text: String,
}

/// Toggles the performance overlay when the user presses `Ctrl+Shift+F` and
/// persists the choice to `gameplay.txt`.
pub(crate) fn toggle_perf_overlay(keys: Res<ButtonInput<KeyCode>>, mut game: ResMut<Game>) {
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if ctrl && shift && keys.just_pressed(KeyCode::KeyF) {
        game.menu.gameplay.graphics.show_perf_overlay =
            !game.menu.gameplay.graphics.show_perf_overlay;
        config::save_gameplay(&mut game);
    }
}

/// Lazily spawns the top-left performance overlay and updates its metrics at
/// a 0.5 s cadence when enabled. Does no `/proc` or GPU polling while hidden.
pub(crate) fn update_perf_overlay(
    mut commands: Commands,
    time: Res<Time<Real>>,
    game: Res<Game>,
    mut state: Local<PerfOverlayState>,
    mut roots: Query<&mut Visibility, With<PerfOverlayRoot>>,
    mut texts: Query<&mut Text, With<PerfOverlayText>>,
) {
    let enabled = game.menu.gameplay.graphics.show_perf_overlay;

    let Ok(mut root_vis) = roots.single_mut() else {
        let vis = if enabled {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        commands
            .spawn((
                PerfOverlayRoot,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(12.0),
                    top: Val::Px(12.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.07, 0.10, 0.78)),
                GlobalZIndex(9000),
                vis,
            ))
            .with_children(|parent| {
                parent.spawn((
                    PerfOverlayText,
                    Text::new("FPS: --"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.92, 0.96, 0.92)),
                ));
            });
        return;
    };

    if !enabled {
        if *root_vis != Visibility::Hidden {
            *root_vis = Visibility::Hidden;
        }
        state.accum_secs = 0.0;
        state.accum_frames = 0;
        state.prev_cpu = None;
        state.gpu_task = None;
        return;
    }

    if *root_vis != Visibility::Visible {
        *root_vis = Visibility::Visible;
    }

    if state.gpu_task.as_ref().is_some_and(JoinHandle::is_finished)
        && let Some(task) = state.gpu_task.take()
        && let Ok(Some(sample)) = task.join()
    {
        state.gpu_sample = Some(sample);
    }

    let now = time.elapsed_secs_f64();
    if state.gpu_task.is_none()
        && (state.last_gpu_poll_secs == 0.0 || now - state.last_gpu_poll_secs >= 1.0)
    {
        state.last_gpu_poll_secs = now;
        // A thread of its own: a sample takes a while.
        state.gpu_task = std::thread::Builder::new()
            .name("gpu load".into())
            .spawn(sample_gpu)
            .ok();
    }

    state.accum_secs += time.delta_secs_f64();
    state.accum_frames += 1;
    if state.accum_secs < 0.5 {
        return;
    }

    let fps = state.accum_frames as f64 / state.accum_secs;
    let avg_ms = (state.accum_secs * 1000.0) / state.accum_frames.max(1) as f64;
    state.accum_secs = 0.0;
    state.accum_frames = 0;

    let (proc_cpu, sys_cpu) = sample_cpu(&mut state.prev_cpu);
    let (proc_ram_gb, sys_used_gb, sys_total_gb) = sample_memory();

    let cpu_str = match (proc_cpu, sys_cpu) {
        (Some(p), Some(s)) => format!("CPU: {p:.0}% (sys {s:.0}%)"),
        _ => "CPU: --".to_string(),
    };
    let ram_str = match (proc_ram_gb, sys_used_gb, sys_total_gb) {
        (Some(p), Some(u), Some(t)) => format!("RAM: {p:.2} GB (sys {u:.1}/{t:.1} GB)"),
        (Some(p), _, _) => format!("RAM: {p:.2} GB"),
        _ => "RAM: --".to_string(),
    };
    let gpu_str = state
        .gpu_sample
        .map_or("GPU: --".to_string(), |g| gpu_line(&g));

    let formatted = format!("FPS: {fps:.1} ({avg_ms:.1} ms)\n{cpu_str}  {ram_str}\n{gpu_str}");
    if formatted != state.last_text {
        state.last_text = formatted.clone();
        if let Ok(mut text) = texts.single_mut() {
            text.0 = formatted;
        }
    }
}

fn gpu_line(g: &GpuSample) -> String {
    let mut line = format!("GPU: {}%", g.util_pct);
    if g.vram_total_mb > 0 {
        line += &format!(
            "  VRAM: {:.2}/{:.1} GB",
            g.vram_used_mb as f64 / 1024.0,
            g.vram_total_mb as f64 / 1024.0
        );
    }
    if g.shared_mb > 0 {
        line += &format!(" (+{:.2} GB shared)", g.shared_mb as f64 / 1024.0);
    }
    line
}

fn sample_cpu(prev: &mut Option<CpuTicks>) -> (Option<f64>, Option<f64>) {
    let Some(proc_ticks) = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| parse_proc_stat_ticks(&s))
    else {
        return (None, None);
    };
    let Some((sys_total, sys_idle)) = std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| parse_sys_stat_ticks(&s))
    else {
        return (None, None);
    };

    let current = CpuTicks {
        proc_ticks,
        sys_total,
        sys_idle,
    };
    let Some(old) = prev.replace(current) else {
        return (None, None);
    };

    let d_total = sys_total.saturating_sub(old.sys_total);
    if d_total == 0 {
        return (None, None);
    }
    let d_proc = proc_ticks.saturating_sub(old.proc_ticks);
    let d_idle = sys_idle.saturating_sub(old.sys_idle);
    let proc_pct = (d_proc as f64 / d_total as f64) * 100.0;
    let sys_pct = (d_total.saturating_sub(d_idle) as f64 / d_total as f64) * 100.0;
    (
        Some(proc_pct.clamp(0.0, 100.0)),
        Some(sys_pct.clamp(0.0, 100.0)),
    )
}

fn sample_memory() -> (Option<f64>, Option<f64>, Option<f64>) {
    let proc_gb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| parse_vm_rss_kb(&s))
        .map(|kb| kb as f64 / (1024.0 * 1024.0));
    let (sys_used_gb, sys_total_gb) = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_meminfo_kb(&s))
        .map(|(total_kb, avail_kb)| {
            let used_kb = total_kb.saturating_sub(avail_kb);
            (
                Some(used_kb as f64 / (1024.0 * 1024.0)),
                Some(total_kb as f64 / (1024.0 * 1024.0)),
            )
        })
        .unwrap_or((None, None));
    (proc_gb, sys_used_gb, sys_total_gb)
}

fn sample_gpu() -> Option<GpuSample> {
    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        && output.status.success()
        && let Ok(text) = std::str::from_utf8(&output.stdout)
        && let Some(sample) = parse_nvidia_smi_csv(text)
    {
        return Some(sample);
    }

    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    entries
        .flatten()
        .find_map(|entry| sample_amd(&entry.path().join("device"), READING_GAP))
}

/// How often the load is read for one sample, and how far apart. The number is
/// the load of that very moment. Read once on a Steam Deck it is mostly 0 or
/// 100, whatever the game is doing.
const READINGS: u32 = 15;
const READING_GAP: Duration = Duration::from_millis(40);

fn sample_amd(dev: &std::path::Path, gap: Duration) -> Option<GpuSample> {
    let number = |file: &str| -> Option<u64> {
        std::fs::read_to_string(dev.join(file))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let mut sum = number("gpu_busy_percent")?;
    let mut read = 1;
    for _ in 1..READINGS {
        std::thread::sleep(gap);
        if let Some(busy) = number("gpu_busy_percent") {
            sum += busy;
            read += 1;
        }
    }
    let mb = |file| number(file).unwrap_or(0) / (1024 * 1024);
    Some(GpuSample {
        util_pct: (sum / read) as u32,
        vram_used_mb: mb("mem_info_vram_used"),
        vram_total_mb: mb("mem_info_vram_total"),
        shared_mb: mb("mem_info_gtt_used"),
    })
}

pub(crate) fn parse_nvidia_smi_csv(text: &str) -> Option<GpuSample> {
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let mut parts = line.split(',').map(str::trim);
    let util_pct = parts.next()?.parse::<u32>().ok()?;
    let vram_used_mb = parts.next()?.parse::<u64>().ok()?;
    let vram_total_mb = parts.next()?.parse::<u64>().ok()?;
    Some(GpuSample {
        util_pct,
        vram_used_mb,
        vram_total_mb,
        shared_mb: 0,
    })
}

pub(crate) fn parse_proc_stat_ticks(stat: &str) -> Option<u64> {
    let rparen = stat.rfind(')')?;
    let rest = stat.get(rparen + 1..)?.trim_start();
    let mut fields = rest.split_whitespace();
    // Fields after `')'` start at index 0 = state (`R`/`S`), so utime is 11
    // and stime is 12.
    let utime = fields.nth(11)?.parse::<u64>().ok()?;
    let stime = fields.next()?.parse::<u64>().ok()?;
    Some(utime + stime)
}

pub(crate) fn parse_sys_stat_ticks(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let total: u64 = nums.iter().sum();
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

pub(crate) fn parse_vm_rss_kb(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok()
}

pub(crate) fn parse_meminfo_kb(meminfo: &str) -> Option<(u64, u64)> {
    let mut total = None;
    let mut avail = None;
    for line in meminfo.lines() {
        if line.starts_with("MemTotal:") {
            total = line.split_whitespace().nth(1).and_then(|s| s.parse().ok());
        } else if line.starts_with("MemAvailable:") {
            avail = line.split_whitespace().nth(1).and_then(|s| s.parse().ok());
        }
        if total.is_some() && avail.is_some() {
            break;
        }
    }
    Some((total?, avail?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_csv_output() {
        let sample = parse_nvidia_smi_csv("47, 2310, 12288\n").unwrap();
        assert_eq!(
            sample,
            GpuSample {
                util_pct: 47,
                vram_used_mb: 2310,
                vram_total_mb: 12288,
                shared_mb: 0,
            }
        );
        assert_eq!(parse_nvidia_smi_csv("invalid"), None);
    }

    #[test]
    fn parses_proc_stat_with_spaces_in_comm() {
        let line = "1234 (open hero) S 1 1234 1234 0 -1 4194304 100 0 0 0 420 80 0 0 20 0 8 0";
        assert_eq!(parse_proc_stat_ticks(line), Some(500));
    }

    #[test]
    fn parses_sys_stat_cpu_line() {
        let stat = "cpu  1000 20 300 4000 50 0 10 0 0 0\ncpu0 500 10 150 2000 25 0 5 0 0 0\n";
        assert_eq!(parse_sys_stat_ticks(stat), Some((5380, 4050)));
    }

    #[test]
    fn parses_proc_status_and_meminfo() {
        let status = "Name:\topenhero\nVmSize:\t5000000 kB\nVmRSS:\t2097152 kB\n";
        assert_eq!(parse_vm_rss_kb(status), Some(2_097_152));
        let meminfo = "MemTotal:       32768000 kB\nMemFree:         4000000 kB\nMemAvailable:   24000000 kB\n";
        assert_eq!(parse_meminfo_kb(meminfo), Some((32_768_000, 24_000_000)));
    }

    #[test]
    fn a_steam_decks_memory_is_read_and_shown() {
        let dev = std::env::temp_dir().join(format!("openhero_gpu_{}", std::process::id()));
        std::fs::create_dir_all(&dev).unwrap();
        assert_eq!(sample_amd(&dev, Duration::ZERO), None);
        let mb: u64 = 1024 * 1024;
        for (file, value) in [
            ("gpu_busy_percent", 40),
            ("mem_info_vram_used", 963 * mb),
            ("mem_info_vram_total", 1024 * mb),
            ("mem_info_gtt_used", 3584 * mb),
        ] {
            std::fs::write(dev.join(file), format!("{value}\n")).unwrap();
        }
        let sample = sample_amd(&dev, Duration::ZERO).unwrap();
        std::fs::remove_dir_all(&dev).unwrap();
        assert_eq!(
            gpu_line(&sample),
            "GPU: 40%  VRAM: 0.94/1.0 GB (+3.50 GB shared)"
        );
    }
}
