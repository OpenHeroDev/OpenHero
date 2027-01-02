use alloc::{boxed::Box, collections::VecDeque, vec::Vec};
use bevy_platform::cell::SyncUnsafeCell;
use bevy_platform::sync::Arc;
use bevy_platform::time::Instant;
use bevy_tasks::{ComputeTaskPool, Scope, TaskPool, ThreadExecutor};
use concurrent_queue::ConcurrentQueue;
use core::{any::Any, cell::Cell, hint::spin_loop, panic::AssertUnwindSafe};
use fixedbitset::FixedBitSet;
#[cfg(feature = "std")]
use std::eprintln;
use std::sync::{Mutex, MutexGuard};
use std::thread::{self, ThreadId};

#[cfg(feature = "trace")]
use tracing::{info_span, Span};

use crate::{
    error::{ErrorContext, ErrorHandler, Result},
    prelude::Resource,
    schedule::{
        is_apply_deferred, ConditionWithAccess, SystemExecutor, SystemSchedule, SystemWithAccess,
    },
    system::{RunSystemError, ScheduleSystem},
    world::{unsafe_world_cell::UnsafeWorldCell, World},
};
#[cfg(feature = "hotpatching")]
use crate::{prelude::DetectChanges, HotPatchChanges};

use super::__rust_begin_short_backtrace;

/// OpenHero change: a system that takes less than this on average, in
/// nanoseconds, stays on the thread that has found it. Handing it to another
/// thread would take longer than the system itself. The number is our choice.
const SHORT: u32 = 50_000;

/// OpenHero change: how often a thread tries to get the lock on the state
/// before it goes to sleep. Another thread has the lock only for a moment.
const TRIES: u32 = 100;

std::thread_local! {
    /// OpenHero change: whether this thread has other work that has to go on as
    /// soon as it can. That is so inside of a system. Such a thread can still get
    /// other tasks, because a system that splits its work runs whatever task
    /// comes next while it waits for its parts.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Borrowed data used by the [`MultiThreadedExecutor`].
struct Environment<'env, 'sys> {
    executor: &'env MultiThreadedExecutor,
    systems: &'sys [SyncUnsafeCell<SystemWithAccess>],
    conditions: SyncUnsafeCell<Conditions<'sys>>,
    world_cell: UnsafeWorldCell<'env>,
}

struct Conditions<'a> {
    system_conditions: &'a mut [Vec<ConditionWithAccess>],
    set_conditions: &'a mut [Vec<ConditionWithAccess>],
    sets_with_conditions_of_systems: &'a [FixedBitSet],
    systems_in_sets_with_conditions: &'a [FixedBitSet],
}

impl<'env, 'sys> Environment<'env, 'sys> {
    fn new(
        executor: &'env MultiThreadedExecutor,
        schedule: &'sys mut SystemSchedule,
        world: &'env mut World,
    ) -> Self {
        Environment {
            executor,
            systems: SyncUnsafeCell::from_mut(schedule.systems.as_mut_slice()).as_slice_of_cells(),
            conditions: SyncUnsafeCell::new(Conditions {
                system_conditions: &mut schedule.system_conditions,
                set_conditions: &mut schedule.set_conditions,
                sets_with_conditions_of_systems: &schedule.sets_with_conditions_of_systems,
                systems_in_sets_with_conditions: &schedule.systems_in_sets_with_conditions,
            }),
            world_cell: world.as_unsafe_world_cell(),
        }
    }
}

/// Per-system data used by the [`MultiThreadedExecutor`].
// Copied here because it can't be read from the system when it's running.
struct SystemTaskMetadata {
    /// The set of systems whose `component_access_set()` conflicts with this one.
    conflicting_systems: FixedBitSet,
    /// The set of systems whose `component_access_set()` conflicts with this system's conditions.
    /// Note that this is separate from `conflicting_systems` to handle the case where
    /// a system is skipped by an earlier system set condition or system stepping,
    /// and needs access to run its conditions but not for itself.
    condition_conflicting_systems: FixedBitSet,
    /// Indices of the systems that directly depend on the system.
    dependents: Vec<usize>,
    /// Is `true` if the system does not access `!Send` data.
    is_send: bool,
    /// Is `true` if the system is exclusive.
    is_exclusive: bool,
}

/// The result of running a system that is sent across a channel.
struct SystemResult {
    system_index: usize,
    /// OpenHero change: how long the system ran, in nanoseconds.
    took: u32,
}

/// Runs the schedule using a thread pool. Non-conflicting systems can run in parallel.
pub struct MultiThreadedExecutor {
    /// The running state, protected by a mutex so that a reference to the executor can be shared across tasks.
    state: Mutex<ExecutorState>,
    /// Queue of system completion events.
    system_completion: ConcurrentQueue<SystemResult>,
    /// Setting when true applies deferred system buffers after all systems have run
    apply_final_deferred: bool,
    /// When set, tells the executor that a thread has panicked.
    panic_payload: Mutex<Option<Box<dyn Any + Send>>>,
    starting_systems: FixedBitSet,
    /// Cached tracing span
    #[cfg(feature = "trace")]
    executor_span: Span,
}

