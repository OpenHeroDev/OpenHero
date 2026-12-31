//! Draws the lightsaber a player built in place of the one they have
//! equipped. The equipped saber still decides everything else: how long the
//! hilt is, its sounds, its numbers and where it is stowed, and its blade's
//! colour and effect unless the player picked one.
//!
//! It also gives the workbench the equipped sabers themselves
//! ([`worn_sabers`]), and lights blades there that nothing in the world sees
//! ([`light_apart`]).

use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use saber_parts::catalog::{self, Catalog};
use saber_parts::design::{Hilt, Piece};
use saber_parts::finish::{self, FINISHES};
use saber_parts::glb::Picture;
use viewer::materials::CharacterShader;

use crate::driven::WeaponFxAnchor;
use crate::fx::WeaponPoints;
use crate::{OutfitPart, OutfitPiece, WeaponFxSpec};

/// The hilt the player built for a hand (the off hand when `true`), if any.
pub type PlayerHiltFilter = fn(off_hand: bool) -> Option<Hilt>;

static PLAYER_HILT_FILTER: Mutex<Option<PlayerHiltFilter>> = Mutex::new(None);

/// Sets who answers for the hilts the player built.
pub fn set_player_hilt_filter(filter: PlayerHiltFilter) {
    if let Ok(mut slot) = PLAYER_HILT_FILTER.lock() {
        *slot = Some(filter);
    }
}

/// How far a hilt is scaled from its parts' own size to be as long as the
/// equipped saber's. The parts are the size of a real hilt, and the game's
/// hilts are longer and thicker: most are 32 to 49 cm, against 23 to 41 cm.
/// Beyond this a hilt of short parts would be too thick for the hand.
const SCALES: std::ops::RangeInclusive<f32> = 1.0..=1.4;

/// How much of a hilt must reach past the hand at each end, in metres.
const GRIP: f32 = 0.04;

/// OpenHero's own parts and those in the addons that are on. They are read once, and again only
/// when the list of addons changes.
pub fn catalog(install: &tor_vfs::Install) -> Arc<Catalog> {
    static READ: Mutex<Option<(Vec<std::path::PathBuf>, Arc<Catalog>)>> = Mutex::new(None);
    let dirs = install.package_dirs();
    let folders = catalog::folders(dirs.iter());
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    match read.as_ref() {
        Some((of, catalog)) if *of == folders => catalog.clone(),
        _ => {
            let catalog = Arc::new(Catalog::read(&folders));
            for problem in &catalog.problems {
                warn!("saber parts: {problem}");
            }
            *read = Some((folders, catalog.clone()));
            catalog
        }
    }
}

