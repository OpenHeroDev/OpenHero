//! Action Mode layered UI: dynamic multi-state reticle, diegetic contextual
//! interact prompt, and optional minimal ESO-style Action HUD (Health and
//! Class Resource bars with OOC fade, Dual 5+1 bar, Target Bar with
//! Off-Balance/debuffs/cast bar, and top Compass).
//!
//! All of those stay `Visibility::Hidden` whenever Classic Mode is active, so
//! toggling back to Classic leaves zero lingering Action Mode UI elements.
//!
//! Three parts do not need the action camera. The dodge marks show while a dodge
//! charge is missing. The cover marker shows whenever the client names a
//! cover spot (`Game::cover_mark`). The block marks show whenever the player
//! owes Focus or Rage for blocked hits, or an enemy broke the player's block.

use bevy::prelude::*;
use input::Action;
use play::camera::Mode;
use viewer::options::{CombatStyle, KEYBOARD, PAD, bound};
use viewer::tune::Tunable;
use viewer::{Game, MainCamera, PLAYER};

use crate::combat_input::{Pick, hovered, npc_opens_vendor};
use crate::hud_bridge::{npc_class_label, short_name, unit_name};

/// Reticle target allegiance and weapon-reach state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReticleAllegiance {
    Empty,
    Friendly,
    Interactable,
    HostileInRange,
    HostileOutOfRange,
}

/// ESO-style stealth detection eye state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StealthEyeState {
    /// Completely hidden: narrow closed slit.
    Hidden,
    /// An enemy is suspicious: half-open amber eye.
    Suspicious,
    /// Detected / in combat: wide open crimson eye.
    Detected,
}

/// Per-frame snapshot driving the layered Action Mode reticle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReticleState {
    /// The crosshair, or the stealth eye in its place, is on the screen.
    pub visible: bool,
    pub allegiance: ReticleAllegiance,
    pub opacity: f32,
    pub soft_targeted: bool,
    /// The player locked the current target.
    pub locked: bool,
    /// The crosshair is on the current target's head, and headshots count.
    pub head_aim: bool,
    /// How large the crosshair is. 1 is its normal size.
    pub scale: f32,
    pub light_pulse: f32,
    pub heavy_charge: Option<f32>,
    pub stealth_eye: Option<StealthEyeState>,
}

/// Per-frame snapshot for the diegetic contextual interact prompt below the reticle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InteractPromptState {
    pub text: String,
    pub greyed: bool,
}

/// The player looks at the game itself, with no window, menu or conversation
/// over it.
fn in_play(g: &Game) -> bool {
    !crate::charselect::active()
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.flash_window_open
        && !g.creating
        && g.talk.is_none()
}

/// The action style's camera is on and nothing covers the game.
fn action_view(g: &Game) -> bool {
    g.style == CombatStyle::Action && g.rig.mode == Mode::Action && in_play(g)
}

/// The enemy the HUD tells about: the player's target, else the locked one.
fn shown_target(g: &Game) -> Option<&sim::Unit> {
    g.world
        .unit(PLAYER)
        .and_then(|me| me.target)
        .or(g.soft.current.filter(|_| g.soft.locked))
        .and_then(|id| g.world.unit(id))
        .filter(|u| u.alive())
}

/// The first key or button of `action` on the device the player used last, or
/// `None` when it has none.
fn key_name(g: &Game, action: Action) -> Option<String> {
    let pad = g.frame.last_device == input::Device::Gamepad;
    let names = bound(
        g.mapper.profiles.get(if pad { PAD } else { KEYBOARD })?,
        action,
    );
    let name = names.split(',').next()?.trim().trim_start_matches("Key");
    (!name.is_empty() && name != "-").then(|| name.to_string())
}

/// The crosshair's size. Each weapon has its own, aiming makes it up to 35%
/// smaller, and shots fired in a row make it larger.
pub(crate) fn reticle_scale(weapon: f32, aim: f32, bloom: f32) -> f32 {
    (weapon * (1.0 - 0.35 * aim.clamp(0.0, 1.0)) * (1.0 + bloom.max(0.0))).clamp(0.3, 4.0)
}

/// The crosshair's colour while it is on the target's head.
fn headshot_color(opacity: f32) -> Color {
    Color::srgba(1.0, 0.45, 0.05, opacity)
}

/// The colour of the words for a broken block.
fn block_broken_color(opacity: f32) -> Color {
    Color::srgba(1.0, 0.30, 0.22, opacity)
}

/// How many dodge marks there are, one for each charge.
const DODGE_MARKS: usize = sim::DODGE_CHARGES as usize;

/// How full each dodge mark is, from 0 to 1. `None` while the player has every
/// charge, so that the marks are gone when there is nothing to wait for.
pub(crate) fn compute_dodge_marks(g: &Game) -> Option<[f32; DODGE_MARKS]> {
    if !g.world.rules.dodge || !marks_fit(g) {
        return None;
    }
    let me = g
        .world
        .unit(PLAYER)
        .filter(|u| u.alive() && u.dodge_charges < sim::DODGE_CHARGES)?;
    let ready = usize::from(me.dodge_charges);
    let left = me.dodge_charge_at.saturating_sub(g.world.now) as f32;
    let coming = (1.0 - left / sim::DODGE_RECHARGE_MS as f32).clamp(0.0, 0.99);
    Some(std::array::from_fn(|i| match i.cmp(&ready) {
        std::cmp::Ordering::Less => 1.0,
        std::cmp::Ordering::Equal => coming,
        std::cmp::Ordering::Greater => 0.0,
    }))
}

/// The most marks for borrowed Focus or Rage, one for each point.
const DEBT_MARKS: usize = (sim::BLOCK_DEBT_MAX / 100) as usize;

/// Whether the marks beside the crosshair can show. The ability wheel
/// opens in the same place.
fn marks_fit(g: &Game) -> bool {
    in_play(g) && g.defeat.is_none() && !g.ability_wheel.open
}

/// How many marks for borrowed Focus or Rage show. A part of a point counts as
/// a whole one.
pub(crate) fn compute_debt_marks(g: &Game) -> usize {
    if !marks_fit(g) {
        return 0;
    }
    g.world
        .unit(PLAYER)
        .filter(|u| u.alive() && u.resource_debt > 0)
        .map_or(0, |u| ((u.resource_debt + 99) / 100) as usize)
        .min(DEBT_MARKS)
}

/// Where the cover key would take the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CoverMarker {
    /// The cover spot, by its index in the world's list.
    pub point: usize,
    /// The place on the ground, in Bevy metres.
    pub place: Vec3,
    /// The turn that points a mesh facing -Z the way the player will face.
    pub turn: Quat,
    /// How high above the place the label stands, in metres.
    pub label_height: f32,
    /// The cover key does not work yet, because the player took cover less
    /// than a second ago.
    pub cooling: bool,
}

/// The cover marker, or `None` when there is none to show. `last` is the spot
/// it showed last. During the cooldown no spot can be reached, so the client
/// names none, and the marker then stays dimmed on that spot.
pub(crate) fn compute_cover_marker(g: &Game, last: Option<usize>) -> Option<CoverMarker> {
    if !in_play(g) || g.defeat.is_some() {
        return None;
    }
    let me = g.world.unit(PLAYER).filter(|u| u.alive())?;
    let cooling = g.world.now < me.cover_ready_at;
    let point = g.cover_mark.or(last.filter(|_| cooling))?;
    // The player is there already.
    if me.in_cover && me.cover_point == Some(point) {
        return None;
    }
    let spot = g.world.cover_points.get(point)?;
    Some(CoverMarker {
        point,
        place: viewer::to_bevy(sim::cover_place(spot, me.position)),
        turn: Quat::from_rotation_y(-(spot.facing_deg as f32).to_radians()),
        label_height: (spot.height_cm as f32 / 100.0).clamp(0.6, 1.4),
        cooling,
    })
}

/// The cover marker's label, with the cover key's name if it has a key.
pub(crate) fn cover_label(g: &Game) -> String {
    match key_name(g, Action::TakeCover) {
        Some(key) => format!("[{key}] Take cover"),
        None => "Take cover".into(),
    }
}

/// Returns the reticle RGBA color for `allegiance` with `opacity`.
pub(crate) fn reticle_color(allegiance: ReticleAllegiance, opacity: f32) -> Color {
    let a = opacity.clamp(0.1, 1.0);
    match allegiance {
        ReticleAllegiance::Empty => Color::srgba(1.0, 1.0, 1.0, a),
        ReticleAllegiance::Friendly => Color::srgba(0.35, 0.88, 0.72, a),
        ReticleAllegiance::Interactable => Color::srgba(1.0, 0.84, 0.25, a),
        ReticleAllegiance::HostileInRange => Color::srgba(1.0, 0.20, 0.16, a),
        ReticleAllegiance::HostileOutOfRange => Color::srgba(0.58, 0.18, 0.18, a),
    }
}

impl ReticleState {
    /// The crosshair's colour this frame.
    fn color(&self) -> Color {
        if self.head_aim {
            headshot_color(self.opacity)
        } else {
            reticle_color(self.allegiance, self.opacity)
        }
    }
}

