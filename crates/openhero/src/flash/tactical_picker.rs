//! The tactical style's ability selector. The target's name, their health and
//! what they are casting stand over two cards, for attacks and for Force or
//! tech powers. Three more cards stand in a lower corner of the screen, for
//! healing and defences, items, and toggles.
//!
//! The arrangement is KOTOR's: each card shows one entry, arrows over and
//! under it turn the card, and the chosen one is bright. The name and health
//! are drawn as SWTOR's name plates are, and it stands where the target's own
//! plate would. What a card shows is lined up when it is clicked, and is then used
//! by the same rules as a quickbar press (`viewer_combat::tactical`) or a
//! click in the bag (`commands::USE_LINED_UP_ITEM`). The look is the strip's
//! (`tactical_ui`), with SWTOR's own slots, arrows and bars.

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use play::queue::Press;
use play::tactical::{CARDS, Pick, Picker, TARGET_CARDS};
use play::{Aim, EntityId};
use sim::consumables::ConsumableKind;
use sim::demo::PLAYER;

use super::inventory_ui::PlayerInventory;
use super::kit::{Middle, Paint, Parent};
use super::retail_ui::{HEADING, Part, RetailControl, RetailPart, TEXT_BRIGHT};
use super::tactical_ui::{self, Icons, Stand, layout as strip};
use super::{Feed, GameUiFont, Overlay, ui_theme};

/// Every position, in the strip's design units.
mod layout {
    use super::{CARDS, TARGET_CARDS};

    pub const CARD: (f32, f32) = (52.0, 84.0);
    pub const GAP: f32 = 6.0;
    pub const ARROW: f32 = 19.0;
    pub const ICON: f32 = 44.0;
    /// The cast bar's height, and the room it has over the name.
    pub const CAST: f32 = 15.0;
    pub const NAME_TOP: f32 = CAST + 2.0;
    pub const NAME: f32 = 21.0;
    pub const BAR: (f32, f32) = (120.0, 7.0);
    pub const CARDS_TOP: f32 = NAME_TOP + NAME + BAR.1 + 4.0;
    pub const CAPTION: f32 = 19.0;

    pub const WIDTH: f32 = 168.0;
    pub const HEIGHT: f32 = CARDS_TOP + CARD.1 + 3.0 + CAPTION;

    /// How far over the target's head the selector ends.
    pub const OVER_TARGET: f32 = 14.0;
    /// How far beside the middle of the head it stands when there is no room
    /// over it.
    pub const BESIDE_HEAD: f32 = 60.0;
    pub const MARGIN: f32 = 8.0;

    /// How far some cards in a row reach.
    const fn row(cards: usize) -> f32 {
        cards as f32 * CARD.0 + (cards - 1) as f32 * GAP
    }

    /// The left side of card `n`, in the selector over the target or in the
    /// corner, whichever it stands in.
    pub fn card_left(n: usize) -> f32 {
        let step = CARD.0 + GAP;
        match n.checked_sub(TARGET_CARDS) {
            Some(n) => n as f32 * step,
            None => (WIDTH - row(TARGET_CARDS)) * 0.5 + n as f32 * step,
        }
    }

    pub const CORNER: (f32, f32) = (row(CARDS - TARGET_CARDS), CAPTION + 3.0 + CARD.1);
    /// The corner's cards are drawn this much larger than the target's.
    pub const CORNER_SIZE: f32 = 1.25;
    /// How far they are from the side of the screen, and as far from its
    /// lower edge. The name of the chosen one is over them.
    pub const CORNER_FROM: f32 = 24.0;
    pub const CORNER_CARDS_TOP: f32 = CAPTION + 3.0;
}

/// The fill of a cast that cannot be interrupted, as 0xRRGGBB.
const FIXED_CAST_COLOUR: u32 = 0x78_88_98;

/// How far up the screen the cards in the corner reach.
pub(super) const CORNER_REACH: f32 = layout::CORNER_FROM + layout::CORNER.1 * layout::CORNER_SIZE;

/// How high over its feet the selector stands for a target with no body to
/// measure, in metres, as the nameplate of such a target does.
const PLATE_HEIGHT: f32 = 2.45;

/// From the `Head` joint, which is at the top of the neck, to over the top of
/// the head, in metres. An estimate.
const OVER_HEAD_JOINT: f32 = 0.4;

/// The same from the highest joint of a creature without a `Head`.
const OVER_TOP_JOINT: f32 = 0.25;

#[derive(Component)]
pub(super) struct Root;

/// The cards in the corner of the screen.
#[derive(Component)]
pub(super) struct CornerRoot;

#[derive(Component)]
pub(super) struct HealthFill;

#[derive(Component)]
pub(super) struct CastFill;

/// What a click does.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub(super) enum Click {
    Cycle(usize, i8),
    Use(usize),
}

/// One bag item the third card can show: all of its stacks together.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Item {
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) count: u32,
    /// What kind of item it is; every stack of it has the same.
    pub(super) record: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Card {
    name: String,
    icon: Option<Handle<Image>>,
    /// Of an item, how many there are.
    count: Option<u32>,
    /// Seconds until it is ready.
    cooldown: Option<u64>,
    /// It could not be used from here now.
    dim: bool,
    /// There is something to turn to.
    turns: bool,
    /// A toggle that is on.
    on: bool,
}

/// What the target is casting.
#[derive(Debug, Clone, PartialEq)]
struct Casting {
    name: String,
    /// An interrupt would stop it.
    stops: bool,
}

/// What one drawing shows, but for the health and how far the cast is, which
/// change in place.
#[derive(Debug, Clone, PartialEq)]
struct View {
    screen: Vec2,
    name: String,
    /// The colour of its name and bar.
    tone: Color,
    cast: Option<Casting>,
    chosen: Option<usize>,
    cards: [Option<Card>; TARGET_CARDS],
}

/// The same for the cards in the corner.
#[derive(Debug, Clone, PartialEq)]
struct Corner {
    screen: Vec2,
    at: Vec2,
    chosen: Option<usize>,
    cards: [Option<Card>; CARDS - TARGET_CARDS],
}

#[derive(Default)]
pub(super) struct Drawn {
    view: Option<View>,
    root: Option<Entity>,
    corner: Option<(Corner, Entity)>,
    at: Vec2,
    /// The target measured last, and how high over its feet its head ends.
    tall: Option<(EntityId, f32)>,
    /// In thousandths.
    health: u32,
    /// How full the cast bar is, in thousandths.
    cast: u32,
    items: Vec<Item>,
    icons: Icons,
}

type Lists = [Vec<Press>; CARDS];

/// The card that holds healing and defences.
const HEALING: usize = 2;
/// The card that holds the bag's items.
const ITEMS: usize = 3;
/// The card that holds what is switched on and off.
const TOGGLES: usize = 4;

/// What each card can show: weapon attacks, other abilities used on enemies,
/// healing and defences, the items a character uses on themselves, and toggles.
fn lists(g: &crate::Game, passive: impl Fn(usize) -> bool, items: &[Item]) -> Lists {
    let mut out: Lists = default();
    // The player's bar first, in its order, then what is not on it.
    let known = std::iter::once((usize::MAX, g.basic))
        .chain(g.bar.iter().copied().enumerate())
        .chain(g.known.iter().map(|id| (usize::MAX, *id)));
    for (n, id) in known {
        let Some(def) = g.world.ability(id) else {
            continue;
        };
        let card = card_of(def);
        let press = Press::Ability(id);
        if (n == usize::MAX || !passive(n)) && !out[card].contains(&press) {
            out[card].push(press);
        }
    }
    out[ITEMS] = items.iter().map(|i| Press::Item(i.id)).collect();
    out
}

