//! Keeps a body's old look on the screen until its new look can be drawn.
//!
//! A body that changes its look is built again as a new entity. The shaders
//! and textures of the new one may not be ready for some time, and Bevy
//! leaves a piece out of the picture until they are. [`LookSwap`] keeps the
//! new body hidden, and the old one goes on as the unit's body. The two change
//! places in one step when every piece of the new one can be drawn, or after
//! [`SWAP_LIMIT`].
//!
//! Only one of the two is ever shown. The new body also does without the
//! component that makes it the unit's body until then, so nothing moves it,
//! arms it or lights its weapons, and its cloth is not simulated.

use std::time::{Duration, Instant};

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;

use crate::piece_ready::{HeldPieces, PieceProbe, PieceSet, PiecesAhead};

/// How long the old look stays at most.
pub const SWAP_LIMIT: Duration = Duration::from_secs(3);

/// How many frames the old look stays at least. A new piece gets its final
/// material in the frame after it was made.
const MIN_FRAMES: u32 = 3;

/// On a new body that waits, hidden, until it can be drawn.
#[derive(Component)]
pub struct HeldLook;

/// On an old body that is shown until its new look can be drawn.
#[derive(Component)]
pub struct StandsIn;

/// What becomes of the old body once the new one is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retire {
    Despawn,
    /// It stays, hidden, for a later change back to it.
    Hide,
}

type Show = Box<dyn FnOnce(&mut World, Entity, Entity) + Send + Sync>;

/// One change of a body's look.
pub struct LookSwap {
    new: Entity,
    old: Entity,
    retire: Retire,
    camera: Option<Entity>,
    then: Option<Box<dyn FnOnce(&mut World) + Send + Sync>>,
}

impl LookSwap {
    /// `new` takes the place of `old`.
    pub fn new(new: Entity, old: Entity, retire: Retire) -> Self {
        Self {
            new,
            old,
            retire,
            camera: None,
            then: None,
        }
    }

    /// The camera that sees the body, when it is not the main one.
    pub fn seen_by(mut self, camera: Option<Entity>) -> Self {
        self.camera = camera;
        self
    }

    /// Runs `then` in the moment the new body is shown.
    pub fn then(mut self, then: impl FnOnce(&mut World) + Send + Sync + 'static) -> Self {
        self.then = Some(Box::new(then));
        self
    }

    /// Starts the change. `B` is the component that makes an entity the
    /// unit's body, such as `Body`. The old body keeps its own until the new
    /// one is shown. The new one keeps no `B` until then, whether or not it
    /// was made with one.
    ///
    /// The new body can already wait for an earlier change to end: then the
    /// look on the screen stays, the look that never came up is passed over,
    /// and the time limit goes on from the first change.
    pub fn start<B: Component>(self, commands: &mut Commands) {
        commands.queue(move |world: &mut World| begin::<B>(world, self));
    }
}

/// Removes a body together with the old look that may still stand in for it.
pub fn discard(commands: &mut Commands, body: Entity) {
    commands.queue(move |world: &mut World| {
        if let Some(swap) = world
            .get_resource_mut::<LookSwaps>()
            .and_then(|mut swaps| swaps.take_new(body))
        {
            retire(world, swap.old, swap.retire);
        }
        let _ = world.try_despawn(body);
    });
}

/// Despawns a body that is not needed any more. If it stands in for a new
/// look, it goes when that look is shown.
pub fn let_go(commands: &mut Commands, body: Entity) {
    commands.queue(move |world: &mut World| {
        if let Some(mut swaps) = world.get_resource_mut::<LookSwaps>()
            && let Some(swap) = swaps.waiting.iter_mut().find(|swap| swap.old == body)
        {
            swap.retire = Retire::Despawn;
            return;
        }
        let _ = world.try_despawn(body);
    });
}

struct Waiting {
    new: Entity,
    old: Entity,
    retire: Retire,
    camera: Option<Entity>,
    since: Instant,
    frames: u32,
    /// Whether an entity is still the unit's body.
    is_body: fn(&World, Entity) -> bool,
    show: Show,
}

/// The changes that wait for their new look.
#[derive(Resource, Default)]
pub struct LookSwaps {
    waiting: Vec<Waiting>,
}

impl LookSwaps {
    fn take_new(&mut self, new: Entity) -> Option<Waiting> {
        let at = self.waiting.iter().position(|w| w.new == new)?;
        Some(self.waiting.swap_remove(at))
    }

