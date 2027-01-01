//! The install's own world data, read without a window: an area's spawned
//! NPCs and props, the object database behind them, and the appearance and
//! head a record resolves to. The viewer and the `tor` command both use it,
//! so a report and a running game agree on what the files say.

pub mod appearance;
pub mod arealist;
pub mod areas;
pub mod assembly;
pub mod atlas;
pub mod catalog;
pub mod clips;
pub mod clipset;
pub mod collision;
pub mod cover;
pub mod creator;
pub mod designer_catalog;
pub mod detail;
pub mod elevators;
pub mod face;
pub mod idles;
pub mod lighting;
pub mod lights;
pub mod loading;
pub mod looks;
pub mod map_notes;
pub mod materials;
pub mod minimap;
pub mod models;
pub mod music;
pub mod names;
pub mod new_items;
pub mod occluder_walls;
pub mod occlusion;
pub mod palette;
pub mod pcs;
pub mod platforms;
pub mod preset;
pub mod regions;
pub mod rest;
pub mod retarget;
pub mod sampler;
pub mod scripted_items;
pub mod sfx;
pub mod skin;
pub mod sparks;
pub mod spawners;
pub mod starting_items;
pub mod terrain;
pub mod ui;
pub mod wardrobe;
pub mod water;