/// The longest cooldown, in milliseconds, of a stealth that is a toggle. The
/// ones with a long cooldown, such as Force Cloak, are escapes.
const TOGGLE_COOLDOWN: u64 = 30_000;

/// Whether an ability is switched on and off.
pub(super) fn is_toggle(def: &sim::AbilityDef) -> bool {
    card_of(def) == TOGGLES
}

/// The card an ability belongs on.
fn card_of(def: &sim::AbilityDef) -> usize {
    let strikes = def.damage > 0 || def.formula.is_some();
    let wears_down = def.periodic.is_some_and(|p| !p.is_heal);
    let on_enemies = strikes || wears_down || def.stun > 0 || def.taunt;
    let on_self = def.range <= 0 && def.aoe == sim::AoE::default();
    let hides = def.stealth && def.cooldown <= TOGGLE_COOLDOWN;
    let mends = def.heal.is_some() || def.stealth || on_self;
    if def.flags.modal_group.is_some() || hides {
        TOGGLES
    } else if def.target_rule == sim::TargetRule::Friendly || (mends && !on_enemies) {
        HEALING
    } else {
        usize::from(!(def.attack.is_weapon() && strikes))
    }
}

/// The bag's medpacs, stims and adrenals, each kind of item once. Stacks count
/// as one kind when their records say so, as `PlayerInventory::stack_like` does.
pub(super) fn usable_items(inventory: &PlayerInventory) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for it in inventory.bag.iter().flatten().filter(|it| it.is_consumable) {
        let record = inventory.item_records.get(&it.id).map(String::as_str);
        if ConsumableKind::of(record, &it.name).is_none() {
            continue;
        }
        let count = it.stack_count.max(1);
        let same = |i: &&mut Item| record.is_some() && i.record.as_deref() == record;
        match out.iter_mut().find(same) {
            Some(same) => same.count += count,
            None => out.push(Item {
                id: it.id,
                name: it.name.clone(),
                icon: it.icon.clone(),
                count,
                record: record.map(str::to_string),
            }),
        }
    }
    out
}

/// Keeps the item card on the kind of item it shows when the stack it stood
/// for is used up, sold or moved.
fn follow_item(picker: &mut Picker, old: &[Item], new: &[Item]) {
    let Some(Press::Item(id)) = picker.shown(ITEMS) else {
        return;
    };
    if new.iter().any(|i| i.id == id) {
        return;
    }
    let was = old
        .iter()
        .find(|i| i.id == id)
        .filter(|i| i.record.is_some());
    if let Some(now) = was.and_then(|was| new.iter().find(|i| i.record == was.record)) {
        picker.turn_to(ITEMS, Press::Item(now.id));
    }
}

/// Acts on a key, a button or a click, whichever asked. The target's cards
/// take part only while they are up (`over_target`): a key meant for one that
/// has just gone does nothing, instead of using what the next card shows.
fn apply(g: &mut crate::Game, lists: &Lists, pick: Pick, over_target: bool) {
    let up = |n: usize| n >= TARGET_CARDS || over_target;
    let filled = std::array::from_fn(|n| up(n) && !lists[n].is_empty());
    let picker = &mut g.tactical.picker;
    if lists[picker.card].is_empty() {
        picker.step(1, filled);
    }
    if let Pick::Card(by) = pick {
        picker.step(by, filled);
    }
    if !filled[picker.card] {
        return;
    }
    match pick {
        Pick::Card(_) => {}
        Pick::Cycle(by) => picker.cycle(picker.card, &lists[picker.card], by),
        Pick::Use => {
            let list = &lists[picker.card];
            if let Some(press) = list.get(picker.at(picker.card, list)) {
                viewer_combat::tactical::press(g, *press);
            }
        }
    }
}

/// The target the selector stands over, if it is up.
fn target(g: &crate::Game) -> Option<EntityId> {
    let me = g.world.unit(PLAYER)?;
    let t = g.world.unit(me.target?)?;
    let shows = t.id != PLAYER && t.alive() && (t.hostile || me.in_combat || g.tactical.paused);
    shows.then_some(t.id)
}

/// Whether an entry is cooling down, and whether it can't be used from here.
/// `None` while the global cooldown or a cast hides the answer.
fn state(g: &crate::Game, press: Press, target: Option<EntityId>) -> (Option<u64>, Option<bool>) {
    let Press::Ability(id) = press else {
        return (None, Some(false));
    };
    let now = g.world.now;
    if let Some((ready, _)) = g.world.cooldown_of(PLAYER, id)
        && ready > now
    {
        return (Some((ready - now).div_ceil(1_000)), Some(true));
    }
    let order = sim::tactical::order(&g.world, PLAYER, press, Aim::None, target);
    let dim = match g.world.check_aim(PLAYER, id, order.aim) {
        // The player turns to the target as the action is used.
        Ok(_) | Err(sim::Refusal::OutOfArc) => Some(false),
        Err(sim::Refusal::Gcd | sim::Refusal::Busy) => None,
        Err(_) => Some(true),
    };
    (None, dim)
}

type Clicked = (Changed<Interaction>, With<Click>);

/// The drawn bodies, and where their joints are.
type Bodies<'w, 's> = (
    Query<
        'w,
        's,
        (
            &'static viewer_bodies::Body,
            &'static viewer_bodies::SkinnedBody,
            &'static GlobalTransform,
            &'static InheritedVisibility,
        ),
    >,
    Query<'w, 's, &'static GlobalTransform>,
);

/// How high over its feet the top of a body is now, in metres.
fn height_of(
    body: &viewer_bodies::SkinnedBody,
    feet: &GlobalTransform,
    joints: &Query<&GlobalTransform>,
) -> Option<f32> {
    let floor = feet.translation().y;
    let size = feet.to_scale_rotation_translation().0.y;
    let y = |e| joints.get(e).ok().map(|at| at.translation().y - floor);
    let (top, over) = match viewer_bodies::head_joint(body).and_then(y) {
        Some(head) => (head, OVER_HEAD_JOINT),
        None => {
            let all = body.active_joints.iter().filter_map(|&(_, e)| y(e));
            (all.reduce(f32::max)?, OVER_TOP_JOINT)
        }
    };
    let tall = top + over * size;
    tall.is_finite().then_some(tall.clamp(0.3, 12.0))
}

/// The height to use for a target that measures `now`: small changes, such as
/// breathing, do not move the selector, and larger ones move it smoothly.
fn steady(last: Option<f32>, now: f32) -> f32 {
    match last {
        Some(last) if (now - last).abs() < 0.12 => last,
        Some(last) => last + (now - last) * 0.15,
        None => now,
    }
}