/// The state of the executor while running.
pub struct ExecutorState {
    /// Metadata for scheduling and running system tasks.
    system_task_metadata: Vec<SystemTaskMetadata>,
    /// The set of systems whose `component_access_set()` conflicts with this system set's conditions.
    set_condition_conflicting_systems: Vec<FixedBitSet>,
    /// Returns `true` if a system with non-`Send` access is running.
    local_thread_running: bool,
    /// Returns `true` if an exclusive system is running.
    exclusive_running: bool,
    /// The number of systems that are running.
    num_running_systems: usize,
    /// The number of dependencies each system has that have not completed.
    num_dependencies_remaining: Vec<usize>,
    /// System sets whose conditions have been evaluated.
    evaluated_sets: FixedBitSet,
    /// Systems that have no remaining dependencies and are waiting to run.
    ready_systems: FixedBitSet,
    /// Systems that are running.
    running_systems: FixedBitSet,
    /// Systems that got skipped.
    skipped_systems: FixedBitSet,
    /// Systems whose conditions have been evaluated and were run or skipped.
    completed_systems: FixedBitSet,
    /// Systems that have run but have not had their buffers applied.
    unapplied_systems: FixedBitSet,
    /// OpenHero change: how long each system takes on average, in nanoseconds.
    /// It is `u32::MAX` for a system that has not run yet.
    usual_time: Vec<u32>,
    /// OpenHero change: ready systems for which something has changed since they
    /// were last looked at. The others still wait for the same thing.
    changed_systems: FixedBitSet,
    /// OpenHero change: systems that have become ready since the last look.
    new_systems: FixedBitSet,
    /// OpenHero change: for each running system, the ready ones that wait for it.
    waiting: Vec<FixedBitSet>,
    /// OpenHero change: ready exclusive systems. They wait until nothing runs.
    waiting_for_all: FixedBitSet,
    /// OpenHero change: ready systems that wait for the thread of the data that
    /// is not `Send`.
    waiting_for_local: FixedBitSet,
    /// OpenHero change: short systems that count as running, but that no thread
    /// has begun with. A thread that looks for a system takes the first one.
    started_systems: VecDeque<usize>,
}

/// OpenHero change: what a ready system has to wait for.
enum Wait {
    /// A running system that uses the same data.
    For(usize),
    /// All running systems.
    ForAll,
    /// The running system with data that is not `Send`.
    ForLocal,
}

/// OpenHero change: what a thread remembers while it runs one system after
/// another.
struct Turn {
    /// Whether the thread can run further systems. See [`BUSY`].
    free: bool,
    /// Whether this is the thread that runs the schedule.
    on_scope_thread: bool,
    /// A long system that the thread runs when there are no short ones left. It
    /// already counts as running.
    long: Option<usize>,
    /// How long `long` has waited for short systems, in nanoseconds.
    waited: u32,
}

/// References to data required by the executor.
/// This is copied to each system task so that can invoke the executor when they complete.
// These all need to outlive 'scope in order to be sent to new tasks,
// and keeping them all in a struct means we can use lifetime elision.
#[derive(Copy, Clone)]
struct Context<'scope, 'env, 'sys> {
    environment: &'env Environment<'env, 'sys>,
    scope: &'scope Scope<'scope, 'env, ()>,
    error_handler: ErrorHandler,
    /// OpenHero change: the thread that runs the schedule. Exclusive systems
    /// must run on it.
    scope_thread: ThreadId,
    /// OpenHero change: whether systems with data that is not `Send` must run on
    /// that thread too. Those of the render world run on the main thread instead.
    local_on_scope: bool,
}

impl Default for MultiThreadedExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemExecutor for MultiThreadedExecutor {
    fn init(&mut self, schedule: &SystemSchedule) {
        let state = self.state.get_mut().unwrap();
        // pre-allocate space
        let sys_count = schedule.system_ids.len();
        let set_count = schedule.set_ids.len();

        self.system_completion = ConcurrentQueue::bounded(sys_count.max(1));
        self.starting_systems = FixedBitSet::with_capacity(sys_count);
        state.evaluated_sets = FixedBitSet::with_capacity(set_count);
        state.ready_systems = FixedBitSet::with_capacity(sys_count);
        state.running_systems = FixedBitSet::with_capacity(sys_count);
        state.completed_systems = FixedBitSet::with_capacity(sys_count);
        state.skipped_systems = FixedBitSet::with_capacity(sys_count);
        state.unapplied_systems = FixedBitSet::with_capacity(sys_count);

        state.system_task_metadata = Vec::with_capacity(sys_count);
        for index in 0..sys_count {
            state.system_task_metadata.push(SystemTaskMetadata {
                conflicting_systems: FixedBitSet::with_capacity(sys_count),
                condition_conflicting_systems: FixedBitSet::with_capacity(sys_count),
                dependents: schedule.system_dependents[index].clone(),
                is_send: schedule.systems[index].system.is_send(),
                is_exclusive: schedule.systems[index].system.is_exclusive(),
            });
            if schedule.system_dependencies[index] == 0 {
                self.starting_systems.insert(index);
            }
        }

        {
            #[cfg(feature = "trace")]
            let _span = info_span!("calculate conflicting systems").entered();
            for index1 in 0..sys_count {
                let system1 = &schedule.systems[index1];
                for index2 in 0..index1 {
                    let system2 = &schedule.systems[index2];
                    if !system2.access.is_compatible(&system1.access) {
                        state.system_task_metadata[index1]
                            .conflicting_systems
                            .insert(index2);
                        state.system_task_metadata[index2]
                            .conflicting_systems
                            .insert(index1);
                    }
                }

                for index2 in 0..sys_count {
                    let system2 = &schedule.systems[index2];
                    if schedule.system_conditions[index1]
                        .iter()
                        .any(|condition| !system2.access.is_compatible(&condition.access))
                    {
                        state.system_task_metadata[index1]
                            .condition_conflicting_systems
                            .insert(index2);
                    }
                }
            }

            state.set_condition_conflicting_systems.clear();
            state.set_condition_conflicting_systems.reserve(set_count);
            for set_idx in 0..set_count {
                let mut conflicting_systems = FixedBitSet::with_capacity(sys_count);
                for sys_index in 0..sys_count {
                    let system = &schedule.systems[sys_index];
                    if schedule.set_conditions[set_idx]
                        .iter()
                        .any(|condition| !system.access.is_compatible(&condition.access))
                    {
                        conflicting_systems.insert(sys_index);
                    }
                }
                state
                    .set_condition_conflicting_systems
                    .push(conflicting_systems);
            }
        }

        state.num_dependencies_remaining = Vec::with_capacity(sys_count);
        state.usual_time = alloc::vec![u32::MAX; sys_count];
        state.changed_systems = FixedBitSet::with_capacity(sys_count);
        state.new_systems = FixedBitSet::with_capacity(sys_count);
        state.waiting = alloc::vec![FixedBitSet::with_capacity(sys_count); sys_count];
        state.waiting_for_all = FixedBitSet::with_capacity(sys_count);
        state.waiting_for_local = FixedBitSet::with_capacity(sys_count);
    }

