# bevy_pbr with OpenHero's changes

This folder is a copy of the `bevy_pbr` 0.19.1 crate from [Bevy](https://github.com/bevyengine/bevy), as published on crates.io. Bevy is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE-MIT` and `LICENSE-APACHE` hold the licence texts.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy use this copy.

## OpenHero's changes

The first change is marked "OpenHero patch" in `src/material_bind_groups.rs`. The others are marked "OpenHero change" wherever they touch a file.

- **Freed materials give back their place.** `get_bindless_index_table` searches a sorted list, and its two orderings were swapped. A material that extends `StandardMaterial` has two lists of resources, and the search never found the first one. Every change to such a material therefore kept its old textures and its old place in the material buffer for good. The buffer is uploaded whole after a change, so the frame rate fell for as long as the game ran.

- **Lamps have their own shadow texture.** The application can set its size and supply the projection of each spot light's shadow map. `docs/BEVY-ENGINE-CHANGES-NEEDED.md` describes the change. The new files are `src/render/spot_shadow.rs` and `src/render/spot_shadow.wgsl`.

- **Lamp shadow maps are kept while nothing in them moves.** The application gives a spot light a `SpotLightShadowRevision` and changes its number whenever a caster comes, leaves, moves or changes its mesh. While the number stays the same, the renderer skips the light's shadow pass and the map of an earlier frame stays in the texture. The renderer itself watches the light's projection, its place in the texture, and the materials and pipelines of its casters. Maps that share a layer are drawn together, because a layer is cleared as a whole. The new file is `src/render/spot_shadow_cache.rs`.

- **A new environment map does not cost a long frame.** `generate_environment_map_light` in `src/light_probe/generate.rs` makes an empty texture that the graphics chip fills later. Bevy first filled as much memory with zeros, 50 MB for a map with sides of 1,024 pixels, and then threw them away.

- **Compressed normal maps cannot make a pixel black.** A normal map with two channels leaves the third one to the shader, which works it out with a square root. A steep normal can come out of the compression a little longer than 1, and the number under the root is then below 0. The change is in `apply_normal_mapping` in `src/render/pbr_functions.wgsl`.

Bevy 0.20 has the first fix (pull request 25848). The other changes must be carried over by hand when OpenHero moves to a newer Bevy.