/// Refits the player's equipped saber with the hilt they built for that
/// hand, and says what it did. `None` when they built none. A hilt that
/// cannot be drawn leaves the saber as the game has it.
pub(crate) fn refit_player(
    install: &tor_vfs::Install,
    part: &mut OutfitPart,
    off_hand: bool,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<String> {
    let filter = PLAYER_HILT_FILTER.lock().ok().and_then(|f| *f)?;
    let mut hilt = filter(off_hand)?;
    let missing = drop_missing(install, &mut hilt);
    let at = std::time::Instant::now();
    let done = refit(part, &hilt, &catalog(install), meshes, materials, images);
    Some(match done {
        Ok(()) => format!(
            "built hilt, {} parts, {:.0} ms{missing}",
            hilt.pieces.len(),
            at.elapsed().as_secs_f64() * 1000.0
        ),
        Err(e) => format!("keeps its own look: the built hilt cannot be used, {e}"),
    })
}

/// Takes a picked blade effect, tuning or colour off `hilt` when the install
/// does not have it, and names it. With such an effect there would be no
/// blade.
pub fn drop_missing(install: &tor_vfs::Install, hilt: &mut Hilt) -> String {
    let double = hilt.is_double();
    let mut said = String::new();
    if let Some(colour) = hilt.blade
        && crate::fx::hue_table(install).get(colour.hue).is_none()
    {
        said += &format!(", the install has no color {}", colour.hue);
        hilt.blade = None;
    }
    for picked in [&mut hilt.effect, &mut hilt.tuning] {
        if let Some(effect) = *picked
            && !swtor_world::appearance::fx_file_exists(install, effect.file(double))
        {
            said += &format!(", the install has no {}", effect.file(double));
            *picked = None;
        }
    }
    said
}

/// Where a hilt goes on a weapon whose blades leave it at `blades`: each a
/// place and a direction, in the weapon's own space, as [`Transform`]s whose
/// Y runs along the blade.
#[derive(Debug, PartialEq)]
struct Fit {
    hilt: Transform,
    /// Where each of the weapon's blades starts now.
    blades: Vec<Vec3>,
}

/// Fits a hilt to a weapon. The hilt's blade leaves from the same point and
/// in the same direction as the weapon's own, so the hand, which the weapon
/// has at its origin, stays as far below the blade as the game puts it. Prongs
/// reach past the blade's start. A hilt too short to reach the hand that way
/// moves down until it does, with the hand still below the blade's start. A
/// double-bladed one is centred between the weapon's two blades.
fn fit(layout: &saber_parts::hilt::Layout, blades: &[Transform]) -> Result<Fit, String> {
    let counted = |n: usize| if n == 1 { "1 blade" } else { "2 blades" };
    if blades.is_empty() || blades.len() > 2 {
        return Err(format!("the equipped weapon has {} blades", blades.len()));
    }
    if blades.len() != layout.blades.len() {
        return Err(format!(
            "it has {} and the equipped weapon has {}",
            counted(layout.blades.len()),
            counted(blades.len())
        ));
    }
    let up = blades[0].rotation * Vec3::Y;
    let foot = match blades {
        [one] => {
            // How far below the blade's start the hand is, and then how far
            // above the hilt's lower end.
            let hand = one.translation.dot(up);
            let start = layout.blades[0].height;
            let low = GRIP.min(start * 0.5);
            let held = (start - hand).clamp(low, start - low);
            one.translation - up * (hand + held)
        }
        _ => {
            if up.dot(blades[1].rotation * Vec3::Y) > -0.95 {
                return Err("the equipped weapon's blades are not in one line".into());
            }
            blades[0].translation.midpoint(blades[1].translation) - up * (layout.length * 0.5)
        }
    };
    Ok(Fit {
        hilt: Transform {
            translation: foot,
            rotation: blades[0].rotation,
            scale: Vec3::ONE,
        },
        blades: layout.blades.iter().map(|b| foot + up * b.height).collect(),
    })
}

/// How long a weapon's own hilt is: from its blade's start to its lower end,
/// or between its two blades. `None` when it cannot be told.
fn own_length(part: &OutfitPart, blades: &[Transform], meshes: &Assets<Mesh>) -> Option<f32> {
    let up = blades.first()?.rotation * Vec3::Y;
    let top = blades[0].translation.dot(up);
    let low = match blades {
        [_] => part
            .pieces
            .iter()
            .filter_map(|p| Some((p.transform, meshes.get(p.mesh.as_ref()?)?)))
            .filter_map(|(at, mesh)| {
                let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
                points
                    .iter()
                    .map(|p| (at * Vec3::from_array(*p)).dot(up))
                    .reduce(f32::min)
            })
            .reduce(f32::min)?,
        _ => blades[1].translation.dot(up),
    };
    Some(top - low).filter(|long| *long > 0.0)
}

/// `hilt` in the size that makes it as long as the equipped weapon's own. Its
/// own size is on top of that.
fn sized(hilt: &Hilt, own: Option<f32>, catalog: &Catalog) -> Result<Hilt, String> {
    let mut hilt = hilt.clone();
    let long = catalog.layout(&hilt)?.length / hilt.size;
    if let Some(own) = own {
        hilt.size *= (own / long).clamp(*SCALES.start(), *SCALES.end());
    }
    Ok(hilt)
}

/// Puts `hilt` in place of a lightsaber's own model. On an error `part` is
/// as it was.
pub fn refit(
    part: &mut OutfitPart,
    hilt: &Hilt,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<(), String> {
    let anchors: Vec<Transform> = part
        .pieces
        .iter()
        .filter(|p| p.weapon_fx.as_ref().is_some_and(WeaponFxSpec::on_blade))
        .map(|p| p.transform)
        .collect();
    let hilt = &sized(hilt, own_length(part, &anchors, meshes), catalog)?;
    let layout = catalog.layout(hilt)?;
    let fit = fit(&layout, &anchors)?;
    let mut pieces = hilt_pieces(hilt, &layout, fit.hilt, catalog, meshes, materials, images)?;

    // The named points of a blade (where it starts, where it clashes) move
    // with it.
    for (old, new) in anchors.iter().zip(&fit.blades) {
        let by = *new - old.translation;
        let starts: Vec<String> = part
            .weapon_attachments
            .iter()
            .filter(|(_, at)| at.translation.distance(old.translation) < 1e-4)
            .filter_map(|(name, _)| name.strip_prefix("fx_saber").map(str::to_string))
            .collect();
        for (name, at) in &mut part.weapon_attachments {
            let of = name
                .strip_prefix("fx_saber")
                .or_else(|| name.strip_prefix("fx_clash"));
            if of.is_some_and(|of| starts.iter().any(|s| s == of)) {
                at.translation += by;
            }
        }
    }
    if let Some(colour) = hilt.blade {
        part.weapon_color = Some(colour.hue.to_string());
    }
    for fx in part.pieces.iter_mut().filter_map(|p| p.weapon_fx.as_mut()) {
        pick_blade(fx, hilt);
    }
    let mut starts = fit.blades.iter();
    part.pieces.retain_mut(|piece| {
        if piece.weapon_fx.is_some()
            && let Some(at) = starts.next()
        {
            piece.transform.translation = *at;
        }
        piece.weapon_fx.is_some()
    });
    pieces.append(&mut part.pieces);
    part.pieces = pieces;
    Ok(())
}

/// Gives a blade the colour, the effect and the tuning picked for `hilt`. What
/// was not picked stays as the equipped saber has it.
fn pick_blade(fx: &mut WeaponFxSpec, hilt: &Hilt) {
    let double = hilt.is_double();
    if let Some(colour) = hilt.blade {
        fx.hue_name = Some(colour.hue.to_string());
        fx.weapon_color = swtor_world::appearance::weapon_color_bucket(colour.hue).to_string();
    }
    if let Some(effect) = hilt.effect {
        fx.fx_spec = effect.file(double).to_string();
        fx.other_hilt = true;
    }
    fx.tuning = hilt.tuning.map(|t| t.file(double).to_string());
}

/// The effect, the gradient's name and the plain colour of the blades of one
/// of a body's melee weapons: the off hand's when `off_hand`.
///
/// A lightsaber with no color crystal names no colour, and its blade would be
/// drawn white. The player's is blue.
pub(crate) fn blade_of(
    weapons: &swtor_world::appearance::WeaponMeshes,
    off_hand: bool,
    player: bool,
) -> Option<(&str, Option<&str>, &str)> {
    let (path, effect, hue, colour) = if off_hand {
        (
            &weapons.melee_offhand,
            &weapons.melee_offhand_fx_spec,
            &weapons.melee_offhand_hue,
            &weapons.melee_offhand_weapon_color,
        )
    } else {
        (
            &weapons.melee,
            &weapons.melee_fx_spec,
            &weapons.melee_hue,
            &weapons.melee_weapon_color,
        )
    };
    let plain = player && path.as_deref().is_some_and(|p| p.contains("saber"));
    Some((
        effect.as_deref()?,
        hue.as_deref().or(plain.then_some("BLUE")),
        colour.as_deref().unwrap_or("blue"),
    ))
}

/// What drives a weapon's effect at one of its blades. `blades` names the
/// points of all its blades, and `points` has the entity of every point.
pub(crate) fn anchor_of(
    fx: WeaponFxSpec,
    blades: &Arc<[String]>,
    points: &Arc<[(String, Entity)]>,
) -> WeaponFxAnchor {
    let mut anchor = WeaponFxAnchor::new(fx.fx_spec, fx.hue_name, fx.weapon_color, fx.hand);
    anchor.saber = fx.saber;
    anchor.tuning = fx.tuning;
    anchor.points = WeaponPoints {
        own: fx.point,
        blades: blades.clone(),
        points: points.clone(),
        other_hilt: fx.other_hilt,
    };
    anchor
}

/// The blades of a weapon that is drawn apart from a body, and its named
/// points. All are in the weapon's own space, with the blade along Y.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Blades {
    pub blades: Vec<(WeaponFxSpec, Transform)>,
    pub points: Vec<(String, Transform)>,
}

/// A weapon as its item has it, turned so that its blade points up Y.
pub struct WornSaber {
    /// Its drawn pieces.
    pub pieces: Vec<OutfitPiece>,
    pub blades: Blades,
    /// Where its hilt ends along Y.
    pub low: f32,
    pub high: f32,
    /// Whether it is a lightsaber, a training one included. Other weapons can
    /// have an effect on them as well.
    pub lightsaber: bool,
}

impl WornSaber {
    /// How many blades and guards it has.
    pub fn count(&self) -> usize {
        self.blades.blades.len()
    }

    /// Its main blade.
    pub fn blade(&self) -> Option<&WeaponFxSpec> {
        let all = || self.blades.blades.iter().map(|(fx, _)| fx);
        all().find(|fx| fx.saber).or_else(|| all().next())
    }

    /// `None` for a weapon without a blade.
    fn of(mut part: OutfitPart, lightsaber: bool, meshes: &Assets<Mesh>) -> Option<WornSaber> {
        let on_blade = |p: &OutfitPiece| p.weapon_fx.as_ref().is_some_and(WeaponFxSpec::on_blade);
        let up = part.pieces.iter().find(|p| on_blade(p))?;
        let up = up.transform.rotation * Vec3::Y;
        let turn =
            Transform::from_rotation(Quat::from_rotation_arc(up.normalize_or(Vec3::Y), Vec3::Y));
        for piece in &mut part.pieces {
            piece.transform = turn * piece.transform;
        }
        let mut points: Vec<(String, Transform)> = part
            .weapon_attachments
            .iter()
            .map(|(name, at)| (name.clone(), turn * *at))
            .collect();
        // The weapon itself, for a node of its effect that names no point.
        points.push((String::new(), turn));
        let (blades, pieces): (Vec<_>, Vec<_>) =
            part.pieces.into_iter().partition(|p| p.weapon_fx.is_some());
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for piece in &pieces {
            let mesh = piece.mesh.as_ref().and_then(|m| meshes.get(m));
            let places = mesh
                .and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION))
                .and_then(|p| p.as_float3());
            for place in places.into_iter().flatten() {
                let y = (piece.transform * Vec3::from_array(*place)).y;
                (low, high) = (low.min(y), high.max(y));
            }
        }
        if low >= high {
            (low, high) = (-0.15, 0.15);
        }
        let blades = blades
            .into_iter()
            .filter_map(|p| Some((p.weapon_fx?, p.transform)))
            .collect();
        Some(WornSaber {
            pieces,
            blades: Blades { blades, points },
            low,
            high,
            lightsaber,
        })
    }
}

