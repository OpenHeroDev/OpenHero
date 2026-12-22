//! Compatibility facade re-exporting [`swtor_world`] and [`swtor_combat_data`]
//! so `crates/openhero/src/flash/**` and `hud_bridge.rs` stay untouched.

pub use swtor_combat_data::*;
pub use swtor_story::*;
pub use swtor_world::*;
