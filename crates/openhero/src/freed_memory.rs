//! Gives freed memory back to the system on a thread of its own.
//!
//! The allocator (mimalloc) keeps freed memory for up to a second, in case the
//! game needs it again. Then the system gets it back. The allocator does this
//! on whichever thread is the next to need or free a large block, and that is
//! often the main thread or the drawing thread.
//!
//! In a test, three other threads loaded and freed 218 MB a second. About once
//! a second, the main thread spent 1 to 3 ms on this. It was 4 to 12 ms when
//! the system had no large memory pages for the game. With this thread, no
//! allocation took more than 1.1 ms.

use std::ffi::{c_int, c_long};
use std::time::Duration;

/// How long freed memory waits at most. With a whole second, as in the
/// allocator itself, the game held more memory in the test.
const WAIT: Duration = Duration::from_millis(500);

/// The number of mimalloc's option `mi_option_purge_delay`. It says after how
/// many milliseconds any thread may give freed memory back.
const PURGE_DELAY: c_int = 15;

/// A day, so that no other thread does it. `mi_collect` gives nothing back
/// when the option is negative.
const A_DAY: c_long = 24 * 60 * 60 * 1000;

unsafe extern "C" {
    fn mi_collect(force: bool);
    fn mi_option_set(option: c_int, value: c_long);
}

/// Starts the thread. `main` calls this first.
pub(crate) fn start() {
    let thread = std::thread::Builder::new().name("freed memory".into());
    let started = thread.spawn(|| {
        loop {
            std::thread::sleep(WAIT);
            // SAFETY: any thread may call it at any time. It only gives back
            // memory that nobody uses.
            unsafe { mi_collect(true) };
        }
    });
    // Without the thread, the allocator goes on in its own way.
    if started.is_ok() {
        // SAFETY: changes one number, which the allocator reads when memory
        // is freed.
        unsafe { mi_option_set(PURGE_DELAY, A_DAY) };
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::Instant;

    unsafe extern "C" {
        fn mi_option_get(option: c_int) -> c_long;
    }

    /// How much of the `size` bytes from `start` is in memory, from 0 to 1.
    fn in_memory(start: usize, size: usize) -> f32 {
        const PAGE: usize = 4096;
        let first = start.next_multiple_of(PAGE);
        let pages = (start + size - first) / PAGE;
        let mut here = vec![0u8; pages];
        // SAFETY: `here` has a byte for each page. The call reads nothing
        // from the pages, so they may be free memory.
        let result = unsafe { libc::mincore(first as *mut _, pages * PAGE, here.as_mut_ptr()) };
        assert_eq!(result, 0, "the allocator keeps the addresses");
        here.iter().filter(|&&page| page & 1 == 1).count() as f32 / pages as f32
    }

    #[test]
    fn freed_memory_goes_back_within_seconds() {
        // SAFETY: reads a number.
        let delay = || unsafe { mi_option_get(PURGE_DELAY) };
        // Another value means that the option has another number now.
        assert_eq!(delay(), 1000);
        start();
        assert_eq!(delay(), A_DAY);

        let size = 32 << 20;
        let block = vec![1u8; size];
        let at = block.as_ptr() as usize;
        assert_eq!(in_memory(at, size), 1.0);
        drop(block);
        let freed = Instant::now();
        // Another test may take a part of the block meanwhile.
        while in_memory(at, size) > 0.5 {
            assert!(freed.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