    fn run(
        &mut self,
        schedule: &mut SystemSchedule,
        world: &mut World,
        _skip_systems: Option<&FixedBitSet>,
        error_handler: ErrorHandler,
    ) {
        let state = self.state.get_mut().unwrap();
        // reset counts
        if schedule.systems.is_empty() {
            return;
        }
        state.num_running_systems = 0;
        state
            .num_dependencies_remaining
            .clone_from(&schedule.system_dependencies);
        state.ready_systems.clone_from(&self.starting_systems);

        // If stepping is enabled, make sure we skip those systems that should
        // not be run.
        #[cfg(feature = "bevy_debug_stepping")]
        if let Some(skipped_systems) = _skip_systems {
            debug_assert_eq!(skipped_systems.len(), state.completed_systems.len());
            // mark skipped systems as completed
            state.completed_systems |= skipped_systems;

            // signal the dependencies for each of the skipped systems, as
            // though they had run
            for system_index in skipped_systems.ones() {
                state.signal_dependents(system_index);
                state.ready_systems.remove(system_index);
            }
        }

        // OpenHero change: nobody has looked at any system yet.
        state.changed_systems.clone_from(&state.ready_systems);
        state.new_systems.clear();

        let thread_executor = world
            .get_resource::<MainThreadExecutor>()
            .map(|e| e.0.clone());
        let thread_executor = thread_executor.as_deref();

        let environment = &Environment::new(self, schedule, world);
        let scope_thread = thread::current().id();
        let local_on_scope =
            thread_executor.is_none_or(|e| e.is_same(&TaskPool::get_thread_executor()));

        // OpenHero change: an exclusive system can run this schedule. Then the
        // thread is inside of that system, but it is free for this schedule.
        with_busy(false, || {
            ComputeTaskPool::get_or_init(TaskPool::default).scope_with_executor(
                false,
                thread_executor,
                |scope| {
                    let context = Context {
                        environment,
                        scope,
                        error_handler,
                        scope_thread,
                        local_on_scope,
                    };

                    // The first tick won't need to process finished systems, but we still need to run the loop in
                    // tick_executor() in case a system completes while the first tick still holds the mutex.
                    context.tick_executor();
                },
            );
        });

        // End the borrows of self and world in environment by copying out the reference to systems.
        let systems = environment.systems;

        let state = self.state.get_mut().unwrap();
        if self.apply_final_deferred {
            // Do one final apply buffers after all systems have completed
            // Commands should be applied while on the scope's thread, not the executor's thread
            let res = apply_deferred(&state.unapplied_systems, systems, world);
            if let Err(payload) = res {
                let panic_payload = self.panic_payload.get_mut().unwrap();
                *panic_payload = Some(payload);
            }
            state.unapplied_systems.clear();
        }

        // check to see if there was a panic
        let payload = self.panic_payload.get_mut().unwrap();
        if let Some(payload) = payload.take() {
            std::panic::resume_unwind(payload);
        }

        debug_assert!(state.ready_systems.is_clear());
        debug_assert!(state.running_systems.is_clear());
        debug_assert!(state.started_systems.is_empty());
        debug_assert!(state.waiting.iter().all(FixedBitSet::is_clear));
        state.evaluated_sets.clear();
        state.skipped_systems.clear();
        state.completed_systems.clear();
    }

    fn set_apply_final_deferred(&mut self, value: bool) {
        self.apply_final_deferred = value;
    }
}