/// Answers clicks, the wheel and the selector's keys, then draws it if what it
/// shows has changed, and moves it with the target.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update(
    mut commands: Commands,
    mut game: ResMut<crate::Game>,
    mut overlay: Option<ResMut<Overlay>>,
    (feed, inventory): (Res<Feed>, Res<PlayerInventory>),
    (windows, ui_scale): (Query<&Window, With<PrimaryWindow>>, Res<UiScale>),
    (cameras, (bodies, joints)): (
        Query<(&Camera, &GlobalTransform), With<viewer::MainCamera>>,
        Bodies,
    ),
    wheel: Res<AccumulatedMouseScroll>,
    install: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
    fonts: (Res<GameUiFont>, Res<super::render::GameUiFontBold>),
    buttons: Query<(&Interaction, &Click), Clicked>,
    mut nodes: Query<&mut Node>,
    (fills, cast_fills): (
        Query<Entity, With<HealthFill>>,
        Query<Entity, With<CastFill>>,
    ),
    loading: Query<(), With<crate::LoadingScreen>>,
    mut drawn: Local<Drawn>,
) {
    let g = &mut *game;
    let drawn = &mut *drawn;
    if inventory.is_changed() {
        let items = usable_items(&inventory);
        follow_item(&mut g.tactical.picker, &drawn.items, &items);
        drawn.items = items;
    }
    // Items whose turn has come are used by the bag's rules.
    for item in std::mem::take(&mut g.tactical.items) {
        if let Some(o) = overlay.as_deref_mut() {
            let args = vec![flash_hud::Value::Number(f64::from(item))];
            let command = super::commands::USE_LINED_UP_ITEM;
            o.local_commands.push((command.into(), args));
        }
    }
    let picks = std::mem::take(&mut g.tactical.picks);
    let up = tactical_ui::may_show(g, overlay.as_deref(), &loading);
    let window = windows.single().ok();
    let ui = ui_scale.0.max(0.01);
    let target = target(g).filter(|_| up);
    // Where the top of the target's head is on the screen, if it is in view.
    let spot = target.zip(window).and_then(|(id, window)| {
        let screen = Vec2::new(window.width(), window.height()) / ui;
        let feet = match bodies.iter().find(|(b, ..)| b.0 == id) {
            Some((_, _, _, shown)) if !shown.get() => return None,
            Some((_, body, at, _)) => {
                if let Some(now) = height_of(body, at, &joints) {
                    let last = drawn.tall.filter(|(who, _)| *who == id).map(|(_, h)| h);
                    drawn.tall = Some((id, steady(last, now)));
                }
                at.translation()
            }
            None => crate::to_bevy(g.world.unit(id)?.position),
        };
        let tall = drawn.tall.filter(|(who, _)| *who == id);
        let head = feet + Vec3::Y * tall.map_or(PLATE_HEIGHT, |(_, h)| h);
        let Ok((camera, at)) = cameras.single() else {
            return Some(screen * 0.5);
        };
        let spot = camera.world_to_viewport(at, head).ok()? / ui;
        in_view(screen, spot).then_some(spot)
    });
    let stands = target.zip(spot);
    if stands.is_none() {
        if let Some(root) = drawn.root.take() {
            commands.entity(root).despawn();
        }
        drawn.view = None;
        if let Some(o) = overlay
            .as_deref_mut()
            .filter(|o| o.tactical_picker.is_some())
        {
            (o.tactical_picker, o.tactical_plate) = (None, false);
        }
    }
    let Some(window) = window.filter(|_| up) else {
        if let Some((_, root)) = drawn.corner.take() {
            commands.entity(root).despawn();
        }
        if let Some(o) = overlay
            .as_deref_mut()
            .filter(|o| o.tactical_corner.is_some())
        {
            o.tactical_corner = None;
        }
        return;
    };
    let screen = Vec2::new(window.width(), window.height()) / ui;
    let scale = strip::scale(screen.x, screen.y);

    // What the player asked for.
    let lists = lists(
        g,
        |n| feed.bar.get(n).is_some_and(|s| s.ability.is_passive),
        &drawn.items,
    );
    for pick in picks {
        apply(g, &lists, pick, stands.is_some());
    }
    for (interaction, click) in &buttons {
        if *interaction == Interaction::Pressed {
            let (card, pick) = match *click {
                Click::Cycle(card, by) => (card, Pick::Cycle(by)),
                Click::Use(card) => (card, Pick::Use),
            };
            if !lists[card].is_empty() {
                g.tactical.picker.card = card;
                apply(g, &lists, pick, stands.is_some());
            }
        }
    }
    let size = Vec2::new(layout::WIDTH, layout::HEIGHT) * scale;
    let corner_scale = scale * layout::CORNER_SIZE;
    let corner_size = Vec2::from(layout::CORNER) * corner_scale;
    let corner_at = corner_place(screen, g.menu.gameplay.tactical_swap_corners);
    let mouse = window.cursor_position().map(|p| p / ui);
    let inside = |at: Vec2, size: Vec2| {
        mouse
            .map(|m| m - at)
            .filter(|m| Rect::from_corners(Vec2::ZERO, size).contains(*m))
    };
    let over = inside(drawn.at, size).filter(|_| drawn.root.is_some());
    let over_corner = inside(corner_at, corner_size).filter(|_| drawn.corner.is_some());
    let under = over
        .and_then(|m| card_under(m / scale, 0..TARGET_CARDS, layout::CARDS_TOP))
        .or_else(|| {
            let m = over_corner? / corner_scale;
            card_under(m, TARGET_CARDS..CARDS, layout::CORNER_CARDS_TOP)
        });
    if wheel.delta.y != 0.0
        && let Some(card) = under.filter(|c| !lists[*c].is_empty())
    {
        g.tactical.picker.card = card;
        let by = if wheel.delta.y > 0.0 { -1 } else { 1 };
        apply(g, &lists, Pick::Cycle(by), stands.is_some());
    }

    // What the cards show.
    let picker = shown_picker(&g.tactical.picker, &lists);
    let before = drawn.view.take();
    let was = drawn.corner.take();
    let mut cards: [Option<Card>; CARDS] = std::array::from_fn(|n| {
        if n < TARGET_CARDS && stands.is_none() {
            return None;
        }
        let list = &lists[n];
        let press = *list.get(picker.at(n, list))?;
        let mut on = false;
        let (name, icon, count) = match press {
            Press::Item(id) => {
                let item = drawn.items.iter().find(|i| i.id == id)?;
                (item.name.clone(), item.icon.clone(), Some(item.count))
            }
            Press::Ability(id) => {
                on = n == TOGGLES && is_on(g, id);
                let text = crate::armory::effect_text(id);
                (text.name.to_string(), text.icon.to_string(), None)
            }
            Press::Rotation => return None,
        };
        let (cooldown, dim) = state(g, press, target);
        let same = match n.checked_sub(TARGET_CARDS) {
            Some(n) => was.as_ref().and_then(|(c, _)| c.cards[n].as_ref()),
            None => before.as_ref().and_then(|v| v.cards[n].as_ref()),
        };
        Some(Card {
            dim: dim.unwrap_or_else(|| same.is_some_and(|c| c.name == name && c.dim)),
            icon: drawn.icons.get(&icon, install.as_deref(), &mut images),
            name,
            count,
            cooldown,
            turns: list.len() > 1,
            on,
        })
    });
    let paint = |scale| Paint {
        scale,
        font: fonts.0.0.clone(),
        bold: fonts.1.0.clone(),
        ..default()
    };

    let corner = Corner {
        screen,
        at: corner_at,
        chosen: Some(picker.card).filter(|n| *n >= TARGET_CARDS),
        cards: std::array::from_fn(|n| cards[TARGET_CARDS + n].take()),
    };
    drawn.corner = Some(match was {
        Some((shown, root)) if shown == corner => (shown, root),
        was => {
            if let Some((_, root)) = was {
                commands.entity(root).despawn();
            }
            let root = draw_corner(&mut commands, &paint(corner_scale), &corner);
            (corner, root)
        }
    });
    if let Some(o) = overlay.as_deref_mut() {
        let (a, b) = (corner_at / screen, (corner_at + corner_size) / screen);
        o.tactical_corner = Some([a.x, a.y, b.x, b.y]);
    }

    // What stands over the target.
    let Some((target, spot)) = stands else {
        return;
    };
    let Some(unit) = g.world.unit(target) else {
        return;
    };
    let share = (unit.hp.max(0) as f64 / unit.max_hp.max(1) as f64).clamp(0.0, 1.0);
    let casting = cast_of(g, unit);
    let view = View {
        screen,
        name: crate::hud_bridge::unit_name(unit, &g.foe_names),
        tone: tone_of(g, unit),
        cast: casting.as_ref().map(|(c, _)| c.clone()),
        chosen: Some(picker.card).filter(|n| *n < TARGET_CARDS),
        cards: std::array::from_fn(|n| cards[n].take()),
    };

    // Where it stands: over the target, and still while the mouse is on it.
    let at = place(
        screen,
        spot,
        g.tactical.paused,
        tactical_ui::is_low(overlay.as_deref()),
    );
    let moved = drawn.root.is_none() || (over.is_none() && at != drawn.at);
    if moved {
        drawn.at = at;
    }

    let health = (share * 1_000.0).ceil() as u32;
    let cast = casting.map_or(0, |(_, full)| full);
    if before.as_ref() != Some(&view) || drawn.root.is_none() {
        if let Some(root) = drawn.root.take() {
            commands.entity(root).despawn();
        }
        drawn.root = Some(draw(
            &mut commands,
            &paint(scale),
            &view,
            drawn.at,
            (health, cast),
        ));
    } else {
        if moved && let Some(mut node) = drawn.root.and_then(|r| nodes.get_mut(r).ok()) {
            (node.left, node.top) = (Val::Px(at.x), Val::Px(at.y));
        }
        if drawn.health != health {
            for fill in &fills {
                if let Ok(mut node) = nodes.get_mut(fill) {
                    node.width = Val::Percent(health as f32 * 0.1);
                }
            }
        }
        if drawn.cast != cast {
            for fill in &cast_fills {
                if let Ok(mut node) = nodes.get_mut(fill) {
                    node.width = Val::Percent(cast as f32 * 0.1);
                }
            }
        }
    }
    drawn.health = health;
    drawn.cast = cast;
    drawn.view = Some(view);
    if let Some(o) = overlay.as_deref_mut() {
        let (a, b) = (drawn.at / screen, (drawn.at + size) / screen);
        o.tactical_picker = Some([a.x, a.y, b.x, b.y]);
        o.tactical_plate = true;
    }
}

