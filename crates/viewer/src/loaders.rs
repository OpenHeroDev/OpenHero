//! Background threads for work that the player waits for.

use std::sync::OnceLock;

use bevy::tasks::{TaskPool, TaskPoolBuilder};

/// Threads for work that somebody waits for, such as what a loading screen
/// loads, what a scene is about to play, or the textures of props that are
/// already in view.
///
/// On a Steam Deck the shared
/// [`AsyncComputeTaskPool`](bevy::tasks::AsyncComputeTaskPool) has two threads,
/// and everything else that is done in the background is on them too. These are
/// six. More threads also help when a file is read for the first time, because
/// then they mostly wait for the drive.
pub fn pool() -> &'static TaskPool {
    static POOL: OnceLock<TaskPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        TaskPoolBuilder::new()
            .num_threads(cores.saturating_sub(2).clamp(2, 8))
            .thread_name("Loading".into())
            .on_thread_spawn(tor_vfs::priority::background)
            .build()
    })
}