    fn take_old(&mut self, old: Entity) -> Option<Waiting> {
        let at = self.waiting.iter().position(|w| w.old == old)?;
        Some(self.waiting.swap_remove(at))
    }
}

/// Adds the systems that end a change of look.
pub struct LookSwapPlugin;

impl Plugin for LookSwapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LookSwaps>()
            .add_systems(PreUpdate, advance)
            .add_systems(
                PostUpdate,
                (
                    settle_broken
                        .run_if(any_waiting)
                        .before(TransformSystems::Propagate)
                        .before(VisibilitySystems::VisibilityPropagate)
                        .before(PieceSet::Gather),
                    gather.in_set(PieceSet::Gather),
                ),
            );
    }
}

fn any_waiting(swaps: Res<LookSwaps>) -> bool {
    !swaps.waiting.is_empty()
}

fn begin<B: Component>(world: &mut World, swap: LookSwap) {
    let LookSwap {
        new,
        mut old,
        retire: mut retire_as,
        camera,
        then,
    } = swap;
    if world.get_entity(new).is_err() {
        return;
    }
    if new == old {
        keep(world, new);
        return;
    }
    let mut since = Instant::now();
    let earlier = world.get_resource_mut::<LookSwaps>().map(|mut swaps| {
        let passed_over = swaps.take_new(old);
        let replaced = swaps.take_old(passed_over.as_ref().map_or(old, |w| w.old));
        (passed_over, replaced)
    });
    if let Some((passed_over, replaced)) = earlier {
        if let Some(earlier) = passed_over {
            // `old` was never shown. What is on the screen is the look before
            // it, and that one stays.
            retire(world, old, retire_as);
            old = earlier.old;
            retire_as = earlier.retire;
            since = earlier.since;
        }
        if let Some(earlier) = replaced {
            // Another body waited to replace the same old one. It stays
            // hidden, for whoever made it.
            if let Ok(mut other) = world.get_entity_mut(earlier.new) {
                other.remove::<HeldLook>();
            }
            if earlier.retire == Retire::Despawn {
                retire_as = Retire::Despawn;
            }
            since = since.min(earlier.since);
        }
    }
    if new == old {
        keep(world, new);
        return;
    }
    let mark = world.entity_mut(new).take::<B>();
    let waiting = Waiting {
        new,
        old,
        retire: retire_as,
        camera,
        since,
        frames: 0,
        is_body: |world, entity| world.get::<B>(entity).is_some(),
        show: Box::new(move |world: &mut World, new: Entity, old: Entity| {
            let from_old = world
                .get_entity_mut(old)
                .ok()
                .and_then(|mut old| old.take::<B>());
            if let Some(mark) = mark.or(from_old)
                && let Ok(mut new) = world.get_entity_mut(new)
            {
                new.insert(mark);
            }
            if let Some(then) = then {
                then(world);
            }
        }),
    };
    let old_is_shown = (waiting.is_body)(world, old) && !hidden(world, old);
    if !old_is_shown || !world.contains_resource::<LookSwaps>() {
        show(world, waiting, old_is_shown);
        return;
    }
    world.entity_mut(new).insert((HeldLook, Visibility::Hidden));
    world.entity_mut(old).insert(StandsIn);
    world.resource_mut::<LookSwaps>().waiting.push(waiting);
}

/// The body on the screen was chosen again, so whatever waited to replace it
/// stays hidden.
fn keep(world: &mut World, body: Entity) {
    let waiting = world
        .get_resource_mut::<LookSwaps>()
        .and_then(|mut swaps| swaps.take_old(body));
    if let Some(mut new) = waiting.and_then(|swap| world.get_entity_mut(swap.new).ok()) {
        new.remove::<HeldLook>();
    }
    world.entity_mut(body).remove::<StandsIn>();
}

fn hidden(world: &World, entity: Entity) -> bool {
    matches!(world.get::<Visibility>(entity), Some(Visibility::Hidden))
}

fn retire(world: &mut World, entity: Entity, how: Retire) {
    match how {
        Retire::Despawn => {
            let _ = world.try_despawn(entity);
        }
        Retire::Hide => {
            if let Ok(mut entity) = world.get_entity_mut(entity) {
                entity
                    .remove::<(StandsIn, HeldLook)>()
                    .insert(Visibility::Hidden);
            }
        }
    }
}