/// The picker as it is drawn: a card with nothing on it is never the chosen
/// one, unless they are all empty.
fn shown_picker(picker: &Picker, lists: &Lists) -> Picker {
    let mut p = picker.clone();
    if lists[p.card].is_empty() {
        p.step(1, std::array::from_fn(|n| !lists[n].is_empty()));
    }
    p
}

/// Which of `cards` is at `at`, in a selector whose cards start at `top`.
fn card_under(at: Vec2, mut cards: std::ops::Range<usize>, top: f32) -> Option<usize> {
    let (w, h) = layout::CARD;
    cards.find(|n| {
        let x = at.x - layout::card_left(*n);
        (0.0..=w).contains(&x) && (0.0..=h).contains(&(at.y - top))
    })
}

/// The left top corner of the cards in the corner of the screen: the right
/// one, or the left one when the player has swapped them with their own frame.
fn corner_place(screen: Vec2, left: bool) -> Vec2 {
    let s = strip::scale(screen.x, screen.y);
    let size = Vec2::from(layout::CORNER) * layout::CORNER_SIZE * s;
    let from = layout::CORNER_FROM * s;
    let x = if left { from } else { screen.x - size.x - from };
    Vec2::new(x, screen.y - size.y - from).round()
}

/// Whether a target whose head is at `spot` is in view. A head a little over
/// the screen's edge still counts, since the rest of a near target shows.
fn in_view(screen: Vec2, spot: Vec2) -> bool {
    (0.0..=screen.x).contains(&spot.x) && (-screen.y * 0.35..=screen.y).contains(&spot.y)
}

/// The selector's left top corner: over the target's head at `spot`. Where
/// the screen's edge or the pause notice leaves no room, it moves to the side
/// of the head instead of down onto it. It also keeps off the strip.
fn place(screen: Vec2, spot: Vec2, paused: bool, low: bool) -> Vec2 {
    let s = strip::scale(screen.x, screen.y);
    let size = Vec2::new(layout::WIDTH, layout::HEIGHT) * s;
    let margin = layout::MARGIN * s;
    let gap = layout::OVER_TARGET * s;
    // Whether it stands over or under something in the middle of the screen.
    let meets =
        |x: f32, width: f32| (x + size.x * 0.5 - screen.x * 0.5).abs() < (size.x + width) * 0.5;
    let within = |x: f32| x.clamp(margin, screen.x - size.x - margin);

    let mut at = spot - Vec2::new(size.x * 0.5, gap + size.y);
    at.x = within(at.x);
    let top = if paused && meets(at.x, strip::BANNER.0 * s) {
        (strip::BANNER_TOP + strip::BANNER.1) * s + margin
    } else {
        margin
    };
    let down = top - at.y;
    if down > 0.0 {
        at.y = top;
        // A little at first, so that it slides round the head.
        let beside = size.x * 0.5 + layout::BESIDE_HEAD * s;
        let right = spot.x + beside + size.x * 0.5 + margin <= screen.x;
        let aside = (down * 3.0).min(beside);
        at.x = within(at.x + if right { aside } else { -aside });
    }
    let bottom = if meets(at.x, strip::WIDTH * s) {
        tactical_ui::strip_rect(screen, low)[1] * screen.y
    } else {
        screen.y
    };
    at.y = at.y.min(bottom - margin - size.y);
    at.round()
}

/// The colour SWTOR's name plates give a character's name and bar, as the
/// interface sets it (`external::sync_nameplate`): red for an enemy, yellow
/// for one that fights only when attacked, green for the player's companion and
/// blue for any other friend.
fn tone_of(g: &crate::Game, u: &sim::Unit) -> Color {
    let companion = g.world.unit(PLAYER).and_then(|me| me.companion);
    match (u.hostile, u.brain.as_ref().is_some_and(|b| b.aggro <= 0)) {
        (true, true) => Color::srgb(1.0, 0.85, 0.15),
        (true, false) => Color::srgb(1.0, 0.15, 0.15),
        (false, _) if companion == Some(u.id) => Color::srgb(0.15, 1.0, 0.2),
        (false, _) => Color::srgb(0.25, 0.5, 1.0),
    }
}