/// Evaluates the current frame's [`ReticleState`] from [`Game`].
pub(crate) fn compute_reticle_state(g: &Game) -> ReticleState {
    // The ability wheel opens where the crosshair is.
    let in_view = action_view(g) && !g.rig.cursor_free && !g.ability_wheel.open;

    let opacity = g.menu.gameplay.action_reticle_opacity.clamp(0.1, 1.0);
    let me = g.world.unit(PLAYER);
    // Out of combat there is no crosshair. The stealth eye still shows there,
    // because it tells whether an enemy notices the player.
    let fighting = me.is_some_and(|m| m.in_combat);
    let visible = in_view && (fighting || me.is_some_and(|m| m.stealthed));
    let reach_cm = g.world.ability(g.basic).map_or(400, |d| d.range.max(400)) as f32;

    let mut allegiance = ReticleAllegiance::Empty;
    if let Some(pick) = hovered() {
        match pick {
            Pick::Unit(id) if id != PLAYER => {
                if let Some(u) = g.world.unit(id).filter(|u| u.alive()) {
                    if u.hostile {
                        let dist_cm = me.map_or(f32::MAX, |m| {
                            let dx = (u.position[0] - m.position[0]) as f32;
                            let dy = (u.position[1] - m.position[1]) as f32;
                            let dz = (u.position[2] - m.position[2]) as f32;
                            (dx * dx + dy * dy + dz * dz).sqrt()
                        });
                        allegiance = if dist_cm <= reach_cm {
                            ReticleAllegiance::HostileInRange
                        } else {
                            ReticleAllegiance::HostileOutOfRange
                        };
                    } else {
                        allegiance = ReticleAllegiance::Friendly;
                    }
                }
            }
            Pick::Corpse(_) | Pick::Interactable(_) => {
                allegiance = ReticleAllegiance::Interactable;
            }
            Pick::Npc(i) => {
                let foe = g
                    .npcs
                    .get(i)
                    .is_some_and(|n| crate::combat_input::is_unarmed_foe(g, n));
                allegiance = if foe {
                    ReticleAllegiance::HostileOutOfRange
                } else {
                    ReticleAllegiance::Friendly
                };
            }
            _ => {}
        }
    } else if let Some(tid) = g.soft.current
        && let Some(u) = g.world.unit(tid).filter(|u| u.alive() && u.hostile)
    {
        let dist_cm = me.map_or(f32::MAX, |m| {
            let dx = (u.position[0] - m.position[0]) as f32;
            let dy = (u.position[1] - m.position[1]) as f32;
            let dz = (u.position[2] - m.position[2]) as f32;
            (dx * dx + dy * dy + dz * dz).sqrt()
        });
        allegiance = if dist_cm <= reach_cm {
            ReticleAllegiance::HostileInRange
        } else {
            ReticleAllegiance::HostileOutOfRange
        };
    }

    let soft_targeted = g.soft.current.is_some();
    let locked = g.soft.locked && g.soft.current.is_some();
    let head_aim = g.world.rules.headshots
        && me.is_some_and(|m| m.head_aim.is_some() && m.head_aim == m.target);
    let scale = reticle_scale(
        g.weapon_feel.values().crosshair_scale,
        g.aim_zoom.amount,
        g.reticle_bloom,
    );
    let heavy_charge = g
        .attack_charge
        .charge_progress(g.world.now)
        .filter(|_| fighting);

    let stealth_eye = me.filter(|m| m.stealthed).map(|m| {
        let in_combat = m.in_combat
            || g.world
                .units
                .iter()
                .any(|u| u.hostile && u.alive() && u.target == Some(PLAYER));
        if in_combat {
            StealthEyeState::Detected
        } else if g.action_suspicious_until > g.world.now {
            StealthEyeState::Suspicious
        } else {
            StealthEyeState::Hidden
        }
    });

    ReticleState {
        visible,
        allegiance,
        opacity,
        soft_targeted,
        locked,
        head_aim,
        scale,
        light_pulse: g.action_reticle_pulse.clamp(0.0, 1.0),
        heavy_charge,
        stealth_eye,
    }
}

/// Evaluates the diegetic contextual interact prompt for the entity under the
/// center-screen reticle within 6.0 metres.
pub(crate) fn compute_interact_prompt(g: &Game) -> Option<InteractPromptState> {
    if !action_view(g)
        || g.rig.cursor_free
        || g.ability_wheel.open
        || !g.menu.gameplay.action_interact_prompt
    {
        return None;
    }
    let pick = hovered()?;
    let hover = g.hover?;
    let max_reach = viewer::tune::ActionMode::current().interact_reach.max(4.0);
    let near_reach = viewer::tune::ActionMode::current()
        .interact_near_reach
        .min(max_reach);
    if hover.distance_m > max_reach {
        return None;
    }
    let key = key_name(g, Action::Interact).unwrap_or_else(|| "-".into());

    let (verb, target_name, restricted) = match pick {
        Pick::Npc(i) => {
            let npc = g
                .npcs
                .get(i)
                .filter(|n| !crate::combat_input::is_unarmed_foe(g, n))?;
            let name = npc.screen_name.as_deref().unwrap_or(&npc.name);
            let verb = if crate::combat_input::is_taxi_droid(npc) {
                "Travel"
            } else if npc_opens_vendor(g, npc) {
                "Shop with"
            } else {
                "Talk to"
            };
            (verb, name.to_string(), false)
        }
        Pick::Corpse(id) => {
            let name = g
                .foe_names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("Corpse #{}", id.0));
            ("Loot", name, false)
        }
        Pick::Interactable(i) => {
            let item = g.interactables.get(i)?;
            let verb = match item.kind {
                play::interact::InteractableKind::Door => {
                    if item.closed {
                        "Open"
                    } else {
                        "Close"
                    }
                }
                play::interact::InteractableKind::LootChest => "Loot",
                play::interact::InteractableKind::Taxi => "Use Taxi",
                play::interact::InteractableKind::AreaExit => "Enter",
                _ => "Use",
            };
            let restricted = hover.state == play::interact::CursorState::Restricted;
            (verb, item.name.clone(), restricted)
        }
        Pick::Unit(_) => return None,
    };

    let greyed = restricted || hover.distance_m > near_reach;
    Some(InteractPromptState {
        text: format!("[{key}] {verb} {target_name}"),
        greyed,
    })
}

/// Computes target opacity for minimal Action HUD resource bars: low opacity
/// (`0.18`) when out of combat with Health and Class Resource rested/full, `1.0` otherwise.
pub(crate) fn ooc_fade_target(
    in_combat: bool,
    hp: i64,
    max_hp: i64,
    res: i64,
    max_res: i64,
    res_inverted: bool,
) -> f32 {
    if in_combat {
        return 1.0;
    }
    let hp_full = max_hp <= 0 || hp >= max_hp;
    let res_full = if max_res <= 0 {
        true
    } else if res_inverted {
        res <= 0
    } else {
        res >= max_res
    };
    if hp_full && res_full { 0.18 } else { 1.0 }
}

/// Projects a world bearing (radians, sim yaw convention where 0 is +Y / North
/// and +pi/2 is +X / East) relative to camera `cam_yaw` into normalized compass
/// position `0.0..=1.0` across a `±90°` field of view. Returns `None` if behind.
pub(crate) fn compass_x_fraction(bearing_rad: f32, cam_yaw: f32) -> Option<f32> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let rel = (bearing_rad - cam_yaw + PI).rem_euclid(TAU) - PI;
    if rel.abs() > FRAC_PI_2 {
        return None;
    }
    Some(0.5 + (rel / FRAC_PI_2) * 0.48)
}

// ---------------------------------------------------------------------------
// Marker components for Action Mode UI entities
// ---------------------------------------------------------------------------

#[derive(Component)]
struct ActionReticleRoot;

#[derive(Component)]
struct ReticleDot;

/// A piece of the crosshair that SWTOR's own art draws.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum ReticleArt {
    /// The ring of four arcs.
    Ring,
    /// The rounded square around the ring while a target is locked.
    Lock,
}

/// The game's pictures for the crosshair, from its macrobinoculars view. Each
/// line is a name, a movie and the size of the piece there.
const RETICLE_SPRITES: &str = "\
reticle.ring bwaui_overlay_macrobinoculars 82x80@0
reticle.lock bwaui_overlay_macrobinoculars 52x52@0
";

/// Whether the crosshair's pictures were read. Without them, plain bars and
/// corners draw the crosshair.
#[derive(Resource, Default)]
struct ReticlePictures {
    tried: bool,
    ready: bool,
}

/// Takes the colour out of a picture and keeps its shading and its dark edge,
/// so the crosshair can be tinted in any colour.
fn whiten(rgba: &mut [u8]) {
    let level = |p: &[u8]| p[0].max(p[1]).max(p[2]);
    let peak = rgba
        .chunks_exact(4)
        .filter(|p| p[3] > 0)
        .map(level)
        .max()
        .unwrap_or(0);
    if peak == 0 {
        return;
    }
    for p in rgba.chunks_exact_mut(4) {
        let v = (u32::from(level(p)) * 255 / u32::from(peak)).min(255) as u8;
        p[..3].fill(v);
    }
}

/// The sides of the ring and of the lock's square, in UI pixels.
fn reticle_sides(scale: f32, pulse: f32) -> (f32, f32) {
    let ring = (34.0 * scale + 14.0 * pulse).max(14.0);
    (ring, ring * 1.3)
}

/// Reads the crosshair's pictures once, as soon as the game's files are open.
fn load_reticle_art(
    install: Option<Res<viewer::SharedInstall>>,
    mut pictures: ResMut<ReticlePictures>,
    mut images: ResMut<Assets<Image>>,
    mut parts: Query<(&ReticleArt, &mut ImageNode)>,
) {
    let Some(install) = install.filter(|_| !pictures.tried) else {
        return;
    };
    pictures.tried = true;
    let mut cuts = viewer_hud::uiart::cut_sprites(&install.0, RETICLE_SPRITES);
    if cuts.len() != 2 {
        warn!("crosshair: the game's pictures could not be read");
        return;
    }
    for (name, cut) in &mut cuts {
        whiten(&mut cut.rgba);
        let picture = viewer_hud::uiart::texture(&mut images, cut);
        let wanted = match *name {
            "reticle.ring" => ReticleArt::Ring,
            _ => ReticleArt::Lock,
        };
        for (part, mut node) in &mut parts {
            if *part == wanted {
                node.image = picture.clone();
            }
        }
    }
    pictures.ready = true;
}

