# bevy_ecs with OpenHero's change

This folder is a copy of the `bevy_ecs` 0.19.1 crate from [Bevy](https://github.com/bevyengine/bevy), as published on crates.io. Bevy is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE-MIT` and `LICENSE-APACHE` hold the licence texts. The crate's examples are left out.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy use this copy.

## Why OpenHero changes it

Bevy runs the systems of a schedule on several threads. It makes a task for every system and hands it to another thread. Each time a system has finished, it also checks all waiting systems again. OpenHero has about 1,500 systems that run in every frame, and most of them take a few microseconds. So handing them out took longer than the systems themselves. On a test machine, a schedule with 474 empty systems took 4.2 ms with three threads and 0.01 ms with one.

Bevy 0.20.1 works the same way.

## The change

The change is in `src/schedule/executor/multi_threaded.rs`. It is marked "OpenHero change" wherever it touches the file.

- **A thread runs short systems itself.** The executor measures every system. A system that takes less than 50 microseconds on average stays on the threads that run systems already.

- **Only long systems that can run at the same time go to other threads.** A thread keeps the first long system that it finds, and runs it when there are no short ones left. It hands the further long ones to other threads. If short systems hold up the one that it has kept for more than 50 microseconds, another thread gets that one too.

- **A waiting system is only checked again when something has changed for it.** The executor notes which running system it waits for, and checks it again when that one has finished. Systems that wait for the same running system are put aside together.

- **Exclusive systems and commands stay on the thread of the schedule.** They always ran there. If this thread finds them itself, it now runs them without a task.

- **A thread that is inside of a system hands everything out, as in Bevy.** A system that splits its work runs other tasks while it waits for its parts. It has to go on soon, so its thread does not begin a row of other systems. The same is true for the main thread when it runs a system for the render world.

The systems start in the same order as in Bevy. Each pass over the ready systems finds the same ones that Bevy would have found.

What Bevy promises about a schedule stays the same. Systems that use the same data do not run at once. A system starts after all those that it depends on, and it sees their commands. An exclusive system is alone.

## What is different for a system

- Most systems of the main world now run on the main thread. Before, they ran on Bevy's threads. Windows gives the main thread a stack of 1 MB, and Bevy's threads have 2 MB.
- A system that waits for a file or a lock holds up the short systems that come after it.

## How it was tested

A test program runs random schedules and checks all promises above. `crates/viewer/src/schedule_tests.rs` is a short form of it.

- The program ran 6,823 random schedules, each of them 14 times, on one to four threads. In two fifths of them, two worlds shared the threads, as the main world and the render world of the game do. It found no fault.
- 26 mistakes were put into the executor on purpose, one at a time. The program noticed 24 of them. The other two only change the order in which systems start, and a small test for the order noticed both.
- Bevy's own tests of this crate give the same result as without the change.
- In the game's own schedules, 23,422 pairs of systems use the same data and have no fixed order. 42 of these pairs run in another order than before in most frames. For 33 of the 42, the order changed from frame to frame before.

A build for testing ran the game without SWTOR's files, on a machine with two threads for systems. The main thread worked for 37.6 ms of each frame without the change, and for 24.6 ms with it. The thread for the drawing worked for 14.3 ms without the change, and for 10.9 ms with it.