/// Whether a toggle of the player's is on.
pub(super) fn is_on(g: &crate::Game, id: play::AbilityId) -> bool {
    let hides = g.world.ability(id).is_some_and(|d| d.stealth);
    let hidden = g.world.unit(PLAYER).is_some_and(|me| me.stealthed);
    (hides && hidden) || g.world.auras_on(PLAYER).any(|a| a.def.id == id)
}

/// What a unit is casting or channelling, and how full its bar is, in
/// thousandths. As in SWTOR, a cast fills the bar and a channel empties it.
fn cast_of(g: &crate::Game, u: &sim::Unit) -> Option<(Casting, u32)> {
    let a = u.caster.activating.as_ref()?;
    let def = g.world.abilities.get(a.ability as usize)?;
    let length = a.ends.saturating_sub(a.started).max(1);
    let done = g.world.now.saturating_sub(a.started).min(length);
    let channel = matches!(a.activation, swtor_prep::combat::Activation::Channel { .. });
    let full = if channel { length - done } else { done };
    let casting = Casting {
        name: crate::armory::effect_text(def.id).name.to_string(),
        stops: a.interruptible,
    };
    Some((casting, (full * 1_000 / length) as u32))
}

/// `health` and `cast` are how full those bars are, in thousandths.
fn draw(
    commands: &mut Commands,
    paint: &Paint,
    v: &View,
    at: Vec2,
    (health, cast): (u32, u32),
) -> Entity {
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(at.x),
        top: Val::Px(at.y),
        width: paint.px(layout::WIDTH),
        height: paint.px(layout::HEIGHT),
        ..default()
    };
    commands
        // Over SWTOR's interface, under the strip and the windows.
        .spawn((Root, node, GlobalZIndex(3)))
        .with_children(|b| {
            if let Some(casting) = &v.cast {
                cast_bar(b, paint, casting, cast);
            }
            frame(b, paint, v, health);
            for (n, shown) in v.cards.iter().enumerate() {
                card(b, paint, (n, layout::CARDS_TOP), shown.as_ref(), v.chosen);
            }
            if let Some(shown) = v.chosen.and_then(|n| v.cards[n].as_ref()) {
                caption(b, paint, &shown.name, layout::HEIGHT - layout::CAPTION * 0.5);
            }
        })
        .id()
}

fn draw_corner(commands: &mut Commands, paint: &Paint, v: &Corner) -> Entity {
    let (w, h) = layout::CORNER;
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(v.at.x),
        top: Val::Px(v.at.y),
        width: paint.px(w),
        height: paint.px(h),
        ..default()
    };
    commands
        .spawn((CornerRoot, node, GlobalZIndex(3)))
        .with_children(|b| {
            for (n, shown) in v.cards.iter().enumerate() {
                let n = TARGET_CARDS + n;
                card(
                    b,
                    paint,
                    (n, layout::CORNER_CARDS_TOP),
                    shown.as_ref(),
                    v.chosen,
                );
            }
            let chosen = v.chosen.and_then(|n| v.cards[n - TARGET_CARDS].as_ref());
            if let Some(shown) = chosen {
                caption(b, paint, &shown.name, layout::CAPTION * 0.5);
            }
        })
        .id()
}

/// Bold text in the middle of a place, with a thin black edge all round so
/// that it can be read with nothing behind it.
fn outlined(
    to: &mut Parent,
    paint: &Paint,
    (x, y, w): (f32, f32, f32),
    text: &str,
    size: f32,
    tone: Color,
) {
    let edge = 1.0 / paint.scale.min(1.0);
    let black = Color::BLACK.with_alpha(0.9);
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = (x + dx * edge, y + dy * edge, w);
        paint.write(to, at, Middle, text, size, black, true);
    }
    paint.write(to, (x, y, w), Middle, text, size, tone, true);
}

/// The dark trough of a bar. Its border is the room around the full part.
fn trough(paint: &Paint, (x, y, w, h): (f32, f32, f32, f32)) -> impl Bundle + use<> {
    (
        Node {
            border: UiRect::all(Val::Px(paint.scale.max(1.0))),
            ..paint.place(x, y, w, h)
        },
        RetailPart::new(Part::BarTrough, paint.scale),
        BackgroundColor(Color::BLACK.with_alpha(0.8)),
        BorderColor::all(Color::BLACK),
    )
}

/// The full part of a bar, `full` thousandths of its trough. SWTOR's art for
/// it is green only, and these bars have the colour of what they show.
fn filling(paint: &Paint, full: u32) -> Node {
    Node {
        width: Val::Percent(full as f32 * 0.1),
        height: Val::Percent(100.0),
        // The trough has round ends.
        border_radius: ui_theme::radius(3.0 * paint.scale),
        ..default()
    }
}

/// What the target is casting: gold while an interrupt would stop it, and the
/// grey when nothing does.
fn cast_bar(to: &mut Parent, paint: &Paint, casting: &Casting, full: u32) {
    use layout::*;
    let tone = if casting.stops {
        HEADING
    } else {
        let [_, r, g, b] = FIXED_CAST_COLOUR.to_be_bytes();
        Color::srgb_u8(r, g, b)
    };
    to.spawn(trough(paint, (0.0, 0.0, WIDTH, CAST)))
        .with_children(|b| {
            b.spawn((
                CastFill,
                filling(paint, full),
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    ColorStop::percent(tone.mix(&Color::BLACK, 0.3), 0.0),
                    ColorStop::percent(tone.mix(&Color::BLACK, 0.6), 100.0),
                ])),
            ));
        });
    let at = (WIDTH * 0.5, CAST * 0.5, WIDTH);
    outlined(to, paint, at, &casting.name, 11.0, TEXT_BRIGHT);
}

/// The target's name and health, as SWTOR's name plates have them: the name
/// with nothing behind it over a thin bar in the same colour.
fn frame(to: &mut Parent, paint: &Paint, v: &View, health: u32) {
    use layout::*;
    let at = (WIDTH * 0.5, NAME_TOP + NAME * 0.5, WIDTH);
    outlined(to, paint, at, &v.name, 15.0, v.tone);
    let (w, h) = BAR;
    to.spawn(trough(paint, ((WIDTH - w) * 0.5, NAME_TOP + NAME, w, h)))
        .with_children(|b| {
            // Lit along the top, as the game's bars are.
            let lit = v.tone.mix(&Color::WHITE, 0.35);
            let deep = v.tone.mix(&Color::BLACK, 0.45);
            b.spawn((
                HealthFill,
                filling(paint, health),
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    ColorStop::percent(lit, 0.0),
                    ColorStop::percent(v.tone, 40.0),
                    ColorStop::percent(deep, 100.0),
                ])),
            ));
        });
}

