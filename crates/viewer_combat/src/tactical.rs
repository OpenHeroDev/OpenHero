//! The tactical style in the running game: presses go into the line of
//! actions (`play::tactical`), and each sim tick sends the next one that can
//! be used (`sim::tactical`).
//!
//! A pause stops Bevy's virtual clock ([`run_clock`]), so the sim, the
//! bodies, the effects and the walking people all stop together. The camera
//! reads the real clock (`combat_input::read_input`), and SWTOR's interface
//! has a clock of its own.

use super::*;
use sim::tactical::{Next, next, order};
use viewer::options::CombatStyle;

/// Whether the pause may hold: not in a conversation, a defeat, a loading
/// screen or a menu that needs the clock to go on.
fn may_pause(g: &Game) -> bool {
    g.style == CombatStyle::Tactical && g.talk.is_none() && g.defeat.is_none() && !g.creating
}

pub fn toggle_pause(g: &mut Game) {
    g.tactical.paused = !g.tactical.paused && may_pause(g);
}

/// Cancels every lined-up action, and stops the autoattack and a held attack.
pub fn cancel_all(g: &mut Game) {
    g.tactical.orders.clear();
    g.tactical.auto = None;
    g.repeat.release();
}

/// The ability the quickbar marks as waiting: the first lined up, or the
/// press held for the end of the global cooldown in the other styles.
pub fn queued_ability(g: &Game) -> Option<AbilityId> {
    if g.style != CombatStyle::Tactical {
        return g.queue.queued_ability();
    }
    match g.tactical.orders.first()?.press {
        Press::Ability(a) => Some(a),
        Press::Rotation | Press::Item(_) => None,
    }
}

/// A key or button for the ability selector. The interface knows what the
/// cards hold, so it is left for it to act on.
pub(crate) fn pick(g: &mut Game, pick: play::tactical::Pick) {
    if g.style == CombatStyle::Tactical && g.tactical.picks.len() < 8 {
        g.tactical.picks.push(pick);
    }
}

/// A press in the tactical style. The one-button rotation and an item wait
/// as themselves; an ability is aimed as in the classic style, and [`collect`] lines it up.
pub fn press(g: &mut Game, p: Press) {
    match p {
        Press::Rotation | Press::Item(_) => line_up(g, p, Aim::None, None),
        Press::Ability(_) => {
            apply_targets(g);
            fire(g, p);
            collect(g);
        }
    }
}

/// Makes a target picked since the last tick count now, so what follows is
/// aimed at it.
fn apply_targets(g: &mut Game) {
    let Game { world, queued, .. } = g;
    let me = world.units.iter_mut().find(|u| u.id == PLAYER);
    let Some(me) = me else { return };
    queued.retain(|intent| {
        if let Intent::SetTarget(t) = intent {
            me.target = *t;
        }
        !matches!(intent, Intent::SetTarget(_))
    });
}

fn line_up(g: &mut Game, press: Press, aim: Aim, target: Option<EntityId>) {
    let order = order(&g.world, PLAYER, press, aim, target);
    if !g.tactical.orders.push(order) {
        g.log.push("no room for another action".into());
    }
}

/// Takes the uses out of the player's intents and lines them up, each for
/// the target it had when it was asked for. The other intents stay.
pub(crate) fn collect(g: &mut Game) {
    if g.style != CombatStyle::Tactical {
        return;
    }
    let mut target = g.world.unit(PLAYER).and_then(|u| u.target);
    for intent in std::mem::take(&mut g.queued) {
        match intent {
            Intent::Use { ability, aim } => line_up(g, Press::Ability(ability), aim, target),
            other => {
                if let Intent::SetTarget(t) = other {
                    target = t;
                }
                g.queued.push(other);
            }
        }
    }
}

/// Turns the player to `target` when only the facing keeps `ability` from
/// being used on it, and the auto-face option is on.
fn turn_if_needed(g: &mut Game, ability: AbilityId, target: EntityId) {
    if !g.menu.gameplay.auto_face_target
        || viewer::tune::Movement::current().auto_face_target <= 0.5
        || g.world.check_aim(PLAYER, ability, Aim::Target(target)) != Err(Refusal::OutOfArc)
    {
        return;
    }
    let at = |id| {
        g.world
            .unit(id)
            .map_or([0.0; 3], |u| u.position.map(|v| v as f32))
    };
    g.facing = targeting::face_yaw(at(PLAYER), at(target));
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.facing_deg = g.facing.to_degrees().rem_euclid(360.0).round() as i32;
    }
}

