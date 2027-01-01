//! How fast the props of an area get their textures.
//!
//! In play, few threads work on them and each frame spends little time on it.
//! That is too slow in two cases. Behind a loading screen nobody plays, so the
//! work only makes the player wait. After a cut to another place, every prop in
//! view stands there without its textures until the work is done.

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use bevy::tasks::{AsyncComputeTaskPool, Task, TaskPool, TaskPoolBuilder};

/// How many props in view, or textures that are needed at full size, have to
/// wait at the same time before the work is hurried.
const MANY: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pace {
    #[default]
    Play,
    /// Much of what the camera sees waits at the same time.
    Hurry,
    /// A loading screen is up.
    Loading,
}

impl Pace {
    /// The pace while `waiting` things in view wait for their textures.
    pub fn now(waiting: usize) -> Self {
        Self::of(tor_vfs::priority::playing(), waiting)
    }

    fn of(playing: bool, waiting: usize) -> Self {
        match (playing, waiting) {
            (false, _) => Self::Loading,
            (true, MANY..) => Self::Hurry,
            (true, _) => Self::Play,
        }
    }

    /// How long the main thread may work on materials in one frame.
    pub fn frame_time(self) -> Duration {
        Duration::from_micros(match self {
            Self::Play => 450,
            Self::Hurry => 2_000,
            Self::Loading => 8_000,
        })
    }

    /// How many bytes of textures one frame may hand to the renderer, which
    /// takes all of them in the same frame.
    pub fn frame_bytes(self) -> usize {
        let play = crate::uploads::image_budget();
        match self {
            Self::Play | Self::Hurry => play,
            Self::Loading => 3 * play,
        }
    }

    /// How many materials may be with the worker threads at the same time.
    pub fn decodes(self) -> usize {
        match self {
            Self::Play => 24,
            Self::Hurry | Self::Loading => 64,
        }
    }

    /// How many textures one frame may start to load at full size.
    pub fn promotions(self) -> usize {
        match self {
            Self::Play => 4,
            Self::Hurry => 16,
            Self::Loading => 32,
        }
    }

    /// How many materials one frame may give their new textures.
    pub fn rebinds(self) -> usize {
        match self {
            Self::Play => 16,
            Self::Hurry => 32,
            Self::Loading => 128,
        }
    }

    /// Runs `work` on a background thread.
    pub fn spawn<T: Send + 'static>(
        self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Task<T> {
        match self {
            Self::Play => AsyncComputeTaskPool::get().spawn(work),
            Self::Hurry | Self::Loading => more_threads().spawn(work),
        }
    }
}

/// Background threads that only work while much waits. On a Steam Deck
/// [`AsyncComputeTaskPool`] has two threads, and everything else that loads in
/// the background is on them too. These are six. More threads also help when a
/// file is read for the first time, because then they mostly wait for the drive.
fn more_threads() -> &'static TaskPool {
    static POOL: OnceLock<TaskPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        TaskPoolBuilder::new()
            .num_threads(cores.saturating_sub(2).clamp(2, 8))
            .thread_name("Prop textures".into())
            .on_thread_spawn(tor_vfs::priority::background)
            .build()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_is_hurried_only_while_much_waits_or_nobody_plays() {
        assert_eq!(Pace::of(true, 0), Pace::Play);
        assert_eq!(Pace::of(true, MANY - 1), Pace::Play);
        assert_eq!(Pace::of(true, MANY), Pace::Hurry);
        assert_eq!(Pace::of(false, 0), Pace::Loading);
        assert_eq!(Pace::of(false, MANY), Pace::Loading);
        let paces = [Pace::Play, Pace::Hurry, Pace::Loading];
        for (slow, fast) in paces.iter().zip(&paces[1..]) {
            assert!(slow.frame_time() < fast.frame_time());
            assert!(slow.frame_bytes() <= fast.frame_bytes());
            assert!(slow.decodes() <= fast.decodes());
            assert!(slow.promotions() < fast.promotions());
            assert!(slow.rebinds() < fast.rebinds());
        }
    }

    #[test]
    fn hurried_work_does_not_wait_for_the_shared_threads() {
        let pool =
            AsyncComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(1).build());
        // Something long is on every shared thread.
        let (go_on, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        let wait = std::sync::Arc::new(wait);
        let long: Vec<_> = (0..pool.thread_num())
            .map(|_| {
                let wait = wait.clone();
                pool.spawn(async move {
                    let _ = wait.lock().map(|wait| wait.recv());
                })
            })
            .collect();
        let done = bevy::tasks::block_on(Pace::Hurry.spawn(async { 7 }));
        assert_eq!(done, 7);
        drop(go_on);
        for task in long {
            bevy::tasks::block_on(task);
        }
    }
}