/// The weapons the player's body is dressed with, as the record
/// [`worn_sabers`] reads: what they have equipped, or the look the wardrobe
/// puts over it. `loadout` is the weapon record of a character who has nothing
/// of their own equipped ([`crate::Game::player_weapons`]).
pub fn worn_weapons(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    loadout: Option<&str>,
) -> Option<String> {
    crate::filter_player_weapons(install, catalog).or_else(|| loadout.map(str::to_string))
}

/// The weapons with a blade that `record` puts in the main and in the off
/// hand, without a built hilt over them. They are read the way
/// [`crate::dress_player`] reads them.
pub fn worn_sabers(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    record: &str,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> [Option<WornSaber>; 2] {
    let weapons = crate::resolve_weapons(install, catalog, record, "");
    [false, true].map(|off_hand| {
        let (path, slot) = if off_hand {
            (weapons.melee_offhand.as_deref()?, "offhand")
        } else {
            (weapons.melee.as_deref()?, "mainhand")
        };
        let fx = blade_of(&weapons, off_hand, true)?;
        let part = crate::weapon_assets(
            install,
            path,
            slot,
            Some(fx),
            library,
            meshes,
            materials,
            images,
        )?;
        WornSaber::of(part, names_lightsaber(path), meshes)
    })
}

/// Whether a weapon's model is that of a lightsaber or of a training one.
fn names_lightsaber(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    file.contains("saber")
        && !["eblade", "electro", "saberstaff"]
            .iter()
            .any(|other| file.contains(other))
}

/// The blades of a built hilt that is drawn apart from a body. `starts` has
/// where each leaves the hilt along Y and whether it points up. They look as
/// they will on the character: like those of `worn`, the saber equipped in
/// that hand, with what is picked for `hilt` in place of its own.
pub fn built_blades(
    hilt: &Hilt,
    starts: &[(f32, bool)],
    worn: Option<&WornSaber>,
    off_hand: bool,
) -> Blades {
    let double = starts.len() > 1;
    // A saber with another number of blades has an effect for that number.
    let same = worn.filter(|w| w.count() == starts.len());
    let mut fx = match same.and_then(WornSaber::blade) {
        Some(own) => own.clone(),
        None => {
            let own = worn.and_then(WornSaber::blade);
            WeaponFxSpec {
                fx_spec: saber_parts::effect::BLADES[0].file(double).to_string(),
                hue_name: own.map_or_else(|| Some("BLUE".into()), |o| o.hue_name.clone()),
                weapon_color: own.map_or_else(|| "blue".into(), |o| o.weapon_color.clone()),
                hand: crate::driven::hand_of(if off_hand { "offhand" } else { "mainhand" }),
                point: String::new(),
                saber: true,
                other_hilt: false,
                tuning: None,
            }
        }
    };
    pick_blade(&mut fx, hilt);
    let mut out = Blades::default();
    for (i, (height, up)) in starts.iter().enumerate() {
        // The game's double-bladed hilts number the points of their blades.
        let number = if double {
            format!("_{:02}", i + 1)
        } else {
            String::new()
        };
        let way = if *up { Vec3::Y } else { Vec3::NEG_Y };
        let start = Transform {
            translation: Vec3::Y * *height,
            rotation: Quat::from_rotation_arc(Vec3::Y, way),
            scale: Vec3::ONE,
        };
        let point = format!("fx_saber{number}");
        // A blade is a metre long.
        let clash = Transform::from_translation(start.translation + way);
        out.points.push((point.clone(), start));
        out.points.push((format!("fx_clash{number}"), clash));
        out.blades.push((
            WeaponFxSpec {
                point,
                ..fx.clone()
            },
            start,
        ));
    }
    let hand = match starts {
        [(height, _)] => height - HAND,
        _ => starts.iter().map(|(height, _)| height).sum::<f32>() / starts.len().max(1) as f32,
    };
    out.points
        .push((String::new(), Transform::from_translation(Vec3::Y * hand)));
    out
}

/// About how far below its blade a single-bladed saber is held, in metres.
const HAND: f32 = 0.12;

/// Marks a blade that is drawn for one camera only, and the effects on it.
/// Everything such an effect draws is on `layers`, and turns towards `camera`
/// in place of the player's view. `viewer_fx` sees to both.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct DrawnApart {
    pub layers: RenderLayers,
    pub camera: Entity,
}

