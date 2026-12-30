//! World interaction, cursor actions, range/eligibility states, and timed
//! placeable interaction channels.

/// SWTOR's contextual cursor action when hovering a world entity or placeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorAction {
    #[default]
    None,
    Attack,
    Talk,
    Interact,
    Loot,
    Open,
    Vendor,
    Taxi,
    Mail,
    Bank,
    GuildBank,
    Revive,
    Cast,
    Focus,
    SelfCast,
    ZoomIn,
    Drag,
    Disassemble,
    ReverseEngineer,
}

/// SWTOR's contextual cursor range/eligibility state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorState {
    #[default]
    Valid,
    OutOfRange,
    Restricted,
}

/// High-level category of an interactive world object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractableKind {
    HostileUnit,
    FriendlyNpc,
    LootCorpse,
    LootChest,
    Door,
    Terminal,
    MissionObject,
    Vendor,
    Taxi,
    Mailbox,
    CargoHold,
    /// A way into another area: a shuttle, a hangar door to the player's
    /// ship, or the ship's own door.
    AreaExit,
    /// Something that only looks like an object: a flag, a marker on the
    /// ground or an invisible aiming point. The player cannot use it.
    Decoration,
}

impl InteractableKind {
    /// Maps an interactable kind to its SWTOR cursor action.
    pub fn cursor_action(self) -> CursorAction {
        match self {
            InteractableKind::HostileUnit => CursorAction::Attack,
            InteractableKind::FriendlyNpc => CursorAction::Talk,
            InteractableKind::LootCorpse | InteractableKind::LootChest => CursorAction::Loot,
            InteractableKind::Door => CursorAction::Open,
            InteractableKind::Terminal
            | InteractableKind::MissionObject
            | InteractableKind::AreaExit => CursorAction::Interact,
            InteractableKind::Vendor => CursorAction::Vendor,
            InteractableKind::Taxi => CursorAction::Taxi,
            InteractableKind::Mailbox => CursorAction::Mail,
            InteractableKind::CargoHold => CursorAction::Bank,
            InteractableKind::Decoration => CursorAction::None,
        }
    }
}

/// Default world interaction reach in metres (4.0 m for NPCs, doors, terminals, loot).
pub const DEFAULT_INTERACT_REACH_M: f32 = 4.0;
/// Maximum player movement tolerance (metres) before a timed interaction channel cancels.
pub const INTERACT_MOVE_TOLERANCE_M: f32 = 0.5;

/// Oriented bounding box of an interactive object in Bevy world space (metres),
/// used for click raycasting and surface-distance reach checks on large doors
/// and placeables.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractBounds {
    pub origin: [f32; 3],
    /// Unit quaternion `[x, y, z, w]` rotating local box axes into world space.
    pub rotation: [f32; 4],
    pub local_min: [f32; 3],
    pub local_max: [f32; 3],
}

impl InteractBounds {
    fn rotate_by_conjugate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        // q^-1 = (-x, -y, -z, w) for unit quaternion q.
        let (qx, qy, qz, qw) = (-q[0], -q[1], -q[2], q[3]);
        let tx = 2.0 * (qy * v[2] - qz * v[1]);
        let ty = 2.0 * (qz * v[0] - qx * v[2]);
        let tz = 2.0 * (qx * v[1] - qy * v[0]);
        [
            v[0] + qw * tx + (qy * tz - qz * ty),
            v[1] + qw * ty + (qz * tx - qx * tz),
            v[2] + qw * tz + (qx * ty - qy * tx),
        ]
    }

    /// Shortest Euclidean distance in metres from `point` to the box surface (0 when inside).
    pub fn distance_to(&self, point: [f32; 3]) -> f32 {
        let rel = [
            point[0] - self.origin[0],
            point[1] - self.origin[1],
            point[2] - self.origin[2],
        ];
        let local = Self::rotate_by_conjugate(self.rotation, rel);
        let dx = (self.local_min[0] - local[0]).max(0.0).max(local[0] - self.local_max[0]);
        let dy = (self.local_min[1] - local[1]).max(0.0).max(local[1] - self.local_max[1]);
        let dz = (self.local_min[2] - local[2]).max(0.0).max(local[2] - self.local_max[2]);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// Ray-box intersection returning the entry distance along `dir` when hit in front of `origin`.
    pub fn ray_hit(&self, ray_origin: [f32; 3], ray_dir: [f32; 3]) -> Option<f32> {
        let rel = [
            ray_origin[0] - self.origin[0],
            ray_origin[1] - self.origin[1],
            ray_origin[2] - self.origin[2],
        ];
        let o = Self::rotate_by_conjugate(self.rotation, rel);
        let d = Self::rotate_by_conjugate(self.rotation, ray_dir);
        let mut t_min = 0.0_f32;
        let mut t_max = f32::INFINITY;
        for axis in 0..3 {
            if d[axis].abs() < 1e-6 {
                if o[axis] < self.local_min[axis] || o[axis] > self.local_max[axis] {
                    return None;
                }
            } else {
                let inv = 1.0 / d[axis];
                let mut t1 = (self.local_min[axis] - o[axis]) * inv;
                let mut t2 = (self.local_max[axis] - o[axis]) * inv;
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                t_min = t_min.max(t1);
                t_max = t_max.min(t2);
                if t_min > t_max {
                    return None;
                }
            }
        }
        (t_max >= t_min && t_max >= 0.0).then_some(t_min.max(0.0))
    }
}