/// Card `n`, `y` down: an arrow, the entry's icon and another arrow, with
/// nothing behind them. The chosen one's icon has the glow of a selected slot.
fn card(
    to: &mut Parent,
    paint: &Paint,
    (n, y): (usize, f32),
    shown: Option<&Card>,
    chosen: Option<usize>,
) {
    use layout::*;
    let x = card_left(n);
    let (w, h) = CARD;
    let place = (x + (w - ICON) * 0.5, y + (h - ICON) * 0.5, ICON);
    let Some(shown) = shown else {
        tactical_ui::slot_box(to, paint, place, Stand::default());
        return;
    };
    if shown.turns {
        for (by, top, glyph) in [(-1, y, "arrow_up"), (1, y + h - ARROW, "arrow_down")] {
            let glyph = Part::Glyph(glyph);
            let size = glyph.natural_size();
            // SWTOR's icon button would hide the world behind the arrow. So
            // the arrow has only the sheen of a slot, while the mouse is on it.
            to.spawn((
                Button,
                Click::Cycle(n, by),
                paint.place(x, top, w, ARROW),
                RetailPart::new(Part::SlotHover, paint.scale),
                RetailControl::default(),
            ))
            .with_children(|b| {
                let (left, top) = ((w - size.x) * 0.5, (ARROW - size.y) * 0.5);
                b.spawn((
                    paint.place(left, top, size.x, size.y),
                    RetailPart::new(glyph, paint.scale),
                ));
            });
        }
    }

    let stand = Stand {
        clicks: true,
        chosen: chosen == Some(n),
        ..default()
    };
    let mut made = tactical_ui::slot_box(to, paint, place, stand);
    made.insert(Click::Use(n));
    made.with_children(|b| {
        let light = if shown.dim { 0.38 } else { 1.0 };
        tactical_ui::slot_face(b, paint, ICON, &shown.name, shown.icon.as_ref(), light);
        if let Some(count) = shown.count {
            tactical_ui::corner(b, paint, count.to_string(), 12.0);
        }
        if shown.on {
            tactical_ui::corner(b, paint, "ON".into(), 12.0);
        }
        if let Some(left) = shown.cooldown {
            b.spawn((
                Text::new(left.to_string()),
                ui_theme::text_font(tactical_ui::bold(paint), 19.0 * paint.scale),
                TextColor(TEXT_BRIGHT),
                tactical_ui::shadow(paint),
            ));
        }
    });
}

/// The name of what the chosen card shows.
fn caption(to: &mut Parent, paint: &Paint, name: &str, middle: f32) {
    let at = (layout::WIDTH * 0.5, middle, layout::WIDTH);
    outlined(to, paint, at, name, 13.0, HEADING);
}

#[cfg(test)]
mod tests {
    use super::*;
    use play::AbilityId;

    const HIT: AbilityId = AbilityId(77);
    const PUSH: AbilityId = AbilityId(78);
    const PASSIVE: AbilityId = AbilityId(79);

    fn game() -> crate::Game {
        let mut g = openhero_state::new_game(false);
        g.style = input::options::CombatStyle::Tactical;
        g.world.set_rules(sim::Rules::default());
        let mut push = sim::AbilityDef::instant(PUSH, 100, 1_000);
        push.attack = sim::resolve::Attack::Force;
        g.world.abilities.extend([
            sim::AbilityDef::instant(HIT, 100, 1_000),
            push,
            sim::AbilityDef::instant(PASSIVE, 100, 1_000),
        ]);
        g.bar = vec![HIT, PUSH, PASSIVE, HIT];
        g
    }

    fn medpac() -> Item {
        Item {
            id: 41,
            name: "Medpac".into(),
            icon: String::new(),
            count: 3,
            record: Some("itm.medpac".into()),
        }
    }

    #[test]
    fn abilities_and_items_are_sorted_onto_their_cards() {
        let g = game();
        let l = lists(&g, |n| n == 2, &[medpac()]);
        assert_eq!(
            l[0].iter().filter(|p| **p == Press::Ability(HIT)).count(),
            1
        );
        assert!(l[1].contains(&Press::Ability(PUSH)));
        assert!(!l[0].contains(&Press::Ability(PUSH)));
        assert!(!l.concat().contains(&Press::Ability(PASSIVE)));
        assert_eq!(l[ITEMS], [Press::Item(41)]);
        assert!(l[HEALING].is_empty() && l[TOGGLES].is_empty());
    }

    #[test]
    fn healing_defences_and_toggles_have_cards_of_their_own() {
        let hit = sim::AbilityDef::instant(HIT, 100, 1_000);
        assert_eq!(card_of(&hit), 0);
        let mut shield = sim::AbilityDef::instant(HIT, 0, 0);
        shield.target_rule = sim::TargetRule::SelfOrNone;
        assert_eq!(card_of(&shield), HEALING);
        let mut mend = shield.clone();
        mend.target_rule = sim::TargetRule::Friendly;
        mend.range = 3_000;
        assert_eq!(card_of(&mend), HEALING);
        let mut stun = sim::AbilityDef::instant(HIT, 0, 1_000);
        stun.target_rule = sim::TargetRule::Enemy;
        stun.stun = 4_000;
        assert_eq!(card_of(&stun), 1);
        // A blow all round the player is no defence.
        let mut sweep = shield.clone();
        sweep.damage = 500;
        assert!(card_of(&sweep) < TARGET_CARDS);
        // Stealth is a toggle, and an escape with a long cooldown is not.
        let mut hide = shield.clone();
        hide.stealth = true;
        assert_eq!(card_of(&hide), TOGGLES);
        hide.cooldown = 120_000;
        assert_eq!(card_of(&hide), HEALING);
        shield.flags.modal_group = Some(1);
        assert_eq!(card_of(&shield), TOGGLES);
    }