/// The new body takes the old one's place, and the old one goes. `follow` is
/// whether the new one also stands where the old one stood.
fn show(world: &mut World, waiting: Waiting, follow: bool) {
    let Waiting {
        new,
        old,
        retire: retire_as,
        show,
        ..
    } = waiting;
    let at = world.get::<Transform>(old).copied().filter(|_| follow);
    if let Ok(mut new) = world.get_entity_mut(new) {
        new.remove::<HeldLook>().insert(Visibility::Inherited);
        if let Some(at) = at
            && let Some(mut place) = new.get_mut::<Transform>()
        {
            place.translation = at.translation;
            place.rotation = at.rotation;
        }
    }
    show(world, new, old);
    retire(world, old, retire_as);
}

/// What to do with a change of look this frame.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Show,
    /// The new body is gone. Whoever removed it meant the whole body, so the
    /// old look goes too.
    Drop,
    /// Another body became the unit's body. The new one stays hidden, and the
    /// old one goes as planned.
    PassOver,
}

struct Facts {
    new_exists: bool,
    old_exists: bool,
    /// Whether somebody else has shown the new body already.
    new_shown: bool,
    old_is_body: bool,
    ready: bool,
    frames: u32,
    waited: Duration,
}

fn step(facts: &Facts) -> Step {
    if !facts.new_exists {
        Step::Drop
    } else if !facts.old_exists || facts.new_shown {
        Step::Show
    } else if !facts.old_is_body {
        Step::PassOver
    } else if facts.waited >= SWAP_LIMIT || (facts.ready && facts.frames >= MIN_FRAMES) {
        Step::Show
    } else {
        Step::Wait
    }
}

/// Ends the changes whose new look can be drawn. It runs before the bodies are
/// posed, so that a new body is in its pose when it first shows.
fn advance(world: &mut World) {
    settle(world, true);
}

/// Ends the changes that other code broke this frame, by removing, hiding or
/// showing one of the two bodies. Otherwise both or neither would be drawn.
fn settle_broken(world: &mut World) {
    settle(world, false);
}

fn settle(world: &mut World, new_frame: bool) {
    let waiting = std::mem::take(&mut world.resource_mut::<LookSwaps>().waiting);
    if waiting.is_empty() {
        return;
    }
    let probe = world.get_resource::<PieceProbe>().cloned();
    let mut kept = vec![];
    for mut swap in waiting {
        swap.frames += u32::from(new_frame);
        let ready = new_frame && probe.as_ref().is_some_and(|probe| probe.ready(swap.new));
        let new_exists = world.get_entity(swap.new).is_ok();
        let facts = Facts {
            new_exists,
            old_exists: world.get_entity(swap.old).is_ok(),
            new_shown: new_exists && !hidden(world, swap.new),
            old_is_body: (swap.is_body)(world, swap.old),
            ready,
            frames: swap.frames,
            waited: if new_frame {
                swap.since.elapsed()
            } else {
                Duration::ZERO
            },
        };
        match step(&facts) {
            Step::Wait => kept.push(swap),
            Step::Show => {
                if !ready && facts.waited >= SWAP_LIMIT {
                    warn!(
                        "a body's new look was shown after {:.1} s, before all of it could be drawn",
                        facts.waited.as_secs_f32()
                    );
                }
                show(world, swap, !facts.new_shown);
            }
            Step::Drop => retire(world, swap.old, swap.retire),
            Step::PassOver => {
                if let Ok(mut new) = world.get_entity_mut(swap.new) {
                    new.remove::<HeldLook>();
                }
                retire(world, swap.old, swap.retire);
            }
        }
    }
    if kept.is_empty()
        && let Some(probe) = probe
    {
        probe.forget_bodies();
    }
    world.resource_mut::<LookSwaps>().waiting.append(&mut kept);
}