/// Whose effects those are: no unit has this id, so nothing of them goes on a
/// body.
const NOBODY: play::EntityId = play::EntityId(0);

/// Puts the blades and the points of a weapon that is drawn apart from a body
/// under `root`, still unlit, and answers the entities of both. They stay where
/// [`Blades`] has them until the caller moves them.
pub fn place_apart(
    commands: &mut Commands,
    root: Entity,
    all: &Blades,
    apart: &DrawnApart,
) -> (Vec<Entity>, Vec<Entity>) {
    let points: Vec<(String, Entity)> = all
        .points
        .iter()
        .map(|(name, at)| {
            let point = commands.spawn((*at, Visibility::Inherited, ChildOf(root)));
            (name.clone(), point.id())
        })
        .collect();
    let of_points = points.iter().map(|(_, e)| *e).collect();
    let points: Arc<[(String, Entity)]> = points.into();
    let names: Arc<[String]> = all.blades.iter().map(|(fx, _)| fx.point.clone()).collect();
    let blades = all
        .blades
        .iter()
        .map(|(fx, at)| {
            let mut anchor = anchor_of(fx.clone(), &names, &points);
            // It does not hum, burn walls, cut grass or leave a smear.
            anchor.saber = false;
            commands
                .spawn((
                    *at,
                    Visibility::Inherited,
                    anchor,
                    apart.clone(),
                    ChildOf(root),
                ))
                .id()
        })
        .collect();
    (blades, of_points)
}

/// Lights a blade of [`place_apart`] the way a drawn weapon's is lit, but
/// without a sound. It grows out of its hilt, unless `at_once`. Its effects go
/// when the blade's entity does.
pub fn light_apart(
    commands: &mut Commands,
    install: &tor_vfs::Install,
    blade: Entity,
    anchor: &mut WeaponFxAnchor,
    apart: &DrawnApart,
    at_once: bool,
) {
    let files = Some((install, crate::fx::hue_table(install)));
    crate::drive_weapon_fx(
        commands, files, blade, anchor, true, at_once, false, true, NOBODY,
    );
    for effect in [anchor.active_fx, anchor.tuning_fx].into_iter().flatten() {
        commands.entity(effect).insert(apart.clone());
        commands.queue(move |world: &mut World| {
            if let Some(mut started) = world.get_mut::<crate::fx::PendingFxSpawn>(effect) {
                silence(Arc::make_mut(&mut started.spec));
                // The blade's entity is what it plays on. A unit that is not
                // there would count as a target that was lost.
                started.target = None;
            }
        });
    }
}

/// Takes out what an effect does besides being drawn.
fn silence(fx: &mut swtor_combat_data::fx::ResolvedFx) {
    fx.sounds.clear();
    fx.voice_cues.clear();
    fx.camera_shakes.clear();
}