    /// What the cards hold for each class at level 80, on the live install.
    #[test]
    #[ignore = "reads the game install"]
    fn live_abilities_on_their_cards() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("install"));
        let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
            &install,
        ));
        for (loadout, (class, _)) in input::options::LOADOUTS.iter().enumerate() {
            for discipline in input::options::disciplines_of(class) {
                let prep = viewer_combat::armory::prepare_arm(
                    install.clone(),
                    catalog.clone(),
                    loadout,
                    discipline.key.into(),
                    Some(80),
                    None,
                    [255; 8],
                );
                let mut g = openhero_state::new_game(false);
                viewer_combat::armory::arm_player(
                    &mut g,
                    &prep.armory,
                    &install,
                    loadout,
                    discipline.key,
                    Some(80),
                );
                let l = lists(&g, |_| false, &[]);
                assert!(!l[0].is_empty(), "attacks");
                // The ability wheel starts with the bar, in its order, and
                // misses nothing from the cards but passives.
                let (wheel, on_bar) = super::super::ability_wheel::held(&g);
                let first: Vec<_> = g.bar.iter().filter(|a| wheel.contains(a)).collect();
                assert_eq!(wheel[..on_bar].iter().collect::<Vec<_>>(), first);
                for press in &l[TOGGLES] {
                    let Press::Ability(a) = press else { continue };
                    assert!(wheel.contains(a), "toggle {a:?}");
                }
                let left_out: Vec<_> = l
                    .concat()
                    .into_iter()
                    .filter_map(|p| match p {
                        Press::Ability(a) if !wheel.contains(&a) => {
                            Some(crate::armory::effect_text(a).name.to_string())
                        }
                        _ => None,
                    })
                    .collect();
                let me = g.world.unit(PLAYER).unwrap();
                eprintln!(
                    "{} wheel: {} entries, {on_bar} from the bar, left out: {}; blocks {}, a hit costs {} of {}",
                    discipline.key,
                    wheel.len(),
                    left_out.join(", "),
                    !me.ranged_style,
                    sim::action::block_cost(&me.resource),
                    me.resource.max,
                );
                for (n, card) in ["attacks", "powers", "healing", "items", "toggles"]
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| *n != ITEMS)
                {
                    let names: Vec<_> = l[n]
                        .iter()
                        .map(|p| match p {
                            Press::Ability(a) => crate::armory::effect_text(*a).name.to_string(),
                            _ => String::new(),
                        })
                        .collect();
                    eprintln!("{} {card}: {}", discipline.key, names.join(", "));
                }
            }
        }
    }

    #[test]
    fn stacks_of_one_item_are_one_entry() {
        let mut inv = PlayerInventory::default();
        let records = [Some("itm.potion.medpac"), Some("itm.potion.medpac"), None];
        for (n, record) in records.into_iter().enumerate() {
            let id = 5001 + n as u32;
            inv.bag[n] = Some(flash_hud::panels::ItemEntry {
                id,
                name: "Medpac".into(),
                is_consumable: true,
                stack_count: 2,
                ..default()
            });
            if let Some(record) = record {
                inv.item_records.insert(id, record.into());
            }
        }
        let got = usable_items(&inv).into_iter().map(|i| (i.id, i.count));
        assert_eq!(got.collect::<Vec<_>>(), [(5001, 4), (5003, 2)]);
    }

    #[test]
    fn the_item_card_stays_on_its_kind_of_item() {
        let stim = |id| Item {
            id,
            record: Some("itm.stim".into()),
            ..medpac()
        };
        let mut p = Picker::default();
        p.turn_to(ITEMS, Press::Item(50));
        follow_item(&mut p, &[medpac(), stim(50)], &[medpac(), stim(51)]);
        assert_eq!(p.shown(ITEMS), Some(Press::Item(51)));
        // None left: the first entry shows instead.
        follow_item(&mut p, &[medpac(), stim(51)], &[medpac()]);
        assert_eq!(p.at(ITEMS, &[Press::Item(41)]), 0);
    }

    #[test]
    fn keys_choose_turn_and_line_up() {
        let mut g = game();
        g.world.units.retain(|u| u.id == PLAYER);
        let l = [
            vec![Press::Ability(HIT), Press::Ability(PASSIVE)],
            vec![],
            vec![Press::Item(41)],
            vec![],
            vec![],
        ];
        apply(&mut g, &l, Pick::Cycle(1), true);
        apply(&mut g, &l, Pick::Card(1), true);
        assert_eq!(g.tactical.picker.card, 2, "past the empty card");
        apply(&mut g, &l, Pick::Use, true);
        apply(&mut g, &l, Pick::Card(1), true);
        apply(&mut g, &l, Pick::Use, true);
        let lined: Vec<_> = g.tactical.orders.iter().map(|o| o.press).collect();
        assert_eq!(lined, [Press::Item(41), Press::Ability(PASSIVE)]);

        // The target's cards have just gone: a key meant for one does nothing.
        apply(&mut g, &l, Pick::Use, false);
        assert_eq!(g.tactical.orders.len(), 2);
        apply(&mut g, &l, Pick::Card(1), false);
        apply(&mut g, &l, Pick::Use, false);
        assert_eq!(g.tactical.orders.len(), 3);
    }

    #[test]
    fn it_stands_over_the_head_or_beside_it_but_never_on_it() {
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (1280, 800),
        ] {
            let screen = Vec2::new(w as f32, h as f32);
            let s = strip::scale(screen.x, screen.y);
            let size = Vec2::new(layout::WIDTH, layout::HEIGHT) * s;
            let above = place(screen, screen * 0.5, false, true);
            assert!((above.y + size.y) < screen.y * 0.5, "{w}x{h}");
            assert!((above.x + size.x * 0.5 - screen.x * 0.5).abs() < 1.5);
            for (paused, low) in [(false, false), (false, true), (true, false), (true, true)] {
                for x in 0..=20 {
                    for y in -6..=20 {
                        let spot = screen * Vec2::new(x as f32, y as f32) / 20.0;
                        let at = place(screen, spot, paused, low);
                        let what = format!("{w}x{h} {spot} {paused}: {at}");
                        let end = at + size;
                        assert!(at.x >= 0.0 && at.y >= 0.0, "{what}");
                        assert!(end.x <= screen.x && end.y <= screen.y, "{what}");
                        // The head's middle, a little under its top.
                        let head = spot + Vec2::new(0.0, 12.0 * s);
                        let on = Rect::from_corners(at, end).contains(head);
                        assert!(!on || head.y < 0.0, "{what}");
                        let middle = end.x > (screen.x - strip::WIDTH * s) * 0.5
                            && at.x < (screen.x + strip::WIDTH * s) * 0.5;
                        let floor = tactical_ui::strip_rect(screen, low)[1] * screen.y;
                        assert!(!middle || end.y <= floor + 1.0, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_corner_cards_stay_clear_of_the_strip_on_either_side() {
        for (w, h) in [(1280.0, 720.0), (1280.0, 800.0), (3840.0, 2160.0)] {
            let screen = Vec2::new(w, h);
            let size =
                Vec2::from(layout::CORNER) * layout::CORNER_SIZE * strip::scale(screen.x, screen.y);
            let [l, _, r, _] = tactical_ui::strip_rect(screen, true);
            let right = corner_place(screen, false);
            assert!(right.x > r * w && right.x + size.x < w && right.y + size.y < h);
            let left = corner_place(screen, true);
            assert!(left.x > 0.0 && left.x + size.x < l * w);
            // As far from the bottom as from the side.
            for (side, y) in [(w - right.x - size.x, right.y), (left.x, left.y)] {
                assert!((side - (h - y - size.y)).abs() <= 1.0, "{w}x{h}");
            }
        }
    }

    #[test]
    fn a_target_out_of_view_has_no_selector() {
        let screen = Vec2::new(1920.0, 1080.0);
        assert!(in_view(screen, screen * 0.5));
        assert!(in_view(screen, Vec2::new(900.0, -100.0)));
        for spot in [
            (-5.0, 500.0),
            (1930.0, 500.0),
            (900.0, 1100.0),
            (900.0, -500.0),
        ] {
            assert!(!in_view(screen, Vec2::from(spot)), "{spot:?}");
        }
    }

    #[test]
    fn breathing_does_not_move_it_and_kneeling_does() {
        assert_eq!(steady(None, 1.8), 1.8);
        assert_eq!(steady(Some(1.8), 1.85), 1.8);
        let mut tall = 1.8;
        for _ in 0..60 {
            tall = steady(Some(tall), 0.9);
        }
        assert!((tall - 0.9).abs() < 0.13, "{tall}");
    }

    #[test]
    fn the_target_shows_only_when_it_matters() {
        let mut g = game();
        g.world.units.retain(|u| u.id == PLAYER);
        let id = EntityId(900);
        g.world
            .units
            .push(sim::Unit::new(id, 1_000, [200, 0, 0], true));
        assert_eq!(target(&g), None);
        g.world.units[0].target = Some(id);
        assert_eq!(target(&g), Some(id));
        g.world.units[1].hostile = false;
        assert_eq!(target(&g), None, "a friend, out of a fight");
        g.tactical.paused = true;
        assert_eq!(target(&g), Some(id));
        g.world.units[1].hp = 0;
        assert_eq!(target(&g), None);
    }

    fn view() -> View {
        let card = |name: &str, turns| {
            Some(Card {
                name: name.into(),
                icon: None,
                count: None,
                cooldown: None,
                dim: false,
                turns,
                on: false,
            })
        };
        View {
            screen: Vec2::new(1920.0, 1080.0),
            name: "Sith Warrior".into(),
            tone: Color::srgb(1.0, 0.15, 0.15),
            cast: None,
            chosen: Some(0),
            cards: [card("Slash", true), card("Force Push", false)],
        }
    }

    #[test]
    fn a_card_has_arrows_only_when_it_turns() {
        let mut world = World::new();
        let paint = Paint {
            scale: 1.0,
            ..default()
        };
        draw(&mut world.commands(), &paint, &view(), Vec2::ZERO, (500, 0));
        world.flush();
        let mut q = world.query::<&Click>();
        let clicks: Vec<_> = q.iter(&world).copied().collect();
        let want = [
            Click::Cycle(0, -1),
            Click::Cycle(0, 1),
            Click::Use(0),
            Click::Use(1),
        ];
        assert_eq!(clicks.len(), want.len());
        assert!(want.iter().all(|c| clicks.contains(c)), "{clicks:?}");
        // The whole width of the card turns it, not only the arrow's picture.
        let mut q = world.query::<(&Click, &Node)>();
        for (click, node) in q.iter(&world) {
            let (w, h) = match click {
                Click::Cycle(..) => (layout::CARD.0, layout::ARROW),
                Click::Use(_) => (layout::ICON, layout::ICON),
            };
            assert_eq!((node.width, node.height), (Val::Px(w), Val::Px(h)));
        }
        let middle = |n| Vec2::new(layout::card_left(n) + 5.0, layout::CARDS_TOP + 5.0);
        let top = layout::CARDS_TOP;
        assert_eq!(
            [0, 1].map(|n| card_under(middle(n), 0..TARGET_CARDS, top)),
            [0, 1].map(Some)
        );
        assert_eq!(card_under(Vec2::ZERO, 0..TARGET_CARDS, top), None);
        let first = card_under(Vec2::splat(5.0), TARGET_CARDS..CARDS, 0.0);
        assert_eq!(first, Some(HEALING));
    }

    /// Both of the style's systems as the game runs them, in a fight.
    fn app() -> App {
        let mut g = game();
        g.basic = HIT;
        g.bar = vec![HIT, PASSIVE, PUSH];
        g.world.units.retain(|u| u.id == PLAYER);
        let foe = sim::Unit::new(EntityId(900), 1_000, [200, 0, 0], true);
        g.world.units.push(foe);
        g.world.units[0].target = Some(EntityId(900));
        let mut app = App::new();
        app.insert_resource(g)
            .init_resource::<Feed>()
            .init_resource::<PlayerInventory>()
            .init_resource::<UiScale>()
            .init_resource::<GameUiFont>()
            .init_resource::<crate::flash::render::GameUiFontBold>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<Assets<Image>>()
            .add_systems(Update, (update, tactical_ui::update).chain());
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app
    }

    fn roots(app: &mut App) -> usize {
        app.world_mut().query::<&Root>().iter(app.world()).count()
    }

    fn lined(app: &App) -> Vec<Press> {
        let g = app.world().resource::<crate::Game>();
        g.tactical.orders.iter().map(|o| o.press).collect()
    }

    #[test]
    fn keys_and_clicks_line_up_what_the_cards_show() {
        let mut app = app();
        app.update();
        assert_eq!(roots(&mut app), 1);

        let mut g = app.world_mut().resource_mut::<crate::Game>();
        g.tactical.paused = true;
        g.tactical.picks = vec![Pick::Cycle(1), Pick::Use];
        app.update();
        assert_eq!(lined(&app), [Press::Ability(PASSIVE)]);

        let mut q = app.world_mut().query::<(Entity, &Click)>();
        let power = q.iter(app.world()).find(|(_, c)| **c == Click::Use(1));
        let power = power.unwrap().0;
        app.world_mut()
            .entity_mut(power)
            .insert(Interaction::Pressed);
        app.update();
        app.update();
        let want = [Press::Ability(PASSIVE), Press::Ability(PUSH)];
        assert_eq!(lined(&app), want, "one click lines up one action");
    }

    #[test]
    fn it_goes_with_the_target_and_in_the_other_styles() {
        let mut app = app();
        app.update();
        app.world_mut().resource_mut::<crate::Game>().world.units[1].hp = 0;
        let corners = |app: &mut App| {
            let mut q = app.world_mut().query::<&CornerRoot>();
            q.iter(app.world()).count()
        };
        app.update();
        assert_eq!((roots(&mut app), corners(&mut app)), (0, 1));
        let mut g = app.world_mut().resource_mut::<crate::Game>();
        g.world.units[1].hp = 1_000;
        g.style = input::options::CombatStyle::Classic;
        app.update();
        assert_eq!((roots(&mut app), corners(&mut app)), (0, 0));
    }

    #[test]
    fn a_cast_fills_its_bar_and_a_channel_empties_it() {
        use swtor_prep::combat::Activation;
        let mut app = app();
        let bar = |app: &mut App| {
            app.update();
            let mut q = app.world_mut().query_filtered::<&Node, With<CastFill>>();
            q.iter(app.world()).next().map(|n| n.width)
        };
        assert_eq!(bar(&mut app), None, "nothing is cast");
        for (activation, stops, widths) in [
            (Activation::Cast { ms: 2_000 }, true, [25.0, 75.0]),
            (Activation::channel(2_000, 500, false), false, [75.0, 25.0]),
        ] {
            let mut g = app.world_mut().resource_mut::<crate::Game>();
            let now = g.world.now;
            let slot = g.world.abilities.iter().position(|d| d.id == HIT).unwrap() as u32;
            g.world.units[1]
                .caster
                .start(now, slot, None, activation, stops, 100)
                .unwrap();
            for (after, width) in [500, 1_500].into_iter().zip(widths) {
                app.world_mut().resource_mut::<crate::Game>().world.now = now + after;
                assert_eq!(bar(&mut app), Some(Val::Percent(width)));
            }
            let mut g = app.world_mut().resource_mut::<crate::Game>();
            let unit = &g.world.units[1];
            assert_eq!(cast_of(&g, unit).unwrap().0.stops, stops);
            g.world.units[1].caster.activating = None;
            assert_eq!(bar(&mut app), None);
        }
    }

    #[test]
    fn health_changes_without_drawing_again() {
        let mut app = app();
        app.update();
        let mut q = app.world_mut().query_filtered::<Entity, With<Root>>();
        let before = q.single(app.world()).unwrap();
        app.world_mut().resource_mut::<crate::Game>().world.units[1].hp = 250;
        app.update();
        assert_eq!(q.single(app.world()).unwrap(), before);
        let mut fill = app.world_mut().query_filtered::<&Node, With<HealthFill>>();
        let width = fill.single(app.world()).unwrap().width;
        assert_eq!(width, Val::Percent(25.0));
    }
}
