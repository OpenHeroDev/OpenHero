//! Random schedules that check what Bevy promises about its systems. OpenHero
//! has changed how Bevy runs them (see `third_party/bevy_ecs/README.md`).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use bevy::ecs::component::ComponentId;
use bevy::ecs::schedule::{MultiThreadedExecutor, ScheduleConfigs, SingleThreadedExecutor};
use bevy::ecs::system::{
    FilteredResourcesMutParamBuilder, NonSendMarker, ParamBuilder, ScheduleSystem, SystemState,
};
use bevy::ecs::world::FilteredResourcesMut;
use bevy::prelude::*;

#[derive(Resource, Default)]
struct Data<const N: usize>;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct Name(usize);

/// The kind of a system that has the whole world to itself.
const EXCLUSIVE: u32 = 0;

/// What a system does, and what it notes when it runs.
struct Step {
    id: usize,
    reads: Vec<usize>,
    writes: Vec<usize>,
    /// It starts after these.
    after: Vec<usize>,
    takes: Duration,
    /// Whether its condition holds in this run.
    holds: Arc<Vec<AtomicBool>>,
    seen: Arc<Seen>,
}

/// What all systems of one schedule have done in this run.
struct Seen {
    /// How many systems read each of the resources. It is -1 while one writes.
    users: [AtomicI32; 4],
    running: AtomicI32,
    done: Vec<AtomicU32>,
    /// Whose commands were applied.
    applied: Vec<AtomicU32>,
    home: ThreadId,
    faults: Mutex<Vec<String>>,
}

impl Seen {
    fn check(&self, right: bool, fault: impl FnOnce() -> String) {
        if !right {
            self.faults.lock().unwrap().push(fault());
        }
    }
}

impl Step {
    fn run(&self, commands: Option<Commands>) {
        let (id, seen) = (self.id, &self.seen);
        seen.running.fetch_add(1, SeqCst);
        for &r in &self.reads {
            let users = seen.users[r].fetch_add(1, SeqCst);
            seen.check(users >= 0, || format!("{id} reads {r} while it is written"));
        }
        for &w in &self.writes {
            let users = seen.users[w].swap(-1, SeqCst);
            seen.check(users == 0, || format!("{id} does not have {w} alone"));
        }
        for &other in &self.after {
            if self.holds[other].load(SeqCst) {
                let done = seen.done[other].load(SeqCst) == 1;
                seen.check(done, || format!("{id} starts before {other} has ended"));
                let applied = seen.applied[other].load(SeqCst) == 1;
                seen.check(applied, || format!("{id} misses the commands of {other}"));
            }
        }
        let started = Instant::now();
        while started.elapsed() < self.takes {
            std::hint::spin_loop();
        }
        match commands {
            Some(mut commands) => {
                let seen = seen.clone();
                commands.queue(move |_: &mut World| {
                    seen.applied[id].fetch_add(1, SeqCst);
                    let alone = seen.running.load(SeqCst) == 0;
                    seen.check(alone, || format!("the commands of {id} are not alone"));
                });
            }
            None => _ = seen.applied[id].fetch_add(1, SeqCst),
        }
        for &r in &self.reads {
            seen.users[r].fetch_sub(1, SeqCst);
        }
        for &w in &self.writes {
            seen.users[w].store(0, SeqCst);
        }
        seen.done[id].fetch_add(1, SeqCst);
        seen.running.fetch_sub(1, SeqCst);
    }

    fn at_home(&self) {
        let (id, home) = (self.id, std::thread::current().id() == self.seen.home);
        self.seen
            .check(home, || format!("{id} is on another thread"));
    }

    fn into_system(
        self,
        kind: u32,
        world: &mut World,
        data: [ComponentId; 4],
    ) -> ScheduleConfigs<ScheduleSystem> {
        let (reads, writes) = (self.reads.clone(), self.writes.clone());
        let uses = FilteredResourcesMutParamBuilder::new(move |uses| {
            for r in reads {
                uses.add_read_by_id(data[r]);
            }
            for w in writes {
                uses.add_write_by_id(data[w]);
            }
        });
        match kind {
            EXCLUSIVE => (move |_: &mut World| {
                self.at_home();
                let alone = self.seen.running.load(SeqCst) == 0;
                let id = self.id;
                self.seen
                    .check(alone, || format!("{id} is exclusive and not alone"));
                self.run(None);
            })
            .into_configs(),
            1 => {
                let state: SystemState<(FilteredResourcesMut, NonSendMarker)> =
                    (uses, ParamBuilder).build_state(world);
                state
                    .build_system(move |_: FilteredResourcesMut, _: NonSendMarker| {
                        self.at_home();
                        self.run(None);
                    })
                    .into_configs()
            }
            2..5 => {
                let state: SystemState<(FilteredResourcesMut, Commands)> =
                    (uses, ParamBuilder).build_state(world);
                state
                    .build_system(move |_: FilteredResourcesMut, commands: Commands| {
                        self.run(Some(commands));
                    })
                    .into_configs()
            }
            _ => (uses,)
                .build_state(world)
                .build_system(move |_: FilteredResourcesMut| self.run(None))
                .into_configs(),
        }
    }
}