impl<'scope, 'env: 'scope, 'sys> Context<'scope, 'env, 'sys> {
    fn system_completed(&self, system_index: usize, took: u32) {
        // tell the executor that the system finished
        self.environment
            .executor
            .system_completion
            .push(SystemResult { system_index, took })
            .unwrap_or_else(|error| unreachable!("{}", error));
    }

    /// Runs a system and keeps the payload if it panics. Returns how long the
    /// system took, in nanoseconds.
    ///
    /// # Safety
    /// - The system must not be exclusive, and no other reference to it may exist.
    /// - The caller must have permission to access the world data that the
    ///   system uses.
    unsafe fn run_system(&self, system: &mut ScheduleSystem) -> u32 {
        let started = Instant::now();
        let res = with_busy(true, || {
            std::panic::catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: The caller promises all that this needs.
                let res = unsafe {
                    __rust_begin_short_backtrace::run_unsafe(system, self.environment.world_cell)
                };
                self.handle_error(res, system);
            }))
        });
        self.keep_panic(res, system);
        nanoseconds(started)
    }

    /// [`Self::run_system`] for an exclusive system.
    ///
    /// # Safety
    /// - No other reference to the system may exist.
    /// - No other system may be running.
    unsafe fn run_exclusive_system(&self, system: &mut ScheduleSystem) -> u32 {
        let started = Instant::now();
        // SAFETY: No other system is running, so nothing else has access to
        // the world.
        let world = unsafe { self.environment.world_cell.world_mut() };
        let res = with_busy(true, || {
            std::panic::catch_unwind(AssertUnwindSafe(|| {
                let res = __rust_begin_short_backtrace::run(system, world);
                self.handle_error(res, system);
            }))
        });
        self.keep_panic(res, system);
        nanoseconds(started)
    }

    fn handle_error(&self, res: core::result::Result<(), RunSystemError>, system: &ScheduleSystem) {
        if let Err(RunSystemError::Failed(err)) = res {
            (self.error_handler)(
                err,
                ErrorContext::System {
                    name: system.name(),
                    last_run: system.get_last_run(),
                },
            );
        }
    }

    fn keep_panic(&self, res: Result<(), Box<dyn Any + Send>>, system: &ScheduleSystem) {
        if let Err(payload) = res {
            #[cfg(feature = "std")]
            #[expect(clippy::print_stderr, reason = "Allowed behind `std` feature gate.")]
            {
                eprintln!("Encountered a panic in system `{}`!", system.name());
            }
            // set the payload to propagate the error
            {
                let mut panic_payload = self.environment.executor.panic_payload.lock().unwrap();
                *panic_payload = Some(payload);
            }
        }
    }

    #[expect(
        clippy::mut_from_ref,
        reason = "Field is only accessed here and is guarded by lock with a documented safety comment"
    )]
    fn try_lock<'a>(
        &'a self,
        turn: &Turn,
    ) -> Option<(&'a mut Conditions<'sys>, MutexGuard<'a, ExecutorState>)> {
        let mut tries = if turn.free { TRIES } else { 1 };
        let guard = loop {
            tries -= 1;
            match self.environment.executor.state.try_lock() {
                Ok(guard) => break guard,
                Err(_) if tries > 0 => spin_loop(),
                Err(_) => return None,
            }
        };
        // SAFETY: This is an exclusive access as no other location fetches conditions mutably, and
        // is synchronized by the lock on the executor state.
        let conditions = unsafe { &mut *self.environment.conditions.get() };
        Some((conditions, guard))
    }

    fn tick_executor(&self) {
        // Ensure that the executor handles any events pushed to the system_completion queue by this thread.
        // If this thread acquires the lock, the executor runs after the push() and they are processed.
        // If this thread does not acquire the lock, then the is_empty() check on the other thread runs
        // after the lock is released, which is after try_lock() failed, which is after the push()
        // on this thread, so the is_empty() check will see the new events and loop.
        //
        // OpenHero change: The thread also runs systems itself. It does that without the lock, and
        // then it comes back here. So it looks at the queue again after every system.
        let mut turn = Turn {
            free: !BUSY.get(),
            on_scope_thread: thread::current().id() == self.scope_thread,
            long: None,
            waited: 0,
        };
        loop {
            let mut next = None;
            while let Some((conditions, mut guard)) = self.try_lock(&turn) {
                next = guard.tick(self, conditions, &mut turn);
                // Make sure we drop the guard before checking system_completion.is_empty(), or we could lose events.
                drop(guard);
                if next.is_some() || self.environment.executor.system_completion.is_empty() {
                    break;
                }
            }
            let Some(system_index) = next.or_else(|| turn.long.take()) else {
                return;
            };
            // SAFETY: The executor has marked this system as running and has given
            // it to this thread alone, so no other reference to it exists.
            let system = &mut unsafe { &mut *self.environment.systems[system_index].get() }.system;
            let took = if system.is_exclusive() {
                // SAFETY: The executor saw that no other system is running, and it
                // starts none until this one has finished.
                unsafe { self.run_exclusive_system(system) }
            } else {
                // SAFETY: The executor saw that no running system conflicts with
                // this one, and it starts none that does until this one has finished.
                unsafe { self.run_system(system) }
            };
            turn.waited = turn.waited.saturating_add(took);
            self.system_completed(system_index, took);
        }
    }
}

/// OpenHero change: calls `f` while [`BUSY`] has the given value.
fn with_busy<T>(busy: bool, f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            BUSY.set(self.0);
        }
    }
    let _reset = Reset(BUSY.replace(busy));
    f()
}

/// The time since `started` in nanoseconds.
fn nanoseconds(started: Instant) -> u32 {
    // A system that takes longer than four seconds is long in any case.
    u32::try_from(started.elapsed().as_nanos()).unwrap_or(u32::MAX - 1)
}

/// How many systems one block of a set holds.
const BLOCK: usize = usize::BITS as usize;