/// Notes an attack the player makes in the tactical style: the basic attack
/// goes on against that enemy while nothing is lined up.
pub(crate) fn engage(g: &mut Game, ability: AbilityId, aim: Aim) {
    if g.style == CombatStyle::Tactical
        && g.menu.gameplay.tactical_auto_attack
        && let Some(auto) = sim::tactical::engage(&g.world, PLAYER, ability, aim, g.basic)
    {
        g.tactical.auto = Some(auto);
    }
}

/// Walks the player to the first action's enemy when it is out of reach.
fn walk_to_first(g: &mut Game) {
    if g.style != CombatStyle::Tactical || g.menu.gameplay.autoplay {
        return;
    }
    let Game {
        world,
        rotation,
        tactical,
        basic,
        ..
    } = g;
    let way = sim::tactical::approach(world, PLAYER, &mut tactical.orders, *basic, || {
        rotation.next(&world.view(PLAYER))
    });
    if let Some(way) = way {
        walk(g, way);
    }
}

/// Moves the player along `way` this tick, facing it.
fn walk(g: &mut Game, way: (f32, f32)) {
    g.tactical.walk = Some(way);
    g.movement = way;
    g.facing = targeting::face_yaw([0.0; 3], [way.0, way.1, 0.0]);
}

/// The player's steps this frame, or the way they walk by themselves when no
/// key moves them.
pub(crate) fn keep_walking(g: &mut Game) {
    if g.movement == (0.0, 0.0)
        && g.talk.is_none()
        && g.defeat.is_none()
        && let Some(way) = g.tactical.walk
    {
        g.movement = way;
    }
}

/// One sim tick of the autoattack, with nothing lined up. `stepping` is
/// whether the player's own keys move them, and `locked` whether their body
/// holds them in place.
fn auto_attack(g: &mut Game, moving: bool, stepping: bool, locked: bool) {
    if !g.menu.gameplay.tactical_auto_attack {
        g.tactical.auto = None;
        return;
    }
    // A held attack and Autoplay already attack each time they can.
    if g.repeat.is_held() || g.menu.gameplay.autoplay {
        return;
    }
    let basic = g.basic;
    let Some(foe) =
        sim::tactical::auto_attack(&g.world, PLAYER, &mut g.tactical.auto, basic, moving)
    else {
        if let Some(auto) = &mut g.tactical.auto
            && !locked
            && let Some(way) = sim::tactical::follow(&g.world, PLAYER, auto, basic, stepping)
        {
            walk(g, way);
        }
        return;
    };
    if let Some(auto) = &mut g.tactical.auto {
        auto.follows = true;
        auto.since = None;
    }
    turn_if_needed(g, basic, foe);
    let aim = Aim::Target(foe);
    if g.world.check_aim(PLAYER, basic, aim).is_ok() {
        g.queued.push(Intent::Use {
            ability: basic,
            aim,
        });
    }
}