/// Places and tints the crosshair's pictures.
fn update_reticle_art(
    game: Res<Game>,
    pictures: Res<ReticlePictures>,
    mut parts: Query<(&ReticleArt, &mut Node, &mut ImageNode, &mut Visibility)>,
) {
    let rs = compute_reticle_state(&game);
    let on = pictures.ready && rs.visible && rs.stealth_eye.is_none();
    let (ring, lock) = reticle_sides(rs.scale, rs.light_pulse);
    for (part, mut node, mut image, mut vis) in &mut parts {
        let (side, shown, color) = match part {
            ReticleArt::Ring => (ring, on, rs.color()),
            ReticleArt::Lock => (
                lock,
                on && rs.locked,
                Color::srgba(1.0, 1.0, 1.0, rs.opacity),
            ),
        };
        let want = if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        vis.set_if_neq(want);
        if !shown {
            continue;
        }
        if node.width != Val::Px(side) {
            node.width = Val::Px(side);
            node.height = Val::Px(side);
            node.left = Val::Px(-side * 0.5);
            node.top = Val::Px(-side * 0.5);
        }
        if image.color != color {
            image.color = color;
        }
    }
}

#[derive(Component)]
struct ReticleTick(u8); // 0=Top, 1=Bottom, 2=Left, 3=Right

#[derive(Component)]
struct ReticleBracket(u8); // 0=TL, 1=TR, 2=BL, 3=BR

#[derive(Component)]
struct ReticleLockDiamond;

/// One of the two crossed bars that show for a moment after a headshot.
#[derive(Component)]
struct ReticleHeadshotMark;

/// The frame of one dodge charge.
#[derive(Component)]
struct DodgeMark;

/// What fills the frame of a dodge charge. The lowest is number 0.
#[derive(Component)]
struct DodgeFill(usize);

/// One borrowed point of Focus or Rage. The lowest mark is number 0.
#[derive(Component)]
struct DebtMark(usize);

/// The words that show for a moment after an enemy broke the player's block.
#[derive(Component)]
struct BlockBrokenMark;

/// The cover marker on the ground.
#[derive(Component)]
struct CoverGround;

#[derive(Component)]
struct CoverLabelRoot;

#[derive(Component)]
struct CoverLabelText;

#[derive(Component)]
struct ReticleChargeRing;

#[derive(Component)]
struct ReticleStealthEye;

#[derive(Component)]
struct ReticleStealthEyeText;

#[derive(Component)]
struct InteractPromptRoot;

#[derive(Component)]
struct InteractPromptText;

#[derive(Component)]
struct MinimalHudRoot;

#[derive(Component)]
struct MinimalHpFill;

#[derive(Component)]
struct MinimalResourceFill;

#[derive(Component)]
struct MinimalBarSideText;

#[derive(Component)]
struct MinimalBarSlotText(usize);

#[derive(Component)]
struct MinimalTargetRoot;

#[derive(Component)]
struct MinimalTargetName;

#[derive(Component)]
struct MinimalTargetHpFill;

#[derive(Component)]
struct MinimalTargetDebuffs;

#[derive(Component)]
struct MinimalTargetCastRoot;

#[derive(Component)]
struct MinimalTargetCastFill;

#[derive(Component)]
struct MinimalTargetCastText;

#[derive(Component)]
struct CompassRoot;

#[derive(Component)]
struct CompassCardinal(usize);

#[derive(Component)]
struct CompassMarker(usize);

const CARDINALS: [(&str, f32); 8] = [
    ("N", 0.0),
    ("NE", std::f32::consts::FRAC_PI_4),
    ("E", std::f32::consts::FRAC_PI_2),
    ("SE", 3.0 * std::f32::consts::FRAC_PI_4),
    ("S", std::f32::consts::PI),
    ("SW", -3.0 * std::f32::consts::FRAC_PI_4),
    ("W", -std::f32::consts::FRAC_PI_2),
    ("NW", -std::f32::consts::FRAC_PI_4),
];

const COMPASS_MARKER_SLOTS: usize = 8;

#[derive(Resource, Default)]
pub(crate) struct ActionHudAnim {
    ooc_alpha: f32,
    /// From 1 to 0 after the player asked for a dodge that was not ready.
    dodge_flash: f32,
    /// From 1 to 0 after the player's headshot.
    headshot: f32,
    /// From 1 to 0 after an enemy broke the player's block.
    block_broken: f32,
    /// The sim time whose events were read. The events of a step stay in the
    /// world for several frames, and each one counts once.
    read_at: Option<swtor_prep::combat::Ms>,
    /// The cover spot the marker showed last.
    cover: Option<usize>,
}

impl ActionHudAnim {
    /// Starts the marks for what happened in the sim's last step.
    fn read_events(&mut self, world: &sim::World) {
        if self.read_at == Some(world.now) {
            return;
        }
        self.read_at = Some(world.now);
        for event in &world.events {
            match event {
                sim::Event::Headshot { by, .. } if *by == PLAYER => self.headshot = 1.0,
                sim::Event::ManeuverNotReady {
                    who,
                    what: sim::Maneuver::Dodge,
                } if *who == PLAYER => self.dodge_flash = 1.0,
                sim::Event::GuardBroken { who, .. } if *who == PLAYER => {
                    self.block_broken = 1.0;
                }
                _ => {}
            }
        }
    }
}

/// How long the headshot mark shows, in seconds.
const HEADSHOT_MARK_SECS: f32 = 0.35;
/// How long the words for a broken block show, in seconds.
const BLOCK_BROKEN_SECS: f32 = 0.9;
/// How far the marks for borrowed points are to the right of the crosshair's
/// middle, and how far they are from each other, in UI pixels.
const DEBT_MARK_LEFT: f32 = 48.0;
const DEBT_MARK_STEP: f32 = 14.0;
/// The side of one of those marks, in UI pixels.
const DEBT_MARK_SIDE: f32 = 8.0;
/// How long the dodge marks stay red, in seconds.
const DODGE_FLASH_SECS: f32 = 0.5;
/// How far the dodge marks are to the left of the crosshair's middle, and how
/// far they are from each other, in UI pixels.
const DODGE_MARK_LEFT: f32 = 56.0;
const DODGE_MARK_STEP: f32 = 18.0;
/// The size of one of those marks, in UI pixels.
const DODGE_MARK_WIDTH: f32 = 8.0;
const DODGE_MARK_HEIGHT: f32 = 14.0;

/// The cover marker's two looks.
#[derive(Resource)]
struct CoverMarkAssets {
    ready: Handle<StandardMaterial>,
    cooling: Handle<StandardMaterial>,
}

/// Reads each simulation step's events, because a slow frame can hold two
/// steps and the world keeps only the last one's events.
pub(crate) fn note_events(game: Res<Game>, mut anim: ResMut<ActionHudAnim>) {
    anim.read_events(&game.world);
}

pub struct ActionHudPlugin;

impl Plugin for ActionHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActionHudAnim>()
            .init_resource::<ReticlePictures>()
            .add_systems(Startup, (setup_action_hud, setup_cover_marker))
            .add_systems(
                Update,
                (
                    load_reticle_art,
                    update_reticle_and_prompt,
                    update_reticle_art,
                    update_minimal_hud,
                    update_compass,
                    update_event_marks,
                    update_block_marks.after(update_event_marks),
                    update_dodge_marks.after(update_event_marks),
                    update_cover_marker,
                )
                    .in_set(viewer::Stage::Hud)
                    .after(crate::hud_bridge::hud),
            );
    }
}

