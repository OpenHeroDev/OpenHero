# bevy_mesh with OpenHero's change

This folder is a copy of the `bevy_mesh` 0.19.1 crate from [Bevy](https://github.com/bevyengine/bevy), as published on crates.io. Bevy is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE-MIT` and `LICENSE-APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy use this copy.

## Why OpenHero changes it

Bevy copies every new model into memory from which the graphics chip takes it. The vertices of a model lie in that memory one after the other, and each vertex holds its position, its normal and its other attributes. Bevy wrote the positions of all vertices first, then all normals, and so on.

On most graphics chips, this memory does not go through the caches of the processor. The processor collects what is written to it in blocks of 64 bytes. It is fast when whole blocks are written from the start to the end. It is slow when the program leaves a gap after every few bytes, which is what Bevy's order does.

In a log from a Steam Deck, the drawing thread needed 2.1 ms for each MB of models. An area on Tython has 269 MB of them, and they come in while the loading screen is up. New people and props in play bring more.

## The change

The change is in `Mesh::write_packed_vertex_buffer_data` in `src/mesh.rs`. It is marked "OpenHero change" wherever it touches the file.

The function now puts 8 KB of vertices together in ordinary memory and writes them in one go. Then it goes on with the next 8 KB. The bytes that it writes are the same as before.

## How it was tested

- `crates/viewer/src/mesh_packing_tests.rs` packs random models with one to five attributes and up to 5,000 vertices. It compares the result with a plain copy of each value. Four mistakes were put into the change on purpose, one at a time, and the test noticed each of them.
- A test program wrote vertices of four attributes with the processor's instructions for memory of this kind. One MB took 3.6 ms in Bevy's order and 0.4 ms in the new one. In ordinary memory, it took 0.44 ms in Bevy's order and 0.39 ms in the new one.

The change was not measured on a graphics chip yet. The game's log names `allocate_and_free_meshes` among the slowest parts when it takes long.
