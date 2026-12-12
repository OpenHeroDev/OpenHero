//! A measuring tool for memory: with `OPENHERO_ALLOC_PROBE=<file>`, every
//! allocation of 64 KB or more is remembered with the call stack that made
//! it, and the file gets, every 10 s and whenever the total grows past its
//! last peak by 256 MB, the call sites holding the most live memory (with
//! the total of smaller allocations beside them). Off unless the variable is
//! set, and then only the program's own allocations through the global
//! allocator are counted (not the graphics driver's). Windows only.

use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// The program's allocator: mimalloc, counted when the probe is on.
pub(crate) struct Allocator;

static ON: AtomicBool = AtomicBool::new(false);
static SMALL: AtomicI64 = AtomicI64::new(0);
const BIG: usize = 64 * 1024;

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { mimalloc::MiMalloc.alloc(layout) };
        if ON.load(Ordering::Relaxed) && !p.is_null() {
            imp::added(p, layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) };
        if ON.load(Ordering::Relaxed) && !p.is_null() {
            imp::added(p, layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Ordering::Relaxed) {
            imp::removed(ptr, layout.size());
        }
        unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { mimalloc::MiMalloc.realloc(ptr, layout, new_size) };
        if ON.load(Ordering::Relaxed) && !p.is_null() {
            imp::removed(ptr, layout.size());
            imp::added(p, new_size);
        }
        p
    }
}

