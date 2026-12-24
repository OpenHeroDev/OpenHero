//! A measuring tool for slow frames: with `OPENHERO_STALL_PROBE=<file>`, a
//! thread samples the main and render threads' call stacks every
//! millisecond (every other thread's every 10 ms) and, for each frame
//! longer than `OPENHERO_STALL_MS` (default 60), writes to the file where
//! each thread was, how much CPU it used in that frame (user and kernel),
//! and how many page faults the process took. A thread that used little CPU
//! was waiting; the stack says on what. Off unless the variable is set.
//! With `OPENHERO_STALL_THREAD=<name>;<name>` (parts of thread names) it
//! also samples those threads every millisecond and writes, every ten
//! seconds, which functions each was in: by themselves, and with all they
//! call.
//! Windows only.

use bevy::prelude::*;

/// Adds the frame marks and the render thread's registration when the
/// probe is on.
pub(crate) struct StallProbePlugin;

impl Plugin for StallProbePlugin {
    fn build(&self, app: &mut App) {
        if !enabled() {
            return;
        }
        imp::start();
        app.add_systems(Last, mark_frame);
    }

    fn finish(&self, app: &mut App) {
        if !enabled() {
            return;
        }
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.add_systems(bevy::render::Render, register_render_thread);
        }
    }
}

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OPENHERO_STALL_PROBE").is_some())
}

fn mark_frame(mut last: Local<Option<std::time::Instant>>) {
    let now = std::time::Instant::now();
    if let Some(prev) = *last {
        imp::frame(prev, now);
    }
    *last = Some(now);
}

/// Runs on the render thread itself (a non-send system runs on the thread
/// that runs its schedule).
fn register_render_thread(_here: bevy::ecs::system::NonSendMarker, mut done: Local<bool>) {
    if !*done {
        *done = true;
        imp::hot_thread("render");
    }
}

/// The function holding `pc`, as `module!name` (a measuring aid shared with
/// the allocation probe).
#[allow(dead_code)]
pub(crate) fn symbol(pc: u64) -> String {
    imp::symbol(pc)
}

#[cfg(not(windows))]
mod imp {
    #[allow(dead_code)]
    pub fn symbol(pc: u64) -> String {
        format!("{pc:#x}")
    }
    pub fn start() {}
    pub fn frame(_: std::time::Instant, _: std::time::Instant) {}
    pub fn hot_thread(_: &'static str) {}
}

#[cfg(windows)]
mod imp {
    use std::collections::{HashMap, VecDeque};
    use std::io::Write;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    type Handle = isize;

    #[allow(dead_code)]
    #[repr(C)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        tid: u32,
        pid: u32,
        base_pri: i32,
        delta_pri: i32,
        flags: u32,
    }

    #[allow(dead_code)]
    #[repr(C)]
    #[derive(Default)]
    struct MemCounters {
        cb: u32,
        page_faults: u32,
        rest: [usize; 8],
    }

    #[allow(dead_code)]
    #[repr(C)]
    #[derive(Default)]
    struct ThreadBasic {
        exit_status: i32,
        teb: usize,
        client: [usize; 2],
        affinity: usize,
        priority: i32,
        base_priority: i32,
    }

    #[repr(C, align(16))]
    struct Context([u8; 1232]);

    const OFF_FLAGS: usize = 0x30;
    const OFF_RSP: usize = 0x98;
    const OFF_RBP: usize = 0xA0;
    const OFF_RIP: usize = 0xF8;

