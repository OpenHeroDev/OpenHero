//! Background threads run below the frame's own threads.
//!
//! The loading screen's workers (area geometry, spawner walk, looks, the
//! armory) fan out over most cores while the window keeps drawing. At the
//! same priority they took the cores from the engine's frame threads, and
//! loading-screen frames ran 100-400 ms. A worker marks its thread with
//! [`background`], and a scoped helper thread it starts takes its parent's
//! priority with [`Inherit`].

use std::sync::atomic::{AtomicBool, Ordering};

/// A thread's scheduling priority, as the OS numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inherit(i32);

#[cfg(windows)]
mod os {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn GetThreadPriority(thread: isize) -> i32;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    /// `THREAD_PRIORITY_BELOW_NORMAL`.
    pub const BELOW_NORMAL: i32 = -1;
    /// `THREAD_PRIORITY_ERROR_RETURN`.
    const ERROR: i32 = 0x7fff_ffff;
    pub fn get() -> Option<i32> {
        // SAFETY: the pseudo-handle of the calling thread is always valid.
        let p = unsafe { GetThreadPriority(GetCurrentThread()) };
        (p != ERROR).then_some(p)
    }
    pub fn is_background(priority: i32) -> bool {
        priority <= BELOW_NORMAL
    }
    pub fn set(priority: i32) {
        // SAFETY: as above; a refused priority leaves the thread as it was.
        unsafe {
            SetThreadPriority(GetCurrentThread(), priority);
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::ffi::{c_int, c_uint};
    unsafe extern "C" {
        fn getpriority(which: c_uint, who: c_uint) -> c_int;
        fn setpriority(which: c_uint, who: c_uint, nice: c_int) -> c_int;
    }
    const PRIO_PROCESS: c_uint = 0;
    /// The nice value of a background thread. A thread at 0 gets about nine
    /// times as much time as one at 10 when both want the same core.
    pub const BELOW_NORMAL: i32 = 10;
    /// Linux keeps a nice value for every thread, and 0 names the calling one.
    /// A value of -1 is also what an error returns, but no thread of ours has it.
    pub fn get() -> Option<i32> {
        // SAFETY: reads the calling thread's own nice value.
        Some(unsafe { getpriority(PRIO_PROCESS, 0) })
    }
    /// A game started at a low priority itself may be below it already.
    pub fn is_background(priority: i32) -> bool {
        priority >= BELOW_NORMAL
    }
    /// Only the way down is allowed without special rights. A refused value
    /// leaves the thread as it was. A new thread starts with its parent's.
    pub fn set(priority: i32) {
        // SAFETY: changes the calling thread's own nice value.
        unsafe {
            setpriority(PRIO_PROCESS, 0, priority);
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod os {
    pub const BELOW_NORMAL: i32 = -1;
    pub fn get() -> Option<i32> {
        None
    }
    pub fn is_background(_priority: i32) -> bool {
        false
    }
    pub fn set(_priority: i32) {}
}

/// Runs the calling thread below normal priority, so the frame's threads
/// come first.
pub fn background() {
    os::set(os::BELOW_NORMAL);
}

/// Whether the player is in the world, with no loading screen up.
static PLAYING: AtomicBool = AtomicBool::new(false);

/// Whether the player is playing, as [`set_playing`] last said.
pub fn playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

/// How many threads one background job may use while the player is playing.
const HELPERS_IN_PLAY: usize = 2;

/// Tells the background threads whether the player is playing. Behind a
/// loading screen they may use every core. In play they must leave the cores
/// to the frame.
pub fn set_playing(playing: bool) {
    PLAYING.store(playing, Ordering::Relaxed);
}

/// How many threads a job started on this thread may split into: every core,
/// or two on a background thread while the player is playing. Several such
/// jobs run at once, so each taking every core slowed the whole frame.
pub fn workers() -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    if playing() && os::get().is_some_and(os::is_background) {
        cores.min(HELPERS_IN_PLAY)
    } else {
        cores
    }
}

impl Inherit {
    /// The calling thread's priority, to hand to a thread it starts.
    pub fn here() -> Option<Self> {
        os::get().map(Self)
    }

    /// Gives the calling thread the priority taken by [`Inherit::here`].
    pub fn apply(self) {
        if os::get() != Some(self.0) {
            os::set(self.0);
        }
    }
}

/// Takes the starting thread's priority on the thread this runs on: call
/// first thing in a scoped helper thread.
pub fn inherit(from: Option<Inherit>) {
    if let Some(p) = from {
        p.apply();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn background_work_yields_to_the_frame_while_playing() {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::spawn(move || {
            set_playing(true);
            // The tests themselves may be run at a low priority.
            if !os::get().is_some_and(os::is_background) {
                assert_eq!(
                    workers(),
                    cores,
                    "the frame's own threads are not held back"
                );
            }
            background();
            assert!(
                os::get().is_some_and(os::is_background),
                "the thread's priority must change"
            );
            assert_eq!(workers(), cores.min(HELPERS_IN_PLAY));
            let here = Inherit::here();
            let helper = std::thread::spawn(move || {
                inherit(here);
                os::get()
            });
            assert_eq!(helper.join().unwrap(), os::get());
            set_playing(false);
            assert_eq!(workers(), cores, "a loading screen may use every core");
        })
        .join()
        .unwrap();
    }
}