#[test]
fn systems_keep_their_order_and_what_they_write_to_themselves() {
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    let mut last = 0x9e37_79b9_u32;
    let mut random = move |below: u32| {
        last ^= last << 13;
        last ^= last >> 17;
        last ^= last << 5;
        last % below
    };
    for case in 0..150 {
        let mut world = World::new();
        let data = [
            world.init_resource::<Data<0>>(),
            world.init_resource::<Data<1>>(),
            world.init_resource::<Data<2>>(),
            world.init_resource::<Data<3>>(),
        ];
        let count = 2 + random(60) as usize;
        let zeros = || (0..count).map(|_| AtomicU32::new(0)).collect::<Vec<_>>();
        let seen = Arc::new(Seen {
            users: default(),
            running: default(),
            done: zeros(),
            applied: zeros(),
            home: std::thread::current().id(),
            faults: default(),
        });
        let holds: Arc<Vec<AtomicBool>> =
            Arc::new((0..count).map(|_| AtomicBool::new(true)).collect());
        let mut conditional = vec![];
        let mut schedule = Schedule::default();
        for id in 0..count {
            let kind = random(24);
            let (mut reads, mut writes) = (vec![], vec![]);
            for resource in 0..data.len() {
                match random(6) {
                    _ if kind == EXCLUSIVE => writes.push(resource),
                    0 => writes.push(resource),
                    1 | 2 => reads.push(resource),
                    _ => {}
                }
            }
            let mut after: Vec<usize> = (0..random(3).min(id as u32))
                .map(|_| random(id as u32) as usize)
                .collect();
            after.dedup();
            let step = Step {
                id,
                reads,
                writes,
                after: after.clone(),
                takes: Duration::from_micros([0, 0, 0, 0, 10, 90][random(6) as usize]),
                holds: holds.clone(),
                seen: seen.clone(),
            };
            let mut system = step.into_system(kind, &mut world, data).in_set(Name(id));
            for other in after {
                system = system.after(Name(other));
            }
            if random(4) == 0 {
                conditional.push(id);
                let holds = holds.clone();
                system = system.run_if(move || holds[id].load(SeqCst));
            }
            schedule.add_systems(system);
        }
        for run in 0..6 {
            for &id in &conditional {
                holds[id].store(random(3) > 0, SeqCst);
            }
            schedule.run(&mut world);
            for id in 0..count {
                let wanted = u32::from(holds[id].load(SeqCst));
                let (done, applied) = (
                    seen.done[id].swap(0, SeqCst),
                    seen.applied[id].swap(0, SeqCst),
                );
                seen.check((done, applied) == (wanted, wanted), || {
                    format!("{id} ran {done} times and not {wanted} times")
                });
            }
            let faults = std::mem::take(&mut *seen.faults.lock().unwrap());
            assert!(faults.is_empty(), "case {case}, run {run}: {faults:?}");
        }
    }
}

/// The order in which 130 short systems run that do not need each other.
fn order_of_short_systems(schedule: &mut Schedule, runs: usize) -> Vec<Vec<usize>> {
    let order = Arc::new(Mutex::new(vec![]));
    for id in 0..130 {
        let order = order.clone();
        schedule.add_systems(move || order.lock().unwrap().push(id));
    }
    let mut world = World::new();
    let run = |_| {
        schedule.run(&mut world);
        std::mem::take(&mut *order.lock().unwrap())
    };
    (0..runs).map(run).collect()
}

#[test]
fn short_systems_run_in_the_order_of_the_schedule() {
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    let mut one_thread = Schedule::default();
    one_thread.set_executor(SingleThreadedExecutor::new());
    let wanted = order_of_short_systems(&mut one_thread, 1).remove(0);
    let mut many_threads = Schedule::default();
    many_threads.set_executor(MultiThreadedExecutor::new());
    let orders = order_of_short_systems(&mut many_threads, 40);
    // Nobody knows in the first run that they are short, and a system that is
    // interrupted can count as a long one later.
    let right = orders.iter().filter(|order| **order == wanted).count();
    assert!(right >= 10, "only {right} of 40 runs are in order");
}