/// Descriptor of an interactive object in the loaded area.
#[derive(Debug, Clone, PartialEq)]
pub struct Interactable {
    pub id: u64,
    pub name: String,
    pub record: String,
    pub kind: InteractableKind,
    /// Position in metres (play/Bevy world space).
    pub position: [f32; 3],
    /// Optional oriented bounding box in metres for click picking and reach checks.
    pub bounds: Option<InteractBounds>,
    pub reach_m: f32,
    /// Interaction channel time in milliseconds (0 = instant).
    pub channel_ms: u64,
    /// True when locked or ineligible (`CursorState::Restricted`).
    pub restricted: bool,
    /// True when phased out by visibility rules.
    pub phased_out: bool,
    /// For toggleable doors: whether the door is currently closed/blocking.
    pub closed: bool,
    /// Optional collider instance index for toggling door collision.
    pub collider_index: Option<usize>,
    /// Using it destroys it (a mission's "Destroy the …" object).
    pub destroys: bool,
    /// Its interact ability's record id and name, whose scripts the
    /// player's body plays while using it.
    pub use_ability: Option<(u64, String)>,
}

/// Resolved cursor hover result for one interactive object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverResult {
    pub id: u64,
    pub action: CursorAction,
    pub state: CursorState,
    pub distance_m: f32,
}

/// Resolves the contextual cursor action and range/eligibility state for `target`.
pub fn resolve_hover(player_pos: [f32; 3], target: &Interactable) -> HoverResult {
    let distance_m = target.bounds.map_or_else(
        || {
            let dx = target.position[0] - player_pos[0];
            let dy = target.position[1] - player_pos[1];
            let dz = target.position[2] - player_pos[2];
            (dx * dx + dy * dy + dz * dz).sqrt()
        },
        |b| b.distance_to(player_pos),
    );
    let state = if target.restricted {
        CursorState::Restricted
    } else if distance_m > target.reach_m {
        CursorState::OutOfRange
    } else {
        CursorState::Valid
    };
    HoverResult {
        id: target.id,
        action: target.kind.cursor_action(),
        state,
        distance_m,
    }
}

/// An in-progress timed placeable interaction channel (e.g., slicing a terminal
/// or activating a mission console).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractChannel {
    pub target_id: u64,
    pub started_ms: u64,
    pub ends_ms: u64,
    pub origin_pos: [f32; 3],
}

impl InteractChannel {
    pub fn start(target_id: u64, now_ms: u64, duration_ms: u64, origin_pos: [f32; 3]) -> Self {
        Self {
            target_id,
            started_ms: now_ms,
            ends_ms: now_ms.saturating_add(duration_ms),
            origin_pos,
        }
    }

    /// Completion fraction in `0.0..=1.0`.
    pub fn progress(&self, now_ms: u64) -> f32 {
        let span = self.ends_ms.saturating_sub(self.started_ms).max(1) as f32;
        (now_ms.saturating_sub(self.started_ms) as f32 / span).clamp(0.0, 1.0)
    }

    pub fn finished(&self, now_ms: u64) -> bool {
        now_ms >= self.ends_ms
    }

