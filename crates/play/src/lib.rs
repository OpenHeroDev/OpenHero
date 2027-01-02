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
pub mod cover;
pub mod interact;
pub mod motion;
pub mod queue;
pub mod repeat;
pub mod rotation;
pub mod steer;
pub mod tactical;
pub mod targeting;
pub mod weapon_feel;
pub mod wheel;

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

/// A natural cover spot of an area, in the sim's axes and centimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverPoint {
    /// Where the unit crouches.
    pub position: [i32; 3],
    /// The direction the cover protects from, in degrees (`0..360`). 0 is
    /// along +y and 90 is along +x.
    pub facing_deg: i32,
    /// Half the length of the cover's edge.
    pub half_length_cm: i32,
    /// Height of the edge above the spot. The game's data also has negative
    /// and very tall values.
    pub height_cm: i32,
}

/// What a unit does about cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverOrder {
    /// Leaves cover, or rolls to the nearest spot, or crouches in place if
    /// there is none.
    Toggle,
    /// Goes to this spot, by its index in the world's list. A unit in cover
    /// can go straight to another spot.
    Take(usize),
    /// Crouches in place.
    Crouch,
    Leave,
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
    /// Start (true) or stop (false) aiming with a ranged weapon.
    Aim(bool),
    /// Whose head or weak point the crosshair is on. Sent only when it
    /// changes.
    HeadAim(Option<EntityId>),
    Cover(CoverOrder),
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
    /// Land the next swing of a melee attack that waits for one. Sent only
    /// for a player whose melee attacks land one swing at a time.
    NextSwing,
    /// Fire the next shot of a ranged attack that waits for one. Sent only for
    /// a player whose ranged basic attack fires one shot at a time. Each shot
    /// goes where the player aims now.
    NextShot {
        aim: Aim,
    },
    /// The weapon of the attack that is playing passes through this unit. Sent
    /// only for a player whose swings hurt everyone they touch.
    SweepHit(EntityId),
    Jump,
    Interact(EntityId),
}