/// One sim tick of the line: the first action goes out if it can be used,
/// and one that never can be is dropped. `locked` is whether the player's
/// body holds them in place. Returns the game's own refusal message for a dropped
/// action, which the caller adds to the world's events.
pub(crate) fn use_next(g: &mut Game, locked: bool) -> Option<Event> {
    collect(g);
    // The way walked for the last tick is decided again; the player's own
    // steps go before it.
    if g.tactical.walk.take() == Some(g.movement) {
        g.movement = (0.0, 0.0);
    }
    let walking = g.movement != (0.0, 0.0) && !locked;
    if !walking && !locked {
        walk_to_first(g);
    }
    // Taking cover can be a roll, which breaks a cast as a step does.
    let leaves_the_spot = |i: &Intent| matches!(i, Intent::Jump | Intent::Cover(_));
    let moving = (walking && !g.world.rooted(PLAYER)) || g.queued.iter().any(leaves_the_spot);
    let Some(first) = g.tactical.orders.first() else {
        auto_attack(g, moving, walking, locked);
        return None;
    };
    // A classic press turns the player to the target as it is used. The
    // facing is checked first here, so turn before asking.
    if let (Press::Ability(a), Aim::Target(t)) = (first.press, first.aim)
        && t != PLAYER
    {
        turn_if_needed(g, a, t);
    }
    let Game {
        world,
        rotation,
        tactical,
        ..
    } = g;
    let next = next(world, PLAYER, &mut tactical.orders, moving, || {
        rotation.next(&world.view(PLAYER))
    });
    match next {
        Next::Empty | Next::Wait => {}
        Next::Item(item) => g.tactical.items.push(item),
        Next::Use { ability, aim } => {
            engage(g, ability, aim);
            g.queued.push(Intent::Use { ability, aim });
        }
        Next::Skipped { ability, why } => {
            g.log.push(format!(
                "skipped {}: {why:?}",
                ability.map_or_else(|| "an action".into(), armory::name_of)
            ));
            return ability.map(|ability| Event::Refused {
                by: PLAYER,
                ability,
                why,
            });
        }
    }
    None
}

/// While paused: a new target counts at once, new uses are lined up, and a
/// jump, a dodge or a cover order is forgotten instead of happening when the
/// fight goes on.
fn paused_input(g: &mut Game) {
    collect(g);
    apply_targets(g);
    g.queued.retain(|i| {
        !matches!(
            i,
            Intent::Jump | Intent::Dodge { .. } | Intent::Move { .. } | Intent::Cover(_)
        )
    });
}

/// How fast the game goes while the ability wheel is open, with the option
/// that slows it on.
const WHEEL_SPEED: f32 = 0.25;
/// How long the game takes to get there and back, in seconds.
const WHEEL_EASE: f32 = 0.2;

