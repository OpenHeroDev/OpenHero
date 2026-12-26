//! Between input and the sim. Input gives actions (`input` crate); this
//! crate turns them into **intents** the sim applies. Every way of playing
//! ends in the same intents:
//!
//! - classic: tab targeting, cursor free, camera behind on a mouse button;
//! - action camera: cursor locked, a reticle, the target is whoever the
//!   reticle is on (`targeting::soft_target`), abilities aim where you look;
//! - the one-button rotation: picks the next ability (`rotation`) and
//!   issues the same `Intent::Use` a key press would.
//!
//! So the sim never knows which was used, co-op stays in step, and the
//! rotation can do nothing a player couldn't.

pub mod attack;
pub mod bar;
pub mod camera;
pub mod interact;
pub mod motion;
pub mod queue;
pub mod repeat;
pub mod rotation;
pub mod steer;
pub mod tactical;
pub mod targeting;

/// An ability's id, as the GOM names it (`abl.*`); kept as a hash so a
/// renamed display string never breaks a binding or a rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AbilityId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Aim {
    /// The current target (classic) or the reticle's (action camera).
    Target(EntityId),
    /// A ground-targeted ability's point.
    Ground([f32; 3]),
    /// A direction, for cones and dashes in the action camera.
    Facing([f32; 3]),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    Use {
        ability: AbilityId,
        aim: Aim,
    },
    SetTarget(Option<EntityId>),
    /// In world directions (x east, y north), length at most 1. The viewer
    /// turns stick and key input by the camera's yaw before sending it.
    Move {
        x: f32,
        y: f32,
    },
    Dodge {
        x: f32,
        y: f32,
    },
    /// Start (true) or stop (false) blocking.
    Block(bool),
    /// Start (true) or stop (false) Action Mode combat sprint.
    Sprint(bool),
    /// Interrupt bash while blocking or via dedicated Bash keybind.
    Bash,
    /// Escape active stun, knockdown, or mezz in Action Mode.
    BreakFree,
    /// Quick light attack tap in Action Mode.
    LightAttack {
        ability: AbilityId,
        aim: Aim,
    },
    /// Begin charging a Heavy Attack in Action Mode.
    HeavyChargeStart,
    /// Release a charged Medium or Full Heavy Attack in Action Mode.
    HeavyAttack {
        ability: AbilityId,
        aim: Aim,
        charge_ms: u64,
        full: bool,
    },
    /// Cancel an active Heavy Attack charge (for example on defensive cancel).
    HeavyChargeCancel,
    Jump,
    Interact(EntityId),
}
