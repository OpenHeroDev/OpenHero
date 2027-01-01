# wgpu-core with OpenHero's changes

This folder is a copy of the `wgpu-core` 29.0.4 crate from [wgpu](https://github.com/gfx-rs/wgpu), as published on crates.io. wgpu is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE.MIT` and `LICENSE.APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy and Ruffle use this copy. Both draw on the same device, Bevy from its drawing thread and Ruffle from the thread of SWTOR's interface. Only the tool `looktool` uses wgpu 30, which this copy does not touch.

## Why OpenHero changes it

Bevy puts up to 2,048 textures of many materials into one bind group. wgpu-core looked at every one of them each time a pass used the group, and again when the frame was submitted. In a scene with 1,500 objects and 2,800 textures it looked at 83,649 textures for one frame. In a fight on a Steam Deck, the drawing thread spent about half of its time on finishing and submitting the commands of a frame.

wgpu's authors know this. It is described in their issues 9738, 11158 and 8510, which were open when this copy was made.

## OpenHero's changes

The changes are marked "OpenHero change" wherever they touch a file. They only save work. What is drawn and which mistakes are reported stays the same.

- **A bind group is only searched for destroyed resources after something was destroyed.** The lock in `src/snatch.rs` counts the textures and buffers that were destroyed by hand. A bind group remembers the count at which all its resources were there. See `BindGroup::try_raw` in `src/binding_model.rs`.

- **A bind group whose resources all hold data is not asked about it again.** wgpu clears a texture or a buffer that is read before anything was written to it. Only a render pass can take the data away again, so only textures that a render pass can draw to are still asked. See `flush_bindings_helper` in `src/command/pass.rs`.

- **Textures that a pass can only read have no place in the lists of a command buffer.** Such a texture has no other usages than `TEXTURE_BINDING`, `COPY_SRC` and `COPY_DST`. Its state can only change through a copy, a clear or an upload. So the bind group stands for all of them. When the frame is submitted, the group brings its textures into the state for reading, and it only looks at them if the state of such a texture changed since the last time. A command buffer that copies or clears such a texture itself is handled as before. See `Tracker::groups_bring_read_only` in `src/track/mod.rs` and `DeviceTextureTracker::set_read_only_and_drain_transitions` in `src/track/texture.rs`.

- **Several threads can hand over textures at the same time.** `Queue::write_texture` copies the data of a texture into memory from which the graphics chip takes it. It held the lock for the commands of the next submit while it copied, so other threads had to wait. The data is now copied before the lock is taken. The commands are still recorded below the lock, so they keep the order of the calls. See `Queue::write_texture` in `src/device/queue.rs`.

Builds with debug assertions have a check for the third change. `OPENHERO_CHECK_TEXTURES=1` switches it on. It looks at every texture again each time a group is used, and stops the program if one of them is in the wrong state. This makes the program much slower.

## How it was tested

A small program used textures in every way in a random order. It drew with them, copied, cleared, uploaded, discarded and destroyed them.

- The pictures of 32 random runs with 150 to 200 frames each were the same as with the published crate. So were the mistakes that wgpu reported after a texture was destroyed.
- 81 more runs had the check for the third change, and it never stopped the program.
- Vulkan's validation layers reported nothing in the 15 runs that had them.
- Five mistakes were put into the changes on purpose, one after the other. The pictures, the check or the validation layers showed each of them.

A second program had three threads on one device, as the game has two. They drew with the same 256 textures, uploaded to them, copied to them, and replaced and destroyed them, all at the same time. Every pixel said which texture it came from and in which version.

- In 9,240 frames, 16.6 million pixels were checked. None was wrong.
- Vulkan's validation layers, which also looked for missing barriers, reported nothing in 1,944 frames.
- Three mistakes were put in on purpose. The check above or the validation layers noticed each of them.
- In the runs with the validation layers, only one thread at a time uploaded or submitted. Without that, the published crate shows a fault of its own. An upload on one thread can get in between another thread's barriers and its submit. The layers then report a wrong image layout, with this copy as well as with the published crate. It takes two threads that use the same texture at the same moment, one of them through `Queue::write_texture`. OpenHero does not do that.

The second program ran again after the change to `Queue::write_texture`. In 25,461 frames, 46.2 million pixels were checked, and none was wrong. Vulkan's validation layers reported nothing in 3,780 frames in which only one thread at a time uploaded or submitted. `crates/viewer/tests/image_uploads.rs` also makes textures on several threads and reads every byte of them back.

The time to record, finish and submit the scene above went from 13.6 ms to 3.9 ms.

When OpenHero moves to a newer Bevy, compare wgpu's own solution with this one. If it is as fast, drop this copy.