/// Lists the pieces of the bodies that wait, and the [`PiecesAhead`].
fn gather(
    swaps: Res<LookSwaps>,
    ahead: Option<Res<PiecesAhead>>,
    mut held: ResMut<HeldPieces>,
    children: Query<&Children>,
    meshes: Query<(), With<Mesh3d>>,
) {
    let ahead = ahead.as_deref().and_then(|ahead| ahead.0.as_ref());
    if swaps.waiting.is_empty() && ahead.is_none() && held.bodies.is_empty() {
        return;
    }
    let held = &mut *held;
    held.bodies.clear();
    held.wanted.clear();
    for swap in &swaps.waiting {
        held.bodies.push((swap.new, swap.camera));
        held.wanted.extend(
            children
                .iter_descendants(swap.new)
                .filter(|entity| meshes.contains(*entity))
                .map(|entity| (swap.new, entity)),
        );
    }
    if let Some((name, pieces)) = ahead {
        held.bodies.push((*name, None));
        let meshes = pieces.iter().filter(|entity| meshes.contains(**entity));
        held.wanted.extend(meshes.map(|entity| (*name, *entity)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Component)]
    struct Unit(u32);

    #[derive(Resource, Default)]
    struct Shown(u32);

    fn world() -> World {
        let mut world = World::new();
        world.init_resource::<LookSwaps>();
        world.init_resource::<Shown>();
        world.insert_resource(PieceProbe::default());
        world
    }

    fn body(world: &mut World) -> Entity {
        world
            .spawn((Unit(1), Transform::default(), Visibility::Inherited))
            .id()
    }

    fn swap(world: &mut World, new: Entity, old: Entity, retire: Retire) {
        let swap = LookSwap::new(new, old, retire).then(|world| {
            world.resource_mut::<Shown>().0 += 1;
        });
        begin::<Unit>(world, swap);
        one_body(world);
    }

    /// Exactly one body is shown, and it alone is the unit's body.
    fn one_body(world: &mut World) -> Entity {
        let shown: Vec<Entity> = world
            .query::<(Entity, &Visibility)>()
            .iter(world)
            .filter(|(_, visibility)| **visibility != Visibility::Hidden)
            .map(|(entity, _)| entity)
            .collect();
        let units: Vec<Entity> = world
            .query_filtered::<Entity, With<Unit>>()
            .iter(world)
            .collect();
        assert_eq!(shown.len(), 1, "one body is shown");
        assert_eq!(shown, units, "the body that is shown is the unit's");
        shown[0]
    }

    fn frames(world: &mut World, count: u32) -> Entity {
        for _ in 0..count {
            advance(world);
            settle_broken(world);
            one_body(world);
        }
        one_body(world)
    }

    fn wait_out(world: &mut World) {
        for waiting in &mut world.resource_mut::<LookSwaps>().waiting {
            waiting.since = Instant::now()
                .checked_sub(SWAP_LIMIT)
                .expect("the clock is past the limit");
        }
    }

    #[test]
    fn the_old_look_stays_until_the_new_one_is_ready() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        world
            .entity_mut(old)
            .insert(Transform::from_xyz(1.0, 2.0, 3.0));
        swap(&mut world, new, old, Retire::Despawn);
        assert_eq!(frames(&mut world, 10), old);
        assert_eq!(world.resource::<Shown>().0, 0);

        let probe = world.resource::<PieceProbe>().clone();
        probe.answer_ready(new);
        assert_eq!(frames(&mut world, 1), new);
        assert!(world.get_entity(old).is_err());
        assert!(world.get::<HeldLook>(new).is_none());
        assert_eq!(world.get::<Unit>(new).map(|unit| unit.0), Some(1));
        assert_eq!(
            world.get::<Transform>(new).map(|t| t.translation),
            Some(Vec3::new(1.0, 2.0, 3.0))
        );
        assert_eq!(frames(&mut world, 5), new);
        assert_eq!(world.resource::<Shown>().0, 1);
    }

    #[test]
    fn a_ready_look_still_waits_for_its_final_materials() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Hide);
        let probe = world.resource::<PieceProbe>().clone();
        probe.answer_ready(new);
        assert_eq!(frames(&mut world, MIN_FRAMES - 1), old);
        assert_eq!(frames(&mut world, 1), new);
        assert!(hidden(&world, old));
    }

    #[test]
    fn a_look_that_never_gets_ready_is_shown_at_the_limit() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        assert_eq!(frames(&mut world, 3), old);
        wait_out(&mut world);
        assert_eq!(frames(&mut world, 1), new);
    }

    #[test]
    fn a_second_change_passes_over_the_look_that_never_showed() {
        let mut world = world();
        let old = body(&mut world);
        let middle = body(&mut world);
        swap(&mut world, middle, old, Retire::Despawn);
        frames(&mut world, 1);
        let last = body(&mut world);
        // The caller knows only the body it made last.
        swap(&mut world, last, middle, Retire::Despawn);
        assert!(world.get_entity(middle).is_err());
        assert_eq!(frames(&mut world, 1), old);
        wait_out(&mut world);
        assert_eq!(frames(&mut world, 1), last);
        assert!(world.get_entity(old).is_err());
    }

    #[test]
    fn a_change_from_the_same_old_body_leaves_the_earlier_one_hidden() {
        let mut world = world();
        let old = body(&mut world);
        let first = body(&mut world);
        swap(&mut world, first, old, Retire::Hide);
        let second = body(&mut world);
        swap(&mut world, second, old, Retire::Hide);
        wait_out(&mut world);
        assert_eq!(frames(&mut world, 3), second);
        assert!(hidden(&world, first));
        assert!(hidden(&world, old));
    }

    #[test]
    fn choosing_the_shown_body_again_ends_the_change() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Hide);
        swap(&mut world, old, old, Retire::Hide);
        assert!(world.resource::<LookSwaps>().waiting.is_empty());
        assert_eq!(frames(&mut world, 3), old);
        assert!(hidden(&world, new));
    }

    #[test]
    fn a_body_somebody_else_chose_is_not_replaced() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        // The options screen puts another body in the player's place.
        world
            .entity_mut(old)
            .remove::<Unit>()
            .insert(Visibility::Hidden);
        let chosen = body(&mut world);
        assert_eq!(frames(&mut world, 1), chosen);
        assert!(world.get_entity(old).is_err());
        wait_out(&mut world);
        assert_eq!(frames(&mut world, 3), chosen);
    }

    #[test]
    fn a_waiting_body_replaced_by_other_code_takes_its_old_look_with_it() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        // Code that knows nothing of the change removes the body it has, and
        // makes another.
        world.despawn(new);
        let other = body(&mut world);
        settle_broken(&mut world);
        assert_eq!(one_body(&mut world), other);
        assert!(world.get_entity(old).is_err());
    }

    #[test]
    fn a_waiting_body_shown_by_other_code_replaces_the_old_one_in_that_frame() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        world.entity_mut(new).insert(Visibility::Inherited);
        settle_broken(&mut world);
        assert_eq!(one_body(&mut world), new);
    }

    #[test]
    fn an_old_body_that_is_let_go_stays_until_the_new_one_shows() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Hide);
        let_go(&mut world.commands(), old);
        world.flush();
        assert_eq!(frames(&mut world, 2), old);
        wait_out(&mut world);
        assert_eq!(frames(&mut world, 1), new);
        assert!(world.get_entity(old).is_err());
    }

    #[test]
    fn a_discarded_body_takes_its_old_look_with_it() {
        let mut world = world();
        let old = body(&mut world);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        discard(&mut world.commands(), new);
        world.flush();
        assert!(world.get_entity(old).is_err());
        assert!(world.get_entity(new).is_err());
    }

    #[test]
    fn what_comes_into_view_soon_is_asked_about_like_a_body() {
        let mut world = world();
        world.init_resource::<HeldPieces>();
        world.init_resource::<PiecesAhead>();
        let mut gather_now = IntoSystem::into_system(gather);
        gather_now.initialize(&mut world);
        let mut asked = |world: &mut World| {
            gather_now.run((), world).unwrap();
            let held = world.resource::<HeldPieces>();
            (held.bodies.clone(), held.wanted.clone())
        };
        let camera = world.spawn_empty().id();
        let crate_ = world.spawn(Mesh3d::default()).id();
        let sound = world.spawn_empty().id();
        assert_eq!(asked(&mut world), (vec![], vec![]));

        world.insert_resource(PiecesAhead(Some((camera, vec![crate_, sound]))));
        assert_eq!(
            asked(&mut world),
            (vec![(camera, None)], vec![(camera, crate_)])
        );
        world.insert_resource(PiecesAhead(None));
        assert_eq!(asked(&mut world), (vec![], vec![]));
    }

    #[test]
    fn a_hidden_old_body_is_replaced_at_once() {
        let mut world = world();
        let old = body(&mut world);
        world.entity_mut(old).insert(Visibility::Hidden);
        let new = body(&mut world);
        swap(&mut world, new, old, Retire::Despawn);
        assert_eq!(one_body(&mut world), new);
    }
}