/// Takes the first system at `from` or after it out of `set`.
fn take_first(set: &mut FixedBitSet, from: usize) -> Option<usize> {
    let blocks = set.as_mut_slice();
    let mut at = from / BLOCK;
    let mut block = *blocks.get(at)? & (usize::MAX << (from % BLOCK));
    while block == 0 {
        at += 1;
        block = *blocks.get(at)?;
    }
    let bit = block.trailing_zeros() as usize;
    blocks[at] &= !(1 << bit);
    Some(at * BLOCK + bit)
}

/// The first system that is in both sets.
fn first_in_both(a: &FixedBitSet, b: &FixedBitSet) -> Option<usize> {
    let blocks = a.as_slice().iter().zip(b.as_slice()).map(|(a, b)| a & b);
    let (at, block) = blocks.enumerate().find(|(_, block)| *block != 0)?;
    Some(at * BLOCK + block.trailing_zeros() as usize)
}

impl MultiThreadedExecutor {
    /// Creates a new `multi_threaded` executor for use with a [`Schedule`].
    ///
    /// [`Schedule`]: crate::schedule::Schedule
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ExecutorState::new()),
            system_completion: ConcurrentQueue::unbounded(),
            starting_systems: FixedBitSet::new(),
            apply_final_deferred: true,
            panic_payload: Mutex::new(None),
            #[cfg(feature = "trace")]
            executor_span: info_span!("multithreaded executor"),
        }
    }
}

impl ExecutorState {
    fn new() -> Self {
        Self {
            system_task_metadata: Vec::new(),
            set_condition_conflicting_systems: Vec::new(),
            num_running_systems: 0,
            num_dependencies_remaining: Vec::new(),
            local_thread_running: false,
            exclusive_running: false,
            evaluated_sets: FixedBitSet::new(),
            ready_systems: FixedBitSet::new(),
            running_systems: FixedBitSet::new(),
            skipped_systems: FixedBitSet::new(),
            completed_systems: FixedBitSet::new(),
            unapplied_systems: FixedBitSet::new(),
            usual_time: Vec::new(),
            changed_systems: FixedBitSet::new(),
            new_systems: FixedBitSet::new(),
            waiting: Vec::new(),
            waiting_for_all: FixedBitSet::new(),
            waiting_for_local: FixedBitSet::new(),
            started_systems: VecDeque::new(),
        }
    }

    /// Returns the system that this thread has to run now.
    fn tick(
        &mut self,
        context: &Context,
        conditions: &mut Conditions,
        turn: &mut Turn,
    ) -> Option<usize> {
        #[cfg(feature = "trace")]
        let _span = context.environment.executor.executor_span.enter();

        for result in context.environment.executor.system_completion.try_iter() {
            self.finish_system_and_handle_dependents(result);
        }

        // SAFETY:
        // - `finish_system_and_handle_dependents` has updated the currently running systems.
        // - `rebuild_active_access` locks access for all currently running systems.
        unsafe { self.spawn_system_tasks(context, conditions, turn) }
    }