    /// Returns true if the player moved beyond `INTERACT_MOVE_TOLERANCE_M` (0.5 m).
    pub fn broken_by_move(&self, pos: [f32; 3]) -> bool {
        let dx = pos[0] - self.origin_pos[0];
        let dy = pos[1] - self.origin_pos[1];
        let dz = pos[2] - self.origin_pos[2];
        dx * dx + dy * dy + dz * dz > INTERACT_MOVE_TOLERANCE_M * INTERACT_MOVE_TOLERANCE_M
    }
}

/// A bag item being used over time (giving a companion a gift).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemCast {
    pub name: String,
    pub icon: String,
    /// Its `target_id` is the item's id.
    pub channel: InteractChannel,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_door() -> Interactable {
        Interactable {
            id: 7,
            name: "Airlock Door".into(),
            record: "plc.location.ship.door".into(),
            kind: InteractableKind::Door,
            position: [3.0, 0.0, 0.0],
            bounds: None,
            reach_m: DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: true,
            collider_index: Some(0),
            destroys: false,
            use_ability: None,
        }
    }

    #[test]
    fn hover_resolves_action_and_range_state() {
        let mut door = sample_door();
        let h = resolve_hover([0.0, 0.0, 0.0], &door);
        assert_eq!(h.action, CursorAction::Open);
        assert_eq!(h.state, CursorState::Valid);

        let far = resolve_hover([-5.0, 0.0, 0.0], &door);
        assert_eq!(far.state, CursorState::OutOfRange);

        door.restricted = true;
        let locked = resolve_hover([2.0, 0.0, 0.0], &door);
        assert_eq!(locked.state, CursorState::Restricted);
    }

    #[test]
    fn interact_channel_tracks_progress_and_move_cancel() {
        let ch = InteractChannel::start(7, 1_000, 2_000, [0.0, 0.0, 0.0]);
        assert!((ch.progress(2_000) - 0.5).abs() < 1e-4);
        assert!(!ch.finished(2_999));
        assert!(ch.finished(3_000));
        assert!(!ch.broken_by_move([0.3, 0.0, 0.0]));
        assert!(ch.broken_by_move([0.6, 0.0, 0.0]));
    }

    #[test]
    fn loot_chest_maps_to_loot_cursor_action() {
        let chest = Interactable {
            id: 9,
            name: "Security Chest".into(),
            record: "plc.location.esseles.chest_01".into(),
            kind: InteractableKind::LootChest,
            position: [2.0, 0.0, 0.0],
            bounds: None,
            reach_m: DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        };
        assert_eq!(chest.kind.cursor_action(), CursorAction::Loot);
        let hover = resolve_hover([0.0, 0.0, 0.0], &chest);
        assert_eq!(hover.action, CursorAction::Loot);
        assert_eq!(hover.state, CursorState::Valid);
    }

    #[test]
    fn wide_rotated_door_bounds_support_off_center_ray_hits_and_reach() {
        // Matches council_chamber_door: 10.81 m wide, 11.47 m tall, rotated 90 deg around Y.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let mut door = sample_door();
        door.position = [-424.916, -49.951, -443.491];
        door.bounds = Some(InteractBounds {
            origin: door.position,
            rotation: [0.0, s, 0.0, s],
            local_min: [-5.406, -0.039, -0.603],
            local_max: [5.406, 11.469, 0.025],
        });

        // Standing 2 m in front of the door and 4.5 m off-center is > 4 m from the center
        // point, but within 4 m of the door surface.
        let near_side = resolve_hover([-422.9, -49.951, -439.0], &door);
        assert_eq!(near_side.state, CursorState::Valid);
        assert!(near_side.distance_m < 2.5);

        // Ray aimed at the upper-side panel (y = -44.0, z = -440.0) hits the door box.
        let hit = door
            .bounds
            .unwrap()
            .ray_hit([-418.0, -44.0, -440.0], [-1.0, 0.0, 0.0]);
        assert!(hit.is_some());

        // Ray aimed beside the doorway (z = -435.0) misses.
        let miss = door
            .bounds
            .unwrap()
            .ray_hit([-418.0, -44.0, -435.0], [-1.0, 0.0, 0.0]);
        assert!(miss.is_none());
    }
}