fn setup_action_hud(mut commands: Commands) {
    // 1. Layered Dynamic Reticle centered on viewport.
    commands
        .spawn((
            ActionReticleRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                ..default()
            },
            GlobalZIndex(20),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            // The game's own ring and lock square
            for part in [ReticleArt::Ring, ReticleArt::Lock] {
                root.spawn((
                    part,
                    Node {
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                    ImageNode::default(),
                    Visibility::Hidden,
                ));
            }
            // Center dot
            root.spawn((
                ReticleDot,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-2.0),
                    top: Val::Px(-2.0),
                    width: Val::Px(4.0),
                    height: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(Color::WHITE),
            ));
            // 4 directional ticks (Top, Bottom, Left, Right)
            for idx in 0..4u8 {
                let (w, h) = if idx < 2 { (2.0, 7.0) } else { (7.0, 2.0) };
                root.spawn((
                    ReticleTick(idx),
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(w),
                        height: Val::Px(h),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                ));
            }
            // 4 corner brackets for the soft target and the locked target
            for idx in 0..4u8 {
                let border = match idx {
                    0 => UiRect {
                        left: Val::Px(2.0),
                        top: Val::Px(2.0),
                        ..default()
                    },
                    1 => UiRect {
                        right: Val::Px(2.0),
                        top: Val::Px(2.0),
                        ..default()
                    },
                    2 => UiRect {
                        left: Val::Px(2.0),
                        bottom: Val::Px(2.0),
                        ..default()
                    },
                    _ => UiRect {
                        right: Val::Px(2.0),
                        bottom: Val::Px(2.0),
                        ..default()
                    },
                };
                root.spawn((
                    ReticleBracket(idx),
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(7.0),
                        height: Val::Px(7.0),
                        border,
                        ..default()
                    },
                    BorderColor::all(Color::WHITE),
                    Visibility::Hidden,
                ));
            }
            // Two bars that cross in the middle after a headshot
            for turn in [45.0, -45.0] {
                root.spawn((
                    ReticleHeadshotMark,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(-11.0),
                        top: Val::Px(-1.0),
                        width: Val::Px(22.0),
                        height: Val::Px(2.0),
                        ..default()
                    },
                    UiTransform::from_rotation(Rot2::degrees(turn)),
                    BackgroundColor(headshot_color(1.0)),
                    Visibility::Hidden,
                ));
            }
            // The locked target's crisp white diamond accent
            root.spawn((
                ReticleLockDiamond,
                Text::new("<>"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-8.0),
                    top: Val::Px(-26.0),
                    ..default()
                },
                Visibility::Hidden,
            ));
            // Heavy-charge converging ring
            root.spawn((
                ReticleChargeRing,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-24.0),
                    top: Val::Px(-24.0),
                    width: Val::Px(48.0),
                    height: Val::Px(48.0),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BorderColor::all(Color::srgba(1.0, 0.85, 0.25, 0.9)),
                Visibility::Hidden,
            ));
            // Stealth detection eye container
            root.spawn((
                ReticleStealthEye,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-22.0),
                    top: Val::Px(-10.0),
                    width: Val::Px(44.0),
                    height: Val::Px(20.0),
                    border: UiRect::all(Val::Px(1.5)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(Color::srgba(0.85, 0.9, 1.0, 0.85)),
                BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.55)),
                Visibility::Hidden,
            ))
            .with_children(|eye| {
                eye.spawn((
                    ReticleStealthEyeText,
                    Text::new("---"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ));
            });
        });

    // The block marks have a root of their own, because the crosshair hides
    // out of combat and without the action camera. Violet diamonds to the
    // right of the crosshair stand for borrowed points. The words for a broken
    // block are above it, and the interact prompt is below it.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                ..default()
            },
            GlobalZIndex(20),
            bevy::ui::FocusPolicy::Pass,
        ))
        .with_children(|root| {
            for i in 0..DEBT_MARKS {
                let up = (i as f32 - (DEBT_MARKS as f32 - 1.0) * 0.5) * DEBT_MARK_STEP;
                root.spawn((
                    DebtMark(i),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(DEBT_MARK_LEFT),
                        top: Val::Px(-up - DEBT_MARK_SIDE * 0.5),
                        width: Val::Px(DEBT_MARK_SIDE),
                        height: Val::Px(DEBT_MARK_SIDE),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    UiTransform::from_rotation(Rot2::degrees(45.0)),
                    BackgroundColor(Color::srgba(0.66, 0.36, 1.0, 0.95)),
                    BorderColor::all(Color::srgba(0.93, 0.86, 1.0, 0.95)),
                    Visibility::Hidden,
                ));
            }
            for i in 0..DODGE_MARKS {
                let up = (i as f32 - (DODGE_MARKS as f32 - 1.0) * 0.5) * DODGE_MARK_STEP;
                root.spawn((
                    DodgeMark,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(-DODGE_MARK_LEFT),
                        top: Val::Px(-up - DODGE_MARK_HEIGHT * 0.5),
                        width: Val::Px(DODGE_MARK_WIDTH),
                        height: Val::Px(DODGE_MARK_HEIGHT),
                        border: UiRect::all(Val::Px(1.0)),
                        // The fill rises from the bottom.
                        align_items: AlignItems::End,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.55)),
                    BorderColor::all(Color::NONE),
                    Visibility::Hidden,
                ))
                .with_children(|mark| {
                    mark.spawn((
                        DodgeFill(i),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(0.0),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                    ));
                });
            }
            root.spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(-80.0),
                top: Val::Px(-68.0),
                width: Val::Px(160.0),
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_children(|line| {
                line.spawn((
                    BlockBrokenMark,
                    Text::new("Block broken"),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(block_broken_color(1.0)),
                    Visibility::Hidden,
                ));
            });
        });

    // 2. Diegetic contextual interact prompt below the reticle.
    commands
        .spawn((
            InteractPromptRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                margin: UiRect {
                    left: Val::Px(-120.0),
                    top: Val::Px(28.0),
                    ..default()
                },
                width: Val::Px(240.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.10, 0.78)),
            BorderColor::all(Color::srgba(0.95, 0.82, 0.35, 0.65)),
            GlobalZIndex(21),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                InteractPromptText,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::srgb(0.98, 0.94, 0.80)),
            ));
        });

    // 3. Minimal ESO-style bottom-center resource bars + 5+1 Action Bar.
    commands
        .spawn((
            MinimalHudRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(24.0),
                margin: UiRect {
                    left: Val::Px(-220.0),
                    ..default()
                },
                width: Val::Px(440.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                align_items: AlignItems::Center,
                ..default()
            },
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            // Two sleek horizontal bars above the 5+1 bar: Health and Class Resource.
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|row| {
                // Health (left)
                row.spawn((
                    Node {
                        width: Val::Percent(52.0),
                        height: Val::Px(12.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.04, 0.04, 0.85)),
                    BorderColor::all(Color::srgba(0.90, 0.25, 0.22, 0.7)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        MinimalHpFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.84, 0.18, 0.16, 0.95)),
                    ));
                });
                // Class Resource (right)
                row.spawn((
                    Node {
                        width: Val::Percent(48.0),
                        height: Val::Px(10.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.06, 0.10, 0.80)),
                    BorderColor::all(Color::srgba(0.35, 0.55, 0.95, 0.6)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        MinimalResourceFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.22, 0.52, 0.95, 0.92)),
                    ));
                });
            });

            // Compact Dual 5+1 Action Bar row.
            root.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(5.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|bar_row| {
                bar_row.spawn((
                    MinimalBarSideText,
                    Text::new("[F]"),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.95, 0.82, 0.35)),
                ));
                for slot in 0..play::bar::SLOTS_PER_BAR {
                    bar_row
                        .spawn((
                            Node {
                                width: Val::Px(62.0),
                                height: Val::Px(34.0),
                                border: UiRect::all(Val::Px(1.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                padding: UiRect::all(Val::Px(2.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.05, 0.07, 0.11, 0.82)),
                            BorderColor::all(if slot == 5 {
                                Color::srgba(0.95, 0.78, 0.25, 0.85)
                            } else {
                                Color::srgba(0.55, 0.65, 0.78, 0.55)
                            }),
                        ))
                        .with_children(|cell| {
                            cell.spawn((
                                MinimalBarSlotText(slot),
                                Text::new(""),
                                TextFont {
                                    font_size: FontSize::Px(10.0),
                                    ..default()
                                },
                                TextColor(Color::WHITE),
                            ));
                        });
                }
            });
        });

    // 4. Top-center Compass Bar.
    commands
        .spawn((
            CompassRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Px(10.0),
                margin: UiRect {
                    left: Val::Px(-210.0),
                    ..default()
                },
                width: Val::Px(420.0),
                height: Val::Px(22.0),
                border: UiRect::bottom(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.62)),
            BorderColor::all(Color::srgba(0.75, 0.80, 0.90, 0.45)),
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|compass| {
            for (idx, (label, _)) in CARDINALS.iter().enumerate() {
                compass.spawn((
                    CompassCardinal(idx),
                    Text::new(*label),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.88, 0.90, 0.95)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(3.0),
                        left: Val::Percent(50.0),
                        ..default()
                    },
                    Visibility::Hidden,
                ));
            }
            for idx in 0..COMPASS_MARKER_SLOTS {
                compass.spawn((
                    CompassMarker(idx),
                    Text::new("*"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(1.0, 0.85, 0.25)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(2.0),
                        left: Val::Percent(50.0),
                        ..default()
                    },
                    Visibility::Hidden,
                ));
            }
        });

    // 5. Top-center Target Bar (underneath Compass).
    commands
        .spawn((
            MinimalTargetRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Px(38.0),
                margin: UiRect {
                    left: Val::Px(-170.0),
                    ..default()
                },
                width: Val::Px(340.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                align_items: AlignItems::Center,
                ..default()
            },
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                MinimalTargetName,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(11.0),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.08, 0.04, 0.04, 0.82)),
                BorderColor::all(Color::srgba(0.95, 0.25, 0.22, 0.7)),
            ))
            .with_children(|bar| {
                bar.spawn((
                    MinimalTargetHpFill,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.86, 0.20, 0.16, 0.94)),
                ));
            });
            root.spawn((
                MinimalTargetDebuffs,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.85, 0.25)),
            ));
            root.spawn((
                MinimalTargetCastRoot,
                Node {
                    width: Val::Percent(82.0),
                    height: Val::Px(14.0),
                    border: UiRect::all(Val::Px(1.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.06, 0.05, 0.08, 0.85)),
                BorderColor::all(Color::srgba(1.0, 0.65, 0.15, 0.8)),
                Visibility::Hidden,
            ))
            .with_children(|cast| {
                cast.spawn((
                    MinimalTargetCastFill,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 0.55, 0.10, 0.78)),
                ));
                cast.spawn((
                    MinimalTargetCastText,
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(10.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ));
            });
        });

    // 6. The cover marker's label, in the interact prompt's look.
    commands
        .spawn((
            CoverLabelRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(COVER_LABEL_WIDTH),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.10, 0.78)),
            BorderColor::all(Color::srgba(0.95, 0.82, 0.35, 0.65)),
            GlobalZIndex(17),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                CoverLabelText,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::srgb(0.98, 0.94, 0.80)),
            ));
        });
}

/// The cover label's width in UI pixels. It is centred on the marker.
const COVER_LABEL_WIDTH: f32 = 150.0;

