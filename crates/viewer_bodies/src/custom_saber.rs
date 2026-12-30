//! Draws the lightsaber a player built in place of the one they have
//! equipped. The equipped saber still decides everything else: how long the
//! hilt is, its sounds, its numbers and where it is stowed, and its blade's
//! colour and effect unless the player picked one.

use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use saber_parts::catalog::{self, Catalog};
use saber_parts::design::{Hilt, Piece};
use saber_parts::finish::{self, FINISHES};
use saber_parts::glb::Picture;
use viewer::materials::CharacterShader;

use crate::{OutfitPart, OutfitPiece};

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

/// A blade's colour as [`crate::WeaponFxSpec`] has it: its `hue_name` and its
/// `weapon_color`.
type BladeColour = (Option<String>, String);

/// The colour the equipped saber of the main hand and the one of the off hand
/// give their blades by themselves.
static OWN_COLOUR: Mutex<[Option<BladeColour>; 2]> = Mutex::new([None, None]);

/// The colour of the blade in one of the player's hands without the one picked
/// for a built hilt: its gradient's name, if it has one, and its plain colour.
/// `None` when no hilt was fitted yet.
pub fn own_colour(off_hand: bool) -> Option<BladeColour> {
    OWN_COLOUR.lock().ok()?[usize::from(off_hand)].clone()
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
    if let Ok(mut own) = OWN_COLOUR.lock() {
        own[usize::from(off_hand)] = part.pieces.iter().find_map(|p| {
            let fx = p.weapon_fx.as_ref()?;
            Some((fx.hue_name.clone(), fx.weapon_color.clone()))
        });
    }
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

/// Takes a picked blade effect or tuning off `hilt` when the install does not
/// have its file, and names it. With such an effect there would be no blade.
fn drop_missing(install: &tor_vfs::Install, hilt: &mut Hilt) -> String {
    let double = hilt.is_double();
    let mut said = String::new();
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
/// has at its origin, stays as far below the blade as the game puts it. A
/// hilt too short to reach the hand that way moves down until it does. A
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
    let top = match blades {
        [one] => {
            // How far below the blade's start the hand is.
            let hand = one.translation.dot(up);
            let low = GRIP.min(layout.length * 0.5);
            one.translation - up * (hand - hand.clamp(low, layout.length - low))
        }
        _ => {
            if up.dot(blades[1].rotation * Vec3::Y) > -0.95 {
                return Err("the equipped weapon's blades are not in one line".into());
            }
            blades[0].translation.midpoint(blades[1].translation) + up * (layout.length * 0.5)
        }
    };
    let foot = top - up * layout.length;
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
        .filter(|p| p.weapon_fx.is_some())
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
        for fx in part.pieces.iter_mut().filter_map(|p| p.weapon_fx.as_mut()) {
            fx.hue_name = Some(colour.hue.to_string());
            fx.weapon_color = swtor_world::appearance::weapon_color_bucket(colour.hue).to_string();
        }
        part.weapon_color = Some(colour.hue.to_string());
    }
    let double = hilt.is_double();
    for fx in part.pieces.iter_mut().filter_map(|p| p.weapon_fx.as_mut()) {
        if let Some(effect) = hilt.effect {
            fx.fx_spec = effect.file(double).to_string();
            fx.other_hilt = true;
        }
        fx.tuning = hilt.tuning.map(|t| t.file(double).to_string());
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
    use crate::WeaponFxSpec;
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
            // Short parts reach only as far as they may be scaled.
            let most = catalog.layout(&hilt).unwrap().length * SCALES.end();
            let short = (own - most).max(0.0);
            assert!(
                (own - short - now).abs() < 0.006,
                "{model}: {own} m, now {now} m"
            );
            for (a, b) in before.iter().zip(&after) {
                assert!(
                    a.translation.distance(b.translation) < short + 0.006,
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