    impl Context {
        fn get(&self, off: usize) -> u64 {
            u64::from_le_bytes(self.0[off..off + 8].try_into().unwrap())
        }
        fn set(&mut self, off: usize, v: u64) {
            self.0[off..off + 8].copy_from_slice(&v.to_le_bytes());
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn SuspendThread(h: Handle) -> u32;
        fn ResumeThread(h: Handle) -> u32;
        fn GetThreadContext(h: Handle, ctx: *mut Context) -> i32;
        fn GetThreadTimes(h: Handle, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        fn GetProcessTimes(h: Handle, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(h: Handle, c: *mut MemCounters, cb: u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Thread32First(snap: Handle, e: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snap: Handle, e: *mut ThreadEntry32) -> i32;
        fn RtlLookupFunctionEntry(pc: u64, base: *mut u64, history: *mut u8) -> *mut u8;
        fn RtlVirtualUnwind(
            kind: u32,
            base: u64,
            pc: u64,
            entry: *mut u8,
            ctx: *mut Context,
            handler_data: *mut *mut u8,
            establisher: *mut u64,
            pointers: *mut u8,
        ) -> *mut u8;
        fn GetThreadDescription(h: Handle, out: *mut *mut u16) -> i32;
        fn LocalFree(p: *mut u16) -> *mut u8;
        fn GetModuleHandleExW(flags: u32, addr: *const u16, out: *mut Handle) -> i32;
        fn GetModuleFileNameW(m: Handle, buf: *mut u16, n: u32) -> u32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationThread(
            h: Handle,
            class: u32,
            info: *mut ThreadBasic,
            len: u32,
            ret: *mut u32,
        ) -> i32;
    }

    #[link(name = "dbghelp")]
    unsafe extern "system" {
        fn SymSetOptions(o: u32) -> u32;
        fn SymInitializeW(p: Handle, path: *const u16, invade: i32) -> i32;
        fn SymRefreshModuleList(p: Handle) -> i32;
        fn SymFromAddr(p: Handle, addr: u64, disp: *mut u64, info: *mut u8) -> i32;
    }

    const DEPTH: usize = 40;

    struct Sample {
        at: Instant,
        tid: u32,
        cpu: (u64, u64),
        n: u8,
        pcs: [u64; DEPTH],
    }

    struct Thread {
        tid: u32,
        handle: Handle,
        name: String,
        stack_high: u64,
        hot: bool,
        seen: bool,
    }

    struct Shared {
        hot: Vec<(u32, &'static str)>,
        frames: Vec<(Instant, Instant)>,
    }

    static SHARED: Mutex<Shared> = Mutex::new(Shared {
        hot: Vec::new(),
        frames: Vec::new(),
    });

    pub fn hot_thread(name: &'static str) {
        let tid = unsafe { GetCurrentThreadId() };
        SHARED.lock().unwrap().hot.push((tid, name));
    }

    pub fn frame(start: Instant, end: Instant) {
        static LIMIT: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        let limit = *LIMIT.get_or_init(|| {
            std::env::var("OPENHERO_STALL_MS")
                .ok()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(60.0)
        });
        if (end - start).as_secs_f64() * 1000.0 >= limit {
            SHARED.lock().unwrap().frames.push((start, end));
        }
    }

    pub fn start() {
        hot_thread("main");
        let path = std::env::var_os("OPENHERO_STALL_PROBE").unwrap();
        std::thread::Builder::new()
            .name("stall probe".into())
            .spawn(move || run(std::path::PathBuf::from(path)))
            .ok();
    }

    fn thread_name(h: Handle) -> String {
        let mut p: *mut u16 = std::ptr::null_mut();
        unsafe {
            if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                LocalFree(p);
                return s;
            }
        }
        String::new()
    }

    fn stack_high(h: Handle) -> u64 {
        let mut info = ThreadBasic::default();
        let mut ret = 0;
        unsafe {
            if NtQueryInformationThread(
                h,
                0,
                &mut info,
                std::mem::size_of::<ThreadBasic>() as u32,
                &mut ret,
            ) != 0
                || info.teb == 0
            {
                return 0;
            }
            *((info.teb + 8) as *const u64)
        }
    }

    fn cpu(h: Handle) -> (u64, u64) {
        let (mut c, mut e, mut k, mut u) = (0, 0, 0, 0);
        unsafe { GetThreadTimes(h, &mut c, &mut e, &mut k, &mut u) };
        (u, k)
    }

    fn refresh(threads: &mut Vec<Thread>, me: u32) {
        let hot: Vec<(u32, &'static str)> = SHARED.lock().unwrap().hot.clone();
        for t in threads.iter_mut() {
            t.seen = false;
        }
        unsafe {
            let snap = CreateToolhelp32Snapshot(4, 0);
            if snap == -1 {
                return;
            }
            let pid = GetCurrentProcessId();
            let mut e = ThreadEntry32 {
                size: std::mem::size_of::<ThreadEntry32>() as u32,
                usage: 0,
                tid: 0,
                pid: 0,
                base_pri: 0,
                delta_pri: 0,
                flags: 0,
            };
            let mut ok = Thread32First(snap, &mut e);
            while ok != 0 {
                if e.pid == pid && e.tid != me {
                    if let Some(t) = threads.iter_mut().find(|t| t.tid == e.tid) {
                        t.seen = true;
                    } else {
                        let h = OpenThread(0x2 | 0x8 | 0x40 | 0x800, 0, e.tid);
                        if h != 0 {
                            let mut name = thread_name(h);
                            if name.is_empty() {
                                name = format!("tid{}", e.tid);
                            }
                            threads.push(Thread {
                                tid: e.tid,
                                handle: h,
                                name,
                                stack_high: stack_high(h),
                                hot: false,
                                seen: true,
                            });
                        }
                    }
                }
                ok = Thread32Next(snap, &mut e);
            }
            CloseHandle(snap);
        }
        threads.retain(|t| {
            if !t.seen {
                unsafe { CloseHandle(t.handle) };
            }
            t.seen
        });
        for t in threads.iter_mut() {
            if let Some((_, name)) = hot.iter().find(|(tid, _)| *tid == t.tid) {
                t.hot = true;
                t.name = (*name).to_string();
            }
        }
    }

    /// Suspends the thread only long enough to copy its registers and the
    /// used part of its stack; the walk runs on the copy.
    fn sample(t: &Thread, buf: &mut [u8]) -> Option<Sample> {
        let mut ctx = Context([0; 1232]);
        let flags: u32 = 0x0010_0003;
        ctx.0[OFF_FLAGS..OFF_FLAGS + 4].copy_from_slice(&flags.to_le_bytes());
        let len;
        let rsp;
        unsafe {
            if SuspendThread(t.handle) == u32::MAX {
                return None;
            }
            if GetThreadContext(t.handle, &mut ctx) == 0 {
                ResumeThread(t.handle);
                return None;
            }
            rsp = ctx.get(OFF_RSP);
            len = if t.stack_high > rsp {
                ((t.stack_high - rsp) as usize).min(buf.len() - 64 * 1024)
            } else {
                0
            };
            if len > 0 {
                std::ptr::copy_nonoverlapping(rsp as *const u8, buf.as_mut_ptr(), len);
            }
            ResumeThread(t.handle);
        }
        let cpu = cpu(t.handle);
        let mut s = Sample {
            at: Instant::now(),
            tid: t.tid,
            cpu,
            n: 0,
            pcs: [0; DEPTH],
        };
        let base = buf.as_ptr() as u64;
        let delta = base.wrapping_sub(rsp);
        let high = t.stack_high;
        let in_copy = |p: u64| p >= base && p + 8 <= base + len as u64;
        let translate = |p: u64| {
            if p >= rsp && p < high {
                p.wrapping_add(delta)
            } else {
                p
            }
        };
        ctx.set(OFF_RSP, base);
        let mut n = 0;
        while n < DEPTH {
            let pc = ctx.get(OFF_RIP);
            if pc == 0 {
                break;
            }
            s.pcs[n] = pc;
            n += 1;
            ctx.set(OFF_RBP, translate(ctx.get(OFF_RBP)));
            let mut image = 0u64;
            let entry = unsafe { RtlLookupFunctionEntry(pc, &mut image, std::ptr::null_mut()) };
            if entry.is_null() {
                let sp = ctx.get(OFF_RSP);
                if !in_copy(sp) {
                    break;
                }
                let ret = unsafe { *(sp as *const u64) };
                ctx.set(OFF_RIP, ret);
                ctx.set(OFF_RSP, sp + 8);
            } else {
                let mut data = std::ptr::null_mut();
                let mut est = 0u64;
                unsafe {
                    RtlVirtualUnwind(
                        0,
                        image,
                        pc,
                        entry,
                        &mut ctx,
                        &mut data,
                        &mut est,
                        std::ptr::null_mut(),
                    );
                }
            }
            let sp = ctx.get(OFF_RSP);
            if !in_copy(sp) {
                break;
            }
        }
        s.n = n as u8;
        Some(s)
    }

    static SYMBOLS: Mutex<Option<Symbols>> = Mutex::new(None);

    pub fn symbol(pc: u64) -> String {
        let mut held = SYMBOLS.lock().unwrap();
        held.get_or_insert_with(Symbols::new).name(pc)
    }

    fn refresh_symbols() {
        let mut held = SYMBOLS.lock().unwrap();
        let syms = held.get_or_insert_with(Symbols::new);
        unsafe { SymRefreshModuleList(syms.proc_) };
    }

    struct Symbols {
        names: HashMap<u64, String>,
        proc_: Handle,
        info: Vec<u64>,
    }

    impl Symbols {
        fn new() -> Self {
            let proc_ = unsafe { GetCurrentProcess() };
            // The program's symbols sit beside it (`openhero.pdb`); the
            // default search looks only in the working folder.
            let path: Option<Vec<u16>> = std::env::current_exe().ok().and_then(|exe| {
                use std::os::windows::ffi::OsStrExt;
                let dir = exe.parent()?.as_os_str().encode_wide();
                Some(dir.chain(std::iter::once(0)).collect())
            });
            unsafe {
                SymSetOptions(0x2 | 0x4);
                SymInitializeW(
                    proc_,
                    path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                    1,
                );
            }
            Symbols {
                names: HashMap::new(),
                proc_,
                info: vec![0u64; 160],
            }
        }

        fn module(pc: u64) -> String {
            let mut m: Handle = 0;
            unsafe {
                if GetModuleHandleExW(0x4 | 0x2, pc as *const u16, &mut m) == 0 {
                    return "?".into();
                }
                let mut buf = [0u16; 260];
                let n = GetModuleFileNameW(m, buf.as_mut_ptr(), 260) as usize;
                let full = String::from_utf16_lossy(&buf[..n]);
                full.rsplit(['\\', '/'])
                    .next()
                    .unwrap_or("?")
                    .trim_end_matches(".dll")
                    .trim_end_matches(".DLL")
                    .to_string()
            }
        }

        fn name(&mut self, pc: u64) -> String {
            if let Some(n) = self.names.get(&pc) {
                return n.clone();
            }
            let bytes = self.info.as_mut_ptr() as *mut u8;
            let name = unsafe {
                std::ptr::write_bytes(bytes, 0, 160 * 8);
                *(bytes as *mut u32) = 88;
                *(bytes.add(80) as *mut u32) = (160 * 8 - 88) as u32;
                let mut disp = 0u64;
                if SymFromAddr(self.proc_, pc, &mut disp, bytes) != 0 {
                    let len = *(bytes.add(76) as *const u32) as usize;
                    let raw = std::slice::from_raw_parts(bytes.add(84), len.min(160 * 8 - 88));
                    String::from_utf8_lossy(raw).into_owned()
                } else {
                    format!("{pc:#x}")
                }
            };
            let short = shorten(&name);
            let full = format!("{}!{}", Self::module(pc), short);
            self.names.insert(pc, full.clone());
            full
        }
    }

    /// Drops generic arguments and hash suffixes so stacks stay readable.
    fn shorten(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        let mut depth = 0;
        for c in name.chars() {
            match c {
                '<' => {
                    if depth == 0 {
                        out.push_str("<..>");
                    }
                    depth += 1;
                }
                '>' if depth > 0 => depth -= 1,
                _ if depth == 0 => out.push(c),
                _ => {}
            }
        }
        out
    }

    fn proc_stats() -> (u64, u64, u32) {
        let (mut c, mut e, mut k, mut u) = (0, 0, 0, 0);
        let mut m = MemCounters {
            cb: std::mem::size_of::<MemCounters>() as u32,
            ..Default::default()
        };
        unsafe {
            let p = GetCurrentProcess();
            GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u);
            K32GetProcessMemoryInfo(p, &mut m, m.cb);
        }
        (u, k, m.page_faults)
    }

    fn run(path: std::path::PathBuf) {
        let Ok(file) = std::fs::File::create(&path) else {
            return;
        };
        let mut out = std::io::BufWriter::new(file);
        let me = unsafe { GetCurrentThreadId() };
        let t0 = Instant::now();
        let mut threads: Vec<Thread> = Vec::new();
        let mut buf = vec![0u8; 512 * 1024];
        let mut ring: VecDeque<Sample> = VecDeque::new();
        let mut stats: VecDeque<(Instant, (u64, u64, u32))> = VecDeque::new();
        let mut tick: u64 = 0;
        let mut profiles: Vec<(String, Profile)> = std::env::var("OPENHERO_STALL_THREAD")
            .unwrap_or_default()
            .split(';')
            .filter(|name| !name.is_empty())
            .map(|name| (name.to_string(), Profile::default()))
            .collect();
        loop {
            if tick % 250 == 0 {
                refresh(&mut threads, me);
            }
            let all = tick % 10 == 0;
            for t in &threads {
                let profile = profiles.iter_mut().find(|(name, _)| t.name.contains(name));
                if (t.hot || all || profile.is_some())
                    && let Some(s) = sample(t, &mut buf)
                {
                    if let Some((_, profile)) = profile {
                        profile.add(&s);
                    }
                    ring.push_back(s);
                }
            }
            for (name, profile) in &mut profiles {
                if profile
                    .since
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(10))
                {
                    refresh_symbols();
                    profile.write(&mut out, name);
                    let _ = out.flush();
                    *profile = Profile::default();
                }
            }
            stats.push_back((Instant::now(), proc_stats()));
            let now = Instant::now();
            while ring
                .front()
                .is_some_and(|s| now - s.at > Duration::from_secs(5))
            {
                ring.pop_front();
            }
            while stats
                .front()
                .is_some_and(|s| now - s.0 > Duration::from_secs(5))
            {
                stats.pop_front();
            }
            let slow: Vec<(Instant, Instant)> = std::mem::take(&mut SHARED.lock().unwrap().frames);
            if !slow.is_empty() {
                refresh_symbols();
                for (a, b) in slow {
                    report(&mut out, &threads, &ring, &stats, t0, a, b);
                }
                let _ = out.flush();
            }
            tick += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// One thread's samples, gathered for ten seconds.
    #[derive(Default)]
    struct Profile {
        since: Option<Instant>,
        samples: usize,
        /// Samples that end in an address, and samples an address is in.
        alone: HashMap<u64, usize>,
        stacks: HashMap<Vec<u64>, usize>,
    }

    impl Profile {
        fn add(&mut self, s: &Sample) {
            self.since.get_or_insert(s.at);
            self.samples += 1;
            let pcs = &s.pcs[..usize::from(s.n)];
            if let Some(&first) = pcs.first() {
                *self.alone.entry(first).or_default() += 1;
            }
            *self.stacks.entry(pcs.to_vec()).or_default() += 1;
        }

        fn write(&self, out: &mut impl Write, name: &str) {
            let mut alone: HashMap<String, usize> = HashMap::new();
            for (&pc, n) in &self.alone {
                *alone.entry(symbol(pc)).or_default() += n;
            }
            let mut within: HashMap<String, usize> = HashMap::new();
            for (pcs, n) in &self.stacks {
                let names: std::collections::HashSet<String> = pcs
                    .iter()
                    .enumerate()
                    .map(|(i, &pc)| symbol(if i == 0 { pc } else { pc - 1 }))
                    .collect();
                for name in names {
                    *within.entry(name).or_default() += n;
                }
            }
            let _ = writeln!(out, "== thread {name}: {} samples", self.samples);
            for (what, counts) in [("by itself", alone), ("with what it calls", within)] {
                let _ = writeln!(out, "-- {what}");
                let mut v: Vec<_> = counts.into_iter().collect();
                v.sort_by(|x, y| y.1.cmp(&x.1));
                for (name, n) in v.iter().take(70) {
                    let share = 100.0 * *n as f64 / self.samples.max(1) as f64;
                    let _ = writeln!(out, "  {share:5.1}%  {name}");
                }
            }
        }
    }

    fn report(
        out: &mut impl Write,
        threads: &[Thread],
        ring: &VecDeque<Sample>,
        stats: &VecDeque<(Instant, (u64, u64, u32))>,
        t0: Instant,
        a: Instant,
        b: Instant,
    ) {
        let ms = (b - a).as_secs_f64() * 1000.0;
        let edge = |at: Instant| {
            stats
                .iter()
                .min_by_key(|s| if s.0 > at { s.0 - at } else { at - s.0 })
        };
        let (pa, pb) = (edge(a), edge(b));
        let (pu, pk, pf) = match (pa, pb) {
            (Some(x), Some(y)) => (
                (y.1.0.saturating_sub(x.1.0)) as f64 / 1e4,
                (y.1.1.saturating_sub(x.1.1)) as f64 / 1e4,
                y.1.2.saturating_sub(x.1.2),
            ),
            _ => (0.0, 0.0, 0),
        };
        let _ = writeln!(
            out,
            "== frame at {:.3}s took {ms:.0} ms | process cpu user {pu:.0} kernel {pk:.0} ms, page faults {pf}",
            (a - t0).as_secs_f64(),
        );
        let in_frame = |s: &&Sample| s.at >= a && s.at <= b;
        // Hot threads one by one; every other thread together.
        let mut others: HashMap<String, (usize, std::collections::BTreeSet<String>)> =
            HashMap::new();
        let mut other_cpu = (0u64, 0u64);
        let mut busy_others = 0;
        for t in threads {
            let mine: Vec<&Sample> = ring
                .iter()
                .filter(|s| s.tid == t.tid)
                .filter(in_frame)
                .collect();
            if mine.len() < 2 {
                continue;
            }
            let first = mine.first().unwrap().cpu;
            let last = mine.last().unwrap().cpu;
            let (u, k) = (
                last.0.saturating_sub(first.0),
                last.1.saturating_sub(first.1),
            );
            // A thread that was busy for a quarter of the frame or more gets
            // its own section too: its stacks are many and short-lived, so
            // in the shared list below the idle threads' waits hide them.
            let busy = (u + k) as f64 / 1e4 >= ms * 0.25;
            if t.hot || busy {
                let _ = writeln!(
                    out,
                    "-- {} : {} samples, cpu user {:.0} kernel {:.0} ms",
                    t.name,
                    mine.len(),
                    u as f64 / 1e4,
                    k as f64 / 1e4
                );
                let mut counts: HashMap<String, usize> = HashMap::new();
                for s in &mine {
                    let key = stack_key(s, 18);
                    *counts.entry(key).or_default() += 1;
                }
                let mut v: Vec<_> = counts.into_iter().collect();
                v.sort_by(|x, y| y.1.cmp(&x.1));
                for (k, c) in v.iter().take(6) {
                    let _ = writeln!(out, "   {c:4}  {k}");
                }
            } else {
                other_cpu.0 += u;
                other_cpu.1 += k;
                if u + k > 0 {
                    busy_others += 1;
                }
                for s in &mine {
                    let key = stack_key(s, 10);
                    let e = others.entry(key).or_default();
                    e.0 += 1;
                    let short: String = t.name.chars().take(14).collect();
                    e.1.insert(short);
                }
            }
        }
        let _ = writeln!(
            out,
            "-- other threads: {busy_others} used cpu, user {:.0} kernel {:.0} ms",
            other_cpu.0 as f64 / 1e4,
            other_cpu.1 as f64 / 1e4
        );
        let mut v: Vec<_> = others.into_iter().collect();
        v.sort_by(|x, y| y.1.0.cmp(&x.1.0));
        for (k, (c, names)) in v.iter().take(12) {
            let names: Vec<&String> = names.iter().take(3).collect();
            let _ = writeln!(out, "   {c:4}  [{names:?}] {k}");
        }
    }

    fn stack_key(s: &Sample, depth: usize) -> String {
        let mut parts = Vec::new();
        let mut last = String::new();
        for &pc in s.pcs[..s.n as usize].iter() {
            // A return address points after the call; one byte back is
            // inside it.
            let name = symbol(if parts.is_empty() { pc } else { pc - 1 });
            if name != last {
                parts.push(name.clone());
                last = name;
            }
            if parts.len() >= depth {
                break;
            }
        }
        parts.join(" < ")
    }
}