/// The cover marker's shape on the ground, in metres. A bar stands for the
/// edge of the cover, and an arrow behind it points the way the player will
/// face, which is -Z here.
fn cover_marker_mesh() -> Mesh {
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};
    let corners: [[f32; 2]; 10] = [
        // The bar.
        [-0.45, -0.42],
        [0.45, -0.42],
        [0.45, -0.34],
        [-0.45, -0.34],
        // The arrow: its tip, its two ends, and the same three further back.
        [0.0, -0.24],
        [-0.26, 0.04],
        [0.26, 0.04],
        [0.0, -0.10],
        [-0.26, 0.18],
        [0.26, 0.18],
    ];
    let positions: Vec<[f32; 3]> = corners.iter().map(|[x, z]| [*x, 0.0, *z]).collect();
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    let uvs = vec![[0.5, 0.5]; positions.len()];
    let indices: Vec<u32> = vec![
        0, 2, 1, 0, 3, 2, // the bar
        4, 5, 8, 4, 8, 7, // the arrow's left side
        4, 7, 9, 4, 9, 6, // the arrow's right side
    ];
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn setup_cover_marker(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut look = |alpha: f32| {
        materials.add(StandardMaterial {
            base_color: Color::srgba(0.95, 0.82, 0.35, alpha),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            depth_bias: 40.0,
            ..default()
        })
    };
    let assets = CoverMarkAssets {
        ready: look(0.85),
        cooling: look(0.28),
    };
    commands.spawn((
        CoverGround,
        Mesh3d(meshes.add(cover_marker_mesh())),
        MeshMaterial3d(assets.ready.clone()),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    commands.insert_resource(assets);
}

/// The headshot mark, and the time that every short mark has left.
fn update_event_marks(
    game: Res<Game>,
    time: Res<Time>,
    mut anim: ResMut<ActionHudAnim>,
    mut marks: Query<(&mut BackgroundColor, &mut Visibility), With<ReticleHeadshotMark>>,
) {
    let dt = time.delta_secs();
    anim.headshot = (anim.headshot - dt / HEADSHOT_MARK_SECS).max(0.0);
    anim.dodge_flash = (anim.dodge_flash - dt / DODGE_FLASH_SECS).max(0.0);
    anim.block_broken = (anim.block_broken - dt / BLOCK_BROKEN_SECS).max(0.0);
    anim.read_events(&game.world);

    // The marks are inside the crosshair and hide with it.
    for (mut color, mut vis) in &mut marks {
        color.0 = headshot_color(anim.headshot);
        *vis = if anim.headshot > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

/// The marks for the dodge charges.
fn update_dodge_marks(
    game: Res<Game>,
    anim: Res<ActionHudAnim>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut marks: Query<(&mut BorderColor, &mut Visibility), With<DodgeMark>>,
    mut fills: Query<(&DodgeFill, &mut Node, &mut BackgroundColor)>,
) {
    let filled = compute_dodge_marks(&game).filter(|_| loading.is_empty());
    let mix = |calm: f32, red: f32| calm + (red - calm) * anim.dodge_flash;
    for (mut border, mut vis) in &mut marks {
        vis.set_if_neq(if filled.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        // The frames turn red after a dodge that was not ready.
        *border = BorderColor::all(Color::srgba(
            mix(0.80, 1.0),
            mix(0.92, 0.22),
            mix(1.0, 0.16),
            0.95,
        ));
    }
    let Some(filled) = filled else { return };
    for (fill, mut node, mut color) in &mut fills {
        let share = filled[fill.0];
        node.height = Val::Percent(share * 100.0);
        // A charge that is still coming back is dimmer than a ready one.
        let alpha = if share < 1.0 { 0.45 } else { 0.95 };
        color.0 = Color::srgba(0.62, 0.86, 1.0, alpha);
    }
}

/// The marks for borrowed Focus or Rage, and the words for a broken block.
fn update_block_marks(
    game: Res<Game>,
    anim: Res<ActionHudAnim>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut debts: Query<(&DebtMark, &mut Visibility)>,
    mut broken: Query<
        (&mut TextColor, &mut Visibility),
        (With<BlockBrokenMark>, Without<DebtMark>),
    >,
) {
    let shown = |on: bool| {
        if on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    };
    let ready = loading.is_empty();
    let owed = if ready { compute_debt_marks(&game) } else { 0 };
    for (mark, mut vis) in &mut debts {
        vis.set_if_neq(shown(mark.0 < owed));
    }
    let on = ready && anim.block_broken > 0.0 && marks_fit(&game);
    for (mut color, mut vis) in &mut broken {
        vis.set_if_neq(shown(on));
        if on {
            // The words stay clear for the first half and then fade.
            color.0 = block_broken_color((anim.block_broken * 2.0).min(1.0));
        }
    }
}

/// The marker on the ground and its label at the cover the player would take.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_cover_marker(
    game: Res<Game>,
    ui_scale: Res<UiScale>,
    assets: Res<CoverMarkAssets>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut anim: ResMut<ActionHudAnim>,
    cameras: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    mut ground: Query<
        (
            &mut Transform,
            &mut MeshMaterial3d<StandardMaterial>,
            &mut Visibility,
        ),
        (With<CoverGround>, Without<CoverLabelRoot>),
    >,
    mut label: Query<(&mut Node, &mut Visibility), With<CoverLabelRoot>>,
    mut text: Query<(&mut Text, &mut TextColor), With<CoverLabelText>>,
) {
    let g = &*game;
    let marker = compute_cover_marker(g, anim.cover).filter(|_| loading.is_empty());
    // The spot stays known while the player stands in the cover, so that the
    // cooldown shows on it if they leave at once.
    if marker.is_some() || g.cover_mark.is_some() {
        anim.cover = marker.map(|m| m.point).or(g.cover_mark);
    } else if g
        .world
        .unit(PLAYER)
        .is_none_or(|me| g.world.now >= me.cover_ready_at)
    {
        anim.cover = None;
    }
    if let Ok((mut at, mut material, mut vis)) = ground.single_mut() {
        if let Some(m) = marker {
            // A little above the ground, so the floor does not cut it.
            *at = Transform::from_translation(m.place + Vec3::Y * 0.04).with_rotation(m.turn);
            let look = if m.cooling {
                &assets.cooling
            } else {
                &assets.ready
            };
            if material.0 != *look {
                material.0 = look.clone();
            }
            *vis = Visibility::Visible;
        } else {
            *vis = Visibility::Hidden;
        }
    }
    let Ok((mut node, mut vis)) = label.single_mut() else {
        return;
    };
    let spot = marker.filter(|_| !g.ability_wheel.open).and_then(|m| {
        let (camera, at) = cameras.single().ok()?;
        let top = m.place + Vec3::Y * m.label_height;
        let on_screen = camera.world_to_viewport(at, top).ok()?;
        Some((m, on_screen / ui_scale.0.max(0.01)))
    });
    let Some((m, spot)) = spot else {
        *vis = Visibility::Hidden;
        return;
    };
    node.left = Val::Px(spot.x - COVER_LABEL_WIDTH * 0.5);
    node.top = Val::Px(spot.y - 12.0);
    *vis = Visibility::Visible;
    if let Ok((mut text, mut color)) = text.single_mut() {
        let words = cover_label(g);
        if text.0 != words {
            text.0 = words;
        }
        color.0 = if m.cooling {
            Color::srgb(0.62, 0.62, 0.66)
        } else {
            Color::srgb(0.98, 0.94, 0.80)
        };
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_reticle_and_prompt(
    (game, pictures): (Res<Game>, Res<ReticlePictures>),
    loading: Query<(), With<crate::LoadingScreen>>,
    mut vis_set: ParamSet<(
        Query<&mut Visibility, With<ActionReticleRoot>>,
        Query<&mut Visibility, With<InteractPromptRoot>>,
        Query<(&mut Node, &mut BackgroundColor, &mut Visibility), With<ReticleDot>>,
        Query<(
            &ReticleTick,
            &mut Node,
            &mut BackgroundColor,
            &mut Visibility,
        )>,
        Query<(
            &ReticleBracket,
            &mut Node,
            &mut BorderColor,
            &mut Visibility,
        )>,
        Query<(&mut Node, &mut Visibility), With<ReticleLockDiamond>>,
        Query<(&mut Node, &mut BorderColor, &mut Visibility), With<ReticleChargeRing>>,
        Query<(&mut Node, &mut BorderColor, &mut Visibility), With<ReticleStealthEye>>,
    )>,
    mut stealth_text: Query<(&mut Text, &mut TextColor), With<ReticleStealthEyeText>>,
    mut prompt_text: Query<
        (&mut Text, &mut TextColor),
        (With<InteractPromptText>, Without<ReticleStealthEyeText>),
    >,
) {
    let g = &*game;
    let is_loading = !loading.is_empty();

    // 1. Reticle
    let mut rs = compute_reticle_state(g);
    if is_loading {
        rs.visible = false;
    }
    if let Ok(mut vis) = vis_set.p0().single_mut() {
        let want = if rs.visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
    if rs.visible {
        let col = rs.color();
        // The game's pictures take the place of the bars and the corners.
        let art = pictures.ready;
        let stealthed = rs.stealth_eye.is_some();
        if let Ok((mut node, mut bg, mut vis)) = vis_set.p2().single_mut() {
            // The dot grows while the crosshair is on the target's head.
            let size = if rs.head_aim { 7.0 } else { 4.0 };
            node.width = Val::Px(size);
            node.height = Val::Px(size);
            node.left = Val::Px(-size * 0.5);
            node.top = Val::Px(-size * 0.5);
            bg.0 = col;
            *vis = if stealthed {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
        }
        let spread = 6.0 * rs.scale + rs.light_pulse * 7.0;
        let tick_len = (7.0 * rs.scale).clamp(4.0, 10.0);
        for (tick, mut node, mut bg, mut vis) in &mut vis_set.p3() {
            bg.0 = col;
            *vis = if stealthed || art {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            if tick.0 < 2 {
                node.height = Val::Px(tick_len);
            } else {
                node.width = Val::Px(tick_len);
            }
            match tick.0 {
                0 => {
                    node.left = Val::Px(-1.0);
                    node.top = Val::Px(-spread - tick_len);
                }
                1 => {
                    node.left = Val::Px(-1.0);
                    node.top = Val::Px(spread);
                }
                2 => {
                    node.left = Val::Px(-spread - tick_len);
                    node.top = Val::Px(-1.0);
                }
                _ => {
                    node.left = Val::Px(spread);
                    node.top = Val::Px(-1.0);
                }
            }
        }
        // The brackets stay outside the ticks.
        let b_off = (if rs.locked { 11.0 } else { 15.0 } * rs.scale).max(8.0);
        let b_col = if rs.locked {
            Color::srgba(1.0, 1.0, 1.0, rs.opacity)
        } else {
            col
        };
        for (br, mut node, mut border, mut vis) in &mut vis_set.p4() {
            *border = BorderColor::all(b_col);
            *vis = if rs.soft_targeted && !stealthed && !art {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            match br.0 {
                0 => {
                    node.left = Val::Px(-b_off - 7.0);
                    node.top = Val::Px(-b_off - 7.0);
                }
                1 => {
                    node.left = Val::Px(b_off);
                    node.top = Val::Px(-b_off - 7.0);
                }
                2 => {
                    node.left = Val::Px(-b_off - 7.0);
                    node.top = Val::Px(b_off);
                }
                _ => {
                    node.left = Val::Px(b_off);
                    node.top = Val::Px(b_off);
                }
            }
        }
        if let Ok((mut node, mut vis)) = vis_set.p5().single_mut() {
            node.top = Val::Px(-b_off - 15.0);
            *vis = if rs.locked && !stealthed && !art {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
        if let Ok((mut node, mut border, mut vis)) = vis_set.p6().single_mut() {
            if let Some(p) = rs.heavy_charge {
                let size = 56.0 - 42.0 * p.clamp(0.0, 1.0);
                let half = size * 0.5;
                node.width = Val::Px(size);
                node.height = Val::Px(size);
                node.left = Val::Px(-half);
                node.top = Val::Px(-half);
                *border = BorderColor::all(if p >= 0.99 {
                    Color::srgba(1.0, 0.95, 0.35, rs.opacity)
                } else {
                    Color::srgba(1.0, 0.72, 0.20, rs.opacity * 0.9)
                });
                *vis = Visibility::Inherited;
            } else {
                *vis = Visibility::Hidden;
            }
        }
        if let Ok((mut node, mut border, mut vis)) = vis_set.p7().single_mut() {
            if let Some(eye) = rs.stealth_eye {
                let (h, col, glyph) = match eye {
                    StealthEyeState::Hidden => {
                        (8.0, Color::srgba(0.80, 0.88, 1.0, rs.opacity), "---")
                    }
                    StealthEyeState::Suspicious => {
                        (16.0, Color::srgba(1.0, 0.78, 0.22, rs.opacity), "< o >")
                    }
                    StealthEyeState::Detected => {
                        (22.0, Color::srgba(1.0, 0.22, 0.18, rs.opacity), "< (O) >")
                    }
                };
                node.height = Val::Px(h);
                node.top = Val::Px(-h * 0.5);
                *border = BorderColor::all(col);
                *vis = Visibility::Inherited;
                if let Ok((mut txt, mut tc)) = stealth_text.single_mut() {
                    txt.0 = glyph.into();
                    tc.0 = col;
                }
            } else {
                *vis = Visibility::Hidden;
            }
        }
    }

    // 2. Diegetic contextual interact prompt
    let prompt = if is_loading {
        None
    } else {
        compute_interact_prompt(g)
    };
    if let Ok(mut vis) = vis_set.p1().single_mut() {
        let want = if prompt.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
    if let Some(prompt) = prompt
        && let Ok((mut txt, mut col)) = prompt_text.single_mut()
    {
        if txt.0 != prompt.text {
            txt.0 = prompt.text;
        }
        col.0 = if prompt.greyed {
            Color::srgb(0.62, 0.62, 0.66)
        } else {
            Color::srgb(0.98, 0.94, 0.80)
        };
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_minimal_hud(
    game: Res<Game>,
    time: Res<Time>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut anim: ResMut<ActionHudAnim>,
    mut roots: ParamSet<(
        Query<&mut Visibility, With<MinimalHudRoot>>,
        Query<&mut Visibility, With<MinimalTargetRoot>>,
        Query<&mut Visibility, With<MinimalTargetCastRoot>>,
    )>,
    mut fills: ParamSet<(
        Query<(&mut Node, &mut BackgroundColor), With<MinimalHpFill>>,
        Query<(&mut Node, &mut BackgroundColor), With<MinimalResourceFill>>,
        Query<&mut Node, With<MinimalTargetHpFill>>,
        Query<(&mut Node, &mut BackgroundColor), With<MinimalTargetCastFill>>,
    )>,
    mut texts: ParamSet<(
        Query<&mut Text, With<MinimalBarSideText>>,
        Query<(&MinimalBarSlotText, &mut Text)>,
        Query<&mut Text, With<MinimalTargetName>>,
        Query<&mut Text, With<MinimalTargetDebuffs>>,
        Query<&mut Text, With<MinimalTargetCastText>>,
    )>,
) {
    let g = &*game;
    let show_minimal = action_view(g) && loading.is_empty() && g.menu.gameplay.action_minimal_hud;

    if let Ok(mut vis) = roots.p0().single_mut() {
        *vis = if show_minimal {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    if show_minimal && let Some(me) = g.world.unit(PLAYER) {
        let target_alpha = ooc_fade_target(
            me.in_combat,
            me.hp,
            me.max_hp,
            me.resource.current,
            me.resource.max,
            me.resource.inverted,
        );
        if target_alpha >= 0.99 {
            anim.ooc_alpha = 1.0;
        } else {
            let k = (time.delta_secs() * 3.0).clamp(0.0, 1.0);
            anim.ooc_alpha += (target_alpha - anim.ooc_alpha) * k;
        }
        let a = anim.ooc_alpha.clamp(0.15, 1.0);
        let hp_pct = if me.max_hp > 0 {
            ((me.hp as f32 / me.max_hp as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let res_pct = if me.resource.max > 0 {
            ((me.resource.current as f32 / me.resource.max as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if let Ok((mut node, mut bg)) = fills.p0().single_mut() {
            node.width = Val::Percent(hp_pct);
            bg.0 = Color::srgba(0.84, 0.18, 0.16, 0.95 * a);
        }
        if let Ok((mut node, mut bg)) = fills.p1().single_mut() {
            node.width = Val::Percent(res_pct);
            bg.0 = Color::srgba(0.22, 0.52, 0.95, 0.92 * a);
        }
        if let Ok(mut side) = texts.p0().single_mut() {
            side.0 = match g.action_bars.active {
                play::bar::BarSide::Front => "[F]".into(),
                play::bar::BarSide::Back => "[B]".into(),
            };
        }
        let active_slots = g.action_bars.active_slots();
        for (slot_tag, mut txt) in &mut texts.p1() {
            let i = slot_tag.0;
            let key_lbl = if i == 5 {
                "R".to_string()
            } else {
                (i + 1).to_string()
            };
            let label = match active_slots.get(i).copied().unwrap_or_default() {
                play::bar::BarSlot::Ability(id) => {
                    let name = short_name(&crate::armory::name_of(id));
                    let short: String = name.chars().take(7).collect();
                    format!("{key_lbl}:{short}")
                }
                play::bar::BarSlot::Umbrella(role) => format!("{key_lbl}:{role:?}"),
                play::bar::BarSlot::Empty => format!("{key_lbl}:-"),
            };
            if txt.0 != label {
                txt.0 = label;
            }
        }
    }

    // Top-center Target Bar (when minimal Action HUD is active)
    let target_unit = shown_target(g);
    let show_target = show_minimal && target_unit.is_some();
    if let Ok(mut vis) = roots.p1().single_mut() {
        *vis = if show_target {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if show_target && let Some(tu) = target_unit {
        let name = unit_name(tu, &g.foe_names);
        let rank = npc_class_label(tu, g.foe_toughness.get(&tu.id).copied());
        let lock_tag = if g.soft.locked && g.soft.current == Some(tu.id) {
            " [LOCKED]"
        } else {
            ""
        };
        let header = if rank.is_empty() {
            format!("{name}{lock_tag}")
        } else {
            format!("{name} ({rank}){lock_tag}")
        };
        if let Ok(mut txt) = texts.p2().single_mut()
            && txt.0 != header
        {
            txt.0 = header;
        }
        let hp_pct = if tu.max_hp > 0 {
            ((tu.hp as f32 / tu.max_hp as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if let Ok(mut node) = fills.p2().single_mut() {
            node.width = Val::Percent(hp_pct);
        }
        let mut debuffs = Vec::new();
        if g.world.rules.off_balance && tu.off_balance_until > g.world.now {
            let secs = tu.off_balance_until.saturating_sub(g.world.now) as f32 / 1000.0;
            debuffs.push(format!("[OFF-BALANCE {secs:.1}s]"));
        }
        if tu.staggered_until > g.world.now {
            debuffs.push("[STAGGERED]".into());
        }
        if tu.knocked_down_until > g.world.now {
            debuffs.push("[KNOCKED DOWN]".into());
        }
        if tu.stunned_until > g.world.now {
            debuffs.push("[STUNNED]".into());
        }
        let debuff_line = debuffs.join("  ");
        if let Ok(mut txt) = texts.p3().single_mut()
            && txt.0 != debuff_line
        {
            txt.0 = debuff_line;
        }
        if let Ok(mut cvis) = roots.p2().single_mut() {
            if let Some(act) = tu.caster.activating
                && let Some(def) = g.world.abilities.get(act.ability as usize)
            {
                *cvis = Visibility::Visible;
                let total = act.ends.saturating_sub(act.started).max(1);
                let elapsed = g.world.now.saturating_sub(act.started).min(total);
                let pct = (elapsed as f32 / total as f32) * 100.0;
                if let Ok((mut node, mut bg)) = fills.p3().single_mut() {
                    node.width = Val::Percent(pct);
                    bg.0 = if def.interruptible {
                        Color::srgba(1.0, 0.28, 0.16, 0.85)
                    } else if def.defence == sim::Defence::Staggers {
                        Color::srgba(1.0, 0.82, 0.15, 0.85)
                    } else {
                        Color::srgba(0.85, 0.25, 0.65, 0.80)
                    };
                }
                if let Ok(mut txt) = texts.p4().single_mut() {
                    txt.0 = short_name(&crate::armory::name_of(def.id));
                }
            } else {
                *cvis = Visibility::Hidden;
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn update_compass(
    game: Res<Game>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut compass_root: Query<
        &mut Visibility,
        (
            With<CompassRoot>,
            Without<CompassCardinal>,
            Without<CompassMarker>,
        ),
    >,
    mut cardinals: Query<
        (&CompassCardinal, &mut Node, &mut Visibility),
        (Without<CompassRoot>, Without<CompassMarker>),
    >,
    mut markers: Query<
        (
            &CompassMarker,
            &mut Node,
            &mut Text,
            &mut TextColor,
            &mut Visibility,
        ),
        (Without<CompassRoot>, Without<CompassCardinal>),
    >,
) {
    let g = &*game;
    let show_compass = action_view(g) && loading.is_empty() && g.menu.gameplay.action_top_compass;
    if let Ok(mut vis) = compass_root.single_mut() {
        *vis = if show_compass {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if !show_compass {
        return;
    }
    let cam_yaw = g.rig.yaw;
    for (c, mut node, mut vis) in &mut cardinals {
        let (_, bearing) = CARDINALS[c.0];
        if let Some(frac) = compass_x_fraction(bearing, cam_yaw) {
            node.left = Val::Percent(frac * 100.0);
            *vis = Visibility::Visible;
        } else {
            *vis = Visibility::Hidden;
        }
    }
    let me_pos = g.world.unit(PLAYER).map_or([0, 0, 0], |u| u.position);
    let mut pts: Vec<(f32, &'static str, Color)> = Vec::new();
    let posts = crate::combat_input::fought_posts(g);
    for npc in g.npcs.iter().filter(|n| {
        !n.phased_out
            && !crate::combat_input::is_fought(&posts, n)
            && !crate::combat_input::is_unarmed_foe(g, n)
    }) {
        let dx = (npc.position[0] - me_pos[0]) as f32;
        let dy = (npc.position[1] - me_pos[1]) as f32;
        let dist_m = (dx * dx + dy * dy).sqrt() / 100.0;
        if dist_m > 80.0 || dist_m < 0.5 {
            continue;
        }
        let bearing = dx.atan2(dy);
        if let Some(frac) = compass_x_fraction(bearing, cam_yaw) {
            let (glyph, col) = if crate::combat_input::is_taxi_droid(npc) {
                ("T", Color::srgb(0.35, 0.85, 1.0))
            } else if !npc.vendor_packages.is_empty() {
                ("$", Color::srgb(1.0, 0.85, 0.25))
            } else {
                ("!", Color::srgb(0.95, 0.92, 0.45))
            };
            pts.push((frac, glyph, col));
        }
        if pts.len() >= COMPASS_MARKER_SLOTS {
            break;
        }
    }
    let target_unit = shown_target(g);
    if pts.len() < COMPASS_MARKER_SLOTS
        && let Some(tu) = target_unit
    {
        let dx = (tu.position[0] - me_pos[0]) as f32;
        let dy = (tu.position[1] - me_pos[1]) as f32;
        if let Some(frac) = compass_x_fraction(dx.atan2(dy), cam_yaw) {
            pts.push((frac, "X", Color::srgb(1.0, 0.25, 0.20)));
        }
    }
    for (m, mut node, mut txt, mut col, mut vis) in &mut markers {
        if let Some(&(frac, glyph, color)) = pts.get(m.0) {
            node.left = Val::Percent(frac * 100.0);
            txt.0 = glyph.into();
            col.0 = color;
            *vis = Visibility::Visible;
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reticle_hides_when_cursor_free_or_classic_mode() {
        let mut g = crate::config::new_game(false);
        g.style = CombatStyle::Classic;
        g.rig.mode = Mode::Classic;
        assert!(!compute_reticle_state(&g).visible);

        // The crosshair belongs to the style and needs none of its rules.
        g.style = CombatStyle::Action;
        g.world.set_rules(sim::Rules::default());
        g.rig.mode = Mode::Action;
        g.rig.cursor_free = false;
        g.world
            .units
            .iter_mut()
            .find(|u| u.id == PLAYER)
            .unwrap()
            .in_combat = true;
        assert!(compute_reticle_state(&g).visible);

        // Freeing the cursor (AltLeft / FreeCursor) must immediately hide the reticle.
        g.rig.cursor_free = true;
        assert!(!compute_reticle_state(&g).visible);

        g.rig.cursor_free = false;
        g.ability_wheel.open();
        assert!(!compute_reticle_state(&g).visible);
    }

    #[test]
    fn the_crosshair_shows_only_in_combat() {
        let mut g = fight();
        g.rig.cursor_free = false;
        assert!(!compute_reticle_state(&g).visible);
        g.world.units[0].in_combat = true;
        assert!(compute_reticle_state(&g).visible);
        // The stealth eye shows out of combat too.
        g.world.units[0].in_combat = false;
        g.world.units[0].stealthed = true;
        let rs = compute_reticle_state(&g);
        assert!(rs.visible && rs.stealth_eye.is_some());
    }

    #[test]
    fn the_crosshair_picture_turns_white_and_keeps_its_dark_edge() {
        let mut p = [60, 160, 120, 255, 0, 0, 0, 90, 30, 80, 60, 200];
        whiten(&mut p);
        assert_eq!(p, [255, 255, 255, 255, 0, 0, 0, 90, 127, 127, 127, 200]);
        assert_eq!(
            viewer_hud::uiart::read_sprites(RETICLE_SPRITES)
                .unwrap()
                .len(),
            2
        );
    }

    /// Needs the game's files, and does nothing without them.
    #[test]
    fn the_games_crosshair_pictures_read_from_the_install() {
        let Some(install) = tor_vfs::Install::find().and_then(|r| tor_vfs::Install::open(&r).ok())
        else {
            return;
        };
        let cuts = viewer_hud::uiart::cut_sprites(&install, RETICLE_SPRITES);
        let sizes: Vec<_> = cuts.iter().map(|(n, c)| (*n, c.width, c.height)).collect();
        assert_eq!(sizes, [("reticle.ring", 82, 80), ("reticle.lock", 52, 52)]);
    }

    #[test]
    fn aiming_narrows_the_crosshair_and_shots_widen_it() {
        assert!((reticle_scale(1.0, 0.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((reticle_scale(1.0, 1.0, 0.0) - 0.65).abs() < 1e-6);
        assert!((reticle_scale(1.0, 0.0, 1.0) - 2.0).abs() < 1e-6);
        assert!(reticle_scale(0.55, 0.0, 0.0) < reticle_scale(1.5, 0.0, 0.0));
    }

    /// A game whose player fights the enemy with id 2.
    fn fight() -> Game {
        let mut g = crate::config::new_game(true);
        g.style = CombatStyle::Action;
        g.rig.mode = Mode::Action;
        g.world.set_rules(sim::Rules::default());
        g.world.units.clear();
        g.world
            .units
            .push(sim::Unit::new(PLAYER, 1_000, [0, 0, 0], false));
        g.world
            .units
            .push(sim::Unit::new(play::EntityId(2), 1_000, [0, 500, 0], true));
        g.world.units[0].target = Some(play::EntityId(2));
        g
    }

    #[test]
    fn the_head_mark_needs_the_rule_and_the_current_target() {
        let mut g = fight();
        g.world.units[0].head_aim = Some(play::EntityId(2));
        assert!(!compute_reticle_state(&g).head_aim);
        g.world.rules.headshots = true;
        assert!(compute_reticle_state(&g).head_aim);
        g.world.units[0].target = None;
        assert!(!compute_reticle_state(&g).head_aim);
    }

    #[test]
    fn the_dodge_marks_show_only_while_a_charge_is_missing() {
        let mut g = fight();
        g.world.rules.dodge = true;
        assert_eq!(compute_dodge_marks(&g), None);
        g.world.units[0].dodge_charges = 1;
        g.world.units[0].dodge_charge_at = g.world.now + sim::DODGE_RECHARGE_MS / 2;
        assert_eq!(compute_dodge_marks(&g), Some([1.0, 0.5]));
        g.world.units[0].dodge_charges = 0;
        assert_eq!(compute_dodge_marks(&g), Some([0.5, 0.0]));
        // A mark is full only when the charge is ready.
        g.world.units[0].dodge_charge_at = g.world.now;
        assert!(compute_dodge_marks(&g).unwrap()[0] < 1.0);
        g.ability_wheel.open = true;
        assert_eq!(compute_dodge_marks(&g), None);
        g.ability_wheel.open = false;
        g.menu.open = true;
        assert_eq!(compute_dodge_marks(&g), None);
        g.menu.open = false;
        g.world.rules.dodge = false;
        assert_eq!(compute_dodge_marks(&g), None);
    }

    #[test]
    fn each_event_starts_its_mark_once() {
        let mut g = fight();
        let mut anim = ActionHudAnim::default();
        g.world.events = vec![
            sim::Event::Headshot {
                by: PLAYER,
                on: play::EntityId(2),
            },
            sim::Event::ManeuverNotReady {
                who: PLAYER,
                what: sim::Maneuver::Dodge,
            },
            sim::Event::GuardBroken {
                who: PLAYER,
                by: play::EntityId(2),
            },
        ];
        anim.read_events(&g.world);
        assert!(anim.headshot > 0.99 && anim.dodge_flash > 0.99);
        assert!(anim.block_broken > 0.99);
        // The same step is still there in the next frame.
        anim.headshot = 0.0;
        anim.block_broken = 0.0;
        anim.read_events(&g.world);
        assert_eq!(anim.headshot, 0.0);
        assert_eq!(anim.block_broken, 0.0);
        // Somebody else's headshot or broken block is not the player's.
        g.world.now += 100;
        g.world.events = vec![
            sim::Event::Headshot {
                by: play::EntityId(2),
                on: PLAYER,
            },
            sim::Event::GuardBroken {
                who: play::EntityId(2),
                by: PLAYER,
            },
        ];
        anim.read_events(&g.world);
        assert_eq!(anim.headshot, 0.0);
        assert_eq!(anim.block_broken, 0.0);
    }

    #[test]
    fn a_mark_shows_for_each_borrowed_point() {
        let mut g = fight();
        assert_eq!(DEBT_MARKS, 3);
        for (debt, marks) in [(0, 0), (50, 1), (100, 1), (200, 2), (300, 3), (900, 3)] {
            g.world.units[0].resource_debt = debt;
            assert_eq!(compute_debt_marks(&g), marks, "{debt}");
        }
        // They need neither the crosshair nor the action camera.
        g.rig.mode = Mode::Classic;
        assert_eq!(compute_debt_marks(&g), 3);
        g.ability_wheel.open();
        assert_eq!(compute_debt_marks(&g), 0);
        g.ability_wheel.open = false;
        g.menu.open = true;
        assert_eq!(compute_debt_marks(&g), 0);
        // An enemy's debt is not the player's.
        g.menu.open = false;
        g.world.units[0].resource_debt = 0;
        g.world.units[1].resource_debt = 300;
        assert_eq!(compute_debt_marks(&g), 0);
    }

    #[test]
    fn the_block_marks_show_and_hide_on_the_screen() {
        fn visible<F: bevy::ecs::query::QueryFilter>(app: &mut App) -> usize {
            let world = app.world_mut();
            let mut marks = world.query_filtered::<&Visibility, F>();
            marks
                .iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count()
        }
        let mut app = App::new();
        app.insert_resource(fight());
        app.init_resource::<ActionHudAnim>();
        app.add_systems(Startup, setup_action_hud);
        app.add_systems(Update, update_block_marks);
        app.update();
        assert_eq!(visible::<With<DebtMark>>(&mut app), 0);
        assert_eq!(visible::<With<BlockBrokenMark>>(&mut app), 0);
        app.world_mut().resource_mut::<Game>().world.units[0].resource_debt = 200;
        app.world_mut().resource_mut::<ActionHudAnim>().block_broken = 1.0;
        app.update();
        assert_eq!(visible::<With<DebtMark>>(&mut app), 2);
        assert_eq!(visible::<With<BlockBrokenMark>>(&mut app), 1);
        app.world_mut().resource_mut::<Game>().world.units[0].resource_debt = 0;
        app.world_mut().resource_mut::<ActionHudAnim>().block_broken = 0.0;
        app.update();
        assert_eq!(visible::<With<DebtMark>>(&mut app), 0);
        assert_eq!(visible::<With<BlockBrokenMark>>(&mut app), 0);
    }

    #[test]
    fn the_cover_marker_dims_during_the_cooldown_and_points_into_the_cover() {
        let mut g = fight();
        g.world.cover_points = vec![sim::CoverPoint {
            position: [0, 300, 0],
            facing_deg: 90,
            half_length_cm: 100,
            height_cm: 100,
        }];
        assert_eq!(compute_cover_marker(&g, None), None);
        g.cover_mark = Some(0);
        let m = compute_cover_marker(&g, None).expect("a marked spot");
        assert!(!m.cooling);
        // 90 degrees is the sim's +x, which is Bevy's +X.
        assert!((m.turn * Vec3::NEG_Z).distance(Vec3::X) < 1e-4);
        // The edge runs along the sim's y axis here, so the player goes to
        // the end of it that is nearest.
        assert!(m.place.distance(Vec3::new(0.0, 0.0, -2.0)) < 0.02);

        // During the cooldown the client names no spot.
        g.cover_mark = None;
        g.world.units[0].cover_ready_at = g.world.now + 1_000;
        assert_eq!(compute_cover_marker(&g, None), None);
        assert!(compute_cover_marker(&g, Some(0)).unwrap().cooling);
        g.world.units[0].in_cover = true;
        g.world.units[0].cover_point = Some(0);
        assert_eq!(compute_cover_marker(&g, Some(0)), None);
        g.world.units[0].in_cover = false;
        g.world.units[0].cover_ready_at = g.world.now;
        assert_eq!(compute_cover_marker(&g, Some(0)), None);
        // An index of another area is not a spot here.
        g.cover_mark = Some(9);
        assert_eq!(compute_cover_marker(&g, None), None);
    }

    #[test]
    fn the_cover_label_names_the_key() {
        let mut g = fight();
        let (keys, pad) = viewer::options::defaults(CombatStyle::Action);
        g.mapper.profiles = vec![keys, pad];
        assert_eq!(cover_label(&g), "[C] Take cover");
        g.mapper.profiles[KEYBOARD]
            .binds
            .retain(|_, a| *a != Action::TakeCover);
        assert_eq!(cover_label(&g), "Take cover");
    }

    #[test]
    fn ooc_fade_drops_only_when_ooc_and_all_pools_full() {
        assert!((ooc_fade_target(false, 100, 100, 100, 100, false) - 0.18).abs() < 1e-6);
        assert!((ooc_fade_target(true, 100, 100, 100, 100, false) - 1.0).abs() < 1e-6);
        assert!((ooc_fade_target(false, 90, 100, 100, 100, false) - 1.0).abs() < 1e-6);
        assert!((ooc_fade_target(false, 100, 100, 70, 100, false) - 1.0).abs() < 1e-6);
        // Inverted Heat pool is "full/rested" at 0 heat.
        assert!((ooc_fade_target(false, 100, 100, 0, 100, true) - 0.18).abs() < 1e-6);
        assert!((ooc_fade_target(false, 100, 100, 20, 100, true) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn action_hud_systems_initialize_and_run_without_b0001_conflicts() {
        let mut app = App::new();
        app.insert_resource(crate::config::new_game(false));
        app.insert_resource(Time::<()>::default());
        app.init_resource::<ActionHudAnim>();
        app.init_resource::<ReticlePictures>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<UiScale>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.add_systems(Startup, (setup_action_hud, setup_cover_marker));
        app.add_systems(
            Update,
            (
                load_reticle_art,
                update_reticle_and_prompt,
                update_reticle_art,
                update_minimal_hud,
                update_compass,
                update_event_marks,
                update_block_marks,
                update_dodge_marks,
                update_cover_marker,
            ),
        );
        // Runs Startup + first Update frame; any Bevy B0001 query conflict panics here.
        app.update();
        // Flip into Action Mode and run a second Update frame.
        {
            let mut g = app.world_mut().resource_mut::<Game>();
            g.style = CombatStyle::Action;
            g.world.set_rules(sim::Rules::all_extras());
            g.rig.mode = Mode::Action;
            g.rig.cursor_free = false;
            g.menu.gameplay.action_minimal_hud = true;
            g.menu.gameplay.action_top_compass = true;
        }
        app.update();
        let marks = |app: &mut App| {
            let world = app.world_mut();
            let mut marks = world.query_filtered::<&Visibility, With<DodgeMark>>();
            marks
                .iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count()
        };
        assert_eq!(marks(&mut app), 0, "every charge is there");
        app.world_mut().resource_mut::<Game>().world.units[0].dodge_charges = 1;
        app.update();
        assert_eq!(marks(&mut app), DODGE_MARKS);
        let world = app.world_mut();
        let mut fills = world.query::<(&DodgeFill, &Node)>();
        assert!(
            fills
                .iter(world)
                .any(|(f, n)| f.0 == 0 && n.height == Val::Percent(100.0))
        );
        world
            .resource_mut::<Game>()
            .world
            .set_rules(sim::Rules::default());
        app.update();
        assert_eq!(marks(&mut app), 0);
    }

    #[test]
    fn compass_projection_centers_ahead_and_culls_behind() {
        assert!((compass_x_fraction(0.0, 0.0).unwrap() - 0.5).abs() < 1e-5);
        assert!(compass_x_fraction(std::f32::consts::PI, 0.0).is_none());
        let right = compass_x_fraction(0.5, 0.0).unwrap();
        let left = compass_x_fraction(-0.5, 0.0).unwrap();
        assert!(right > 0.5 && left < 0.5);
    }
}