/// Turns the probe on when `OPENHERO_ALLOC_PROBE` names a file. Called
/// first thing in `main`.
pub(crate) fn init() {
    let Some(path) = std::env::var_os("OPENHERO_ALLOC_PROBE") else {
        return;
    };
    if imp::start(std::path::PathBuf::from(path)) {
        ON.store(true, Ordering::Relaxed);
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn added(_: *mut u8, size: usize) {
        super::SMALL.fetch_add(size as i64, super::Ordering::Relaxed);
    }
    pub fn removed(_: *mut u8, size: usize) {
        super::SMALL.fetch_sub(size as i64, super::Ordering::Relaxed);
    }
    pub fn start(_: std::path::PathBuf) -> bool {
        false
    }
}

#[cfg(windows)]
mod imp {
    use super::{BIG, Ordering, SMALL};
    use std::io::Write;
    use std::sync::atomic::AtomicBool;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn RtlCaptureStackBackTrace(skip: u32, n: u32, out: *mut usize, hash: *mut u32) -> u16;
    }

    const FRAMES: usize = 24;
    const LIVE: usize = 1 << 19;
    const SITES: usize = 1 << 14;

    #[derive(Clone, Copy)]
    struct Live {
        ptr: usize,
        size: usize,
        site: u32,
    }

    #[derive(Clone, Copy)]
    struct Site {
        hash: u32,
        used: bool,
        frames: [usize; FRAMES],
        live: i64,
        count: i64,
    }

    const EMPTY_LIVE: Live = Live {
        ptr: 0,
        size: 0,
        site: 0,
    };
    const EMPTY_SITE: Site = Site {
        hash: 0,
        used: false,
        frames: [0; FRAMES],
        live: 0,
        count: 0,
    };
    // A tombstone keeps probe chains intact after a removal.
    const GONE: usize = 1;

    struct Tables {
        live: [Live; LIVE],
        sites: [Site; SITES],
        big: i64,
    }

    static LOCK: AtomicBool = AtomicBool::new(false);
    static mut TABLES: Tables = Tables {
        live: [EMPTY_LIVE; LIVE],
        sites: [EMPTY_SITE; SITES],
        big: 0,
    };
    static mut COPY: [Site; SITES] = [EMPTY_SITE; SITES];

    fn lock() {
        while LOCK
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
    }

    fn unlock() {
        LOCK.store(false, Ordering::Release);
    }

    fn slot(ptr: usize) -> usize {
        (ptr >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - 19)
    }

    pub fn added(p: *mut u8, size: usize) {
        if size < BIG {
            SMALL.fetch_add(size as i64, Ordering::Relaxed);
            return;
        }
        let mut frames = [0usize; FRAMES];
        let mut hash = 0u32;
        unsafe { RtlCaptureStackBackTrace(2, FRAMES as u32, frames.as_mut_ptr(), &mut hash) };
        lock();
        // SAFETY: the tables are only touched while `LOCK` is held.
        let t = unsafe { &mut *std::ptr::addr_of_mut!(TABLES) };
        let mut s = hash as usize % SITES;
        let mut tries = 0;
        while t.sites[s].used && (t.sites[s].hash != hash || t.sites[s].frames != frames) {
            s = (s + 1) % SITES;
            tries += 1;
            if tries >= SITES {
                break;
            }
        }
        if tries < SITES {
            let site = &mut t.sites[s];
            if !site.used {
                site.used = true;
                site.hash = hash;
                site.frames = frames;
            }
            site.live += size as i64;
            site.count += 1;
            t.big += size as i64;
            let mut i = slot(p as usize);
            for _ in 0..LIVE {
                let e = t.live[i].ptr;
                if e == 0 || e == GONE {
                    t.live[i] = Live {
                        ptr: p as usize,
                        size,
                        site: s as u32,
                    };
                    break;
                }
                i = (i + 1) % LIVE;
            }
        }
        unlock();
    }

    pub fn removed(p: *mut u8, size: usize) {
        if size < BIG {
            SMALL.fetch_sub(size as i64, Ordering::Relaxed);
            return;
        }
        lock();
        // SAFETY: as in `added`.
        let t = unsafe { &mut *std::ptr::addr_of_mut!(TABLES) };
        let mut i = slot(p as usize);
        for _ in 0..LIVE {
            let e = t.live[i];
            if e.ptr == 0 {
                break;
            }
            if e.ptr == p as usize {
                let site = &mut t.sites[e.site as usize];
                site.live -= e.size as i64;
                site.count -= 1;
                t.big -= e.size as i64;
                t.live[i] = Live {
                    ptr: GONE,
                    size: 0,
                    site: 0,
                };
                break;
            }
            i = (i + 1) % LIVE;
        }
        unlock();
    }

    pub fn start(path: std::path::PathBuf) -> bool {
        let Ok(file) = std::fs::File::create(&path) else {
            return false;
        };
        std::thread::Builder::new()
            .name("alloc probe".into())
            .spawn(move || run(std::io::BufWriter::new(file)))
            .is_ok()
    }

    fn run(mut out: std::io::BufWriter<std::fs::File>) {
        let t0 = std::time::Instant::now();
        let mut peak = 0i64;
        let mut last = std::time::Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let small = SMALL.load(Ordering::Relaxed);
            lock();
            // SAFETY: as in `added`; the copy is only used by this thread.
            let big = unsafe {
                let t = &*std::ptr::addr_of!(TABLES);
                (*std::ptr::addr_of_mut!(COPY)).copy_from_slice(&t.sites);
                t.big
            };
            unlock();
            let total = big + small;
            let regular = last.elapsed().as_secs() >= 10;
            if total > peak + (256 << 20) || regular {
                peak = peak.max(total);
                last = std::time::Instant::now();
                // SAFETY: only this thread reads or writes the copy.
                let sites = unsafe { &*std::ptr::addr_of!(COPY) };
                report(&mut out, t0, big, small, sites);
            }
        }
    }

    fn boring(name: &str) -> bool {
        let n = name.split('!').nth(1).unwrap_or(name);
        n.starts_with("alloc::")
            || n.starts_with("core::")
            || n.starts_with("std::")
            || n.starts_with("hashbrown::")
            || n.starts_with("openhero::alloc_probe")
            || n.starts_with("__rust")
            || n.starts_with("mi_")
            || n.starts_with("_mi_")
            || n.contains("RtlCaptureStackBackTrace")
    }

    fn report(
        out: &mut impl Write,
        t0: std::time::Instant,
        big: i64,
        small: i64,
        sites: &[Site],
    ) {
        let mb = |b: i64| b as f64 / (1 << 20) as f64;
        let _ = writeln!(
            out,
            "== {:.1}s: {:.0} MB live in allocations of 64 KB or more, {:.0} MB in smaller ones",
            t0.elapsed().as_secs_f64(),
            mb(big),
            mb(small)
        );
        // Sites folded by their first frames outside the allocator.
        let mut folded: std::collections::HashMap<String, (i64, i64)> = Default::default();
        for s in sites.iter().filter(|s| s.used && s.live > 0) {
            let mut names = Vec::new();
            for &pc in s.frames.iter().take_while(|&&pc| pc != 0) {
                let name = crate::stall_probe::symbol(pc as u64 - 1);
                if boring(&name) && names.is_empty() {
                    continue;
                }
                if names.last() != Some(&name) {
                    names.push(name);
                }
                if names.len() >= 7 {
                    break;
                }
            }
            let e = folded.entry(names.join(" < ")).or_default();
            e.0 += s.live;
            e.1 += s.count;
        }
        let mut v: Vec<_> = folded.into_iter().collect();
        v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        for (k, (live, count)) in v.iter().take(40) {
            let _ = writeln!(out, "{:8.1} MB {count:7}  {k}", mb(*live));
        }
        let _ = out.flush();
    }
}