    /// # Safety
    /// - Caller must ensure that `self.ready_systems` does not contain any systems that
    ///   have been mutably borrowed (such as the systems currently running).
    /// - `world_cell` must have permission to access all world data (not counting
    ///   any world data that is claimed by systems currently running on this executor).
    ///
    /// OpenHero change: Bevy makes a task for every system that can run. Here the
    /// same systems start in the same order, but the thread runs the short ones
    /// itself, and the function returns the first of them. The thread keeps the
    /// first long one in `turn.long` for later. Only the further long ones become
    /// tasks for other threads.
    unsafe fn spawn_system_tasks(
        &mut self,
        context: &Context,
        conditions: &mut Conditions,
        turn: &mut Turn,
    ) -> Option<usize> {
        if self.exclusive_running {
            return None;
        }

        #[cfg(feature = "hotpatching")]
        #[expect(
            clippy::undocumented_unsafe_blocks,
            reason = "This actually could result in UB if a system tries to mutate
            `HotPatchChanges`. We allow this as the resource only exists with the `hotpatching` feature.
            and `hotpatching` should never be enabled in release."
        )]
        #[cfg(feature = "hotpatching")]
        let hotpatch_tick = unsafe {
            context
                .environment
                .world_cell
                .get_resource_ref::<HotPatchChanges>()
        }
        .map(|r| r.last_changed())
        .unwrap_or_default();

        // Systems that are not `Send` must run on this thread.
        let local_here = turn.on_scope_thread && context.local_on_scope;
        // If another thread has made a task for this one, this thread has to go
        // back and run it. The other threads get everything else.
        let free = turn.free && !(local_here && self.local_thread_running);
        if !free {
            while let Some(system_index) = self
                .started_systems
                .pop_front()
                .or_else(|| turn.long.take())
            {
                // SAFETY: No thread has begun with it, and it counts as running
                // since it was found to be free to run.
                unsafe {
                    self.spawn_system_task(context, system_index);
                }
            }
        }

        // Skipping systems may cause their dependents to become ready immediately.
        // If that happens, we need to run again immediately or we may fail to spawn those dependents.
        let mut check_for_new_ready_systems = true;
        while check_for_new_ready_systems {
            check_for_new_ready_systems = false;

            self.changed_systems.union_with(&self.new_systems);
            self.new_systems.clear();

            let mut from = 0;
            while let Some(system_index) = take_first(&mut self.changed_systems, from) {
                from = system_index + 1;
                debug_assert!(self.ready_systems.contains(system_index));
                debug_assert!(!self.running_systems.contains(system_index));
                // SAFETY: Caller assured that these systems are not running.
                // Therefore, no other reference to this system exists and there is no aliasing.
                let system =
                    &mut unsafe { &mut *context.environment.systems[system_index].get() }.system;

                #[cfg(feature = "hotpatching")]
                if hotpatch_tick.is_newer_than(
                    system.get_last_run(),
                    context.environment.world_cell.change_tick(),
                ) {
                    system.refresh_hotpatch();
                }

                if let Some(wait) = self.has_to_wait(system_index, conditions) {
                    // NOTE: exclusive systems with ambiguities are susceptible to
                    // being significantly displaced here (compared to single-threaded order)
                    // if systems after them in topological order can run
                    // if that becomes an issue, `break;` if exclusive system
                    match wait {
                        Wait::For(other) => {
                            self.waiting[other].insert(system_index);
                            self.hold_back_conflicting_systems(other);
                        }
                        Wait::ForAll => self.waiting_for_all.insert(system_index),
                        Wait::ForLocal => self.waiting_for_local.insert(system_index),
                    }
                    continue;
                }

                self.ready_systems.remove(system_index);

                // SAFETY: `has_to_wait` returned nothing, which means that:
                // - There can be no systems running whose accesses would conflict with any conditions.
                if unsafe {
                    !self.should_run(
                        system_index,
                        system,
                        conditions,
                        context.environment.world_cell,
                        context.error_handler,
                    )
                } {
                    self.skip_system_and_signal_dependents(system_index);
                    // signal_dependents may have set more systems to ready.
                    check_for_new_ready_systems = true;
                    continue;
                }

                self.running_systems.insert(system_index);
                self.num_running_systems += 1;
                self.hold_back_conflicting_systems(system_index);

                let system_meta = &self.system_task_metadata[system_index];
                if system_meta.is_exclusive {
                    // No other system is running, so none of them has been kept.
                    debug_assert!(self.started_systems.is_empty() && turn.long.is_none());
                    if !free || !turn.on_scope_thread {
                        // SAFETY: `has_to_wait` returned nothing for this system,
                        // which means no systems are currently borrowed.
                        unsafe {
                            self.spawn_exclusive_system_task(context, system_index);
                        }
                        return None;
                    }
                    if !is_apply_deferred(&**system) {
                        self.exclusive_running = true;
                        self.local_thread_running = true;
                        return Some(system_index);
                    }
                    // SAFETY: `has_to_wait` returned nothing for this system, which means
                    // that no other systems currently have access to the world.
                    let world = unsafe { context.environment.world_cell.world_mut() };
                    let res =
                        apply_deferred(&self.unapplied_systems, context.environment.systems, world);
                    self.unapplied_systems.clear();
                    context.keep_panic(res, system);
                    self.finish_system_and_handle_dependents(SystemResult {
                        system_index,
                        took: 0,
                    });
                    check_for_new_ready_systems = true;
                    break;
                }

                if free && !system_meta.is_send && local_here {
                    // Only this thread can run it, so it takes it below, before
                    // all others.
                    self.local_thread_running = true;
                    self.started_systems.push_front(system_index);
                } else if free && system_meta.is_send && self.usual_time[system_index] < SHORT {
                    self.started_systems.push_back(system_index);
                } else if free && system_meta.is_send && turn.long.is_none() {
                    turn.long = Some(system_index);
                    turn.waited = 0;
                } else {
                    // SAFETY:
                    // - Caller ensured no other reference to this system exists.
                    // - `system_task_metadata[system_index].is_exclusive` is `false`,
                    //   so `System::is_exclusive` returned `false` when we called it.
                    // - `has_to_wait` returned nothing, so no systems with conflicting world access are running.
                    unsafe {
                        self.spawn_system_task(context, system_index);
                    }
                }
            }
        }

        let next = self.started_systems.pop_front()?;
        if turn.waited > SHORT
            && let Some(long) = turn.long.take()
        {
            // SAFETY: No thread has begun with it, and it counts as running since
            // it was found to be free to run.
            unsafe {
                self.spawn_system_task(context, long);
            }
        }
        Some(next)
    }

    /// OpenHero change: this is Bevy's `can_run`, and it says what the system has
    /// to wait for.
    fn has_to_wait(&self, system_index: usize, conditions: &Conditions) -> Option<Wait> {
        let running = |systems: &FixedBitSet| first_in_both(systems, &self.running_systems);
        let system_meta = &self.system_task_metadata[system_index];
        if system_meta.is_exclusive && self.num_running_systems > 0 {
            return Some(Wait::ForAll);
        }

        if !system_meta.is_send && self.local_thread_running {
            return Some(Wait::ForLocal);
        }

        // TODO: an earlier out if world's archetypes did not change
        for set_idx in conditions.sets_with_conditions_of_systems[system_index]
            .difference(&self.evaluated_sets)
        {
            if let Some(other) = running(&self.set_condition_conflicting_systems[set_idx]) {
                return Some(Wait::For(other));
            }
        }

        if let Some(other) = running(&system_meta.condition_conflicting_systems) {
            return Some(Wait::For(other));
        }

        if !self.skipped_systems.contains(system_index)
            && let Some(other) = running(&system_meta.conflicting_systems)
        {
            return Some(Wait::For(other));
        }

        None
    }

    /// OpenHero change: of the systems that would be looked at next, those that use
    /// the same data as this running one have to wait for it. This does for all of
    /// them at once what [`Self::has_to_wait`] does for one.
    fn hold_back_conflicting_systems(&mut self, system_index: usize) {
        let conflicting = &self.system_task_metadata[system_index].conflicting_systems;
        let blocks = (self.changed_systems.as_mut_slice().iter_mut())
            .zip(self.waiting[system_index].as_mut_slice())
            .zip(conflicting.as_slice())
            .zip(self.skipped_systems.as_slice());
        for (((changed, waiting), conflicting), skipped) in blocks {
            let held_back = *changed & conflicting & !skipped;
            *waiting |= held_back;
            *changed &= !held_back;
        }
    }

    /// # Safety
    /// * `world` must have permission to read any world data required by
    ///   the system's conditions: this includes conditions for the system
    ///   itself, and conditions for any of the system's sets.
    unsafe fn should_run(
        &mut self,
        system_index: usize,
        system: &mut ScheduleSystem,
        conditions: &mut Conditions,
        world: UnsafeWorldCell,
        error_handler: ErrorHandler,
    ) -> bool {
        let mut should_run = !self.skipped_systems.contains(system_index);

        for set_idx in conditions.sets_with_conditions_of_systems[system_index].ones() {
            if self.evaluated_sets.contains(set_idx) {
                continue;
            }

            // Evaluate the system set's conditions.
            // SAFETY:
            // - The caller ensures that `world` has permission to read any data
            //   required by the conditions.
            let set_conditions_met = unsafe {
                evaluate_and_fold_conditions(
                    &mut conditions.set_conditions[set_idx],
                    world,
                    error_handler,
                    system,
                    true,
                )
            };

            if !set_conditions_met {
                let skipped = &conditions.systems_in_sets_with_conditions[set_idx];
                self.skipped_systems.union_with(skipped);
                // OpenHero change: these no longer wait for the data they use. The
                // new ones are looked at later anyway.
                let waiting = skipped
                    .intersection(&self.ready_systems)
                    .filter(|system| !self.new_systems.contains(*system));
                self.changed_systems.extend(waiting);
            }

            should_run &= set_conditions_met;
            self.evaluated_sets.insert(set_idx);
        }

        // Evaluate the system's conditions.
        // SAFETY:
        // - The caller ensures that `world` has permission to read any data
        //   required by the conditions.
        let system_conditions_met = unsafe {
            evaluate_and_fold_conditions(
                &mut conditions.system_conditions[system_index],
                world,
                error_handler,
                system,
                false,
            )
        };

        if !system_conditions_met {
            self.skipped_systems.insert(system_index);
        }

        should_run &= system_conditions_met;

        should_run
    }

    /// # Safety
    /// - Caller must not alias systems that are running.
    /// - `is_exclusive` must have returned `false` for the specified system.
    /// - `world` must have permission to access the world data
    ///   used by the specified system.
    unsafe fn spawn_system_task(&mut self, context: &Context, system_index: usize) {
        // SAFETY: this system is not running, no other reference exists
        let system = &mut unsafe { &mut *context.environment.systems[system_index].get() }.system;
        // Move the full context object into the new future.
        let context = *context;

        let system_meta = &self.system_task_metadata[system_index];
        // OpenHero change: the main thread runs this system for the render world.
        // After that it has to go on with its own schedule.
        let for_another_thread = !system_meta.is_send && !context.local_on_scope;

        let task = async move {
            // SAFETY:
            // - The caller ensures that we have permission to
            // access the world data used by the system.
            // - `is_exclusive` returned false
            let took = unsafe { context.run_system(system) };
            context.system_completed(system_index, took);
            with_busy(for_another_thread || BUSY.get(), || context.tick_executor());
        };

        if system_meta.is_send {
            context.scope.spawn(task);
        } else {
            self.local_thread_running = true;
            context.scope.spawn_on_external(task);
        }
    }

    /// # Safety
    /// Caller must ensure no systems are currently borrowed.
    unsafe fn spawn_exclusive_system_task(&mut self, context: &Context, system_index: usize) {
        // SAFETY: this system is not running, no other reference exists
        let system = &mut unsafe { &mut *context.environment.systems[system_index].get() }.system;
        // Move the full context object into the new future.
        let context = *context;

        if is_apply_deferred(&**system) {
            // TODO: avoid allocation
            let unapplied_systems = self.unapplied_systems.clone();
            self.unapplied_systems.clear();
            let task = async move {
                // SAFETY: `can_run` returned true for this system, which means
                // that no other systems currently have access to the world.
                let world = unsafe { context.environment.world_cell.world_mut() };
                let res = apply_deferred(&unapplied_systems, context.environment.systems, world);
                context.keep_panic(res, system);
                context.system_completed(system_index, 0);
                context.tick_executor();
            };

            context.scope.spawn_on_scope(task);
        } else {
            let task = async move {
                // SAFETY: `can_run` returned true for this system, which means
                // that no other systems currently have access to the world.
                let took = unsafe { context.run_exclusive_system(system) };
                context.system_completed(system_index, took);
                context.tick_executor();
            };

            context.scope.spawn_on_scope(task);
        }

        self.exclusive_running = true;
        self.local_thread_running = true;
    }

    fn finish_system_and_handle_dependents(&mut self, result: SystemResult) {
        let SystemResult { system_index, took } = result;

        // OpenHero change: one long run among many short ones does not make a
        // system a long one.
        let usual = &mut self.usual_time[system_index];
        *usual = match *usual {
            u32::MAX => took,
            before if took < before => before / 2 + took / 2,
            before => before - before / 8 + took / 8,
        };

        if self.system_task_metadata[system_index].is_exclusive {
            self.exclusive_running = false;
        }

        if !self.system_task_metadata[system_index].is_send {
            self.local_thread_running = false;
        }

        debug_assert!(self.num_running_systems >= 1);
        self.num_running_systems -= 1;
        self.running_systems.remove(system_index);

        // OpenHero change: only the systems that have waited for this one are
        // looked at again.
        let Self {
            waiting,
            waiting_for_all,
            waiting_for_local,
            ready_systems,
            changed_systems,
            ..
        } = self;
        let mut look_again = |systems: &mut FixedBitSet| {
            // Some of them may have been skipped meanwhile.
            systems.intersect_with(ready_systems);
            changed_systems.union_with(systems);
            systems.clear();
        };
        look_again(&mut waiting[system_index]);
        if self.num_running_systems == 0 {
            look_again(waiting_for_all);
        }
        if !self.local_thread_running {
            look_again(waiting_for_local);
        }

        self.completed_systems.insert(system_index);
        self.unapplied_systems.insert(system_index);

        self.signal_dependents(system_index);
    }

    fn skip_system_and_signal_dependents(&mut self, system_index: usize) {
        self.completed_systems.insert(system_index);
        self.signal_dependents(system_index);
    }

    fn signal_dependents(&mut self, system_index: usize) {
        for &dep_idx in &self.system_task_metadata[system_index].dependents {
            let remaining = &mut self.num_dependencies_remaining[dep_idx];
            debug_assert!(*remaining >= 1);
            *remaining -= 1;
            if *remaining == 0 && !self.completed_systems.contains(dep_idx) {
                self.ready_systems.insert(dep_idx);
                self.new_systems.insert(dep_idx);
            }
        }
    }
}

