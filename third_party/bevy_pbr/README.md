# bevy_pbr with OpenHero's changes

This folder is a copy of the `bevy_pbr` 0.19.1 crate from [Bevy](https://github.com/bevyengine/bevy), as published on crates.io. Bevy is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE-MIT` and `LICENSE-APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy use this copy.

## OpenHero's changes

The first change is marked "OpenHero patch" in `src/material_bind_groups.rs`. The second is marked "OpenHero change" wherever it touches a file.

- **Freed materials give back their place.** `get_bindless_index_table` searches a sorted list, and its two orderings were swapped. A material that extends `StandardMaterial` has two lists of resources, and the search never found the first one. Every change to such a material therefore kept its old textures and its old place in the material buffer for good. The buffer is uploaded whole after a change, so the frame rate fell for as long as the game ran.

- **Lamps have their own shadow texture.** The application can set its size and supply the projection of each spot light's shadow map. `docs/BEVY-ENGINE-CHANGES-NEEDED.md` describes the change. The new files are `src/render/spot_shadow.rs` and `src/render/spot_shadow.wgsl`.

Bevy 0.20 has the first fix (pull request 25848). The shadow change must be carried over by hand when OpenHero moves to a newer Bevy.