/// The drawn pieces of a hilt whose lower end is at `at`.
pub fn hilt_pieces(
    hilt: &Hilt,
    layout: &saber_parts::hilt::Layout,
    at: Transform,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<Vec<OutfitPiece>, String> {
    let placed: Vec<(&Piece, Transform)> = hilt
        .pieces
        .iter()
        .zip(&layout.places)
        .map(|(piece, place)| {
            let own = Transform::from_translation(Vec3::Y * place.height)
                .with_scale(Vec3::splat(hilt.size));
            (piece, at * own)
        })
        .collect();
    pieces(&placed, catalog, meshes, materials, images)
}

/// Reads and paints parts, so that drawing them next takes no time. This is
/// the slow half of [`pieces`], and can be done on another thread.
pub fn prepare(parts: &[Piece], catalog: &Catalog) -> Result<(), String> {
    made(parts.iter(), catalog).map(drop)
}

/// How a part is turned: over, for the lower half of a double-bladed hilt,
/// and a quarter round the hilt when it has a crossguard.
fn turn_of(over: bool, crossguard: bool) -> Quat {
    use std::f32::consts::{FRAC_PI_2, PI};
    let over = Quat::from_rotation_z(if over { PI } else { 0.0 });
    over * Quat::from_rotation_y(if crossguard { FRAC_PI_2 } else { 0.0 })
}

/// Parts to draw, each with its own origin's place. A part that is turned
/// over is turned here.
pub fn pieces(
    placed: &[(&Piece, Transform)],
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<Vec<OutfitPiece>, String> {
    // Every part is made before any is added, so a part that cannot be read
    // leaves nothing behind.
    let made = made(placed.iter().map(|(piece, _)| *piece), catalog)?;
    Ok(made
        .iter()
        .zip(placed)
        .map(|(part, (piece, at))| {
            let mut add = |image: &Image| images.add(image.clone());
            let material = materials.add(StandardMaterial {
                base_color_texture: Some(add(&part.diffuse)),
                normal_map_texture: part.normal.as_ref().map(&mut add),
                double_sided: true,
                cull_mode: None,
                ..default()
            });
            let shader = CharacterShader::UberHueable {
                // The colours are painted into the texture already; of the
                // mask only the shading in its blue is used.
                hue1: Vec4::ZERO,
                hue2: Vec4::ZERO,
                gloss_map: Some(add(&part.gloss)),
                palette_mask: Some(add(&part.mask)),
                uses_fur: false,
            };
            let guard = catalog.get(&piece.part).is_some_and(|p| p.crossguard);
            let turn = turn_of(piece.turned, guard);
            OutfitPiece {
                mesh: Some(meshes.add(part.mesh.clone())),
                has_skin: false,
                used_bones: Vec::new(),
                lod: None,
                material,
                is_eye: false,
                shader: Some(shader),
                palette: None,
                transform: *at * Transform::from_rotation(turn),
                weapon_fx: None,
            }
        })
        .collect())
}

/// One part, painted and ready to upload.
struct Made {
    mesh: Mesh,
    diffuse: Image,
    gloss: Image,
    mask: Image,
    normal: Option<Image>,
}

/// What a made part is known by: its name and its two finishes.
type MadeKey = (String, String, String);

/// The parts last made. The player's body and the character sheet's preview
/// are dressed one after the other, and both draw the same hilt.
static MADE: Mutex<Vec<(MadeKey, Arc<Made>)>> = Mutex::new(Vec::new());
/// Two double-bladed hilts' worth.
const MADE_KEPT: usize = 14;

fn made<'a>(
    pieces: impl Iterator<Item = &'a Piece>,
    catalog: &Catalog,
) -> Result<Vec<Arc<Made>>, String> {
    let keys: Vec<MadeKey> = pieces
        .map(|p| (p.part.clone(), p.main.clone(), p.accent.clone()))
        .collect();
    let mut wanted = keys.clone();
    wanted.sort();
    wanted.dedup();
    let kept = |kept: &[(MadeKey, Arc<Made>)], key: &MadeKey| {
        kept.iter().find(|(k, _)| k == key).map(|(_, m)| m.clone())
    };
    let have: Vec<Option<Arc<Made>>> = {
        let all = MADE.lock().unwrap_or_else(|e| e.into_inner());
        wanted.iter().map(|key| kept(&all, key)).collect()
    };
    // Each is a few textures' work, so they are made side by side. The list
    // is free meanwhile: a frame must not wait for the workbench's worker.
    let mut ready: Vec<(MadeKey, Arc<Made>)> = std::thread::scope(|scope| {
        let making: Vec<_> = wanted
            .into_iter()
            .zip(have)
            .map(|(key, have)| match have {
                Some(made) => (key, Ok(made)),
                None => {
                    let of = key.clone();
                    (key, Err(scope.spawn(move || make(catalog, &of))))
                }
            })
            .collect();
        making
            .into_iter()
            .map(|(key, made)| {
                let made = match made {
                    Ok(made) => made,
                    Err(making) => {
                        Arc::new(making.join().map_err(|_| format!("{} failed", key.0))??)
                    }
                };
                Ok((key, made))
            })
            .collect::<Result<Vec<_>, String>>()
    })?;
    let out = keys.iter().filter_map(|key| kept(&ready, key)).collect();
    // The parts asked for now are the last to be dropped.
    let mut all = MADE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(k, _)| !keys.contains(k));
    all.append(&mut ready);
    let extra = all.len().saturating_sub(MADE_KEPT);
    all.drain(..extra);
    Ok(out)
}

fn make(catalog: &Catalog, (part, main, accent): &MadeKey) -> Result<Made, String> {
    let loaded = catalog.load(part)?;
    let finish = |id: &str| finish::find(id).unwrap_or(&FINISHES[0]);
    let painted = finish::paint(&loaded.model, &loaded.mask, finish(main), finish(accent));
    let model = loaded.model;
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, model.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, model.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, model.uvs)
    .with_inserted_indices(Indices::U32(model.indices));
    // Without tangents the part is drawn without its normal map.
    let _ = mesh.generate_tangents();
    Ok(Made {
        mesh,
        diffuse: image(&painted.diffuse, false),
        gloss: image(&painted.gloss, false),
        mask: image(&loaded.mask, false),
        normal: model.normal.as_ref().map(|n| image(n, true)),
    })
}

