//! Names the living enemies that the player cannot see, once each, in the log.
//!
//! An enemy that fights without a visible body is a fault, and the log line
//! says which part of the body is missing. The check runs once a second and
//! looks only at enemies that fight or stand near the player. It allocates
//! nothing as long as every enemy can be seen.

use bevy::ecs::system::SystemParam;

use super::*;

/// Seconds between two checks.
const CHECK_SECS: f32 = 1.0;

/// How long an enemy has to stay unseen before the log names it, in seconds.
/// A body that was just made gets its meshes and its visibility in this time.
const GRACE_SECS: f32 = 6.0;

/// An enemy that no check looked at for this long starts its time anew, in
/// seconds.
const GAP_SECS: f32 = 2.5;

/// An enemy that does not fight is checked within this distance of the player,
/// in centimetres.
const NEAR_CM: i64 = 4_000;

/// How far below its post and its patrol route an enemy has to be to count as
/// fallen, in centimetres.
const FAR_BELOW_CM: i32 = 2_000;

/// Why the player cannot see an enemy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unseen {
    NoBody,
    HiddenRoot,
    NoMesh,
    HiddenMeshes,
    FarBelow,
}

impl Unseen {
    fn text(self) -> &'static str {
        match self {
            Self::NoBody => "it has no body",
            Self::HiddenRoot => "its whole body is hidden",
            Self::NoMesh => "its body has no mesh",
            Self::HiddenMeshes => "every mesh of its body is hidden",
            Self::FarBelow => "it is far below the place where it was put",
        }
    }
}

/// What there is to see below an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Meshes {
    None,
    Hidden,
    Shown,
}