fn apply_deferred(
    unapplied_systems: &FixedBitSet,
    systems: &[SyncUnsafeCell<SystemWithAccess>],
    world: &mut World,
) -> Result<(), Box<dyn Any + Send>> {
    for system_index in unapplied_systems.ones() {
        // SAFETY: none of these systems are running, no other references exist
        let system = &mut unsafe { &mut *systems[system_index].get() }.system;
        let res = with_busy(true, || {
            std::panic::catch_unwind(AssertUnwindSafe(|| {
                system.apply_deferred(world);
            }))
        });
        if let Err(payload) = res {
            #[cfg(feature = "std")]
            #[expect(clippy::print_stderr, reason = "Allowed behind `std` feature gate.")]
            {
                eprintln!(
                    "Encountered a panic when applying buffers for system `{}`!",
                    system.name()
                );
            }
            return Err(payload);
        }
    }
    Ok(())
}

/// # Safety
/// - `world` must have permission to read any world data
///   required by `conditions`.
unsafe fn evaluate_and_fold_conditions(
    conditions: &mut [ConditionWithAccess],
    world: UnsafeWorldCell,
    error_handler: ErrorHandler,
    for_system: &ScheduleSystem,
    on_set: bool,
) -> bool {
    #[expect(
        clippy::unnecessary_fold,
        reason = "Short-circuiting here would prevent conditions from mutating their own state as needed."
    )]
    conditions
        .iter_mut()
        .map(|ConditionWithAccess { condition, .. }| {
            // SAFETY:
            // - The caller ensures that `world` has permission to read any data
            //   required by the condition.
            unsafe { __rust_begin_short_backtrace::readonly_run_unsafe(&mut **condition, world) }
                .unwrap_or_else(|err| {
                    if let RunSystemError::Failed(err) = err {
                        error_handler(
                            err,
                            ErrorContext::RunCondition {
                                name: condition.name(),
                                last_run: condition.get_last_run(),
                                system: for_system.name(),
                                on_set,
                            },
                        );
                    };
                    false
                })
        })
        .fold(true, |acc, res| acc && res)
}

