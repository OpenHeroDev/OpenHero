//! The look tool's parts, kept apart from its window so each can be tested
//! without one.
//!
//! - [`npcs`] finds every `npp.` appearance record in an install and hands
//!   back the bytes of one.
//! - [`scene`] turns a look into the triangles the window draws.
//! - [`gl`] draws them in the window's own 3D view.
//! - [`thumbs`] draws one model small, for the picker's list.
//! - [`thumbcache`] keeps those pictures on disk, so a launch after the
//!   first does not draw them again.
//! - [`record`] reads the slots in those bytes and rewrites one.
//! - [`modpkg`] writes a restyle the way SWTOR Mod Manager reads it, which
//!   is what makes an edited look show in the game.
//! - [`manager`] finds the manager's own folder, where a new mod belongs.
//! - [`preview`] writes the draft as a look the viewer can wear.
//! - [`settings`] remembers the folder the last save went to.
//! - [`zipw`] is the zip those files go in.

pub mod anim;
pub mod designer_state;
pub mod gl;
pub mod manager;
pub mod modpkg;
pub mod npcs;
pub mod preview;
pub mod record;
pub mod scene;
pub mod settings;
pub mod shaders;
pub mod thumbcache;
pub mod thumbs;
pub mod url;
pub mod zipw;
