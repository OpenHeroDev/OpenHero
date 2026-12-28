# bevy_pbr with one fix

This folder is a copy of the `bevy_pbr` 0.19.1 crate from [Bevy](https://github.com/bevyengine/bevy), as published on crates.io. Bevy is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE-MIT` and `LICENSE-APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy use this copy.

## OpenHero's change

The change is marked "OpenHero patch" in `src/material_bind_groups.rs`.

- **Freed materials give back their place.** `get_bindless_index_table` searches a sorted list, and its two orderings were swapped. A material that extends `StandardMaterial` has two lists of resources, and the search never found the first one. Every change to such a material therefore kept its old textures and its old place in the material buffer for good. The buffer is uploaded whole after a change, so the frame rate fell for as long as the game ran.

Bevy 0.20 has the same fix (pull request 25848). Delete this folder and its `[patch.crates-io]` entry when OpenHero moves to Bevy 0.20 or later.
