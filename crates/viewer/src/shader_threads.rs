//! More threads for shaders while a loading screen is up.
//!
//! Bevy makes shaders on the threads of the shared [`AsyncComputeTaskPool`]. A
//! Steam Deck has two of these threads, and its graphics driver needs 0.1 to
//! 0.3 seconds for each large shader. In the first run of a new version of the
//! game, all shaders are new to the driver. The loading screen then stays up
//! until the two threads have made all that the area needs.
//!
//! Nobody plays behind a loading screen, so more cores can take a part there.
//! This module starts threads that do the work of that pool as well, and ends
//! them when the loading screen goes. In play the cores belong to the frame.

use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::JoinHandle;

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, TaskPool};

pub struct ShaderThreadsPlugin;

impl Plugin for ShaderThreadsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Helpers>().add_systems(First, help);
    }
}

/// The threads that help at the moment, if any.
#[derive(Resource, Default)]
struct Helpers(Option<Help>);

/// Keeps helpers as long as the player is not playing. That is true from the
/// start of the program to the end of the first loading screen, and behind
/// every later one.
fn help(mut helpers: ResMut<Helpers>) {
    let wanted = !tor_vfs::priority::playing();
    if wanted == helpers.0.is_some() {
        return;
    }
    helpers.0 = wanted.then(|| {
        let pool = AsyncComputeTaskPool::get();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Help::start(pool, helpers_for(cores, pool.thread_num()))
    });
}

/// How many threads help a pool that has `own` threads. Two cores stay free for
/// the frame, and more than eight threads in all are not needed.
fn helpers_for(cores: usize, own: usize) -> usize {
    cores.saturating_sub(2).clamp(2, 8).saturating_sub(own)
}

/// Threads that do the work of a pool until this is dropped. Each of them ends
/// what it has begun first.
struct Help {
    end: Arc<Signal>,
    #[cfg_attr(not(test), expect(dead_code, reason = "nobody waits for their end"))]
    threads: Vec<JoinHandle<()>>,
}

impl Help {
    fn start(pool: &'static TaskPool, count: usize) -> Self {
        let end = Arc::new(Signal::default());
        let thread = |_| {
            let end = Arc::clone(&end);
            let work = move || {
                tor_vfs::priority::background();
                // While a thread waits for a task of its own, it takes part in
                // the work of the whole pool.
                pool.scope_with_executor(true, None, |scope| {
                    scope.spawn(poll_fn(move |context| end.poll(context)));
                });
            };
            let thread = std::thread::Builder::new().name("Shaders".into());
            thread.spawn(work).ok()
        };
        let threads = (0..count).filter_map(thread).collect();
        Self { end, threads }
    }
}

impl Drop for Help {
    fn drop(&mut self) {
        self.end.give();
    }
}

/// Something that several tasks wait for, and that happens once.
#[derive(Default)]
struct Signal(Mutex<Waiting>);

#[derive(Default)]
struct Waiting {
    given: bool,
    tasks: Vec<Waker>,
}

impl Signal {
    fn give(&self) {
        let tasks = {
            let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            waiting.given = true;
            std::mem::take(&mut waiting.tasks)
        };
        for task in tasks {
            task.wake();
        }
    }

    fn poll(&self, context: &mut Context) -> Poll<()> {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if waiting.given {
            return Poll::Ready(());
        }
        waiting.tasks.push(context.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::{Duration, Instant};

    const SOON: Duration = Duration::from_millis(200);
    const LATE: Duration = Duration::from_secs(20);

    #[test]
    fn a_steam_deck_has_six_threads_for_shaders_behind_a_loading_screen() {
        assert_eq!(helpers_for(8, 2), 4);
        assert_eq!(helpers_for(4, 1), 1);
        assert_eq!(helpers_for(32, 4), 4);
        assert_eq!(helpers_for(2, 2), 0);
    }

    /// Three tasks that wait for each other need three threads at once. The
    /// pool has one.
    #[test]
    fn helpers_do_the_work_of_the_pool_until_they_are_sent_away() {
        let pool: &TaskPool = Box::leak(Box::new(
            bevy::tasks::TaskPoolBuilder::new().num_threads(1).build(),
        ));
        let three_at_once = || {
            let (done, wait) = channel();
            let meeting = Arc::new(std::sync::Barrier::new(3));
            for _ in 0..3 {
                let (done, meeting) = (done.clone(), Arc::clone(&meeting));
                let task = async move {
                    meeting.wait();
                    done.send(()).unwrap();
                };
                pool.spawn(task).detach();
            }
            wait
        };

        let mut help = Help::start(pool, 2);
        let wait = three_at_once();
        for _ in 0..3 {
            wait.recv_timeout(LATE).expect("three threads work");
        }

        let threads = std::mem::take(&mut help.threads);
        assert_eq!(threads.len(), 2);
        drop(help);
        let start = Instant::now();
        while threads.iter().any(|thread| !thread.is_finished()) {
            assert!(start.elapsed() < LATE, "the helpers end");
            std::thread::sleep(Duration::from_millis(1));
        }

        // Now the pool has only its own thread, which waits for two others.
        let wait = three_at_once();
        assert_eq!(wait.recv_timeout(SOON), Err(RecvTimeoutError::Timeout));
    }
}