/// New-typed [`ThreadExecutor`] [`Resource`] that is used to run systems on the main thread
#[derive(Resource, Clone)]
pub struct MainThreadExecutor(pub Arc<ThreadExecutor<'static>>);

impl Default for MainThreadExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl MainThreadExecutor {
    /// Creates a new executor that can be used to run systems on the main thread.
    pub fn new() -> Self {
        MainThreadExecutor(TaskPool::get_thread_executor())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        prelude::Resource,
        schedule::{IntoScheduleConfigs, MultiThreadedExecutor, Schedule},
        system::Commands,
        world::World,
    };

    #[derive(Resource)]
    struct R;

    #[test]
    fn skipped_systems_notify_dependents() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.set_executor(MultiThreadedExecutor::new());
        schedule.add_systems(
            (
                (|| {}).run_if(|| false),
                // This system depends on a system that is always skipped.
                |mut commands: Commands| {
                    commands.insert_resource(R);
                },
            )
                .chain(),
        );
        schedule.run(&mut world);
        assert!(world.get_resource::<R>().is_some());
    }

    /// Regression test for a weird bug flagged by MIRI in
    /// `spawn_exclusive_system_task`, related to a `&mut World` being captured
    /// inside an `async` block and somehow remaining alive even after its last use.
    #[test]
    fn check_spawn_exclusive_system_task_miri() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.set_executor(MultiThreadedExecutor::new());
        schedule.add_systems(((|_: Commands| {}), |_: Commands| {}).chain());
        schedule.run(&mut world);
    }
}
