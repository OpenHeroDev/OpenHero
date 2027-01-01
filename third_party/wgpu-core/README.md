# wgpu-core with OpenHero's changes

This folder is a copy of the `wgpu-core` 29.0.4 crate from [wgpu](https://github.com/gfx-rs/wgpu), as published on crates.io. wgpu is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE.MIT` and `LICENSE.APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy's wgpu use this copy. Ruffle uses wgpu 30, which this copy does not touch.

## Why OpenHero changes it

Bevy puts up to 2,048 textures of many materials into one bind group. wgpu-core looked at every one of them each time a pass used the group, and again when the frame was submitted. In a scene with 1,500 objects and 2,800 textures it looked at 83,649 textures for one frame. In a fight on a Steam Deck, the drawing thread spent about half of its time on finishing and submitting the commands of a frame.

wgpu's authors know this. It is described in their issues 9738, 11158 and 8510, which were open when this copy was made.

## OpenHero's changes

The changes are marked "OpenHero change" wherever they touch a file. They only save work. What is drawn and which mistakes are reported stays the same.

- **A bind group is only searched for destroyed resources after something was destroyed.** The lock in `src/snatch.rs` counts the textures and buffers that were destroyed by hand. A bind group remembers the count at which all its resources were there. See `BindGroup::try_raw` in `src/binding_model.rs`.

- **A bind group whose resources all hold data is not asked about it again.** wgpu clears a texture or a buffer that is read before anything was written to it. Only a render pass can take the data away again, so only textures that a render pass can draw to are still asked. See `flush_bindings_helper` in `src/command/pass.rs`.

- **Textures that a pass can only read have no place in the lists of a command buffer.** Such a texture has no other usages than `TEXTURE_BINDING`, `COPY_SRC` and `COPY_DST`. Its state can only change through a copy, a clear or an upload. So the bind group stands for all of them. When the frame is submitted, the group brings its textures into the state for reading, and it only looks at them if the state of such a texture changed since the last time. A command buffer that copies or clears such a texture itself is handled as before. See `Tracker::groups_bring_read_only` in `src/track/mod.rs` and `DeviceTextureTracker::set_read_only_and_drain_transitions` in `src/track/texture.rs`.

Builds with debug assertions have a check for the last change. `OPENHERO_CHECK_TEXTURES=1` switches it on. It looks at every texture again each time a group is used, and stops the program if one of them is in the wrong state. This makes the program much slower.

## How it was tested

A small program used textures in every way in a random order. It drew with them, copied, cleared, uploaded, discarded and destroyed them.

- The pictures of 32 random runs with 150 to 200 frames each were the same as with the published crate. So were the mistakes that wgpu reported after a texture was destroyed.
- 81 more runs had the check for the last change, and it never stopped the program.
- Vulkan's validation layers reported nothing in the 15 runs that had them.
- Five mistakes were put into the changes on purpose, one after the other. The pictures, the check or the validation layers showed each of them.

The time to record, finish and submit the scene above went from 13.6 ms to 3.9 ms.

When OpenHero moves to a newer Bevy, compare wgpu's own solution with this one. If it is as fast, drop this copy.