/// Stops and starts the game's clock with the pause, and ends a pause that
/// something else has overtaken. The open ability wheel slows the clock, and
/// closes when something else takes the controls. That also ends the action
/// style's block, aim, sprint and charge. Runs after the frame's input.
pub fn run_clock(
    mut game: ResMut<Game>,
    mut clock: ResMut<Time<Virtual>>,
    real: Res<Time<Real>>,
    loading: Option<Res<PendingAreaBuild>>,
    area_load: Option<Res<AreaLoad>>,
    picking: Option<Res<Picking>>,
    flash_input: Option<Res<FlashInputState>>,
) {
    let loads = loading.is_some() || area_load.is_some() || picking.is_some();
    let (typing, selects) = flash_input
        .as_deref()
        .map_or((false, false), |f| (f.typing, f.charselect_active));
    let busy = loads || selects;
    // This also drops a choice that nothing has used yet.
    let wheel = &game.ability_wheel;
    if (wheel.open || wheel.chosen.is_some()) && (busy || typing || !wheel_allowed(&game)) {
        game.ability_wheel.cancel();
    }
    // The preferences window lets go in `read_input`.
    if game.style == CombatStyle::Action
        && (busy || game.talk.is_some() || game.defeat.is_some() || game.creating || game.menu.open)
    {
        let_go(&mut game);
        if game.talk.is_some() || game.menu.open || loads {
            // The keys held now do not count when the player is back.
            game.mapper.release_all();
        }
    }
    if game.tactical.paused {
        if busy || !may_pause(&game) {
            game.tactical.paused = false;
        } else {
            paused_input(&mut game);
        }
    }
    let paused = game.tactical.paused;
    if paused && !clock.is_paused() {
        clock.pause();
    } else if !paused && clock.is_paused() {
        clock.unpause();
    }
    let slow = game.ability_wheel.open && game.menu.gameplay.ability_wheel_slow;
    let speed = if slow { WHEEL_SPEED } else { 1.0 };
    if clock.relative_speed() != speed {
        let now = clock.relative_speed();
        let change = (1.0 - WHEEL_SPEED) * real.delta_secs() / WHEEL_EASE;
        clock.set_relative_speed(now + (speed - now).clamp(-change, change));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOE: EntityId = EntityId(900);
    const OTHER: EntityId = EntityId(901);
    const HIT: AbilityId = AbilityId(77);

    fn game(style: CombatStyle) -> Game {
        let mut g = openhero_state::new_game(false);
        g.style = style;
        g.world
            .set_rules(openhero_state::action_rules(style, &g.menu.gameplay));
        g.rig.mode = Mode::Classic;
        g.world.units.retain(|u| u.id == PLAYER);
        g.world
            .abilities
            .push(sim::AbilityDef::instant(HIT, 100, 1_000));
        let at = g.world.unit(PLAYER).unwrap().position;
        for (id, dx) in [(FOE, 200), (OTHER, -200)] {
            let mut foe = sim::Unit::new(id, 1_000_000, [at[0] + dx, at[1], at[2]], true);
            foe.speed = 0;
            g.world.units.push(foe);
        }
        g.queued.clear();
        g.queued.push(Intent::SetTarget(Some(FOE)));
        g
    }

    fn aims(g: &Game) -> Vec<Aim> {
        g.tactical.orders.iter().map(|o| o.aim).collect()
    }

    #[test]
    fn a_press_waits_in_line_for_the_target_of_its_moment() {
        let mut g = game(CombatStyle::Tactical);
        press(&mut g, Press::Ability(HIT));
        g.queued.push(Intent::SetTarget(Some(OTHER)));
        press(&mut g, Press::Ability(HIT));
        assert_eq!(aims(&g), [Aim::Target(FOE), Aim::Target(OTHER)]);
        assert!(!g.queued.iter().any(|i| matches!(i, Intent::Use { .. })));
        assert_eq!(queued_ability(&g), Some(HIT));
    }

    #[test]
    fn the_other_styles_keep_their_presses() {
        for style in [CombatStyle::Classic, CombatStyle::Action] {
            let mut g = game(style);
            combat_input::press(&mut g, Press::Ability(HIT));
            let before = g.queued.clone();
            assert!(before.iter().any(|i| matches!(i, Intent::Use { .. })));
            use_next(&mut g, false);
            assert_eq!(g.queued, before);
            assert!(g.tactical.orders.is_empty());
            toggle_pause(&mut g);
            assert!(!g.tactical.paused);
        }
    }

    /// One frame of [`run_clock`] after this many seconds. Returns the clock's
    /// speed after it.
    fn clock_in(app: &mut App, seconds: f32) -> f32 {
        use bevy::ecs::system::RunSystemOnce;
        let step = std::time::Duration::from_secs_f32(seconds);
        let mut real = app.world_mut().get_resource_or_init::<Time<Real>>();
        real.advance_by(step);
        app.world_mut().run_system_once(run_clock).unwrap();
        app.world().resource::<Time<Virtual>>().relative_speed()
    }

    fn clock_after(app: &mut App) -> f32 {
        clock_in(app, 1.0)
    }

    #[test]
    fn the_open_wheel_slows_the_clock_and_a_window_closes_it() {
        let mut g = game(CombatStyle::Tactical);
        g.menu.gameplay.ability_wheel = true;
        g.menu.gameplay.ability_wheel_slow = true;
        g.ability_wheel.open();
        let mut app = App::new();
        app.insert_resource(g)
            .insert_resource(Time::<Virtual>::default());
        // It gets there step by step.
        let half = clock_in(&mut app, WHEEL_EASE / 2.0);
        assert!((half - (1.0 + WHEEL_SPEED) / 2.0).abs() < 1e-4, "{half}");
        assert_eq!(clock_after(&mut app), WHEEL_SPEED);
        let mut g = app.world_mut().resource_mut::<Game>();
        g.menu.gameplay.ability_wheel_slow = false;
        assert_eq!(clock_after(&mut app), 1.0);
        let mut g = app.world_mut().resource_mut::<Game>();
        g.menu.gameplay.ability_wheel_slow = true;
        g.ability_wheel.chosen = Some((0, None));
        g.flash_window_open = true;
        assert_eq!(clock_after(&mut app), 1.0);
        let g = app.world().resource::<Game>();
        assert!(!g.ability_wheel.open && g.ability_wheel.chosen.is_none());
    }

    #[test]
    fn a_pause_takes_targets_and_actions_but_not_jumps() {
        let mut g = game(CombatStyle::Tactical);
        toggle_pause(&mut g);
        assert!(g.tactical.paused);
        g.queued.push(Intent::Jump);
        g.queued.push(Intent::Cover(play::CoverOrder::Toggle));
        combat_input::press(&mut g, Press::Ability(HIT));
        paused_input(&mut g);
        assert_eq!(g.world.unit(PLAYER).unwrap().target, Some(FOE));
        assert_eq!(aims(&g), [Aim::Target(FOE)]);
        assert!(g.queued.is_empty());
    }

    #[test]
    fn the_next_action_turns_the_player_and_goes_out() {
        let mut g = game(CombatStyle::Tactical);
        let def = g.world.abilities.iter_mut().find(|d| d.id == HIT).unwrap();
        def.target_arc_deg = 60;
        for t in [FOE, OTHER] {
            g.queued.push(Intent::SetTarget(Some(t)));
            g.tactical.orders.clear();
            press(&mut g, Press::Ability(HIT));
            g.queued.clear();
            use_next(&mut g, false);
            assert_eq!(
                g.queued,
                [Intent::Use {
                    ability: HIT,
                    aim: Aim::Target(t)
                }]
            );
            g.queued.clear();
        }
    }

    #[test]
    fn the_autoattack_walks_after_its_enemy_and_a_key_goes_first() {
        let mut g = game(CombatStyle::Tactical);
        let at = g.world.unit(PLAYER).unwrap().position;
        let put = |g: &mut Game, dx: i32| {
            let foe = g.world.units.iter_mut().find(|u| u.id == FOE).unwrap();
            foe.position = [at[0] + dx, at[1], at[2]];
        };
        g.basic = HIT;
        g.movement = (0.0, 0.0);
        engage(&mut g, HIT, Aim::Target(FOE));
        put(&mut g, 2_000);
        use_next(&mut g, false);
        assert_eq!(g.movement, (1.0, 0.0));
        put(&mut g, 200);
        use_next(&mut g, false);
        assert_eq!(g.movement, (0.0, 0.0));
        assert_eq!(uses(&g), [(HIT, Aim::Target(FOE))]);

        // The player walks off, and stays where they stop.
        g.queued.clear();
        put(&mut g, 2_000);
        g.movement = (-1.0, 0.0);
        use_next(&mut g, false);
        assert_eq!(g.movement, (-1.0, 0.0));
        g.movement = (0.0, 0.0);
        use_next(&mut g, false);
        assert_eq!(g.movement, (0.0, 0.0));
        assert!(g.tactical.auto.is_some());
    }

    #[test]
    fn a_far_enemy_is_walked_to_until_the_player_steps() {
        let mut g = game(CombatStyle::Tactical);
        let at = g.world.unit(PLAYER).unwrap().position;
        let foe = g.world.units.iter_mut().find(|u| u.id == FOE).unwrap();
        foe.position = [at[0] + 2_000, at[1], at[2]];
        press(&mut g, Press::Ability(HIT));
        g.movement = (0.0, 0.0);
        use_next(&mut g, false);
        assert_eq!(g.movement, (1.0, 0.0));
        assert!(uses(&g).is_empty());

        // A frame's input without a key leaves it, and a key goes first.
        g.movement = (0.0, 0.0);
        keep_walking(&mut g);
        assert_eq!(g.movement, (1.0, 0.0));
        g.movement = (0.0, -1.0);
        keep_walking(&mut g);
        use_next(&mut g, false);
        assert_eq!(g.movement, (0.0, -1.0));
        assert_eq!(g.tactical.walk, None);

        // There: it stops and attacks in the same tick.
        g.movement = (0.0, 0.0);
        use_next(&mut g, false);
        let foe = g.world.units.iter_mut().find(|u| u.id == FOE).unwrap();
        foe.position = [at[0] + 200, at[1], at[2]];
        use_next(&mut g, false);
        assert_eq!(g.movement, (0.0, 0.0));
        assert_eq!(uses(&g), [(HIT, Aim::Target(FOE))]);

        // Cancel Combat stops the walk.
        g.queued.clear();
        let foe = g.world.units.iter_mut().find(|u| u.id == FOE).unwrap();
        foe.position = [at[0] + 2_000, at[1], at[2]];
        press(&mut g, Press::Ability(HIT));
        use_next(&mut g, false);
        assert_eq!(g.movement, (1.0, 0.0));
        cancel_all(&mut g);
        use_next(&mut g, false);
        assert_eq!(g.movement, (0.0, 0.0));
    }

    fn uses(g: &Game) -> Vec<(AbilityId, Aim)> {
        g.queued
            .iter()
            .filter_map(|i| match i {
                Intent::Use { ability, aim } => Some((*ability, *aim)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_basic_attack_goes_on_when_the_line_runs_dry() {
        const BASIC: AbilityId = AbilityId(78);
        let mut g = game(CombatStyle::Tactical);
        g.world
            .abilities
            .push(sim::AbilityDef::instant(BASIC, 100, 1_000));
        g.basic = BASIC;
        g.menu.gameplay.tactical_auto_attack = true;
        g.menu.gameplay.autoplay = false;
        use_next(&mut g, false);
        assert!(uses(&g).is_empty(), "a target alone starts nothing");

        press(&mut g, Press::Ability(HIT));
        use_next(&mut g, false);
        assert_eq!(uses(&g), [(HIT, Aim::Target(FOE))]);
        g.queued.clear();

        // Another target does not move it.
        g.queued.push(Intent::SetTarget(Some(OTHER)));
        use_next(&mut g, false);
        assert_eq!(uses(&g), [(BASIC, Aim::Target(FOE))]);
        g.queued.clear();
        g.movement = (0.0, 1.0);
        use_next(&mut g, false);
        g.movement = (0.0, 0.0);
        assert!(uses(&g).is_empty(), "a step holds it off");

        // A lined-up action goes first.
        press(&mut g, Press::Ability(HIT));
        g.queued.clear();
        use_next(&mut g, false);
        assert_eq!(uses(&g).len(), 1);
        assert_eq!(uses(&g)[0].0, HIT);
        g.queued.clear();

        cancel_all(&mut g);
        use_next(&mut g, false);
        assert!(uses(&g).is_empty(), "Cancel Combat ends it");

        g.menu.gameplay.tactical_auto_attack = false;
        press(&mut g, Press::Ability(HIT));
        use_next(&mut g, false);
        g.queued.clear();
        use_next(&mut g, false);
        assert!(uses(&g).is_empty(), "the option is off");
    }

    #[test]
    fn a_skipped_action_says_why() {
        let mut g = game(CombatStyle::Tactical);
        press(&mut g, Press::Ability(HIT));
        g.world.units.retain(|u| u.id != FOE);
        let said = use_next(&mut g, false);
        assert!(g.tactical.orders.is_empty());
        assert!(matches!(
            said,
            Some(Event::Refused {
                why: Refusal::NoTarget,
                ..
            })
        ));
    }

    #[test]
    fn a_step_or_a_jump_holds_a_cast_back() {
        let mut g = game(CombatStyle::Tactical);
        let def = g.world.abilities.iter_mut().find(|d| d.id == HIT).unwrap();
        def.activation = Some(swtor_prep::combat::Activation::Cast { ms: 1_500 });
        press(&mut g, Press::Ability(HIT));
        g.queued.clear();
        g.movement = (0.0, 1.0);
        use_next(&mut g, false);
        g.movement = (0.0, 0.0);
        assert!(g.queued.is_empty());
        g.queued.push(Intent::Jump);
        use_next(&mut g, false);
        assert_eq!(g.queued, [Intent::Jump]);
        g.queued.clear();
        use_next(&mut g, false);
        assert!(matches!(g.queued[..], [Intent::Use { .. }]));
    }

    #[test]
    fn the_clock_stops_with_the_pause_and_a_conversation_ends_it() {
        let mut app = App::new();
        let mut g = game(CombatStyle::Tactical);
        toggle_pause(&mut g);
        app.insert_resource(g)
            .insert_resource(Time::<Virtual>::default())
            .init_resource::<Time<Real>>()
            .add_systems(Update, run_clock);
        app.update();
        assert!(app.world().resource::<Time<Virtual>>().is_paused());
        app.world_mut().resource_mut::<Game>().creating = true;
        app.update();
        assert!(!app.world().resource::<Time<Virtual>>().is_paused());
        assert!(!app.world().resource::<Game>().tactical.paused);
    }
}