/// The visibility that the last frame was drawn with, and whether the entity
/// has a mesh. A system that hides a body later in the frame counts this way.
type Drawn<'w, 's> = Query<'w, 's, (&'static InheritedVisibility, Has<Mesh3d>)>;

/// The best of the meshes at `entity` and below it.
fn meshes_below(entity: Entity, children: &Query<&Children>, drawn: &Drawn) -> Meshes {
    let mut best = match drawn.get(entity) {
        Ok((shown, true)) if shown.get() => return Meshes::Shown,
        Ok((_, true)) => Meshes::Hidden,
        _ => Meshes::None,
    };
    if let Ok(below) = children.get(entity) {
        for child in below.iter() {
            best = best.max(meshes_below(child, children, drawn));
            if best == Meshes::Shown {
                break;
            }
        }
    }
    best
}

/// Whether the check looks at `unit`, for a player who stands at `player`.
fn is_checked(unit: &sim::Unit, player: [i32; 3]) -> bool {
    let near = || {
        let apart = |i: usize| i64::from(unit.position[i]) - i64::from(player[i]);
        (0..3).map(|i| apart(i).pow(2)).sum::<i64>() <= NEAR_CM.pow(2)
    };
    unit.id != PLAYER && unit.hostile && unit.alive() && (unit.in_combat || near())
}

/// Whether `unit` is far below its post and every point of its patrol route.
fn is_far_below(unit: &sim::Unit) -> bool {
    let Some(brain) = &unit.brain else {
        return false;
    };
    let route = brain.patrol.iter().flat_map(|p| &p.waypoints);
    let lowest = route
        .map(|point| point.position[2])
        .fold(brain.home[2], i32::min);
    unit.position[2] < lowest.saturating_sub(FAR_BELOW_CM)
}

/// An enemy that cannot be seen, before the log names it.
struct Waiting {
    who: EntityId,
    since: f32,
    /// When a check last found it unseen.
    last: f32,
}

/// What the check remembers between two looks.
#[derive(Default)]
pub struct UnseenWatch {
    area: u32,
    next_at: f32,
    waiting: Vec<Waiting>,
    told: Vec<EntityId>,
}

impl UnseenWatch {
    /// Whether it is time for a check. A new area starts everything anew,
    /// because its enemies may get the ids of the old ones.
    fn due(&mut self, area: u32, now: f32) -> bool {
        if self.area != area {
            self.area = area;
            self.waiting.clear();
            self.told.clear();
        }
        if now < self.next_at {
            return false;
        }
        self.next_at = now + CHECK_SECS;
        true
    }

    /// Notes whether `who` can be seen at the time `now`. True once for each
    /// enemy, when it was unseen for [`GRACE_SECS`].
    fn note(&mut self, who: EntityId, unseen: bool, now: f32) -> bool {
        if !unseen {
            self.waiting.retain(|w| w.who != who);
            return false;
        }
        if self.told.contains(&who) {
            return false;
        }
        let Some(at) = self.waiting.iter().position(|w| w.who == who) else {
            self.waiting.push(Waiting {
                who,
                since: now,
                last: now,
            });
            return false;
        };
        let one = &mut self.waiting[at];
        if now - one.last > GAP_SECS {
            one.since = now;
        }
        one.last = now;
        if now - one.since < GRACE_SECS {
            return false;
        }
        self.waiting.swap_remove(at);
        self.told.push(who);
        true
    }
}

/// What the check reads from the drawn world, and what it remembers.
#[derive(SystemParam)]
pub struct UnseenCheck<'w, 's> {
    generation: Option<Res<'w, openhero_state::AreaGeneration>>,
    children: Query<'w, 's, &'static Children>,
    drawn: Drawn<'w, 's>,
    watch: Local<'s, UnseenWatch>,
}

impl UnseenCheck<'_, '_> {
    /// Looks at the enemies when a second has passed since the last time, and
    /// names those that stayed unseen. `body_of` finds the body of a unit.
    pub(crate) fn run(&mut self, g: &Game, now: f32, body_of: impl Fn(EntityId) -> Option<Entity>) {
        let area = self.generation.as_deref().map_or(0, |area| area.0);
        if !self.watch.due(area, now) {
            return;
        }
        let Some(player) = g.world.unit(PLAYER).map(|me| me.position) else {
            return;
        };
        for unit in &g.world.units {
            if !is_checked(unit, player) {
                continue;
            }
            let why = self.why_unseen(unit, body_of(unit.id));
            if self.watch.note(unit.id, why.is_some(), now)
                && let Some(why) = why
            {
                name_unseen(g, unit, why);
            }
        }
    }

    fn why_unseen(&self, unit: &sim::Unit, body: Option<Entity>) -> Option<Unseen> {
        let Some(root) = body else {
            return Some(Unseen::NoBody);
        };
        if self.drawn.get(root).is_ok_and(|(shown, _)| !shown.get()) {
            return Some(Unseen::HiddenRoot);
        }
        match meshes_below(root, &self.children, &self.drawn) {
            Meshes::None => Some(Unseen::NoMesh),
            Meshes::Hidden => Some(Unseen::HiddenMeshes),
            Meshes::Shown => is_far_below(unit).then_some(Unseen::FarBelow),
        }
    }
}

/// Writes the log line for an enemy that the player cannot see.
fn name_unseen(g: &Game, unit: &sim::Unit, why: Unseen) {
    let record = g
        .foe_records
        .get(&unit.id)
        .map_or("unknown", String::as_str);
    let spawner = g
        .foe_spawners
        .get(&unit.id)
        .map_or("unknown", |(spawner, _)| spawner.as_str());
    warn!(
        "foes: the player cannot see enemy #{} because {}. Its record is {record} and its spawner is {spawner}. It is at {:?}, its post is at {:?}, it has {} of {} health, and it {} in combat.",
        unit.id.0,
        why.text(),
        to_bevy(unit.position),
        unit.brain.as_ref().map(|brain| to_bevy(brain.home)),
        unit.hp,
        unit.max_hp,
        if unit.in_combat { "is" } else { "is not" },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    const FOE: EntityId = EntityId(7);

    fn foe(at: [i32; 3], home: [i32; 3]) -> sim::Unit {
        let mut foe = sim::Unit::new(FOE, 100, at, true);
        foe.brain = Some(sim::ai::Brain::swtor(home, vec![], 300, 1_000, None));
        foe
    }

    #[test]
    fn an_unseen_enemy_is_named_once_and_only_after_a_while() {
        let mut watch = UnseenWatch::default();
        let named: Vec<i32> = (0..30)
            .filter(|s| watch.note(FOE, true, *s as f32))
            .collect();
        assert_eq!(named, [GRACE_SECS as i32]);
    }

    #[test]
    fn a_body_that_loads_in_time_is_not_named() {
        let mut watch = UnseenWatch::default();
        for s in 0..5 {
            assert!(!watch.note(FOE, true, s as f32));
        }
        assert!(!watch.note(FOE, false, 5.0));
        assert!(watch.waiting.is_empty());
        for s in 6..11 {
            assert!(!watch.note(FOE, true, s as f32));
        }
        // One that nobody looked at for a while starts anew.
        assert!(!watch.note(FOE, true, 60.0));
        assert!(!watch.note(FOE, true, 61.0));
    }

    #[test]
    fn nothing_is_kept_while_every_enemy_can_be_seen() {
        let mut watch = UnseenWatch::default();
        for s in 0..30 {
            assert!(!watch.note(FOE, false, s as f32));
        }
        assert_eq!(watch.waiting.capacity() + watch.told.capacity(), 0);
    }

    #[test]
    fn a_check_runs_once_a_second_and_a_new_area_forgets() {
        let mut watch = UnseenWatch::default();
        assert!(watch.due(1, 10.0));
        assert!(!watch.due(1, 10.5));
        assert!(watch.due(1, 11.0));
        watch.told.push(FOE);
        watch.due(2, 11.1);
        assert!(watch.told.is_empty());
    }

    #[test]
    fn only_living_enemies_that_fight_or_stand_near_are_checked() {
        let mut one = foe([3_000, 0, 0], [0; 3]);
        assert!(is_checked(&one, [0; 3]));
        one.position = [9_000, 0, 0];
        assert!(!is_checked(&one, [0; 3]));
        one.in_combat = true;
        assert!(is_checked(&one, [0; 3]));
        one.hostile = false;
        assert!(!is_checked(&one, [0; 3]));
        one.hostile = true;
        one.hp = 0;
        assert!(!is_checked(&one, [0; 3]));
    }

    #[test]
    fn a_patrol_down_a_hill_is_not_a_fall() {
        let mut one = foe([0, 0, -3_000], [0; 3]);
        assert!(is_far_below(&one));
        let valley = sim::ai::PatrolWaypoint {
            position: [0, 0, -2_900],
            pause_ms: 0,
        };
        let style = sim::ai::PatrolStyle::Forward;
        one.brain.as_mut().unwrap().patrol =
            Some(sim::ai::PatrolState::new(vec![valley], style, 8, 0));
        assert!(!is_far_below(&one));
    }

    #[test]
    fn a_body_is_seen_by_any_mesh_below_it() {
        let mut world = bevy::prelude::World::new();
        let root = world.spawn(InheritedVisibility::VISIBLE).id();
        let joint = world
            .spawn((InheritedVisibility::VISIBLE, ChildOf(root)))
            .id();
        let look = |world: &mut bevy::prelude::World| {
            world
                .run_system_once(move |children: Query<&Children>, drawn: Drawn| {
                    meshes_below(root, &children, &drawn)
                })
                .expect("the look")
        };
        assert_eq!(look(&mut world), Meshes::None);
        world.spawn((
            Mesh3d(Handle::default()),
            InheritedVisibility::HIDDEN,
            ChildOf(joint),
        ));
        assert_eq!(look(&mut world), Meshes::Hidden);
        world.spawn((
            Mesh3d(Handle::default()),
            InheritedVisibility::VISIBLE,
            ChildOf(joint),
        ));
        assert_eq!(look(&mut world), Meshes::Shown);
    }
}