/// A texture with its smaller levels. The character shaders read every map
/// as plain numbers, colour maps too.
fn image(picture: &Picture, normal: bool) -> Image {
    let (w, h) = (picture.width, picture.height);
    let (data, levels) = if normal {
        viewer::mips::chain_normal(w, h, &picture.rgba)
    } else {
        viewer::mips::chain(w, h, &picture.rgba, false)
    };
    viewer::mips::image(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
        levels,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use saber_parts::catalog::PLAIN_CONNECTOR;
    use saber_parts::effect;
    use saber_parts::hilt::{Blade, Layout};

    fn layout(length: f32, double: bool) -> Layout {
        let mut blades = vec![Blade {
            height: length,
            up: true,
        }];
        if double {
            blades.push(Blade {
                height: 0.0,
                up: false,
            });
        }
        Layout {
            length,
            places: Vec::new(),
            blades,
        }
    }

    /// A blade that starts at `at` and runs along `along`.
    fn blade(at: Vec3, along: Vec3) -> Transform {
        Transform {
            translation: at,
            rotation: Quat::from_rotation_arc(Vec3::Y, along),
            scale: Vec3::ONE,
        }
    }

    fn near(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-5, "{a} is not {b}");
    }

    #[test]
    fn a_built_hilt_keeps_the_blade_and_the_hand_where_the_game_has_them() {
        // The hand is at the origin, 12 cm below the blade.
        for along in [Vec3::Y, Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y] {
            let own = blade(along * 0.12, along);
            let fit = fit(&layout(0.30, false), &[own]).unwrap();
            near(fit.blades[0], own.translation);
            near(fit.hilt.translation, along * -0.18);
            near(fit.hilt * (Vec3::Y * 0.30), own.translation);
        }
    }

    #[test]
    fn a_hilt_too_short_to_reach_the_hand_moves_down_to_it() {
        let fit = fit(&layout(0.10, false), &[blade(Vec3::Y * 0.2, Vec3::Y)]).unwrap();
        // Its lower end is GRIP below the hand.
        near(fit.hilt.translation, Vec3::Y * -GRIP);
        near(fit.blades[0], Vec3::Y * (0.10 - GRIP));
    }

    #[test]
    fn prongs_reach_past_the_blade_and_the_hand_stays_below_it() {
        // The opening is 5 cm below the hilt's top.
        let mut pronged = layout(0.30, false);
        pronged.blades[0].height = 0.25;
        let own = blade(Vec3::Y * 0.12, Vec3::Y);
        let at = fit(&pronged, &[own]).unwrap();
        near(at.blades[0], own.translation);
        near(at.hilt.translation, Vec3::Y * -0.13);
        // A hand close to the blade is not put on the prongs.
        let at = fit(&pronged, &[blade(Vec3::Y * 0.01, Vec3::Y)]).unwrap();
        near(at.blades[0], Vec3::Y * GRIP);
        // Both ends of a double-bladed hilt have them.
        let mut double = layout(0.5, true);
        (double.blades[0].height, double.blades[1].height) = (0.45, 0.05);
        let own = [
            blade(Vec3::Y * 0.2, Vec3::Y),
            blade(Vec3::Y * -0.2, Vec3::NEG_Y),
        ];
        let at = fit(&double, &own).unwrap();
        near(at.hilt.translation, Vec3::Y * -0.25);
        near(at.blades[0], Vec3::Y * 0.2);
        near(at.blades[1], Vec3::Y * -0.2);
    }

    #[test]
    fn a_double_bladed_hilt_is_centred_on_the_weapons_own() {
        let own = [
            blade(Vec3::Y * 0.3, Vec3::Y),
            blade(Vec3::Y * -0.1, Vec3::NEG_Y),
        ];
        let fit = fit(&layout(0.5, true), &own).unwrap();
        near(fit.blades[0], Vec3::Y * 0.35);
        near(fit.blades[1], Vec3::Y * -0.15);
    }

    #[test]
    fn a_hilt_with_the_wrong_number_of_blades_is_refused() {
        let own = blade(Vec3::Y * 0.1, Vec3::Y);
        let said = fit(&layout(0.5, true), &[own]).unwrap_err();
        assert_eq!(said, "it has 2 blades and the equipped weapon has 1 blade");
        assert!(fit(&layout(0.3, false), &[]).is_err());
        assert!(fit(&layout(0.3, true), &[own, own]).is_err());
    }

    /// An equipped double-bladed saber: one mesh and two blades.
    fn equipped() -> OutfitPart {
        let (up, down) = (
            blade(Vec3::Y * 0.2, Vec3::Y),
            blade(Vec3::Y * -0.2, Vec3::NEG_Y),
        );
        let piece = |fx: bool, transform| OutfitPiece {
            mesh: (!fx).then(Handle::default),
            has_skin: false,
            used_bones: Vec::new(),
            lod: None,
            material: Handle::default(),
            is_eye: false,
            shader: None,
            palette: None,
            transform,
            weapon_fx: fx.then(|| WeaponFxSpec {
                fx_spec: "all_lightsaber_dynamic".into(),
                hue_name: None,
                weapon_color: "blue".into(),
                hand: "RIGHT",
                point: "fx_saber".into(),
                saber: true,
                other_hilt: false,
                tuning: None,
            }),
        };
        let at = |y: f32| Transform::from_xyz(0.0, y, 0.0);
        OutfitPart {
            slot: "mainhand".into(),
            pieces: vec![
                piece(false, Transform::IDENTITY),
                piece(true, up),
                piece(true, down),
            ],
            weapon: Some(swtor_world::clipset::Weapon::Staff),
            on_back: false,
            stow: None,
            muzzle: None,
            weapon_attachments: vec![
                ("fx_saber".into(), up),
                ("fx_clash".into(), at(1.2)),
                ("fx_saber_02".into(), down),
                ("fx_clash_02".into(), at(-1.2)),
                ("other".into(), at(0.0)),
            ],
            weapon_color: None,
        }
    }

    #[test]
    fn a_crossguard_is_turned_a_quarter_round_the_hilt() {
        for over in [false, true] {
            // The guard goes from side to side to front to back.
            near((turn_of(over, true) * Vec3::X).abs(), Vec3::Z);
            near((turn_of(over, false) * Vec3::X).abs(), Vec3::X);
            // The blade's end stays where it was.
            let up = if over { -Vec3::Y } else { Vec3::Y };
            near(turn_of(over, true) * Vec3::Y, up);
        }
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/saber-parts");
        let catalog = Catalog::read([folder]);
        // Every bundled emitter with a guard is listed, and no other part.
        for part in catalog.of_kind(saber_parts::Kind::Emitter) {
            let model = catalog.load(&part.id).expect("a model").model;
            let reach = |i: usize| {
                model
                    .positions
                    .iter()
                    .map(|p| p[i].abs())
                    .fold(0.0, f32::max)
            };
            assert_eq!(part.crossguard, reach(0) > 0.05, "{}", part.id);
            assert!(!part.crossguard || reach(2) < 0.03, "{}", part.id);
        }
    }

    #[test]
    fn refitting_swaps_the_model_and_moves_each_blades_points_together() {
        let dir = std::env::temp_dir().join(format!("saber_refit_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, kind) in [("e.glb", "emitter"), ("s.glb", "shroud")] {
            std::fs::write(dir.join(name), saber_parts::glb::sample(kind, 0.1)).unwrap();
        }
        let catalog = Catalog::read([&dir]);
        let mut assets = (Assets::default(), Assets::default(), Assets::default());
        let mut part = equipped();
        let mut fit = |part: &mut OutfitPart, emitter: &str| {
            let hilt = Hilt::double(emitter, "s", Some(PLAIN_CONNECTOR));
            let done = refit(
                part,
                &hilt,
                &catalog,
                &mut assets.0,
                &mut assets.1,
                &mut assets.2,
            );
            (done, assets.0.len())
        };

        // A part that is gone: the equipped saber stays as it was.
        let (done, meshes) = fit(&mut part, "lost");
        assert_eq!(done.unwrap_err(), "no part is called lost");
        assert_eq!((part.pieces.len(), meshes), (3, 0));

        let (done, meshes) = fit(&mut part, "e");
        done.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // Five parts drawn, and the two blades kept.
        assert_eq!((part.pieces.len(), meshes), (7, 5));
        let blades: Vec<_> = part
            .pieces
            .iter()
            .filter(|p| p.weapon_fx.is_some())
            .map(|p| p.transform.translation)
            .collect();
        let half = (4.0 * 0.1 + 0.0406) / 2.0;
        near(blades[0], Vec3::Y * half);
        near(blades[1], Vec3::Y * -half);
        let at = |name: &str| {
            let found = part.weapon_attachments.iter().find(|(n, _)| n == name);
            found.unwrap().1.translation
        };
        near(at("fx_saber"), Vec3::Y * half);
        near(at("fx_clash"), Vec3::Y * (half + 1.0));
        near(at("fx_saber_02"), Vec3::Y * -half);
        near(at("fx_clash_02"), Vec3::Y * -(half + 1.0));
        near(at("other"), Vec3::ZERO);
    }

    fn worn(part: OutfitPart) -> WornSaber {
        WornSaber::of(part, true, &Assets::default()).unwrap()
    }

    #[test]
    fn an_equipped_saber_stands_up_whichever_way_its_model_lies() {
        for along in [Vec3::X, Vec3::NEG_Y, Vec3::Z] {
            let lay = Transform::from_rotation(Quat::from_rotation_arc(Vec3::Y, along));
            let mut part = equipped();
            for piece in &mut part.pieces {
                piece.transform = lay * piece.transform;
            }
            for (_, at) in &mut part.weapon_attachments {
                *at = lay * *at;
            }
            let saber = worn(part);
            assert_eq!((saber.count(), saber.pieces.len()), (2, 1));
            let [(_, up), (_, down)] = &saber.blades.blades[..] else {
                panic!("two blades")
            };
            near(up.translation, Vec3::Y * 0.2);
            near(up.rotation * Vec3::Y, Vec3::Y);
            near(down.translation, Vec3::Y * -0.2);
            near(down.rotation * Vec3::Y, Vec3::NEG_Y);
            let at = |name: &str| {
                let found = saber.blades.points.iter().find(|(n, _)| n == name);
                found.unwrap().1.translation
            };
            near(at("fx_clash"), Vec3::Y * 1.2);
            near(at(""), Vec3::ZERO);
        }
        // A weapon without a blade is not one to show.
        let mut plain = equipped();
        plain.pieces.truncate(1);
        assert!(WornSaber::of(plain, true, &Assets::default()).is_none());
    }

    #[test]
    fn a_built_blade_is_the_equipped_ones_but_for_what_is_picked() {
        let mut part = equipped();
        for fx in part.pieces.iter_mut().filter_map(|p| p.weapon_fx.as_mut()) {
            fx.fx_spec = "their_own".into();
            fx.hue_name = Some("TEAL_BLACK".into());
        }
        let own = worn(part);
        let double = [(0.2, true), (-0.2, false)];
        let mut hilt = Hilt::double("e", "s", None);
        let of =
            |hilt: &Hilt, starts: &[(f32, bool)]| built_blades(hilt, starts, Some(&own), false);
        let made = of(&hilt, &double);
        let names: Vec<_> = made.points.iter().map(|(n, _)| n.as_str()).collect();
        let game = [
            "fx_saber_01",
            "fx_clash_01",
            "fx_saber_02",
            "fx_clash_02",
            "",
        ];
        assert_eq!(names, game);
        assert_eq!(made.blades.len(), 2);
        for ((fx, _), point) in made.blades.iter().zip(["fx_saber_01", "fx_saber_02"]) {
            assert_eq!(
                (fx.fx_spec.as_str(), fx.point.as_str()),
                ("their_own", point)
            );
            assert_eq!(fx.hue_name.as_deref(), Some("TEAL_BLACK"));
            assert!(!fx.other_hilt && fx.tuning.is_none());
        }
        near(made.points[3].1.translation, Vec3::Y * -1.2);

        // The effect of a double-bladed saber does not fit a single blade. Its
        // colour does.
        let single = of(&Hilt::single("e", "s", "p"), &[(0.3, true)]);
        assert_eq!(single.blades[0].0.fx_spec, effect::BLADES[0].file(false));
        assert_eq!(single.blades[0].0.hue_name.as_deref(), Some("TEAL_BLACK"));
        assert_eq!(single.points[0].0, "fx_saber");

        // What is picked is what the character's saber is given.
        hilt.blade = saber_parts::blade::find("green");
        hilt.effect = effect::find(effect::BLADES, "unstable");
        hilt.tuning = effect::find(effect::TUNINGS, "lightning");
        let picked = of(&hilt, &double).blades.remove(0).0;
        let mut on_body = own.blades.blades[0].0.clone();
        pick_blade(&mut on_body, &hilt);
        assert_eq!(
            picked,
            WeaponFxSpec {
                point: picked.point.clone(),
                ..on_body
            }
        );
        assert_eq!(picked.hue_name.as_deref(), Some("GREEN"));
        assert!(picked.other_hilt && picked.tuning.is_some());

        // Without a lightsaber equipped the blade is a plain blue one.
        let none = built_blades(&Hilt::single("e", "s", "p"), &[(0.3, true)], None, true);
        let fx = &none.blades[0].0;
        assert_eq!((fx.hue_name.as_deref(), fx.hand), (Some("BLUE"), "LEFT"));
    }

    #[test]
    fn a_blade_placed_apart_does_nothing_in_the_world() {
        let own = worn(equipped());
        let mut world = World::new();
        let root = world.spawn_empty().id();
        let apart = DrawnApart {
            layers: RenderLayers::layer(7),
            camera: root,
        };
        let mut commands = world.commands();
        let (blades, points) = place_apart(&mut commands, root, &own.blades, &apart);
        world.flush();
        assert_eq!((blades.len(), points.len()), (2, own.blades.points.len()));
        for blade in &blades {
            let anchor = world.get::<WeaponFxAnchor>(*blade).unwrap();
            assert!(!anchor.saber && !anchor.lit && anchor.active_fx.is_none());
            assert_eq!(world.get::<DrawnApart>(*blade), Some(&apart));
            assert_eq!(world.get::<ChildOf>(*blade).unwrap().parent(), root);
        }
        world.entity_mut(root).despawn();
        assert!(
            blades
                .iter()
                .chain(&points)
                .all(|e| world.get_entity(*e).is_err())
        );
    }

    /// Real sabers from the install, fitted with a bundled hilt by the code
    /// the game runs: the hilt reaches as far as the saber's own at both ends,
    /// or as far as its parts may be scaled,
    /// and every blade colour reaches the blade's effect.
    #[test]
    fn built_hilts_reach_as_far_as_the_installs_own_sabers() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open the install");
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/saber-parts");
        let catalog = Catalog::read([folder]);
        let mut library = viewer::materials::Library::default();
        let mut assets = (Assets::default(), Assets::default(), Assets::default());
        for (model, double) in [
            ("saber_high36_a01_v01", false),
            ("saber_low01_a01_v01", false),
            ("saber_jedilow01_a01_v01", false),
            ("dualsaber_high36_a02_v02", true),
            ("dualsaber_gs03_a01_v02", true),
        ] {
            let path = format!("/resources/art/dynamic/weapon/model/{model}.gr2");
            let fx = Some(("all_lightsaber_dynamic", Some("RED"), "red"));
            let mut part = crate::weapon_assets(
                &install,
                &path,
                "mainhand",
                fx,
                &mut library,
                &mut assets.0,
                &mut assets.1,
                &mut assets.2,
            )
            .expect(model);
            let places = |part: &OutfitPart| -> Vec<Transform> {
                let blades = part.pieces.iter().filter(|p| p.weapon_fx.is_some());
                blades.map(|p| p.transform).collect()
            };
            let before = places(&part);
            let own = own_length(&part, &before, &assets.0).expect("its length");
            let mut hilt = if double {
                Hilt::double("wraith_emitter", "sentinel_shroud", None)
            } else {
                Hilt::single("vanguard_emitter", "rook_shroud", "fusion_pommel")
            };
            hilt.blade = saber_parts::blade::find("green");
            hilt.effect = effect::find(effect::BLADES, "unstable");
            hilt.tuning = effect::find(effect::TUNINGS, "lightning");
            refit(
                &mut part,
                &hilt,
                &catalog,
                &mut assets.0,
                &mut assets.1,
                &mut assets.2,
            )
            .expect(model);
            let after = places(&part);
            let now = own_length(&part, &after, &assets.0).expect("its length");
            println!("{model}: its own hilt {own:.3} m, the built one {now:.3} m");
            // Short parts reach only as far as they may be scaled. The hilt as
            // a whole is as long as the saber's own, and its prongs are the
            // part of it past the blade's start.
            let plain = catalog.layout(&hilt).unwrap();
            let short = (own - plain.length * SCALES.end()).max(0.0);
            let low = plain.blades.get(1).map_or(0.0, |b| b.height);
            let between = (plain.blades[0].height - low) / plain.length;
            let prongs = (own - short) * (1.0 - between);
            assert!(prongs > 0.02, "{model}: these emitters have long prongs");
            assert!(
                (own - short - prongs - now).abs() < 0.006,
                "{model}: {own} m, now {now} m"
            );
            for (a, b) in before.iter().zip(&after) {
                assert!(
                    a.translation.distance(b.translation) < short + prongs + 0.006,
                    "{model}"
                );
            }
            for fx in part.pieces.iter().filter_map(|p| p.weapon_fx.as_ref()) {
                assert_eq!(fx.hue_name.as_deref(), Some("GREEN"));
                assert_eq!(fx.weapon_color, "green");
                let of = |e: Option<&'static effect::Effect>| e.unwrap().file(double);
                assert_eq!(fx.fx_spec, of(hilt.effect));
                assert_eq!(fx.tuning.as_deref(), Some(of(hilt.tuning)));
                assert!(fx.other_hilt);
            }
        }
        for effect in effect::BLADES.iter().chain(effect::TUNINGS) {
            for double in [false, true] {
                let file = effect.file(double);
                assert!(
                    swtor_world::appearance::fx_file_exists(&install, file),
                    "{file}"
                );
            }
        }
        let hues = swtor_combat_data::fx_hue::FxHueTable::load(&install);
        let params = crate::weapon_on_params(true, "RIGHT");
        for colour in &saber_parts::blade::COLOURS {
            let hue = hues.get(colour.hue).expect(colour.hue);
            let fx = swtor_combat_data::fx::resolve_with_hue(
                &install,
                "all_lightsaber_dynamic",
                true,
                &params,
                Some(hue),
            )
            .expect("the blade's effect");
            let hued: Vec<_> = fx.emitters.iter().filter(|e| e.emitter_use_hue).collect();
            assert!(!hued.is_empty() && hued.iter().all(|e| e.hue_ramp.is_some()));
            println!("{}: {:?}", colour.name, hued[0].particle_hues);
        }
    }
}
