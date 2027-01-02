//! Character bodies for the OpenHero program: the models, outfits, heads and
//! weapons a character is dressed in, and how those bodies are animated.
//!
//! A unit is dressed from its appearance into a skinned body. The body plays
//! idle and walking clips, blends the gaits by speed and direction, turns
//! its spine and head toward what it looks at, plays cutscene gestures and
//! moves its face to the voice line being spoken. The `driven` module plays
//! the action clips that combat asks for, such as attacks, hits, blocks and
//! deaths, and keeps lightsaber blades and stowed weapons in place.
//!
//! [`BodiesPlugin`] adds the resources the bodies need and puts the body
//! systems in the animation stage, and lip sync in the audio stage.

pub mod action_anim;
pub mod cover_anim;
pub mod custom_saber;
pub mod dismember;
pub mod driven;
pub mod fx;
pub mod held_hits;
pub mod idle_effects;
pub mod jolt;
pub mod own_body;
pub mod placed_idle;
pub mod swing_ways;

use bevy::prelude::*;
use play::EntityId;
use play::camera::Mode;
use play::targeting;
use viewer::tune::Tunable;
use viewer::*;

/// The name the options screen shows for the character made in the
/// character creator.
pub const CREATED_LABEL: &str = "Your character";

/// The longest step a cutscene takes in one frame, in seconds. The
/// timeline and the actors' cutscene clips both step by it, so a long
/// frame (an NPC dressed mid-scene) leaves them together: with the clips on
/// the whole frame and the timeline on this, the Knight's arriving dropship
/// ran ahead of its camera shots and was out of frame when they cut to it.
pub const CUTSCENE_MAX_STEP: f32 = 0.1;

/// Adds the resources the body systems read and write, and the systems.
pub struct BodiesPlugin;

impl Plugin for BodiesPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(LookPreview::from_env())
            .init_resource::<driven::ClipBank>()
            .init_resource::<driven::Asks>()
            .init_resource::<driven::DefeatRagdolls>()
            .init_resource::<driven::PlayerLocked>()
            .init_resource::<driven::Bolts>()
            .init_resource::<driven::CombatSoundQueue>()
            .init_resource::<held_hits::HeldHits>()
            .init_resource::<dismember::Kills>()
            .init_resource::<dismember::Cast>()
            .init_resource::<fx::FxCues>()
            .init_resource::<fx::FxStops>()
            .init_resource::<fx::FxLookStops>()
            .init_resource::<fx::FxCameraShake>()
            .init_resource::<fx::FxAreaWind>()
            .init_resource::<fx::FxSoundQueue>()
            .init_resource::<fx::ActionFxQueue>()
            .init_resource::<ClipClock>()
            .init_resource::<GestureCache>()
            .init_resource::<placed_idle::IdleClips>()
            .init_resource::<idle_effects::RestingNpcs>()
            .init_resource::<idle_effects::IdleEffects>()
            .add_systems(
                Update,
                (
                    watch_look_preview.before(spin).before(animate_bodies),
                    (spin, animate_bodies)
                        .chain()
                        .before(animate_skinned_bodies),
                    attach_drivers.before(animate_skinned_bodies),
                    (
                        placed_idle::play_placed_idles,
                        placed_idle::hold_idle_weapons,
                        idle_effects::play_idle_effects,
                        idle_effects::play_standing_looks,
                    )
                        .chain()
                        .before(animate_skinned_bodies),
                    attach_test_face
                        .run_if(resource_exists::<TestFaceLine>)
                        .before(animate_skinned_bodies),
                    animate_skinned_bodies,
                    update_character_lods.after(animate_skinned_bodies),
                    own_body::cut_head.after(animate_skinned_bodies),
                    (
                        keep_scene_weapons,
                        saber_blades,
                        stow_weapons,
                        holster_weapons,
                        end_hums_of_gone_bodies,
                        wear_holsters,
                    )
                        .chain()
                        .after(animate_skinned_bodies),
                )
                    .in_set(Stage::Animation),
            )
            .add_systems(
                Update,
                (
                    dismember::read_cast,
                    (dismember::mend, dismember::choose)
                        .chain()
                        .before(animate_skinned_bodies),
                    (dismember::dismember, dismember::cool)
                        .chain()
                        .after(animate_skinned_bodies),
                )
                    .in_set(Stage::Animation),
            )
            .add_systems(Update, lip_sync.in_set(Stage::Audio));
        // A body's pieces carry joint attributes from the moment they are spawned,
        // so the pipeline that draws them is the skinned one. Until [`bind_skins`]
        // gives a piece its joints, the mesh instance has no skin and is handed
        // the model-only bind group, which the skinned pipeline rejects: wgpu
        // reports a validation error and Bevy ends the app. A body built in
        // `Update` (the options screen's player model, an area's NPCs) must
        // therefore be bound before that same frame is drawn. PostUpdate runs
        // after every spawn in Update and before the render world extracts.
        app.add_systems(PostUpdate, bind_skins);
    }
}

#[derive(Component)]
pub struct AreaNpc;

/// The spawner record (`spn.…`, `enc.…`) an area NPC's body was made for. Two
/// parts of a story can each place an NPC under one name, and only the record
/// tells their bodies apart.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct NpcSpawner(pub String);

/// How the area placed an NPC's body. An encounter's people share its name and
/// record, and only the slot in here tells which of them this is.
#[derive(Component, Debug, Clone)]
pub struct NpcPlacement(pub viewer::model::Spawner);

/// The size a body is drawn at outside of any effect, 1 being the size of its
/// body type ([`AreaLook::scale`]). A scene that changes an actor's size
/// multiplies this one.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct OwnSize(pub f32);

/// VFS hashes of the models and materials an area NPC was dressed from, so
/// addon hot-reload can respawn only the NPCs whose assets changed.
#[derive(Component, Default, Debug, Clone)]
pub struct NpcAssetHashes(pub std::collections::HashSet<u64>);

fn collect_outfit_hashes(
    outfit: &viewer::appearance::Outfit,
    weapons: Option<&viewer::appearance::WeaponMeshes>,
    weapon_materials: &[String],
) -> std::collections::HashSet<u64> {
    let mut hashes = std::collections::HashSet::new();
    for part in &outfit.parts {
        if !part.mesh.is_empty() {
            hashes.insert(tor_vfs::hash::game_path_hash(&part.mesh));
        }
        for att in &part.attachments {
            if !att.is_empty() {
                hashes.insert(tor_vfs::hash::game_path_hash(att));
            }
        }
        if let Some(mat) = &part.material
            && let Some(path) = fmt_swtor::mat::install_path(mat)
        {
            hashes.insert(tor_vfs::hash::game_path_hash(&path));
        }
        for (_, ov) in &part.overrides {
            if let Some(path) = fmt_swtor::mat::install_path(ov) {
                hashes.insert(tor_vfs::hash::game_path_hash(&path));
            }
        }
    }
    if let Some(w) = weapons {
        for path in [
            w.melee.as_deref(),
            w.melee_offhand.as_deref(),
            w.ranged.as_deref(),
            w.ranged_offhand.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            hashes.insert(tor_vfs::hash::game_path_hash(path));
        }
    }
    for mat_path in weapon_materials {
        hashes.insert(tor_vfs::hash::game_path_hash(mat_path));
    }
    hashes
}

/// Locomotion state for friendly or neutral area NPCs that move without a
/// `sim::Unit` body.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct NpcLocomotion {
    pub moving: bool,
    pub walking: bool,
}

/// Default dressed player character when `OPENHERO_PLAYER` is not set and
/// the character creator has not saved a character yet.
pub const DEFAULT_PLAYER_MODEL: &str = "npc.companion.sith_warrior.vette";

/// The test bodies the options screen can put the player in. Each is built
/// once when an area loads, and the screen shows one at a time.
/// The Foundry's Jedi Knight is there for the animation driver: the record
/// carries a lightsaber, so the saber stance and attacks can be seen.
pub const TEST_PLAYERS: [(&str, &str); 5] = [
    ("Vette", "npc.companion.sith_warrior.vette"),
    ("Kira Carsen", "npc.companion.jedi_knight.kira_carsen"),
    ("Doc", "npc.companion.jedi_knight.doc"),
    ("Scourge", "npc.companion.jedi_knight.scourge"),
    (
        "Foundry Jedi Knight",
        "npc.location.flashpoint.imperial.revan.enemy.foundry_jedi_knight",
    ),
];

pub struct TestSlot {
    pub label: String,
    pub record: String,
    pub body: Option<Entity>,
}

/// What a test body is built from when the options screen first asks for it.
/// The catalog and the animation caches stay, so a later pick does not read
/// the install again.
#[derive(Resource)]
pub struct TestBodyBuilder {
    pub catalog: std::sync::Arc<viewer::talk::PrototypeCatalog>,
    pub sets: std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    pub clip_names: Option<String>,
    pub library: viewer::materials::Library,
}

/// A game model on show, turning slowly.
#[derive(Component)]
pub struct Spin;

/// A gesture clip and the joints its bones drive.
type GestureClip = Option<(std::sync::Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>)>;

/// Lazily loaded cutscene gesture clips keyed by `(animation_folder, action_name)`.
#[derive(Resource, Default)]
pub struct GestureCache {
    pub clips: std::collections::HashMap<(String, String), GestureClip>,
}

/// `OPENHERO_MODEL`: a model's path or 16-hex-digit hash, read from the
/// install (`OPENHERO_GAME_DIR`) and shown on a stand, drawn with a checker
/// texture so bad texture coordinates show. Nothing is stored.
pub fn show_model(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok(spec) = std::env::var("OPENHERO_MODEL") else {
        return;
    };
    match load_model(&spec) {
        Err(e) => game.log.push(format!("model {spec}: {e}")),
        Ok(model) => {
            use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
            let parts = viewer::model::meshes(&model);
            let verts: usize = model.meshes.iter().map(|m| m.vertices.len()).sum();
            let tris: usize = model.meshes.iter().map(|m| m.indices.len() / 3).sum();
            game.log.push(format!(
                "model {spec}: {} meshes, {verts} vertices, {tris} triangles, materials {:?}",
                parts.len(),
                model.materials
            ));
            let size = 256;
            let checker = images.add(Image::new(
                Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                viewer::model::checker(size, 16),
                TextureFormat::Rgba8UnormSrgb,
                bevy::asset::RenderAssetUsages::default(),
            ));
            let material = materials.add(StandardMaterial {
                base_color_texture: Some(checker),
                perceptual_roughness: 0.6,
                ..default()
            });
            // A stand beside the start, the model at chest height above it.
            let at = to_bevy([250, 250, 0]);
            commands.spawn((
                Mesh3d(meshes.add(Cylinder::new(0.4, 1.0))),
                MeshMaterial3d(materials.add(Color::srgb(0.3, 0.3, 0.32))),
                Transform::from_translation(at + Vec3::Y * 0.5),
            ));
            commands
                .spawn((
                    Transform::from_translation(at + Vec3::Y * 1.4),
                    Visibility::Inherited,
                    Spin,
                ))
                .with_children(|c| {
                    for (_, mesh) in parts {
                        c.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material.clone())));
                    }
                });
        }
    }
}

/// A resolved head's meshes and material, ready to attach to a body.
pub struct HeadAssets {
    pub meshes: Vec<Handle<Mesh>>,
    pub material: Handle<StandardMaterial>,
}

/// The file name of an install path, for a log line.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// One assembled slot ready to draw: its meshes, each with the material
/// its own group draws with.
pub struct OutfitPart {
    pub slot: String,
    pub pieces: Vec<OutfitPiece>,
    /// For a held weapon: what kind it is, read from its model's file name.
    pub weapon: Option<swtor_world::clipset::Weapon>,
    /// A melee weapon that is not a lightsaber (a vibrosword, a vibroknife,
    /// an electrostaff): it is holstered on the back, not the hip. Used when
    /// [`OutfitPart::stow`] is absent.
    pub on_back: bool,
    /// Where the weapon's own data stows it.
    pub stow: Option<swtor_world::appearance::WeaponStow>,
    /// For a gun: its `fx_muzzle` point under the hand bone, in metres.
    pub muzzle: Option<Vec3>,
    /// Named weapon attachment points (`fx_saber`, `fx_clash`, `fx_muzzle`, etc.).
    pub weapon_attachments: Vec<(String, Transform)>,
    /// Equipped weapon crystal hue or color bucket, when known.
    pub weapon_color: Option<String>,
}

/// One mesh of a slot before its material is chosen: the Bevy mesh, whether
/// it is weighted to a skeleton, the model's material group its faces belong
/// to, and the skeleton bone indices referenced by its vertices.
#[derive(Clone)]
pub struct PieceMesh {
    pub mesh: Handle<Mesh>,
    /// `false` for a piece no vertex of which is weighted. It is drawn as the
    /// file has it, on the joint its slot names.
    pub has_skin: bool,
    pub group: Option<u32>,
    /// Unique skeleton or cloth joint indices referenced by this piece.
    pub used_bones: Vec<u16>,
    /// `(level, coarsest)` when the source model stores multiple mesh LODs.
    pub lod: Option<(u32, u32)>,
}

fn look_timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_LOOK_TIMING").is_ok())
}

fn look_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_LOOK_TRACE").is_ok())
}

/// Shared cache of skinned non-cloth character part meshes and bound `.clo`
/// cloth definitions, keyed by `(animation_folder, lowercase_path)`, so NPCs
/// wearing the same armour, head, or cloth reuse GPU mesh handles and bound
/// cloth definitions instead of re-reading and re-binding for every spawner.
#[derive(Default)]
pub struct OutfitMeshCache {
    pieces: std::collections::HashMap<(String, String), Vec<PieceMesh>>,
    cloth: std::collections::HashMap<
        (String, String),
        std::sync::Arc<swtor_physics::cloth::BoundCloth>,
    >,
    /// Cloth models' meshes a worker built for the player, each good only
    /// for the joints it was built with ([`cloth_joints`]).
    cloth_pieces: std::collections::HashMap<(String, String), (ClothJoints, Vec<PieceMesh>)>,
    /// Weakly-cached merged meshes keyed by ordered source mesh IDs and skeleton
    /// pointer, so identical NPCs share merged draw calls without leaking freed meshes.
    merged: std::collections::HashMap<MergedMeshKey, (AssetId<Mesh>, Vec<u16>)>,
}

/// What [`cloth_joints`] answers.
type ClothJoints = Vec<Option<usize>>;

/// The joint each of `model`'s bones that the skeleton lacks has in
/// `cloth_at`. A built mesh holds these numbers, and they depend on the cloth
/// worn before it, so the mesh fits another outfit only while they are the
/// same.
fn cloth_joints(
    model: &fmt_swtor::gr2::Model,
    set: &AnimationSet,
    cloth_at: &std::collections::HashMap<String, usize>,
) -> ClothJoints {
    model
        .meshes
        .iter()
        .flat_map(|mesh| &mesh.bones)
        .filter(|bone| set.compiled.index_of(bone).is_none())
        .map(|bone| cloth_at.get(bone).copied())
        .collect()
}

impl OutfitMeshCache {
    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    pub fn cloth_len(&self) -> usize {
        self.cloth.len()
    }

    pub fn mesh_keys(&self) -> std::collections::HashSet<(String, String)> {
        self.pieces.keys().cloned().collect()
    }

    /// Drops all cached outfit meshes and bound cloth definitions so newly
    /// toggled model addons take effect on the next dress pass.
    pub fn clear(&mut self) {
        self.pieces.clear();
        self.cloth.clear();
        self.cloth_pieces.clear();
        self.merged.clear();
    }

    /// Evicts only cached outfit meshes and bound cloth definitions whose
    /// asset path hashes to an entry in `changed`, returning how many entries
    /// were removed.
    pub fn evict_hashes(&mut self, changed: &std::collections::HashSet<u64>) -> usize {
        if changed.is_empty() {
            return 0;
        }
        let matches = |path: &str| {
            let raw = path.strip_suffix("#player").unwrap_or(path);
            changed.contains(&tor_vfs::hash::game_path_hash(raw))
        };
        let before = self.pieces.len() + self.cloth.len() + self.cloth_pieces.len();
        self.pieces.retain(|(_, path), _| !matches(path));
        self.cloth.retain(|(_, path), _| !matches(path));
        self.cloth_pieces.retain(|(_, path), _| !matches(path));
        let after = self.pieces.len() + self.cloth.len() + self.cloth_pieces.len();
        let removed = before.saturating_sub(after);
        if removed > 0 {
            self.merged.clear();
        }
        removed
    }

    /// The meshes a worker built for the cloth model `key`, if they were
    /// built with the joints it has now.
    fn cloth_pieces_for(
        &self,
        key: &(String, String),
        model: &fmt_swtor::gr2::Model,
        set: &AnimationSet,
        cloth_at: &std::collections::HashMap<String, usize>,
    ) -> Option<Vec<PieceMesh>> {
        let (joints, pieces) = self.cloth_pieces.get(key)?;
        (*joints == cloth_joints(model, set, cloth_at)).then(|| pieces.clone())
    }
}

/// A single CPU-built mesh piece ready to upload to `Assets<Mesh>`.
#[derive(Clone)]
pub struct PreparedMesh {
    pub mesh: Mesh,
    pub has_skin: bool,
    pub group: Option<u32>,
    pub used_bones: Vec<u16>,
    pub lod: Option<(u32, u32)>,
}

/// One CPU-prepared mesh source or weapon piece inside [`PreparedOutfitPart`].
pub enum PreparedPiece {
    /// Non-cloth model whose `(animation_folder, lower_path)` key was already in
    /// `cached_mesh_keys`, so the worker skipped `.gr2` parsing and mesh building.
    Cached {
        cache_key: (String, String),
        raw_path: String,
        npc_head: bool,
    },
    /// Worker-built outfit mesh pieces (already tangent-generated with skinned
    /// bounds when skinned), ready for `Assets<Mesh>` and optional insertion into
    /// [`OutfitMeshCache`].
    Built {
        cache_key: Option<(String, String)>,
        meshes: Vec<PreparedMesh>,
    },
    /// Worker-built weapon mesh or lightsaber FX anchor.
    Weapon {
        mesh: Option<Mesh>,
        /// The install path of the mesh's own material.
        material: Option<String>,
        weapon_fx: Option<WeaponFxSpec>,
        transform: Transform,
    },
}

/// One outfit slot or held weapon prepared off the main thread.
pub struct PreparedOutfitPart {
    pub slot: String,
    pub outfit_part_index: Option<usize>,
    pub weapon: Option<swtor_world::clipset::Weapon>,
    pub on_back: bool,
    pub stow: Option<swtor_world::appearance::WeaponStow>,
    pub muzzle: Option<Vec3>,
    /// A weapon's named points, as [`OutfitPart::weapon_attachments`] has them.
    pub weapon_attachments: Vec<(String, Transform)>,
    pub weapon_model_name: Option<String>,
    /// The hue of a gun's bolts.
    pub weapon_color: Option<String>,
    pub pieces: Vec<PreparedPiece>,
}

/// One cloth model's bound simulation and joint indices prepared off the main thread.
pub struct PreparedClothPiece {
    pub joints: Vec<usize>,
    pub sim: swtor_physics::cloth::ClothInstance,
}

/// Worker-built NPC geometry, skinned meshes, cloth simulations, and weapon
/// meshes ready for main-thread material resolution and ECS attachment.
pub struct PreparedNpcGeometry {
    pub body_type: String,
    pub set: std::sync::Arc<AnimationSet>,
    pub parts: Vec<PreparedOutfitPart>,
    pub cloth: Vec<PreparedClothPiece>,
    pub cloth_inverse_binds: Vec<fmt_swtor::gr2::Mat4>,
    pub notes: Vec<String>,
}

/// Weapon `.fxspec` metadata attached to a hilt's `fx_saber` point.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponFxSpec {
    pub fx_spec: String,
    pub hue_name: Option<String>,
    pub weapon_color: String,
    pub hand: &'static str,
    /// The attachment the anchor is at, such as `fx_saber_01`. Empty for a
    /// weapon without a blade, whose anchor stands for the whole weapon.
    pub point: String,
    /// Whether it is a lightsaber's main blade.
    pub saber: bool,
    /// Whether `fx_spec` was made for another hilt than the one it is on. What
    /// it lights up on its own hilt is then left out.
    pub other_hilt: bool,
    /// The effect of a weapon tuning, which plays around the blade's own.
    pub tuning: Option<String>,
}

impl WeaponFxSpec {
    /// Whether it belongs to a blade or a guard, and not to a whole weapon.
    pub fn on_blade(&self) -> bool {
        !self.point.is_empty()
    }
}

/// One mesh (or weapon FX anchor) of a slot, ready to draw.
pub struct OutfitPiece {
    /// For a weapon with an `.fxspec` (such as `all_lightsaber_dynamic`): the
    /// effect spec, hue name, color bucket, and hand at the `fx_saber` anchor.
    pub weapon_fx: Option<WeaponFxSpec>,
    pub mesh: Option<Handle<Mesh>>,
    /// `false` for a piece no vertex of which is weighted. It is drawn as the
    /// file has it, on the joint its slot names.
    pub has_skin: bool,
    /// Unique skeleton or cloth joint indices referenced by this piece.
    pub used_bones: Vec<u16>,
    /// `(level, coarsest)` when the source model stores multiple mesh LODs.
    pub lod: Option<(u32, u32)>,
    pub material: Handle<StandardMaterial>,
    pub is_eye: bool,
    pub shader: Option<viewer::materials::CharacterShader>,
    pub palette: Option<viewer::materials::CharacterPalette>,
    /// Where the piece sits under its joint. A weapon turns onto the body's
    /// barrel axis; a blade sits at the hilt's emitter.
    pub transform: Transform,
}

/// The slots the game paints with a character's own skin colour. A head's
/// colour map is painted in one neutral tone and the game puts the chosen
/// skin over it; so are the bare hands.
pub const SKIN_SLOTS: [&str; 2] = ["head", "hand"];

/// The slots a look draws a held weapon from, when its record names one.
/// `mainhand` and `offhand` are a look's own slots; `ranged` is the gun an
/// equipment list names, which also hangs from the right hand.
pub const WEAPON_SLOTS: [&str; 3] = ["mainhand", "offhand", "ranged"];

/// Whether there is more to draw than the weapons a character holds. A
/// character without any other mesh would be a weapon in the air.
fn has_body(parts: &[OutfitPart]) -> bool {
    parts.iter().any(|part| {
        !WEAPON_SLOTS.contains(&part.slot.as_str())
            && part.pieces.iter().any(|piece| piece.mesh.is_some())
    })
}

/// Notes in the log that the look of `spawner` gives no body, with the slots
/// that could not be read.
fn note_no_body(
    game: &mut Game,
    spawner: &viewer::model::Spawner,
    outfit: &viewer::appearance::Outfit,
) {
    let line = format!("look {}: no part of the body could be drawn", spawner.name);
    bevy::log::warn!(
        "{line} ({}, body {}, not found: {:?})",
        spawner.fqn,
        outfit.body_type,
        outfit.unresolved
    );
    game.log.push(line);
}

/// A whole look read from the install, and the slots that could not be
/// read, named rather than dropped.
pub struct OutfitAssets {
    pub parts: Vec<OutfitPart>,
    pub notes: Vec<String>,
    /// Each cloth model's bound `.clo` definition and its joint indices.
    pub cloth: Vec<ClothPiece>,
    /// The inverse bind matrix (in metres) of every cloth joint, appended after the skeleton's.
    pub cloth_inverse_binds: Vec<fmt_swtor::gr2::Mat4>,
}

/// A cloth model's bound definition and the joint each cloth bone was given in
/// the body's joint list. A name two models share keeps one joint.
pub struct ClothPiece {
    pub joints: Vec<usize>,
    pub cloth: swtor_physics::cloth::BoundCloth,
}

/// Reads the `.clo` beside a cloth model and binds it to `skeleton`, adding
/// its cloth bones to the body's joint list. A model that is not cloth, or a
/// file that cannot be read, leaves the look as it was and says why.
#[allow(clippy::too_many_arguments)]
pub fn take_cloth(
    model: &fmt_swtor::gr2::Model,
    path: &str,
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    skeleton: &fmt_swtor::gr2::Model,
    joints_at: &mut std::collections::HashMap<String, usize>,
    inverse_binds: &mut Vec<fmt_swtor::gr2::Mat4>,
    pieces: &mut Vec<ClothPiece>,
    notes: &mut Vec<String>,
) {
    take_cloth_with(
        model,
        path,
        read,
        None,
        skeleton,
        "",
        None,
        joints_at,
        inverse_binds,
        pieces,
        notes,
    );
}

#[allow(clippy::too_many_arguments)]
fn take_cloth_with(
    model: &fmt_swtor::gr2::Model,
    path: &str,
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    prefetched_cloth: Option<&fmt_swtor::clo::Cloth>,
    skeleton: &fmt_swtor::gr2::Model,
    rig: &str,
    cloth_cache: Option<
        &mut std::collections::HashMap<
            (String, String),
            std::sync::Arc<swtor_physics::cloth::BoundCloth>,
        >,
    >,
    joints_at: &mut std::collections::HashMap<String, usize>,
    inverse_binds: &mut Vec<fmt_swtor::gr2::Mat4>,
    pieces: &mut Vec<ClothPiece>,
    notes: &mut Vec<String>,
) {
    if model.kind != fmt_swtor::gr2::Kind::Cloth {
        return;
    }
    let Some(clo_path) = path
        .strip_suffix(".gr2")
        .or_else(|| path.strip_suffix(".GR2"))
        .map(|stem| format!("{stem}.clo"))
    else {
        notes.push(format!("{path}: a cloth model with no .clo path"));
        return;
    };
    let cache_key = (rig.to_string(), clo_path.to_ascii_lowercase());
    let bound = if let Some(cached) = cloth_cache.as_ref().and_then(|cache| cache.get(&cache_key)) {
        (**cached).clone()
    } else {
        let parsed;
        let file = if let Some(file) = prefetched_cloth {
            file
        } else {
            let bytes = match read(&clo_path) {
                Ok(bytes) => bytes,
                Err(e) => {
                    notes.push(format!("{clo_path}: {e}"));
                    return;
                }
            };
            parsed = match fmt_swtor::clo::read(&bytes) {
                Ok(file) => file,
                Err(e) => {
                    notes.push(format!("{clo_path}: {e}"));
                    return;
                }
            };
            &parsed
        };
        let bound = match swtor_physics::cloth::bind(file, skeleton) {
            Ok(bound) => bound,
            Err(e) => {
                notes.push(format!("{clo_path}: {e}"));
                return;
            }
        };
        if let Some(cache) = cloth_cache {
            cache.insert(cache_key, std::sync::Arc::new(bound.clone()));
        }
        bound
    };
    let mut joints = Vec::with_capacity(bound.attached_bones.len());
    for bone in &bound.attached_bones {
        if let Some(&at) = joints_at.get(&bone.name) {
            joints.push(at);
            continue;
        }
        let at = skeleton.skeleton.len() + inverse_binds.len();
        joints_at.insert(bone.name.clone(), at);
        inverse_binds.push(bone.inverse_bind_metres);
        joints.push(at);
    }
    pieces.push(ClothPiece {
        joints,
        cloth: bound,
    });
}

/// Whether a part is an NPC's own head (`head_nautolan_bfa_non_a01`):
/// player heads are `_pc_` or named for a species' look, NPC heads `_non_`.
fn is_npc_head(slot: &str, mesh: &str) -> bool {
    slot == "head"
        && mesh
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|file| file.to_ascii_lowercase().contains("_non_"))
}

/// An NPC's head hangs its head-tails from the chest and collar of the
/// body it was made on, and its owner's poses keep the head over that
/// chest. Worn by the player (the creator's poses turn the head across the
/// chest, and another body's chest sits elsewhere) the tails bend and sink
/// into the body, so they follow the upper neck instead: at rest nothing
/// moves, and posed they keep the shape they were made in.
fn tails_follow_the_neck(model: &mut fmt_swtor::gr2::Model) {
    const CHEST: [&str; 5] = ["Chest", "Chest1", "Chest2", "LeftCollar", "RightCollar"];
    for mesh in &mut model.meshes {
        for bone in &mut mesh.bones {
            if CHEST.iter().any(|c| bone.eq_ignore_ascii_case(c)) {
                *bone = "Neck1".into();
            }
        }
    }
}

/// Whether a slot's parts belong on the skeleton's head joint: the head, the
/// helmet or mask over it, the hair, and the paint on it. Everything else is
/// authored around the body's origin.
pub fn is_head_part(slot: &str) -> bool {
    matches!(
        slot,
        "head"
            | "face"
            | "facehair"
            | "beard"
            | "cybernetics"
            | "hair"
            | "eyes"
            | "eyecolor"
            | "facepaint"
            | "complexion"
    )
}

/// Every part of `outfit` read from the player's install: each slot's own
/// mesh and attachment models, with the material its index named (decoded
/// here, never stored). A slot that cannot be read is named in `notes`
/// rather than dropped.
// One outfit's job: the install, the record's look, and the asset collections
// it fills.
#[allow(clippy::too_many_arguments)]
pub fn outfit_assets(
    install: &tor_vfs::Install,
    outfit: &viewer::appearance::Outfit,
    set: &AnimationSet,
    skin: Option<[u8; 3]>,
    skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    dyes: &std::collections::HashMap<String, viewer::materials::Dye>,
    face: &viewer::materials::FaceLayers,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> OutfitAssets {
    let mut cache = OutfitMeshCache::default();
    outfit_assets_cached(
        install,
        outfit,
        set,
        skin,
        skin_palette,
        dyes,
        face,
        library,
        &mut cache,
        meshes,
        materials,
        images,
    )
}

/// Whether a model group is the part's bare skin: it wears the head's skin
/// material, or takes the character's skin colour, or both. A piece with no
/// group of its own is the model's first.
pub fn is_skin_group(part: &viewer::appearance::Part, group: Option<u32>) -> bool {
    let group = Some(group.unwrap_or(0));
    part.skin_group
        .is_some_and(|skin| skin.material == group || skin.hue == group)
}

/// Whether a bare-skin group takes the character's skin colour.
fn is_skin_hue_group(part: &viewer::appearance::Part, group: Option<u32>) -> bool {
    part.skin_group
        .is_some_and(|skin| skin.hue == Some(group.unwrap_or(0)))
}

/// Same as [`outfit_assets`], reusing skinned non-cloth part meshes across
/// NPCs via `mesh_cache`.
#[allow(clippy::too_many_arguments)]
pub fn outfit_assets_cached(
    install: &tor_vfs::Install,
    outfit: &viewer::appearance::Outfit,
    set: &AnimationSet,
    skin: Option<[u8; 3]>,
    skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    dyes: &std::collections::HashMap<String, viewer::materials::Dye>,
    face: &viewer::materials::FaceLayers,
    library: &mut viewer::materials::Library,
    mesh_cache: &mut OutfitMeshCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> OutfitAssets {
    outfit_assets_cached_with_models(
        install,
        outfit,
        set,
        skin,
        skin_palette,
        dyes,
        face,
        None,
        library,
        mesh_cache,
        meshes,
        materials,
        images,
    )
}

#[allow(clippy::too_many_arguments)]
fn outfit_assets_cached_with_models(
    install: &tor_vfs::Install,
    outfit: &viewer::appearance::Outfit,
    set: &AnimationSet,
    skin: Option<[u8; 3]>,
    skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    dyes: &std::collections::HashMap<String, viewer::materials::Dye>,
    face: &viewer::materials::FaceLayers,
    prefetched_models: Option<&std::collections::HashMap<String, std::sync::Arc<PrefetchedGr2>>>,
    library: &mut viewer::materials::Library,
    mesh_cache: &mut OutfitMeshCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> OutfitAssets {
    let read = |path: &str| -> Result<Vec<u8>, String> {
        install
            .read(path)
            .ok_or_else(|| format!("{} is not in the install", file_name(path)))?
            .map(|bytes| bytes.to_vec())
            .map_err(|e| e.to_string())
    };
    // `OPENHERO_LOOK_TIMING=1` splits a look's build into its geometry and
    // its materials, which are the two halves worth cutting differently.
    let timing = look_timing();
    let (mut mesh_ms, mut material_ms) = (0.0f64, 0.0f64);
    let mut untextured: Option<Handle<StandardMaterial>> = None;
    let mut assets = OutfitAssets {
        parts: vec![],
        notes: vec![],
        cloth: vec![],
        cloth_inverse_binds: vec![],
    };
    let mut cloth_at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for part in &outfit.parts {
        // An implant, and some beards, are only their attachments: their
        // part has no base model of its own.
        let mut shapes = if part.mesh.is_empty() {
            vec![]
        } else {
            let npc_head = outfit.player && is_npc_head(&part.slot, &part.mesh);
            let mut cache_key = (set.rig.clone(), part.mesh.to_ascii_lowercase());
            if npc_head {
                cache_key.1.push_str("#player");
            }
            if let Some(cached) = mesh_cache.pieces.get(&cache_key) {
                cached.clone()
            } else {
                let mut owned_model;
                let (model_ref, prefetched_cloth): (
                    &fmt_swtor::gr2::Model,
                    Option<&fmt_swtor::clo::Cloth>,
                ) = if let Some(prefetched) =
                    prefetched_models.and_then(|map| map.get(&part.mesh.to_ascii_lowercase()))
                {
                    if npc_head {
                        owned_model = prefetched.model.clone();
                        tails_follow_the_neck(&mut owned_model);
                        (&owned_model, prefetched.cloth.as_ref())
                    } else {
                        (&prefetched.model, prefetched.cloth.as_ref())
                    }
                } else {
                    owned_model = match read(&part.mesh)
                        .and_then(|bytes| fmt_swtor::gr2::read(&bytes).map_err(|e| e.to_string()))
                    {
                        Ok(model) => model,
                        Err(e) => {
                            assets.notes.push(format!("{}: {e}", part.slot));
                            continue;
                        }
                    };
                    if npc_head {
                        tails_follow_the_neck(&mut owned_model);
                    }
                    (&owned_model, None)
                };
                let is_cloth = model_ref.kind == fmt_swtor::gr2::Kind::Cloth;
                take_cloth_with(
                    model_ref,
                    &part.mesh,
                    &read,
                    prefetched_cloth,
                    &set.skeleton,
                    &set.rig,
                    Some(&mut mesh_cache.cloth),
                    &mut cloth_at,
                    &mut assets.cloth_inverse_binds,
                    &mut assets.cloth,
                    &mut assets.notes,
                );
                let at = std::time::Instant::now();
                let pieces = mesh_cache
                    .cloth_pieces_for(&cache_key, model_ref, set, &cloth_at)
                    .unwrap_or_else(|| skinned_pieces(model_ref, set, meshes, &cloth_at));
                mesh_ms += at.elapsed().as_secs_f64() * 1000.0;
                if !is_cloth {
                    mesh_cache.pieces.insert(cache_key, pieces.clone());
                }
                pieces
            }
        };
        for attachment in &part.attachments {
            let cache_key = (set.rig.clone(), attachment.to_ascii_lowercase());
            if let Some(cached) = mesh_cache.pieces.get(&cache_key) {
                shapes.extend(cached.clone());
                continue;
            }
            let parsed_model;
            let (model_ref, prefetched_cloth): (
                &fmt_swtor::gr2::Model,
                Option<&fmt_swtor::clo::Cloth>,
            ) = if let Some(prefetched) =
                prefetched_models.and_then(|map| map.get(&attachment.to_ascii_lowercase()))
            {
                (&prefetched.model, prefetched.cloth.as_ref())
            } else {
                let Ok(bytes) = read(attachment) else {
                    continue;
                };
                let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
                    continue;
                };
                parsed_model = model;
                (&parsed_model, None)
            };
            let is_cloth = model_ref.kind == fmt_swtor::gr2::Kind::Cloth;
            take_cloth_with(
                model_ref,
                attachment,
                &read,
                prefetched_cloth,
                &set.skeleton,
                &set.rig,
                Some(&mut mesh_cache.cloth),
                &mut cloth_at,
                &mut assets.cloth_inverse_binds,
                &mut assets.cloth,
                &mut assets.notes,
            );
            let pieces = mesh_cache
                .cloth_pieces_for(&cache_key, model_ref, set, &cloth_at)
                .unwrap_or_else(|| skinned_pieces(model_ref, set, meshes, &cloth_at));
            if !is_cloth {
                mesh_cache.pieces.insert(cache_key, pieces.clone());
            }
            shapes.extend(pieces);
        }
        if shapes.is_empty() {
            assets.notes.push(format!(
                "{}: {} has no meshes",
                part.slot,
                file_name(&part.mesh)
            ));
            continue;
        }
        assets.parts.push(dress_part_shapes(
            install,
            part,
            shapes,
            skin,
            skin_palette,
            dyes,
            face,
            library,
            materials,
            images,
            &mut untextured,
            &mut material_ms,
        ));
    }
    if timing {
        eprintln!("look build: geometry {mesh_ms:.0} ms, materials {material_ms:.0} ms");
    }
    assets
}

/// Returns true when a `hair`-slot part belongs to a Twi'lek lekku mesh or
/// material, whose `Garment` palette 1 masks the lekku skin rather than hair.
fn is_twilek_hair_slot(slot: &str, mesh: &str, mat_path: &str) -> bool {
    slot == "hair"
        && (mesh.to_ascii_lowercase().contains("twilek")
            || mat_path.to_ascii_lowercase().contains("twilek"))
}

/// Builds a `Garment` dye that paints palette 1 of a Twi'lek lekku material
/// with the character's skin colour or authored `SurfacePalette`.
fn twilek_lekku_dye(
    skin: Option<[u8; 3]>,
    skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    hair_dye: Option<viewer::materials::Dye>,
) -> Option<viewer::materials::Dye> {
    if let Some(pal) = skin_palette {
        let primary = skin.unwrap_or([255, 255, 255]);
        let secondary = hair_dye.map_or(primary, |d| d.1);
        let pal2 = hair_dye.and_then(|d| d.palettes()).map_or(pal, |p| p[1]);
        return Some(viewer::materials::Dye::with_palettes(
            primary,
            secondary,
            Some([pal, pal2]),
        ));
    }
    skin.map(|rgb| {
        let secondary = hair_dye.map_or(rgb, |d| d.1);
        viewer::materials::Dye::colours(rgb, secondary)
    })
}

#[allow(clippy::too_many_arguments)]
fn dress_part_shapes(
    install: &tor_vfs::Install,
    part: &viewer::appearance::Part,
    shapes: Vec<PieceMesh>,
    skin: Option<[u8; 3]>,
    skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    dyes: &std::collections::HashMap<String, viewer::materials::Dye>,
    face: &viewer::materials::FaceLayers,
    library: &mut viewer::materials::Library,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    untextured: &mut Option<Handle<StandardMaterial>>,
    material_ms: &mut f64,
) -> OutfitPart {
    // A record's garment slot names two dye hues, and a head and bare
    // hand take the character's own skin. Both are read the way the look
    // tool reads them, so an NPC here wears the colours the look tool
    // previews.
    let is_hair_slot = part.slot == "hair"
        || part.slot == "beard"
        || (part.slot == "facehair"
            && !part.mesh.to_ascii_lowercase().contains("cyber")
            && !part
                .material
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("cyber"));
    let part_dye = if is_hair_slot {
        None
    } else {
        dyes.get(&part.slot).copied()
    };
    let eye_dye = dyes.get("eyes").copied();
    let part_hair = is_hair_slot.then(|| dyes.get("hair").copied()).flatten();
    let takes_slot_skin = SKIN_SLOTS.contains(&part.slot.as_str()) || part.slot == "hair";
    let part_skin = skin.filter(|_| takes_slot_skin);
    let part_skin_palette = skin_palette.filter(|_| takes_slot_skin);
    let mut pieces = Vec::with_capacity(shapes.len());
    for shape in shapes {
        // A model's groups do not all draw alike: a head's eyeballs are
        // its second group, and its index swaps the eye material in.
        let path = viewer::appearance::chosen_material(
            shape.group,
            &part.overrides,
            part.material.as_deref(),
        );
        // A garment's bare-skin group (a revealing top's arms, a bare
        // foot) wears the head's skin material in the character's skin.
        let bare = is_skin_group(part, shape.group);
        // A few models name another group for the skin colour than for the
        // skin material.
        let coloured = is_skin_hue_group(part, shape.group);
        // The skin paints the character's own skin map, not a material
        // the index swaps in: a head's eyes keep their eye texture.
        let is_part_skin = path == part.material.as_deref();
        let skin_here = if bare {
            skin.filter(|_| coloured)
        } else {
            is_part_skin.then_some(part_skin).flatten()
        };
        let skin_palette_here = if bare {
            skin_palette.filter(|_| coloured)
        } else {
            is_part_skin.then_some(part_skin_palette).flatten()
        };
        // A head's eyeball group takes the record's eye colour.
        let is_eye = part.slot == "head" && path != part.material.as_deref();
        let dye = if is_eye {
            eye_dye
        } else if bare {
            None
        } else if path.is_some_and(|p| is_twilek_hair_slot(&part.slot, &part.mesh, p)) {
            twilek_lekku_dye(skin, skin_palette, part_hair).or(part_dye)
        } else {
            part_dye
        };
        let material_at = std::time::Instant::now();
        let material = path
            .and_then(|path| {
                // Only the head's own skin wears the face's paint.
                let face_here = (part.slot == "head"
                    && (skin_here.is_some() || skin_palette_here.is_some()))
                .then_some(face);
                library.at_dressed(
                    install,
                    path,
                    viewer::materials::Dress {
                        dye,
                        skin: skin_here,
                        skin_palette: skin_palette_here,
                        hair: part_hair,
                        face: face_here,
                        skin_by_shader: part.slot == "hair",
                    },
                    materials,
                    images,
                )
            })
            .unwrap_or_else(|| {
                untextured
                    .get_or_insert_with(|| {
                        materials.add(StandardMaterial {
                            base_color: Color::srgb(0.62, 0.5, 0.44),
                            perceptual_roughness: 0.75,
                            ..default()
                        })
                    })
                    .clone()
            });
        *material_ms += material_at.elapsed().as_secs_f64() * 1000.0;
        let shader = library.character_shader(&material);
        let palette = library.character_palette(&material);
        pieces.push(OutfitPiece {
            weapon_fx: None,
            mesh: Some(shape.mesh),
            has_skin: shape.has_skin,
            used_bones: shape.used_bones,
            lod: shape.lod,
            material,
            is_eye,
            shader,
            palette,
            transform: Transform::default(),
        });
    }
    OutfitPart {
        weapon: None,
        on_back: false,
        stow: None,
        muzzle: None,
        weapon_attachments: Vec::new(),
        weapon_color: None,
        slot: part.slot.clone(),
        pieces,
    }
}

/// The pieces of a held weapon, read from the model its equipment item names.
/// The model's own material gives it the weapon's textures; a material the
/// install lacks leaves a plain dark metal.
// One weapon's job: the install, the item's model, and the asset collections
// it fills.
fn parse_weapon_turn_env(var: &str) -> Quat {
    std::env::var(var)
        .ok()
        .and_then(|v| {
            let d: Vec<f32> = v
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            (d.len() == 3).then(|| {
                Quat::from_euler(
                    EulerRot::ZYX,
                    d[2].to_radians(),
                    d[1].to_radians(),
                    d[0].to_radians(),
                )
            })
        })
        .unwrap_or(Quat::IDENTITY)
}

#[allow(clippy::too_many_arguments)]
pub fn weapon_assets(
    install: &tor_vfs::Install,
    path: &str,
    slot: &str,
    weapon_fx: Option<(&str, Option<&str>, &str)>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<OutfitPart> {
    weapon_assets_with_model(
        install, path, slot, weapon_fx, None, library, meshes, materials, images,
    )
}

fn weapon_turn_for_slot(slot: &str) -> Quat {
    if slot == "ranged" {
        static GUN_TURN: std::sync::OnceLock<Quat> = std::sync::OnceLock::new();
        *GUN_TURN.get_or_init(|| parse_weapon_turn_env("OPENHERO_GUN_TURN"))
    } else {
        static WEAPON_TURN: std::sync::OnceLock<Quat> = std::sync::OnceLock::new();
        *WEAPON_TURN.get_or_init(|| parse_weapon_turn_env("OPENHERO_WEAPON_TURN"))
    }
}

/// Which way the blade at `fx_saber{suffix}` points, in the model's space.
///
/// The blade's own point has the line it stands on. Some of those points are
/// turned end for end, so `fx_clash{suffix}`, which is up the blade, tells
/// which end is up. A few clash points are wrong themselves: one is beside its
/// blade, and one is at the far end of the hilt. The two blades of a double
/// hilt that would come out the same way so go by their own points instead.
pub fn blade_way(model: &fmt_swtor::gr2::Model, suffix: &str) -> Vec3 {
    let point = |name: String| {
        model
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&name))
            .map(|a| Mat4::from_cols_array(&a.matrix))
    };
    // By the point's own turn, and with the end that the clash point tells.
    let ways = |suffix: &str| {
        let at = point(format!("fx_saber{suffix}"))?;
        let turned = at.y_axis.truncate().normalize_or_zero();
        let clash = point(format!("fx_clash{suffix}")).map_or(Vec3::ZERO, |c| {
            (c.w_axis - at.w_axis).truncate().normalize_or_zero()
        });
        Some(if turned == Vec3::ZERO {
            (clash, clash)
        } else if clash.dot(turned) < 0.0 {
            (turned, -turned)
        } else {
            (turned, turned)
        })
    };
    let Some((turned, way)) = ways(suffix) else {
        return Vec3::ZERO;
    };
    let other = match suffix {
        "_01" => ways("_02"),
        "_02" => ways("_01"),
        _ => None,
    };
    match other {
        Some((other_turned, other_way))
            if way.dot(other_way) > 0.9 && turned.dot(other_turned) < -0.9 =>
        {
            turned
        }
        _ => way,
    }
}

/// The named points of a weapon's model (`fx_saber`, `fx_clash`, `fx_muzzle`),
/// each in the space of the hand that holds it.
fn weapon_attachments(model: &fmt_swtor::gr2::Model, turn: Quat) -> Vec<(String, Transform)> {
    model
        .attachments
        .iter()
        .filter(|a| !a.name.trim().is_empty())
        .map(|a| {
            let m = a.matrix;
            let pos = turn * Vec3::new(m[12], m[13], m[14]) * viewer::model::GR2_TO_METRES;
            let rot = if a.name.eq_ignore_ascii_case("fx_saber")
                || a.name.to_ascii_lowercase().starts_with("fx_saber_")
            {
                let from = Vec3::new(m[12], m[13], m[14]);
                let suffix = a.name.get("fx_saber".len()..).unwrap_or("");
                let clash = format!("fx_clash{suffix}");
                let axis = model
                    .attachments
                    .iter()
                    .find(|other| other.name.eq_ignore_ascii_case(&clash))
                    .map(|other| {
                        Vec3::new(other.matrix[12], other.matrix[13], other.matrix[14]) - from
                    })
                    .unwrap_or_else(|| Vec3::new(m[4], m[5], m[6]));
                let axis = (turn * axis).normalize_or_zero();
                if axis.length_squared() >= 0.5 {
                    Quat::from_rotation_arc(Vec3::Y, axis)
                } else {
                    turn
                }
            } else {
                let basis = Mat3::from_cols(
                    Vec3::new(m[0], m[1], m[2]).normalize_or(Vec3::X),
                    Vec3::new(m[4], m[5], m[6]).normalize_or(Vec3::Y),
                    Vec3::new(m[8], m[9], m[10]).normalize_or(Vec3::Z),
                );
                let q = Quat::from_mat3(&basis);
                if q.is_finite() { turn * q } else { turn }
            };
            (
                a.name.trim().to_ascii_lowercase(),
                Transform {
                    translation: pos,
                    rotation: rot,
                    scale: Vec3::ONE,
                },
            )
        })
        .collect()
}

/// What drives a weapon's effect, and where: once at every blade and guard
/// (`fx_saber`, `fx_saber_01`). A weapon without such a point, as a gun is, has
/// one for the whole weapon.
fn weapon_anchors(
    path: &str,
    slot: &str,
    weapon_fx: Option<(&str, Option<&str>, &str)>,
    model: &fmt_swtor::gr2::Model,
    turn: Quat,
) -> Vec<(WeaponFxSpec, Transform)> {
    let Some((fx_spec, hue_name, weapon_color)) = weapon_fx else {
        return Vec::new();
    };
    let anchor = |point: String, saber: bool| WeaponFxSpec {
        fx_spec: fx_spec.to_string(),
        hue_name: hue_name.map(str::to_string),
        weapon_color: weapon_color.to_string(),
        hand: driven::hand_of(slot),
        point,
        saber,
        other_hilt: false,
        tuning: None,
    };
    let lightsaber = driven::is_lightsaber(Some(path), fx_spec);
    let mut anchors = Vec::new();
    for attachment in &model.attachments {
        let lower_name = attachment.name.to_ascii_lowercase();
        let Some(suffix) = lower_name.strip_prefix("fx_saber") else {
            continue;
        };
        if !suffix.is_empty() && !suffix.starts_with('_') {
            continue;
        }
        let matrix = attachment.matrix;
        let from = Vec3::new(matrix[12], matrix[13], matrix[14]);
        let axis = turn * blade_way(model, suffix);
        if axis.length_squared() < 0.5 {
            continue;
        }
        let saber = lightsaber && !lower_name.contains("guard");
        anchors.push((
            anchor(lower_name, saber),
            Transform {
                translation: turn * from * viewer::model::GR2_TO_METRES,
                rotation: Quat::from_rotation_arc(Vec3::Y, axis),
                scale: Vec3::ONE,
            },
        ));
    }
    if anchors.is_empty() {
        anchors.push((anchor(String::new(), false), Transform::from_rotation(turn)));
    }
    anchors
}

/// The meshes of a weapon, each with the install path of its own material. A
/// mesh that names none has the model's first.
fn weapon_meshes(model: &fmt_swtor::gr2::Model) -> Vec<(Option<String>, Mesh)> {
    viewer::model::submeshes(model)
        .into_iter()
        .map(|part| {
            let name = part.material.as_ref().or(model.materials.first());
            let material = name.and_then(|name| fmt_swtor::mat::install_path(name));
            (material, part.mesh)
        })
        .collect()
}

/// The material of one mesh of a weapon. One that the install lacks is a plain
/// dark metal.
fn weapon_material(
    install: &tor_vfs::Install,
    path: Option<&str>,
    plain: &mut Option<Handle<StandardMaterial>>,
    library: &mut viewer::materials::Library,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Handle<StandardMaterial> {
    path.and_then(|path| library.at(install, path, materials, images))
        .unwrap_or_else(|| {
            plain
                .get_or_insert_with(|| {
                    materials.add(StandardMaterial {
                        base_color: Color::srgb(0.16, 0.16, 0.18),
                        metallic: 0.7,
                        perceptual_roughness: 0.4,
                        ..default()
                    })
                })
                .clone()
        })
}

/// One weapon that a body carries, as its record or its items name it.
struct HeldWeapon<'a> {
    /// `mainhand`, `offhand` or `ranged`.
    slot: &'static str,
    path: &'a str,
    /// Its effect, the name of its hue and its plain colour.
    fx: Option<(&'a str, Option<&'a str>, &'a str)>,
    /// Whether it is in one of the two ranged slots.
    ranged: bool,
    stow: Option<&'a swtor_world::appearance::WeaponStow>,
}

/// The weapons a body carries, in the order [`attach_outfit`] expects them:
/// the melee weapons before the guns, and the main hand before the off hand.
fn held_weapons(
    weapons: &swtor_world::appearance::WeaponMeshes,
    player: bool,
) -> Vec<HeldWeapon<'_>> {
    fn gun<'a>(
        spec: &'a Option<String>,
        hue: &'a Option<String>,
    ) -> Option<(&'a str, Option<&'a str>, &'a str)> {
        let hue = hue.as_deref();
        let colour = hue.map_or("blue", swtor_world::appearance::weapon_color_bucket);
        Some((spec.as_deref()?, hue, colour))
    }
    let main_gun = gun(&weapons.ranged_fx_spec, &weapons.ranged_fx_hue);
    let off_gun = gun(
        &weapons.ranged_offhand_fx_spec,
        &weapons.ranged_offhand_fx_hue,
    );
    [
        (
            "mainhand",
            &weapons.melee,
            custom_saber::blade_of(weapons, false, player),
            false,
            &weapons.melee_stow,
        ),
        (
            "offhand",
            &weapons.melee_offhand,
            custom_saber::blade_of(weapons, true, player),
            false,
            &weapons.melee_offhand_stow,
        ),
        (
            "ranged",
            &weapons.ranged,
            main_gun,
            true,
            &weapons.ranged_stow,
        ),
        (
            "offhand",
            &weapons.ranged_offhand,
            off_gun,
            true,
            &weapons.ranged_offhand_stow,
        ),
    ]
    .into_iter()
    .filter_map(|(slot, path, fx, ranged, stow)| {
        Some(HeldWeapon {
            slot,
            path: path.as_deref()?,
            fx,
            ranged,
            stow: stow.as_ref(),
        })
    })
    .collect()
}

fn prepare_weapon_part(
    path: &str,
    slot: &str,
    weapon_fx: Option<(&str, Option<&str>, &str)>,
    model: &fmt_swtor::gr2::Model,
) -> Option<PreparedOutfitPart> {
    let turn = weapon_turn_for_slot(slot);
    let mut pieces: Vec<PreparedPiece> = weapon_meshes(model)
        .into_iter()
        .map(|(material, mesh)| PreparedPiece::Weapon {
            mesh: Some(mesh),
            material,
            weapon_fx: None,
            transform: Transform::from_rotation(turn),
        })
        .collect();
    for (fx, transform) in weapon_anchors(path, slot, weapon_fx, model, turn) {
        pieces.push(PreparedPiece::Weapon {
            mesh: None,
            material: None,
            weapon_fx: Some(fx),
            transform,
        });
    }
    if pieces.is_empty() {
        return None;
    }
    let muzzle = model
        .attachments
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("fx_muzzle"))
        .map(|a| {
            turn * Vec3::new(a.matrix[12], a.matrix[13], a.matrix[14])
                * viewer::model::GR2_TO_METRES
        });
    Some(PreparedOutfitPart {
        slot: slot.into(),
        outfit_part_index: None,
        weapon: Some(driven::weapon_from_model(path, slot)),
        on_back: driven::holstered_on_back(path, slot),
        stow: None,
        muzzle,
        weapon_attachments: weapon_attachments(model, turn),
        weapon_model_name: Some(file_name(path).to_string()),
        weapon_color: weapon_fx.map(|(_, hue, wc)| hue.unwrap_or(wc).to_string()),
        pieces,
    })
}

#[allow(clippy::too_many_arguments)]
fn weapon_assets_with_model(
    install: &tor_vfs::Install,
    path: &str,
    slot: &str,
    weapon_fx: Option<(&str, Option<&str>, &str)>,
    prefetched_model: Option<&fmt_swtor::gr2::Model>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<OutfitPart> {
    let parsed;
    let model = if let Some(model) = prefetched_model {
        model
    } else {
        let bytes = install.read(path)?.ok()?;
        parsed = fmt_swtor::gr2::read(&bytes).ok()?;
        &parsed
    };
    // A weapon's model is authored in its hand bone's own frame, so it hangs
    // from `RightWeapon` (or `LeftWeapon`, or a stowing socket) with no turn
    // of its own. Checked by eye on a lightsaber, which holds its hilt
    // upright through both fists in the Jedi Knight's guard and hangs
    // straight down at the hip, and on a rifle, which aims forward from the
    // shoulder. SWTOR-Model-Viewer's converter reaches the same grip (see
    // docs/REFERENCES.md). An earlier quarter turn for sabers laid the blade
    // flat.
    //
    // `OPENHERO_WEAPON_TURN` / `OPENHERO_GUN_TURN` ("x y z" degrees, applied
    // in that order) give melee and ranged weapons a turn, for checking a
    // grip against the game.
    let turn = weapon_turn_for_slot(slot);
    let mut plain = None;
    let mut pieces: Vec<OutfitPiece> = Vec::new();
    for (path, mesh) in weapon_meshes(model) {
        let path = path.as_deref();
        let material = weapon_material(install, path, &mut plain, library, materials, images);
        pieces.push(OutfitPiece {
            weapon_fx: None,
            mesh: Some(meshes.add(mesh)),
            has_skin: false,
            used_bones: Vec::new(),
            lod: None,
            shader: library.character_shader(&material),
            palette: library.character_palette(&material),
            material,
            is_eye: false,
            transform: Transform::from_rotation(turn),
        });
    }
    // A lightsaber's blade is driven by the weapon's `.fxspec` (such as
    // `all_lightsaber_dynamic`) anchored at each `fx_saber` attachment point.
    for (fx, transform) in weapon_anchors(path, slot, weapon_fx, model, turn) {
        pieces.push(OutfitPiece {
            weapon_fx: Some(fx),
            mesh: None,
            has_skin: false,
            used_bones: Vec::new(),
            lod: None,
            material: Handle::default(),
            is_eye: false,
            shader: None,
            palette: None,
            transform,
        });
    }
    if pieces.is_empty() {
        return None;
    }
    // A gun's model marks the tip of its barrel with an `fx_muzzle`
    // attachment, which is where its bolts start.
    let muzzle = model
        .attachments
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("fx_muzzle"))
        .map(|a| {
            turn * Vec3::new(a.matrix[12], a.matrix[13], a.matrix[14])
                * viewer::model::GR2_TO_METRES
        });
    Some(OutfitPart {
        slot: slot.into(),
        pieces,
        weapon: Some(driven::weapon_from_model(path, slot)),
        on_back: driven::holstered_on_back(path, slot),
        stow: None,
        muzzle,
        weapon_attachments: weapon_attachments(model, turn),
        weapon_color: weapon_fx.map(|(_, hue, wc)| hue.unwrap_or(wc).to_string()),
    })
}

/// Whether a model is only the anchor of a garment that is built from its
/// attachments: `chest_invisible_[bt]_archetype` and its leg, hand and bracer
/// sisters are a few triangles about a millimetre wide, and the top or
/// trousers hang from the slot's attachment list.
pub fn is_anchor_model(model: &fmt_swtor::gr2::Model) -> bool {
    !model.meshes.is_empty()
        && model.meshes.iter().all(|mesh| {
            let name = mesh.name.to_ascii_lowercase();
            name.contains("_invisible_") && name.ends_with("_archetype")
        })
}

/// Builds CPU-side [`PreparedMesh`] entries for `model` without touching Bevy
/// `Assets<Mesh>` so it can run on worker threads.
pub fn prepared_piece_meshes(
    model: &fmt_swtor::gr2::Model,
    set: &AnimationSet,
    cloth_at: &std::collections::HashMap<String, usize>,
) -> Vec<PreparedMesh> {
    if is_anchor_model(model) {
        return Vec::new();
    }
    let skinned = viewer::model::skinned_gpu_with_compiled(model, &set.compiled, cloth_at);
    if skinned.is_empty() {
        return viewer::model::meshes(model)
            .into_iter()
            .map(|(_, mesh)| PreparedMesh {
                mesh,
                has_skin: false,
                group: None,
                used_bones: Vec::new(),
                lod: None,
            })
            .collect();
    }
    skinned
        .into_iter()
        .map(|part| PreparedMesh {
            mesh: part.mesh,
            has_skin: part.has_skin,
            group: part.group,
            used_bones: part.used_bones,
            lod: part.lod,
        })
        .collect()
}

/// A model's pieces, skinned where its vertices hang from the skeleton and
/// drawn as the file has them where they do not. A model whose meshes are all
/// unweighted is drawn the way it always was.
pub fn skinned_pieces(
    model: &fmt_swtor::gr2::Model,
    set: &AnimationSet,
    meshes: &mut Assets<Mesh>,
    cloth_at: &std::collections::HashMap<String, usize>,
) -> Vec<PieceMesh> {
    prepared_piece_meshes(model, set, cloth_at)
        .into_iter()
        .map(|part| PieceMesh {
            mesh: meshes.add(part.mesh),
            has_skin: part.has_skin,
            group: part.group,
            used_bones: part.used_bones,
            lod: part.lod,
        })
        .collect()
}

/// Builds all CPU-side geometry for `look` (skinned meshes with tangents and
/// bounds, `.clo` binding + `ClothSim::new`, and weapon meshes) on a worker
/// thread, skipping non-cloth `.gr2` models whose key already exists in
/// `cached_mesh_keys`.
pub fn prepare_npc_geometry(
    install: &tor_vfs::Install,
    look: &AreaLook,
    cached_mesh_keys: &std::collections::HashSet<(String, String)>,
) -> Result<PreparedNpcGeometry, String> {
    let set = cached_body_set(install, &look.outfit.body_type)?;
    Ok(prepare_npc_geometry_with_set(
        install,
        look,
        set,
        cached_mesh_keys,
    ))
}

/// Same as [`prepare_npc_geometry`], using an already-resolved `set`.
pub fn prepare_npc_geometry_with_set(
    install: &tor_vfs::Install,
    look: &AreaLook,
    set: std::sync::Arc<AnimationSet>,
    cached_mesh_keys: &std::collections::HashSet<(String, String)>,
) -> PreparedNpcGeometry {
    let read = |path: &str| -> Result<Vec<u8>, String> {
        install
            .read(path)
            .ok_or_else(|| format!("{} is not in the install", file_name(path)))?
            .map(|bytes| bytes.to_vec())
            .map_err(|e| e.to_string())
    };
    let mut parts = Vec::with_capacity(look.outfit.parts.len() + 2);
    let mut notes = Vec::new();
    let mut cloth_pieces = Vec::new();
    let mut cloth_inverse_binds = Vec::new();
    let mut cloth_at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut cloth_cache: std::collections::HashMap<
        (String, String),
        std::sync::Arc<swtor_physics::cloth::BoundCloth>,
    > = std::collections::HashMap::new();

    for (part_idx, part) in look.outfit.parts.iter().enumerate() {
        let mut pieces: Vec<PreparedPiece> = Vec::new();
        let mut part_read_failed = false;
        if !part.mesh.is_empty() {
            let npc_head = look.outfit.player && is_npc_head(&part.slot, &part.mesh);
            let mut cache_key = (set.rig.clone(), part.mesh.to_ascii_lowercase());
            if npc_head {
                cache_key.1.push_str("#player");
            }
            if cached_mesh_keys.contains(&cache_key) {
                pieces.push(PreparedPiece::Cached {
                    cache_key,
                    raw_path: part.mesh.clone(),
                    npc_head,
                });
            } else {
                let mut owned_model;
                let model_and_cloth: Result<
                    (&fmt_swtor::gr2::Model, Option<&fmt_swtor::clo::Cloth>),
                    String,
                > = if let Some(prefetched) =
                    look.prefetched_models.get(&part.mesh.to_ascii_lowercase())
                {
                    if npc_head {
                        owned_model = prefetched.model.clone();
                        tails_follow_the_neck(&mut owned_model);
                        Ok((&owned_model, prefetched.cloth.as_ref()))
                    } else {
                        Ok((&prefetched.model, prefetched.cloth.as_ref()))
                    }
                } else {
                    match read(&part.mesh)
                        .and_then(|bytes| fmt_swtor::gr2::read(&bytes).map_err(|e| e.to_string()))
                    {
                        Ok(model) => {
                            owned_model = model;
                            if npc_head {
                                tails_follow_the_neck(&mut owned_model);
                            }
                            Ok((&owned_model, None))
                        }
                        Err(e) => Err(e),
                    }
                };
                match model_and_cloth {
                    Ok((model_ref, prefetched_cloth)) => {
                        let is_cloth = model_ref.kind == fmt_swtor::gr2::Kind::Cloth;
                        take_cloth_with(
                            model_ref,
                            &part.mesh,
                            &read,
                            prefetched_cloth,
                            &set.skeleton,
                            &set.rig,
                            Some(&mut cloth_cache),
                            &mut cloth_at,
                            &mut cloth_inverse_binds,
                            &mut cloth_pieces,
                            &mut notes,
                        );
                        let built = prepared_piece_meshes(model_ref, &set, &cloth_at);
                        pieces.push(PreparedPiece::Built {
                            cache_key: (!is_cloth).then_some(cache_key),
                            meshes: built,
                        });
                    }
                    Err(e) => {
                        notes.push(format!("{}: {e}", part.slot));
                        part_read_failed = true;
                    }
                }
            }
        }
        if part_read_failed {
            continue;
        }
        for attachment in &part.attachments {
            let cache_key = (set.rig.clone(), attachment.to_ascii_lowercase());
            if cached_mesh_keys.contains(&cache_key) {
                pieces.push(PreparedPiece::Cached {
                    cache_key,
                    raw_path: attachment.clone(),
                    npc_head: false,
                });
                continue;
            }
            let parsed_model;
            let (model_ref, prefetched_cloth): (
                &fmt_swtor::gr2::Model,
                Option<&fmt_swtor::clo::Cloth>,
            ) = if let Some(prefetched) =
                look.prefetched_models.get(&attachment.to_ascii_lowercase())
            {
                (&prefetched.model, prefetched.cloth.as_ref())
            } else {
                let Ok(bytes) = read(attachment) else {
                    continue;
                };
                let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
                    continue;
                };
                parsed_model = model;
                (&parsed_model, None)
            };
            let is_cloth = model_ref.kind == fmt_swtor::gr2::Kind::Cloth;
            take_cloth_with(
                model_ref,
                attachment,
                &read,
                prefetched_cloth,
                &set.skeleton,
                &set.rig,
                Some(&mut cloth_cache),
                &mut cloth_at,
                &mut cloth_inverse_binds,
                &mut cloth_pieces,
                &mut notes,
            );
            let built = prepared_piece_meshes(model_ref, &set, &cloth_at);
            pieces.push(PreparedPiece::Built {
                cache_key: (!is_cloth).then_some(cache_key),
                meshes: built,
            });
        }
        let has_any = pieces.iter().any(|p| match p {
            PreparedPiece::Cached { .. } => true,
            PreparedPiece::Built { meshes, .. } => !meshes.is_empty(),
            PreparedPiece::Weapon { .. } => true,
        });
        if !has_any {
            notes.push(format!(
                "{}: {} has no meshes",
                part.slot,
                file_name(&part.mesh)
            ));
            continue;
        }
        parts.push(PreparedOutfitPart {
            slot: part.slot.clone(),
            outfit_part_index: Some(part_idx),
            weapon: None,
            on_back: false,
            stow: None,
            muzzle: None,
            weapon_attachments: Vec::new(),
            weapon_model_name: None,
            weapon_color: None,
            pieces,
        });
    }

    for held in held_weapons(&look.weapons, false) {
        let HeldWeapon { slot, path, .. } = held;
        let parsed;
        let model = if let Some(prefetched) = look.prefetched_models.get(&path.to_ascii_lowercase())
        {
            &prefetched.model
        } else {
            let Some(Ok(bytes)) = install.read(path) else {
                continue;
            };
            let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
                continue;
            };
            parsed = model;
            &parsed
        };
        if let Some(mut part) = prepare_weapon_part(path, slot, held.fx, model) {
            if held.ranged {
                part.weapon_color = look.weapons.ranged_hue.clone();
            }
            part.stow = held.stow.cloned();
            parts.push(part);
        }
    }

    let cloth = cloth_pieces
        .into_iter()
        .map(|piece| PreparedClothPiece {
            joints: piece.joints,
            sim: swtor_physics::cloth::ClothInstance::new(piece.cloth),
        })
        .collect();

    PreparedNpcGeometry {
        body_type: look.outfit.body_type.clone(),
        set,
        parts,
        cloth,
        cloth_inverse_binds,
        notes,
    }
}

pub fn attach_outfit(
    commands: &mut Commands,
    set: &std::sync::Arc<AnimationSet>,
    root: Entity,
    outfit: OutfitAssets,
    speaks: bool,
    who: (&str, Option<&str>),
) {
    attach_outfit_with_optional_meshes(commands, set, root, outfit, speaks, who, None, None);
}

/// [`attach_outfit`] with access to `meshes` so compatible non-cloth skinned
/// submeshes sharing a material and LOD are merged into fewer draw calls.
#[allow(clippy::too_many_arguments)]
pub fn attach_outfit_with_meshes(
    commands: &mut Commands,
    set: &std::sync::Arc<AnimationSet>,
    root: Entity,
    outfit: OutfitAssets,
    speaks: bool,
    who: (&str, Option<&str>),
    meshes: &mut Assets<Mesh>,
    mesh_cache: Option<&mut OutfitMeshCache>,
) {
    let merged = mesh_cache.map(|cache| &mut cache.merged);
    attach_outfit_with_optional_meshes(
        commands,
        set,
        root,
        outfit,
        speaks,
        who,
        Some(meshes),
        merged,
    );
}

#[allow(clippy::too_many_arguments)]
fn attach_outfit_with_optional_meshes(
    commands: &mut Commands,
    set: &std::sync::Arc<AnimationSet>,
    root: Entity,
    outfit: OutfitAssets,
    speaks: bool,
    who: (&str, Option<&str>),
    meshes: Option<&mut Assets<Mesh>>,
    merged: Option<&mut std::collections::HashMap<MergedMeshKey, (AssetId<Mesh>, Vec<u16>)>>,
) {
    let OutfitAssets {
        parts,
        notes: _,
        cloth,
        cloth_inverse_binds,
    } = outfit;
    let cloth: Vec<PreparedClothPiece> = cloth
        .into_iter()
        .map(|piece| PreparedClothPiece {
            joints: piece.joints,
            sim: swtor_physics::cloth::ClothInstance::new(piece.cloth),
        })
        .collect();
    attach_outfit_inner(
        commands,
        set,
        root,
        parts,
        cloth,
        cloth_inverse_binds,
        speaks,
        who,
        meshes,
        merged,
    );
}

type MergedMeshKey = (Vec<AssetId<Mesh>>, usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MergeBucket {
    Body,
    Head,
    Helmet,
}

type MergeKey = (
    MergeBucket,
    AssetId<StandardMaterial>,
    Option<(u32, u32)>,
    bool,
    Option<std::mem::Discriminant<viewer::materials::CharacterShader>>,
    Option<u32>,
);

/// A number for the detail levels each piece's own model comes in, by part
/// and piece, or `None` for a piece without levels. Within a part, a level
/// lower than the one before it starts the next model. Models that come in
/// the same levels get the same number, because at any distance they all
/// show the same one. Two pieces may merge only when this number agrees:
/// otherwise the merged mesh would follow one model's levels and leave a
/// hole in the other.
fn lod_level_sets(parts: &[OutfitPart]) -> Vec<Vec<Option<u32>>> {
    let mut numbers: std::collections::HashMap<Vec<u32>, u32> = std::collections::HashMap::new();
    parts
        .iter()
        .map(|part| {
            let mut models: Vec<(Vec<usize>, Vec<u32>)> = Vec::new();
            let mut before: Option<u32> = None;
            for (at, piece) in part.pieces.iter().enumerate() {
                let Some((level, _)) = piece.lod else {
                    continue;
                };
                if piece.mesh.is_none() && piece.weapon_fx.is_none() {
                    continue;
                }
                if before.is_none_or(|before| level < before) {
                    models.push(Default::default());
                }
                before = Some(level);
                if let Some((pieces, levels)) = models.last_mut() {
                    pieces.push(at);
                    if levels.last() != Some(&level) {
                        levels.push(level);
                    }
                }
            }
            let mut out = vec![None; part.pieces.len()];
            for (pieces, levels) in models {
                let next = numbers.len() as u32;
                let number = *numbers.entry(levels).or_insert(next);
                for at in pieces {
                    out[at] = Some(number);
                }
            }
            out
        })
        .collect()
}

fn merge_compatible_pieces(
    parts: &mut [OutfitPart],
    skeleton_key: usize,
    skeleton_joints: usize,
    meshes: &mut Assets<Mesh>,
    mut merged_cache: Option<
        &mut std::collections::HashMap<MergedMeshKey, (AssetId<Mesh>, Vec<u16>)>,
    >,
) {
    let level_sets = lod_level_sets(parts);
    let mut groups: std::collections::HashMap<MergeKey, Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    for (part_idx, part) in parts.iter().enumerate() {
        if WEAPON_SLOTS.contains(&part.slot.as_str()) {
            continue;
        }
        let bucket = if part.slot == "face" {
            MergeBucket::Helmet
        } else if part.slot == "head" {
            MergeBucket::Head
        } else {
            MergeBucket::Body
        };
        for (piece_idx, piece) in part.pieces.iter().enumerate() {
            let uses_cloth = piece
                .used_bones
                .iter()
                .any(|&b| (b as usize) >= skeleton_joints);
            if !piece.has_skin
                || piece.is_eye
                || piece.mesh.is_none()
                || piece.weapon_fx.is_some()
                || piece.transform != Transform::IDENTITY
                || uses_cloth
            {
                continue;
            }
            groups
                .entry((
                    bucket,
                    piece.material.id(),
                    piece.lod,
                    piece.is_eye,
                    piece.shader.as_ref().map(std::mem::discriminant),
                    level_sets[part_idx][piece_idx],
                ))
                .or_default()
                .push((part_idx, piece_idx));
        }
    }
    for indices in groups.into_values() {
        if indices.len() < 2 {
            continue;
        }
        let mut handles: Vec<Handle<Mesh>> = Vec::with_capacity(indices.len());
        let mut all_present = true;
        for &(part_idx, piece_idx) in &indices {
            if let Some(h) = &parts[part_idx].pieces[piece_idx].mesh
                && meshes.contains(h.id())
            {
                handles.push(h.clone());
            } else {
                all_present = false;
                break;
            }
        }
        if !all_present {
            continue;
        }
        let cache_key: MergedMeshKey = (handles.iter().map(|h| h.id()).collect(), skeleton_key);
        let cached = merged_cache
            .as_deref()
            .and_then(|cache| cache.get(&cache_key))
            .and_then(|(id, bones)| {
                meshes
                    .get_strong_handle(*id)
                    .map(|handle| (handle, bones.clone()))
            });
        let (merged_handle, union_bones) = if let Some(hit) = cached {
            hit
        } else {
            let merged = {
                let refs: Vec<&Mesh> = handles.iter().filter_map(|h| meshes.get(h.id())).collect();
                if refs.len() != handles.len() {
                    None
                } else {
                    viewer::model::merge_skinned_meshes(&refs)
                }
            };
            let Some(merged_mesh) = merged else {
                continue;
            };
            let merged_handle = meshes.add(merged_mesh);
            let mut union_bones: Vec<u16> = Vec::new();
            for &(part_idx, piece_idx) in &indices {
                union_bones.extend_from_slice(&parts[part_idx].pieces[piece_idx].used_bones);
            }
            union_bones.sort_unstable();
            union_bones.dedup();
            if let Some(cache) = merged_cache.as_deref_mut() {
                // The entries are weak, so drop those whose mesh is gone.
                cache.retain(|_, (id, _)| meshes.contains(*id));
                cache.insert(cache_key, (merged_handle.id(), union_bones.clone()));
            }
            (merged_handle, union_bones)
        };
        let (first_part, first_piece) = indices[0];
        parts[first_part].pieces[first_piece].mesh = Some(merged_handle);
        parts[first_part].pieces[first_piece].used_bones = union_bones;
        for &(part_idx, piece_idx) in &indices[1..] {
            parts[part_idx].pieces[piece_idx].mesh = None;
        }
    }
}

/// Gives a drawn piece the part of the game's character shaders that its
/// material asks for. Answers whether the material has wrinkle maps.
pub fn insert_character_shader(
    entity: &mut EntityCommands,
    shader: Option<viewer::materials::CharacterShader>,
    palette: Option<viewer::materials::CharacterPalette>,
    is_eye: bool,
) -> bool {
    let mut wrinkled = false;
    if let Some(viewer::materials::CharacterShader::Eye {
        gloss_map,
        rotation_map,
        palette_mask: _,
        reflection_params,
    }) = shader
    {
        entity.insert((
            viewer::eye::EyeMesh {
                rotation_map,
                gloss_map,
                reflection_params,
            },
            bevy::light::NotShadowCaster,
        ));
    } else if is_eye {
        entity.insert((
            viewer::eye::EyeMesh::default(),
            bevy::light::NotShadowCaster,
        ));
    } else if let Some(viewer::materials::CharacterShader::Skin {
        flush_tone,
        flesh_brightness,
        age_map,
        wrinkle_map,
        wrinkle_mask,
        gloss_map,
        palette_mask: _,
        wrinkle_intensity,
        wrinkle_mult1,
        wrinkle_mult2,
        uses_fur,
    }) = shader
    {
        wrinkled = wrinkle_map.is_some() && wrinkle_mask.is_some();
        entity.insert(viewer::skin::SkinMesh {
            flush_tone,
            flesh_brightness,
            age_map,
            wrinkle_map,
            wrinkle_mask,
            gloss_map,
            wrinkle_intensity,
            wrinkle_mult1,
            wrinkle_mult2,
            uses_fur,
        });
        if let Some(viewer::materials::CharacterPalette::Skin(pal)) = palette {
            entity.insert(pal);
        }
    } else if let Some(viewer::materials::CharacterShader::Hair {
        rim_width,
        rim_strength,
        direction_map,
        gloss_map,
        palette_mask,
        uses_fur,
        reflection_params,
    }) = shader
    {
        entity.insert(viewer::hair::HairMesh {
            rim_width,
            rim_strength,
            direction_map,
            gloss_map,
            palette_mask,
            uses_fur,
            reflection_params,
        });
        if let Some(viewer::materials::CharacterPalette::Hair(pal)) = palette {
            entity.insert(pal);
        }
    } else if let Some(viewer::materials::CharacterShader::Garment {
        gloss_map,
        palette_mask: _,
        uses_fur,
        reflection_params,
    }) = shader
    {
        entity.insert(viewer::garment::GarmentMesh {
            gloss_map,
            uses_fur,
            reflection_params,
        });
        if let Some(viewer::materials::CharacterPalette::Garment(pal)) = palette {
            entity.insert(pal);
        }
    } else if let Some(viewer::materials::CharacterShader::GarmentScrolling {
        gloss_map,
        animated_tex,
        scroll_speed,
        uses_fur,
        reflection_params,
    }) = shader
    {
        entity.insert(viewer::garment_scrolling::GarmentScrollingMesh {
            gloss_map,
            animated_tex,
            scroll_speed,
            uses_fur,
            reflection_params,
        });
        if let Some(viewer::materials::CharacterPalette::GarmentScrolling(pal)) = palette {
            entity.insert(pal);
        }
    } else if let Some(viewer::materials::CharacterShader::Creature {
        flush_tone,
        flesh_brightness,
        gloss_map,
        palette_mask,
        direction_map,
        uses_fur,
    }) = shader
    {
        entity.insert(viewer::creature::CreatureMesh {
            flush_tone,
            flesh_brightness,
            gloss_map,
            palette_mask,
            direction_map,
            uses_fur,
        });
    } else if let Some(viewer::materials::CharacterShader::UberHueable {
        hue1,
        hue2,
        gloss_map,
        palette_mask,
        uses_fur,
    }) = shader
    {
        entity.insert(viewer::uber_hueable::UberHueableMesh {
            hue1,
            hue2,
            gloss_map,
            palette_mask,
            uses_fur,
        });
    } else if let Some(viewer::materials::CharacterShader::AtlasChar {
        mode,
        flush_tone,
        flesh_brightness,
        skin_detail_smoothing,
        alpha_ref,
        uses_fur,
        rotation_map,
        gloss_map,
        direction_map,
        palette_mask,
        wrinkle_map,
        wrinkle_mask,
        wrinkle_intensity,
        wrinkle_mult1,
        wrinkle_mult2,
        animated_tex,
        scroll_speed,
        reflection_params,
    }) = shader
    {
        wrinkled = wrinkle_map.is_some() && wrinkle_mask.is_some();
        entity.insert(viewer::atlas_char::AtlasCharMesh {
            mode,
            flush_tone,
            flesh_brightness,
            skin_detail_smoothing,
            region_param: 0.0,
            alpha_ref,
            uses_fur,
            rotation_map,
            gloss_map,
            direction_map,
            palette_mask,
            wrinkle_map,
            wrinkle_mask,
            wrinkle_intensity,
            wrinkle_mult1,
            wrinkle_mult2,
            animated_tex,
            scroll_speed,
            reflection_params,
        });
    }
    wrinkled
}

#[allow(clippy::too_many_arguments)]
fn attach_outfit_inner(
    commands: &mut Commands,
    set: &std::sync::Arc<AnimationSet>,
    root: Entity,
    mut parts: Vec<OutfitPart>,
    cloth: Vec<PreparedClothPiece>,
    cloth_inverse_binds: Vec<fmt_swtor::gr2::Mat4>,
    speaks: bool,
    who: (&str, Option<&str>),
    meshes: Option<&mut Assets<Mesh>>,
    merged_cache: Option<&mut std::collections::HashMap<MergedMeshKey, (AssetId<Mesh>, Vec<u16>)>>,
) {
    let skeleton_joints = set.skeleton.skeleton.len();
    let skeleton_key = std::sync::Arc::as_ptr(set) as usize;
    // Merging empties pieces but never removes one, so these stay in step.
    let level_sets = lod_level_sets(&parts);
    if let Some(meshes) = meshes {
        merge_compatible_pieces(
            &mut parts,
            skeleton_key,
            skeleton_joints,
            meshes,
            merged_cache,
        );
    }
    let mut needed = vec![false; skeleton_joints];
    for (idx, &keep) in set.compiled.keep_joint_bones.iter().enumerate() {
        if keep {
            needed[idx] = true;
        }
    }
    for part in &parts {
        for piece in &part.pieces {
            for &bone_idx in &piece.used_bones {
                if let Some(slot) = needed.get_mut(bone_idx as usize) {
                    *slot = true;
                }
            }
        }
    }
    // One entity per needed skeleton joint, under the root. Unreferenced
    // non-deforming helper slots share a single static child entity with
    // `GlobalTransform` so `SkinnedMesh.joints` stays valid and full length.
    let mut helper_joint: Option<Entity> = None;
    if needed.iter().any(|&keep| !keep) {
        let helper = commands
            .spawn((Transform::IDENTITY, Visibility::Inherited, ChildOf(root)))
            .id();
        helper_joint = Some(helper);
    }
    let mut joints: Vec<Entity> = Vec::with_capacity(skeleton_joints + cloth_inverse_binds.len());
    let mut active_joints: Vec<(usize, Entity)> = Vec::with_capacity(skeleton_joints);
    for (i, &at) in set.rest_joint_transforms.iter().enumerate() {
        if needed.get(i).copied().unwrap_or(false) {
            let joint = commands
                .spawn((at, Visibility::Inherited, ChildOf(root)))
                .id();
            joints.push(joint);
            active_joints.push((i, joint));
        } else {
            joints.push(helper_joint.expect("helper_joint spawned when any joint skipped"));
        }
    }
    // A cloth joint follows the skeleton's own, one per cloth bone, starting at
    // the inverse of its `root_to_bone` bind matrix so frame 0 skins at rest.
    let cloth_joints: Vec<Entity> = cloth_inverse_binds
        .iter()
        .map(|inv| {
            let m = bevy::math::Mat4::from_cols_array_2d(inv).inverse();
            commands
                .spawn((
                    Transform::from_matrix(m),
                    Visibility::Inherited,
                    ChildOf(root),
                ))
                .id()
        })
        .collect();
    joints.extend(cloth_joints.iter().copied());
    let mut inverse_bind =
        Vec::with_capacity(set.base_inverse_binds.len() + cloth_inverse_binds.len());
    inverse_bind.extend_from_slice(&set.base_inverse_binds);
    for inv in &cloth_inverse_binds {
        inverse_bind.push(bevy::math::Mat4::from_cols_array_2d(inv));
    }
    let cloth: Vec<ClothRun> = cloth
        .into_iter()
        .map(|piece| ClothRun {
            joints: piece
                .joints
                .iter()
                .map(|at| cloth_joints[at - skeleton_joints])
                .collect(),
            sim: piece.sim,
        })
        .collect();
    let head = set.compiled.head;
    // A held weapon hangs from the skeleton's own weapon bones: `RightWeapon`
    // for a main hand and `LeftWeapon` for an off hand. Both are on the body
    // type's skeleton (`bmanew_skeleton.gr2`), beside the back sockets the
    // game uses for a stowed weapon.
    let right_weapon = set.compiled.right_weapon;
    let left_weapon = set.compiled.left_weapon;
    let mut skinned = Vec::new();
    let mut melee_pieces = Vec::new();
    let mut ranged_pieces = Vec::new();
    let mut head_pieces = Vec::new();
    let mut head_parts = Vec::new();
    let mut helmet_pieces = Vec::new();
    let mut lod_pieces = Vec::new();
    // The pieces whose material has wrinkle maps.
    let mut wrinkled_pieces = Vec::new();
    let mut lod_groups = Vec::new();
    let mut weapon_homes: Vec<(Entity, Entity, Entity)> = Vec::new();
    let mut melee_kind = None;
    let mut ranged_kind = None;
    let mut muzzle = None;
    let mut weapon_attachments: Vec<(String, Entity)> = Vec::new();
    let mut body_weapon_color: Option<String> = None;
    for (part, level_sets) in parts.into_iter().zip(level_sets) {
        if body_weapon_color.is_none()
            && let Some(wc) = part.weapon_color.as_ref()
        {
            body_weapon_color = Some(wc.clone());
        }
        let weapon = WEAPON_SLOTS.contains(&part.slot.as_str());
        // The point the weapon hangs from while it is stowed: a child of its
        // socket, which holds the weapon's own offset, turn and size there.
        let holster = part
            .weapon
            .filter(|_| weapon)
            .and_then(|kind| {
                driven::stow_place(
                    part.stow.as_ref(),
                    kind,
                    part.on_back,
                    part.slot == "offhand",
                    |s| set.compiled.index_of(s),
                )
            })
            .map(|(joint, at, shown)| {
                commands
                    .spawn((
                        at,
                        if shown {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        },
                        ChildOf(joints[joint]),
                    ))
                    .id()
            });
        // The weapon's named points, which its own effect is placed by.
        let mut points: Vec<(String, Entity)> = Vec::new();
        // Spawn tracked attachment entities (`fx_saber`, `fx_clash`, `fx_muzzle`,
        // `fx_muzzle_offhand`, etc.) under the weapon's hand bone and register
        // them in `weapon_homes` so they follow stow/draw transitions.
        if !part.weapon_attachments.is_empty() {
            let hand = match part.slot.as_str() {
                "offhand" => left_weapon,
                _ => right_weapon,
            }
            .map(|i| joints[i]);
            if let Some(hand) = hand {
                let offhand = part.slot == "offhand";
                for (att_name, att_tf) in &part.weapon_attachments {
                    let point = commands.spawn((*att_tf, Visibility::Inherited)).id();
                    commands.entity(hand).add_child(point);
                    if let Some(holster) = holster {
                        weapon_homes.push((point, hand, holster));
                    }
                    points.push((att_name.clone(), point));
                    let key = if offhand {
                        format!("{att_name}_offhand")
                    } else {
                        att_name.clone()
                    };
                    if !weapon_attachments.iter().any(|(n, _)| n == &key) {
                        weapon_attachments.push((key, point));
                    }
                    if att_name == "fx_muzzle" && !offhand && muzzle.is_none() {
                        muzzle = Some(point);
                    }
                }
                // The weapon itself, for a node that names no point.
                if part.pieces.iter().any(|p| p.weapon_fx.is_some()) {
                    let turn = weapon_turn_for_slot(&part.slot);
                    let whole = commands
                        .spawn((Transform::from_rotation(turn), Visibility::Inherited))
                        .id();
                    commands.entity(hand).add_child(whole);
                    if let Some(holster) = holster {
                        weapon_homes.push((whole, hand, holster));
                    }
                    points.push((String::new(), whole));
                }
            }
        } else if let Some(at) = part.muzzle
            && muzzle.is_none()
        {
            let hand = match part.slot.as_str() {
                "offhand" => left_weapon,
                _ => right_weapon,
            }
            .map(|i| joints[i]);
            if let Some(hand) = hand {
                let point = commands
                    .spawn((
                        Transform::from_translation(at),
                        Visibility::Inherited,
                        ChildOf(hand),
                    ))
                    .id();
                if let Some(holster) = holster {
                    weapon_homes.push((point, hand, holster));
                }
                let key = if part.slot == "offhand" {
                    "fx_muzzle_offhand".to_string()
                } else {
                    "fx_muzzle".to_string()
                };
                weapon_attachments.push((key, point));
                muzzle = Some(point);
            }
        }
        // Some records name a gun as the melee weapon. An off-hand gun that comes
        // right after it is that gun's partner.
        let with_melee = melee_kind.is_some_and(driven::shoots) && ranged_kind.is_none();
        let ranged_weapon = part.slot == "ranged"
            || (part.slot == "offhand" && part.weapon.is_some_and(driven::shoots) && !with_melee);
        // The `face` slot is the helmet or mask a look wears: its models are
        // named `face_gehelmet…`, `face_bhhelmet…` and the like, while the
        // `head` slot is the face underneath.
        let is_helmet = part.slot == "face";
        let is_head = part.slot == "head";
        let blades: std::sync::Arc<[String]> = part
            .pieces
            .iter()
            .filter_map(|p| Some(p.weapon_fx.as_ref()?.point.clone()))
            .collect();
        let points: std::sync::Arc<[(String, Entity)]> = points.into();
        for (piece, level_set) in part.pieces.into_iter().zip(level_sets) {
            if piece.mesh.is_none() && piece.weapon_fx.is_none() {
                continue;
            }
            let uses_cloth = piece
                .used_bones
                .iter()
                .any(|&b| (b as usize) >= skeleton_joints);
            let parent = if piece.has_skin {
                root
            } else {
                match part.slot.as_str() {
                    "mainhand" | "ranged" => right_weapon.map(|i| joints[i]),
                    "offhand" => left_weapon.map(|i| joints[i]),
                    slot if is_head_part(slot) => head.map(|i| joints[i]),
                    _ => None,
                }
                .unwrap_or(root)
            };
            // Characters cast shadows from directional lights and nearby lamps
            // so the player and NPCs ground cleanly on the terrain and decks.
            let piece_lod = piece.lod;
            let mut entity = match piece.mesh {
                Some(mesh) => {
                    let mut spawned = commands.spawn((
                        Mesh3d(mesh),
                        MeshMaterial3d(piece.material),
                        piece.transform,
                        ChildOf(parent),
                    ));
                    if let Some((level, _)) = piece_lod
                        && level != 0
                    {
                        spawned.insert(Visibility::Hidden);
                    }
                    spawned
                }
                None => commands.spawn((piece.transform, Visibility::Inherited, ChildOf(parent))),
            };
            let wrinkled =
                insert_character_shader(&mut entity, piece.shader, piece.palette, piece.is_eye);
            if let Some(wfx) = piece.weapon_fx {
                // A gun's bolts keep their own colour when the gun names none.
                if body_weapon_color.is_none() && !ranged_weapon {
                    body_weapon_color = Some(wfx.weapon_color.clone());
                }
                entity.insert(custom_saber::anchor_of(wfx, &blades, &points));
            }
            let drawn = entity.id();
            if wrinkled {
                entity.insert(viewer::skin::AnimatedWrinkles::default());
                wrinkled_pieces.push(drawn);
            }
            if weapon {
                if ranged_weapon {
                    ranged_pieces.push(drawn);
                } else {
                    melee_pieces.push(drawn);
                }
            }
            if is_helmet {
                helmet_pieces.push(drawn);
            }
            if is_head {
                head_pieces.push(drawn);
            }
            if is_head_part(&part.slot) {
                head_parts.push(drawn);
            }
            if let Some((level, coarsest)) = piece_lod {
                lod_pieces.push((drawn, level, coarsest));
                lod_groups.push(level_set.unwrap_or(0));
            }
            if piece.has_skin {
                // A skinned piece's vertices are placed on the whole body,
                // so it hangs off the root; the joints move it.
                skinned.push(drawn);
            } else {
                // A weapon also has a socket on the body where it is
                // stowed out of combat: a hip for a saber or pistol,
                // the back for a rifle, staff or cannon.
                if let Some(holster) = holster {
                    weapon_homes.push((drawn, parent, holster));
                }
                if weapon && let Some(kind) = part.weapon {
                    if ranged_weapon {
                        if part.slot == "offhand"
                            && ranged_kind == Some(swtor_world::clipset::Weapon::Pistol)
                        {
                            ranged_kind = Some(swtor_world::clipset::Weapon::DualPistol);
                        } else {
                            ranged_kind.get_or_insert(kind);
                        }
                    } else if part.slot == "mainhand" {
                        melee_kind = Some(kind);
                    } else if melee_kind == Some(swtor_world::clipset::Weapon::Saber) {
                        melee_kind = Some(swtor_world::clipset::Weapon::DualSaber);
                    } else if melee_kind == Some(swtor_world::clipset::Weapon::Pistol) {
                        melee_kind = Some(swtor_world::clipset::Weapon::DualPistol);
                    }
                }
            }
        }
    }
    // A record that names both keeps the melee weapon in hand and the gun
    // holstered until a cutscene asks for it.
    let melee_in_hand = !melee_pieces.is_empty();
    for piece in &ranged_pieces {
        if melee_in_hand {
            commands.entity(*piece).try_insert(Visibility::Hidden);
        }
    }
    if muzzle.is_none() {
        muzzle = weapon_attachments
            .iter()
            .find(|(n, _)| n == "fx_muzzle_offhand")
            .map(|(_, e)| *e);
    }
    if !lod_pieces.is_empty() {
        commands.entity(root).insert(SkinnedBodyLods {
            pieces: lod_pieces,
            piece_groups: lod_groups,
            active_lod: Some(0),
            last_helmet_hidden: false,
        });
    }
    if wrinkled_pieces.is_empty() {
        commands.entity(root).remove::<WrinkledHead>();
    } else {
        commands.entity(root).insert(WrinkledHead {
            pieces: wrinkled_pieces,
            shown: [Vec4::ZERO; 2],
        });
    }
    commands
        .entity(root)
        .insert(own_body::HeadParts(head_parts));
    commands.entity(root).insert(SkinnedBody {
        set: set.clone(),
        joints,
        active_joints,
        helper_joint,
        pieces: skinned,
        speaks,
        body_type: who.0.to_string(),
        spawner: who.1.map(str::to_string),
        weights: idle_weights(),
        phase: 0.0,
        aim: 0.0,
        cutscene_anim: CutsceneAnim::default(),
        weapon: melee_kind.or(ranged_kind),
        ranged_weapon: ranged_kind,
        weapon_color: body_weapon_color,
        melee_sound_type: None,
        melee_offhand_sound_type: None,
        ranged_sound_type: None,
        ranged_offhand_sound_type: None,
        muzzle,
        weapon_attachments,
        weapon_homes,
        stowed: false,
        stow_wait: 0.0,
        melee_pieces,
        ranged_pieces,
        // A body dressed in the middle of a scene has its weapon put away,
        // as the bodies that were there when the scene opened have.
        weapon_drawn: false,
        placement: Transform::IDENTITY,
        head_pieces,
        helmet_pieces,
        helmet_hidden: false,
        look_at_target: None,
        look_at_yaw: 0.0,
        look_at_pitch: 0.0,
        inverse_bind,
        cloth,
        snap_cloth_only: false,
        cloth_skipped_secs: 0.0,
        scratch: viewer::model::PoseScratch::default(),
        posed_once: false,
        shadow_culled: false,
        last_reported_weapon: None,
        last_aabb: None,
    });
}

/// The holsters and scabbards a body wears for the weapons it carries. They
/// stay on it while the weapon is in the hand. [`wear_holsters`] draws them.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct WornHolsters(Vec<Holster>);

#[derive(Debug, Clone, PartialEq)]
struct Holster {
    fx_spec: String,
    /// The bone it is worn on, whatever bone its own file names.
    bone: String,
    hue_name: Option<String>,
}

impl WornHolsters {
    fn of(weapons: &swtor_world::appearance::WeaponMeshes) -> Option<Self> {
        let holsters: Vec<Holster> = held_weapons(weapons, false)
            .into_iter()
            .filter_map(|held| {
                let (fx_spec, bone) = held.stow?.worn_fx.clone()?;
                Some(Holster {
                    fx_spec,
                    bone,
                    hue_name: held.fx.and_then(|(_, hue, _)| hue).map(str::to_string),
                })
            })
            .collect();
        // A record that names one gun as its melee and as its ranged weapon
        // still has one holster for it.
        let mut once: Vec<Holster> = Vec::new();
        for holster in holsters {
            if !once.contains(&holster) {
                once.push(holster);
            }
        }
        (!once.is_empty()).then_some(Self(once))
    }
}

/// Gives `root` the holsters of its weapons, in place of those it had.
fn apply_holsters(
    commands: &mut Commands,
    root: Entity,
    weapons: &swtor_world::appearance::WeaponMeshes,
) {
    let mut root = commands.entity(root);
    if let Some(worn) = WornHolsters::of(weapons) {
        root.insert(worn);
    } else {
        root.remove::<WornHolsters>();
    }
}

/// `fx` with everything it has on its caster moved to `bone`. It is started only
/// once, so the limit on the number of effects may not refuse it.
fn worn_on(
    mut fx: swtor_combat_data::fx::ResolvedFx,
    bone: &str,
) -> swtor_combat_data::fx::ResolvedFx {
    use swtor_combat_data::fx::{NodeRef, bone_list};
    fx.master_critical = true;
    let places = (fx.dummies.iter_mut().map(|n| &mut n.place))
        .chain(fx.emitters.iter_mut().map(|n| &mut n.place))
        .chain(fx.models.iter_mut().map(|n| &mut n.place))
        .chain(fx.projectors.iter_mut().map(|n| &mut n.place))
        .chain(fx.lights.iter_mut().map(|n| &mut n.place))
        .chain(fx.lightning.iter_mut().map(|n| &mut n.place));
    for place in places {
        if place.attach == NodeRef::Caster {
            place.attach_bones = bone_list(bone);
        }
    }
    fx
}

/// The holsters that are drawn on one body.
pub struct DrawnHolsters {
    /// The id its effects find the body by.
    who: EntityId,
    worn: WornHolsters,
    effects: Vec<Entity>,
}

/// Draws the holsters of every body that is shown, and takes them away when the
/// body is hidden, gone, or dressed again with other weapons.
pub fn wear_holsters(
    mut commands: Commands,
    install: Option<Res<SharedInstall>>,
    mut drawn: Local<std::collections::HashMap<Entity, DrawnHolsters>>,
    bodies: Query<(
        Entity,
        &WornHolsters,
        (&InheritedVisibility, Option<&Visibility>, Option<&ChildOf>),
        Option<&Body>,
        Option<&fx::FxId>,
    )>,
) {
    // A body that was shown in this frame counts at once, so that its holster
    // does not blink when it takes the place of its old look. Bevy finds out
    // what is visible only at the end of the frame.
    let shown =
        |(seen, own, parent): (&InheritedVisibility, Option<&Visibility>, Option<&ChildOf>)| {
            match own {
                Some(Visibility::Hidden) => false,
                Some(_) if parent.is_none() => true,
                _ => seen.get(),
            }
        };
    drawn.retain(|body, holsters| {
        let stays = bodies.get(*body).is_ok_and(|(_, worn, seen, sim, id)| {
            // A body that joins or leaves the fight gets another id.
            let who = sim.map(|b| b.0).or(id.map(|id| id.0));
            shown(seen) && *worn == holsters.worn && who == Some(holsters.who)
        });
        if !stays {
            for effect in &holsters.effects {
                fx::stop_world_fx(&mut commands, *effect);
            }
        }
        stays
    });
    let Some(install) = install else {
        return;
    };
    for (entity, worn, seen, sim, id) in &bodies {
        if !shown(seen) || drawn.contains_key(&entity) {
            continue;
        }
        let who = match (sim, id) {
            (None, Some(id)) => id.0,
            _ => fx::actor_fx_id(&mut commands, entity, sim),
        };
        let files = (&*install.0, fx::hue_table(&install.0));
        let effects = worn
            .0
            .iter()
            .filter_map(|holster| {
                let fx = resting_fx(files, &holster.fx_spec, holster.hue_name.as_deref())?;
                let fx = worn_on((*fx).clone(), &holster.bone);
                Some(fx::spawn_actor_fx(&mut commands, fx, who))
            })
            .collect();
        let holsters = DrawnHolsters {
            who,
            worn: worn.clone(),
            effects,
        };
        drawn.insert(entity, holsters);
    }
}

fn apply_weapon_sound_types(
    commands: &mut Commands,
    root: Entity,
    weapons: &swtor_world::appearance::WeaponMeshes,
) {
    if weapons.melee_sound_type.is_none()
        && weapons.melee_offhand_sound_type.is_none()
        && weapons.ranged_sound_type.is_none()
        && weapons.ranged_offhand_sound_type.is_none()
    {
        return;
    }
    let m = weapons.melee_sound_type.clone();
    let mo = weapons.melee_offhand_sound_type.clone();
    let r = weapons.ranged_sound_type.clone();
    let ro = weapons.ranged_offhand_sound_type.clone();
    commands.entity(root).queue(move |mut e: EntityWorldMut| {
        if let Some(mut body) = e.get_mut::<SkinnedBody>() {
            body.melee_sound_type = m;
            body.melee_offhand_sound_type = mo;
            body.ranged_sound_type = r;
            body.ranged_offhand_sound_type = ro;
        }
    });
}

/// Dresses one area NPC in its whole look: the spawner's record's
/// appearance, every slot's mesh and material, skinned to the skeleton of
/// its own body type and playing that body type's idle. Answers whether it
/// drew anything; a reason it did not is put in the log.
#[allow(clippy::too_many_arguments)]
/// A `.gr2` model (and optional companion `.clo` cloth asset) decoded on a
/// worker thread so main-thread dressing avoids archive I/O and binary parsing.
#[derive(Debug, Clone)]
pub struct PrefetchedGr2 {
    pub model: fmt_swtor::gr2::Model,
    pub cloth: Option<fmt_swtor::clo::Cloth>,
}

/// A spawner's look, read from its record before anything is built: the
/// parts it wears, the skin and dyes its record names, and the face layers
/// over its head. Reading it once lets the materials and models be decoded
/// ahead on worker threads, which is where most of a look's cost is.
#[derive(Debug, Clone)]
pub struct AreaLook {
    pub outfit: viewer::appearance::Outfit,
    pub skin: Option<[u8; 3]>,
    pub skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    pub dyes: std::collections::HashMap<String, viewer::materials::Dye>,
    pub face: viewer::appearance::FaceLayers,
    /// The weapons the record carries, and each weapon model's material:
    /// looked up with the look, so dressing finds them read and decoded
    /// (a lightsaber's material cost ~60 ms on the main thread).
    pub weapons: viewer::appearance::WeaponMeshes,
    pub weapon_materials: Vec<String>,
    /// Pre-parsed `.gr2` models and companion `.clo` cloth assets keyed by
    /// lowercased install path.
    pub prefetched_models: std::collections::HashMap<String, std::sync::Arc<PrefetchedGr2>>,
    /// The scale the whole body is drawn at: the size of an NPC's record
    /// (`viewer::appearance::look_size`), and a cutscene placeable's own (the
    /// dropship's 0.75).
    pub scale: f32,
    /// A placeable's own offset of its visual from where it stands: metres
    /// and a turn in degrees (pitch, yaw, roll).
    pub placement: ([f32; 3], [f32; 3]),
}

/// Reads and parses every unique `.gr2` model (and companion `.clo` cloth file)
/// referenced by `look` on the calling thread, storing them in
/// `look.prefetched_models`.
pub fn prefetch_look_models(install: &tor_vfs::Install, look: &mut AreaLook) {
    let mut paths: Vec<String> = Vec::new();
    for part in &look.outfit.parts {
        if !part.mesh.is_empty() {
            paths.push(part.mesh.clone());
        }
        paths.extend(part.attachments.iter().cloned());
    }
    if let Some(melee) = &look.weapons.melee {
        paths.push(melee.clone());
    }
    if let Some(melee_offhand) = &look.weapons.melee_offhand {
        paths.push(melee_offhand.clone());
    }
    if let Some(ranged) = &look.weapons.ranged {
        paths.push(ranged.clone());
    }
    if let Some(ranged_offhand) = &look.weapons.ranged_offhand {
        paths.push(ranged_offhand.clone());
    }
    for path in paths {
        let key = path.to_ascii_lowercase();
        if look.prefetched_models.contains_key(&key) {
            continue;
        }
        let Some(Ok(bytes)) = install.read(&path) else {
            continue;
        };
        let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
            continue;
        };
        let cloth = if model.kind == fmt_swtor::gr2::Kind::Cloth {
            path.strip_suffix(".gr2")
                .or_else(|| path.strip_suffix(".GR2"))
                .map(|stem| format!("{stem}.clo"))
                .and_then(|clo_path| install.read(&clo_path))
                .and_then(Result::ok)
                .and_then(|clo_bytes| fmt_swtor::clo::read(&clo_bytes).ok())
        } else {
            None
        };
        look.prefetched_models
            .insert(key, std::sync::Arc::new(PrefetchedGr2 { model, cloth }));
    }
}

impl AreaLook {
    /// The materials this look will ask for, each with the dye it wears: what
    /// [`prefetch_look_materials`] can read before the look is built. A
    /// material's groups can wear different maps (a head's eyes are its
    /// second group), so each group's choice is named.
    pub fn material_jobs(&self) -> Vec<MaterialJob> {
        let mut jobs: Vec<MaterialJob> = Vec::new();
        for part in &self.outfit.parts {
            let is_hair_slot = part.slot == "hair"
                || part.slot == "beard"
                || (part.slot == "facehair"
                    && !part.mesh.to_ascii_lowercase().contains("cyber")
                    && !part
                        .material
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains("cyber"));
            let part_dye = if is_hair_slot {
                None
            } else {
                self.dyes.get(&part.slot).copied()
            };
            let eye_dye = self.dyes.get("eyes").copied();
            // The hair dye a hair slot's pieces are dressed with, as
            // `outfit_assets` asks for them.
            let hair = is_hair_slot
                .then(|| self.dyes.get("hair").copied())
                .flatten();
            for group in [None, Some(0), Some(1), Some(2), Some(3)] {
                let Some(path) = viewer::appearance::chosen_material(
                    group,
                    &part.overrides,
                    part.material.as_deref(),
                ) else {
                    continue;
                };
                let dye = if part.slot == "head" && Some(path) != part.material.as_deref() {
                    eye_dye
                } else if is_skin_group(part, group) {
                    None
                } else if is_twilek_hair_slot(&part.slot, &part.mesh, path) {
                    twilek_lekku_dye(self.skin, self.skin_palette, hair).or(part_dye)
                } else {
                    part_dye
                };
                if !jobs
                    .iter()
                    .any(|(other, had, had_hair)| other == path && *had == dye && *had_hair == hair)
                {
                    jobs.push((path.to_string(), dye, hair));
                }
            }
        }
        for path in &self.weapon_materials {
            if !jobs
                .iter()
                .any(|(other, had, hair)| other == path && had.is_none() && hair.is_none())
            {
                jobs.push((path.clone(), None, None));
            }
        }
        jobs
    }
}

/// The skins a look's head, hands, and hair-slot attachments wear, painted on
/// the calling (worker) thread with the same dress [`dress_part_shapes`] will
/// ask for, so the material it builds finds them done. The textures `decoded`
/// holds are not read again, and the skins `built` names are left out.
pub fn prepare_look_skins<'l>(
    install: &tor_vfs::Install,
    look: &AreaLook,
    decoded: impl IntoIterator<Item = &'l swtor_world::materials::Library>,
    built: &viewer::materials::BuiltSkins,
) -> Vec<viewer::materials::PreparedSkin> {
    let mut skins = LookSkins::of(look, &mut Default::default());
    skins
        .0
        .retain(|(path, dress)| !built.contains(&viewer::materials::dressed_key(path, dress)));
    skins.paint(install, decoded)
}

/// The skins one look wears that are still to be painted: each material's
/// install path and how it is worn.
pub struct LookSkins<'a>(Vec<(&'a str, viewer::materials::Dress<'a>)>);

impl<'a> LookSkins<'a> {
    /// What `look` wears without the skins `painted` names (by
    /// [`viewer::materials::dressed_key`]). The ones found here join it, so
    /// looks that share a skin and are asked with one `painted` have it
    /// painted once.
    pub fn of(look: &'a AreaLook, painted: &mut std::collections::HashSet<String>) -> Self {
        if look.skin.is_none() && look.skin_palette.is_none() {
            return Self(vec![]);
        }
        let mut out = vec![];
        for part in &look.outfit.parts {
            let is_hair_slot = part.slot == "hair"
                || part.slot == "beard"
                || (part.slot == "facehair"
                    && !part.mesh.to_ascii_lowercase().contains("cyber")
                    && !part
                        .material
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains("cyber"));
            let part_dye = if is_hair_slot {
                None
            } else {
                look.dyes.get(&part.slot).copied()
            };
            let part_hair = is_hair_slot
                .then(|| look.dyes.get("hair").copied())
                .flatten();
            let takes_slot_skin = SKIN_SLOTS.contains(&part.slot.as_str()) || part.slot == "hair";
            // A head's, hand's, or hair slot's own material (such as Zabrak
            // horns), and a garment's bare-skin group (which wears no dye).
            let own = takes_slot_skin
                .then(|| part.material.as_deref())
                .flatten()
                .map(|p| {
                    let lekku = is_twilek_hair_slot(&part.slot, &part.mesh, p)
                        .then(|| twilek_lekku_dye(look.skin, look.skin_palette, part_hair))
                        .flatten();
                    (p, lekku.or(part_dye))
                });
            let bare = part.skin_group.and_then(|skin| skin.hue).and_then(|group| {
                viewer::appearance::chosen_material(
                    Some(group),
                    &part.overrides,
                    part.material.as_deref(),
                )
                .map(|p| (p, None))
            });
            for (path, dye) in [own, bare].into_iter().flatten() {
                let dress = viewer::materials::Dress {
                    dye,
                    skin: look.skin,
                    skin_palette: look.skin_palette,
                    hair: part_hair,
                    face: (part.slot == "head").then_some(&look.face),
                    skin_by_shader: part.slot == "hair",
                };
                if painted.insert(viewer::materials::dressed_key(path, &dress)) {
                    out.push((path, dress));
                }
            }
        }
        Self(out)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Their materials' install paths, in lower case.
    fn paths(&self) -> std::collections::HashSet<String> {
        self.0
            .iter()
            .map(|(path, _)| path.to_ascii_lowercase())
            .collect()
    }

    /// Paints them on the calling (worker) thread, without reading the
    /// textures `decoded` holds again.
    pub fn paint<'l>(
        &self,
        install: &tor_vfs::Install,
        decoded: impl IntoIterator<Item = &'l swtor_world::materials::Library>,
    ) -> Vec<viewer::materials::PreparedSkin> {
        if self.is_empty() {
            return vec![];
        }
        let mut inner = skin_textures();
        for library in decoded {
            inner.share(library);
        }
        self.paint_with(install, &mut inner)
    }

    fn paint_with(
        &self,
        install: &tor_vfs::Install,
        inner: &mut swtor_world::materials::Library,
    ) -> Vec<viewer::materials::PreparedSkin> {
        self.0
            .iter()
            .filter_map(|(path, dress)| {
                viewer::materials::prepare_skin(inner, install, path, *dress)
            })
            .collect()
    }
}

/// A library to read the textures of skins with. It resolves a material the
/// way the main thread's does, so it can tell which skins the shader paints.
fn skin_textures() -> swtor_world::materials::Library {
    let mut library =
        swtor_world::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET * 4);
    library.set_prefer_gpu_textures(true);
    library
}

/// Runs `work` on every item, the items shared between the cores at this
/// thread's own priority. Each core makes its state with `start` once, and it
/// comes back with that core's results.
fn on_cores<T: Sync, S: Send, R: Send>(
    items: &[T],
    start: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<(S, Vec<R>)> {
    let workers = tor_vfs::priority::workers().min(items.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut state = start();
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            break (state, done);
                        };
                        done.push(work(&mut state, item));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    })
}

/// Paints the skins of several looks on worker threads. `decoded` is what the
/// looks' materials were read into, and none of it is read again. A material
/// that several of the skins are painted from is decoded once.
pub fn paint_looks(
    install: &tor_vfs::Install,
    looks: &[LookSkins],
    decoded: &[(swtor_world::materials::Library, usize)],
) -> Vec<viewer::materials::PreparedSkin> {
    let skins: Vec<_> = looks
        .iter()
        .flat_map(|look| look.0.iter().copied())
        .collect();
    let mut by_material: Vec<(&str, Vec<viewer::materials::Dress>)> = Vec::new();
    for (path, dress) in &skins {
        let known = by_material
            .iter()
            .position(|(other, _)| other.eq_ignore_ascii_case(path));
        match known {
            Some(at) => by_material[at].1.push(*dress),
            None => by_material.push((*path, vec![*dress])),
        }
    }
    let read_library = || {
        let mut inner = skin_textures();
        for (library, _) in decoded {
            inner.share(library);
        }
        inner
    };
    let pixels: Vec<_> = on_cores(&by_material, read_library, |inner, (path, worn)| {
        let mut any = false;
        for dress in worn {
            any |= viewer::materials::decode_skin(inner, install, path, dress);
        }
        any
    })
    .into_iter()
    .filter(|(_, found)| found.contains(&true))
    .map(|(library, _)| library)
    .collect();
    if pixels.is_empty() {
        return vec![];
    }
    let paint_library = || {
        let mut inner = read_library();
        for library in &pixels {
            inner.share(library);
        }
        inner
    };
    on_cores(&skins, paint_library, |inner, (path, dress)| {
        viewer::materials::prepare_skin(inner, install, path, *dress)
    })
    .into_iter()
    .flat_map(|(_, painted)| painted)
    .flatten()
    .collect()
}

/// The materials the weapon models name, as install paths, the way
/// [`weapon_assets`] reads them.
fn weapon_material_paths(
    install: &tor_vfs::Install,
    weapons: &viewer::appearance::WeaponMeshes,
) -> Vec<String> {
    let mut paths = Vec::new();
    for held in held_weapons(weapons, false) {
        let Some(Ok(bytes)) = install.read(held.path) else {
            continue;
        };
        let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
            continue;
        };
        for name in &model.materials {
            if let Some(path) = fmt_swtor::mat::install_path(name)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
    }
    paths
}

/// An animated placeable dressed as a one-part body on its own skeleton
/// ([`swtor_world::appearance::placeable_rig`]): a cutscene's dropship.
pub fn placeable_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    record: &str,
) -> Result<AreaLook, String> {
    let (body_type, mesh, material, scale, offset, turn) =
        swtor_world::appearance::placeable_rig_placed(install, catalog, record)?;
    Ok(AreaLook {
        outfit: viewer::appearance::Outfit {
            body_type,
            parts: vec![viewer::appearance::Part {
                slot: "creature".into(),
                model: 0,
                mesh,
                material,
                // The spec's later materials draw the mesh's later groups.
                overrides: swtor_world::appearance::placeable_group_materials(record)
                    .into_iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, m)| (i as i32, m))
                    .collect(),
                attachments: vec![],
                skin_group: None,
            }],
            no_index: vec![],
            unresolved: vec![],
            player: false,
        },
        skin: None,
        skin_palette: None,
        dyes: Default::default(),
        face: Default::default(),
        weapons: Default::default(),
        weapon_materials: vec![],
        prefetched_models: Default::default(),
        scale,
        placement: (offset, turn),
    })
}

/// A spawner's look, read from the record it spawns. The same reading
/// `dress_area_npc` does, kept so it is done once.
pub fn read_area_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
) -> Result<AreaLook, String> {
    if spawner.fqn.starts_with("plc.") {
        return placeable_look(install, catalog, &spawner.fqn);
    }
    let (appearance, scale) =
        viewer::appearance::sized_appearance_for_spawner(install, catalog, spawner)?;
    let outfit = viewer::appearance::outfit_for_appearance(install, &appearance);
    let weapons =
        viewer::appearance::weapon_meshes_for_spawner(install, catalog, spawner, &outfit.body_type);
    // The colours the record names: the character's own skin, and the dye
    // its garment slots carry. A missing table leaves the art's own colours.
    Ok(AreaLook {
        skin: viewer::appearance::skin_colour(install, &appearance),
        skin_palette: viewer::appearance::skin_palette_with_catalog(install, catalog, &appearance),
        dyes: viewer::appearance::look_dyes_with_catalog(install, catalog, &appearance),
        face: viewer::appearance::face_layers(install, &appearance),
        weapon_materials: weapon_material_paths(install, &weapons),
        weapons,
        prefetched_models: Default::default(),
        outfit,
        scale,
        placement: ([0.0; 3], [0.0; 3]),
    })
}

/// Reads the materials of `looks` on worker threads, each thread with its
/// own library, and paints the skins they wear there too. `library` takes
/// what they made, so the look that is dressed next finds it done. Answers
/// how many materials were read. One look's materials cost about 80 ms a part
/// on one thread, and a look is eight parts.
pub fn prefetch_look_materials(
    install: &tor_vfs::Install,
    looks: &[&AreaLook],
    library: &mut viewer::materials::Library,
) -> usize {
    let jobs: Vec<_> = looks.iter().flat_map(|look| look.material_jobs()).collect();
    let made = decode_look_materials(install, &jobs);
    let mut painted = std::collections::HashSet::new();
    let skins: Vec<_> = looks
        .iter()
        .map(|look| LookSkins::of(look, &mut painted))
        .collect();
    library.add_prepared(paint_looks(install, &skins, &made));
    let mut read = 0;
    for (mut made, count) in made {
        library.absorb(&mut made);
        read += count;
    }
    read
}

/// A material a look's dressing will ask for: its install path, the dye
/// over it, and the hair dye a hair slot's pieces wear.
pub type MaterialJob = (
    String,
    Option<viewer::materials::Dye>,
    Option<viewer::materials::Dye>,
);

/// The decoding half of [`prefetch_look_materials`]: each worker thread's
/// library of decoded maps and how many it read, for a library to absorb.
/// No Bevy assets are touched, so it can run off the main thread.
pub fn decode_look_materials(
    install: &tor_vfs::Install,
    jobs: &[MaterialJob],
) -> Vec<(swtor_world::materials::Library, usize)> {
    decode_look_materials_capped(install, jobs, viewer::materials::HEAD_MAX_SIDE)
}

/// Same as [`decode_look_materials`], with an explicit maximum texture side
/// (`PROP_MAX_SIDE` for streamed area/crowd NPCs to keep VRAM bounded).
pub fn decode_look_materials_capped(
    install: &tor_vfs::Install,
    jobs: &[MaterialJob],
    max_side: u32,
) -> Vec<(swtor_world::materials::Library, usize)> {
    if jobs.is_empty() {
        return Vec::new();
    }
    let workers = tor_vfs::priority::workers().min(jobs.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| {
                tor_vfs::priority::inherit(prio);
                let mut mine =
                    swtor_world::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
                // As the library that takes these resolves them.
                mine.set_prefer_gpu_textures(true);
                let mut read = 0;
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((path, dye, hair)) = jobs.get(i) else {
                        break;
                    };
                    if mine
                        .capped_maps_dyed_hair(
                            install,
                            path,
                            max_side,
                            swtor_world::materials::Maps::All,
                            *dye,
                            *hair,
                        )
                        .is_some()
                    {
                        read += 1;
                    }
                }
                (mine, read)
            }));
        }
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    })
}

/// Result of attempting to dress a placed area NPC spawner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DressAreaOutcome {
    /// A new dressed root entity was spawned.
    Spawned(Entity),
    /// Another spawner with the same look already stands within 1.5 m, so no
    /// duplicate body was spawned.
    Deduplicated,
    /// The spawner's look could not be dressed.
    Failed,
}

#[allow(clippy::too_many_arguments)]
pub fn dress_area_npc(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
    read: Option<&AreaLook>,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    placed: &mut Vec<(String, Vec3, String)>,
    aliases: &mut std::collections::HashMap<String, String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> DressAreaOutcome {
    let mut mesh_cache = OutfitMeshCache::default();
    dress_area_npc_cached(
        commands,
        game,
        install,
        catalog,
        spawner,
        read,
        sets,
        clip_names,
        placed,
        aliases,
        library,
        &mut mesh_cache,
        meshes,
        materials,
        images,
        spawner.encounter.is_none(),
    )
}

/// Same as [`dress_area_npc`], reusing skinned part meshes across NPCs via
/// `mesh_cache`. When `allow_dedup` is `false` (or `spawner.encounter.is_some()`),
/// 1.5 m look deduplication is skipped so combat and encounter NPCs are never dropped.
#[allow(clippy::too_many_arguments)]
pub fn dress_area_npc_cached(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
    read: Option<&AreaLook>,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    placed: &mut Vec<(String, Vec3, String)>,
    aliases: &mut std::collections::HashMap<String, String>,
    library: &mut viewer::materials::Library,
    mesh_cache: &mut OutfitMeshCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    allow_dedup: bool,
) -> DressAreaOutcome {
    // `OPENHERO_LOOK_TIMING=1` names what one look costs, split into reading
    // its record, building its meshes and materials, and spawning it.
    let timing = look_timing();
    let started = std::time::Instant::now();
    // A look the area already read is used as it is; otherwise its record is
    // read here, which is what a caller that did not prefetch gets.
    let late;
    let (scale, outfit, skin, skin_palette, dyes, face, weapons) = match read {
        Some(read) => (
            read.scale,
            &read.outfit,
            read.skin,
            read.skin_palette,
            &read.dyes,
            &read.face,
            &read.weapons,
        ),
        None => {
            let (appearance, scale) =
                match viewer::appearance::sized_appearance_for_spawner(install, catalog, spawner) {
                    Ok(sized) => sized,
                    Err(e) => {
                        game.log.push(format!("look {}: {e}", spawner.name));
                        return DressAreaOutcome::Failed;
                    }
                };
            let outfit = viewer::appearance::outfit_for_appearance(install, &appearance);
            let weapons = viewer::appearance::weapon_meshes_for_spawner(
                install,
                catalog,
                spawner,
                &outfit.body_type,
            );
            late = AreaLook {
                skin: viewer::appearance::skin_colour(install, &appearance),
                skin_palette: viewer::appearance::skin_palette_with_catalog(
                    install,
                    catalog,
                    &appearance,
                ),
                dyes: viewer::appearance::look_dyes_with_catalog(install, catalog, &appearance),
                face: viewer::appearance::face_layers(install, &appearance),
                weapon_materials: vec![],
                weapons,
                prefetched_models: Default::default(),
                outfit,
                scale,
                placement: ([0.0; 3], [0.0; 3]),
            };
            (
                late.scale,
                &late.outfit,
                late.skin,
                late.skin_palette,
                &late.dyes,
                &late.face,
                &late.weapons,
            )
        }
    };
    let read_ms = started.elapsed().as_secs_f64() * 1000.0;
    let Some(look) = dedup_look(game, spawner, outfit, allow_dedup, placed, aliases) else {
        return DressAreaOutcome::Deduplicated;
    };
    let at = Vec3::from(spawner.position);
    if look_trace() {
        println!(
            "look trace {}: body {}, parts {:?}, unresolved {:?}",
            spawner.name,
            outfit.body_type,
            outfit
                .parts
                .iter()
                .map(|p| format!("{} {}", p.slot, p.mesh))
                .collect::<Vec<_>>(),
            outfit.unresolved
        );
    }
    let Some(set) = body_set(install, game, sets, clip_names, &outfit.body_type) else {
        return DressAreaOutcome::Failed;
    };
    let built_at = std::time::Instant::now();
    let prefetched_models = read.map(|r| &r.prefetched_models);
    let mut assets = outfit_assets_cached_with_models(
        install,
        outfit,
        &set,
        skin,
        skin_palette,
        dyes,
        face,
        prefetched_models,
        library,
        mesh_cache,
        meshes,
        materials,
        images,
    );
    let build_ms = built_at.elapsed().as_secs_f64() * 1000.0;
    // Read with the look, on a worker when the area prefetched it.
    let weapons_at = std::time::Instant::now();
    let weapons = weapons.clone();
    for held in held_weapons(&weapons, false) {
        let HeldWeapon { slot, path, .. } = held;
        let prefetched_weapon = prefetched_models
            .and_then(|map| map.get(&path.to_ascii_lowercase()))
            .map(|p| &p.model);
        if let Some(mut part) = weapon_assets_with_model(
            install,
            path,
            slot,
            held.fx,
            prefetched_weapon,
            library,
            meshes,
            materials,
            images,
        ) {
            game.log.push(format!(
                "look {}: {slot} weapon {}",
                spawner.name,
                file_name(path)
            ));
            if held.ranged {
                part.weapon_color = weapons.ranged_hue.clone();
            }
            part.stow = held.stow.cloned();
            assets.parts.push(part);
        }
    }
    if !has_body(&assets.parts) {
        note_no_body(game, spawner, outfit);
        return DressAreaOutcome::Failed;
    }
    let asset_hashes = collect_outfit_hashes(
        &outfit,
        Some(&weapons),
        read.map_or(&[], |r| r.weapon_materials.as_slice()),
    );
    placed.push((look, at, spawner.name.clone()));
    let root = commands
        .spawn((
            Transform::from_translation(Vec3::from(spawner.position))
                .with_rotation(viewer::model::npc_spawn_rotation(spawner.rotation))
                .with_scale(Vec3::splat(scale)),
            Visibility::Inherited,
            AreaNpc,
            OwnSize(scale),
            NpcSpawner(spawner.fqn.clone()),
            NpcPlacement(spawner.clone()),
            NpcAssetHashes(asset_hashes),
        ))
        .id();
    let line = format!(
        "look {}: body {}, {} parts, at {:.1?}",
        spawner.name,
        outfit.body_type,
        assets.parts.len(),
        spawner.position
    );
    println!("{line}");
    game.log.push(line);
    if skin.is_some() || !dyes.is_empty() {
        let line = format!(
            "look {}: skin {skin:?}, {} dyed slot(s)",
            spawner.name,
            dyes.len()
        );
        println!("{line}");
        game.log.push(line);
    }
    if !assets.cloth_inverse_binds.is_empty() {
        let line = format!(
            "look {}: {} cloth joints for its hair and skirts",
            spawner.name,
            assets.cloth_inverse_binds.len()
        );
        println!("{line}");
        game.log.push(line);
    }
    let weapons_ms = weapons_at.elapsed().as_secs_f64() * 1000.0;
    let attach_at = std::time::Instant::now();
    attach_outfit_with_meshes(
        commands,
        &set,
        root,
        assets,
        false,
        (outfit.body_type.as_str(), Some(spawner.name.as_str())),
        meshes,
        Some(mesh_cache),
    );
    apply_weapon_sound_types(commands, root, &weapons);
    apply_holsters(commands, root, &weapons);
    if let Some((offset, [pitch, yaw, roll])) = read.map(|r| r.placement)
        && (offset != [0.0; 3] || [pitch, yaw, roll] != [0.0; 3])
    {
        let placement =
            Transform::from_translation(Vec3::from(offset)).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                yaw.to_radians(),
                pitch.to_radians(),
                roll.to_radians(),
            ));
        commands.entity(root).queue(move |mut e: EntityWorldMut| {
            if let Some(mut body) = e.get_mut::<SkinnedBody>() {
                body.placement = placement;
            }
        });
    }
    if timing {
        eprintln!(
            "look timing {}: weapons {weapons_ms:.0} ms, attach {:.0} ms",
            spawner.name,
            attach_at.elapsed().as_secs_f64() * 1000.0
        );
    }
    if timing {
        eprintln!(
            "look timing {}: {} parts, record {read_ms:.0} ms, meshes and materials {build_ms:.0} ms, joints and spawn {:.0} ms, {:.0} ms in all",
            spawner.name,
            outfit.parts.len(),
            started.elapsed().as_secs_f64() * 1000.0 - read_ms - build_ms,
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    DressAreaOutcome::Spawned(root)
}

/// Checks 1.5 m look deduplication when `allow_dedup` is true and the spawner
/// is not part of an encounter. Returns `None` when deduplicated (recording an
/// alias), or `Some(look_key)` when the NPC should be spawned.
fn dedup_look(
    game: &mut Game,
    spawner: &viewer::model::Spawner,
    outfit: &viewer::appearance::Outfit,
    allow_dedup: bool,
    placed: &[(String, Vec3, String)],
    aliases: &mut std::collections::HashMap<String, String>,
) -> Option<String> {
    let look: String = std::iter::once(outfit.body_type.as_str())
        .chain(outfit.parts.iter().map(|part| part.mesh.as_str()))
        .collect::<Vec<_>>()
        .join("|");
    let at = Vec3::from(spawner.position);
    if allow_dedup
        && spawner.encounter.is_none()
        && let Some((_, _, kept)) = placed
            .iter()
            .find(|(other, place, _)| *other == look && place.distance(at) < 1.5)
    {
        aliases.insert(spawner.name.clone(), kept.clone());
        game.log.push(format!(
            "look {}: the same as {kept}, drawn once",
            spawner.name
        ));
        return None;
    }
    Some(look)
}

/// Main-thread counterpart of [`prepare_npc_geometry`]: deduplicates near-identical
/// ambient NPCs when `allow_dedup` is true and `spawner.encounter.is_none()`,
/// re-checks `mesh_cache` before uploading worker-built meshes, resolves
/// materials from `library`, and spawns the rigged body with [`attach_outfit_inner`].
#[allow(clippy::too_many_arguments)]
pub fn dress_area_npc_prepared(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    spawner: &viewer::model::Spawner,
    read: &AreaLook,
    prepared: PreparedNpcGeometry,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    placed: &mut Vec<(String, Vec3, String)>,
    aliases: &mut std::collections::HashMap<String, String>,
    library: &mut viewer::materials::Library,
    mesh_cache: &mut OutfitMeshCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    allow_dedup: bool,
) -> DressAreaOutcome {
    let timing = look_timing();
    let started = std::time::Instant::now();
    let outfit = &read.outfit;
    let Some(look) = dedup_look(game, spawner, outfit, allow_dedup, placed, aliases) else {
        return DressAreaOutcome::Deduplicated;
    };
    let at = Vec3::from(spawner.position);
    if look_trace() {
        println!(
            "look trace {}: body {}, parts {:?}, unresolved {:?}",
            spawner.name,
            outfit.body_type,
            outfit
                .parts
                .iter()
                .map(|p| format!("{} {}", p.slot, p.mesh))
                .collect::<Vec<_>>(),
            outfit.unresolved
        );
    }
    let PreparedNpcGeometry {
        body_type: prepared_body_type,
        set,
        parts: prepared_parts,
        cloth,
        cloth_inverse_binds,
        notes: _,
    } = prepared;
    if prepared_body_type != outfit.body_type {
        game.log.push(format!(
            "look {}: prepared geometry body type {prepared_body_type} does not match look body type {}",
            spawner.name, outfit.body_type
        ));
        return DressAreaOutcome::Failed;
    }
    sets.entry(outfit.body_type.clone())
        .or_insert_with(|| Some(set.clone()));

    let mut steps = DressSteps::new(&spawner.name);
    let mut untextured: Option<Handle<StandardMaterial>> = None;
    let mut default_weapon_mat: Option<Handle<StandardMaterial>> = None;
    let mut material_ms = 0.0f64;
    let mut outfit_parts: Vec<OutfitPart> = Vec::with_capacity(prepared_parts.len());

    let fallback_read = |path: &str| -> Result<Vec<u8>, String> {
        install
            .read(path)
            .ok_or_else(|| format!("{} is not in the install", file_name(path)))?
            .map(|bytes| bytes.to_vec())
            .map_err(|e| e.to_string())
    };
    let mut fallback_cloth_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut fallback_cloth_pieces: Vec<ClothPiece> = Vec::new();
    let mut fallback_cloth_inv: Vec<fmt_swtor::gr2::Mat4> = Vec::new();
    let mut fallback_notes: Vec<String> = Vec::new();

    for prep_part in prepared_parts {
        if let Some(part_idx) = prep_part.outfit_part_index {
            let Some(part) = outfit.parts.get(part_idx) else {
                continue;
            };
            let mut shapes: Vec<PieceMesh> = Vec::new();
            for piece in prep_part.pieces {
                match piece {
                    PreparedPiece::Cached {
                        cache_key,
                        raw_path,
                        npc_head,
                    } => {
                        if let Some(cached) = mesh_cache.pieces.get(&cache_key) {
                            shapes.extend(cached.iter().cloned());
                        } else {
                            let mut owned_model;
                            let model_and_cloth: Option<(
                                &fmt_swtor::gr2::Model,
                                Option<&fmt_swtor::clo::Cloth>,
                            )> = if let Some(prefetched) =
                                read.prefetched_models.get(&raw_path.to_ascii_lowercase())
                            {
                                if npc_head {
                                    owned_model = prefetched.model.clone();
                                    tails_follow_the_neck(&mut owned_model);
                                    Some((&owned_model, prefetched.cloth.as_ref()))
                                } else {
                                    Some((&prefetched.model, prefetched.cloth.as_ref()))
                                }
                            } else if let Ok(bytes) = fallback_read(&raw_path)
                                && let Ok(model) = fmt_swtor::gr2::read(&bytes)
                            {
                                owned_model = model;
                                if npc_head {
                                    tails_follow_the_neck(&mut owned_model);
                                }
                                Some((&owned_model, None))
                            } else {
                                None
                            };
                            if let Some((model_ref, prefetched_cloth)) = model_and_cloth {
                                let is_cloth = model_ref.kind == fmt_swtor::gr2::Kind::Cloth;
                                if is_cloth {
                                    take_cloth_with(
                                        model_ref,
                                        &raw_path,
                                        &fallback_read,
                                        prefetched_cloth,
                                        &set.skeleton,
                                        &set.rig,
                                        Some(&mut mesh_cache.cloth),
                                        &mut fallback_cloth_at,
                                        &mut fallback_cloth_inv,
                                        &mut fallback_cloth_pieces,
                                        &mut fallback_notes,
                                    );
                                }
                                let pieces =
                                    skinned_pieces(model_ref, &set, meshes, &fallback_cloth_at);
                                if !is_cloth {
                                    mesh_cache.pieces.insert(cache_key, pieces.clone());
                                }
                                shapes.extend(pieces);
                            }
                        }
                    }
                    PreparedPiece::Built {
                        cache_key,
                        meshes: built,
                    } => {
                        if let Some(key) = cache_key {
                            // Re-check `mesh_cache.pieces` before calling `meshes.add`
                            // so concurrent worker misses share one uploaded mesh.
                            if let Some(cached) = mesh_cache.pieces.get(&key) {
                                shapes.extend(cached.iter().cloned());
                            } else {
                                let uploaded: Vec<PieceMesh> = built
                                    .into_iter()
                                    .map(|p| PieceMesh {
                                        mesh: meshes.add(p.mesh),
                                        has_skin: p.has_skin,
                                        group: p.group,
                                        used_bones: p.used_bones,
                                        lod: p.lod,
                                    })
                                    .collect();
                                mesh_cache.pieces.insert(key, uploaded.clone());
                                shapes.extend(uploaded);
                            }
                        } else {
                            for p in built {
                                shapes.push(PieceMesh {
                                    mesh: meshes.add(p.mesh),
                                    has_skin: p.has_skin,
                                    group: p.group,
                                    used_bones: p.used_bones,
                                    lod: p.lod,
                                });
                            }
                        }
                    }
                    PreparedPiece::Weapon { .. } => {}
                }
            }
            if shapes.is_empty() {
                continue;
            }
            steps.mark("a part's meshes");
            outfit_parts.push(dress_part_shapes(
                install,
                part,
                shapes,
                read.skin,
                read.skin_palette,
                &read.dyes,
                &read.face,
                library,
                materials,
                images,
                &mut untextured,
                &mut material_ms,
            ));
            steps.mark(&format!("materials of {}", part.slot));
        } else {
            let mut pieces = Vec::with_capacity(prep_part.pieces.len());
            for piece in prep_part.pieces {
                if let PreparedPiece::Weapon {
                    mesh,
                    material,
                    weapon_fx,
                    transform,
                } = piece
                {
                    // An effect's anchor is not drawn.
                    let material = match mesh {
                        Some(_) => weapon_material(
                            install,
                            material.as_deref(),
                            &mut default_weapon_mat,
                            library,
                            materials,
                            images,
                        ),
                        None => Handle::default(),
                    };
                    pieces.push(OutfitPiece {
                        weapon_fx,
                        mesh: mesh.map(|m| meshes.add(m)),
                        has_skin: false,
                        used_bones: Vec::new(),
                        lod: None,
                        shader: library.character_shader(&material),
                        palette: library.character_palette(&material),
                        material,
                        is_eye: false,
                        transform,
                    });
                }
            }
            if pieces.is_empty() {
                continue;
            }
            if let Some(name) = prep_part.weapon_model_name {
                game.log.push(format!(
                    "look {}: {} weapon {name}",
                    spawner.name, prep_part.slot
                ));
            }
            outfit_parts.push(OutfitPart {
                slot: prep_part.slot,
                pieces,
                weapon: prep_part.weapon,
                on_back: prep_part.on_back,
                stow: prep_part.stow,
                muzzle: prep_part.muzzle,
                weapon_attachments: prep_part.weapon_attachments,
                weapon_color: prep_part.weapon_color,
            });
        }
    }

    if !has_body(&outfit_parts) {
        note_no_body(game, spawner, outfit);
        return DressAreaOutcome::Failed;
    }

    steps.mark("weapons");
    let asset_hashes = collect_outfit_hashes(outfit, Some(&read.weapons), &read.weapon_materials);
    placed.push((look, at, spawner.name.clone()));
    let root = commands
        .spawn((
            Transform::from_translation(Vec3::from(spawner.position))
                .with_rotation(viewer::model::npc_spawn_rotation(spawner.rotation))
                .with_scale(Vec3::splat(read.scale)),
            Visibility::Inherited,
            AreaNpc,
            OwnSize(read.scale),
            NpcSpawner(spawner.fqn.clone()),
            NpcPlacement(spawner.clone()),
            NpcAssetHashes(asset_hashes),
        ))
        .id();
    let line = format!(
        "look {}: body {}, {} parts, at {:.1?}",
        spawner.name,
        outfit.body_type,
        outfit_parts.len(),
        spawner.position
    );
    println!("{line}");
    game.log.push(line);
    if read.skin.is_some() || !read.dyes.is_empty() {
        let line = format!(
            "look {}: skin {:?}, {} dyed slot(s)",
            spawner.name,
            read.skin,
            read.dyes.len()
        );
        println!("{line}");
        game.log.push(line);
    }
    if !cloth_inverse_binds.is_empty() {
        let line = format!(
            "look {}: {} cloth joints for its hair and skirts",
            spawner.name,
            cloth_inverse_binds.len()
        );
        println!("{line}");
        game.log.push(line);
    }
    steps.mark("spawning");
    let attach_at = std::time::Instant::now();
    attach_outfit_inner(
        commands,
        &set,
        root,
        outfit_parts,
        cloth,
        cloth_inverse_binds,
        false,
        (outfit.body_type.as_str(), Some(spawner.name.as_str())),
        Some(meshes),
        Some(&mut mesh_cache.merged),
    );
    steps.mark("attaching");
    apply_weapon_sound_types(commands, root, &read.weapons);
    apply_holsters(commands, root, &read.weapons);
    let (offset, [pitch, yaw, roll]) = read.placement;
    if offset != [0.0; 3] || [pitch, yaw, roll] != [0.0; 3] {
        let placement =
            Transform::from_translation(Vec3::from(offset)).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                yaw.to_radians(),
                pitch.to_radians(),
                roll.to_radians(),
            ));
        commands.entity(root).queue(move |mut e: EntityWorldMut| {
            if let Some(mut body) = e.get_mut::<SkinnedBody>() {
                body.placement = placement;
            }
        });
    }
    if timing {
        eprintln!(
            "look timing {}: prepared materials {material_ms:.0} ms, attach {:.0} ms, {:.0} ms total",
            spawner.name,
            attach_at.elapsed().as_secs_f64() * 1000.0,
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    DressAreaOutcome::Spawned(root)
}

/// The skeleton and clips for a body type, read once a run. A body type
/// whose clips cannot be read is remembered as a failure, so every NPC of
/// that type costs one attempt rather than one each.
pub fn body_set(
    install: &tor_vfs::Install,
    game: &mut Game,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    body_type: &str,
) -> Option<std::sync::Arc<AnimationSet>> {
    let _ = clip_names;
    sets.entry(body_type.to_string())
        .or_insert_with(|| match cached_body_set(install, body_type) {
            Ok(set) => Some(set),
            Err(e) => {
                game.log.push(format!("look: body type {body_type}: {e}"));
                None
            }
        })
        .clone()
}

/// The install's clip names ([`swtor_world::clips::game_clip_names`]): a
/// walk of the whole archive index, done once for the run.
pub fn cached_clip_names(install: &tor_vfs::Install) -> &'static str {
    static NAMES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| swtor_world::clips::game_clip_names(install))
}

/// [`cached_clip_names`] in lower case (ASCII only, so every byte stays
/// where it was), for [`swtor_world::clips::choose_in`].
pub fn cached_clip_names_lower(install: &tor_vfs::Install) -> &'static str {
    static LOWER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LOWER.get_or_init(|| cached_clip_names(install).to_ascii_lowercase())
}

/// One body type's animation set ([`body_type_set`]), built once for the
/// run and shared by every area after it: the set only depends on the
/// install. A loading screen's worker can build it ahead
/// ([`prefetch_body_sets`]); a caller that asks while that build runs waits
/// for it rather than building it again.
pub fn cached_body_set(
    install: &tor_vfs::Install,
    body_type: &str,
) -> Result<std::sync::Arc<AnimationSet>, String> {
    type Slot = std::sync::Arc<std::sync::OnceLock<Result<std::sync::Arc<AnimationSet>, String>>>;
    static SETS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Slot>>> =
        std::sync::LazyLock::new(Default::default);
    let slot = SETS
        .lock()
        .map(|mut sets| sets.entry(body_type.to_string()).or_default().clone())
        .map_err(|_| "body set cache poisoned".to_string())?;
    slot.get_or_init(|| {
        body_type_set(install, cached_clip_names(install), body_type).map(std::sync::Arc::new)
    })
    .clone()
}

/// Builds the animation sets of `body_types` into the run's cache on a
/// single sequential worker, so a loading screen pays for them instead of
/// the frame that dresses the first character of each body type without
/// spiking memory and I/O across parallel workers.
pub fn prefetch_body_sets(install: std::sync::Arc<tor_vfs::Install>, body_types: Vec<String>) {
    if body_types.is_empty() {
        return;
    }
    BODY_SETS_BUILDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    viewer::loaders::pool()
        .spawn(async move {
            let _ = cached_clip_names(&install);
            for body_type in body_types {
                let _ = cached_body_set(&install, &body_type);
            }
            BODY_SETS_BUILDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        })
        .detach();
}

/// How many [`prefetch_body_sets`] builds are still running.
static BODY_SETS_BUILDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether animation sets a loading screen asked for are still being built,
/// so it can keep showing until they are.
pub fn body_sets_building() -> bool {
    BODY_SETS_BUILDING.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// The player an area dresses, from `OPENHERO_PLAYER` (`env`) and the file the
/// creator saves to: a record's name, or a saved look's `look:<file>`. `None`
/// when the setting asks for no player. The loading screen's worker and
/// [`dress_env_player`] both ask here, so the look made ahead is the one worn.
fn chosen_player(env: Option<&str>, saved: Option<std::path::PathBuf>) -> Option<String> {
    // Without the setting: the player's own character, once the creator has
    // saved one, and until then the default test model.
    let list = env.map_or("character", str::trim);
    if list.is_empty() || list.eq_ignore_ascii_case("none") || list.eq_ignore_ascii_case("off") {
        return None;
    }
    // `OPENHERO_PLAYER=character` asks for the saved character by name. A
    // list separated by commas is tried in order, so
    // `character,npc.companion.jedi_knight.kira_carsen` is the saved
    // character when there is one and Kira until then.
    Some(pick_player(list, saved))
}

/// [`chosen_player`] for this run.
fn env_player() -> Option<String> {
    chosen_player(
        viewer::run_env::var("OPENHERO_PLAYER").ok().as_deref(),
        character_file(),
    )
}

/// The look the arriving player will wear, saved character or test model,
/// read off the main thread with the colours [`dress_unit`] dresses it in, so
/// a worker can make it before the arrival asks for it.
pub fn arriving_player_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
) -> Option<AreaLook> {
    arriving_player_plan(install, catalog).map(|(_, look)| look)
}

/// Who arrives and all they wear. A look made for one is good for another
/// arrival only when nothing here changed.
#[derive(Debug, Clone)]
pub struct ArrivingPlayer {
    /// The player record or `look:<path>`.
    name: String,
    weapon_record: Option<String>,
    appearance: fmt_swtor::appearance::Appearance,
    /// Snapshot of [`memory_allows_player_cache`] taken once per arrival so
    /// `/proc/meminfo` is not re-read on take/store.
    allow_cache: bool,
}

impl PartialEq for ArrivingPlayer {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.weapon_record == other.weapon_record
            && self.appearance == other.appearance
    }
}

/// The player record or saved look path chosen for arrival together with its
/// [`AreaLook`] and weapon models/materials.
pub fn arriving_player_plan(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
) -> Option<(ArrivingPlayer, AreaLook)> {
    let name = env_player()?;
    let allow_cache = memory_allows_player_cache();
    // Read each time, also for a cached look: it holds the gear worn now, and
    // the HUD notes which gear the body was dressed in as it is read.
    let who = ArrivingPlayer {
        appearance: player_appearance(install, catalog, &name).ok()?,
        weapon_record: filter_player_weapons(install, catalog),
        name,
        allow_cache,
    };
    if let Some(look) = cached_arriving_look(&who) {
        return Some((who, look));
    }
    let weapons = who.weapon_record.as_deref().unwrap_or(&who.name);
    let look = armed_player_look(install, catalog, &who.appearance, weapons);
    Some((who, look))
}

/// [`player_look`] with the weapons of the record `weapons`, and with the
/// models of both.
fn armed_player_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    appearance: &fmt_swtor::appearance::Appearance,
    weapons: &str,
) -> AreaLook {
    let mut look = player_look(install, catalog, appearance);
    look.weapons = resolve_weapons(install, catalog, weapons, &look.outfit.body_type);
    prefetch_look_models(install, &mut look);
    for path in [
        look.weapons.melee.as_deref(),
        look.weapons.melee_offhand.as_deref(),
        look.weapons.ranged.as_deref(),
        look.weapons.ranged_offhand.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(model) = look.prefetched_models.get(&path.to_ascii_lowercase())
            && let Some(mat_path) = model
                .model
                .materials
                .first()
                .and_then(|mat| fmt_swtor::mat::install_path(mat))
            && !look.weapon_materials.contains(&mat_path)
        {
            look.weapon_materials.push(mat_path);
        }
    }
    look
}

/// Makes the whole look of the player `name` on the calling (worker) thread,
/// for [`dress_made_player`]. Like [`dress_player`] it asks the host's filters
/// for the gear and the weapons, and it does so on this thread.
pub fn make_player_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    name: &str,
) -> Result<PlayerPrefetch, String> {
    let appearance = player_appearance(install, catalog, name)?;
    let weapons = filter_player_weapons(install, catalog);
    let weapons = weapons.as_deref().unwrap_or(name);
    let mut look = armed_player_look(install, catalog, &appearance, weapons);
    let mut made = prefetch_player(install, &mut look);
    made.name = name.to_string();
    made.look = Some(look);
    Ok(made)
}

/// The look [`dress_unit`] would dress the player's `appearance` in.
pub fn player_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    appearance: &fmt_swtor::appearance::Appearance,
) -> AreaLook {
    let mut outfit = viewer::appearance::outfit_for_appearance(install, appearance);
    outfit.player = true;
    AreaLook {
        skin: viewer::appearance::skin_colour(install, appearance),
        skin_palette: viewer::appearance::skin_palette_with_catalog(install, catalog, appearance),
        dyes: viewer::appearance::look_dyes_with_catalog(install, catalog, appearance),
        face: viewer::appearance::face_layers(install, appearance),
        weapon_materials: vec![],
        weapons: Default::default(),
        prefetched_models: Default::default(),
        outfit,
        scale: 1.0,
        placement: ([0.0; 3], [0.0; 3]),
    }
}

/// A look's materials decoded, skins painted and images built on a worker:
/// what [`dress_env_player`] takes before it dresses the player.
#[derive(Default)]
pub struct PlayerPrefetch {
    /// The `env_player` name or `look:<path>` this prefetch was built for.
    pub name: String,
    /// The precomputed look (outfit, skin, dyes, face, weapons) so the main
    /// thread does not recompute them.
    pub look: Option<AreaLook>,
    pub libraries: Vec<swtor_world::materials::Library>,
    pub images: Vec<((usize, bool), Image)>,
    /// The images for the maps the libraries left compressed for the GPU.
    pub gpu_images: Vec<((usize, bool), Image)>,
    pub skins: Vec<viewer::materials::PreparedSkin>,
    /// The look's models, for the player only.
    pub models: PreparedModels,
}

/// A look's models read, and their meshes and cloth built, on a worker.
#[derive(Clone, Default)]
pub struct PreparedModels {
    models: std::collections::HashMap<String, std::sync::Arc<PrefetchedGr2>>,
    /// Keyed as [`OutfitMeshCache`] keys them, without the ones the cache
    /// was given before. Shared via `Arc` so caching for area transitions is O(1).
    pieces: std::sync::Arc<std::collections::HashMap<(String, String), PreparedPieces>>,
    cloth: ClothCache,
    /// The cache these go to starts over: what it was given before is no
    /// longer counted on.
    start_over: bool,
}

type ClothCache =
    std::collections::HashMap<(String, String), std::sync::Arc<swtor_physics::cloth::BoundCloth>>;

/// One model's meshes, built on a worker.
#[derive(Clone)]
struct PreparedPieces {
    is_cloth: bool,
    joints: ClothJoints,
    meshes: Vec<PreparedMesh>,
}

/// What [`PreparedModels`] made for one [`OutfitMeshCache`] so far.
#[derive(Default)]
struct MadeMeshes {
    /// The models whose meshes the cache has, and the joints they were built
    /// with.
    pieces: std::collections::HashMap<(String, String), ClothJoints>,
    cloth: ClothCache,
}

impl PreparedModels {
    /// Reads and builds `look`'s models on the calling (worker) thread,
    /// without the meshes `before` says are built. What is made here joins it.
    fn build(
        install: &tor_vfs::Install,
        look: &mut AreaLook,
        set: &AnimationSet,
        before: &mut MadeMeshes,
    ) -> Self {
        prefetch_look_models(install, look);
        let read = |path: &str| -> Result<Vec<u8>, String> {
            install
                .read(path)
                .ok_or_else(|| format!("{} is not in the install", file_name(path)))?
                .map(|bytes| bytes.to_vec())
                .map_err(|e| e.to_string())
        };
        let mut made = PreparedModels {
            models: look.prefetched_models.clone(),
            cloth: std::mem::take(&mut before.cloth),
            ..Default::default()
        };
        // In the outfit's own order, so each mesh finds the cloth joints the
        // dressing would give it. The cloth's joints and simulation are the
        // dressing's to make.
        let mut cloth_at = std::collections::HashMap::new();
        let mut worn = std::collections::HashSet::new();
        let (mut binds, mut cloth, mut notes) = (vec![], vec![], vec![]);
        for part in &look.outfit.parts {
            let own = (!part.mesh.is_empty()).then_some(&part.mesh);
            // The dressing leaves out a part whose own model cannot be read,
            // attachments and all, so its cloth takes no joints here either.
            if own.is_some_and(|path| !made.models.contains_key(&path.to_ascii_lowercase())) {
                continue;
            }
            for (path, attached) in own
                .map(|path| (path, false))
                .into_iter()
                .chain(part.attachments.iter().map(|path| (path, true)))
            {
                let lower = path.to_ascii_lowercase();
                let Some(prefetched) = made.models.get(&lower) else {
                    continue;
                };
                let is_cloth = prefetched.model.kind == fmt_swtor::gr2::Kind::Cloth;
                if is_cloth {
                    take_cloth_with(
                        &prefetched.model,
                        path,
                        &read,
                        prefetched.cloth.as_ref(),
                        &set.skeleton,
                        &set.rig,
                        Some(&mut made.cloth),
                        &mut cloth_at,
                        &mut binds,
                        &mut cloth,
                        &mut notes,
                    );
                }
                let npc_head =
                    !attached && look.outfit.player && is_npc_head(&part.slot, &part.mesh);
                let mut key = (set.rig.clone(), lower);
                let mut model = std::borrow::Cow::Borrowed(&prefetched.model);
                if npc_head {
                    key.1.push_str("#player");
                    tails_follow_the_neck(model.to_mut());
                }
                // A model worn twice is drawn as it was worn first.
                if !worn.insert(key.clone()) {
                    continue;
                }
                let joints = cloth_joints(&model, set, &cloth_at);
                if before.pieces.get(&key) == Some(&joints) {
                    continue;
                }
                let meshes = prepared_piece_meshes(&model, set, &cloth_at);
                before.pieces.insert(key.clone(), joints.clone());
                std::sync::Arc::make_mut(&mut made.pieces).insert(
                    key,
                    PreparedPieces {
                        is_cloth,
                        joints,
                        meshes,
                    },
                );
            }
        }
        before.cloth.clone_from(&made.cloth);
        made
    }

    /// Hands the built meshes to the renderer and to `cache`, which
    /// [`outfit_assets_cached_with_models`] looks in, and answers the read
    /// models.
    fn give(self, meshes: &mut Assets<Mesh>, cache: &mut OutfitMeshCache) -> ReadModels {
        if self.start_over {
            *cache = OutfitMeshCache::default();
        }
        cache.cloth.extend(self.cloth);
        match std::sync::Arc::try_unwrap(self.pieces) {
            Ok(pieces_map) => {
                for (key, built) in pieces_map {
                    let pieces = built
                        .meshes
                        .into_iter()
                        .map(|part| PieceMesh {
                            mesh: meshes.add(part.mesh),
                            has_skin: part.has_skin,
                            group: part.group,
                            used_bones: part.used_bones,
                            lod: part.lod,
                        })
                        .collect();
                    if built.is_cloth {
                        cache.cloth_pieces.insert(key, (built.joints, pieces));
                    } else {
                        cache.pieces.insert(key, pieces);
                    }
                }
            }
            Err(shared_pieces) => {
                for (key, built) in shared_pieces.iter() {
                    let pieces = built
                        .meshes
                        .iter()
                        .map(|part| PieceMesh {
                            mesh: meshes.add(part.mesh.clone()),
                            has_skin: part.has_skin,
                            group: part.group,
                            used_bones: part.used_bones.clone(),
                            lod: part.lod,
                        })
                        .collect();
                    if built.is_cloth {
                        cache
                            .cloth_pieces
                            .insert(key.clone(), (built.joints.clone(), pieces));
                    } else {
                        cache.pieces.insert(key.clone(), pieces);
                    }
                }
            }
        }
        self.models
    }
}

/// Models read ahead, by lower-case path.
type ReadModels = std::collections::HashMap<String, std::sync::Arc<PrefetchedGr2>>;

/// What looks made one after another for one [`viewer::materials::Library`]
/// and one [`OutfitMeshCache`] share, so the next look only reads and builds
/// what the last ones did not. It goes with those two: call
/// [`LookCache::library_replaced`] when the library alone is replaced, and
/// start a new one, and new meshes, when a look made with it is not dressed.
#[derive(Default)]
pub struct LookCache {
    models: ReadModels,
    meshes: MadeMeshes,
    /// The materials the library was given decoded.
    materials: Vec<MaterialJob>,
    /// The skins it was given painted, by [`viewer::materials::dressed_key`].
    skins: std::collections::HashSet<String>,
    /// The textures the last skins were painted from, so another skin colour
    /// or face paint does not read the head again.
    skin_textures: Option<swtor_world::materials::Library>,
}

/// How many models a [`LookCache`] keeps before it starts over with them and
/// their meshes.
const LOOK_CACHE_MODELS: usize = 64;

/// How many bytes of pixels a [`LookCache`] keeps to paint skins from before
/// it drops all but those of the look at hand.
const LOOK_CACHE_SKIN_BYTES: usize = 96 * 1024 * 1024;

/// [`PlayerPrefetch`] for a player's look, on the calling (worker) thread.
pub fn prefetch_player(install: &tor_vfs::Install, look: &mut AreaLook) -> PlayerPrefetch {
    prefetch_player_beyond(install, look, &mut LookCache::default())
}

/// [`PlayerPrefetch`] for an arriving player, reusing cached CPU-side look
/// and mesh data when the same character loads again and system memory allows.
/// Holds no GPU textures across screens.
pub fn prefetch_arriving_player(
    install: &tor_vfs::Install,
    who: &ArrivingPlayer,
    look: &mut AreaLook,
) -> PlayerPrefetch {
    let (mut cache, cached_models) = take_player_look_cache(who);
    let made = if let Some(models) = cached_models {
        // Reuse CPU-side meshes and models; still decode material/image data
        // into fresh CPU-only structures for this screen's library.
        let jobs = cache.new_materials(look.material_jobs());
        let libraries: Vec<_> = decode_look_materials(install, &jobs)
            .into_iter()
            .map(|(lib, _)| lib)
            .collect();
        let painted = LookSkins::of(look, &mut cache.skins);
        let skins = if painted.is_empty() {
            vec![]
        } else {
            let textures = cache.skin_textures(&painted.paths(), LOOK_CACHE_SKIN_BYTES);
            for library in &libraries {
                textures.share_materials(library, &painted.paths());
            }
            painted.paint_with(install, textures)
        };
        PlayerPrefetch {
            name: who.name.clone(),
            look: Some(look.clone()),
            images: viewer::materials::prebuild_images(&libraries),
            gpu_images: viewer::materials::prebuild_gpu_images(&libraries),
            skins,
            models,
            libraries,
        }
    } else {
        let mut made = prefetch_player_beyond(install, look, &mut cache);
        made.name = who.name.clone();
        made.look = Some(look.clone());
        made
    };
    store_player_look_cache(who.clone(), look.clone(), made.models.clone(), cache);
    made
}

/// CPU-only cache of the last player look so reloading the same screen reuses
/// the parsed look, meshes, cloth, and skin source textures without keeping
/// any GPU textures alive.
struct CachedPlayerLook {
    who: ArrivingPlayer,
    look: AreaLook,
    models: PreparedModels,
    cache: LookCache,
}

static PLAYER_LOOK_CACHE: std::sync::LazyLock<std::sync::Mutex<Option<CachedPlayerLook>>> =
    std::sync::LazyLock::new(Default::default);

/// Minimum available system RAM (512 MiB) required to retain the CPU-side
/// player look cache across screen reloads.
const MIN_AVAILABLE_RAM_KB: u64 = 512 * 1024;

fn parse_mem_available_kb(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemAvailable:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

/// The memory that programs can still take, in KiB. `None` where the system
/// does not tell it this way.
pub fn free_memory_kb() -> Option<u64> {
    parse_mem_available_kb(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn memory_allows_player_cache() -> bool {
    free_memory_kb().is_none_or(|kb| kb >= MIN_AVAILABLE_RAM_KB)
}

/// Forgets the look kept between areas. Call it when the files a look is made
/// from change, such as when an addon is turned on or off.
pub fn clear_player_look_cache() {
    if let Ok(mut slot) = PLAYER_LOOK_CACHE.lock() {
        *slot = None;
    }
}

fn cached_arriving_look(who: &ArrivingPlayer) -> Option<AreaLook> {
    if !who.allow_cache {
        if let Ok(mut slot) = PLAYER_LOOK_CACHE.lock() {
            *slot = None;
        }
        return None;
    }
    let guard = PLAYER_LOOK_CACHE.lock().ok()?;
    let entry = guard.as_ref()?;
    if entry.who == *who {
        Some(entry.look.clone())
    } else {
        None
    }
}

fn take_player_look_cache(who: &ArrivingPlayer) -> (LookCache, Option<PreparedModels>) {
    if !who.allow_cache {
        if let Ok(mut slot) = PLAYER_LOOK_CACHE.lock() {
            *slot = None;
        }
        return (LookCache::default(), None);
    }
    let Ok(mut guard) = PLAYER_LOOK_CACHE.lock() else {
        return (LookCache::default(), None);
    };
    let Some(mut entry) = guard.take() else {
        return (LookCache::default(), None);
    };
    if entry.who == *who {
        entry.cache.library_replaced();
        (entry.cache, Some(entry.models))
    } else {
        (LookCache::default(), None)
    }
}

fn store_player_look_cache(
    who: ArrivingPlayer,
    look: AreaLook,
    models: PreparedModels,
    cache: LookCache,
) {
    if !who.allow_cache {
        return;
    }
    if let Ok(mut guard) = PLAYER_LOOK_CACHE.lock() {
        *guard = Some(CachedPlayerLook {
            who,
            look,
            models,
            cache,
        });
    }
}

/// [`prefetch_player`] without the materials and skins `cache` says the
/// library already has. What is made here joins it.
pub fn prefetch_player_beyond(
    install: &tor_vfs::Install,
    look: &mut AreaLook,
    cache: &mut LookCache,
) -> PlayerPrefetch {
    let jobs = cache.new_materials(look.material_jobs());
    let libraries: Vec<_> = decode_look_materials(install, &jobs)
        .into_iter()
        .map(|(lib, _)| lib)
        .collect();
    let start_over = cache.models.len().max(cache.meshes.pieces.len()) > LOOK_CACHE_MODELS;
    if start_over {
        cache.models.clear();
        cache.meshes = Default::default();
    }
    look.prefetched_models
        .extend(cache.models.iter().map(|(k, m)| (k.clone(), m.clone())));
    let mut models = cached_body_set(install, &look.outfit.body_type)
        .map(|set| PreparedModels::build(install, look, &set, &mut cache.meshes))
        .unwrap_or_default();
    models.start_over = start_over;
    cache.models.clone_from(&look.prefetched_models);
    let painted = LookSkins::of(look, &mut cache.skins);
    let skins = if painted.is_empty() {
        vec![]
    } else {
        let textures = cache.skin_textures(&painted.paths(), LOOK_CACHE_SKIN_BYTES);
        // The skins' own materials alone: the clothes' are the larger part.
        for library in &libraries {
            textures.share_materials(library, &painted.paths());
        }
        painted.paint_with(install, textures)
    };
    PlayerPrefetch {
        name: String::new(),
        look: None,
        images: viewer::materials::prebuild_images(&libraries),
        gpu_images: viewer::materials::prebuild_gpu_images(&libraries),
        skins,
        models,
        libraries,
    }
}

impl LookCache {
    /// Forgets what the library was given: it was replaced by a new one. The
    /// models, meshes and skins' textures do not live there and are kept.
    pub fn library_replaced(&mut self) {
        self.materials.clear();
        self.skins.clear();
    }

    /// Drops every cached model, mesh, material job, painted skin, and skin
    /// texture library so a hot-reload reads fresh assets from the install.
    pub fn clear(&mut self) {
        self.models.clear();
        self.meshes = Default::default();
        self.materials.clear();
        self.skins.clear();
        self.skin_textures = None;
    }

    /// The textures skins are painted from. Past `most` bytes of them, only
    /// those of the materials at `paths` stay.
    fn skin_textures(
        &mut self,
        paths: &std::collections::HashSet<String>,
        most: usize,
    ) -> &mut swtor_world::materials::Library {
        let held = self.skin_textures.get_or_insert_with(skin_textures);
        if held.held_bytes() > most {
            let mut kept = skin_textures();
            kept.share_materials(held, paths);
            *held = kept;
        }
        held
    }

    /// The materials among `jobs` not asked for before, which join the cache.
    fn new_materials(&mut self, jobs: Vec<MaterialJob>) -> Vec<MaterialJob> {
        let new: Vec<_> = jobs
            .into_iter()
            .filter(|job| !self.materials.contains(job))
            .collect();
        self.materials.extend(new.iter().cloned());
        new
    }
}

#[cfg(test)]
mod look_cache_tests {
    #[test]
    fn a_later_look_only_reads_what_the_last_ones_did_not() {
        let job = |path: &str| (path.to_string(), None, None);
        let mut cache = super::LookCache::default();
        let first = vec![job("head"), job("chest")];
        assert_eq!(cache.new_materials(first.clone()), first);
        assert_eq!(
            cache.new_materials(vec![job("head"), job("boots")]),
            [job("boots")]
        );
        assert!(cache.new_materials(first).is_empty());
    }

    #[test]
    fn a_new_library_is_given_the_materials_again_but_not_the_meshes() {
        let jobs = vec![("head".to_string(), None, None)];
        let mut cache = super::LookCache::default();
        cache.new_materials(jobs.clone());
        cache.skins.insert("head".into());
        let mesh = ("rig".to_string(), "head".to_string());
        cache.meshes.pieces.insert(mesh.clone(), vec![]);
        cache.skin_textures(&Default::default(), 0);
        cache.library_replaced();
        assert_eq!(cache.new_materials(jobs.clone()), jobs);
        assert!(cache.skins.is_empty());
        assert!(cache.meshes.pieces.contains_key(&mesh));
        assert!(cache.skin_textures.is_some());
    }
}

impl PlayerPrefetch {
    /// Gives `library` the decoded maps, images and skins, and `mesh_cache`
    /// the meshes, and answers the models, for the dressing that follows.
    fn give(
        self,
        library: &mut viewer::materials::Library,
        meshes: &mut Assets<Mesh>,
        mesh_cache: &mut OutfitMeshCache,
    ) -> ReadModels {
        library.absorb_gpu_images(self.gpu_images);
        library.absorb_with_images(self.libraries, self.images);
        library.add_prepared(self.skins);
        self.models.give(meshes, mesh_cache)
    }
}

/// A cutscene-only cast member's look, read from its record the way
/// [`dress_cutscene_actor`] reads it.
fn record_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    record_fqn: &str,
) -> Option<AreaLook> {
    let appearance =
        viewer::appearance::appearance_for_record(install, catalog, record_fqn).ok()?;
    Some(AreaLook {
        skin: viewer::appearance::skin_colour(install, &appearance),
        skin_palette: viewer::appearance::skin_palette_with_catalog(install, catalog, &appearance),
        dyes: viewer::appearance::look_dyes_with_catalog(install, catalog, &appearance),
        face: viewer::appearance::face_layers(install, &appearance),
        weapon_materials: vec![],
        weapons: Default::default(),
        prefetched_models: Default::default(),
        outfit: viewer::appearance::outfit_for_appearance(install, &appearance),
        scale: viewer::appearance::size_for_record(install, catalog, record_fqn),
        placement: ([0.0; 3], [0.0; 3]),
    })
}

/// Cutscene-only cast looks made ahead, by lower-case record name.
static CAST_PREFETCH: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, PlayerPrefetch>>,
> = std::sync::LazyLock::new(Default::default);

/// How many [`prefetch_cast_looks`] workers are still running.
static CAST_PREFETCH_RUNNING: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Makes the looks of cast members a conversation will dress on its own
/// (a holocall's caller, whose body stands elsewhere in the area) on a
/// worker: materials decoded, skins painted, images built and the body
/// type's animation set read, so [`dress_cutscene_actor`] only adds the
/// Bevy assets. The opening scene's frame paid ~1.3 s for this.
///
/// `records` are the conversation's cast and `speakers` its speakers' ids
/// (named on the worker); a record whose short name one of `skip` contains
/// (an NPC standing near, a body already dressed) is left out, as the
/// conversation will not dress it.
pub fn prefetch_cast_looks(
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<viewer::talk::PrototypeCatalog>,
    mut records: Vec<String>,
    speakers: Vec<u64>,
    skip: Vec<String>,
) {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    CAST_PREFETCH_RUNNING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    viewer::loaders::pool()
        .spawn(async move {
            if !speakers.is_empty() {
                records.extend(catalog.objects(&install, &speakers).names.into_values());
            }
            records.retain(|fqn| {
                let short = norm(fqn.rsplit('.').next().unwrap_or(fqn));
                fqn.starts_with("npc.")
                    && !fqn.contains(".utility.")
                    && !short.is_empty()
                    && !skip.iter().any(|s| s.contains(&short))
            });
            records.sort_by_key(|r| r.to_ascii_lowercase());
            records.dedup_by_key(|r| r.to_ascii_lowercase());
            for record in records {
                let key = record.to_ascii_lowercase();
                if CAST_PREFETCH
                    .lock()
                    .is_ok_and(|ready| ready.contains_key(&key))
                {
                    continue;
                }
                let Some(look) = record_look(&install, &catalog, &record) else {
                    continue;
                };
                let _ = cached_body_set(&install, &look.outfit.body_type);
                let libraries: Vec<_> = decode_look_materials(&install, &look.material_jobs())
                    .into_iter()
                    .map(|(lib, _)| lib)
                    .collect();
                let made = PlayerPrefetch {
                    name: record.clone(),
                    look: Some(look.clone()),
                    images: viewer::materials::prebuild_images(&libraries),
                    gpu_images: viewer::materials::prebuild_gpu_images(&libraries),
                    skins: prepare_look_skins(&install, &look, &libraries, &Default::default()),
                    models: Default::default(),
                    libraries,
                };
                if let Ok(mut ready) = CAST_PREFETCH.lock() {
                    ready.insert(key, made);
                }
                bevy::log::info!("cutscene cast: {record}'s look made ahead");
            }
            CAST_PREFETCH_RUNNING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        })
        .detach();
}

/// Whether cast looks asked for by [`prefetch_cast_looks`] are still being
/// made.
pub fn cast_looks_building() -> bool {
    CAST_PREFETCH_RUNNING.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// The player wears `name`'s whole look, skinned to its body type and
/// playing that body type's idle and walk clips. The body is only dressed in
/// an area; without one the placeholder stays. Answers the root it spawned.
#[allow(clippy::too_many_arguments)]
pub fn dress_player(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
) -> Option<Entity> {
    dress_player_with(
        commands,
        game,
        install,
        catalog,
        sets,
        clip_names,
        library,
        meshes,
        materials,
        images,
        name,
        &mut OutfitMeshCache::default(),
        &ReadModels::new(),
        None,
        vec![],
    )
}

/// As [`dress_player`], from the look that [`make_player_look`] made.
#[allow(clippy::too_many_arguments)]
pub fn dress_made_player(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    mut made: PlayerPrefetch,
) -> Option<Entity> {
    let started = std::time::Instant::now();
    let mut mesh_cache = OutfitMeshCache::default();
    let name = std::mem::take(&mut made.name);
    let look = made.look.take();
    let models = made.give(library, meshes, &mut mesh_cache);
    let give = format!(
        "give {:.0} ms (made ahead)",
        started.elapsed().as_secs_f64() * 1000.0
    );
    dress_player_with(
        commands,
        game,
        install,
        catalog,
        sets,
        clip_names,
        library,
        meshes,
        materials,
        images,
        &name,
        &mut mesh_cache,
        &models,
        look.as_ref(),
        vec![give],
    )
}

/// As [`dress_player`], with the models a worker made ahead.
#[allow(clippy::too_many_arguments)]
fn dress_player_with(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
    mesh_cache: &mut OutfitMeshCache,
    models: &ReadModels,
    prefetched_look: Option<&AreaLook>,
    pre_steps: Vec<String>,
) -> Option<Entity> {
    let mut step = DressSteps::with_initial("player", pre_steps);
    let appearance = if prefetched_look.is_some() {
        None
    } else {
        match player_appearance(install, catalog, name) {
            Ok(appearance) => Some(appearance),
            Err(e) => {
                let line = format!("player {name}: {e}");
                println!("{line}");
                game.log.push(line);
                return None;
            }
        }
    };
    step.mark("appearance");
    dress_unit_with_inner(
        commands,
        game,
        install,
        catalog,
        sets,
        clip_names,
        library,
        meshes,
        materials,
        images,
        name,
        appearance.as_ref(),
        PLAYER,
        mesh_cache,
        models,
        prefetched_look,
        Some(step),
    )
}

/// The file the character creator saves the player's own character to:
/// `character.look` in OpenHero's settings folder.
pub fn character_file() -> Option<std::path::PathBuf> {
    input::settings_dir().map(|dir| dir.join("character.look"))
}

/// The first usable player in `OPENHERO_PLAYER`'s list. `character` counts
/// only when the creator has saved a character to `saved`; any other name
/// is taken as it is. When nothing in the list is usable, the player is the
/// default test model.
pub fn pick_player(list: &str, saved: Option<std::path::PathBuf>) -> String {
    for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        if !name.eq_ignore_ascii_case("character") {
            return name.to_string();
        }
        if let Some(path) = saved.as_ref().filter(|p| p.is_file()) {
            return format!("{LOOK_PREFIX}{}", path.display());
        }
    }
    DEFAULT_PLAYER_MODEL.to_string()
}

/// Whether the character played is a woman, from its saved look's body
/// (`body bfa`): the run's `OPENHERO_PLAYER` look, else the creator's
/// `character.look`. `None` when the player is not a saved look (a test
/// model). Conversations pick the player's voice and gender-gated lines
/// by it, as the game picks them by the character's body type.
pub fn player_look_female() -> Option<bool> {
    let list = viewer::run_env::var("OPENHERO_PLAYER").unwrap_or_else(|_| "character".into());
    let name = pick_player(&list, character_file());
    let path = name.strip_prefix(LOOK_PREFIX)?;
    look_is_female(&std::fs::read_to_string(path).ok()?)
}

/// A look file's body line (`body bfa`) read as female or not.
pub fn look_is_female(text: &str) -> Option<bool> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("body "))
        .map(|b| b.trim().starts_with("bf"))
}

#[cfg(test)]
mod look_gender_tests {
    #[test]
    fn a_look_s_body_line_gives_its_gender() {
        assert_eq!(super::look_is_female("key player\nbody bfa\n"), Some(true));
        assert_eq!(super::look_is_female("body bmn"), Some(false));
        assert_eq!(super::look_is_female("key player"), None);
    }
}

/// What a player record name starts with when it names a saved look file
/// rather than a record in the install.
pub const LOOK_PREFIX: &str = "look:";

/// Changes the player's appearance before it is dressed: the host puts the
/// gear the character wears (or the outfit shown over it) in its gear slots.
pub type PlayerLookFilter =
    fn(&tor_vfs::Install, &viewer::talk::PrototypeCatalog, &mut fmt_swtor::appearance::Appearance);

static PLAYER_LOOK_FILTER: std::sync::Mutex<Option<PlayerLookFilter>> = std::sync::Mutex::new(None);

/// What the player holds instead of their loadout's weapon: the host's
/// answer for the weapons they have equipped (`item:<main>[+<off>]`, or
/// `none` for empty hands), `None` to keep the loadout's.
pub type PlayerWeaponFilter =
    fn(&tor_vfs::Install, &viewer::talk::PrototypeCatalog) -> Option<String>;

static PLAYER_WEAPON_FILTER: std::sync::Mutex<Option<PlayerWeaponFilter>> =
    std::sync::Mutex::new(None);

/// Sets the filter that picks the weapons the player's body is built with.
pub fn set_player_weapon_filter(filter: PlayerWeaponFilter) {
    if let Ok(mut slot) = PLAYER_WEAPON_FILTER.lock() {
        *slot = Some(filter);
    }
}

fn filter_player_weapons(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
) -> Option<String> {
    let filter = PLAYER_WEAPON_FILTER.lock().ok().and_then(|f| *f)?;
    filter(install, catalog)
}

/// Sets the filter [`player_appearance`] and the saved look's prefetch pass
/// the player's appearance through.
pub fn set_player_look_filter(filter: PlayerLookFilter) {
    if let Ok(mut slot) = PLAYER_LOOK_FILTER.lock() {
        *slot = Some(filter);
    }
}

fn filter_player_look(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    appearance: &mut fmt_swtor::appearance::Appearance,
) {
    let filter = PLAYER_LOOK_FILTER.lock().ok().and_then(|f| *f);
    if let Some(filter) = filter {
        filter(install, catalog, appearance);
    }
}

/// The appearance a player record name gives: a record in the install
/// (`npc.…`, `npp.…`), or with `look:<file>` a saved look such as the one
/// the character creator writes.
pub fn player_appearance(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    name: &str,
) -> Result<fmt_swtor::appearance::Appearance, String> {
    let mut appearance = if let Some(path) = name.strip_prefix(LOOK_PREFIX) {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let record = fmt_swtor::appearance::parse(&text).map_err(|e| format!("{path}: {e}"))?;
        record.appearance()?
    } else {
        viewer::appearance::appearance_for_record(install, catalog, name)?
    };
    filter_player_look(install, catalog, &mut appearance);
    Ok(appearance)
}

/// A companion's appearance with equipped gear layered over its dressed base
/// look (`npp.*` / `ipp.companion.*`).
pub fn companion_appearance(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    name: &str,
    container: Option<&swtor_story::companion_gear::EquipmentContainer>,
    equipped: &[(usize, u64)],
    class_id: Option<u64>,
    hide_helmet: bool,
) -> Result<fmt_swtor::appearance::Appearance, String> {
    let mut appearance = viewer::appearance::appearance_for_record(install, catalog, name)?;
    if let Some(container) = container
        && (!equipped.is_empty() || hide_helmet)
    {
        swtor_story::companion_gear::apply_companion_gear(
            install,
            catalog,
            &mut appearance,
            container,
            equipped,
            class_id,
            hide_helmet,
        );
    }
    Ok(appearance)
}

/// As [`dress_player`], from an appearance already read: the creator's
/// draft, or a record or saved look. `name` is only for the log, and names
/// the record whose weapons the body carries when it is one. `made` is what a
/// worker made of the same appearance ([`prefetch_player_beyond`]).
#[allow(clippy::too_many_arguments)]
pub fn dress_player_as(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
    appearance: &fmt_swtor::appearance::Appearance,
    made: Option<PlayerPrefetch>,
    mesh_cache: &mut OutfitMeshCache,
) -> Option<Entity> {
    let models = made
        .map(|made| made.give(library, meshes, mesh_cache))
        .unwrap_or_default();
    dress_unit_with(
        commands, game, install, catalog, sets, clip_names, library, meshes, materials, images,
        name, appearance, PLAYER, mesh_cache, &models,
    )
}

/// Dresses and spawns a temporary cutscene-only cast actor (such as a holocall
/// speaker who is not physically placed in the area) from its `npc.` / `npp.`
/// record FQN, returning its root entity so `viewer_talk` can place, animate,
/// shade as a hologram, and despawn it when the conversation ends.
#[allow(clippy::too_many_arguments)]
pub fn dress_cutscene_actor(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    record_fqn: &str,
    at: Vec3,
) -> Option<Entity> {
    let mut step = DressSteps::new(record_fqn);
    // Its maps, skins and images, when a worker made them ahead.
    let prefetched = CAST_PREFETCH
        .lock()
        .ok()
        .and_then(|mut ready| ready.remove(&record_fqn.to_ascii_lowercase()));
    if let Some(prefetched) = prefetched {
        library.absorb_gpu_images(prefetched.gpu_images);
        library.absorb_with_images(prefetched.libraries, prefetched.images);
        library.add_prepared(prefetched.skins);
    }
    let appearance =
        viewer::appearance::appearance_for_record(install, catalog, record_fqn).ok()?;
    let outfit = viewer::appearance::outfit_for_appearance(install, &appearance);
    let skin = viewer::appearance::skin_colour(install, &appearance);
    let skin_palette = viewer::appearance::skin_palette_with_catalog(install, catalog, &appearance);
    let dyes = viewer::appearance::look_dyes_with_catalog(install, catalog, &appearance);
    let face = viewer::appearance::face_layers(install, &appearance);
    step.mark("outfit, skin, dyes, face");
    let set = body_set(install, game, sets, clip_names, &outfit.body_type)?;
    step.mark("body set");
    let assets = outfit_assets(
        install,
        &outfit,
        &set,
        skin,
        skin_palette,
        &dyes,
        &face,
        library,
        meshes,
        materials,
        images,
    );
    step.mark("outfit assets");
    if assets.parts.is_empty() {
        return None;
    }
    let scale = viewer::appearance::size_for_record(install, catalog, record_fqn);
    let root = commands
        .spawn((
            Transform::from_translation(at).with_scale(Vec3::splat(scale)),
            Visibility::Visible,
            AreaNpc,
            OwnSize(scale),
        ))
        .id();
    attach_outfit(
        commands,
        &set,
        root,
        assets,
        true,
        (&outfit.body_type, Some(record_fqn)),
    );
    Some(root)
}

/// Builds a fighting unit's body from a whole look, and gives it the unit's
/// sim id. The player and the area's practice foes are both built this way.
/// `name` is the record whose weapons the body carries, when it is one, and
/// names the unit in the log.
#[allow(clippy::too_many_arguments)]
pub fn dress_unit(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
    appearance: &fmt_swtor::appearance::Appearance,
    id: EntityId,
) -> Option<Entity> {
    dress_unit_with(
        commands,
        game,
        install,
        catalog,
        sets,
        clip_names,
        library,
        meshes,
        materials,
        images,
        name,
        appearance,
        id,
        &mut OutfitMeshCache::default(),
        &ReadModels::new(),
    )
}

/// As [`dress_unit`], with the models a worker made ahead. Whatever is not
/// among them is read here.
/// Resolves the weapons and their colours for `weapon_record` on
/// `body_type`, shared by the worker prefetch and main-thread dressing.
fn resolve_weapons(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    weapon_record: &str,
    body_type: &str,
) -> swtor_world::appearance::WeaponMeshes {
    // `item:<item>[+<item>]`: `itm.` records' own weapons, a main-hand one
    // and an off-hand one, each by its id or its name. The character
    // creator's preview weapons and the starting weapons are such.
    if let Some(ids) = weapon_record.strip_prefix("item:") {
        let mesh = |id: Option<u64>, off_hand: bool| {
            let item_id = id?;
            let path = swtor_world::appearance::weapon_mesh_from_item(install, catalog, item_id)?;
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let melee = driven::melee_model(&name);
            let is_saber = melee && name.contains("saber");
            let (fx_spec, hue, wc) =
                swtor_world::appearance::weapon_fx_from_item(install, catalog, item_id, is_saber);
            let sound_type =
                swtor_world::appearance::weapon_sound_type_from_item(install, catalog, item_id);
            let stow =
                swtor_world::appearance::weapon_stow_from_item(install, catalog, item_id, off_hand);
            Some((path, melee, fx_spec, hue, wc, sound_type, stow))
        };
        let (main, off) = ids.split_once('+').unwrap_or((ids, ""));
        let id = |item: &str| {
            item.parse()
                .ok()
                .or_else(|| catalog.id_by_name(install, item))
        };
        let main = mesh(id(main), false);
        let off = mesh(id(off), true);
        let mut w = swtor_world::appearance::WeaponMeshes::default();
        if let Some((path, melee, fx_spec, hue, wc, sound_type, stow)) = main {
            if melee {
                w.melee = Some(path);
                w.melee_fx_spec = fx_spec;
                w.melee_hue = hue;
                w.melee_weapon_color = wc;
                w.melee_sound_type = sound_type;
                w.melee_stow = stow;
            } else {
                w.ranged = Some(path);
                w.ranged_sound_type = sound_type;
                w.ranged_stow = stow;
                w.ranged_fx_spec = fx_spec;
                w.ranged_fx_hue = hue.clone();
                w.ranged_hue = hue.or(wc);
            }
        }
        if let Some((path, melee, fx_spec, hue, wc, sound_type, stow)) = off {
            if melee {
                w.melee_offhand = Some(path);
                w.melee_offhand_fx_spec = fx_spec;
                w.melee_offhand_hue = hue;
                w.melee_offhand_weapon_color = wc;
                w.melee_offhand_sound_type = sound_type;
                w.melee_offhand_stow = stow;
            } else {
                w.ranged_offhand = Some(path);
                w.ranged_offhand_sound_type = sound_type;
                w.ranged_offhand_stow = stow;
                w.ranged_offhand_fx_spec = fx_spec;
                w.ranged_offhand_fx_hue = hue.clone();
                w.ranged_hue = w.ranged_hue.or_else(|| hue.or(wc));
            }
        }
        w
    } else {
        catalog
            .fields_by_name(install, weapon_record)
            .ok()
            .map(|record| {
                viewer::appearance::weapon_meshes_for_record(install, catalog, &record, body_type)
            })
            .unwrap_or_default()
    }
}

#[allow(clippy::too_many_arguments)]
fn dress_unit_with(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
    appearance: &fmt_swtor::appearance::Appearance,
    id: EntityId,
    mesh_cache: &mut OutfitMeshCache,
    models: &ReadModels,
) -> Option<Entity> {
    dress_unit_with_inner(
        commands,
        game,
        install,
        catalog,
        sets,
        clip_names,
        library,
        meshes,
        materials,
        images,
        name,
        Some(appearance),
        id,
        mesh_cache,
        models,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn dress_unit_with_inner(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    name: &str,
    appearance: Option<&fmt_swtor::appearance::Appearance>,
    id: EntityId,
    mesh_cache: &mut OutfitMeshCache,
    models: &ReadModels,
    prefetched_look: Option<&AreaLook>,
    existing_step: Option<DressSteps<'_>>,
) -> Option<Entity> {
    let who = if id == PLAYER {
        "player".to_string()
    } else {
        format!("foe #{}", id.0)
    };
    let say = |game: &mut Game, line: String| {
        println!("{line}");
        game.log.push(line);
    };
    let mut step = existing_step.unwrap_or_else(|| DressSteps::new(&who));
    let (outfit, skin, skin_palette, dyes, face) = if let Some(look) = prefetched_look {
        (
            look.outfit.clone(),
            look.skin,
            look.skin_palette,
            look.dyes.clone(),
            look.face.clone(),
        )
    } else {
        let appearance = appearance?;
        let mut outfit = viewer::appearance::outfit_for_appearance(install, appearance);
        outfit.player = id == PLAYER;
        let skin = viewer::appearance::skin_colour(install, appearance);
        let skin_palette =
            viewer::appearance::skin_palette_with_catalog(install, catalog, appearance);
        let dyes = viewer::appearance::look_dyes_with_catalog(install, catalog, appearance);
        let face = viewer::appearance::face_layers(install, appearance);
        (outfit, skin, skin_palette, dyes, face)
    };
    step.mark("outfit, skin, dyes, face");
    let set = body_set(install, game, sets, clip_names, &outfit.body_type)?;
    step.mark("body set");
    let mut assets = outfit_assets_cached_with_models(
        install,
        &outfit,
        &set,
        skin,
        skin_palette,
        &dyes,
        &face,
        Some(models),
        library,
        mesh_cache,
        meshes,
        materials,
        images,
    );
    step.mark("outfit assets");
    // The player carries what they have equipped (the host's weapon
    // filter), else the loadout's weapon, not the worn record's.
    let worn_weapons = (id == PLAYER)
        .then(|| filter_player_weapons(install, catalog))
        .flatten();
    let weapon_record = match (worn_weapons, &game.player_weapons, id == PLAYER) {
        (Some(worn), _, true) => worn,
        (None, Some(record), true) => record.clone(),
        _ => name.to_string(),
    };
    let weapons = resolve_weapons(install, catalog, &weapon_record, &outfit.body_type);
    for held in held_weapons(&weapons, id == PLAYER) {
        let HeldWeapon { slot, path, .. } = held;
        let prefetched_model = models.get(&path.to_ascii_lowercase()).map(|p| &p.model);
        if let Some(mut part) = weapon_assets_with_model(
            install,
            path,
            slot,
            held.fx,
            prefetched_model,
            library,
            meshes,
            materials,
            images,
        ) {
            // A lightsaber the player built takes the equipped one's place.
            if id == PLAYER
                && !held.ranged
                && held.fx.is_some()
                && let Some(said) = custom_saber::refit_player(
                    install,
                    &mut part,
                    slot == "offhand",
                    meshes,
                    materials,
                    images,
                )
            {
                say(game, format!("{who} {name}: {slot} {said}"));
            }
            if held.ranged {
                part.weapon_color = weapons.ranged_hue.clone();
            }
            part.stow = held.stow.cloned();
            say(
                game,
                format!("{who} {name}: {slot} weapon {}", file_name(path)),
            );
            assets.parts.push(part);
        }
    }
    if assets.parts.is_empty() {
        say(game, format!("{who} {name}: no part could be drawn"));
        return None;
    }
    if !has_body(&assets.parts) {
        say(game, format!("{who} {name}: only its weapons can be drawn"));
    }
    let parts = assets.parts.len();
    // The root only carries the sim's body id and the state tint; its own
    // material is never drawn, so a stagger does not recolour a garment.
    let colour = Color::srgb(0.25, 0.45, 0.85);
    let paint = materials.add(StandardMaterial {
        base_color: colour,
        ..default()
    });
    // The player wears a look and not a record, so only the others have a
    // size of their own.
    let scale = if id == PLAYER {
        1.0
    } else {
        viewer::appearance::size_for_record(install, catalog, name)
    };
    let root = commands
        .spawn((
            Transform::from_scale(Vec3::splat(scale)),
            Visibility::Inherited,
            Body(id),
            Tint(paint, colour),
            OwnSize(scale),
        ))
        .id();
    step.mark("weapon");
    if !assets.cloth_inverse_binds.is_empty() {
        say(
            game,
            format!(
                "{who} {name}: {} cloth joints for its hair and skirts",
                assets.cloth_inverse_binds.len()
            ),
        );
    }
    attach_outfit_with_meshes(
        commands,
        &set,
        root,
        assets,
        false,
        (outfit.body_type.as_str(), None),
        meshes,
        None,
    );
    apply_weapon_sound_types(commands, root, &weapons);
    apply_holsters(commands, root, &weapons);
    step.mark("attach");
    if id == PLAYER {
        bevy::log::info!("perf: player dressed ({})", step.taken.join("; "));
    }
    say(
        game,
        format!(
            "{who} {name}: body {}, {parts} parts, idle {:.1} s, walk {:.1} s, run {:.1} s, back {:.1}/{:.1} s",
            outfit.body_type,
            set.idle.length,
            set.walk.length,
            set.run.length,
            set.walk_back.length,
            set.run_back.length
        ),
    );
    if skin.is_some() || !dyes.is_empty() {
        say(
            game,
            format!(
                "{who} {name}: skin {skin:?}, hair {:?}, eyes {:?}, {} dyed slot(s)",
                dyes.get("hair").map(|d| d.0),
                dyes.get("eyes").map(|d| d.0),
                dyes.len()
            ),
        );
    }
    Some(root)
}

/// With `OPENHERO_HITCHES=1`, the steps of dressing one unit that took over
/// 20 ms, so a slow area load names the part of a look that costs it.
///
/// The player's steps are kept as well, for one line in every run's log.
struct DressSteps<'a> {
    who: &'a str,
    last: std::time::Instant,
    taken: Vec<String>,
}

impl<'a> DressSteps<'a> {
    fn new(who: &'a str) -> Self {
        Self::with_initial(who, vec![])
    }

    fn with_initial(who: &'a str, taken: Vec<String>) -> Self {
        DressSteps {
            who,
            last: std::time::Instant::now(),
            taken,
        }
    }

    fn mark(&mut self, what: &str) {
        let now = std::time::Instant::now();
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        if ms > 20.0 && hitch_log() {
            eprintln!("slow: dressing {}: {what} took {ms:.0} ms", self.who);
        }
        if self.who == "player" {
            self.taken.push(format!("{what} {ms:.0} ms"));
        }
        self.last = now;
    }
}

/// Builds the player named by `OPENHERO_PLAYER`, when one is set, and lists
/// the models the options screen can build later. Nothing else is decoded
/// here, so an area load costs what it did before the menu rows existed. The
/// test looks decode into a budget of their own, so they do not shrink the
/// area's NPCs.
#[allow(clippy::too_many_arguments)]
pub fn dress_env_player(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    sets: &mut std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    clip_names: &mut Option<String>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    prefetched: Option<PlayerPrefetch>,
) -> viewer::materials::Library {
    let from_env = env_player();
    let mut slots: Vec<TestSlot> = vec![];
    if let Some(name) = &from_env {
        slots.push(TestSlot {
            label: model_label(name),
            record: name.clone(),
            body: None,
        });
    }
    for (label, record) in TEST_PLAYERS {
        if from_env.as_deref() != Some(record) {
            slots.push(TestSlot {
                label: label.to_string(),
                record: record.to_string(),
                body: None,
            });
        }
    }
    let mut library = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
    // The player's maps, skins, images and meshes, made on the loading
    // screen's worker: dressing the player took about a second of the
    // arrival's frame otherwise.
    let mut mesh_cache = OutfitMeshCache::default();
    let matched_prefetch = prefetched.filter(|made| {
        from_env
            .as_deref()
            .is_some_and(|name| made.name.is_empty() || made.name == name)
    });
    let give_started = std::time::Instant::now();
    let (models, prefetched_look) = match matched_prefetch {
        Some(mut made) => {
            let look = made.look.take();
            let models = made.give(&mut library, meshes, &mut mesh_cache);
            (models, look)
        }
        None => (ReadModels::new(), None),
    };
    let give_ms = give_started.elapsed().as_secs_f64() * 1000.0;
    let pre_steps = vec![format!(
        "give {give_ms:.0} ms ({})",
        if prefetched_look.is_some() {
            "prefetched"
        } else {
            "cold"
        }
    )];
    let mut active = None;
    if let Some(name) = &from_env
        && let Some(entity) = dress_player_with(
            commands,
            game,
            install,
            catalog,
            sets,
            clip_names,
            &mut library,
            meshes,
            materials,
            images,
            name,
            &mut mesh_cache,
            &models,
            prefetched_look.as_ref(),
            pre_steps,
        )
    {
        slots[0].body = Some(entity);
        active = Some(0);
    }
    game.menu.player = 0;
    game.menu.players = slots.iter().map(|slot| slot.label.clone()).collect();
    commands.insert_resource(TestPlayers { slots, active });
    library
}

/// "kira_carsen" from a record path, for the options row.
pub fn model_label(record: &str) -> String {
    if record.starts_with(LOOK_PREFIX) {
        return CREATED_LABEL.to_string();
    }
    let last = record.rsplit('.').next().unwrap_or(record);
    last.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A head's meshes and material, read from the player's install: the head
/// model, any attachment models, and the material the index names with its
/// diffuse texture (decoded here, never stored).
pub fn head_assets(
    install: &tor_vfs::Install,
    head: &viewer::appearance::Head,
    library: &mut viewer::materials::Library,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<HeadAssets, String> {
    let read = |path: &str| -> Result<Vec<u8>, String> {
        install
            .read(path)
            .ok_or_else(|| format!("{} is not in the install", file_name(path)))?
            .map(|bytes| bytes.to_vec())
            .map_err(|e| e.to_string())
    };
    let model = fmt_swtor::gr2::read(&read(&head.mesh)?).map_err(|e| e.to_string())?;
    let mut pieces: Vec<Handle<Mesh>> = viewer::model::meshes(&model)
        .into_iter()
        .map(|(_, mesh)| meshes.add(mesh))
        .collect();
    if pieces.is_empty() {
        return Err(format!("{} has no meshes", file_name(&head.mesh)));
    }
    for attachment in &head.attachments {
        let Ok(bytes) = read(attachment) else {
            continue;
        };
        let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
            continue;
        };
        pieces.extend(
            viewer::model::meshes(&model)
                .into_iter()
                .map(|(_, mesh)| meshes.add(mesh)),
        );
    }
    // The head's own material, through the same library the area's props
    // use, so its textures, gloss, cut-outs and two-sided faces come with
    // it. A material the install does not have leaves the stand-in skin.
    let material = head
        .material
        .as_deref()
        .and_then(|path| library.at(install, path, materials, images))
        .unwrap_or_else(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(0.62, 0.5, 0.44),
                perceptual_roughness: 0.75,
                ..default()
            })
        });
    Ok(HeadAssets {
        meshes: pieces,
        material,
    })
}

/// A file from the install by path or 16-hex-digit hash.
pub fn read_install(spec: &str) -> Result<Vec<u8>, String> {
    let root = tor_vfs::Install::find().ok_or("no game install found; set OPENHERO_GAME_DIR")?;
    let install = tor_vfs::Install::open(&root).map_err(|e| e.to_string())?;
    let hash = (spec.len() == 16)
        .then(|| u64::from_str_radix(spec, 16).ok())
        .flatten()
        .unwrap_or_else(|| tor_vfs::hash::file_hash(spec));
    let bytes = install
        .read_hash(hash)
        .ok_or("not in the install")?
        .map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

pub fn load_model(spec: &str) -> Result<fmt_swtor::gr2::Model, String> {
    fmt_swtor::gr2::read(&read_install(spec)?).map_err(|e| e.to_string())
}

/// The skeleton and idle clip of one body type, read from `install`.
///
/// A humanoid body type (`bmn`, `bfn`, `bma`, ...) has its skeleton at
/// `/resources/art/dynamic/spec/<type>new_skeleton.gr2` and its clips under
/// `/resources/anim/humanoid/<type>new/`. A creature's (`protocol`,
/// `astromech`, `assassin`, ...) drops the `new`: C2-N2's skeleton is
/// `spec/protocol_skeleton.gr2` and his clips are under
/// `/resources/anim/droid/protocol/`. The clip's folder is found through the
/// install's own animation lists, so a creature's category (`droid`,
/// `creature`, ...) does not have to be known. The idle is
/// `cc_stand_idle_1` where the body type has one, and otherwise the first
/// clip whose name holds `idle`.
pub fn body_type_set(
    install: &tor_vfs::Install,
    clip_names: &str,
    body_type: &str,
) -> Result<AnimationSet, String> {
    let read = |path: &str| -> Option<Vec<u8>> {
        match install.read(path) {
            Some(Ok(bytes)) => Some(bytes.into_owned()),
            _ => None,
        }
    };
    let mut skeleton = None;
    let mut folder = body_type.to_string();
    let mut rig = String::new();
    let gender_fallback = if body_type.starts_with("bm") {
        Some("bmnnew")
    } else if body_type.starts_with("bf") {
        Some("bfnnew")
    } else {
        None
    };
    let mut stems = vec![format!("{body_type}new"), body_type.to_string()];
    if let Some(fb) = gender_fallback
        && !stems.iter().any(|s| s == fb)
    {
        stems.push(fb.to_string());
    }
    // The assassin droids (Tython's Seekers) have no skeleton of their own:
    // their specification names the human one, as it does their clips.
    stems.extend(swtor_world::clips::spec_skeleton(install, body_type));
    for stem in &stems {
        let path = format!("/resources/art/dynamic/spec/{stem}_skeleton.gr2");
        if let Some(bytes) = read(&path) {
            skeleton = Some(fmt_swtor::gr2::read(&bytes).map_err(|e| format!("{path}: {e}"))?);
            folder = stem.clone();
            rig = format!("{stem}_skeleton");
            break;
        }
    }
    let skeleton = skeleton.ok_or_else(|| format!("no skeleton for body type {body_type}"))?;
    // The folder's own clip library names every clip it holds, including the
    // folders the hash dictionary's lists leave out (the astromech, the probe
    // droid). A body type whose folder has another name (`battledroid` plays
    // `droid/battle`) takes that folder's name, so the clip bank finds it too.
    let library = swtor_world::clips::body_folder(install, &folder)
        .or_else(|| swtor_world::clips::body_folder(install, body_type));
    if let Some(last) = library.as_deref().and_then(|l| l.rsplit('/').next()) {
        folder = last.to_string();
    }
    // The library comes first: its clips always have their bones named. A
    // clip the lists find in a folder with no library (a boss's own folder)
    // names none of its bones, and drives nothing.
    let clip_path = |name: &str| -> Option<String> {
        library
            .as_deref()
            .and_then(|lib| swtor_world::clips::library_clip(install, lib, name))
            .or_else(|| {
                swtor_world::clips::choose(clip_names.lines(), &format!("{folder}/{name}"))
                    .or_else(|| {
                        gender_fallback.and_then(|fb| {
                            swtor_world::clips::choose(clip_names.lines(), &format!("{fb}/{name}"))
                        })
                    })
                    .map(str::to_string)
            })
    };
    let load = |path: &str| -> Result<fmt_swtor::jba::Jba, String> {
        let mut clip =
            fmt_swtor::jba::read(&read(path).ok_or_else(|| format!("{path}: not in the install"))?)
                .map_err(|e| format!("{path}: {e}"))?;
        if !clip.bones.iter().all(|bone| bone.name.is_some()) {
            let names = swtor_world::clips::network_names(install, path)
                .ok_or_else(|| format!("{path}: no network names its bones"))?;
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            clip.name_bones(&names);
        }
        // A clip made for longer bones keeps its turns and takes this
        // skeleton's bone lengths (`swtor_world::retarget`).
        let bones = viewer::model::match_bones(&skeleton, &clip);
        if !library
            .as_deref()
            .is_some_and(|l| l.contains("/placeable/"))
        {
            swtor_world::retarget::fit_to(&mut clip, &skeleton, &bones);
        }
        swap_placeable_rest(install, library.as_deref(), &mut clip, &skeleton, &bones);
        Ok(clip)
    };
    let idle_path = swtor_world::clips::IDLE_NAMES
        .iter()
        .find_map(|name| clip_path(name))
        .ok_or_else(|| format!("no idle clip under {folder}/"))?;
    let idle = load(&idle_path)?;
    // Each gait takes its own clip where the body type has one. A body type
    // with no animation of its own keeps the nearest clip it has, so a look
    // never loses its NPCs to a missing clip.
    let pick = |names: &[&str], fallback: &fmt_swtor::jba::Jba| {
        for name in names {
            let Some(path) = clip_path(name) else {
                continue;
            };
            match load(&path) {
                Ok(clip) => return clip,
                Err(e) => eprintln!("clips: {e}; {name} falls back"),
            }
        }
        fallback.clone()
    };
    let walk = pick(&["mv_walk_forward", "walk"], &idle);
    let run = pick(&["mv_run_forward", "run"], &walk);
    let walk_back = pick(&["mv_walk_back", "walk_back"], &walk);
    let run_back = pick(&["mv_run_back", "run_back"], &run);
    let idle_bone = viewer::model::match_bones(&skeleton, &idle);
    let walk_bone = viewer::model::match_bones(&skeleton, &walk);
    let run_bone = viewer::model::match_bones(&skeleton, &run);
    let walk_back_bone = viewer::model::match_bones(&skeleton, &walk_back);
    let run_back_bone = viewer::model::match_bones(&skeleton, &run_back);
    let compiled = std::sync::Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
    let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
        &skeleton, &idle, &idle_bone, 0.0,
    ));
    let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
    let actions = swtor_combat_data::actions::cached_table_for_body(install, body_type);
    Ok(AnimationSet {
        folder,
        rig,
        anim_path: library.clone(),
        actions,
        skeleton: std::sync::Arc::new(skeleton),
        compiled,
        idle: std::sync::Arc::new(idle),
        walk: std::sync::Arc::new(walk),
        run: std::sync::Arc::new(run),
        walk_back: std::sync::Arc::new(walk_back),
        run_back: std::sync::Arc::new(run_back),
        idle_bone,
        walk_bone,
        run_bone,
        walk_back_bone,
        run_back_bone,
        rest_joint_transforms,
        base_inverse_binds,
    })
}

/// The skeleton the mannequin stands on unless `OPENHERO_SKELETON` names
/// another.
pub const MANNEQUIN_SKELETON: &str = swtor_world::clips::SKELETON;

/// The clip a moving body plays. Sideways and diagonal movement rotate the
/// lower body by the locomotion bearing and play the forward or backward clip.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Gait {
    #[default]
    Idle,
    Walk,
    Run,
    WalkBack,
    RunBack,
}

/// The gaits in the order the locomotion weights use.
pub const GAITS: [Gait; 5] = [
    Gait::Idle,
    Gait::Walk,
    Gait::Run,
    Gait::WalkBack,
    Gait::RunBack,
];

impl Gait {
    pub fn index(self) -> usize {
        GAITS.iter().position(|g| *g == self).unwrap_or(0)
    }
}

/// Only the idle has weight when nothing moves.
pub fn idle_weights() -> [f32; 5] {
    let mut weights = [0.0; 5];
    weights[Gait::Idle.index()] = 1.0;
    weights
}

pub fn normalize_weights(weights: &mut [f32; 5]) {
    let sum: f32 = weights.iter().sum();
    if sum > 1e-6 {
        for weight in weights.iter_mut() {
            *weight /= sum;
        }
    } else {
        *weights = idle_weights();
    }
}

/// Picks the locomotion clip from the movement bearing relative to `facing`
/// using SWTOR's `95°` forward-vs-backpedal threshold and the sprint toggle.
pub fn locomotion_weights(movement: (f32, f32), facing: f32, sprinting: bool) -> [f32; 5] {
    use std::f32::consts::{PI, TAU};
    let mut weights = [0.0; 5];
    if movement == (0.0, 0.0) {
        weights[Gait::Idle.index()] = 1.0;
        return weights;
    }
    let rel_deg = ((movement.0.atan2(movement.1) - facing + PI).rem_euclid(TAU) - PI).to_degrees();
    let is_fwd = !play::steer::bearing_is_backpedal(rel_deg);
    let gait = match (is_fwd, sprinting) {
        (true, false) => Gait::Walk,
        (true, true) => Gait::Run,
        (false, false) => Gait::WalkBack,
        (false, true) => Gait::RunBack,
    };
    weights[gait.index()] = 1.0;
    weights
}

/// How the player's legs move. The walk toggle walks and the movement keys run.
/// The left stick gives every pace between the two. At Sprint speed the run
/// plays faster, so that the feet keep up.
fn player_legs(game: &Game, weights: &[f32; 5]) -> viewer::pace::Legs {
    use viewer::pace::{Legs, legs, speed};
    let speedup = viewer::tune::Movement::current().sprint_clip_speedup;
    let full = game.world.speed_of(PLAYER) as f32;
    let of = |gaits: [Gait; 2]| gaits.map(|gait| weights[gait.index()]).iter().sum::<f32>();
    let ran = of([Gait::Run, Gait::RunBack]) > of([Gait::Walk, Gait::WalkBack]);
    match game.frame.stick_pace {
        // A character that cannot leave its spot has no speed.
        Some(pace) if full > 0.0 => legs(speed(pace, full), ran, speedup),
        _ if game.walking => Legs {
            run: false,
            rate: 1.0,
        },
        _ => Legs {
            run: true,
            rate: legs(full, true, speedup).rate.max(1.0),
        },
    }
}

/// The clips every stand-in body can play, matched to the game's skeleton
/// once. Each body shares this set; nothing from the install is stored.
#[derive(Resource, Clone)]
pub struct AnimationSet {
    /// Animation folder name under `/resources/anim/` (`bfnnew`, `bmnnew`,
    /// `protocol`, ...), used to resolve cutscene gesture clips lazily.
    pub folder: String,
    /// The file name of the body's skeleton without its ending
    /// (`bmnnew_skeleton`). Meshes and cloth are kept under it, as they fit
    /// one skeleton: two body types can share a clip folder and not that.
    pub rig: String,
    /// The full install path of the folder that holds the body's clips and
    /// animation networks (`/resources/anim/humanoid/bmanew`), when known.
    pub anim_path: Option<String>,
    /// The action table the body type's character specification names.
    pub actions: Option<std::sync::Arc<fmt_swtor::aam::ActionTable>>,
    pub skeleton: std::sync::Arc<fmt_swtor::gr2::Model>,
    pub compiled: std::sync::Arc<viewer::model::CompiledSkeleton>,
    pub idle: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub walk: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub run: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub walk_back: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub run_back: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub idle_bone: Vec<Option<usize>>,
    pub walk_bone: Vec<Option<usize>>,
    pub run_bone: Vec<Option<usize>>,
    pub walk_back_bone: Vec<Option<usize>>,
    pub run_back_bone: Vec<Option<usize>>,
    /// Rest pose joint transforms from `pose_world(&skeleton, &idle, &idle_bone, 0.0)`.
    pub rest_joint_transforms: Vec<Transform>,
    /// Skeleton inverse bind matrices from `inverse_bindposes(&skeleton)`.
    pub base_inverse_binds: Vec<bevy::math::Mat4>,
}

impl AnimationSet {
    pub fn clip(&self, gait: Gait) -> (&fmt_swtor::jba::Jba, &[Option<usize>]) {
        match gait {
            Gait::Idle => (&self.idle, &self.idle_bone),
            Gait::Walk => (&self.walk, &self.walk_bone),
            Gait::Run => (&self.run, &self.run_bone),
            Gait::WalkBack => (&self.walk_back, &self.walk_back_bone),
            Gait::RunBack => (&self.run_back, &self.run_back_bone),
        }
    }
}

/// One cutscene animation clip playing on top of a body's base pose.
pub struct ActiveGesture {
    pub clip: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub bone_map: Vec<Option<usize>>,
    pub time: f32,
    pub weight: f32,
    pub looping: bool,
    /// Seconds spent holding the last frame after the clip ended.
    pub held: f32,
    /// How fast the clip plays: 1 is its own speed.
    pub speed: f32,
    /// Seconds into the clip where it stops, when the action gives one.
    pub stop: Option<f32>,
    /// Hold the frame at the start time and do not play on.
    pub freeze: bool,
    /// Play backwards, from the start time toward the clip's beginning.
    pub backwards: bool,
    /// Seconds the clip takes to blend in, when the action gives one.
    pub blend: Option<f32>,
    /// Radians the actor turns from its mark while this clip plays.
    pub turn: f32,
    /// Metres the actor moves from its mark, along its own x and z.
    pub offset: Vec2,
    /// Hold the last frame until another clip or a new mark takes over,
    /// rather than easing back to the pose under it. A movement clip ends
    /// where it walked the actor (the Knight's climb up the steps from the
    /// pad ends ten metres from its mark), and easing back slid the body
    /// back to the mark.
    pub holds: bool,
    /// The mark the actor stood on when the clip began: a held walk lets go
    /// when the actor is set on a different one.
    pub origin: Option<Vec3>,
}

impl ActiveGesture {
    pub fn new(
        clip: std::sync::Arc<fmt_swtor::jba::Jba>,
        bone_map: Vec<Option<usize>>,
        time: f32,
        looping: bool,
    ) -> Self {
        Self {
            clip,
            bone_map,
            time,
            weight: 0.0,
            looping,
            held: 0.0,
            speed: 1.0,
            stop: None,
            freeze: false,
            backwards: false,
            blend: None,
            turn: 0.0,
            offset: Vec2::ZERO,
            holds: false,
            origin: None,
        }
    }

    /// Takes the playback an animation or posture action asks for.
    pub fn with_playback(mut self, play: &swtor_story::cutscene::Playback) -> Self {
        let len = self.clip.length.max(0.01);
        self.time = play.start.min(len);
        self.speed = play.speed.max(0.01);
        self.stop = play.end.map(|e| e.min(len)).filter(|e| *e > self.time);
        self.freeze = play.freeze;
        self.backwards = play.backwards;
        self.blend = play.blend;
        self.turn = play.rotation.to_radians();
        self.offset = Vec2::new(play.offset[0], play.offset[1]);
        self
    }

    /// The time where the clip's playing part ends: its stop time or its
    /// length, or its start going backwards.
    fn end_time(&self) -> f32 {
        if self.backwards {
            0.0
        } else {
            self.stop.unwrap_or(self.clip.length).max(0.01)
        }
    }

    /// Seconds of real time left before the playing part ends. A frozen
    /// clip has none left: it holds until the next clip replaces it.
    pub fn remaining(&self) -> f32 {
        if self.freeze {
            return 0.0;
        }
        if self.looping {
            return f32::INFINITY;
        }
        (self.end_time() - self.time).abs() / self.speed
    }

    /// Moves the playhead by `dt` seconds of real time. Returns whether the
    /// playing part has ended (a frozen or looping clip never ends).
    fn advance(&mut self, dt: f32) -> bool {
        if self.freeze {
            return false;
        }
        let step = dt * self.speed;
        if self.looping {
            let len = self.stop.unwrap_or(self.clip.length).max(0.01);
            let t = if self.backwards {
                self.time - step
            } else {
                self.time + step
            };
            self.time = t.rem_euclid(len);
            return false;
        }
        let end = self.end_time();
        if self.backwards {
            self.time = (self.time - step).max(end);
            self.time <= end
        } else {
            self.time = (self.time + step).min(end);
            self.time >= end
        }
    }

    /// How fast the clip's weight rises, per second.
    fn blend_rate(&self, default_seconds: f32) -> f32 {
        1.0 / self.blend.unwrap_or(default_seconds).max(0.01)
    }
}

/// Cutscene animation state for one skinned body: an optional looping posture
/// (from `Set Posture`), an active gesture, an outgoing gesture being
/// crossfaded out directly into the incoming one, queued follow-up clips, and
/// a frozen snapshot of the last pose that covers any transition the layers
/// alone would snap through.
#[derive(Default)]
pub struct CutsceneAnim {
    pub posture: Option<ActiveGesture>,
    /// The posture is the idle the area gives the NPC ([`placed_idle`]). A
    /// scene may replace it, and a fight ends it.
    pub placed_idle: bool,
    pub gesture: Option<ActiveGesture>,
    pub outgoing: Option<ActiveGesture>,
    pub queue: std::collections::VecDeque<ActiveGesture>,
    /// The final local pose of the previous frame, while a cutscene drives it.
    pub last_pose: Option<Vec<viewer::model::LocalBone>>,
    /// A frozen pose and its remaining weight (1 down to 0).
    pub snapshot: Option<(Vec<viewer::model::LocalBone>, f32)>,
    /// Set when a transition happens; the next frame freezes `last_pose`.
    pub capture: bool,
    /// The turn, in radians, an action whose clip this body lacks gave the
    /// actor itself ([`CutsceneAnim::turn_without_clip`]).
    pub root_turn: f32,
    /// Radians the actor is turned from its mark now, easing toward the
    /// showing clip's `rotation`.
    pub turn: f32,
    /// Metres the actor is moved from its mark now, along its own x and z.
    pub offset: Vec2,
    /// Control layers an action set (`RampDown` sets the dropship's `Ramp`):
    /// each control's pose clip (`ad_ramp`), laid over everything else at a
    /// weight easing toward the value the action gave.
    pub controls: Vec<ControlLayer>,
}

/// One control parameter's pose layer ([`CutsceneAnim::controls`]).
pub struct ControlLayer {
    pub name: String,
    pub clip: std::sync::Arc<fmt_swtor::jba::Jba>,
    pub bone_map: Vec<Option<usize>>,
    pub weight: f32,
    pub target: f32,
    /// Weight per second toward `target`.
    pub speed: f32,
}

impl CutsceneAnim {
    /// Turns the actor from its mark for an action whose clip its body does
    /// not have. The invisible actors that carry a scene's effects have no
    /// clips, and a film aims those effects by turning them: Korriban's
    /// shuttle lands 13.25 degrees off its pad otherwise. `None` ends the
    /// turn.
    pub fn turn_without_clip(
        &mut self,
        actor: &mut Transform,
        play: Option<&swtor_story::cutscene::Playback>,
    ) {
        let turn = play.map_or(0.0, |p| p.rotation.to_radians());
        if turn != self.root_turn {
            actor.rotate_local_y(turn - self.root_turn);
            self.root_turn = turn;
        }
    }

    /// Sends a control's layer toward `target` at `speed` a second, adding
    /// it at weight 0 the first time.
    pub fn set_control(
        &mut self,
        name: &str,
        clip: std::sync::Arc<fmt_swtor::jba::Jba>,
        bone_map: Vec<Option<usize>>,
        target: f32,
        speed: f32,
    ) {
        match self.controls.iter_mut().find(|c| c.name == name) {
            Some(c) => {
                c.target = target;
                c.speed = speed;
            }
            None => self.controls.push(ControlLayer {
                name: name.to_string(),
                clip,
                bone_map,
                weight: 0.0,
                target,
                speed,
            }),
        }
    }
    pub fn is_active(&self) -> bool {
        !self.controls.is_empty()
            || self.posture.is_some()
            || self.gesture.is_some()
            || self.outgoing.is_some()
            || self.snapshot.is_some()
            || self.capture
    }

    pub fn clear(&mut self) {
        self.controls.clear();
        self.posture = None;
        self.placed_idle = false;
        self.gesture = None;
        self.outgoing = None;
        self.queue.clear();
        self.root_turn = 0.0;
        self.capture = true;
    }

    pub fn set_posture(
        &mut self,
        clip: std::sync::Arc<fmt_swtor::jba::Jba>,
        bone_map: Vec<Option<usize>>,
        snap: bool,
        play: &swtor_story::cutscene::Playback,
    ) {
        if !snap && self.posture.is_some() {
            self.capture = true;
        }
        let mut next = ActiveGesture::new(clip, bone_map, 0.0, true).with_playback(play);
        if snap {
            next.weight = 1.0;
        }
        self.posture = Some(next);
        self.placed_idle = false;
    }

    /// Loops the area's idle for the NPC from `start` seconds into the clip,
    /// as a posture that scenes may replace.
    pub fn set_placed_idle(
        &mut self,
        clip: std::sync::Arc<fmt_swtor::jba::Jba>,
        bone_map: Vec<Option<usize>>,
        snap: bool,
        start: f32,
    ) {
        let play = swtor_story::cutscene::Playback {
            start,
            ..Default::default()
        };
        self.set_posture(clip, bone_map, snap, &play);
        self.placed_idle = true;
    }

    /// Whether a scene, a seat or a ride holds the posture.
    pub fn has_own_posture(&self) -> bool {
        self.posture.is_some() && !self.placed_idle
    }

    /// Returns the body to its own standing pose, fading the held posture out
    /// over the snapshot so the actor does not pop upright.
    pub fn clear_posture(&mut self) {
        self.placed_idle = false;
        if self.posture.take().is_some() {
            self.capture = true;
        }
    }

    /// Moves the active gesture into `outgoing`. If a crossfade is already
    /// running, the pose it shows is frozen into the snapshot first, so the
    /// dropped layer fades out instead of vanishing.
    pub fn retire_current(&mut self) {
        if let Some(prev) = self.gesture.take()
            && prev.weight > 0.01
        {
            if self.outgoing.is_some() {
                self.capture = true;
            }
            self.outgoing = Some(prev);
        }
    }

    /// Fades the outgoing gesture out over the incoming one's blend time.
    fn hand_over(&mut self) {
        let blend = self.gesture.as_ref().and_then(|g| g.blend);
        if let Some(out) = &mut self.outgoing {
            out.blend = blend;
        }
    }

    /// Starts a new gesture immediately, crossfading from the active gesture
    /// (or the held last frame of a finished one) instead of from idle.
    pub fn play(&mut self, next: ActiveGesture) {
        self.queue.clear();
        self.retire_current();
        self.gesture = Some(next);
        self.hand_over();
    }

    /// Queues a gesture to start with a crossfade when the active non-looping
    /// gesture nears its end (or immediately when no gesture is active or the
    /// active one already ended and is only holding its last frame).
    pub fn enqueue(&mut self, next: ActiveGesture) {
        let idle = match &self.gesture {
            None => true,
            Some(g) => !g.looping && g.remaining() <= 0.0,
        };
        if idle {
            self.play(next);
        } else {
            self.queue.push_back(next);
        }
    }

    /// Freezes `pose` as the snapshot if a transition asked for one, blends
    /// the snapshot over `pose`, and remembers the result for the next frame.
    pub fn finish_pose(&mut self, pose: &mut [viewer::model::LocalBone]) {
        if std::mem::take(&mut self.capture)
            && let Some(last) = self.last_pose.take()
        {
            self.snapshot = Some((last, 1.0));
        }
        if let Some((snap, w)) = &self.snapshot {
            viewer::blend::blend_local_masked(pose, snap, viewer::blend::smoothstep(*w), None);
        }
        match &mut self.last_pose {
            Some(buf) => {
                buf.clear();
                buf.extend_from_slice(pose);
            }
            None => self.last_pose = Some(pose.to_vec()),
        }
    }

    /// Advances playheads and blend weights by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        for c in &mut self.controls {
            let d = c.target - c.weight;
            let most = c.speed.max(0.0) * dt;
            c.weight += d.clamp(-most, most);
        }
        let tune = viewer::tune::Animation::current();
        let crossfade = tune.gesture_crossfade;
        if let Some((_, w)) = &mut self.snapshot {
            *w -= dt / tune.pose_snapshot.max(0.01);
            if *w <= 1e-4 {
                self.snapshot = None;
            }
        }
        if let Some(posture) = &mut self.posture {
            // A posture loops unless the action freezes it or gives it an end.
            if posture.advance(dt) {
                posture.time = posture.end_time();
            }
            posture.weight = (posture.weight + dt * posture.blend_rate(crossfade)).min(1.0);
        }
        if let Some(out) = &mut self.outgoing {
            out.advance(dt);
            out.weight = (out.weight - dt * out.blend_rate(crossfade)).max(0.0);
            if out.weight <= 1e-4 {
                self.outgoing = None;
            }
        }
        let mut promote_next = false;
        let mut released = false;
        if let Some(gesture) = &mut self.gesture {
            let ended = gesture.advance(dt);
            let rate = gesture.blend_rate(crossfade);
            // The next queued clip starts its blend before this one ends.
            if !self.queue.is_empty() && gesture.remaining() <= crossfade {
                promote_next = true;
            }
            if ended {
                // Hold the last frame, then release slowly to the base pose.
                if !promote_next {
                    gesture.held += dt;
                }
                if gesture.held > tune.gesture_hold && !gesture.holds {
                    gesture.weight -= dt / tune.gesture_release.max(0.01);
                    released = gesture.weight <= 1e-4;
                }
            } else {
                gesture.weight = (gesture.weight + dt * rate).min(1.0);
            }
        }
        if promote_next {
            if let Some(next) = self.queue.pop_front() {
                self.retire_current();
                self.gesture = Some(next);
                self.hand_over();
            }
        } else if released {
            self.gesture = None;
        }
        let (turn, offset) = self.stance();
        let k = (dt / crossfade.max(0.01)).min(1.0);
        self.turn += (turn - self.turn) * k;
        self.offset += (offset - self.offset) * k;
    }

    /// The actor's turn and nudge from its mark. They follow the clip that
    /// shows: the gesture, else the posture.
    fn stance(&self) -> (f32, Vec2) {
        self.gesture
            .as_ref()
            .or(self.posture.as_ref())
            .map_or((0.0, Vec2::ZERO), |g| (g.turn, g.offset))
    }

    /// Ends every blend at once and leaves the playheads where they are. The
    /// actors of a scene that has yet to begin stand in the first pose of
    /// their clips this way.
    pub fn settle(&mut self) {
        self.snapshot = None;
        self.capture = false;
        self.outgoing = None;
        for clip in [&mut self.posture, &mut self.gesture].into_iter().flatten() {
            clip.weight = 1.0;
        }
        (self.turn, self.offset) = self.stance();
    }
}

/// A look skinned by the GPU: its joint entities, which
/// [`animate_skinned_bodies`] poses each frame, and the pieces they skin.
#[derive(Component)]
pub struct SkinnedBody {
    /// The skeleton and clip of the body type it is made for.
    pub set: std::sync::Arc<AnimationSet>,
    /// One entity a skeleton joint, in the skeleton's order.
    pub joints: Vec<Entity>,
    /// Spawned skeleton joint `(bone_index, entity)` pairs updated each frame.
    pub active_joints: Vec<(usize, Entity)>,
    /// Single static child entity stored in unspawned helper slots so every
    /// entry in `joints` carries a valid `GlobalTransform`.
    pub helper_joint: Option<Entity>,
    /// The skinned pieces, which [`bind_skins`] gives their joints.
    pub pieces: Vec<Entity>,
    /// Whether `OPENHERO_FACE_LINE`'s face plays on it: only the stand-in's.
    pub speaks: bool,
    /// The body type its face is read for (`bfn`, `bmn`, ...).
    pub body_type: String,
    /// The spawner it stands for, when it is an area NPC.
    pub spawner: Option<String>,
    /// The blend weights, in [`GAITS`] order. NPCs hold the idle at 1.
    pub weights: [f32; 5],
    /// Progress through the blended cycle, 0 to 1. The clips are sampled at
    /// this same fraction of their own length, so their feet stay in step
    /// while their lengths differ.
    pub phase: f32,
    /// The chest's turn from the body's facing, in radians, eased over time.
    pub aim: f32,
    /// Active cutscene posture, crossfading gestures, and queued clips.
    pub cutscene_anim: CutsceneAnim,
    /// The weapon the body fights with: its melee weapon if it has one, else
    /// its gun.
    pub weapon: Option<swtor_world::clipset::Weapon>,
    /// The gun the body carries, also when it fights with a melee weapon.
    pub ranged_weapon: Option<swtor_world::clipset::Weapon>,
    /// The equipped weapon's `WeaponColor` bucket (`red`..`white`), if any.
    pub weapon_color: Option<String>,
    /// GOM `itmSoundType` for the mainhand melee weapon.
    pub melee_sound_type: Option<String>,
    /// GOM `itmSoundType` for the offhand melee weapon.
    pub melee_offhand_sound_type: Option<String>,
    /// GOM `itmSoundType` for the mainhand ranged weapon.
    pub ranged_sound_type: Option<String>,
    /// GOM `itmSoundType` for the offhand ranged weapon.
    pub ranged_offhand_sound_type: Option<String>,
    /// Compatibility alias for primary weapon's `fx_muzzle` point.
    pub muzzle: Option<Entity>,
    /// Named weapon attachment entities (`fx_saber`, `fx_saber_02`, `fx_clash`,
    /// `fx_muzzle`, `fx_muzzle_offhand`, `fx_scope`, etc.) parented under the
    /// hand joint and tracked across [`Self::weapon_homes`] stow transitions.
    pub weapon_attachments: Vec<(String, Entity)>,
    /// Each weapon piece with its hand joint and the socket joint it is
    /// stowed on out of combat.
    pub weapon_homes: Vec<(Entity, Entity, Entity)>,
    /// Whether the weapon pieces are on their sockets now.
    pub stowed: bool,
    /// Seconds left before a sheathed weapon goes onto its socket, so the
    /// sheathe clip's hand reaches the socket first.
    pub stow_wait: f32,
    /// The pieces the look draws for a melee weapon (`mainhand`, `offhand`).
    pub melee_pieces: Vec<Entity>,
    /// The pieces the look draws for the ranged weapon a record names.
    pub ranged_pieces: Vec<Entity>,
    /// Whether the conversation that is open has drawn this body's weapon. It
    /// is false outside a conversation (see [`keep_scene_weapons`]).
    pub weapon_drawn: bool,
    /// Where the drawn body stands from its mark: a placeable's own visual
    /// offset and turn ([`AreaLook::placement`]); identity for characters.
    pub placement: Transform,
    /// The pieces the look draws for its head (the `head` slot).
    pub head_pieces: Vec<Entity>,
    /// The pieces the look draws for its helmet or mask (the `face` slot).
    pub helmet_pieces: Vec<Entity>,
    /// Whether a cutscene hid those helmet pieces. A look with no head part
    /// keeps its helmet, because hiding it would leave nothing there.
    pub helmet_hidden: bool,
    /// Explicit cutscene `Set Look At` override: `None` uses default
    /// speaker/listener tracking, `Some(None)` disables it (`OFF`), and
    /// `Some(Some(e))` tracks `e`.
    pub look_at_target: Option<Option<Entity>>,
    /// Eased head/neck look-at yaw (radians) in local space.
    pub look_at_yaw: f32,
    /// Eased head/neck look-at pitch (radians) in local space.
    pub look_at_pitch: f32,
    /// The inverse bind place of every joint: the skeleton's, then the cloth
    /// particles'. One array serves every piece of the body.
    pub inverse_bind: Vec<bevy::math::Mat4>,
    /// The cloth models this body wears, stepped every frame.
    pub cloth: Vec<ClothRun>,
    /// Seconds of game time that passed while this body's pose update was
    /// skipped (off screen, or throttled by distance). The next cloth step
    /// adds them, so throttled cloth keeps real-time speed.
    pub cloth_skipped_secs: f32,
    /// When true, cloth joints snap rigidly to the animated skeleton pose
    /// without running cloth physics simulation.
    pub snap_cloth_only: bool,
    /// Reusable per-body pose evaluation scratch buffers.
    pub scratch: viewer::model::PoseScratch,
    /// True once this body has been posed at least once so off-screen frustum
    /// culling can take over without a capped global `HashSet`.
    pub posed_once: bool,
    /// Hysteresis state for distant NPC shadow-caster culling (52 m / 58 m).
    pub shadow_culled: bool,
    /// Last weapon reported to `driven::set_body_weapon` for this body.
    pub last_reported_weapon: Option<swtor_world::clipset::Weapon>,
    /// Last shared `Aabb` written to this body's skinned pieces.
    pub last_aabb: Option<bevy::camera::primitives::Aabb>,
}

impl SkinnedBody {
    /// Returns the spawned joint entity at `idx`, or `None` when `idx` is out
    /// of bounds or refers to an unspawned helper bone slot.
    pub fn joint(&self, idx: usize) -> Option<Entity> {
        let entity = self.joints.get(idx).copied()?;
        if self.helper_joint == Some(entity) {
            None
        } else {
            Some(entity)
        }
    }
}

/// Per-body character mesh LOD state, stored as a separate component so
/// [`SkinnedBody`] keeps its existing fields unchanged.
#[derive(Component, Default)]
pub struct SkinnedBodyLods {
    /// `(piece_entity, level, coarsest)` for skinned meshes that carry LODs.
    pub pieces: Vec<(Entity, u32, u32)>,
    /// A group number parallel to `pieces`. The pieces of a group come from
    /// models with the same levels, so a missing level falls back to the
    /// nearest finer one for the whole group.
    pub piece_groups: Vec<u32>,
    /// Currently active base LOD tier for `pieces`.
    pub active_lod: Option<u32>,
    /// Tracks `SkinnedBody::helmet_hidden` so unhiding a helmet re-applies LOD visibility.
    pub last_helmet_hidden: bool,
}

impl SkinnedBodyLods {
    /// Makes the next update choose each piece's visibility again. Call it
    /// after code outside this module shows or hides helmet pieces, passing
    /// the body's current `helmet_hidden`.
    pub fn refresh(&mut self, helmet_hidden: bool) {
        self.last_helmet_hidden = !helmet_hidden;
    }
}

/// Switches character mesh LODs based on distance to the active main camera
/// (falling back to the player position when no camera is active, or LOD0 in
/// cutscenes) with hysteresis bands, respecting `SkinnedBody::helmet_hidden` and
/// choosing the nearest finer LOD when an intermediate level is missing.
pub fn update_character_lods(
    mut commands: Commands,
    game: Res<Game>,
    player_q: Query<(&Body, &Transform, &Visibility)>,
    cameras: Query<(&Camera, &GlobalTransform, Has<viewer::MainCamera>)>,
    mut bodies: Query<(&SkinnedBody, &mut SkinnedBodyLods, &Visibility, &Transform)>,
) {
    let in_cutscene = game.talk.is_some();
    let player_pos = player_q
        .iter()
        .find(|(b, _, vis)| b.0 == PLAYER && !matches!(**vis, Visibility::Hidden))
        .map(|(_, tf, _)| tf.translation);
    let cam_pos = cameras
        .iter()
        .filter(|(cam, _, _)| cam.is_active)
        .find(|(_, _, is_main)| *is_main)
        .or_else(|| cameras.iter().find(|(cam, _, _)| cam.is_active))
        .map(|(_, gt, _)| gt.translation())
        .or(player_pos);

    for (body, mut lods, vis, transform) in &mut bodies {
        if matches!(*vis, Visibility::Hidden) || lods.pieces.is_empty() {
            continue;
        }
        let desired_base = if in_cutscene {
            0
        } else if let Some(origin) = cam_pos {
            let d2 = transform.translation.distance_squared(origin);
            match lods.active_lod.unwrap_or(0) {
                0 => {
                    if d2 > 38.0 * 38.0 {
                        2
                    } else if d2 > 18.0 * 18.0 {
                        1
                    } else {
                        0
                    }
                }
                1 => {
                    if d2 < 14.0 * 14.0 {
                        0
                    } else if d2 > 38.0 * 38.0 {
                        2
                    } else {
                        1
                    }
                }
                _ => {
                    if d2 < 14.0 * 14.0 {
                        0
                    } else if d2 < 34.0 * 34.0 {
                        1
                    } else {
                        2
                    }
                }
            }
        } else {
            0
        };
        if lods.active_lod != Some(desired_base) || lods.last_helmet_hidden != body.helmet_hidden {
            lods.active_lod = Some(desired_base);
            lods.last_helmet_hidden = body.helmet_hidden;
            for (idx, &(piece, level, _coarsest)) in lods.pieces.iter().enumerate() {
                let group = lods.piece_groups.get(idx).copied().unwrap_or(0);
                // Pick the nearest finer available LOD (max level <= desired_base)
                // for this group, falling back to the finest available level if
                // all levels exceed desired_base.
                let mut best_le: Option<u32> = None;
                let mut min_any: Option<u32> = None;
                for (j, &(_, lvl, _)) in lods.pieces.iter().enumerate() {
                    if lods.piece_groups.get(j).copied().unwrap_or(0) != group {
                        continue;
                    }
                    min_any = Some(min_any.map_or(lvl, |m| m.min(lvl)));
                    if lvl <= desired_base {
                        best_le = Some(best_le.map_or(lvl, |b| b.max(lvl)));
                    }
                }
                let wanted = best_le.or(min_any).unwrap_or(0);
                let show =
                    level == wanted && !(body.helmet_hidden && body.helmet_pieces.contains(&piece));
                commands.entity(piece).try_insert(if show {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
            }
        }
    }
}

/// One cloth model bound to a body: its simulation and one joint per cloth bone.
pub struct ClothRun {
    pub sim: swtor_physics::cloth::ClothInstance,
    pub joints: Vec<Entity>,
}

fn hash_inverse_binds(mats: &[Mat4]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    mats.len().hash(&mut h);
    for m in mats {
        for f in m.to_cols_array() {
            f.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

/// Gives a new skinned body's pieces their joints and the skeleton's inverse
/// bind matrices, which is what turns on Bevy's skinning for them.
pub fn bind_skins(
    mut commands: Commands,
    bodies: Query<&SkinnedBody, Added<SkinnedBody>>,
    mut bindposes: ResMut<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    mut cache: Local<
        std::collections::HashMap<
            (usize, u64),
            (
                std::sync::Weak<AnimationSet>,
                Handle<bevy::mesh::skinning::SkinnedMeshInverseBindposes>,
            ),
        >,
    >,
) {
    for body in &bodies {
        let ptr = std::sync::Arc::as_ptr(&body.set) as usize;
        let ib_hash = hash_inverse_binds(&body.inverse_bind);
        let key = (ptr, ib_hash);
        let handle = if let Some((weak, existing)) = cache.get(&key)
            && weak.strong_count() > 0
            && weak.as_ptr() as usize == ptr
            && bindposes.contains(existing.id())
        {
            existing.clone()
        } else {
            cache.retain(|&(k, _), (weak, existing)| {
                weak.strong_count() > 0
                    && weak.as_ptr() as usize == k
                    && bindposes.contains(existing.id())
            });
            let added = bindposes.add(body.inverse_bind.clone());
            cache.insert(key, (std::sync::Arc::downgrade(&body.set), added.clone()));
            added
        };
        for piece in &body.pieces {
            // One shared `Aabb` per `SkinnedBody` is computed in
            // `animate_skinned_bodies` from posed joint transforms instead of
            // attaching `DynamicSkinnedMeshBounds` to every individual armor piece.
            commands
                .entity(*piece)
                .insert(bevy::mesh::skinning::SkinnedMesh {
                    inverse_bindposes: handle.clone(),
                    joints: body.joints.clone(),
                });
        }
    }
}

/// The clip clock every skinned piece reads, so all the pieces of a look stay
/// in step with each other.
#[derive(Resource)]
pub struct ClipClock {
    /// Seconds since the first skinned piece was posed. Each body type's
    /// idle takes this modulo its own length.
    pub phase: f32,
    /// Seconds into its line that every speaking face is put at this frame,
    /// for a still of a chosen moment. Below zero, the usual, each face keeps
    /// its own clock ([`FacePlayback`]). The bodies' poses use it up.
    pub face: f32,
}

impl Default for ClipClock {
    fn default() -> Self {
        ClipClock {
            phase: 0.0,
            face: NO_FACE_TIME,
        }
    }
}

/// [`ClipClock::face`] when nobody asks for a moment.
const NO_FACE_TIME: f32 = -1.0;

/// `OPENHERO_FACE_LINE="<conversation> <node>"`: the line's FaceFX face,
/// played over the look's idle clip and looped. The face is read for the
/// look's own body type, so a look with a head speaks the line with its own
/// jaw, lips, eyes and brows.
#[derive(Resource)]
pub struct TestFaceLine(pub swtor_world::face::SpokenLine);

/// The line a body's face is saying. Each speaking body has its own, with its
/// own clock and fade, so several can speak at once. A new line on the same
/// body takes the place of the one before it. It goes from the body once the
/// line is over and the face has faded out.
#[derive(Component)]
pub struct FacePlayback {
    line: swtor_world::face::SpokenLine,
    pose: fmt_swtor::facefx::LinePose,
    /// Seconds into the line.
    clock: f32,
    /// How much of the face shows, 0 to 1.
    weight: f32,
    /// Whether it loops, always whole ([`TestFaceLine`]). A conversation's
    /// line plays once, with its voice.
    looping: bool,
    /// The line is over or was cut. Its last pose fades out.
    ended: bool,
    /// The line is said in the world, not in the player's conversation. The
    /// scene does not cut it, and its body is posed only while it can be
    /// seen.
    background: bool,
}

impl FacePlayback {
    /// `line`, started `late` seconds ago.
    pub fn new(line: swtor_world::face::SpokenLine, late: f32) -> Self {
        let mut pose = fmt_swtor::facefx::LinePose::new(&line.actor, &line.anim);
        pose.pose(&line.actor, &line.anim, late);
        FacePlayback {
            pose,
            line,
            clock: late,
            weight: face_weight_at(late),
            looping: false,
            ended: false,
            background: false,
        }
    }

    /// `line`, said in the world outside the player's conversation and
    /// started `late` seconds ago. Whoever starts it also cuts it.
    pub fn background(line: swtor_world::face::SpokenLine, late: f32) -> Self {
        FacePlayback {
            background: true,
            ..Self::new(line, late)
        }
    }

    /// Whether the line is said outside the player's conversation.
    pub fn is_background(&self) -> bool {
        self.background
    }

    /// `line`, over and over.
    pub fn looped(line: swtor_world::face::SpokenLine) -> Self {
        FacePlayback {
            weight: 1.0,
            looping: true,
            ..Self::new(line, 0.0)
        }
    }

    /// Cuts the line. The face fades from the pose it is in.
    pub fn stop(&mut self) {
        self.ended = true;
    }

    /// Moves the line on by `dt` seconds, or puts it at the moment `at`.
    /// Answers whether there is still a face to show.
    fn step(&mut self, dt: f32, at: Option<f32>) -> bool {
        let length = self.line.length().max(0.001);
        // A line that was cut fades out even so.
        if let Some(at) = at
            && !self.ended
        {
            if self.looping {
                self.clock = at % length;
            } else {
                self.clock = at.min(length);
                self.weight = face_weight_at(self.clock);
            }
            return true;
        }
        if self.ended {
            self.weight -= dt * viewer::model::FACE_FADE_OUT_PER_SECOND;
            return self.weight > 0.0;
        }
        self.clock += dt;
        if self.looping {
            self.clock %= length;
            return true;
        }
        self.weight = (self.weight + dt * viewer::model::FACE_FADE_IN_PER_SECOND).min(1.0);
        self.ended = self.clock > length;
        true
    }

    /// Works out the face for the clock's time. A line that is over keeps
    /// its last pose.
    fn pose(&mut self) {
        if !self.ended {
            self.pose
                .pose(&self.line.actor, &self.line.anim, self.clock);
        }
    }

    /// The face's bones, and how much of them shows.
    fn face(&self) -> (&[fmt_swtor::facefx::SkeletonKey], f32) {
        (self.pose.keys(), self.weight)
    }
}

/// How far a face has faded in `seconds` into its line.
fn face_weight_at(seconds: f32) -> f32 {
    (seconds * viewer::model::FACE_FADE_IN_PER_SECOND).clamp(0.0, 1.0)
}

/// Cuts every conversation line's face, as its voice is cut.
pub fn stop_scene_faces(world: &mut World) {
    let mut faces = world.query::<&mut FacePlayback>();
    for mut face in faces.iter_mut(world) {
        if !face.looping && !face.background {
            face.stop();
        }
    }
}

/// Puts [`TestFaceLine`]'s face on the stand-in.
fn attach_test_face(
    mut commands: Commands,
    line: Res<TestFaceLine>,
    bodies: Query<(Entity, &SkinnedBody, Has<FacePlayback>)>,
) {
    for (entity, body, speaking) in &bodies {
        if body.speaks && (!speaking || line.is_changed()) {
            commands
                .entity(entity)
                .try_insert(FacePlayback::looped(line.0.clone()));
        }
    }
}

/// A body whose head has wrinkle maps: the pieces that draw them, and the
/// amounts last given to their materials.
#[derive(Component)]
pub struct WrinkledHead {
    pieces: Vec<Entity>,
    shown: [Vec4; 2],
}

impl WrinkledHead {
    /// The least change of a wrinkle amount worth writing a material for.
    /// The amounts go from about -3 to 3.
    const STEP: f32 = 0.02;

    /// Whether `amounts` differ enough from the ones shown to be seen. A face
    /// that comes to rest does so exactly.
    fn takes(&mut self, amounts: [Vec4; 2]) -> bool {
        let changed = amounts != self.shown
            && (amounts == [Vec4::ZERO; 2]
                || amounts
                    .iter()
                    .zip(&self.shown)
                    .any(|(now, was)| (*now - *was).abs().max_element() > Self::STEP));
        if changed {
            self.shown = amounts;
        }
        changed
    }
}

/// Spawners that were not drawn because another spawner already drew the
/// same character there, each pointing at the one that was drawn.
#[derive(Resource, Default)]
pub struct SpeakerAliases(pub std::collections::HashMap<String, String>);

/// FaceFX lines decoded asynchronously on `AsyncComputeTaskPool` ahead of
/// upcoming conversation nodes, plus a persistent cache of body types that
/// have no `.fxa` actor (droids, creatures).
#[derive(Resource, Default)]
pub struct PreloadedFaceLines {
    pub lines: std::collections::HashMap<
        (String, i64, String, bool),
        Result<swtor_world::face::SpokenLine, String>,
    >,
    pub missing_fxa: std::collections::HashSet<String>,
}

/// Starts each conversation line's FaceFX face on the speaking body (either
/// the NPC or the player's own dressed head) as the line is reached. Silent
/// cinematic beats and droids without a FaceFX actor are skipped quietly.
/// Leaving a line, by an answer, a skip or the conversation's end, cuts its
/// face with its voice.
#[allow(clippy::too_many_arguments)]
pub fn lip_sync(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area: Option<Res<AreaMaterials>>,
    aliases: Option<Res<SpeakerAliases>>,
    cutscene: Res<CutsceneState>,
    mut preloaded: Option<ResMut<PreloadedFaceLines>>,
    mut missing_fxa: Local<std::collections::HashSet<String>>,
    // The node whose face waits for the scene to be read.
    mut waits: Local<Option<i64>>,
    bodies: Query<(
        Entity,
        &SkinnedBody,
        Option<&Body>,
        &Visibility,
        Option<&NpcSpawner>,
    )>,
    mut faces: Query<&mut FacePlayback>,
) {
    let mut cut_faces = || {
        for mut face in &mut faces {
            if !face.looping && !face.background {
                face.stop();
            }
        }
    };
    let g = &mut *game;
    let Some(t) = &mut g.talk else {
        cut_faces();
        *waits = None;
        return;
    };
    if t.faced == t.walk.at {
        return;
    }
    if *waits != t.walk.at {
        cut_faces();
        *waits = t.walk.at;
    }
    // Until then the first line would go to the main NPC, whoever says it. Its
    // voice waits for the same moment, so both begin at their start.
    if t.held || !cutscene.knows_speakers(&t.name) {
        return;
    }
    t.faced = t.walk.at;
    let (Some(node_id), Some(node), Some(area)) = (t.walk.at, t.walk.node().cloned(), area) else {
        return;
    };
    if node.line.is_none() {
        return;
    }
    let player_speaking = node.speaker.is_none();
    let (entity, body_type, label, female) = if player_speaking {
        let Some((entity, body, ..)) = bodies.iter().find(|(_, _, sim, vis, _)| {
            sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
        }) else {
            return;
        };
        let female = if body.body_type.starts_with("bf") {
            true
        } else if body.body_type.starts_with("bm") {
            false
        } else {
            t.female
        };
        (entity, body.body_type.clone(), "player".to_string(), female)
    } else {
        // In a scene with several NPCs the line is said by the node's own
        // speaker, which need not be the conversation's NPC. Read from the
        // node itself: the director may not have entered it yet this frame,
        // and its speaker would still be the last line's.
        let director = t.director.as_ref();
        let speaker = director
            .zip(node.speaker)
            .and_then(|(d, id)| Some((d, d.speaker_of(id)?)))
            .filter(|(_, who)| *who != swtor_story::cutscene::ActorTarget::PrimaryNpc);
        let found = if let Some((d, who)) = speaker {
            // Another cast member's or a companion's line is never put on the
            // conversation's NPC (Corso Riggs's lines on Skavak): with no body
            // for that speaker, no face moves. The body is the one the
            // gestures use.
            let area_bodies = bodies.iter().filter_map(|(e, body, _, _, home)| {
                Some((body.spawner.as_deref()?, home.map(|h| h.0.as_str()), e))
            });
            let spawned = cutscene.spawned_cast.iter().map(|(s, e)| (s.as_str(), *e));
            let body = d.record_of(&who).and_then(|record| {
                d.area.scene_body(
                    record,
                    &d.cast_names,
                    g.holocall.is_some(),
                    area_bodies,
                    spawned,
                )
            });
            body.and_then(|e| bodies.get(e).ok())
        } else {
            cutscene
                .primary_npc
                .and_then(|e| bodies.get(e).ok())
                .or_else(|| {
                    // Without a director nobody knows the speakers, and the
                    // one spoken to says every line.
                    let npc = t.npc.as_deref().filter(|_| director.is_none())?;
                    let resolved = aliases
                        .as_deref()
                        .and_then(|a| a.0.get(npc).map(String::as_str))
                        .unwrap_or(npc);
                    bodies
                        .iter()
                        .find(|(_, body, ..)| body.spawner.as_deref() == Some(resolved))
                })
        };
        let Some((entity, body, ..)) = found else {
            let who = director
                .zip(node.speaker)
                .and_then(|(d, id)| Some(d.log_name(&d.speaker_of(id)?)))
                .unwrap_or_else(|| "the one spoken to".to_string());
            let said = format!("face: node {node_id} is said by {who}, who has no body here");
            println!("{said}");
            g.log.push(said);
            return;
        };
        let label = body.spawner.clone().unwrap_or_else(|| "npc".to_string());
        (entity, body.body_type.clone(), label, false)
    };
    // Droids and creatures without a FaceFX actor cannot lip-sync; cache
    // missing `.fxa` body types so we do not re-query `.tor` archives on every line.
    if missing_fxa.contains(&body_type)
        || preloaded
            .as_ref()
            .is_some_and(|p| p.missing_fxa.contains(&body_type))
    {
        return;
    }
    // A line said with a generic or a shared recording moves the face as that
    // recording does.
    let (conversation, line_node) = t.voice_source(node_id);
    let key = (conversation.clone(), line_node, body_type.clone(), female);
    let result = if let Some(hit) = preloaded.as_mut().and_then(|p| p.lines.remove(&key)) {
        hit
    } else {
        if area
            .install
            .read(&fmt_swtor::facefx::actor_path(&body_type))
            .is_none()
        {
            missing_fxa.insert(body_type.clone());
            if let Some(p) = preloaded.as_mut() {
                p.missing_fxa.insert(body_type);
            }
            return;
        }
        swtor_world::face::spoken_line_for(
            &area.install,
            &conversation,
            line_node,
            &body_type,
            &t.class,
            female,
        )
    };
    match result {
        Ok(line) => {
            let said = format!("face: {label} says node {node_id} ({:.1} s)", line.length());
            println!("{said}");
            g.log.push(said);
            commands
                .entity(entity)
                .try_insert(FacePlayback::new(line, 0.0));
        }
        Err(e) => {
            let said = format!("face: {label}, node {node_id}: {e}");
            println!("{said}");
            g.log.push(said);
        }
    }
}

/// Reads the line `OPENHERO_FACE_LINE` names for a look of `body_type`, and
/// says what happened in the log.
pub fn load_face_line(
    commands: &mut Commands,
    game: &mut Game,
    install: &tor_vfs::Install,
    body_type: &str,
) {
    let Ok(text) = std::env::var("OPENHERO_FACE_LINE") else {
        return;
    };
    let mut parts = text.split_whitespace();
    let (Some(conversation), Some(node)) = (
        parts.next(),
        parts.next().and_then(|n| n.parse::<i64>().ok()),
    ) else {
        let line =
            format!("face: OPENHERO_FACE_LINE wants \"<conversation> <node>\", not {text:?}");
        println!("{line}");
        game.log.push(line);
        return;
    };
    let class = viewer::run_env::var("OPENHERO_CLASS").unwrap_or_else(|_| "jedi_knight".into());
    let line = match swtor_world::face::spoken_line(install, conversation, node, body_type, &class)
    {
        Ok(line) => {
            let said = format!(
                "face: node {node} of {conversation}, {} ({:.1} s), on body {body_type}",
                line.anim.name,
                line.length()
            );
            println!("{said}");
            game.log.push(said);
            line
        }
        Err(e) => {
            let said = format!("face: {e}");
            println!("{said}");
            game.log.push(said);
            return;
        }
    };
    commands.insert_resource(TestFaceLine(line));
}

/// The spine bones the aim twist is shared between, with each one's share of
/// the turn. The pelvis and the legs are left alone, which is what lets the
/// legs keep their locomotion while the chest faces a target.
pub const AIM_CHAIN: [(&str, f32); 6] = [
    ("LowerBack", 0.10),
    ("Chest", 0.20),
    ("Chest1", 0.20),
    ("Chest2", 0.20),
    ("Neck", 0.20),
    ("Neck1", 0.10),
];

/// The chest turn for a target at `want` when the body faces `facing`, both
/// in sim yaw. The body root turns by `-facing`, so a chest turn toward the
/// target is the negative of the target's offset. The turn is capped so a
/// target behind the player does not spin the chest round.
pub fn aim_offset(want: f32, facing: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let off = (want - facing + PI).rem_euclid(TAU) - PI;
    let limit = viewer::tune::Animation::current()
        .aim_limit_degrees
        .to_radians();
    -off.clamp(-limit, limit)
}

/// The yaw the player's chest wants, relative to the direction the body
/// faces, as a Bevy turn about +Y. The target the player chose wins (see
/// [`chosen_target`]), then the camera's own yaw in Action mode, or `g.facing`
/// when `strafe_body_turn` is disabled so the spine counter-twists forward.
/// While the player aims by hand in Action mode, the camera goes before any
/// target. In the first person view the chest follows the camera in every style,
/// but a passenger who looks around keeps the hands on the taxi.
/// In the character creator the character faces the way it is turned:
/// the camera there is not the game's, whose yaw is from before.
pub fn aim_twist(g: &Game) -> f32 {
    aim_twist_toward(g, chosen_target(g))
}

/// The enemy or friend the player chose, whom their head and chest turn to.
/// In the action camera this is the soft target while it is locked. Without a
/// lock the soft target is only whoever stands near the crosshair. In the
/// classic camera it is the player's own target. A dead target and the player
/// do not count, and in the character creator nobody does.
pub fn chosen_target(g: &Game) -> Option<EntityId> {
    if g.creating {
        return None;
    }
    let target = match g.rig.mode {
        Mode::Action => g.soft.current.filter(|_| g.soft.locked),
        Mode::Classic => g.world.unit(PLAYER)?.target,
    };
    target.filter(|t| *t != PLAYER && g.world.unit(*t).is_some_and(|u| u.alive()))
}

/// As [`aim_twist`], with `chosen` as the target to turn to.
fn aim_twist_toward(g: &Game, chosen: Option<EntityId>) -> f32 {
    if g.creating || (g.rig.sits && g.rig.in_head()) {
        return 0.0;
    }
    let Some(me) = g.world.unit(PLAYER) else {
        return 0.0;
    };
    let by_hand = me.aiming && g.rig.mode == Mode::Action;
    let target = chosen.filter(|_| !by_hand);
    let want = match target.and_then(|t| g.world.unit(t)) {
        Some(u) => targeting::face_yaw(me.position.map(|v| v as f32), u.position.map(|v| v as f32)),
        None if g.rig.mode == Mode::Action || g.rig.in_head() => g.rig.yaw,
        None if viewer::tune::Movement::current().strafe_body_turn <= 0.5 => g.facing,
        None => return 0.0,
    };
    aim_offset(want, g.body_yaw)
}

pub fn is_descendant(skeleton: &fmt_swtor::gr2::Model, mut bone: usize, ancestor: usize) -> bool {
    loop {
        if bone == ancestor {
            return true;
        }
        match skeleton.skeleton.get(bone).and_then(|b| b.parent) {
            Some(parent) => bone = parent as usize,
            None => return false,
        }
    }
}

/// Turns the spine chain about each bone's own joint, so the chest and head
/// face `yaw` while the pelvis keeps the locomotion's facing. The joint
/// transforms are flat under the body root, so turning a world transform and
/// its descendants is the whole operation.
pub fn aim_transforms(skeleton: &fmt_swtor::gr2::Model, places: &mut [Transform], yaw: f32) {
    if yaw.abs() < 1e-5 {
        return;
    }
    let compiled = viewer::model::CompiledSkeleton::new(skeleton);
    aim_transforms_compiled(&compiled, places, yaw);
}

/// Applies [`aim_transforms`] using precompiled aim chains and Euler ancestry
/// intervals in `compiled` with zero string scans and zero allocations.
pub fn aim_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    yaw: f32,
) {
    if yaw.abs() < 1e-5 {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    for &(index, share) in &compiled.yaw_chain {
        if index >= n {
            continue;
        }
        let pivot = places[index].translation;
        let turn = Quat::from_rotation_y(yaw * share);
        let tin_p = compiled.tin[index];
        let tout_p = compiled.tout[index];
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if compiled.tin[joint] < tin_p || compiled.tout[joint] > tout_p {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    }
}

/// Applies ranged torso aim-pitch blending across `compiled.pitch_chain`
/// without moving the pelvis or legs.
pub fn aim_pitch_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    pitch: f32,
) {
    if pitch.abs() < 1e-5 {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    for &(index, share) in &compiled.pitch_chain {
        if index >= n {
            continue;
        }
        let pivot = places[index].translation;
        let turn = Quat::from_rotation_x(pitch * share);
        let tin_p = compiled.tin[index];
        let tout_p = compiled.tout[index];
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if compiled.tin[joint] < tin_p || compiled.tout[joint] > tout_p {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    }
}

/// How far the chest turns sideways to point a gun, in radians. This is 90
/// degrees.
const GUN_TWIST_LIMIT: f32 = std::f32::consts::FRAC_PI_2;

/// How far a gun tilts up and down, in radians. This is 75 degrees.
const GUN_PITCH_LIMIT: f32 = 75.0 * std::f32::consts::PI / 180.0;

/// How far past straight behind a target has to go before the chest changes
/// the side it turns to, in radians. This is 25 degrees.
const GUN_SIDE_SLACK: f32 = 25.0 * std::f32::consts::PI / 180.0;

/// How fast the chest changes sides, in radians a second. The hips turn the
/// other way at the same speed, so the gun stays on its target.
const GUN_TWIST_RATE: f32 = 5.0 * std::f32::consts::PI;

/// The time constant with which a gun follows its aim, in seconds.
const GUN_EASE: f32 = 0.05;

/// The time constant with which a body takes up the aim, in seconds.
const GUN_RAISE_EASE: f32 = 0.05;

/// The time constant with which a body goes back to its usual pose, in
/// seconds.
const GUN_LOWER_EASE: f32 = 0.12;

/// How long the player's gun stays on its target after the last shot, in
/// seconds.
const GUN_HOLD_SECS: f32 = 0.3;

/// Where the player's gun should point.
#[derive(Debug, Clone, Copy, PartialEq)]
struct GunGoal {
    /// The direction about +Y in the world, where 0 faces +Z.
    yaw: f32,
    /// The tilt, positive upward.
    pitch: f32,
    /// Whether the gun fires. Only then does the drawn body turn along when
    /// the chest is at its limit.
    firing: bool,
}

/// How the player's body points its gun. It is only drawn. The simulation,
/// the camera and the player's own facing know nothing of it.
///
/// SWTOR twists the chest without any limit while a rifle or a pistol fires.
/// The chest here stops at 90 degrees and the drawn body turns by the rest,
/// so the hips follow and the spine does not break. That turn is OpenHero's
/// own choice.
#[derive(Debug, Default, Clone, Copy)]
pub struct GunAim {
    /// How much of the aim shows, from 0 to 1.
    weight: f32,
    /// The gun's direction about +Y in the world. It is kept in the world, so
    /// a turn of the body does not move the gun.
    yaw: f32,
    /// The gun's tilt, positive upward.
    pitch: f32,
    /// The goal's direction from the body's own. It can go past 180 degrees,
    /// because the chest keeps to its side for a while.
    side: f32,
    /// The part of the turn that the chest makes.
    twist: f32,
    /// The part of the turn that the whole drawn body makes.
    turn: f32,
    /// How long the gun still counts as firing, in seconds.
    hold: f32,
    /// What the latest shot went at.
    point: Option<Vec3>,
}

/// The turns that point a gun, for one pose.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GunPose {
    /// How much of the aim shows, from 0 to 1. The turns below already have
    /// it. The body's other aim gets the rest.
    pub weight: f32,
    /// The chest's turn about +Y.
    pub twist: f32,
    /// The whole body's turn about +Y.
    pub turn: f32,
    /// The gun's tilt, positive upward.
    pub pitch: f32,
}

/// `angle` as the same direction between -180 and 180 degrees, in radians.
fn wrap_angle(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

impl GunAim {
    /// The turns to pose with, or `None` while the gun is not aimed.
    fn pose(&self) -> Option<GunPose> {
        (self.weight > 0.0).then(|| GunPose {
            weight: self.weight,
            twist: self.twist * self.weight,
            turn: self.turn * self.weight,
            pitch: self.pitch * self.weight,
        })
    }

    /// The whole drawn body's turn about +Y now.
    fn drawn_turn(&self) -> f32 {
        self.turn * self.weight
    }

    /// Where the gun of a player at `shoulder` should point, or `None` when
    /// their body keeps its usual pose. `shooting` says whether the gun fires
    /// now, and `shot_at` is what it fires at.
    fn goal(
        &mut self,
        g: &Game,
        dt: f32,
        shoulder: Vec3,
        body_yaw: f32,
        shooting: bool,
        shot_at: Option<Vec3>,
    ) -> Option<GunGoal> {
        if shooting {
            self.hold = GUN_HOLD_SECS;
            self.point = shot_at.or(self.point);
        } else {
            self.hold = (self.hold - dt).max(0.0);
            if self.hold <= 0.0 {
                self.point = None;
            }
        }
        let (yaw, pitch) = if let Some(crosshair) = g.crosshair {
            let camera = dir_to_bevy(g.rig.forward());
            gun_direction(shoulder, crosshair.point, Some(camera), body_yaw)
        } else {
            gun_direction(shoulder, self.point?, None, body_yaw)
        };
        Some(GunGoal {
            yaw,
            pitch,
            firing: self.hold > 0.0,
        })
    }

    /// Moves the aim toward `goal` for a body that faces `body_yaw` about +Y.
    /// Without a goal, the body goes back to its usual pose.
    fn step(&mut self, dt: f32, body_yaw: f32, goal: Option<GunGoal>) {
        let ease = |tau: f32| 1.0 - (-dt / tau).exp();
        let Some(goal) = goal else {
            // The turns stay as they are and only fade, so that nothing swings
            // round on the way back.
            self.weight *= 1.0 - ease(GUN_LOWER_EASE);
            if self.weight < 1e-3 {
                *self = Self {
                    hold: self.hold,
                    point: self.point,
                    ..Self::default()
                };
            }
            self.yaw = body_yaw + self.twist + self.turn;
            return;
        };
        let starts = self.weight <= 0.0;
        let off = wrap_angle(goal.yaw - body_yaw);
        // The chest keeps to its side until the other one is clearly shorter.
        // Without this it would flip back and forth with a target behind.
        let same_side = self.side + wrap_angle(off - self.side);
        self.side = if starts || same_side.abs() > std::f32::consts::PI + GUN_SIDE_SLACK {
            off
        } else {
            same_side
        };
        let want_yaw = if goal.firing {
            goal.yaw
        } else {
            body_yaw + self.side.clamp(-GUN_TWIST_LIMIT, GUN_TWIST_LIMIT)
        };
        let want_pitch = goal.pitch.clamp(-GUN_PITCH_LIMIT, GUN_PITCH_LIMIT);
        if starts {
            self.yaw = want_yaw;
            self.pitch = want_pitch;
        } else {
            let k = ease(GUN_EASE);
            self.yaw = wrap_angle(self.yaw + wrap_angle(want_yaw - self.yaw) * k);
            self.pitch += (want_pitch - self.pitch) * k;
        }
        // The gun's direction from the body, on the side the chest is on.
        let gun = self.side + wrap_angle(self.yaw - body_yaw - self.side);
        let want_twist = gun.clamp(-GUN_TWIST_LIMIT, GUN_TWIST_LIMIT);
        if starts {
            self.twist = want_twist;
            self.turn = wrap_angle(gun - want_twist);
        } else {
            let most = GUN_TWIST_RATE * dt;
            self.twist += (want_twist - self.twist).clamp(-most, most);
            // The body makes up for whatever the chest does not turn.
            self.turn += wrap_angle(gun - self.twist - self.turn);
        }
        self.weight += (1.0 - self.weight) * ease(GUN_RAISE_EASE);
        if self.weight > 0.999 {
            self.weight = 1.0;
            // Whole circles show no difference at full weight. Without them
            // the body goes back the short way later.
            self.turn = wrap_angle(self.turn);
        }
    }
}

/// The direction about +Y and the tilt that point a gun at `shoulder` to
/// `point`. `camera` is where the camera looks, for a gun that follows the
/// crosshair. The camera stands beside and behind the body, so a point very
/// close to the body can lie to its side or at its back. The gun then points
/// where the camera looks. The change is made between 1.25 and 1.75 m, so
/// that the gun does not jump. A point right above or below leaves the gun at
/// `body_yaw`.
fn gun_direction(shoulder: Vec3, point: Vec3, camera: Option<Vec3>, body_yaw: f32) -> (f32, f32) {
    let to = point - shoulder;
    let (dir, level) = match camera {
        Some(camera) => {
            let far = viewer::blend::smoothstep((to.length() - 1.25) / 0.5);
            let dir = camera
                .lerp(to.normalize_or(camera), far)
                .normalize_or(camera);
            (dir, dir.xz().length())
        }
        // A target that stands inside the player would tilt the gun straight
        // up or down. It counts as at least 1 m away.
        None => (to, to.xz().length().max(1.0)),
    };
    let yaw = if dir.xz().length_squared() < 1e-4 {
        body_yaw
    } else {
        dir.x.atan2(dir.z)
    };
    (yaw, dir.y.atan2(level))
}

/// Whether an attack with `ability` shoots the gun that the player holds. A
/// tech attack counts when its own script launches a projectile.
fn shoots_the_gun(world: &sim::World, ability: play::AbilityId) -> bool {
    world.ability(ability).is_some_and(|def| {
        driven::ability_is_attack(def)
            && match def.attack {
                sim::resolve::Attack::Ranged => true,
                sim::resolve::Attack::Tech => fx::ability_shots_scripted(ability),
                _ => false,
            }
    })
}

/// Whether the player's gun fires now. `asked` is an ability that they
/// started this frame. A cast or a channel under way counts, and so does an
/// attack whose animation still plays.
fn player_shoots(g: &Game, asked: Option<play::AbilityId>) -> bool {
    let activating = g
        .world
        .unit(PLAYER)
        .and_then(|u| u.caster.activating)
        .and_then(|act| g.world.abilities.get(act.ability as usize))
        .map(|def| def.id);
    [asked, activating, fx::caster_action(PLAYER)]
        .into_iter()
        .flatten()
        .any(|ability| shoots_the_gun(&g.world, ability))
}

/// The facing in sim yaw against which the player's walk is chosen.
/// `drawn_turn` is the turn of the drawn body about +Y (see [`GunAim`]). While
/// it shows, the legs step for the way the hips face.
fn legs_facing(g: &Game, drawn_turn: f32) -> f32 {
    if drawn_turn.abs() < 5f32.to_radians() {
        g.facing
    } else {
        g.body_yaw - drawn_turn
    }
}

/// Turns the bones of `chain` about their own joints by their shares of
/// `angle` about `axis`.
fn turn_chain(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    chain: &[(usize, f32)],
    axis: Vec3,
    angle: f32,
) {
    if angle.abs() < 1e-5 {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    for &(index, share) in chain {
        if index >= n {
            continue;
        }
        let pivot = places[index].translation;
        let turn = Quat::from_axis_angle(axis, angle * share);
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if !compiled.is_descendant(index, joint) {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    }
}

/// Points a posed body's gun: turns the chest, turns the whole body about its
/// root, and tilts the chest. The tilt goes about the axis that is sideways to
/// the turned chest. About the body's own sideways axis it would roll the
/// chest instead.
pub fn gun_aim_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    gun: GunPose,
) {
    turn_chain(
        compiled,
        places,
        &compiled.gun_yaw_chain,
        Vec3::Y,
        gun.twist,
    );
    if gun.turn.abs() >= 1e-5 {
        let turn = Quat::from_rotation_y(gun.turn);
        for place in places.iter_mut() {
            place.translation = turn * place.translation;
            place.rotation = (turn * place.rotation).normalize();
        }
    }
    let sideways = Quat::from_rotation_y(gun.twist + gun.turn) * Vec3::X;
    // A negative turn about the sideways axis tilts the front up.
    turn_chain(
        compiled,
        places,
        &compiled.gun_pitch_chain,
        sideways,
        -gun.pitch,
    );
}

/// Applies analytical foot-grounding and slope-alignment IK to the pelvis,
/// knees, ankles, and toes in body-local Bevy Y-up space.
pub fn foot_ik_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    left_y: f32,
    right_y: f32,
    slope_pitch: f32,
    slope_roll: f32,
) {
    if left_y.abs() < 1e-4
        && right_y.abs() < 1e-4
        && slope_pitch.abs() < 1e-4
        && slope_roll.abs() < 1e-4
    {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    // Drop the pelvis by the lower foot offset so legs never over-extend.
    let pelvis_drop = left_y.min(right_y).min(0.0);
    if pelvis_drop.abs() > 1e-4 {
        for place in &mut places[..n] {
            place.translation.y += pelvis_drop;
        }
    }
    let align_foot = |places: &mut [Transform], ankle_name: &str, knee_name: &str, foot_y: f32| {
        let delta_y = foot_y - pelvis_drop;
        if let Some(&knee_idx) = compiled.bone_indices.get(knee_name)
            && knee_idx < n
            && delta_y.abs() > 1e-4
        {
            // Bend the knee slightly forward to absorb the vertical lift.
            let bend = (delta_y * 2.2).clamp(-0.45, 0.55);
            let pivot = places[knee_idx].translation;
            let turn = Quat::from_rotation_x(bend);
            let tin_k = compiled.tin[knee_idx];
            let tout_k = compiled.tout[knee_idx];
            for (joint, place) in places[..n].iter_mut().enumerate() {
                if compiled.tin[joint] < tin_k || compiled.tout[joint] > tout_k {
                    continue;
                }
                place.translation = pivot + turn * (place.translation - pivot);
                place.rotation = (turn * place.rotation).normalize();
            }
        }
        if let Some(&ankle_idx) = compiled.bone_indices.get(ankle_name)
            && ankle_idx < n
        {
            let pivot = places[ankle_idx].translation;
            let slope_rot = Quat::from_rotation_x(slope_pitch) * Quat::from_rotation_z(slope_roll);
            let tin_a = compiled.tin[ankle_idx];
            let tout_a = compiled.tout[ankle_idx];
            for (joint, place) in places[..n].iter_mut().enumerate() {
                if compiled.tin[joint] < tin_a || compiled.tout[joint] > tout_a {
                    continue;
                }
                place.translation =
                    pivot + slope_rot * (place.translation - pivot) + Vec3::Y * delta_y;
                place.rotation = (slope_rot * place.rotation).normalize();
            }
        }
    };
    align_foot(places, "leftankle", "leftknee", left_y);
    align_foot(places, "rightankle", "rightknee", right_y);
}

/// Applies procedural combat facial expressions (`Pain`, `Snarl`, `Effort`,
/// `Focused`) to jaw and brow bones when dialogue FaceFX lip-sync is inactive.
pub fn combat_facial_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    facial: swtor_physics::driver::CombatFacialState,
) {
    use swtor_physics::driver::CombatExpression;
    if facial.intensity <= 1e-3 || facial.expression == CombatExpression::Neutral {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    let w = facial.intensity.clamp(0.0, 1.0);
    let (jaw_pitch, brow_pitch) = match facial.expression {
        CombatExpression::Neutral => return,
        CombatExpression::Focused => (0.0, 0.08 * w),
        CombatExpression::Effort => (0.10 * w, 0.14 * w),
        CombatExpression::Snarl => (0.14 * w, 0.22 * w),
        CombatExpression::Pain => (0.22 * w, 0.26 * w),
    };
    let rotate_bone = |places: &mut [Transform], name: &str, angle_x: f32| {
        if angle_x.abs() <= 1e-5 {
            return;
        }
        let Some(&idx) = compiled.bone_indices.get(name) else {
            return;
        };
        if idx >= n {
            return;
        }
        let pivot = places[idx].translation;
        let turn = Quat::from_rotation_x(angle_x);
        let tin_b = compiled.tin[idx];
        let tout_b = compiled.tout[idx];
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if compiled.tin[joint] < tin_b || compiled.tout[joint] > tout_b {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    };
    for jaw in ["jaw", "fc_jaw", "fac_jaw"] {
        rotate_bone(places, jaw, jaw_pitch);
    }
    for brow in [
        "browleft",
        "browright",
        "fc_brow_l",
        "fc_brow_r",
        "leftbrow",
        "rightbrow",
    ] {
        rotate_bone(places, brow, brow_pitch);
    }
}

/// Bones that share a cutscene `Set Look At` head turn.
/// The joint entity of a body's `Head` bone, when its skeleton has one.
pub fn head_joint(body: &SkinnedBody) -> Option<Entity> {
    let at = body.set.compiled.head?;
    body.joint(at)
}

pub const HEAD_LOOK_CHAIN: [(&str, f32); 3] = [("Neck", 0.25), ("Neck1", 0.25), ("Head", 0.50)];

/// Computes the local yaw and pitch (radians) needed for a `+Z`-facing actor
/// at `actor_pos` with heading `actor_yaw` to look at `target_pos`. Returns
/// `(0.0, 0.0)` when the target sits behind the actor so heads never twist
/// unnaturally backwards.
pub fn head_look_angles(actor_pos: Vec3, actor_yaw: f32, target_pos: Vec3) -> (f32, f32) {
    let delta = target_pos - actor_pos;
    let local = Quat::from_rotation_y(-actor_yaw) * delta;
    if local.z <= 0.15 {
        return (0.0, 0.0);
    }
    let horiz = (local.x * local.x + local.z * local.z).sqrt().max(1e-4);
    let max_yaw = 55f32.to_radians();
    let max_pitch = 25f32.to_radians();
    let yaw = local.x.atan2(local.z).clamp(-max_yaw, max_yaw);
    // In right-handed Y-up space, a positive X rotation tilts +Z downward, so
    // looking up toward +Y takes a negative X angle.
    let pitch = (-local.y.atan2(horiz)).clamp(-max_pitch, max_pitch);
    (yaw, pitch)
}

/// Whether a character out of a scene keeps its eyes on its target: within
/// 25 m, and no more than 80 degrees to a side. The neck turns 55 degrees at
/// most, so with a target further round the head would stay at that limit,
/// looking at nothing.
fn head_follows(to_target: Vec3, forward: Vec3) -> bool {
    let flat = to_target.xz();
    to_target.length_squared() <= 25.0 * 25.0
        && flat.length_squared() > 1e-4
        && flat.normalize().dot(forward.xz().normalize_or_zero()) >= 80f32.to_radians().cos()
}

/// Applies a smooth cutscene head/neck look-at turn across whichever bones of
/// [`HEAD_LOOK_CHAIN`] exist in `skeleton`, normalizing their shares so a rig
/// with only `Neck` and `Head` still completes the full turn.
pub fn head_look_transforms(
    skeleton: &fmt_swtor::gr2::Model,
    places: &mut [Transform],
    yaw: f32,
    pitch: f32,
) {
    if yaw.abs() < 1e-4 && pitch.abs() < 1e-4 {
        return;
    }
    let compiled = viewer::model::CompiledSkeleton::new(skeleton);
    head_look_transforms_compiled(&compiled, places, yaw, pitch);
}

/// Applies [`head_look_transforms`] using precompiled bone indices and Euler
/// ancestry intervals in `compiled` with zero string scans and zero allocations.
pub fn head_look_transforms_compiled(
    compiled: &viewer::model::CompiledSkeleton,
    places: &mut [Transform],
    yaw: f32,
    pitch: f32,
) {
    if yaw.abs() < 1e-4 && pitch.abs() < 1e-4 {
        return;
    }
    let n = places.len().min(compiled.bone_count);
    let mut weight_sum = 0.0f32;
    for &(index, share) in &compiled.head_look_chain {
        if index < n {
            weight_sum += share;
        }
    }
    if weight_sum <= 1e-5 {
        return;
    }
    for &(index, share) in &compiled.head_look_chain {
        if index >= n {
            continue;
        }
        let s = share / weight_sum;
        let pivot = places[index].translation;
        let turn = Quat::from_rotation_y(yaw * s) * Quat::from_rotation_x(pitch * s);
        let tin_p = compiled.tin[index];
        let tout_p = compiled.tout[index];
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if compiled.tin[joint] < tin_p || compiled.tout[joint] > tout_p {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    }
}

/// The clip-frame world matrices for a posed set of joint transforms.
pub fn world_from_transforms(places: &[Transform]) -> Vec<fmt_swtor::gr2::Mat4> {
    viewer::blend::world_from_transforms(places)
}

/// Pose a skeleton from a weighted set of clips. Every clip is sampled at the
/// same fraction of its own length, so a walk and a run stay in step while
/// their lengths differ. The first clip is the base and each further clip is
/// blended in with its share of the total, which is the same result as a
/// normalized weighted blend and keeps every quaternion on its short path.
/// `aim` turns the spine chain on top of the blend and never moves the legs.
/// Samples and blends all active locomotion gaits in local bone space so bone
/// lengths stay exact through every gait transition.
pub fn pose_blended_local(
    set: &AnimationSet,
    weights: &[f32; 5],
    phase: f32,
) -> Vec<viewer::model::LocalBone> {
    let mut scratch = viewer::model::PoseScratch::default();
    pose_blended_local_into(set, weights, phase, &mut scratch);
    scratch.local
}

/// Samples and blends all active locomotion gaits into `scratch.local` with
/// zero heap allocations once `scratch` is warmed.
pub fn pose_blended_local_into(
    set: &AnimationSet,
    weights: &[f32; 5],
    phase: f32,
    scratch: &mut viewer::model::PoseScratch,
) {
    let fallback = idle_weights();
    let weights = if weights.iter().any(|weight| *weight > 1e-4) {
        weights
    } else {
        &fallback
    };
    let mut active = GAITS
        .iter()
        .zip(weights)
        .filter(|(_, weight)| **weight > 1e-4);
    let Some((first_gait, _)) = active.next() else {
        let (clip, bone) = set.clip(Gait::Idle);
        viewer::model::sample_local_into(
            &set.compiled,
            clip,
            bone,
            phase * clip.length,
            &mut scratch.local,
        );
        return;
    };
    let (first_clip, first_bone) = set.clip(*first_gait);
    viewer::model::sample_local_into(
        &set.compiled,
        first_clip,
        first_bone,
        phase * first_clip.length,
        &mut scratch.local,
    );
    let mut total = weights[first_gait.index()];
    for (gait, _) in active {
        let weight = weights[gait.index()];
        if weight <= 1e-4 {
            continue;
        }
        let (clip, bone) = set.clip(*gait);
        viewer::model::sample_local_into(
            &set.compiled,
            clip,
            bone,
            phase * clip.length,
            &mut scratch.layer_local,
        );
        let t = weight / (total + weight);
        viewer::blend::blend_local_masked(&mut scratch.local, &scratch.layer_local, t, None);
        total += weight;
    }
}

/// Applies optional FaceFX lip-sync keys once in local space, runs forward
/// kinematics once, and applies additive spine aim and cutscene head look-at.
pub fn finish_local_pose(
    skeleton: &fmt_swtor::gr2::Model,
    local: Vec<viewer::model::LocalBone>,
    aim: f32,
    look_at: Option<(f32, f32)>,
    face_keys: Option<(&[fmt_swtor::facefx::SkeletonKey], f32)>,
) -> (Vec<Transform>, Vec<fmt_swtor::gr2::Mat4>) {
    let compiled = viewer::model::CompiledSkeleton::new(skeleton);
    let mut scratch = viewer::model::PoseScratch {
        local,
        ..Default::default()
    };
    finish_local_pose_into(
        &compiled,
        skeleton,
        &mut scratch,
        aim,
        look_at,
        face_keys,
        true,
    );
    (scratch.places, scratch.world)
}

/// Applies FaceFX lip-sync keys, forward kinematics, spine aim, and head
/// look-at in place using `scratch`, writing results into `scratch.places` and
/// (when `needs_world` is true) `scratch.world` with zero heap allocations once
/// `scratch` is warmed.
pub fn finish_local_pose_into(
    compiled: &viewer::model::CompiledSkeleton,
    skeleton: &fmt_swtor::gr2::Model,
    scratch: &mut viewer::model::PoseScratch,
    aim: f32,
    look_at: Option<(f32, f32)>,
    face_keys: Option<(&[fmt_swtor::facefx::SkeletonKey], f32)>,
    needs_world: bool,
) {
    if let Some((keys, weight)) = face_keys {
        viewer::model::apply_face_local_weighted_into(compiled, &mut scratch.local, keys, weight);
    }
    viewer::model::world_from_local_into(skeleton, &scratch.local, &mut scratch.world);
    viewer::model::joint_transforms_into(&scratch.world, &mut scratch.places);
    let mut turned = false;
    if aim.abs() >= 1e-5 {
        aim_transforms_compiled(compiled, &mut scratch.places, aim);
        turned = true;
    }
    if let Some((yaw, pitch)) = look_at {
        head_look_transforms_compiled(compiled, &mut scratch.places, yaw, pitch);
        turned = true;
    }
    if turned && needs_world {
        viewer::blend::world_from_transforms_into(&scratch.places, &mut scratch.world);
    }
}

/// Marker inserted by [`attach_drivers`] on bodies that have no humanoid or
/// creature combat clip set, so `attach_drivers` does not re-check them every frame.
#[derive(Component)]
pub struct NoDriver;

/// Gives each humanoid, creature or droid body that fights (it carries a sim
/// id) its animation driver. `OPENHERO_DRIVER=0` turns the driver off.
pub fn attach_drivers(
    mut commands: Commands,
    area: Option<Res<AreaMaterials>>,
    mut bank: ResMut<driven::ClipBank>,
    bodies: Query<(Entity, &SkinnedBody, &Body), (Without<driven::Driven>, Without<NoDriver>)>,
) {
    let Some(area) = area else {
        return;
    };
    bank.set_install(area.install.clone());
    bank.drain_async(16);
    static DRIVER_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *DRIVER_OFF.get_or_init(|| std::env::var("OPENHERO_DRIVER").is_ok_and(|v| v == "0")) {
        return;
    }
    // An area's arrival brings every body at once, and the first body of a
    // type reads its clips: 1.2 s in one frame on Tython. The bodies are
    // given drivers over several frames instead, the player first, stopping
    // once a frame has spent its share.
    const FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);
    let started = std::time::Instant::now();
    let mut order: Vec<_> = bodies.iter().collect();
    order.sort_by_key(|(_, _, sim)| sim.0 != PLAYER);
    for (entity, body, sim) in order {
        if started.elapsed() > FRAME_BUDGET {
            break;
        }
        // Humanoid folders end in `new` (`bfnnew`). A creature's or droid's
        // folder names its combat clips `cb_ready_<n>` and `cb_attack_<n>`,
        // and it fights with no weapon. Other bodies (the protocol droid,
        // the dwarf) have no combat clips of their own.
        let humanoid = body.set.folder.ends_with("new");
        let creature = !humanoid
            && swtor_world::clipset::is_creature(
                &bank.folder_clips(&area.install, &body.set.folder),
            );
        if !humanoid && !creature {
            commands.entity(entity).insert(NoDriver);
            continue;
        }
        let weapon = if creature {
            swtor_world::clipset::Weapon::Unarmed
        } else {
            body.weapon.unwrap_or(swtor_world::clipset::Weapon::Unarmed)
        };
        let mut driver = driven::Driven::new(&mut bank, &area.install, &body.set, weapon, sim.0.0);
        driven::set_body_weapon(sim.0, driver.driver.weapon);
        driven::set_body_hue(sim.0, body.weapon_color.clone());
        // `OPENHERO_SHOT_COMBAT=1` starts the player with the weapon drawn,
        // for stills of the combat stance with no foe about.
        static SHOT_COMBAT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if sim.0 == PLAYER
            && *SHOT_COMBAT
                .get_or_init(|| std::env::var("OPENHERO_SHOT_COMBAT").is_ok_and(|v| v == "1"))
        {
            driver.ask(driven::Ask::Fight, &mut bank, &area.install, &body.set);
        }
        commands.entity(entity).insert(driver);
    }
}

/// A body type's posed skeleton, shared by every body of that type that
/// plays the same clips: its joints, their matrices in the cloth's space
/// (empty when no body needs them), and its head's wrinkles.
#[doc(hidden)]
#[derive(Default)]
pub struct PosedBody {
    places: Vec<Transform>,
    world: Vec<fmt_swtor::gr2::Mat4>,
    wrinkles: [Vec4; 2],
}

/// Pose every skinned piece of a look at the clip clock's own time. The bones
/// are worked out once a frame and shared, because every piece of a body
/// hangs from the same skeleton.
/// Default maximum distance in metres from the player at which non-speaking
/// NPCs continue posing their skeleton every frame. `OPENHERO_NPC_ANIM_DISTANCE=0`
/// or `off` disables animation distance culling.
pub const DEFAULT_NPC_ANIM_DISTANCE: f32 = 80.0;

fn npc_anim_distance_sq() -> Option<f32> {
    static DIST_SQ: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *DIST_SQ.get_or_init(|| {
        let dist = match std::env::var("OPENHERO_NPC_ANIM_DISTANCE")
            .ok()
            .as_deref()
            .map(str::trim)
        {
            None | Some("") => DEFAULT_NPC_ANIM_DISTANCE,
            Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
            Some(v) => v
                .parse::<f32>()
                .ok()
                .filter(|d| d.is_finite())
                .map(|d| d.max(0.0))
                .unwrap_or(DEFAULT_NPC_ANIM_DISTANCE),
        };
        (dist > 0.0).then_some(dist * dist)
    })
}

#[inline]
fn transform_approx_eq(a: &Transform, b: &Transform) -> bool {
    a.translation.abs_diff_eq(b.translation, 1e-4)
        && a.scale.abs_diff_eq(b.scale, 1e-4)
        && a.rotation.dot(b.rotation).abs() > 1.0 - 1e-6
}

/// Picks one wanted head look-at angle per frame (explicit/cutscene or
/// player target first, then combat target, then zero), eases once, and returns
/// whether a non-zero look-at angle is active.
fn step_head_look_at(
    body: &mut SkinnedBody,
    dt: f32,
    look_target_angles: Option<(f32, f32)>,
    combat_ik_angles: Option<(f32, f32)>,
) -> bool {
    let (want_yaw, want_pitch, tau) = match (look_target_angles, combat_ik_angles) {
        (Some((yaw, pitch)), _) => (yaw, pitch, 0.18),
        (None, Some((yaw, pitch))) => (yaw, pitch, 0.14),
        (None, None) => (0.0, 0.0, 0.18),
    };
    let k = 1.0 - (-dt / tau).exp();
    body.look_at_yaw += (want_yaw - body.look_at_yaw) * k;
    body.look_at_pitch += (want_pitch - body.look_at_pitch) * k;
    body.look_at_yaw.abs() > 1e-4 || body.look_at_pitch.abs() > 1e-4
}

#[doc(hidden)]
pub struct OwnPoseJob {
    set: std::sync::Arc<AnimationSet>,
    driving_active: bool,
    has_look_at: bool,
    needs_world: bool,
    jolted: bool,
    /// How the player points their gun.
    gun: Option<GunPose>,
}

#[doc(hidden)]
pub struct SharedPoseJob {
    key: (usize, [u32; 5], u32, u32),
    set: std::sync::Arc<AnimationSet>,
    weights: [f32; 5],
    phase: f32,
    aim: f32,
    needs_world: bool,
}

enum PoseSource {
    Own(std::sync::Arc<AnimationSet>),
    Shared(usize),
}

static DO_NPC_CLOTH_SIM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static DO_CONV_CLOTH_SIM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Enables or disables cloth simulation on non-player characters (`DoNPCClothSimulation`).
pub fn set_npc_cloth_simulation(enabled: bool) {
    DO_NPC_CLOTH_SIM.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Returns whether NPC cloth simulation is enabled (`OPENHERO_NPC_CLOTH_SIM=0` disables it).
pub fn npc_cloth_simulation() -> bool {
    static ENV_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let env_off =
        *ENV_OFF.get_or_init(|| std::env::var("OPENHERO_NPC_CLOTH_SIM").is_ok_and(|v| v == "0"));
    !env_off && DO_NPC_CLOTH_SIM.load(std::sync::atomic::Ordering::Relaxed)
}

/// Enables or disables cloth simulation during conversations (`DoClothSimInConversation`).
pub fn set_conversation_cloth_simulation(enabled: bool) {
    DO_CONV_CLOTH_SIM.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Returns whether conversation cloth simulation is enabled (`OPENHERO_CONV_CLOTH_SIM=0` disables it).
pub fn conversation_cloth_simulation() -> bool {
    static ENV_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let env_off =
        *ENV_OFF.get_or_init(|| std::env::var("OPENHERO_CONV_CLOTH_SIM").is_ok_and(|v| v == "0"));
    !env_off && DO_CONV_CLOTH_SIM.load(std::sync::atomic::Ordering::Relaxed)
}

const MAX_NPC_CLOTH_LOD0: usize = 4;
const MAX_NPC_CLOTH_LOD0_DIST_M: f32 = 18.0;
const MAX_NPC_CLOTH_LOD1: usize = 8;

fn max_cloth_lod(
    a: swtor_physics::cloth::ClothLod,
    b: swtor_physics::cloth::ClothLod,
) -> swtor_physics::cloth::ClothLod {
    if (a as u8) >= (b as u8) { a } else { b }
}

/// Assigns the minimum [`ClothLod`] for each cloth-bearing body in a frame.
/// The player always keeps `Lod0`; at most [`MAX_NPC_CLOTH_LOD0`] nearest NPCs
/// within [`MAX_NPC_CLOTH_LOD0_DIST_M`] run at `Lod0`, the next
/// [`MAX_NPC_CLOTH_LOD1`] step at `Lod1`, and remaining NPCs step at `Lod2`.
fn compute_adaptive_cloth_min_lods(
    entries: &[(bool, bool, Option<f32>)],
) -> Vec<swtor_physics::cloth::ClothLod> {
    use swtor_physics::cloth::ClothLod;
    let mut out = vec![ClothLod::Lod0; entries.len()];
    let mut npc_indices: Vec<(usize, f32)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, &(is_player, cloth_physics, cam_dist))| {
            (!is_player && cloth_physics).then_some((i, cam_dist.unwrap_or(f32::MAX)))
        })
        .collect();
    npc_indices.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut lod0_used = 0usize;
    let mut lod1_used = 0usize;
    for (idx, dist) in npc_indices {
        if dist <= MAX_NPC_CLOTH_LOD0_DIST_M && lod0_used < MAX_NPC_CLOTH_LOD0 {
            out[idx] = ClothLod::Lod0;
            lod0_used += 1;
        } else if lod1_used < MAX_NPC_CLOTH_LOD1 {
            out[idx] = ClothLod::Lod1;
            lod1_used += 1;
        } else {
            out[idx] = ClothLod::Lod2;
        }
    }
    out
}

#[doc(hidden)]
pub struct ClothStepJob {
    entity: Entity,
    cloth: Vec<ClothRun>,
    world_mats: Vec<fmt_swtor::gr2::Mat4>,
    world_rot: swtor_physics::cloth::Quat,
    world_pos: swtor_physics::cloth::Vec3,
    dt: f32,
    cam_dist: Option<f32>,
    cloth_physics: bool,
    is_player: bool,
    min_lod: swtor_physics::cloth::ClothLod,
    matrices: Vec<Vec<fmt_swtor::gr2::Mat4>>,
}

/// Moves one body's cloth on by the frame's time and works out its joints.
/// The simulation keeps its own clock and takes a step of 1/64 or 1/32 of a
/// second, by its detail level, whenever one is due. So it is handed every
/// frame's time and the joints are written every frame.
fn step_cloth_job(job: &mut ClothStepJob) {
    for (run, mats) in job.cloth.iter_mut().zip(job.matrices.iter_mut()) {
        if job.cloth_physics {
            let natural_lod = job
                .cam_dist
                .map(|d| {
                    let g = d / swtor_world::spawners::GR2_TO_METRES;
                    run.sim.sim.select_lod(g * g)
                })
                .unwrap_or(Some(swtor_physics::cloth::ClothLod::Lod0));
            match natural_lod {
                Some(nat) => {
                    let effective = max_cloth_lod(nat, job.min_lod);
                    run.sim.sim.set_lod(effective);
                    run.sim
                        .step(&job.world_mats, job.world_rot, job.world_pos, job.dt, None);
                }
                None => {
                    run.sim
                        .snap_to_pose(&job.world_mats, job.world_rot, job.world_pos);
                }
            }
        } else {
            run.sim
                .snap_to_pose(&job.world_mats, job.world_rot, job.world_pos);
        }
        run.sim.joint_matrices_metres_into(&job.world_mats, mats);
    }
}

#[doc(hidden)]
pub struct WritePoseJob {
    entity: Entity,
    first_pose: bool,
    needs_world: bool,
    source: PoseSource,
}

/// Works out one shared pose with `scratch` into `out`.
fn pose_shared(job: &SharedPoseJob, scratch: &mut viewer::model::PoseScratch, out: &mut PosedBody) {
    pose_blended_local_into(&job.set, &job.weights, job.phase, scratch);
    finish_local_pose_into(
        &job.set.compiled,
        &job.set.skeleton,
        scratch,
        job.aim,
        None,
        None,
        job.needs_world,
    );
    out.wrinkles = viewer::model::wrinkle_amounts(&job.set.compiled, &scratch.local);
    out.places.clear();
    out.places.extend_from_slice(&scratch.places);
    out.world.clear();
    if job.needs_world {
        out.world.extend_from_slice(&scratch.world);
    }
}

/// Whether a body this far from the player casts no shadow by its distance.
/// `was` is the answer of the frame before. A body stops past 58 m and starts
/// again within 52 m, so one that stands near the limit does not flicker.
fn too_far_to_cast(was: bool, distance_sq: f32) -> bool {
    let limit: f32 = if was { 52.0 } else { 58.0 };
    distance_sq > limit * limit
}

/// How far in metres any part of a body is taken to be from its feet.
const BODY_REACH_M: f32 = 5.0;

/// Whether a body at `feet` can be in the shadow map of a lamp. `lamps` holds
/// where each lamp with a shadow map is and how far in metres it reaches.
fn near_casting_lamp(lamps: &[(Vec3, f32)], feet: Vec3) -> bool {
    lamps
        .iter()
        .any(|&(at, reach)| at.distance_squared(feet) <= (reach + BODY_REACH_M).powi(2))
}

/// The shots a gun's clip fires for a use of `ability` when no script of the
/// ability launches them. `None` when the body has no such shots. A ranged
/// attack whose clip names no shot fires one at its start. The bolts of these
/// shots are drawn only when [`fx::ability_needs_plain_bolt`] says so.
fn unscripted_shots(
    world: &sim::World,
    d: &driven::Driven,
    ability: play::AbilityId,
) -> Option<Vec<driven::Shot>> {
    if !driven::shoots(d.driver.weapon) || fx::ability_shots_scripted(ability) {
        return None;
    }
    if !d.fires.is_empty() {
        return Some(d.fires.clone());
    }
    let def = world.ability(ability)?;
    let ranged = def.attack == sim::resolve::Attack::Ranged && driven::ability_is_attack(def);
    ranged.then(|| {
        vec![driven::Shot {
            at: 0.0,
            off_hand: false,
        }]
    })
}

/// The path of a gun's shots that no script launches.
struct ShotLine {
    caster: EntityId,
    /// Where a shot starts when the gun has no muzzle point.
    start: Vec3,
    to: Vec3,
    target: Option<EntityId>,
    free: Option<viewer::state::FreeShot>,
}

impl ShotLine {
    /// A shot goes to the target, to the place under the crosshair for an
    /// attack without a target, or else 15 m forward.
    fn of(
        game: &Game,
        walk: &Walk,
        me: &sim::Unit,
        transform: &Transform,
        struck: Option<EntityId>,
        free: Option<viewer::state::FreeShot>,
    ) -> Self {
        let feet = |u: &sim::Unit| {
            if u.id == PLAYER && !walk.collision.is_empty() {
                area_to_bevy(walk.motion.feet)
            } else if let Some(fw) = walk.foes.get(&u.id) {
                area_to_bevy(fw.motion.feet)
            } else {
                to_bevy(u.position)
            }
        };
        let from = feet(me) + Vec3::Y * 1.4;
        let target = struck.or(me.target).filter(|_| free.is_none());
        let to = if let Some(shot) = free {
            shot.point
        } else if let Some(them) = target.and_then(|t| game.world.unit(t)) {
            feet(them) + Vec3::Y * 1.2
        } else {
            let facing = (transform.rotation * Vec3::Z).normalize_or_zero();
            from + facing * 15.0
        };
        ShotLine {
            caster: me.id,
            start: from + (to - from).normalize_or_zero() * 0.6,
            to,
            target,
            free,
        }
    }

    /// Fires `shots` and returns when the first one lands, in seconds. The bolts
    /// are not drawn when a script shows the shots.
    fn shoot(
        &self,
        body: &SkinnedBody,
        ability: play::AbilityId,
        shots: &[driven::Shot],
        bolts: &mut driven::Bolts,
    ) -> Option<f32> {
        let first = shots.first()?.at;
        let speed_m = self.fire(body, ability, shots, bolts);
        Some(first + self.start.distance(self.to) / speed_m)
    }

    /// Queues a bolt for each of `shots`, from the gun in the hand that fires
    /// it. Returns the bolts' speed in metres a second.
    fn fire(
        &self,
        body: &SkinnedBody,
        ability: play::AbilityId,
        shots: &[driven::Shot],
        bolts: &mut driven::Bolts,
    ) -> f32 {
        let meta = fx::ability_projectile_meta(ability).unwrap_or_default();
        let speed_m = meta.speed_m.filter(|s| s.is_finite() && *s > 0.0);
        let unseen = !fx::ability_needs_plain_bolt(ability);
        let speed_m = speed_m.or(unseen.then_some(driven::UNSEEN_BOLT_SPEED));
        let crystal_color = meta.hue.or_else(|| body.weapon_color.clone());
        for shot in shots {
            let off_hand = || {
                body.weapon_attachments
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case("fx_muzzle_offhand"))
                    .map(|(_, e)| *e)
            };
            let muzzle = shot.off_hand.then(off_hand).flatten().or(body.muzzle);
            bolts.0.push(driven::BoltRequest {
                muzzle,
                fallback_from: self.start,
                to: self.to,
                wait_secs: shot.at,
                config_id: fx::DEFAULT_BLASTER_CONFIG_ID,
                speed_m,
                crystal_color: crystal_color.clone(),
                projectile_name: meta.name.clone(),
                caster: Some(self.caster),
                target: self.target,
                ability: Some(ability),
                free: self.free,
                unseen,
            });
        }
        speed_m.unwrap_or(driven::BOLT_SPEED)
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn animate_skinned_bodies(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    cutscene: Res<CutsceneState>,
    mut clock: ResMut<ClipClock>,
    mut bodies: Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &Visibility,
        &Transform,
        &GlobalTransform,
        Option<&mut driven::Driven>,
        Option<&NpcLocomotion>,
        Option<&mut FacePlayback>,
        Option<&mut WrinkledHead>,
    )>,
    mut piece_info: Query<
        (
            Option<&ViewVisibility>,
            Has<bevy::light::NotShadowCaster>,
            Has<viewer::eye::EyeMesh>,
            Option<&mut bevy::camera::primitives::Aabb>,
        ),
        Without<SkinnedBody>,
    >,
    (mut transforms, cameras, mut wrinkles, lamps): (
        Query<&mut Transform, Without<SkinnedBody>>,
        Query<(&Camera, &GlobalTransform, Has<viewer::MainCamera>)>,
        Query<&mut viewer::skin::AnimatedWrinkles>,
        Query<(&GlobalTransform, &SpotLight)>,
    ),
    (area, area_play): (Option<Res<AreaMaterials>>, Option<Res<AreaPlay>>),
    mut bank: ResMut<driven::ClipBank>,
    mut asks: ResMut<driven::Asks>,
    mut ragdolls: ResMut<driven::DefeatRagdolls>,
    mut locked: ResMut<driven::PlayerLocked>,
    walk: Res<Walk>,
    (mut bolts, mut combat_sounds): (ResMut<driven::Bolts>, ResMut<driven::CombatSoundQueue>),
    (
        mut stats,
        mut actor_positions,
        mut sim_entities,
        mut posed,
        mut posed_pool,
        mut shared_scratch,
        mut cloth_jobs,
        mut throttle_accum,
        mut pending,
        mut live_bodies,
        mut last_area_id,
        mut own_jobs,
        mut shared_jobs,
        mut write_jobs,
        mut casting_lamps,
        mut gun_aim,
    ): (
        Local<AnimStats>,
        Local<std::collections::HashMap<Entity, Vec3>>,
        Local<std::collections::HashMap<EntityId, Entity>>,
        Local<Vec<PosedBody>>,
        Local<Vec<PosedBody>>,
        Local<viewer::model::PoseScratch>,
        Local<Vec<ClothStepJob>>,
        Local<std::collections::HashMap<Entity, f32>>,
        Local<driven::Pending>,
        Local<std::collections::HashSet<EntityId>>,
        Local<Option<String>>,
        Local<std::collections::HashMap<Entity, OwnPoseJob>>,
        Local<Vec<SharedPoseJob>>,
        Local<Vec<WritePoseJob>>,
        Local<Vec<(Vec3, f32)>>,
        Local<GunAim>,
    ),
) {
    static STATS_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let stats_on =
        *STATS_ON.get_or_init(|| std::env::var("OPENHERO_ANIM_STATS").is_ok_and(|v| v == "1"));
    let t_all = std::time::Instant::now();
    if let Some(a) = area.as_deref() {
        bank.set_install(a.install.clone());
        bank.drain_async(16);
    }
    // The attacks that were blocked just now. Their reaction may wait, and their
    // scripts can ask for a parry before it starts.
    let blocked: Vec<_> = asks
        .0
        .iter()
        .filter_map(|(who, ask, _)| match ask {
            driven::Ask::BlockReaction { by, ability, .. } => Some((*who, *by, *ability)),
            _ => None,
        })
        .collect();
    // Asks that wait (a blow's reaction until the swing lands) count down
    // here, and the ones that are due go to their bodies this frame.
    let asked = pending.due(std::mem::take(&mut asks.0), time.delta_secs());
    driven::note_block_contacts(&asked);
    // The caster animations the script runner asked for. A body that is not
    // driven this frame drops its own.
    let script_actions = driven::take_script_actions();
    // The target actions the attackers' appearance scripts asked for.
    let target_actions = driven::take_target_actions();
    // The hits the script runner found land as flurries.
    let flurry_hits = driven::take_flurry_hits();
    driven::set_flurry_random(game.menu.gameplay.random_flurry);
    let current_area = area_play.as_ref().map(|a| a.id.as_str());
    if current_area != last_area_id.as_deref() {
        ragdolls.clear();
        *last_area_id = current_area.map(str::to_string);
    }
    if ragdolls.count() > 0 {
        live_bodies.clear();
        for (_, _, sim, ..) in bodies.iter() {
            if let Some(b) = sim {
                live_bodies.insert(b.0);
            }
        }
        ragdolls.retain_units(&live_bodies);
    }
    if bodies.is_empty() {
        return;
    }
    clock.phase += time.delta_secs();
    ragdolls.step_world(time.delta_secs());
    combat_sounds
        .0
        .extend(ragdolls.landing_sounds(time.elapsed_secs_f64()));
    // Snapshot visible actor world transforms once per frame for head look-at.
    actor_positions.clear();
    sim_entities.clear();
    let mut player_entity: Option<Entity> = None;
    for (entity, _, sim, visibility, transform, ..) in bodies.iter() {
        if matches!(*visibility, Visibility::Hidden) {
            continue;
        }
        actor_positions.insert(entity, transform.translation);
        if let Some(b) = sim {
            sim_entities.insert(b.0, entity);
            if b.0 == PLAYER {
                player_entity = Some(entity);
            }
        }
    }
    // The moment every face is asked to be at, for a still.
    let face_asked = std::mem::replace(&mut clock.face, NO_FACE_TIME);
    let face_time = (face_asked >= 0.0).then_some(face_asked);
    let player_pos = player_entity.and_then(|e| actor_positions.get(&e).copied());
    let cam_pos = cameras
        .iter()
        .filter(|(cam, _, _)| cam.is_active)
        .find(|(_, _, is_main)| *is_main)
        .or_else(|| cameras.iter().find(|(cam, _, _)| cam.is_active))
        .map(|(_, gt, _)| gt.translation())
        .or(player_pos);
    let npc_cloth_on = npc_cloth_simulation();
    let conv_cloth_on = conversation_cloth_simulation();
    let in_conv_global = game.talk.is_some();
    let anim_dist_sq = npc_anim_distance_sq();
    if throttle_accum.len() > 256 {
        throttle_accum.retain(|e, _| actor_positions.contains_key(e));
    }
    // Each body type's skeleton is posed once a frame, and once more for each
    // body that speaks; every other body of that type shares the pose.
    posed_pool.append(&mut posed);
    own_jobs.clear();
    shared_jobs.clear();
    write_jobs.clear();
    let clock_phase = clock.phase;
    const MAX_SHADOW_TRANSITIONS_PER_FRAME: usize = 32;
    let mut shadow_transitions_left = MAX_SHADOW_TRANSITIONS_PER_FRAME;
    // A lamp has a Bevy light only while it has a shadow map.
    casting_lamps.clear();
    casting_lamps.extend(
        lamps
            .iter()
            .filter(|(_, light)| light.shadow_maps_enabled)
            .map(|(at, light)| (at.translation(), light.range)),
    );
    for (
        entity,
        mut body,
        sim,
        visibility,
        transform,
        _global,
        mut driven,
        npc_loco,
        mut face,
        _wrinkled,
    ) in &mut bodies
    {
        // A line goes on while its body is hidden, as its voice does. The
        // frame its face has faded out, the body is still posed, without it.
        let had_face = face.is_some();
        // A face in a scene is always posed. One in the background follows
        // the rules for bodies that are far away or out of sight.
        let in_scene = face.as_deref().is_some_and(|face| !face.background);
        let has_face = face
            .as_deref_mut()
            .is_some_and(|face| face.step(time.delta_secs(), face_time));
        if had_face && !has_face {
            commands.entity(entity).remove::<FacePlayback>();
        }
        // A hidden test body waits its turn; posing it would only cost time.
        stats.bodies += 1;
        if matches!(*visibility, Visibility::Hidden) {
            stats.hidden += 1;
            continue;
        }
        let scene_held = game.talk.as_ref().is_some_and(|t| t.held);
        let player = sim.is_some_and(|body| body.0 == PLAYER);
        let in_cutscene = game.talk.is_some();
        let legs = player_legs(&game, &body.weights);
        let dist_sq = player_pos.map(|origin| transform.translation.distance_squared(origin));
        // Toggle NotShadowCaster on distant NPC pieces with a 52 m / 58 m
        // hysteresis band, skipping steady-state frames and rate-limiting
        // transitions per frame to prevent bulk archetype-migration spikes.
        // A body that a lamp's shadow map can show keeps its shadow.
        if !player && let Some(d2) = dist_sq {
            let want_culled = !in_cutscene
                && too_far_to_cast(body.shadow_culled, d2)
                && !near_casting_lamp(&casting_lamps, transform.translation);
            if want_culled != body.shadow_culled && (in_cutscene || shadow_transitions_left > 0) {
                let mut changed = 0usize;
                for &piece in &body.pieces {
                    if let Ok((_, has_no_shadow, is_eye, _)) = piece_info.get(piece) {
                        if is_eye {
                            continue;
                        }
                        if want_culled && !has_no_shadow {
                            commands
                                .entity(piece)
                                .try_insert(bevy::light::NotShadowCaster);
                            changed += 1;
                        } else if !want_culled && has_no_shadow {
                            commands
                                .entity(piece)
                                .remove::<bevy::light::NotShadowCaster>();
                            changed += 1;
                        }
                    }
                }
                body.shadow_culled = want_culled;
                shadow_transitions_left = shadow_transitions_left.saturating_sub(changed);
            }
        }
        // Skip per-frame skeleton posing for distant idle NPCs outside cutscenes
        // so large hubs with hundreds of NPCs do not burn CPU off in other rooms.
        if !player
            && !in_cutscene
            && sim.is_none()
            && !in_scene
            && let (Some(d2), Some(limit_sq)) = (dist_sq, anim_dist_sq)
            && d2 > limit_sq
        {
            stats.far += 1;
            continue;
        }
        let t_body = std::time::Instant::now();
        let (npc_moving, npc_walking) = if let Some(fw) = sim.and_then(|b| walk.foes.get(&b.0)) {
            (fw.moving, fw.walking)
        } else if let Some(loco) = npc_loco {
            (loco.moving, loco.walking)
        } else {
            (false, false)
        };
        let sim_idle_far = !player
            && !in_cutscene
            && sim.is_some()
            && !in_scene
            && !npc_moving
            && driven.as_ref().is_none_or(|d| {
                !d.activating
                    && d.pose
                        .as_ref()
                        .is_none_or(|p| p.full.is_none() && p.upper.is_none())
                    && d.driver.defences.is_empty()
                    && d.overlay.is_none()
            })
            && matches!((dist_sq, anim_dist_sq), (Some(d2), Some(limit_sq)) if d2 > limit_sq);
        let first_pose = !body.posed_once;
        body.posed_once = true;
        let on_screen = if player || in_cutscene || in_scene || first_pose {
            true
        } else {
            let mut has_view_vis = false;
            let mut any_visible = false;
            for &piece in &body.pieces {
                if let Ok((Some(vv), _, _, _)) = piece_info.get(piece) {
                    has_view_vis = true;
                    if vv.get() {
                        any_visible = true;
                        break;
                    }
                }
            }
            !has_view_vis || any_visible
        };
        let dt_rate = time.delta_secs();
        let rate_throttled = if !player
            && !in_cutscene
            && !in_scene
            && on_screen
            && !sim_idle_far
            && let Some(d2) = dist_sq
        {
            let interval = if d2 > 60.0 * 60.0 {
                Some(1.0 / 15.0)
            } else if d2 > 30.0 * 30.0 {
                Some(1.0 / 30.0)
            } else {
                None
            };
            if let Some(interval) = interval {
                let acc = throttle_accum.entry(entity).or_insert(interval);
                *acc += dt_rate;
                if *acc < interval {
                    true
                } else {
                    *acc %= interval;
                    false
                }
            } else {
                throttle_accum.remove(&entity);
                false
            }
        } else {
            false
        };
        let skip_visual_pose = !on_screen || sim_idle_far || rate_throttled;
        let target = if player && !in_cutscene {
            // Compare movement against steering `facing` (not lagging `body_yaw`)
            // so turning into or out of a strafe never flashes `RunBack`.
            let facing = legs_facing(&game, gun_aim.drawn_turn());
            locomotion_weights(game.movement, facing, legs.run)
        } else if npc_moving && !in_cutscene {
            // An NPC faces where it goes, so it walks or runs straight ahead.
            locomotion_weights((0.0, 1.0), 0.0, !npc_walking)
        } else {
            idle_weights()
        };
        // Morpheme transitions are timed blends; every weight here reaches
        // its target with the same 0.18 s ease.
        let dt = time.delta_secs();
        let k = 1.0 - (-dt / 0.18).exp();
        for (weight, target) in body.weights.iter_mut().zip(target) {
            *weight += (target - *weight) * k;
        }
        normalize_weights(&mut body.weights);
        // Where the player's attack goes while they make one without a target.
        // No target turns the body then.
        let (free, struck) = if player && !in_cutscene {
            let started = asked.iter().rev().find_map(|(who, ask)| match ask {
                driven::Ask::Ability(a) | driven::Ask::Use(a) if *who == PLAYER => Some(*a),
                _ => None,
            });
            let free = driven::free_attack(&game, started);
            // An attack along the crosshair can strike another unit than the
            // player's target. It is aimed at that unit while it plays.
            let struck = driven::struck_now(&game, started).filter(|_| free.is_none());
            (free, struck)
        } else {
            (None, None)
        };
        let chosen = if player && free.is_none() && struck.is_none() {
            chosen_target(&game)
        } else {
            None
        };
        let aim = if player && !in_cutscene {
            forced_aim().unwrap_or_else(|| {
                // A body that hides in cover keeps its back straight.
                if driven.as_deref().is_some_and(|d| d.hiding()) {
                    0.0
                } else {
                    aim_twist_toward(&game, chosen)
                }
            })
        } else {
            0.0
        };
        body.aim += (aim - body.aim) * (1.0 - (-dt / 0.12).exp());
        // Step cutscene or gameplay head look-at toward the target. The player
        // looks only at one they chose, and else straight ahead.
        let look_entity = match body.look_at_target {
            Some(explicit) => explicit,
            None if in_cutscene => {
                if player {
                    cutscene.primary_npc
                } else if cutscene.primary_npc == Some(entity) {
                    player_entity
                } else {
                    None
                }
            }
            None if player => chosen
                .and_then(|tid| sim_entities.get(&tid).copied())
                .filter(|&target_ent| {
                    target_ent != entity
                        && actor_positions.get(&target_ent).is_some_and(|p| {
                            head_follows(p - transform.translation, transform.rotation * Vec3::Z)
                        })
                }),
            None => None,
        };
        let look_target_angles = look_entity
            .and_then(|e| actor_positions.get(&e).copied())
            .map(|target_pos| {
                let fwd = transform.rotation * Vec3::Z;
                let actor_yaw = fwd.x.atan2(fwd.z);
                head_look_angles(transform.translation, actor_yaw, target_pos)
            });
        let mut combat_ik_angles: Option<(f32, f32)> = None;
        let mut gun_goal: Option<GunGoal> = None;
        // The driver picks the movement set for its stance, and its layers
        // play over the movement below. Conversations keep the plain set.
        let install = area.as_deref().map(|a| &a.install);
        let mut set = body.set.clone();
        if let (Some(d), Some(install)) = (driven.as_deref_mut(), install)
            && !in_cutscene
        {
            let id = sim.map(|b| b.0);
            let my_pos = transform.translation;
            let my_fwd = transform.rotation * Vec3::Z;
            let my_yaw = my_fwd.x.atan2(my_fwd.z);
            // The attacker's direction from where this body faces, in
            // degrees, positive to the body's left.
            let bearing_of = |by: EntityId| -> Option<f32> {
                let attacker = game.world.unit(by)?;
                let delta = to_bevy(attacker.position) - my_pos;
                if delta.xz().length_squared() < 1e-4 {
                    return None;
                }
                let atk_yaw = delta.x.atan2(delta.z);
                let rel = (atk_yaw - my_yaw + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                Some(rel.to_degrees())
            };
            if player {
                d.prewarm_abilities(&game.bar, &mut bank, install, &body.set);
            }
            d.script_actions.clear();
            if !script_actions.is_empty() {
                for a in &script_actions {
                    if Some(a.who) == id {
                        d.script_actions.push(a.clone());
                    }
                }
            }
            d.activating = id
                .and_then(|i| game.world.unit(i))
                .is_some_and(|u| u.caster.activating.is_some());
            if let Some(i) = id
                && body.last_reported_weapon != Some(d.driver.weapon)
            {
                driven::set_body_weapon(i, d.driver.weapon);
                driven::set_body_hue(i, body.weapon_color.clone());
                body.last_reported_weapon = Some(d.driver.weapon);
            }
            d.target_bearing = id
                .and_then(|i| game.world.unit(i))
                .and_then(|u| struck.or(u.target))
                .filter(|t| Some(*t) != id && free.is_none())
                .and_then(bearing_of);
            // Whether the guard is up decides where a defence plays.
            d.action.set_rules(game.world.rules);
            if let Some(u) = id.and_then(|i| game.world.unit(i)) {
                d.action.blocking = u.blocking;
            }
            for (_, by, ability) in blocked.iter().filter(|(who, ..)| Some(*who) == id) {
                d.note_block(*by, *ability);
            }
            for ta in target_actions.iter().filter(|t| Some(t.who) == id) {
                let bearing = bearing_of(ta.by).unwrap_or(0.0);
                d.react(ta, bearing, &mut bank, install, &body.set);
            }
            for (who, ask) in &asked {
                if Some(*who) == id {
                    if let driven::Ask::RollDodge { dir, .. } = ask {
                        d.roll_dir = Some(action_anim::RollDir::from_sim_dir(*dir, my_fwd));
                    }
                    // A lightsaber that blocks a bolt turns it aside. Any other
                    // blocked blow shows as a block or a parry.
                    if let driven::Ask::BlockReaction {
                        by,
                        ability,
                        perfect,
                    } = ask
                    {
                        let bearing = bearing_of(*by).unwrap_or(0.0);
                        let turned = game.world.turns_bolt(*who, *ability)
                            && d.turn_bolt(*by, *ability, bearing, &mut bank, install, &body.set)
                                .is_some();
                        if !turned {
                            // A shot's reaction has waited for its bolt.
                            let landed = fx::ability_launches_projectile(*ability)
                                || game
                                    .world
                                    .ability(*ability)
                                    .is_some_and(|def| def.attack == sim::resolve::Attack::Ranged);
                            d.block_hit(*perfect, landed, bearing, &mut bank, install, &body.set);
                        }
                        continue;
                    }
                    if let driven::Ask::Ability(ability_id) = ask
                        && let Some(def) = game.world.ability(*ability_id)
                    {
                        d.set_ability_offensive(*ability_id, driven::ability_is_attack(def));
                    }
                    d.ask(*ask, &mut bank, install, &body.set);
                    if let driven::Ask::Ability(ability_id) = ask {
                        pending.strike(*who, d.strike);
                        fx::note_blow_lands(*who, *ability_id, d.strike);
                        if driven::driver_log_enabled() {
                            let clip = d.ability_clip.as_deref().unwrap_or("no clip");
                            match d.strike {
                                Some(at) => {
                                    eprintln!(
                                        "strike: #{} {clip} lands its blow {at:.2} s in",
                                        who.0
                                    )
                                }
                                None => eprintln!(
                                    "strike: #{} {clip} lands no blow; reactions wait {:.2} s",
                                    who.0,
                                    driven::HIT_DELAY
                                ),
                            }
                        }
                    }
                    // A gun's shot draws a bolt, unless a script of the ability
                    // launches its shots or shows them in another way.
                    if let driven::Ask::Ability(ability_id) = ask
                        && let Some(shots) = unscripted_shots(&game.world, d, *ability_id)
                        && let Some(me) = id.and_then(|id| game.world.unit(id))
                    {
                        let line = ShotLine::of(&game, &walk, me, transform, struck, free);
                        let arrives = line.shoot(&body, *ability_id, &shots, &mut bolts);
                        // A shot's blow lands when its first bolt arrives,
                        // unless its clip marks a blow of its own.
                        if d.strike.is_none()
                            && let Some(arrives) = arrives
                        {
                            pending.strike(*who, Some(arrives));
                            if driven::driver_log_enabled() {
                                eprintln!(
                                    "strike: #{} fires {:.2} s in; the shot lands {arrives:.2} s in",
                                    who.0, shots[0].at
                                );
                            }
                        }
                    }
                }
            }
            // Script animations that no use took this frame: a later step
            // of a running script.
            d.play_script_actions(&mut bank, install, &body.set);
            // A hit that lands as a flurry replays the ability's swing for
            // each later blow.
            for hit in flurry_hits.iter().filter(|h| Some(h.who) == id) {
                d.start_flurry(hit, &mut bank, install, &body.set);
            }
            d.advance_flurry(time.delta_secs(), &mut bank, install, &body.set);
            let flurry_bolts = std::mem::take(&mut d.flurry_bolts);
            if !flurry_bolts.is_empty()
                && let Some(me) = id.and_then(|id| game.world.unit(id))
            {
                let line = ShotLine::of(&game, &walk, me, transform, struck, free);
                for (ability_id, shot) in flurry_bolts {
                    line.shoot(&body, ability_id, &[shot], &mut bolts);
                }
            }
            let alive = id
                .and_then(|id| game.world.unit(id))
                .is_some_and(|u| u.alive());
            if d.driver.dead() && alive {
                d.revive(&mut bank, install, &body.set);
                if let Some(id) = id {
                    ragdolls.remove(id);
                }
            }
            let motion = if player {
                swtor_physics::driver::Motion {
                    moving: game.movement != (0.0, 0.0),
                    running: legs.run,
                    grounded: walk.collision.is_empty() || walk.motion.grounded,
                    vertical_speed: if walk.collision.is_empty() {
                        0.0
                    } else {
                        walk.motion.velocity_y
                    },
                    turn_rate: if game.creating { 0.0 } else { game.turn_rate },
                }
            } else {
                swtor_physics::driver::Motion {
                    moving: npc_moving,
                    running: npc_moving && !npc_walking,
                    ..Default::default()
                }
            };
            // Steering facing, so releasing a strafe key never fires TurnLeft/TurnRight.
            // The character creator turns the character like a statue on a
            // stand, so no turning step plays there.
            let facing = (player && !game.creating).then_some(game.facing);
            // Feed live combat parameters into the driver for `.mph` blend-tree
            // evaluation and combat IK (head look-at, ranged aim-pitch, foot grounding).
            let target_unit = id
                .and_then(|i| game.world.unit(i))
                .and_then(|u| struck.or(u.target))
                .filter(|t| Some(*t) != id && free.is_none())
                .and_then(|t| game.world.unit(t));
            let target_pitch_deg = target_unit
                .map(|u| {
                    let delta = to_bevy(u.position) - my_pos;
                    let horiz = delta.xz().length().max(0.25);
                    delta.y.atan2(horiz).to_degrees()
                })
                .unwrap_or(0.0);
            let move_speed = if motion.moving {
                if motion.running { 1.0 } else { 0.5 }
            } else {
                0.0
            };
            // A gun aimed by hand follows the camera up and down. So does one
            // that fires without a target. An enemy near the crosshair whom
            // the player did not choose tilts the chest only while the player
            // attacks. `None` leaves the pitch to the target. In the Action combat
            // style the gun's own aim (see `GunAim`) replaces all of this while the
            // gun is up.
            let aim_pitch_deg = if !player || game.rig.mode != Mode::Action {
                None
            } else if game.world.unit(PLAYER).is_some_and(|u| u.aiming) {
                d.chest_pitch = game.rig.pitch.to_degrees();
                Some(d.chest_pitch)
            } else if chosen.is_some() {
                d.chest_pitch = target_pitch_deg;
                None
            } else {
                let want = if free.is_some() {
                    if driven::shoots(d.driver.weapon) {
                        game.rig.pitch.to_degrees()
                    } else {
                        0.0
                    }
                } else if d.activating || fx::caster_action_playing(PLAYER) {
                    target_pitch_deg
                } else {
                    0.0
                };
                d.chest_pitch += (want - d.chest_pitch) * (1.0 - (-dt / 0.08).exp());
                Some(d.chest_pitch)
            };
            d.driver
                .set_combat_params(swtor_physics::driver::CombatParameters {
                    move_speed,
                    strafe: if player { game.movement.0 } else { 0.0 },
                    target_bearing_deg: d.target_bearing.unwrap_or(0.0),
                    target_pitch_deg,
                    aim_pitch_deg,
                    has_target: target_unit.is_some(),
                    in_combat: matches!(d.driver.stance(), swtor_world::clipset::Stance::Combat(_)),
                    in_cover: d.driver.in_cover(),
                    stealthed: d.driver.stealthed(),
                    stunned: d.driver.stunned(),
                    impact_direction: d
                        .target_bearing
                        .map(driven::impact_direction)
                        .unwrap_or(180.0),
                    hit_flinch_weight: d.driver.combat_params().hit_flinch_weight,
                    ground_slope_pitch: 0.0,
                    ground_slope_roll: 0.0,
                    left_foot_offset_y: 0.0,
                    right_foot_offset_y: 0.0,
                });
            if let Some(u) = id.and_then(|i| game.world.unit(i)) {
                // The rules decide whether either pose shows.
                d.action.blocking = u.blocking;
                d.action.heavy_charging = u.heavy_charge_started_at.is_some();
                let seen = cover_anim::CoverSeen::of(u, game.world.now);
                d.follow_cover(seen, &mut bank, install, &body.set);
                // A raised guard and a heavy attack's wind-up both need the
                // weapon out.
                if (u.blocking && game.world.rules.block
                    || d.action.heavy_charging && game.world.rules.light_heavy)
                    && !matches!(d.driver.stance(), swtor_world::clipset::Stance::Combat(_))
                {
                    d.ask(driven::Ask::Fight, &mut bank, install, &body.set);
                }
            }
            set = d.step(dt, motion, facing, &mut bank, install, &body.set);
            // The player's gun points at the crosshair while it is up, and at
            // what it shoots while it fires. A roll, a bash and the drop into
            // cover keep their own pose.
            let gun_is_up = player
                && !game.creating
                && driven::shoots(d.driver.weapon)
                && matches!(d.driver.stance(), swtor_world::clipset::Stance::Combat(_))
                && !d.hiding()
                && !d.driver.dead()
                && !d.driver.stunned()
                && body.cutscene_anim.posture.is_none()
                && d.action.override_clip.as_ref().is_none_or(|ov| {
                    matches!(
                        ov.kind,
                        action_anim::ActionOverrideKind::HeavyRelease { .. }
                    )
                });
            if gun_is_up && let Some(me) = game.world.unit(PLAYER) {
                let started = asked.iter().rev().find_map(|(who, ask)| match ask {
                    driven::Ask::Ability(a) | driven::Ask::Use(a) if *who == PLAYER => Some(*a),
                    _ => None,
                });
                let shooting = player_shoots(&game, started);
                // A cast or a channel stays on the target it began with, even
                // when the player chooses another one.
                let cast_at = me
                    .caster
                    .activating
                    .and_then(|act| act.target)
                    .map(EntityId)
                    .filter(|t| *t != PLAYER);
                let line = ShotLine::of(&game, &walk, me, transform, struck.or(cast_at), free);
                let shot_at = (line.free.is_some()
                    || line
                        .target
                        .is_some_and(|t| t != PLAYER && game.world.unit(t).is_some()))
                .then_some(line.to);
                // The last bone of the chain is the one the arms hang from.
                let height = set
                    .compiled
                    .gun_pitch_chain
                    .last()
                    .and_then(|&(bone, _)| set.rest_joint_transforms.get(bone))
                    .map_or(1.4, |place| place.translation.y);
                let shoulder = my_pos + Vec3::Y * height * transform.scale.y;
                gun_goal = gun_aim.goal(&game, dt, shoulder, my_yaw, shooting, shot_at);
            }
            // When not in a cutscene and no explicit look-at target is active,
            // fall back to Driver's CombatIkPose for combat head tracking. The
            // player's head follows only a target they chose.
            if !in_cutscene
                && body.look_at_target.is_none()
                && target_unit.is_some_and(|u| {
                    (!player || chosen == Some(u.id))
                        && u.alive()
                        && head_follows(to_bevy(u.position) - my_pos, my_fwd)
                })
                && let Some(ik) = d.pose.as_ref().map(|p| p.ik)
            {
                combat_ik_angles = Some((ik.head_look_yaw, ik.head_look_pitch));
            }
            // Emit clip-event combat and landing sounds from full/upper layers.
            let notes = d.drain_layer_events(&mut bank, install, &body.set);
            if let Some(id) = id {
                fx::push_body_notes(id, &notes);
            }
            // A shot sounds once. The clip's own sound gives way to that of the
            // scripts of the ability whose animation plays.
            let epp_has_fire_sound = id
                .and_then(fx::caster_action)
                .or(d.ability_action.as_ref().map(|(id, _)| *id))
                .is_some_and(fx::ability_has_weapon_fire_sound);
            let is_lightsaber = matches!(
                d.driver.weapon,
                swtor_world::clipset::Weapon::Saber
                    | swtor_world::clipset::Weapon::DualSaber
                    | swtor_world::clipset::Weapon::Staff
            ) && (body
                .melee_sound_type
                .as_deref()
                .is_some_and(|s| s.contains("lightsaber"))
                || (body.melee_sound_type.is_none() && body.weapon_color.is_some()));
            for &ev_id in &notes {
                // Two pistols name the shots of each hand with their own notes.
                // Such notes in another gun's clip are no shots of their own.
                let hand_shot = d.driver.weapon == swtor_world::clipset::Weapon::DualPistol
                    && ev_id != fmt_swtor::aam::RIGHT_WEAPON_FIRE
                    && driven::is_fire_note(ev_id)
                    && !notes.contains(&fmt_swtor::aam::RIGHT_WEAPON_FIRE);
                let fires = hand_shot || ev_id == fmt_swtor::aam::RIGHT_WEAPON_FIRE;
                if fires && epp_has_fire_sound {
                    continue;
                }
                // The floor makes the sound once physics moves the body.
                if swtor_combat_data::combat_audio::is_bodyfall(ev_id)
                    && id.is_some_and(|id| ragdolls.falls_freely(id))
                {
                    continue;
                }
                let sound = if fires {
                    fmt_swtor::aam::RIGHT_WEAPON_FIRE
                } else {
                    ev_id
                };
                if let Some((w_ev, gain)) =
                    swtor_combat_data::combat_audio::clip_event_sound(sound, d.driver.weapon)
                {
                    let mut ev = driven::CombatSoundEvent::one_shot(w_ev, my_pos, gain);
                    if let Some(id) = id {
                        ev = ev.with_owner(id);
                    }
                    combat_sounds.0.push(ev);
                }
                if is_lightsaber && let Some(id) = id {
                    match ev_id {
                        fmt_swtor::aam::RIGHT_WEAPON_ON | fmt_swtor::aam::LEFT_WEAPON_ON => {
                            combat_sounds.0.push(driven::CombatSoundEvent::start_loop(
                                id,
                                driven::LoopKind::SaberHum,
                                swtor_combat_data::combat_audio::SABER_ACTIVE_LOOP,
                                my_pos,
                                0.35,
                            ));
                        }
                        fmt_swtor::aam::RIGHT_WEAPON_OFF | fmt_swtor::aam::LEFT_WEAPON_OFF => {
                            combat_sounds.0.push(driven::CombatSoundEvent::stop_loop(
                                id,
                                driven::LoopKind::SaberHum,
                            ));
                        }
                        _ => {}
                    }
                }
            }
            // Emit locomotion footsteps when moving on the ground without a
            // full-body override clip.
            if motion.moving
                && motion.grounded
                && !d.driver.dead()
                && d.pose.as_ref().is_none_or(|p| p.full.is_none())
            {
                let backing = target[Gait::WalkBack.index()] + target[Gait::RunBack.index()] > 0.5;
                let (role, fallback) = match (backing, motion.running) {
                    (false, true) => (swtor_world::clipset::Role::RunForward, "mv_run_forward"),
                    (false, false) => (swtor_world::clipset::Role::WalkForward, "mv_walk_forward"),
                    (true, true) => (swtor_world::clipset::Role::RunBack, "mv_run_back"),
                    (true, false) => (swtor_world::clipset::Role::WalkBack, "mv_walk_back"),
                };
                let clip_name = d.sets().clip(d.driver.stance(), role).unwrap_or(fallback);
                let facts = bank.facts(install, &body.set.folder, clip_name);
                let clip_len = facts.as_ref().map_or(0.8, |f| f.length.max(0.1));
                let cur_t = body.phase * clip_len;
                let prev_t = match &d.prev_loco_time {
                    Some((prev_name, t)) if prev_name == clip_name => *t,
                    _ => cur_t,
                };
                let mut fired_fs = false;
                if let Some(facts) = facts.as_ref() {
                    let has_fs = facts.events.iter().any(|(id, _)| {
                        matches!(
                            *id,
                            fmt_swtor::aam::FS_LEFT_TOE_RUN
                                | fmt_swtor::aam::FS_RIGHT_TOE_RUN
                                | fmt_swtor::aam::FS_LEFT_TOE_WALK
                                | fmt_swtor::aam::FS_RIGHT_TOE_WALK
                        )
                    });
                    if has_fs {
                        for ev_id in facts.events_between(prev_t, cur_t, true) {
                            let sound = match ev_id {
                                fmt_swtor::aam::FS_LEFT_TOE_RUN
                                | fmt_swtor::aam::FS_RIGHT_TOE_RUN => {
                                    Some((swtor_combat_data::combat_audio::FOOTSTEP_RUN, 0.25))
                                }
                                fmt_swtor::aam::FS_LEFT_TOE_WALK
                                | fmt_swtor::aam::FS_RIGHT_TOE_WALK => Some(if motion.running {
                                    (swtor_combat_data::combat_audio::FOOTSTEP_RUN, 0.25)
                                } else {
                                    (swtor_combat_data::combat_audio::FOOTSTEP_WALK, 0.16)
                                }),
                                fmt_swtor::aam::ARMOR_MOVEMENT_FOLEY => {
                                    Some((swtor_combat_data::combat_audio::ARMOR_FOLEY, 0.14))
                                }
                                _ => None,
                            };
                            if let Some((w_ev, gain)) = sound {
                                combat_sounds
                                    .0
                                    .push(driven::CombatSoundEvent::one_shot(w_ev, my_pos, gain));
                                fired_fs = true;
                            }
                        }
                    } else {
                        // Fallback phase-based footsteps at 25% and 75% of stride.
                        let p0 = prev_t / clip_len;
                        let p1 = cur_t / clip_len;
                        let crossed = |mark: f32| {
                            if p1 >= p0 {
                                p0 < mark && p1 >= mark
                            } else {
                                p0 < mark || p1 >= mark
                            }
                        };
                        if crossed(0.25) || crossed(0.75) {
                            let (ev, gain) = if motion.running {
                                (swtor_combat_data::combat_audio::FOOTSTEP_RUN, 0.25)
                            } else {
                                (swtor_combat_data::combat_audio::FOOTSTEP_WALK, 0.16)
                            };
                            combat_sounds
                                .0
                                .push(driven::CombatSoundEvent::one_shot(ev, my_pos, gain));
                            fired_fs = true;
                        }
                    }
                }
                let _ = fired_fs;
                d.record_loco_time(role, cur_t);
            } else {
                d.prev_loco_time = None;
            }
            // What each due reaction did, for the log.
            let done = std::mem::take(&mut d.driver.defences);
            if !done.is_empty() && driven::driver_log_enabled() {
                for (clip, played) in done {
                    let me = sim.map_or(0, |b| b.0.0);
                    if played {
                        eprintln!("reaction: #{me} plays {clip}");
                    } else {
                        eprintln!(
                            "reaction: #{me} is busy with its own ability and lets {clip} go"
                        );
                    }
                }
            }
            if player {
                locked.0 = d.pose.as_ref().is_some_and(|p| p.locked);
            }
        }
        if player && in_cutscene {
            *gun_aim = GunAim::default();
        } else if player {
            let forward = transform.rotation * Vec3::Z;
            gun_aim.step(dt, forward.x.atan2(forward.z), gun_goal);
        }
        let gun = gun_aim.pose().filter(|_| player);
        // A held posture (a seat, a taxi) is the whole pose: the movement
        // driver's stance would stand the body back up over it.
        let driving = driven.is_some()
            && install.is_some()
            && !in_cutscene
            && body.cutscene_anim.posture.is_none();
        stats.driver_us += t_body.elapsed().as_secs_f64() * 1e6;
        let length: f32 = GAITS
            .iter()
            .zip(&body.weights)
            .map(|(gait, weight)| weight * set.clip(*gait).0.length)
            .sum::<f32>()
            .max(0.001);
        let hitstopped = driven
            .as_deref()
            .is_some_and(|d| d.action.hitstop_remaining > 0.0);
        if !hitstopped {
            if player {
                body.phase = (body.phase + dt * legs.rate / length) % 1.0;
            } else if sim.is_some() || driven.is_some() || npc_loco.is_some() {
                // Combat units and driven NPCs blend between idle (~3 s) and run
                // (~0.7 s) clips; integrating phase incrementally avoids dividing
                // total elapsed `clock.phase` by a changing `length`.
                body.phase = (body.phase + dt / length) % 1.0;
            } else {
                let bucket_offset = (entity.index_u32() % 8) as f32 * 0.125;
                body.phase = ((clock.phase / length) + bucket_offset) % 1.0;
            }
        }
        if let Some(d) = driven.as_deref_mut() {
            d.record_movement(body.weights, body.phase);
        }
        // Step any active cutscene posture, outgoing crossfade, and gesture,
        // on the cutscene timeline's own clock.
        if scene_held {
            body.cutscene_anim.settle();
        } else {
            body.cutscene_anim.step(dt.min(CUTSCENE_MAX_STEP));
        }
        if skip_visual_pose {
            if !body.cloth.is_empty() {
                // Kept for the next cloth step. The solver resets the cloth
                // to the pose when more than 8 of its fixed steps build up,
                // so a long time off screen cannot make it jump.
                body.cloth_skipped_secs += time.delta_secs();
            }
            stats.far += 1;
            continue;
        }
        let weights = body.weights;
        let body = &mut *body;
        let has_look_at = step_head_look_at(body, dt, look_target_angles, combat_ik_angles);
        let needs_world = !body.cloth.is_empty();
        let driving_active = driving && driven.as_deref().is_some_and(|d| d.has_active_layers());
        // A face is one body's own, so its pose is too.
        let jolted = driven.as_deref().is_some_and(|d| {
            d.jolts.active(time.elapsed_secs())
                && d.pose.as_ref().is_none_or(|p| p.ragdoll.is_none())
        });
        let use_body_scratch = body.cutscene_anim.is_active()
            || has_look_at
            || driving_active
            || has_face
            || jolted
            || gun.is_some();
        if use_body_scratch {
            if driving_active && let (Some(d), Some(install)) = (driven.as_deref(), install) {
                d.prewarm_clips(&mut bank, install, &set);
            }
            own_jobs.insert(
                entity,
                OwnPoseJob {
                    set: set.clone(),
                    driving_active,
                    has_look_at,
                    needs_world,
                    jolted,
                    gun,
                },
            );
            write_jobs.push(WritePoseJob {
                entity,
                first_pose,
                needs_world,
                source: PoseSource::Own(set),
            });
            stats.own += 1;
        } else {
            body.cutscene_anim.last_pose = None;
            let phase_quant = (body.phase * 60.0).round() as u32;
            let key = (
                std::sync::Arc::as_ptr(&set) as usize,
                weights.map(f32::to_bits),
                phase_quant,
                body.aim.to_bits(),
            );
            let at = match shared_jobs.iter().position(|j| j.key == key) {
                Some(at) => {
                    stats.reused += 1;
                    if needs_world {
                        shared_jobs[at].needs_world = true;
                    }
                    at
                }
                None => {
                    stats.shared += 1;
                    shared_jobs.push(SharedPoseJob {
                        key,
                        set,
                        weights,
                        phase: body.phase,
                        aim: body.aim,
                        needs_world,
                    });
                    shared_jobs.len() - 1
                }
            };
            write_jobs.push(WritePoseJob {
                entity,
                first_pose,
                needs_world,
                source: PoseSource::Shared(at),
            });
        }
    }

    // Pass 2: parallel clip evaluation and local-to-world pose finishing with
    // read-only ClipBank and per-body / thread-local PoseScratch buffers.
    let t_pose = std::time::Instant::now();
    if !own_jobs.is_empty() {
        let bank_ref = &*bank;
        let own_jobs_ref = &*own_jobs;
        let eased = viewer::tune::Animation::current().gesture_ease > 0.5;
        static POSE_LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let pose_log =
            *POSE_LOG.get_or_init(|| std::env::var("OPENHERO_POSE_LOG").is_ok_and(|v| v == "1"));
        let clock_secs = time.elapsed_secs();
        bodies.par_iter_mut().for_each(
            |(
                entity,
                mut body,
                _sim,
                _vis,
                _transform,
                _global,
                mut driven,
                _npc_loco,
                mut face,
                _wrinkled,
            )| {
                let Some(job) = own_jobs_ref.get(&entity) else {
                    return;
                };
                let body = &mut *body;
                let set = &job.set;
                let weights = body.weights;
                let face_keys = face.as_deref_mut().and_then(|face| {
                    face.pose();
                    let (keys, weight) = face.face();
                    (weight > 0.0).then_some((keys, weight))
                });
                pose_blended_local_into(set, &weights, body.phase, &mut body.scratch);
                let ease = |w: f32| {
                    let w = w.clamp(0.0, 1.0);
                    if eased {
                        viewer::blend::smoothstep(w)
                    } else {
                        w
                    }
                };
                let layer =
                    |scratch: &mut viewer::model::PoseScratch, g: &ActiveGesture, w: f32| {
                        let t = g.time.min(g.clip.length.max(0.0));
                        viewer::model::sample_local_into(
                            &set.compiled,
                            &g.clip,
                            &g.bone_map,
                            t,
                            &mut scratch.layer_local,
                        );
                        if viewer::blend::is_additive(&g.clip) {
                            viewer::blend::add_local(
                                &mut scratch.local,
                                &scratch.layer_local,
                                &g.bone_map,
                                w,
                            );
                        } else {
                            viewer::blend::blend_local_masked(
                                &mut scratch.local,
                                &scratch.layer_local,
                                w,
                                None,
                            );
                        }
                    };
                if let Some(posture) = &body.cutscene_anim.posture {
                    layer(&mut body.scratch, posture, ease(posture.weight));
                }
                let additive = |g: &Option<ActiveGesture>| {
                    g.as_ref()
                        .is_some_and(|g| viewer::blend::is_additive(&g.clip))
                };
                match (&body.cutscene_anim.outgoing, &body.cutscene_anim.gesture) {
                    (out, inc) if additive(out) || additive(inc) => {
                        for g in [out, inc].into_iter().flatten() {
                            layer(&mut body.scratch, g, ease(g.weight));
                        }
                    }
                    (Some(out), Some(inc)) => {
                        let w_out = out.weight.clamp(0.0, 1.0);
                        let w_in = inc.weight.clamp(0.0, 1.0);
                        let total = w_out + w_in;
                        if total > 1e-4 {
                            viewer::model::sample_local_into(
                                &set.compiled,
                                &out.clip,
                                &out.bone_map,
                                out.time.min(out.clip.length.max(0.0)),
                                &mut body.scratch.layer_local,
                            );
                            viewer::model::sample_local_into(
                                &set.compiled,
                                &inc.clip,
                                &inc.bone_map,
                                inc.time.min(inc.clip.length.max(0.0)),
                                &mut body.scratch.crossfade_local,
                            );
                            viewer::blend::blend_local_masked(
                                &mut body.scratch.layer_local,
                                &body.scratch.crossfade_local,
                                ease(w_in / total),
                                None,
                            );
                            viewer::blend::blend_local_masked(
                                &mut body.scratch.local,
                                &body.scratch.layer_local,
                                ease(total.min(1.0)),
                                None,
                            );
                        }
                    }
                    (Some(out), None) => {
                        viewer::model::sample_local_into(
                            &set.compiled,
                            &out.clip,
                            &out.bone_map,
                            out.time.min(out.clip.length.max(0.0)),
                            &mut body.scratch.layer_local,
                        );
                        viewer::blend::blend_local_masked(
                            &mut body.scratch.local,
                            &body.scratch.layer_local,
                            ease(out.weight),
                            None,
                        );
                    }
                    (None, Some(inc)) => {
                        viewer::model::sample_local_into(
                            &set.compiled,
                            &inc.clip,
                            &inc.bone_map,
                            inc.time.min(inc.clip.length.max(0.0)),
                            &mut body.scratch.layer_local,
                        );
                        viewer::blend::blend_local_masked(
                            &mut body.scratch.local,
                            &body.scratch.layer_local,
                            ease(inc.weight),
                            None,
                        );
                    }
                    (None, None) => {}
                }
                for c in &body.cutscene_anim.controls {
                    viewer::model::sample_local_into(
                        &set.compiled,
                        &c.clip,
                        &c.bone_map,
                        c.clip.length.max(0.0),
                        &mut body.scratch.layer_local,
                    );
                    if viewer::blend::is_additive(&c.clip) {
                        viewer::blend::add_local(
                            &mut body.scratch.local,
                            &body.scratch.layer_local,
                            &c.bone_map,
                            c.weight,
                        );
                    } else {
                        viewer::blend::blend_local_masked(
                            &mut body.scratch.local,
                            &body.scratch.layer_local,
                            c.weight,
                            None,
                        );
                    }
                }
                if job.driving_active
                    && let Some(d) = driven.as_deref_mut()
                {
                    d.apply_cached(&mut body.scratch.local, bank_ref, set);
                }
                let before = if pose_log {
                    body.cutscene_anim.last_pose.clone()
                } else {
                    None
                };
                body.cutscene_anim.finish_pose(&mut body.scratch.local);
                if let (Some(last), Some(now)) = (&before, &body.cutscene_anim.last_pose)
                    && last.len() == now.len()
                {
                    let most = last
                        .iter()
                        .zip(now.iter())
                        .map(|(a, b)| a.rotation.angle_between(b.rotation).to_degrees())
                        .fold(0.0f32, f32::max);
                    let (at, len) = body
                        .cutscene_anim
                        .gesture
                        .as_ref()
                        .map_or((-1.0, 0.0), |g| (g.time, g.clip.length));
                    eprintln!(
                        "pose: {} {:.2} {:.3} {:.3} {:.2} {:.2}",
                        body.spawner.as_deref().unwrap_or("-"),
                        most,
                        clock_phase,
                        at,
                        len,
                        body.cutscene_anim.turn.to_degrees()
                    );
                }
                // A gun that is aimed turns the head along with the chest. The
                // head's own turn and the body's other aim give way to it.
                let rest = 1.0 - job.gun.map_or(0.0, |gun| gun.weight);
                let look = job
                    .has_look_at
                    .then_some((body.look_at_yaw * rest, body.look_at_pitch * rest));
                finish_local_pose_into(
                    &set.compiled,
                    &set.skeleton,
                    &mut body.scratch,
                    body.aim * rest,
                    look,
                    face_keys,
                    job.needs_world,
                );
                if let Some(d) = driven.as_deref()
                    && let Some(pose) = d.pose.as_ref()
                    && pose.ragdoll.is_none()
                {
                    let mut ik_changed = false;
                    let aim_pitch = pose.ik.aim_pitch * rest;
                    if aim_pitch.abs() > 1e-4 {
                        aim_pitch_transforms_compiled(
                            &set.compiled,
                            &mut body.scratch.places,
                            aim_pitch,
                        );
                        ik_changed = true;
                    }
                    if pose.ik.left_foot_y.abs() > 1e-4
                        || pose.ik.right_foot_y.abs() > 1e-4
                        || pose.ik.foot_slope_pitch.abs() > 1e-4
                        || pose.ik.foot_slope_roll.abs() > 1e-4
                    {
                        foot_ik_transforms_compiled(
                            &set.compiled,
                            &mut body.scratch.places,
                            pose.ik.left_foot_y,
                            pose.ik.right_foot_y,
                            pose.ik.foot_slope_pitch,
                            pose.ik.foot_slope_roll,
                        );
                        ik_changed = true;
                    }
                    if face_keys.is_none() && pose.facial.intensity > 1e-3 {
                        combat_facial_transforms_compiled(
                            &set.compiled,
                            &mut body.scratch.places,
                            pose.facial,
                        );
                        ik_changed = true;
                    }
                    if ik_changed && job.needs_world {
                        viewer::blend::world_from_transforms_into(
                            &body.scratch.places,
                            &mut body.scratch.world,
                        );
                    }
                }
                if let Some(gun) = job.gun {
                    gun_aim_transforms_compiled(&set.compiled, &mut body.scratch.places, gun);
                    if job.needs_world {
                        viewer::blend::world_from_transforms_into(
                            &body.scratch.places,
                            &mut body.scratch.world,
                        );
                    }
                }
                if job.jolted
                    && let Some(d) = driven.as_deref_mut()
                {
                    d.jolts
                        .apply(&set.compiled, &mut body.scratch.places, clock_secs);
                    if job.needs_world {
                        viewer::blend::world_from_transforms_into(
                            &body.scratch.places,
                            &mut body.scratch.world,
                        );
                    }
                }
            },
        );
    }

    for _ in shared_jobs.iter() {
        posed.push(posed_pool.pop().unwrap_or_default());
    }
    if let ([job], [out]) = (shared_jobs.as_slice(), posed.as_mut_slice()) {
        pose_shared(job, &mut shared_scratch, out);
    } else if shared_jobs.len() > 1 {
        bevy::tasks::ComputeTaskPool::get().scope(|s| {
            for (job, out) in shared_jobs.iter().zip(posed.iter_mut()) {
                s.spawn(async move {
                    thread_local! {
                        static TLS_SCRATCH: std::cell::RefCell<viewer::model::PoseScratch> =
                            std::cell::RefCell::new(viewer::model::PoseScratch::default());
                    }
                    TLS_SCRATCH.with(|cell| pose_shared(job, &mut cell.borrow_mut(), out));
                });
            }
        });
    }
    stats.pose_us += t_pose.elapsed().as_secs_f64() * 1e6;

    // Pass 3: ragdoll physics, cutscene root turn/offset, joint writes, AABB, and cloth.
    for wjob in write_jobs.drain(..) {
        let Ok((
            _entity,
            mut body,
            sim,
            _visibility,
            transform,
            _global,
            driven,
            _npc_loco,
            _face,
            wrinkled,
        )) = bodies.get_mut(wjob.entity)
        else {
            continue;
        };
        let body = &mut *body;
        if let Some(mut head) = wrinkled {
            let amounts = match &wjob.source {
                PoseSource::Own(set) => {
                    viewer::model::wrinkle_amounts(&set.compiled, &body.scratch.local)
                }
                PoseSource::Shared(at) => posed[*at].wrinkles,
            };
            if head.takes(amounts) {
                for piece in &head.pieces {
                    if let Ok(mut wrinkles) = wrinkles.get_mut(*piece) {
                        wrinkles.set(amounts);
                    }
                }
            }
        }
        let first_pose = wjob.first_pose;
        let needs_world = wjob.needs_world;
        let (places_ref, world_ref): (&[Transform], &[fmt_swtor::gr2::Mat4]) = match wjob.source {
            PoseSource::Own(ref set) => {
                // Active defeat ragdoll physics: spawn on death and drive joint
                // transforms from physics::ragdoll::World while dead.
                if let (Some(id), Some(d)) = (sim.map(|b| b.0), driven.as_deref()) {
                    if let Some(rag_pose) = d.pose.as_ref().and_then(|p| p.ragdoll) {
                        if !ragdolls.is_active(id) && ragdolls.falls.contains_key(&id) {
                            let humanoid = !d.sets().creature;
                            ragdolls.spawn_for_defeat(
                                id,
                                &set.folder,
                                &set.compiled,
                                &set.skeleton,
                                humanoid,
                                *transform,
                                &body.scratch.places,
                                Vec3::ZERO,
                                Vec3::from_array(rag_pose.impulse),
                            );
                        }
                        if ragdolls.drive_and_apply(
                            id,
                            time.elapsed_secs_f64(),
                            rag_pose.muscles,
                            *transform,
                            &mut body.scratch.places,
                        ) && needs_world
                        {
                            viewer::blend::world_from_transforms_into(
                                &body.scratch.places,
                                &mut body.scratch.world,
                            );
                        }
                    } else if ragdolls.is_active(id) {
                        ragdolls.remove(id);
                    }
                }
                let turn = body.cutscene_anim.turn;
                let offset = body.cutscene_anim.offset;
                if turn.abs() > 1e-4 || offset.length_squared() > 1e-8 {
                    let spin = Quat::from_rotation_y(turn);
                    let shift = Vec3::new(offset.x, 0.0, offset.y);
                    for place in body.scratch.places.iter_mut() {
                        place.translation = spin * place.translation + shift;
                        place.rotation = spin * place.rotation;
                    }
                    if needs_world {
                        viewer::blend::world_from_transforms_into(
                            &body.scratch.places,
                            &mut body.scratch.world,
                        );
                    }
                }
                (&body.scratch.places, &body.scratch.world)
            }
            PoseSource::Shared(at) => (&posed[at].places, &posed[at].world),
        };
        let t_write = std::time::Instant::now();
        let mut min_p = Vec3::splat(f32::INFINITY);
        let mut max_p = Vec3::splat(f32::NEG_INFINITY);
        for &(idx, joint) in &body.active_joints {
            if let Some(place) = places_ref.get(idx) {
                min_p = min_p.min(place.translation);
                max_p = max_p.max(place.translation);
                if let Ok(mut transform) = transforms.get_mut(joint)
                    && !transform_approx_eq(&transform, place)
                {
                    *transform = *place;
                }
            }
        }
        if min_p.is_finite() && max_p.is_finite() {
            let pad = Vec3::splat(0.45);
            let next_aabb = bevy::camera::primitives::Aabb::from_min_max(min_p - pad, max_p + pad);
            let aabb_changed = first_pose
                || body.last_aabb.is_none_or(|prev| {
                    (Vec3::from(prev.center) - Vec3::from(next_aabb.center)).length_squared()
                        > 0.05 * 0.05
                        || (Vec3::from(prev.half_extents) - Vec3::from(next_aabb.half_extents))
                            .length_squared()
                            > 0.05 * 0.05
                });
            if aabb_changed {
                body.last_aabb = Some(next_aabb);
                for &piece in &body.pieces {
                    if let Ok((_, _, _, Some(mut aabb))) = piece_info.get_mut(piece) {
                        *aabb = next_aabb;
                    } else {
                        commands.entity(piece).try_insert(next_aabb);
                    }
                }
            }
        }
        stats.joints += body.active_joints.len();
        stats.write_us += t_write.elapsed().as_secs_f64() * 1e6;
        if !body.cloth.is_empty() {
            let is_player = sim.is_some_and(|b| b.0 == PLAYER);
            let cloth_physics = !body.snap_cloth_only
                && game.menu.gameplay.cloth_physics
                && !cutscene.cloth_off
                && (is_player || npc_cloth_on)
                && (!in_conv_global || conv_cloth_on);
            let dt = time.delta_secs() + std::mem::take(&mut body.cloth_skipped_secs);
            let world_rot = swtor_physics::cloth::Quat::from_xyzw(
                transform.rotation.x,
                transform.rotation.y,
                transform.rotation.z,
                transform.rotation.w,
            );
            let world_pos = swtor_physics::cloth::Vec3::new(
                transform.translation.x,
                transform.translation.y,
                transform.translation.z,
            );
            let cam_dist = cam_pos.map(|p| transform.translation.distance(p));
            let cloth = std::mem::take(&mut body.cloth);
            let matrices = vec![Vec::new(); cloth.len()];
            cloth_jobs.push(ClothStepJob {
                entity: wjob.entity,
                cloth,
                world_mats: world_ref.to_vec(),
                world_rot,
                world_pos,
                dt,
                cam_dist,
                cloth_physics,
                is_player,
                min_lod: swtor_physics::cloth::ClothLod::Lod0,
                matrices,
            });
        }
    }
    if !cloth_jobs.is_empty() {
        let t_cloth = std::time::Instant::now();
        let entries: Vec<(bool, bool, Option<f32>)> = cloth_jobs
            .iter()
            .map(|j| (j.is_player, j.cloth_physics, j.cam_dist))
            .collect();
        let min_lods = compute_adaptive_cloth_min_lods(&entries);
        for (job, min_lod) in cloth_jobs.iter_mut().zip(min_lods) {
            job.min_lod = min_lod;
        }
        if cloth_jobs.len() == 1 {
            step_cloth_job(&mut cloth_jobs[0]);
        } else {
            bevy::tasks::ComputeTaskPool::get().scope(|s| {
                for job in cloth_jobs.iter_mut() {
                    s.spawn(async move {
                        step_cloth_job(job);
                    });
                }
            });
        }
        for job in cloth_jobs.drain(..) {
            for (run, mats) in job.cloth.iter().zip(&job.matrices) {
                for (joint, place) in run.joints.iter().zip(mats) {
                    let next = viewer::model::cloth_joint_transform(place);
                    if let Ok(mut transform) = transforms.get_mut(*joint)
                        && !transform_approx_eq(&transform, &next)
                    {
                        *transform = next;
                    }
                }
                stats.cloth += 1;
            }
            if let Ok((_, mut body, ..)) = bodies.get_mut(job.entity) {
                body.cloth = job.cloth;
            }
        }
        stats.cloth_us += t_cloth.elapsed().as_secs_f64() * 1e6;
    }
    if stats_on {
        stats.frames += 1;
        stats.all_us += t_all.elapsed().as_secs_f64() * 1e6;
        if stats.frames >= 120 {
            let n = stats.frames as f64;
            let c = |v: usize| v as f64 / n;
            eprintln!(
                "anim: {:.2} ms (driver {:.2}, pose {:.2}, joints {:.2}, cloth {:.2}) | bodies {:.0} hidden {:.0} far {:.0} own {:.1} shared {:.1} reused {:.1} joints {:.0} cloth runs {:.1}",
                stats.all_us / n / 1000.0,
                stats.driver_us / n / 1000.0,
                stats.pose_us / n / 1000.0,
                stats.write_us / n / 1000.0,
                stats.cloth_us / n / 1000.0,
                c(stats.bodies),
                c(stats.hidden),
                c(stats.far),
                c(stats.own),
                c(stats.shared),
                c(stats.reused),
                c(stats.joints),
                c(stats.cloth)
            );
            *stats = AnimStats::default();
        }
    } else {
        *stats = AnimStats::default();
    }
}

/// Per-frame counts and timings for `OPENHERO_ANIM_STATS=1`.
#[derive(Default)]
pub struct AnimStats {
    frames: u32,
    bodies: usize,
    hidden: usize,
    far: usize,
    own: usize,
    shared: usize,
    reused: usize,
    joints: usize,
    cloth: usize,
    all_us: f64,
    driver_us: f64,
    pose_us: f64,
    write_us: f64,
    cloth_us: f64,
}

/// A stand-in body posed by [`animate_bodies`]. The root carries the body's
/// world transform; one child block per skeleton bone carries the pose.
#[derive(Component)]
pub struct AnimatedBody {
    pub set: std::sync::Arc<AnimationSet>,
    /// One entry a skeleton joint, `None` for a joint that gets no block
    /// (see [`shows_a_block`]).
    pub bones: Vec<Option<Entity>>,
    /// The idle and walk weights, in that order.
    pub weights: [f32; 2],
    /// Progress through the blended cycle, 0 to 1.
    pub phase: f32,
}

/// `OPENHERO_CLIP` (or `OPENHERO_IDLE_CLIP` / `OPENHERO_WALK_CLIP`): loads
/// real clips on the game's skeleton and makes the shared animated-body
/// setup used by the player, area NPCs and the demo mannequin.
/// The clips a run plays and the skeleton they play on, read from the
/// install: the slow, ECS-free half of [`load_animations`] (resolving
/// `find:` names reads the install's animation lists), so it can run on a
/// worker while the loading screen is up.
#[derive(Clone)]
pub struct PreparedClips {
    pub idle_spec: String,
    pub walk_spec: String,
    pub skeleton: fmt_swtor::gr2::Model,
    pub idle: fmt_swtor::jba::Jba,
    pub walk: fmt_swtor::jba::Jba,
    pub resolved_ms: f64,
}

/// [`prepare_clips`]' answer, handed to [`load_animations`].
#[derive(Resource)]
pub struct PreparedAnimations(pub Option<(Result<PreparedClips, String>, Vec<String>)>);

/// [`PreparedClips`] and the lines to log; `None` when the run names no clip.
pub fn prepare_clips() -> Option<(Result<PreparedClips, String>, Vec<String>)> {
    let mut log = Vec::new();
    let env = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
    let fallback = env("OPENHERO_CLIP");
    let walk_spec = env("OPENHERO_WALK_CLIP");
    let idle_spec = env("OPENHERO_IDLE_CLIP")
        .or_else(|| fallback.clone())
        .or_else(|| walk_spec.clone())?;
    let walk_spec = walk_spec.unwrap_or_else(|| idle_spec.clone());
    let started = std::time::Instant::now();
    let (idle_spec, walk_spec) = resolve_clips_logged(&mut log, &idle_spec, &walk_spec);
    let resolved_ms = started.elapsed().as_secs_f64() * 1000.0;
    let skel_spec =
        std::env::var("OPENHERO_SKELETON").unwrap_or_else(|_| MANNEQUIN_SKELETON.to_string());
    let skeleton = match load_model(&skel_spec) {
        Ok(s) => s,
        Err(e) => return Some((Err(format!("animation skeleton {skel_spec}: {e}")), log)),
    };
    let names: Vec<&str> = skeleton.skeleton.iter().map(|b| b.name.as_str()).collect();
    let load_clip = |spec: &str| {
        let bytes = swtor_world::clips::readable_clip(
            read_install(spec)?,
            spec,
            swtor_world::clips::clips_32bit_folder().as_deref(),
        )?;
        let mut clip = fmt_swtor::jba::read(&bytes).map_err(|e| e.to_string())?;
        // A 64-bit clip stores no bone names. Its folder's network does, so
        // that is preferred; the skeleton's own order is the last resort.
        // Which names a clip got is printed, because the skeleton's order
        // is wrong for the 64-bit clips and scatters every joint.
        let stored = clip.bones.iter().all(|bone| bone.name.is_some());
        match swtor_world::clips::network_names_for_spec(spec) {
            Some(network) if !stored => {
                let network: Vec<&str> = network.iter().map(String::as_str).collect();
                clip.name_bones(&network);
                println!("clips: {spec}: bone names from its folder's network");
            }
            _ if stored => println!("clips: {spec}: bone names stored in the clip"),
            _ => {
                clip.name_bones(&names);
                println!(
                    "clips: {spec}: no network names its bones, so the skeleton's order is used \
                     and the pose may be wrong"
                );
            }
        }
        let bones = viewer::model::match_bones(&skeleton, &clip);
        let fit = swtor_world::retarget::fit_to(&mut clip, &skeleton, &bones);
        if !fit.fits() {
            println!(
                "clips: {spec}: {} of {} bones were off this skeleton's lengths (ratio {:.2}), \
                 so the clip keeps its turns and takes the skeleton's lengths",
                fit.off, fit.driven, fit.length_ratio
            );
        }
        Ok::<_, String>(clip)
    };
    let idle = match load_clip(&idle_spec) {
        Ok(c) => c,
        Err(e) => return Some((Err(format!("animation idle {idle_spec}: {e}")), log)),
    };
    let walk = if walk_spec == idle_spec {
        idle.clone()
    } else {
        match load_clip(&walk_spec) {
            Ok(c) => c,
            Err(e) => return Some((Err(format!("animation walk {walk_spec}: {e}")), log)),
        }
    };
    Some((
        Ok(PreparedClips {
            idle_spec,
            walk_spec,
            skeleton,
            idle,
            walk,
            resolved_ms,
        }),
        log,
    ))
}

pub fn load_animations(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    prepared: Option<Res<PreparedAnimations>>,
) {
    let started = std::time::Instant::now();
    // Kept, not taken: a later area of the same run plays the same clips.
    let answer = prepared.and_then(|p| p.0.clone()).or_else(prepare_clips);
    let Some((answer, log)) = answer else { return };
    game.log.extend(log);
    let PreparedClips {
        idle_spec,
        walk_spec,
        skeleton,
        idle,
        walk,
        resolved_ms,
    } = match answer {
        Ok(p) => p,
        Err(e) => return game.log.push(e),
    };
    let clips_ms = started.elapsed().as_secs_f64() * 1000.0;
    let skeleton = std::sync::Arc::new(skeleton);
    let idle = std::sync::Arc::new(idle);
    let walk = std::sync::Arc::new(walk);
    let idle_bone = viewer::model::match_bones(&skeleton, &idle);
    let walk_bone = viewer::model::match_bones(&skeleton, &walk);
    game.log.push(format!(
        "animation: idle {idle_spec} ({:.1} s), walk {walk_spec} ({:.1} s), {} of {} bones keyed",
        idle.length,
        walk.length,
        idle_bone.iter().flatten().count(),
        skeleton.skeleton.len()
    ));
    let compiled = std::sync::Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
    let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
        &skeleton, &idle, &idle_bone, 0.0,
    ));
    let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
    let set = std::sync::Arc::new(AnimationSet {
        folder: String::new(),
        rig: String::new(),
        anim_path: None,
        actions: None,
        skeleton,
        compiled,
        idle,
        // One clip named for the environment stands in for every gait,
        // since the environment names only an idle and a walk.
        walk: walk.clone(),
        run: walk.clone(),
        walk_back: walk.clone(),
        run_back: walk,
        idle_bone,
        walk_bone: walk_bone.clone(),
        run_bone: walk_bone.clone(),
        walk_back_bone: walk_bone.clone(),
        run_back_bone: walk_bone,
        rest_joint_transforms,
        base_inverse_binds,
    });
    commands.insert_resource((*set).clone());

    // A look, when one is named, is the body the clips play on: a real body
    // skinned to the skeleton, instead of a block at each joint. Without one
    // there is no body mesh to draw, and the blocks are what shows the clip.
    let before_look = std::time::Instant::now();
    let stand_in = spawn_dressed_standin(
        &mut commands,
        &mut game,
        &mut meshes,
        &mut materials,
        &mut images,
        &set,
    );
    eprintln!(
        "perf: load_animations: prepared in {resolved_ms:.0} ms (maybe on a worker), here {clips_ms:.0} ms, stand-in {:.0} ms",
        before_look.elapsed().as_secs_f64() * 1000.0
    );
    if stand_in.is_none() {
        let root = commands
            .spawn((
                Transform::from_translation(to_bevy([-250, 250, 0])),
                Visibility::Inherited,
            ))
            .id();
        let paint = materials.add(Color::srgb(0.85, 0.55, 0.2));
        attach_animated_body(&mut commands, &mut meshes, set.clone(), root, paint, None);
    }
}

/// The clips a run plays: a `find:` value is resolved through the install's
/// own names, so the demo's preset can name an animation (`mv_walk_fwd`)
/// rather than a hash. A value nothing answers is left as it is, so the clip
/// loader's own line still names it, after this says what to do about it.
pub fn resolve_clips(game: &mut Game, idle: &str, walk: &str) -> (String, String) {
    use swtor_world::clips;
    let values = [idle, walk];
    if !values.iter().any(|value| clips::searches(value)) {
        return (idle.to_string(), walk.to_string());
    }
    let say = |game: &mut Game, line: String| {
        game.log.push(line.clone());
        println!("{line}");
    };
    // A dictionary file wins when one is named or found. Without one, the
    // install's own animation lists name its clips.
    let dictionary = clips::dictionary(std::env::var("OPENHERO_NAMES").ok().as_deref());
    let (names, source) = match &dictionary {
        Some(path) => (clips::Names::open(path), path.display().to_string()),
        None => (
            clips::Names::from_game(),
            "the install's own animation lists".to_string(),
        ),
    };
    let names = match names {
        Ok(names) => names,
        Err(error) => {
            for value in values.iter().filter(|value| clips::searches(value)) {
                say(game, format!("clips: {value}: {error}; {}", clips::HINT));
            }
            return (idle.to_string(), walk.to_string());
        }
    };
    say(game, format!("clips: names from {source}"));
    let mut resolved = [idle.to_string(), walk.to_string()];
    for (i, answer) in clips::resolve(&values, |query| names.find(query))
        .into_iter()
        .enumerate()
    {
        match answer {
            Ok(path) => {
                if clips::searches(values[i]) {
                    say(game, format!("clips: {} -> {path}", values[i]));
                }
                resolved[i] = path;
            }
            Err(error) => say(game, format!("clips: {}: {error}", values[i])),
        }
    }
    let [idle, walk] = resolved;
    (idle, walk)
}

/// [`resolve_clips`] with its lines kept in `log`.
pub fn resolve_clips_logged(log: &mut Vec<String>, idle: &str, walk: &str) -> (String, String) {
    use swtor_world::clips;
    let values = [idle, walk];
    if !values.iter().any(|value| clips::searches(value)) {
        return (idle.to_string(), walk.to_string());
    }
    let say = |log: &mut Vec<String>, line: String| {
        log.push(line.clone());
        println!("{line}");
    };
    // Fast path: check direct `/resources/anim/humanoid/<query>.jba` paths
    // before falling back to scanning the entire archive for animation lists.
    let mut resolved = [idle.to_string(), walk.to_string()];
    let mut unresolved = [clips::searches(idle), clips::searches(walk)];
    if let Some(install) = tor_vfs::Install::find().and_then(|r| tor_vfs::Install::open(&r).ok()) {
        for (i, value) in values.iter().enumerate() {
            if !unresolved[i] {
                continue;
            }
            for query in clips::queries(value) {
                let candidates = if query.starts_with('/') {
                    vec![format!("{query}.jba"), query.to_string()]
                } else {
                    vec![
                        format!("/resources/anim/humanoid/{query}.jba"),
                        format!("/resources/anim/humanoid/{query}"),
                        format!("/resources/anim/{query}.jba"),
                        format!("/resources/anim/{query}"),
                    ]
                };
                if let Some(path) = candidates.into_iter().find(|p| install.locate(p).is_some()) {
                    say(log, format!("clips: {value} -> {path}"));
                    resolved[i] = path;
                    unresolved[i] = false;
                    break;
                }
            }
        }
    }
    if !unresolved.iter().any(|&u| u) {
        let [idle, walk] = resolved;
        return (idle, walk);
    }
    // A dictionary file wins when one is named or found. Without one, the
    // install's own animation lists name its clips.
    let dictionary = clips::dictionary(std::env::var("OPENHERO_NAMES").ok().as_deref());
    let (names, source) = match &dictionary {
        Some(path) => (clips::Names::open(path), path.display().to_string()),
        None => (
            clips::Names::from_game(),
            "the install's own animation lists".to_string(),
        ),
    };
    let names = match names {
        Ok(names) => names,
        Err(error) => {
            for (i, value) in values.iter().enumerate() {
                if unresolved[i] {
                    say(log, format!("clips: {value}: {error}; {}", clips::HINT));
                }
            }
            let [idle, walk] = resolved;
            return (idle, walk);
        }
    };
    say(log, format!("clips: names from {source}"));
    for (i, answer) in clips::resolve(&values, |query| names.find(query))
        .into_iter()
        .enumerate()
    {
        if !unresolved[i] {
            continue;
        }
        match answer {
            Ok(path) => {
                if clips::searches(values[i]) {
                    say(log, format!("clips: {} -> {path}", values[i]));
                }
                resolved[i] = path;
            }
            Err(error) => say(log, format!("clips: {}: {error}", values[i])),
        }
    }
    let [idle, walk] = resolved;
    (idle, walk)
}

/// `OPENHERO_APPEARANCE=<npc.…|npp.…>`: a stand-in beside the mannequin
/// wearing that record's whole look — body, head, hair and armour, each slot
/// assembled through its own index — resolved from the install. It is the
/// same shared appearance record an area NPC uses, so a humanoid whose area
/// is not loaded can still be looked at, and `tor outfit <name>` prints the
/// same parts without a window.
///
/// `OPENHERO_LOOK=<file>` lays a saved look over that record, which is how
/// the look tool's draft is watched as it is edited ([`watch_look_preview`]).
pub fn spawn_dressed_standin(
    commands: &mut Commands,
    game: &mut Game,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    set: &std::sync::Arc<AnimationSet>,
) -> Option<Entity> {
    let Ok(name) = viewer::run_env::var("OPENHERO_APPEARANCE") else {
        return None;
    };
    let name = name.trim().to_string();
    if name.is_empty() {
        return None;
    }
    dressed_standin(commands, game, meshes, materials, images, set, &name, None)
}

/// One stand-in: the look `name` resolves to, with `look` worn over it when
/// one is given, drawn in its rest pose beside the mannequin. Answers the
/// root that was spawned, so a watcher can take it away and draw it again.
#[allow(clippy::too_many_arguments)]
pub fn dressed_standin(
    commands: &mut Commands,
    game: &mut Game,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    set: &std::sync::Arc<AnimationSet>,
    name: &str,
    look: Option<&fmt_swtor::appearance::Record>,
) -> Option<Entity> {
    // A headless run has no one to read the on-screen log, so every reason a
    // look did not draw is printed as well.
    let say = |game: &mut Game, line: String| {
        println!("{line}");
        game.log.push(line);
    };
    let Some(root) = tor_vfs::Install::find() else {
        say(game, "appearance: no game install found".into());
        return None;
    };
    let install = match tor_vfs::Install::open(&root) {
        Ok(i) => i,
        Err(e) => {
            say(game, format!("appearance: {e}"));
            return None;
        }
    };
    let catalog = viewer::talk::PrototypeCatalog::new(&install);
    let appearance = match viewer::appearance::appearance_for_record(&install, &catalog, name) {
        Ok(appearance) => appearance,
        Err(e) => {
            say(game, format!("appearance {name}: {e}"));
            return None;
        }
    };
    // A look names only what it changes, so it is worn over the record's own
    // appearance rather than replacing it.
    let worn = match look {
        Some(record) => record.apply(&appearance),
        None => appearance,
    };
    let outfit = viewer::appearance::outfit_for_appearance(&install, &worn);
    let skin = viewer::appearance::skin_colour(&install, &worn);
    let skin_palette = viewer::appearance::skin_palette_with_catalog(&install, &catalog, &worn);
    let dyes = viewer::appearance::look_dyes_with_catalog(&install, &catalog, &worn);
    let face = viewer::appearance::face_layers(&install, &worn);
    load_face_line(commands, game, &install, &outfit.body_type);
    let source = match look {
        Some(record) => format!(", {} slots from the look", record.slots.len()),
        None => String::new(),
    };
    say(
        game,
        format!(
            "appearance {name}: body {}, {} parts{source}",
            outfit.body_type,
            outfit.parts.len()
        ),
    );
    if !outfit.no_index.is_empty() {
        say(
            game,
            format!(
                "appearance {name}: slots with no mesh: {}",
                outfit.no_index.join(", ")
            ),
        );
    }
    for why in outfit.unresolved.clone() {
        say(game, format!("appearance {name}: {why}"));
    }
    let mut library = viewer::materials::Library::default();
    let assets = outfit_assets(
        &install,
        &outfit,
        set,
        skin,
        skin_palette,
        &dyes,
        &face,
        &mut library,
        meshes,
        materials,
        images,
    );
    for note in assets.notes.clone() {
        say(game, format!("appearance {name}: {note}"));
    }
    if assets.parts.is_empty() {
        say(game, format!("appearance {name}: nothing to draw"));
        return None;
    }
    let drawn = assets.parts.len();
    let skinned: usize = assets
        .parts
        .iter()
        .map(|part| part.pieces.iter().filter(|piece| piece.has_skin).count())
        .sum();
    // Left of the player's start, where the joint mannequin used to stand, so
    // a look and the player are in one frame.
    let body = commands
        .spawn((
            Transform::from_translation(to_bevy([-250, 250, 0])),
            Visibility::Inherited,
        ))
        .id();
    attach_outfit(
        commands,
        set,
        body,
        assets,
        true,
        (outfit.body_type.as_str(), None),
    );
    say(
        game,
        format!("appearance {name}: {drawn} parts drawn, {skinned} pieces skinned to the clip"),
    );
    if skin.is_some() || !dyes.is_empty() {
        say(
            game,
            format!(
                "appearance {name}: skin {skin:?}, {} dyed slot(s)",
                dyes.len()
            ),
        );
    }
    Some(body)
}

/// `OPENHERO_LOOK=<file>`: the look tool's draft, worn over the record
/// `OPENHERO_APPEARANCE` names. The file is read again whenever it changes,
/// so the stand-in follows an edit as it is made.
#[derive(Resource, Default)]
pub struct LookPreview {
    /// The file to follow, when `OPENHERO_LOOK` names one.
    pub file: Option<std::path::PathBuf>,
    /// Its length and modification time when it was last read.
    pub stamp: Option<(u64, u128)>,
    /// The stand-in drawn from it, taken away before the next one.
    pub stand_in: Option<Entity>,
}

impl LookPreview {
    pub fn from_env() -> Self {
        let file = std::env::var("OPENHERO_LOOK")
            .ok()
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from);
        if let Some(path) = &file {
            println!("look: following {}", path.display());
        }
        LookPreview { file, ..default() }
    }
}

/// Draws a stand-in from the look file whenever the file changes. A file
/// that cannot be read or parsed is named in the log, and the stand-in that
/// is already there stays as it was.
pub fn watch_look_preview(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    animations: Option<Res<AnimationSet>>,
    mut preview: ResMut<LookPreview>,
) {
    let Some(path) = preview.file.clone() else {
        return;
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return;
    };
    let stamp = (
        meta.len(),
        meta.modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|since| since.as_nanos())
            .unwrap_or(0),
    );
    if preview.stamp == Some(stamp) {
        return;
    }
    preview.stamp = Some(stamp);
    let Some(set) = animations else {
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            game.log.push(format!("look {}: {e}", path.display()));
            return;
        }
    };
    let record = match fmt_swtor::appearance::parse(&text) {
        Ok(record) => record,
        Err(e) => {
            game.log.push(format!("look {}: {e}", path.display()));
            return;
        }
    };
    // The look names the NPC it belongs to; the record it is worn over is
    // the one `OPENHERO_APPEARANCE` names, so a draft is watched before it
    // has been saved into a mod.
    let name = record
        .key
        .clone()
        .or_else(|| viewer::run_env::var("OPENHERO_APPEARANCE").ok())
        .unwrap_or_default();
    let name = name.trim().to_string();
    if name.is_empty() {
        game.log.push(format!(
            "look {}: it names no record, and OPENHERO_APPEARANCE is not set",
            path.display()
        ));
        return;
    }
    if let Some(old) = preview.stand_in.take() {
        commands.entity(old).despawn();
    }
    let set = std::sync::Arc::new((*set).clone());
    preview.stand_in = dressed_standin(
        &mut commands,
        &mut game,
        &mut meshes,
        &mut materials,
        &mut images,
        &set,
        &name,
        Some(&record),
    );
    game.log
        .push(format!("look {}: drawn over {name}", path.display()));
}

/// Give one root a block per skeleton joint and the shared clip playback.
pub fn attach_animated_body(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    set: std::sync::Arc<AnimationSet>,
    root: Entity,
    material: Handle<StandardMaterial>,
    head: Option<HeadAssets>,
) {
    let block = meshes.add(Cuboid::new(0.05, 0.05, 0.05));
    let bones: Vec<Option<Entity>> = set
        .skeleton
        .skeleton
        .iter()
        .map(|joint| {
            if !shows_a_block(&joint.name) {
                return None;
            }
            let bone = commands
                .spawn((Mesh3d(block.clone()), MeshMaterial3d(material.clone())))
                .id();
            commands.entity(root).add_child(bone);
            Some(bone)
        })
        .collect();
    // A real head sits on the skeleton's head joint, so it moves with the
    // body; without a head joint it stands where a head would be.
    if let Some(head) = head {
        let joint = set
            .skeleton
            .skeleton
            .iter()
            .position(|bone| bone.name.eq_ignore_ascii_case("Head"));
        let parent = joint
            .and_then(|i| bones.get(i).copied().flatten())
            .unwrap_or(root);
        let at = if joint.is_some() {
            Transform::IDENTITY
        } else {
            Transform::from_xyz(0.0, 1.5, 0.0)
        };
        for mesh in head.meshes {
            let piece = commands
                .spawn((Mesh3d(mesh), MeshMaterial3d(head.material.clone()), at))
                .id();
            commands.entity(parent).add_child(piece);
        }
    }
    commands.entity(root).insert(AnimatedBody {
        set,
        bones,
        weights: [1.0, 0.0],
        phase: 0.0,
    });
}

/// Only the player uses the moving clips, and only while movement input is
/// active. Area NPCs and the demo mannequin stay idle.
pub fn uses_walk_clip(moving: bool, id: Option<EntityId>) -> bool {
    moving && id == Some(PLAYER)
}

/// Pose every animated body. The player switches to the walk clip while the
/// sim is moving; the demo mannequin and area NPCs stay idle.
pub fn posed_mannequin(
    posed: &mut Vec<(*const fmt_swtor::jba::Jba, u32, Vec<Vec3>)>,
    skeleton: &fmt_swtor::gr2::Model,
    clip: &fmt_swtor::jba::Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> usize {
    let key = (clip as *const fmt_swtor::jba::Jba, seconds.to_bits());
    if let Some(at) = posed.iter().position(|(c, p, _)| (*c, *p) == key) {
        return at;
    }
    let joints = viewer::model::mannequin_joints(skeleton, clip, clip_bone, seconds);
    posed.push((key.0, key.1, joints));
    posed.len() - 1
}

pub fn animate_bodies(
    time: Res<Time>,
    game: Res<Game>,
    mut bodies: Query<(&mut AnimatedBody, Option<&Body>)>,
    mut transforms: Query<&mut Transform, Without<AnimatedBody>>,
) {
    let dt = time.delta_secs();
    let moving = game.movement != (0.0, 0.0);
    // Bodies that play the same clip at the same moment share one pose, so
    // the mannequin and a placeholder player do not pose the same clip twice.
    let mut posed: Vec<(*const fmt_swtor::jba::Jba, u32, Vec<Vec3>)> = Vec::new();
    for (mut body, sim) in &mut bodies {
        let target = if uses_walk_clip(moving, sim.map(|b| b.0)) {
            1.0
        } else {
            0.0
        };
        // The same 0.18 s ease and normalized phase the skinned bodies use.
        let k = 1.0 - (-dt / 0.18).exp();
        body.weights[0] += (1.0 - target - body.weights[0]) * k;
        body.weights[1] += (target - body.weights[1]) * k;
        let sum = body.weights[0] + body.weights[1];
        if sum > 1e-6 {
            body.weights = [body.weights[0] / sum, body.weights[1] / sum];
        } else {
            body.weights = if target > 0.5 { [0.0, 1.0] } else { [1.0, 0.0] };
        }
        let weights = body.weights;
        let set = body.set.clone();
        let length = (weights[0] * set.idle.length + weights[1] * set.walk.length).max(0.001);
        body.phase = (body.phase + dt / length) % 1.0;
        let idle_at = posed_mannequin(
            &mut posed,
            &set.skeleton,
            &set.idle,
            &set.idle_bone,
            body.phase * set.idle.length,
        );
        let walk_at = (weights[1] > 1e-4).then(|| {
            posed_mannequin(
                &mut posed,
                &set.skeleton,
                &set.walk,
                &set.walk_bone,
                body.phase * set.walk.length,
            )
        });
        let joints: Vec<Vec3> = if let Some(walk_at) = walk_at {
            (0..set.skeleton.skeleton.len())
                .map(|i| posed[idle_at].2[i].lerp(posed[walk_at].2[i], weights[1]))
                .collect()
        } else {
            posed[idle_at].2.clone()
        };
        for (entity, at) in body.bones.iter().zip(&joints) {
            if let Some(entity) = entity
                && let Ok(mut transform) = transforms.get_mut(*entity)
            {
                transform.translation = *at;
            }
        }
    }
}

/// Whether a joint of a stand-in body gets a block. The face's 29 `fc_*`
/// joints, the 30 finger joints and the helper joints (camera, name plate,
/// effects, weapon and twist joints) sit inside or on top of the bigger
/// joints, where a 5 cm block shows nothing. Leaving them out takes a body
/// from 140 moving entities to about 40, which is what kept a ship of 40
/// animated NPCs from holding 60 frames a second.
pub fn shows_a_block(joint: &str) -> bool {
    let name = joint.to_ascii_lowercase();
    !(name.starts_with("fc_")
        || name.contains("finger")
        || name.contains("twist")
        || name.contains("blend")
        || name.contains("weapon")
        || name.contains("skirt")
        || matches!(
            name.as_str(),
            "camera" | "nameplate" | "fxroot" | "god" | "master"
        ))
}

/// Decodes a cutscene gesture `.jba` clip without touching `GestureCache`, so
/// background workers on `AsyncComputeTaskPool` can preload upcoming clips.
pub fn decode_gesture_clip_off_thread(
    install: &tor_vfs::Install,
    folder: &str,
    skeleton: &fmt_swtor::gr2::Model,
    action: &str,
) -> Option<(std::sync::Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>)> {
    decode_gesture_clip_at(install, folder, skeleton, action).map(|(_, clip)| clip)
}

/// As [`decode_gesture_clip_off_thread`], with the path of the clip's file.
fn decode_gesture_clip_at(
    install: &tor_vfs::Install,
    folder: &str,
    skeleton: &fmt_swtor::gr2::Model,
    action: &str,
) -> Option<(
    String,
    (std::sync::Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>),
)> {
    if folder.is_empty() || action.trim().is_empty() {
        return None;
    }
    let names_list = cached_clip_names(install);
    let names_lower = cached_clip_names_lower(install);

    let candidates = swtor_story::cutscene::gesture_clip_candidates(action);
    let library = swtor_world::clips::body_folder(install, folder);
    let library_names = library
        .as_deref()
        .map(|l| swtor_world::clips::library_clip_names(install, l))
        .unwrap_or_default();
    for stem in candidates {
        let query = format!("{folder}/{stem}");
        let listed =
            swtor_world::clips::choose_in(names_list, names_lower, &query).map(str::to_string);
        let from_library = || {
            let lib = library.as_deref()?;
            library_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&stem))
                .then(|| format!("{lib}/{stem}.jba"))
        };
        let Some(path) = listed.or_else(from_library) else {
            continue;
        };
        let path = path.as_str();
        let Some(Ok(bytes)) = install.read(path) else {
            continue;
        };
        let Ok(mut clip) = fmt_swtor::jba::read(&bytes) else {
            continue;
        };
        if !clip.bones.iter().all(|b| b.name.is_some()) {
            let Some(bone_names) = swtor_world::clips::network_names(install, path) else {
                continue;
            };
            let refs: Vec<&str> = bone_names.iter().map(String::as_str).collect();
            clip.name_bones(&refs);
        }
        let bone_map = viewer::model::match_bones(skeleton, &clip);
        // A placeable's clips are made for its own skeleton, and its root's
        // offset is the whole flight (the dropship starts 1.8 km out), which
        // fitting to bone lengths shrank to a few hundred metres.
        if !library
            .as_deref()
            .is_some_and(|l| l.contains("/placeable/"))
        {
            swtor_world::retarget::fit_to(&mut clip, skeleton, &bone_map);
        }
        swap_placeable_rest(install, library.as_deref(), &mut clip, skeleton, &bone_map);
        if bone_map.iter().any(Option::is_some) {
            return Some((path.to_string(), (std::sync::Arc::new(clip), bone_map)));
        }
    }
    None
}

/// Loads (and caches) a cutscene gesture `.jba` clip for a body's animation
/// folder (`bfnnew`, `bmnnew`, `protocol`, ...).
pub fn load_gesture_clip(
    cache: &mut GestureCache,
    install: &tor_vfs::Install,
    clip_names: &mut Option<String>,
    folder: &str,
    skeleton: &fmt_swtor::gr2::Model,
    action: &str,
) -> Option<(std::sync::Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>)> {
    let _ = clip_names;
    if folder.is_empty() || action.trim().is_empty() {
        return None;
    }
    let key = (folder.to_string(), action.trim().to_ascii_lowercase());
    if let Some(hit) = cache.clips.get(&key) {
        return hit.clone();
    }
    let loaded = decode_gesture_clip_off_thread(install, folder, skeleton, action);
    cache.clips.insert(key, loaded.clone());
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_moving_player_uses_the_walk_clip() {
        assert!(uses_walk_clip(true, Some(PLAYER)));
        assert!(!uses_walk_clip(false, Some(PLAYER)));
        assert!(!uses_walk_clip(true, Some(EntityId(10))));
        assert!(!uses_walk_clip(true, None));
    }

    #[test]
    fn a_new_player_s_default_model_is_chosen_ahead() {
        // No setting and no saved character: a new player's first run.
        assert_eq!(
            chosen_player(None, None).as_deref(),
            Some(DEFAULT_PLAYER_MODEL)
        );
        assert_eq!(
            chosen_player(Some("character"), None).as_deref(),
            Some(DEFAULT_PLAYER_MODEL)
        );
        assert_eq!(
            chosen_player(Some(" npc.a "), None).as_deref(),
            Some("npc.a")
        );
        for off in ["", "  ", "none", "OFF"] {
            assert_eq!(chosen_player(Some(off), None), None, "{off:?}");
        }
        let saved = std::env::temp_dir().join(format!("openhero-chosen-{}", std::process::id()));
        std::fs::write(&saved, "key player\nbody bfn\n").unwrap();
        let look = format!("{LOOK_PREFIX}{}", saved.display());
        assert_eq!(chosen_player(None, Some(saved.clone())), Some(look));
        let _ = std::fs::remove_file(&saved);
    }

    #[test]
    fn the_player_list_falls_back_until_a_character_is_saved() {
        let dir = std::env::temp_dir().join(format!("openhero-pick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("character.look");
        let _ = std::fs::remove_file(&saved);
        let kira = "npc.companion.jedi_knight.kira_carsen";
        let list = format!("character, {kira}");
        // No saved character yet: the next name in the list.
        assert_eq!(pick_player(&list, Some(saved.clone())), kira);
        assert_eq!(
            pick_player("character", Some(saved.clone())),
            DEFAULT_PLAYER_MODEL
        );
        assert_eq!(pick_player("character", None), DEFAULT_PLAYER_MODEL);
        std::fs::write(&saved, "key player\nbody bfn\n").unwrap();
        let look = format!("{LOOK_PREFIX}{}", saved.display());
        assert_eq!(pick_player(&list, Some(saved.clone())), look);
        assert_eq!(pick_player("CHARACTER", Some(saved.clone())), look);
        // A record named first wins over the saved character.
        assert_eq!(
            pick_player(&format!("{kira},character"), Some(saved.clone())),
            kira
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn meminfo_available_kb_parses_and_checks_budget() {
        let plenty = "MemTotal:       16384000 kB\nMemAvailable:    8192000 kB\n";
        assert_eq!(parse_mem_available_kb(plenty), Some(8_192_000));
        let low = "MemTotal:        2048000 kB\nMemAvailable:     102400 kB\n";
        assert_eq!(parse_mem_available_kb(low), Some(102_400));
        assert!(parse_mem_available_kb(low).unwrap() < MIN_AVAILABLE_RAM_KB);
        assert_eq!(parse_mem_available_kb("MemTotal: 100 kB\n"), None);
    }

    #[test]
    fn player_look_cache_reuses_same_character_and_invalidates_on_change() {
        let allow_cache = memory_allows_player_cache();
        let who = ArrivingPlayer {
            name: DEFAULT_PLAYER_MODEL.to_string(),
            weapon_record: None,
            appearance: fmt_swtor::appearance::Appearance {
                body_type: "bfa".into(),
                slots: vec![],
            },
            allow_cache,
        };
        let look = AreaLook {
            outfit: viewer::appearance::Outfit::default(),
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: Default::default(),
            weapons: Default::default(),
            weapon_materials: vec![],
            prefetched_models: Default::default(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };
        let mut models = PreparedModels::default();
        std::sync::Arc::make_mut(&mut models.pieces).insert(
            ("bfa".into(), "head.gr2".into()),
            PreparedPieces {
                is_cloth: false,
                joints: Default::default(),
                meshes: vec![],
            },
        );
        store_player_look_cache(
            who.clone(),
            look.clone(),
            models.clone(),
            LookCache::default(),
        );
        // Same character: reused when memory allows.
        if allow_cache {
            assert!(cached_arriving_look(&who).is_some());
            let (_, reused) = take_player_look_cache(&who);
            assert!(
                reused.is_some_and(|m| m.pieces.contains_key(&("bfa".into(), "head.gr2".into())))
            );
        }
        // Another character, other clothes or another weapon: made anew.
        store_player_look_cache(
            who.clone(),
            look.clone(),
            models.clone(),
            LookCache::default(),
        );
        clear_player_look_cache();
        assert!(cached_arriving_look(&who).is_none());
        store_player_look_cache(who.clone(), look, models, LookCache::default());
        let mut other = who.clone();
        other.name = "npc.other".into();
        let mut armed = who.clone();
        armed.weapon_record = Some("item:1".into());
        let mut dressed = who.clone();
        dressed.appearance.slots.push(fmt_swtor::appearance::Slot {
            slot: "chest".into(),
            model: 7,
            material: Some(1),
            attachments: vec![],
            hues: vec![],
        });
        for changed in [&other, &armed, &dressed] {
            assert!(cached_arriving_look(changed).is_none());
        }
        let (_, missed) = take_player_look_cache(&dressed);
        assert!(missed.is_none());
    }
}

#[cfg(test)]
mod gait_tests {
    use super::*;

    fn weight(weights: [f32; 5], gait: Gait) -> f32 {
        weights[gait.index()]
    }

    #[test]
    fn forward_and_back_weights() {
        // Facing 0 is +y, so (0, 1) is straight ahead and (0, -1) behind.
        let walk = locomotion_weights((0.0, 1.0), 0.0, false);
        assert!((weight(walk, Gait::Walk) - 1.0).abs() < 1e-5);
        let run = locomotion_weights((0.0, 1.0), 0.0, true);
        assert!((weight(run, Gait::Run) - 1.0).abs() < 1e-5);
        let back = locomotion_weights((0.0, -1.0), 0.0, false);
        assert!((weight(back, Gait::WalkBack) - 1.0).abs() < 1e-5);
        let run_back = locomotion_weights((0.0, -1.0), 0.0, true);
        assert!((weight(run_back, Gait::RunBack) - 1.0).abs() < 1e-5);
        let idle = locomotion_weights((0.0, 0.0), 0.0, true);
        assert!((weight(idle, Gait::Idle) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn sides_and_diagonals_blend() {
        // Strafes (±90°) and forward diagonals (±45°) use the forward walk/run clip.
        let right = locomotion_weights((1.0, 0.0), 0.0, false);
        assert!((weight(right, Gait::Walk) - 1.0).abs() < 1e-5);
        let left = locomotion_weights((-1.0, 0.0), 0.0, false);
        assert!((weight(left, Gait::Walk) - 1.0).abs() < 1e-5);
        let left = locomotion_weights((0.0, 1.0), std::f32::consts::FRAC_PI_2, false);
        assert!((weight(left, Gait::Walk) - 1.0).abs() < 1e-5);
        let fwd_diag = locomotion_weights((1.0, 1.0), 0.0, true);
        assert!((weight(fwd_diag, Gait::Run) - 1.0).abs() < 1e-5);
        // Back diagonals (±135°) exceed the 95° threshold and backpedal.
        let back_diag = locomotion_weights((1.0, -1.0), 0.0, false);
        assert!((weight(back_diag, Gait::WalkBack) - 1.0).abs() < 1e-5);
        let back_diag_run = locomotion_weights((-1.0, -1.0), 0.0, true);
        assert!((weight(back_diag_run, Gait::RunBack) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn aim_turns_toward_a_target_on_either_side() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_3};
        // A target to the right is a negative chest turn, capped at 60 deg.
        assert!((aim_offset(FRAC_PI_2, 0.0) + FRAC_PI_3).abs() < 1e-5);
        // A target to the left is the positive mirror.
        assert!((aim_offset(-FRAC_PI_2, 0.0) - FRAC_PI_3).abs() < 1e-5);
        // A target behind is capped rather than turned all the way round;
        // straight behind has no side, so either sign is a full cap.
        assert!((aim_offset(std::f32::consts::PI, 0.0).abs() - FRAC_PI_3).abs() < 1e-5);
        assert!((aim_offset(0.9 * std::f32::consts::PI, 0.0) + FRAC_PI_3).abs() < 1e-5);
    }

    #[test]
    fn aim_turns_the_spine_and_leaves_the_pelvis() {
        use fmt_swtor::gr2::{Bone, Kind, Model};
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                Bone {
                    name: "LowerBack".into(),
                    parent: None,
                    local: Default::default(),
                    inverse_bind: Default::default(),
                },
                Bone {
                    name: "Head".into(),
                    parent: Some(0),
                    local: Default::default(),
                    inverse_bind: Default::default(),
                },
                Bone {
                    name: "Pelvis".into(),
                    parent: None,
                    local: Default::default(),
                    inverse_bind: Default::default(),
                },
            ],
            attachments: vec![],
        };
        let mut places = vec![
            Transform::from_xyz(0.0, 0.0, 0.0),
            Transform::from_xyz(0.0, 0.0, 2.0),
            Transform::from_xyz(0.0, 0.0, 1.0),
        ];
        aim_transforms(&skeleton, &mut places, std::f32::consts::FRAC_PI_2);
        // LowerBack keeps 0.10 of the turn and Head hangs under it.
        let turn = std::f32::consts::FRAC_PI_2 * 0.10;
        assert!((places[1].translation.x - 2.0 * turn.sin()).abs() < 1e-4);
        assert!(places[1].translation.z > 1.9);
        // The pelvis is not in the chain, so it does not move.
        assert_eq!(places[2].translation, Vec3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn the_actors_of_a_held_scene_stand_in_the_first_pose_of_their_clips() {
        let clip = std::sync::Arc::new(fmt_swtor::jba::Jba {
            length: 2.0,
            fps: 30.0,
            frames: 61,
            bones: vec![],
            root_motion: Default::default(),
        });
        let play = |start: f32, rotation: f32| {
            let playback = swtor_story::cutscene::Playback {
                start,
                rotation,
                ..Default::default()
            };
            ActiveGesture::new(clip.clone(), vec![], 0.0, false).with_playback(&playback)
        };
        let mut anim = CutsceneAnim {
            last_pose: Some(vec![]),
            ..Default::default()
        };
        anim.play(play(0.0, 0.0));
        anim.step(0.5);
        anim.play(play(0.75, 90.0));
        anim.settle();
        let clip = anim.gesture.as_ref().unwrap();
        assert_eq!((clip.weight, clip.time), (1.0, 0.75));
        assert!(anim.outgoing.is_none() && anim.snapshot.is_none() && !anim.capture);
        assert_eq!(anim.turn, clip.turn);
        assert!(anim.turn != 0.0);
        // The scene goes on from there.
        anim.step(0.1);
        assert!((anim.gesture.as_ref().unwrap().time - 0.85).abs() < 1e-5);
    }

    #[test]
    fn cutscene_anim_crossfades_directly_and_promotes_queued_clips() {
        use fmt_swtor::jba::Jba;
        let make_clip = |length: f32| {
            std::sync::Arc::new(Jba {
                length,
                fps: 30.0,
                frames: 31,
                bones: vec![],
                root_motion: Default::default(),
            })
        };
        let crossfade = viewer::tune::Animation::current().gesture_crossfade;
        let mut anim = CutsceneAnim::default();
        anim.play(ActiveGesture::new(make_clip(2.0), vec![], 0.0, false));
        // After one full crossfade the first gesture reaches full weight.
        anim.step(crossfade);
        assert!((anim.gesture.as_ref().unwrap().weight - 1.0).abs() < 1e-4);

        // Starting a second gesture moves the first to `outgoing` so total
        // gesture weight stays at 1.0 across the crossfade (zero snap to idle).
        anim.play(ActiveGesture::new(make_clip(2.0), vec![], 0.0, false));
        assert!(anim.outgoing.is_some());
        let steps = (crossfade / 0.05).round() as usize;
        for _ in 0..steps {
            anim.step(0.05);
            let w_out = anim.outgoing.as_ref().map_or(0.0, |g| g.weight);
            let w_in = anim.gesture.as_ref().map_or(0.0, |g| g.weight);
            assert!(
                (w_out + w_in - 1.0).abs() < 1e-4,
                "crossfade total weight must stay 1.0, got {w_out} + {w_in}"
            );
        }
        // After one crossfade, outgoing has finished fading out.
        assert!(anim.outgoing.is_none());

        // Queuing a third clip promotes it smoothly as the second nears its end.
        anim.enqueue(ActiveGesture::new(make_clip(1.5), vec![], 0.0, false));
        assert_eq!(anim.queue.len(), 1);
        anim.step(1.6);
        assert!(anim.queue.is_empty());
        assert!(anim.outgoing.is_some());
        assert!(anim.gesture.is_some());

        // A finished gesture holds its last frame at full weight, then releases.
        for _ in 0..40 {
            anim.step(0.05);
        }
        let g = anim.gesture.as_ref().unwrap();
        assert!(
            (g.weight - 1.0).abs() < 1e-4,
            "held gesture must keep full weight"
        );
        let tune = viewer::tune::Animation::default();
        for _ in 0..((tune.gesture_hold + tune.gesture_release) / 0.05) as usize + 2 {
            anim.step(0.05);
        }
        assert!(anim.gesture.is_none());
    }

    #[test]
    fn the_head_lets_go_of_a_target_far_away_or_behind() {
        let ahead = Vec3::Z;
        assert!(head_follows(Vec3::new(0.0, 0.0, 10.0), ahead));
        assert!(head_follows(Vec3::new(5.0, 1.0, 5.0), ahead));
        assert!(!head_follows(Vec3::new(0.0, 0.0, 30.0), ahead));
        assert!(!head_follows(Vec3::new(5.0, 0.0, 0.0), ahead));
        assert!(!head_follows(Vec3::new(0.0, 0.0, -5.0), ahead));
    }

    #[test]
    fn head_look_angles_and_transforms_turn_head_toward_target() {
        use fmt_swtor::gr2::{Bone, Kind, Model};
        // Actor at origin facing +Z (yaw = 0); target to the actor's left (+X) and slightly up (+Y).
        let (yaw, pitch) = head_look_angles(Vec3::ZERO, 0.0, Vec3::new(1.0, 0.3, 2.0));
        assert!(yaw > 0.4 && yaw < 0.6, "yaw={yaw}");
        assert!(pitch < -0.1 && pitch > -0.3, "pitch={pitch}");
        // Target behind the actor returns (0, 0).
        assert_eq!(
            head_look_angles(Vec3::ZERO, 0.0, Vec3::new(0.0, 0.0, -2.0)),
            (0.0, 0.0)
        );

        // Skeleton with only Neck and Head normalizes shares to 100% of the turn.
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                Bone {
                    name: "Neck".into(),
                    parent: None,
                    local: Default::default(),
                    inverse_bind: Default::default(),
                },
                Bone {
                    name: "Head".into(),
                    parent: Some(0),
                    local: Default::default(),
                    inverse_bind: Default::default(),
                },
            ],
            attachments: vec![],
        };
        let mut places = vec![
            Transform::from_xyz(0.0, 1.5, 0.0),
            Transform::from_xyz(0.0, 1.6, 0.0),
        ];
        head_look_transforms(&skeleton, &mut places, 0.5, 0.0);
        let fwd = places[1].rotation * Vec3::Z;
        assert!((fwd.x.atan2(fwd.z) - 0.5).abs() < 1e-3, "fwd={fwd:?}");
    }
}

#[derive(Component)]
pub struct Body(pub EntityId);

/// A body's own material and resting colour, recoloured to show what it is
/// doing: winding up, casting, staggered, blocking.
#[derive(Component)]
pub struct Tint(pub Handle<StandardMaterial>, pub Color);

/// The player bodies the options screen switches between, and the one shown.
/// A slot's body is built the first time it is picked, so an area load pays
/// nothing for models the player never looks at.
#[derive(Resource, Default)]
pub struct TestPlayers {
    pub slots: Vec<TestSlot>,
    pub active: Option<usize>,
}

/// `OPENHERO_AIM=<degrees>`: forces the player's chest turn, so the layer can
/// be seen without a hostile target. Positive turns the chest to the body's
/// left in the viewer's axes.
pub fn forced_aim() -> Option<f32> {
    static AIM: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *AIM.get_or_init(|| {
        std::env::var("OPENHERO_AIM")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .map(f32::to_radians)
    })
}

impl TestPlayers {
    /// The record of the body on show, for the next viewer to dress.
    pub fn record(&self) -> Option<&str> {
        self.active
            .and_then(|index| self.slots.get(index))
            .map(|slot| slot.record.as_str())
    }
}

/// The parameters that light a weapon effect. `ON` plays the ignition, which
/// takes 0.2 seconds. Without it the effect starts with the whole blade.
pub fn weapon_on_params(at_once: bool, hand: &str) -> Vec<(String, String)> {
    let ignite = if at_once { "FALSE" } else { "TRUE" };
    vec![
        ("ON".to_string(), ignite.to_string()),
        ("TRAILS".to_string(), "TRUE".to_string()),
        ("WEAPONHAND".to_string(), hand.to_string()),
    ]
}

/// The anchors of the blades, with each one's own visibility. A scene hides
/// the pieces of a weapon as well as whole bodies.
type BladeAnchors<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut driven::WeaponFxAnchor,
        Option<&'static Visibility>,
        Option<&'static InheritedVisibility>,
    ),
    Without<SkinnedBody>,
>;

/// The game's files and the colours that weapon effects are made from.
type WeaponFxFiles<'a> = (
    &'a tor_vfs::Install,
    &'static swtor_combat_data::fx_hue::FxHueTable,
);

/// The parts of an effect that show without any condition. A weapon that is put
/// away has them, and a holster has nothing else.
///
/// `None` when the effect has no such part. A sound is kept only when it is a
/// loop, because the others belong to drawing the weapon or putting it away.
fn resting_fx(
    (install, hue_table): WeaponFxFiles,
    name: &str,
    hue_name: Option<&str>,
) -> Option<std::sync::Arc<swtor_combat_data::fx::ResolvedFx>> {
    type Read = std::collections::HashMap<
        (String, Option<String>),
        Option<std::sync::Arc<swtor_combat_data::fx::ResolvedFx>>,
    >;
    static READ: std::sync::LazyLock<std::sync::Mutex<Read>> =
        std::sync::LazyLock::new(Default::default);
    // Some records write the ending of the file as `.fxSpec`.
    let key = (name.to_ascii_lowercase(), hue_name.map(str::to_string));
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(fx) = read.get(&key) {
        return fx.clone();
    }
    let hue = hue_name.and_then(|name| hue_table.get(name));
    let fx = swtor_combat_data::fx::resolve_with_hue(install, &key.0, true, &[], hue)
        .and_then(at_rest)
        .map(std::sync::Arc::new);
    read.insert(key, fx.clone());
    fx
}

/// What [`resting_fx`] keeps of an effect.
fn at_rest(mut fx: swtor_combat_data::fx::ResolvedFx) -> Option<swtor_combat_data::fx::ResolvedFx> {
    fx.sounds.retain(|s| !s.audio_stop_event.trim().is_empty());
    shows_at_rest(&fx).then_some(fx)
}

/// Whether an effect that is played without a condition starts anything. A node
/// starts when its own conditions hold and the node it waits for has started.
fn shows_at_rest(fx: &swtor_combat_data::fx::ResolvedFx) -> bool {
    use swtor_combat_data::fx::FxTrigger;
    // Each node's name, the node it waits for, and whether it is seen or heard.
    let mut waiting: Vec<(&str, &str, bool)> = Vec::new();
    macro_rules! wait {
        ($nodes:expr, $shows:expr) => {
            waiting.extend(
                $nodes
                    .iter()
                    .filter(|n| n.when_to_start == FxTrigger::OnFxStart && n.gate.passes(&[]))
                    .map(|n| (n.name.as_str(), n.start_fx_name.as_str(), $shows)),
            );
        };
    }
    wait!(fx.groups, false);
    wait!(fx.dummies, false);
    wait!(fx.emitters, true);
    wait!(fx.models, true);
    wait!(fx.projectors, true);
    wait!(fx.lights, true);
    wait!(fx.lightning, true);
    wait!(fx.sounds, true);
    let mut started: Vec<&str> = vec!["", fx.master_name.as_str()];
    loop {
        let before = waiting.len();
        let mut shows = false;
        waiting.retain(|(name, after, seen)| {
            let starts = started.iter().any(|s| s.eq_ignore_ascii_case(after.trim()));
            if starts {
                started.push(*name);
                shows |= *seen;
            }
            !starts
        });
        if shows {
            return true;
        }
        if waiting.len() == before {
            return false;
        }
    }
}

/// Starts what always shows on a weapon that is put away.
fn spawn_resting_fx(
    commands: &mut Commands,
    files: WeaponFxFiles,
    name: &str,
    hue_name: Option<&str>,
    points: fx::WeaponPoints,
    caster: EntityId,
    anchor: Entity,
) -> Option<Entity> {
    let spec = resting_fx(files, name, hue_name)?;
    let pending = fx::PendingFxSpawn {
        spec,
        caster,
        target: Some(caster),
        ability: play::AbilityId(0),
        ground_pos: None,
        anchor_override: None,
        target_entity: Some(anchor),
        takes_caster_scale: false,
        is_weapon: true,
    };
    Some(commands.spawn((pending, points)).id())
}

/// Turns the effect of one weapon on or off, such as a blade. A blade grows out
/// of its hilt and draws back into it. Returns `true` when `anchor.lit` changed.
///
/// A hidden weapon has no blade, whatever `on` says. `viewer_fx` removes its
/// effects at once, so no effect is played for going out. When the weapon is
/// shown again and should be lit, the whole blade is there at once.
///
/// A weapon that is put away and was not in the hand before gets the parts of
/// its effect that always show, once it is `seen`. A weapon can be out of sight
/// without being `hidden`, because some are not drawn in their holster.
///
/// A program without the game's files has no effects to play, and only the
/// state changes.
#[allow(clippy::too_many_arguments)]
fn drive_weapon_fx(
    commands: &mut Commands,
    files: Option<WeaponFxFiles>,
    anchor_ent: Entity,
    anchor: &mut driven::WeaponFxAnchor,
    on: bool,
    at_once: bool,
    hidden: bool,
    seen: bool,
    caster: EntityId,
) -> bool {
    let was_hidden = std::mem::replace(&mut anchor.hidden, hidden);
    if hidden || was_hidden {
        anchor.started = false;
    }
    if hidden {
        anchor.active_fx = None;
        anchor.tuning_fx = None;
        return std::mem::take(&mut anchor.lit);
    }
    // `viewer_fx` can find a weapon hidden before this system does. The blade
    // is then gone although it still counts as lit.
    let was_lit = std::mem::replace(&mut anchor.lit, on);
    let goes_out = was_lit && !on && !was_hidden;
    if !on && !goes_out {
        if seen
            && !anchor.started
            && let Some(files) = files
        {
            anchor.started = true;
            let hue = anchor.hue_name.as_deref();
            let points = anchor.points.clone();
            anchor.active_fx = spawn_resting_fx(
                commands,
                files,
                &anchor.fx_spec,
                hue,
                points.clone(),
                caster,
                anchor_ent,
            );
            // A tuning is made to go on any hilt.
            let points = fx::WeaponPoints {
                other_hilt: false,
                ..points
            };
            anchor.tuning_fx = anchor.tuning.as_deref().and_then(|tuning| {
                spawn_resting_fx(commands, files, tuning, hue, points, caster, anchor_ent)
            });
        }
        return was_lit;
    }
    if was_lit == on && !was_hidden {
        return false;
    }
    anchor.started = true;
    let playing = [anchor.active_fx.take(), anchor.tuning_fx.take()];
    for prev in playing.into_iter().flatten() {
        commands.entity(prev).try_insert(fx::FxStopNow);
    }
    let params: Vec<(String, String)> = if on {
        weapon_on_params(at_once || was_hidden, anchor.hand)
    } else {
        vec![
            ("OFF".to_string(), "TRUE".to_string()),
            ("WEAPONHAND".to_string(), anchor.hand.to_string()),
        ]
    };
    anchor.active_fx = files.and_then(|(install, hue_table)| {
        fx::spawn_weapon_fx(
            commands,
            install,
            hue_table,
            &anchor.fx_spec,
            anchor.hue_name.as_deref(),
            &params,
            caster,
            anchor_ent,
        )
    });
    if let Some(started) = anchor.active_fx {
        commands.entity(started).insert(anchor.points.clone());
    }
    // A tuning is made to go on any hilt.
    anchor.tuning_fx =
        files
            .zip(anchor.tuning.as_ref())
            .and_then(|((install, hue_table), tuning)| {
                fx::spawn_weapon_fx(
                    commands,
                    install,
                    hue_table,
                    tuning,
                    anchor.hue_name.as_deref(),
                    &params,
                    caster,
                    anchor_ent,
                )
            });
    if let Some(started) = anchor.tuning_fx {
        commands.entity(started).insert(fx::WeaponPoints {
            other_hilt: false,
            ..anchor.points.clone()
        });
    }
    true
}

/// Turns the effects of a body's weapons on or off, the blades and the glowing
/// parts of guns alike, and starts and stops the hum of a lightsaber with its
/// blade. `hidden` is whether the body is hidden. The shots of a gun have
/// effects of their own, which this does not touch.
#[allow(clippy::too_many_arguments)]
fn drive_blades(
    commands: &mut Commands,
    files: Option<WeaponFxFiles>,
    mut sounds: Option<&mut driven::CombatSoundQueue>,
    anchors: &mut BladeAnchors,
    body: &SkinnedBody,
    on: bool,
    for_show: bool,
    hidden: bool,
    caster: EntityId,
    at: Vec3,
) {
    for piece in body.melee_pieces.iter().chain(&body.ranged_pieces) {
        let Ok((mut anchor, own, inherited)) = anchors.get_mut(*piece) else {
            continue;
        };
        let hidden = hidden || matches!(own, Some(Visibility::Hidden));
        let changed = drive_weapon_fx(
            commands,
            files,
            *piece,
            &mut anchor,
            on,
            for_show,
            hidden,
            inherited.is_none_or(|v| v.get()),
            caster,
        );
        if !changed || anchor.hand != "RIGHT" || !anchor.saber || caster == EntityId(0) {
            continue;
        }
        let Some(queue) = sounds.as_deref_mut() else {
            continue;
        };
        queue.0.push(if anchor.lit {
            driven::CombatSoundEvent::start_loop(
                caster,
                driven::LoopKind::SaberHum,
                swtor_combat_data::combat_audio::SABER_ACTIVE_LOOP,
                at,
                0.35,
            )
        } else {
            driven::CombatSoundEvent::stop_loop(caster, driven::LoopKind::SaberHum)
        });
    }
}

/// Stops the hum of a lit lightsaber whose body is gone. A body that is
/// despawned or dressed again takes its anchors with it, so the other systems
/// can no longer put its blade out. This runs after them, so it knows of every
/// blade lit in this frame. A new body that is lit for the same unit has
/// already put its own hum in the place of the old one.
pub fn end_hums_of_gone_bodies(
    mut humming: Local<std::collections::HashMap<Entity, EntityId>>,
    bodies: Query<(Entity, &SkinnedBody, &fx::FxId)>,
    anchors: Query<&driven::WeaponFxAnchor>,
    mut combat_sounds: Option<ResMut<driven::CombatSoundQueue>>,
) {
    let mut gone: Vec<EntityId> = Vec::new();
    humming.retain(|body, who| {
        let there = bodies.contains(*body);
        if !there {
            gone.push(*who);
        }
        there
    });
    for (entity, body, who) in &bodies {
        let lit = body
            .melee_pieces
            .iter()
            .filter_map(|piece| anchors.get(*piece).ok())
            .any(|anchor| anchor.lit && anchor.saber && anchor.hand == "RIGHT");
        if lit {
            humming.insert(entity, who.0);
        } else {
            humming.remove(&entity);
        }
    }
    let Some(queue) = combat_sounds.as_deref_mut() else {
        return;
    };
    for who in gone {
        if !humming.values().any(|other| *other == who) {
            queue.0.push(driven::CombatSoundEvent::stop_loop(
                who,
                driven::LoopKind::SaberHum,
            ));
        }
    }
}

/// The bodies whose weapon the open conversation has drawn.
#[derive(Default)]
pub struct SceneWeapons {
    conversation: Option<String>,
    drawn: Vec<(Entity, SceneActor)>,
}

/// What tells that a new body stands for the same actor as an old one.
#[derive(PartialEq)]
enum SceneActor {
    Unit(EntityId),
    Npc(String),
}

impl SceneActor {
    fn of(body: &SkinnedBody, unit: Option<&Body>) -> Option<Self> {
        match unit {
            Some(unit) => Some(Self::Unit(unit.0)),
            None => body.spawner.clone().map(Self::Npc),
        }
    }
}

/// Keeps [`SkinnedBody::weapon_drawn`] to what the open conversation asked for.
///
/// Outside a conversation it is false on every body. A conversation can open
/// after the cutscene stage of a frame has run, and [`holster_weapons`] would
/// otherwise light every saber for that one frame.
///
/// A body that is dressed again during a conversation keeps the weapon its
/// old body had drawn. A body of the same name does not take it over while the
/// old one still stands, because the soldiers of a crowd share one name.
pub fn keep_scene_weapons(
    game: Res<Game>,
    mut scene: Local<SceneWeapons>,
    mut bodies: Query<(Entity, &mut SkinnedBody, Option<&Body>)>,
) {
    let scene = &mut *scene;
    let talk = game.talk.as_ref().map(|t| t.name.as_str());
    if scene.conversation.as_deref() != talk {
        scene.conversation = talk.map(str::to_string);
        scene.drawn.clear();
    }
    if talk.is_none() {
        for (_, mut body, _) in &mut bodies {
            if body.weapon_drawn {
                body.weapon_drawn = false;
            }
        }
        return;
    }
    if !scene.drawn.is_empty() {
        let mut alive: Vec<bool> = scene
            .drawn
            .iter()
            .map(|(entity, _)| bodies.contains(*entity))
            .collect();
        for (entity, mut body, unit) in &mut bodies {
            if !body.is_added() || body.weapon_drawn {
                continue;
            }
            let Some(actor) = SceneActor::of(&body, unit) else {
                continue;
            };
            let old = (0..alive.len()).find(|&i| !alive[i] && scene.drawn[i].1 == actor);
            if let Some(i) = old {
                scene.drawn[i].0 = entity;
                alive[i] = true;
                body.weapon_drawn = true;
            }
        }
        // The scene has put these away again.
        scene.drawn.retain(|(entity, _)| {
            !bodies
                .get(*entity)
                .is_ok_and(|(_, body, _)| !body.weapon_drawn)
        });
    }
    for (entity, body, unit) in &bodies {
        if body.weapon_drawn
            && !scene.drawn.iter().any(|(known, _)| *known == entity)
            && let Some(actor) = SceneActor::of(body, unit)
        {
            scene.drawn.push((entity, actor));
        }
    }
}

/// Whether a driven body's lightsaber blades should be lit right now.
///
/// Outside a conversation, `DrawnForShow` (such as on the character creator's
/// Origin page) keeps the blades lit alongside the combat stance.
fn driven_saber_lit(stance: swtor_world::clipset::Stance, dead: bool, for_show: bool) -> bool {
    for_show || (matches!(stance, swtor_world::clipset::Stance::Combat(_)) && !dead)
}

/// Whether `holster_weapons` owns weapon FX and stowing for this body.
///
/// Driven bodies outside conversations are owned exclusively by `stow_weapons`
/// and `saber_blades` so the two systems never fight over `DrawnForShow`.
fn holster_owns_body(fights: bool, talking: bool) -> bool {
    !fights || talking
}

/// Drives a body's weapon `.fxspec` (such as `all_lightsaber_dynamic`) on
/// combat draw and stow. Conversations keep their own weapon handling. A body
/// that is hidden in the middle of a fight has no blade until it is shown.
pub fn saber_blades(
    mut commands: Commands,
    game: Res<Game>,
    install: Option<Res<SharedInstall>>,
    mut combat_sounds: Option<ResMut<driven::CombatSoundQueue>>,
    bodies: Query<(
        &SkinnedBody,
        Option<&fx::FxId>,
        &driven::Driven,
        Option<&Visibility>,
        Has<DrawnForShow>,
        &GlobalTransform,
        Option<&placed_idle::IdleWeapon>,
    )>,
    mut anchors: BladeAnchors,
) {
    if game.talk.is_some() {
        return;
    }
    let files = install.as_ref().map(|i| (&*i.0, fx::hue_table(&i.0)));
    for (body, fx_id, d, shown, for_show, xf, idle) in &bodies {
        drive_blades(
            &mut commands,
            files,
            combat_sounds.as_deref_mut(),
            &mut anchors,
            body,
            idle.is_some_and(|w| w.held())
                || driven_saber_lit(d.driver.stance(), d.driver.dead(), for_show),
            for_show,
            matches!(shown, Some(Visibility::Hidden)),
            fx_id.map_or(EntityId(0), |f| f.0),
            xf.translation(),
        );
    }
}

/// Moves a driven body's weapon between its hands and its sockets: in hand
/// in the combat stance, on the hip or back otherwise. Putting it away waits
/// [`driven::STOW_DELAY`] so the sheathe clip's hand reaches the socket
/// first. Conversations keep their own weapon handling, and
/// A body showing its weapons drawn and lit whatever it is doing, as the
/// character creator's Origin page shows a style.
#[derive(Component)]
pub struct DrawnForShow;

/// `OPENHERO_STOW=0` keeps every weapon in hand.
pub fn stow_weapons(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    mut bodies: Query<(
        &mut SkinnedBody,
        &driven::Driven,
        Has<DrawnForShow>,
        Option<&placed_idle::IdleWeapon>,
    )>,
) {
    static STOW_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if game.talk.is_some()
        || *STOW_OFF.get_or_init(|| std::env::var("OPENHERO_STOW").is_ok_and(|v| v == "0"))
    {
        return;
    }
    for (mut body, d, shown, idle) in &mut bodies {
        if body.weapon_homes.is_empty() {
            continue;
        }
        let in_hand = shown
            || idle.is_some_and(|w| w.held())
            || (matches!(d.driver.stance(), swtor_world::clipset::Stance::Combat(_))
                && !d.driver.dead());
        let want_stowed = !in_hand;
        if want_stowed == body.stowed {
            body.stow_wait = driven::STOW_DELAY;
            continue;
        }
        if want_stowed {
            body.stow_wait -= time.delta_secs();
            if body.stow_wait > 0.0 {
                continue;
            }
        }
        for (piece, hand, socket) in body.weapon_homes.clone() {
            let parent = if want_stowed { socket } else { hand };
            commands.entity(parent).add_child(piece);
        }
        body.stowed = want_stowed;
        body.stow_wait = driven::STOW_DELAY;
    }
}

/// Holsters weapons the way the game does outside a fight: an NPC that does
/// not fight keeps its weapon on its hip or back, and in a conversation every
/// actor does unless the scene's `Equip Weapon` draws it
/// ([`SkinnedBody::weapon_drawn`], which a scene starts false). A saber
/// lights only in hand. An idle the area gives an NPC can hold the weapon too
/// ([`placed_idle::IdleWeapon`]). Derrin Weller greeted the Knight with a lit saber.
///
/// A hidden actor has no blade. The scene can hide an actor or only its
/// weapon, and the blade comes back when both are shown.
pub fn holster_weapons(
    mut commands: Commands,
    game: Res<Game>,
    install: Option<Res<SharedInstall>>,
    mut combat_sounds: Option<ResMut<driven::CombatSoundQueue>>,
    mut bodies: Query<(
        &mut SkinnedBody,
        Option<&fx::FxId>,
        Has<driven::Driven>,
        &Visibility,
        Has<DrawnForShow>,
        &GlobalTransform,
        Option<&placed_idle::IdleWeapon>,
    )>,
    mut anchors: BladeAnchors,
) {
    let talking = game.talk.is_some();
    let files = install.as_ref().map(|i| (&*i.0, fx::hue_table(&i.0)));
    for (mut body, fx_id, fights, shown, for_show, xf, idle) in &mut bodies {
        if !holster_owns_body(fights, talking) {
            continue;
        }
        let in_hand = for_show || idle.is_some_and(|w| w.held()) || (talking && body.weapon_drawn);
        let want_stowed = !in_hand;
        if !body.weapon_homes.is_empty() && want_stowed != body.stowed {
            for (piece, hand, socket) in body.weapon_homes.clone() {
                commands
                    .entity(if want_stowed { socket } else { hand })
                    .add_child(piece);
            }
            body.stowed = want_stowed;
        }
        drive_blades(
            &mut commands,
            files,
            combat_sounds.as_deref_mut(),
            &mut anchors,
            &body,
            in_hand,
            for_show,
            matches!(shown, Visibility::Hidden),
            fx_id.map_or(EntityId(0), |f| f.0),
            xf.translation(),
        );
    }
}

pub fn spin(time: Res<Time>, mut shown: Query<&mut Transform, With<Spin>>) {
    for mut t in &mut shown {
        t.rotate_y(time.delta_secs() * 0.6);
    }
}

/// `OPENHERO_HITCHES=1` logs each clip read and each slow frame, which is
/// how a stall is found rather than guessed at.
pub fn hitch_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_HITCHES").is_ok_and(|v| v == "1"))
}

/// A placeable clip from another rig's folder (`AnimNetworkPrefix`) takes
/// this skeleton's rest turns ([`swtor_world::retarget::swap_rest`]). The
/// folder's own skeleton is `<folder>_skeleton.gr2` beside the specs.
fn swap_placeable_rest(
    install: &tor_vfs::Install,
    library: Option<&str>,
    clip: &mut fmt_swtor::jba::Jba,
    skeleton: &fmt_swtor::gr2::Model,
    map: &[Option<usize>],
) {
    let Some(leaf) = library
        .filter(|l| l.contains("/placeable/"))
        .and_then(|l| l.trim_end_matches('/').rsplit('/').next())
    else {
        return;
    };
    let path = format!("/resources/art/dynamic/spec/{leaf}_skeleton.gr2");
    let Some(Ok(bytes)) = install.read(&path) else {
        return;
    };
    let Ok(source) = fmt_swtor::gr2::read(&bytes) else {
        return;
    };
    swtor_world::retarget::swap_rest(clip, &source, skeleton, map);
}

#[cfg(all(test, unix))]
mod m3_alloc_guard {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    unsafe extern "C" {
        fn pthread_self() -> usize;
    }

    struct CountingAlloc;

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static OWNER_TID: AtomicU64 = AtomicU64::new(0);
    static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
    static REALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[global_allocator]
    static GLOBAL: CountingAlloc = CountingAlloc;

    #[inline]
    fn is_tracked() -> bool {
        if !ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        // SAFETY: `pthread_self` reads the OS thread ID without TLS lazy init or allocation.
        let tid = unsafe { pthread_self() as u64 };
        OWNER_TID.load(Ordering::Relaxed) == tid
    }

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if is_tracked() {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if is_tracked() {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            if is_tracked() {
                REALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            unsafe { System.realloc(ptr, layout, new_size) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    pub struct Scope {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Scope {
        pub fn start() -> Self {
            let guard = TEST_LOCK.lock().unwrap();
            ALLOC_COUNT.store(0, Ordering::SeqCst);
            REALLOC_COUNT.store(0, Ordering::SeqCst);
            let tid = unsafe { pthread_self() as u64 };
            OWNER_TID.store(tid, Ordering::SeqCst);
            ACTIVE.store(true, Ordering::SeqCst);
            Self { _guard: guard }
        }

        pub fn counts(&self) -> (usize, usize) {
            (
                ALLOC_COUNT.load(Ordering::SeqCst),
                REALLOC_COUNT.load(Ordering::SeqCst),
            )
        }
    }

    impl Drop for Scope {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod m3_tests {
    use super::*;
    use fmt_swtor::gr2::{Bone, Kind, Mat4, Mesh as GMesh, Model, Vertex};
    use fmt_swtor::jba::{BoneKeys, Jba, RootMotion};
    use fmt_swtor::math::{Quat as JQuat, V3};

    const ID: Mat4 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    fn make_skeleton_20() -> Model {
        let bone = |name: &str, parent: Option<u32>, y: f32| {
            let mut local = ID;
            local[3][1] = y;
            Bone {
                name: name.into(),
                parent,
                local,
                inverse_bind: ID,
            }
        };
        Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None, 0.0),                 // 0
                bone("Pelvis", Some(0), 0.1),            // 1
                bone("RootSpine", Some(0), 0.05),        // 2
                bone("Chest", Some(2), 0.04),            // 3
                bone("Neck", Some(3), 0.03),             // 4
                bone("Neck1", Some(4), 0.02),            // 5
                bone("Head", Some(5), 0.02),             // 6
                bone("RightWeapon", Some(3), 0.01),      // 7
                bone("LeftWeapon", Some(3), 0.01),       // 8
                bone("socket_saber_left", Some(1), 0.0), // 9
                bone("Bip01", Some(0), 0.0),             // 10
                bone("fx_hand", Some(7), 0.01),          // 11
                bone("vfx_chest", Some(3), 0.01),        // 12
                bone("fc_unused_0", Some(6), 0.005),     // 13
                bone("fc_unused_1", Some(6), 0.005),     // 14
                bone("fc_unused_2", Some(6), 0.005),     // 15
                bone("fc_unused_3", Some(6), 0.005),     // 16
                bone("helper_twist_0", Some(3), 0.01),   // 17
                bone("helper_twist_1", Some(3), 0.01),   // 18
                bone("helper_twist_2", Some(3), 0.01),   // 19
            ],
            attachments: vec![],
        }
    }

    fn make_clip(length: f32, yaw_a: f32, yaw_b: f32) -> std::sync::Arc<Jba> {
        let track = |name: &str, ya: f32, yb: f32| BoneKeys {
            name: Some(name.into()),
            decoding: Default::default(),
            rotations: vec![
                JQuat::from_axis_degrees(V3::Z, ya),
                JQuat::from_axis_degrees(V3::Z, yb),
            ],
            translations: vec![V3::new(0.0, 0.0, 100.0), V3::new(5.0, 0.0, 110.0)],
            moves: true,
        };
        std::sync::Arc::new(Jba {
            length,
            fps: 1.0 / length.max(0.01),
            frames: 2,
            bones: vec![
                track("Pelvis", yaw_a, yaw_b),
                track("RootSpine", yaw_a * 0.5, yaw_b * 0.5),
                track("Chest", -yaw_a, yaw_b),
                track("Neck", 0.0, yaw_b * 0.3),
                track("Head", yaw_a * 0.2, -yaw_b * 0.2),
            ],
            root_motion: RootMotion::default(),
        })
    }

    fn make_animation_set(skeleton: Model) -> std::sync::Arc<AnimationSet> {
        let compiled = std::sync::Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
        let idle = make_clip(1.0, 0.0, 10.0);
        let walk = make_clip(0.8, -15.0, 20.0);
        let idle_bone = viewer::model::match_bones(&skeleton, &idle);
        let walk_bone = viewer::model::match_bones(&skeleton, &walk);
        let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
            &skeleton, &idle, &idle_bone, 0.0,
        ));
        let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
        std::sync::Arc::new(AnimationSet {
            folder: "test_rig".into(),
            rig: "test_rig".into(),
            anim_path: None,
            actions: None,
            skeleton: std::sync::Arc::new(skeleton),
            compiled,
            idle: idle.clone(),
            walk: walk.clone(),
            run: walk.clone(),
            walk_back: walk.clone(),
            run_back: walk,
            idle_bone,
            walk_bone: walk_bone.clone(),
            run_bone: walk_bone.clone(),
            walk_back_bone: walk_bone.clone(),
            run_back_bone: walk_bone,
            rest_joint_transforms,
            base_inverse_binds,
        })
    }

    /// A garment built from its attachments draws them: only the speck that
    /// stands for its model is left out.
    #[test]
    fn an_anchor_model_draws_nothing_and_its_attachment_does() {
        let set = make_animation_set(make_skeleton_20());
        let model = |name: &str| Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: name.into(),
                vertex_size: 24,
                vertices: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]
                    .map(|[x, y]| Vertex {
                        position: [x, y, 0.0],
                        weights: [1.0, 0.0, 0.0, 0.0],
                        ..Default::default()
                    })
                    .to_vec(),
                indices: vec![0, 1, 2],
                pieces: vec![],
                bones: vec!["Chest".into()],
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let pieces = |name: &str| {
            prepared_piece_meshes(&model(name), &set, &std::collections::HashMap::new()).len()
        };
        assert_eq!(pieces("chest_invisible_bfa_archetype"), 0);
        assert_eq!(pieces("chest_invisible_bfa_light_ss_mtx20_body"), 1);
        assert_eq!(pieces("chest_capetight_bfa_archetype"), 1);
    }

    #[test]
    fn piece_mesh_has_no_skin_and_attach_outfit_reduces_joints_with_global_transform() {
        let skeleton = make_skeleton_20();
        let skel_len = skeleton.skeleton.len();
        let set = make_animation_set(skeleton);

        // Weighted quad referencing ONLY Root (0) and Chest (3).
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            bones: [0, 1, 0, 0],
            weights: [0.6, 0.4, 0.0, 0.0],
            ..Default::default()
        };
        let model = Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "chest_piece".into(),
                vertex_size: 24,
                vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)],
                indices: vec![0, 1, 2, 0, 2, 3],
                pieces: vec![],
                bones: vec!["Root".into(), "Chest".into()],
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };

        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();

        let cloth_at = std::collections::HashMap::new();
        let piece_meshes = world.resource_scope(|_, mut meshes: Mut<Assets<Mesh>>| {
            skinned_pieces(&model, &set, &mut meshes, &cloth_at)
        });
        assert_eq!(piece_meshes.len(), 1);
        assert!(piece_meshes[0].has_skin);
        assert_eq!(piece_meshes[0].used_bones, vec![0, 3]);
        // PieceMesh has no CPU Skin field (only Handle<Mesh>, bool, Option<u32>, Vec<u16>, Option<(u32, u32)>).
        assert!(
            std::mem::size_of::<PieceMesh>() <= 72,
            "PieceMesh unexpectedly large: {}",
            std::mem::size_of::<PieceMesh>()
        );

        let mat = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let outfit = OutfitAssets {
            parts: vec![OutfitPart {
                slot: "chest".into(),
                pieces: vec![OutfitPiece {
                    weapon_fx: None,
                    mesh: Some(piece_meshes[0].mesh.clone()),
                    has_skin: piece_meshes[0].has_skin,
                    used_bones: piece_meshes[0].used_bones.clone(),
                    lod: piece_meshes[0].lod,
                    material: mat,
                    is_eye: false,
                    shader: None,
                    palette: None,
                    transform: Transform::IDENTITY,
                }],
                weapon: None,
                on_back: false,
                stow: None,
                muzzle: None,
                weapon_attachments: Vec::new(),
                weapon_color: None,
            }],
            notes: vec![],
            cloth: vec![],
            cloth_inverse_binds: vec![ID, ID],
        };
        let cloth_count = outfit.cloth_inverse_binds.len();

        let root = world
            .spawn((Transform::IDENTITY, Visibility::Inherited))
            .id();
        {
            let mut commands = world.commands();
            attach_outfit(&mut commands, &set, root, outfit, false, ("bmn", None));
        }
        world.flush();

        let mut bind_schedule = Schedule::default();
        bind_schedule.add_systems(bind_skins);
        bind_schedule.run(&mut world);
        world.flush();

        let body = world.get::<SkinnedBody>(root).unwrap();
        assert_eq!(body.joints.len(), skel_len + cloth_count);
        assert!(
            body.active_joints.len() < skel_len,
            "expected fewer active joints than {skel_len}, got {}",
            body.active_joints.len()
        );
        // Unreferenced helper/facial slots (13..20) return None from joint(idx),
        // while kept attachment/weapon/weighted bones return Some(entity).
        for idx in 13..20 {
            assert!(
                body.joint(idx).is_none(),
                "helper bone {idx} should be unspawned"
            );
        }
        for idx in [0, 1, 3, 6, 7, 8, 9, 10, 11, 12, skel_len, skel_len + 1] {
            assert!(
                body.joint(idx).is_some(),
                "required bone {idx} must be spawned"
            );
        }

        // Every entity in SkinnedMesh.joints must be valid and possess GlobalTransform.
        assert_eq!(body.pieces.len(), 1);
        let skinned_mesh = world
            .get::<bevy::mesh::skinning::SkinnedMesh>(body.pieces[0])
            .expect("bind_skins must attach SkinnedMesh");
        assert_eq!(skinned_mesh.joints.len(), skel_len + cloth_count);
        for (idx, &joint_entity) in skinned_mesh.joints.iter().enumerate() {
            assert_ne!(
                joint_entity,
                Entity::PLACEHOLDER,
                "slot {idx} is placeholder"
            );
            assert!(
                world.get::<GlobalTransform>(joint_entity).is_some(),
                "slot {idx} missing GlobalTransform"
            );
        }
    }

    #[test]
    fn pose_scratch_and_driven_apply_parity_and_zero_alloc() {
        let skeleton = make_skeleton_20();
        let set = make_animation_set(skeleton);
        let weights = [0.6, 0.4, 0.0, 0.0, 0.0];
        let phase = 0.37;
        let aim = 0.28;
        let look_at = Some((0.22, -0.1));
        let face_keys = vec![fmt_swtor::facefx::SkeletonKey {
            name: "fc_unused_0".into(),
            turn: JQuat::from_axis_degrees(V3::X, 15.0),
            place: V3::new(0.0, 0.01, 0.0),
            weight: 1.0,
        }];

        // Parity: pose_blended_local + finish_local_pose vs PoseScratch *_into.
        let ref_local = pose_blended_local(&set, &weights, phase);
        let (ref_places, ref_world) = finish_local_pose(
            &set.skeleton,
            ref_local,
            aim,
            look_at,
            Some((&face_keys, 0.75)),
        );
        let mut scratch = viewer::model::PoseScratch::default();
        pose_blended_local_into(&set, &weights, phase, &mut scratch);
        finish_local_pose_into(
            &set.compiled,
            &set.skeleton,
            &mut scratch,
            aim,
            look_at,
            Some((&face_keys, 0.75)),
            true,
        );
        assert_eq!(scratch.places.len(), ref_places.len());
        for (a, b) in scratch.places.iter().zip(&ref_places) {
            assert!((a.translation - b.translation).length() < 1e-5);
            let qa = Vec4::from(a.rotation);
            let qb = Vec4::from(b.rotation);
            assert!(2.0 * (qa - qb).length().min((qa + qb).length()) < 1e-5);
        }
        for (a, b) in scratch.world.iter().zip(&ref_world) {
            for r in 0..4 {
                for c in 0..4 {
                    assert!((a[r][c] - b[r][c]).abs() < 1e-5);
                }
            }
        }

        // Driven::apply parity and zero-alloc check.
        let tmp = std::env::temp_dir().join(format!("openhero-m3-alloc-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&tmp).unwrap();

        let attack_clip = make_clip(1.2, 25.0, -30.0);
        let upper_clip = make_clip(0.9, -10.0, 15.0);
        let attack_bones = viewer::model::match_bones(&set.skeleton, &attack_clip);
        let upper_bones = viewer::model::match_bones(&set.skeleton, &upper_clip);
        let mut bank = driven::ClipBank::default();
        bank.insert_test_clip(
            &set.folder,
            &set.skeleton,
            "attack",
            driven::Loaded {
                clip: (*attack_clip).clone(),
                bones: attack_bones.clone(),
                strike: None,
                fires: vec![],
                events: vec![],
            },
        );
        bank.insert_test_clip(
            &set.folder,
            &set.skeleton,
            "wave",
            driven::Loaded {
                clip: (*upper_clip).clone(),
                bones: upper_bones.clone(),
                strike: None,
                fires: vec![],
                events: vec![],
            },
        );

        let mut d = driven::Driven::new_for_test(&set, swtor_world::clipset::Weapon::Saber, 1);
        d.pose = Some(swtor_physics::driver::Pose {
            stance: swtor_world::clipset::Stance::Normal,
            turn: None,
            full_prev: None,
            full: Some(swtor_physics::driver::Play {
                clip: "attack".into(),
                time: 0.4,
                looped: false,
                weight: 0.65,
            }),
            upper_prev: None,
            upper: Some(swtor_physics::driver::Play {
                clip: "wave".into(),
                time: 0.25,
                looped: false,
                weight: 0.5,
            }),
            locked: false,
            ragdoll: None,
            ik: Default::default(),
            facial: Default::default(),
            blend_speed: 1.0,
        });

        let mut ref_driven = pose_blended_local(&set, &weights, phase);
        let sampled_full =
            viewer::model::sample_local(&set.skeleton, &attack_clip, &attack_bones, 0.4);
        viewer::blend::blend_local_masked(&mut ref_driven, &sampled_full, 0.65, None);
        let sampled_upper =
            viewer::model::sample_local(&set.skeleton, &upper_clip, &upper_bones, 0.25);
        let upper_mask = viewer::blend::BoneMask::UpperBody.resolve(&set.skeleton);
        viewer::blend::blend_local_masked(
            &mut ref_driven,
            &sampled_upper,
            0.5,
            upper_mask.as_deref(),
        );

        let mut test_driven = pose_blended_local(&set, &weights, phase);
        d.apply(&mut test_driven, &mut bank, &install, &set);
        for (a, b) in test_driven.iter().zip(&ref_driven) {
            assert!((a.translation - b.translation).length() < 1e-5);
            let qa = Vec4::from(a.rotation);
            let qb = Vec4::from(b.rotation);
            assert!(2.0 * (qa - qb).length().min((qa + qb).length()) < 1e-5);
        }

        // Warm up scratch buffers on `d` and `scratch`.
        pose_blended_local_into(&set, &weights, phase, &mut scratch);
        d.apply(&mut scratch.local, &mut bank, &install, &set);
        finish_local_pose_into(
            &set.compiled,
            &set.skeleton,
            &mut scratch,
            aim,
            look_at,
            Some((&face_keys, 0.75)),
            true,
        );

        #[cfg(unix)]
        {
            let scope = m3_alloc_guard::Scope::start();
            for step in 0..10 {
                let p = (phase + step as f32 * 0.05) % 1.0;
                pose_blended_local_into(&set, &weights, p, &mut scratch);
                d.apply(&mut scratch.local, &mut bank, &install, &set);
                finish_local_pose_into(
                    &set.compiled,
                    &set.skeleton,
                    &mut scratch,
                    aim,
                    look_at,
                    Some((&face_keys, 0.75)),
                    true,
                );
            }
            let (allocs, reallocs) = scope.counts();
            assert_eq!(
                allocs, 0,
                "expected zero allocs in pose+Driven::apply, got {allocs}"
            );
            assert_eq!(
                reallocs, 0,
                "expected zero reallocs in pose+Driven::apply, got {reallocs}"
            );
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore]
    fn verify_body_type_walk_pose() {
        let root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(root).expect("open SWTOR install");
        let clip_names = cached_clip_names(&install);
        let weights = locomotion_weights((0.0, 1.0), 0.0, false);
        let mut scratch = viewer::model::PoseScratch::default();

        for bt in ["bfa", "bfn", "bfs", "bma", "bmn", "bms"] {
            let set = body_type_set(&install, clip_names, bt).expect("body_type_set");
            assert!(
                set.walk.length > 0.1,
                "{bt}: walk clip too short ({:.3}s)",
                set.walk.length
            );
            let matched = set.walk_bone.iter().flatten().count();
            assert!(matched > 50, "{bt}: too few walk bones matched ({matched})");

            pose_blended_local_into(&set, &weights, 0.0, &mut scratch);
            finish_local_pose_into(
                &set.compiled,
                &set.skeleton,
                &mut scratch,
                0.0,
                None,
                None,
                false,
            );
            let places_a = scratch.places.clone();

            pose_blended_local_into(&set, &weights, 0.5, &mut scratch);
            finish_local_pose_into(
                &set.compiled,
                &set.skeleton,
                &mut scratch,
                0.0,
                None,
                None,
                false,
            );
            let places_b = &scratch.places;

            let mut max_rot_deg = 0.0f32;
            let mut max_trans_m = 0.0f32;
            for (a, b) in places_a.iter().zip(places_b.iter()) {
                let deg = a.rotation.angle_between(b.rotation).to_degrees();
                if deg > max_rot_deg {
                    max_rot_deg = deg;
                }
                let dist = a.translation.distance(b.translation);
                if dist > max_trans_m {
                    max_trans_m = dist;
                }
            }
            println!(
                "  {bt}: folder={} walk_len={:.3}s matched={matched}/{} max_rot_deg={max_rot_deg:.1} max_trans_m={max_trans_m:.3}",
                set.folder,
                set.walk.length,
                set.walk_bone.len(),
            );
            assert!(
                max_rot_deg > 10.0,
                "{bt}: walk pose barely moves between phase 0.0 and 0.5 (max_rot_deg={max_rot_deg:.2})"
            );
        }
    }
}

#[cfg(test)]
mod m1_tests {
    use super::*;
    use fmt_swtor::clo::{Cloth, ClothBone, Edge, Particle, fnv1a_lower};
    use fmt_swtor::gr2::{Attachment, Bone, Kind, Mat4, Mesh as GMesh, Model, Piece, Vertex};
    use fmt_swtor::jba::{BoneKeys, Jba, RootMotion};
    use fmt_swtor::math::{Quat as JQuat, V3};
    use viewer::appearance::{FaceLayers, Outfit, Part, WeaponMeshes};
    use viewer::model::{Spawner, SpawnerKind};

    const ID: Mat4 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    fn make_test_skeleton() -> Model {
        let bone = |name: &str, parent: Option<u32>, y: f32| {
            let mut local = ID;
            local[3][1] = y;
            Bone {
                name: name.into(),
                parent,
                local,
                inverse_bind: ID,
            }
        };
        Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None, 0.0),                 // 0
                bone("Pelvis", Some(0), 0.1),            // 1
                bone("RootSpine", Some(0), 0.05),        // 2
                bone("Chest", Some(2), 0.04),            // 3
                bone("RightCollar", Some(3), 0.02),      // 4
                bone("Neck", Some(3), 0.03),             // 5
                bone("Neck1", Some(5), 0.02),            // 6
                bone("Head", Some(6), 0.02),             // 7
                bone("RightWeapon", Some(3), 0.01),      // 8
                bone("LeftWeapon", Some(3), 0.01),       // 9
                bone("socket_saber_left", Some(1), 0.0), // 10
                bone("Bip01", Some(0), 0.0),             // 11
                bone("fx_hand", Some(8), 0.01),          // 12
                bone("vfx_chest", Some(3), 0.01),        // 13
                bone("fc_unused_0", Some(7), 0.005),     // 14
                bone("fc_unused_1", Some(7), 0.005),     // 15
                bone("helper_twist_0", Some(3), 0.01),   // 16
                bone("helper_twist_1", Some(3), 0.01),   // 17
                bone("helper_twist_2", Some(3), 0.01),   // 18
                bone("helper_twist_3", Some(3), 0.01),   // 19
            ],
            attachments: vec![],
        }
    }

    fn make_test_animation_set(skeleton: Model) -> std::sync::Arc<AnimationSet> {
        let compiled = std::sync::Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
        let track = |name: &str, ya: f32, yb: f32| BoneKeys {
            name: Some(name.into()),
            decoding: Default::default(),
            rotations: vec![
                JQuat::from_axis_degrees(V3::Z, ya),
                JQuat::from_axis_degrees(V3::Z, yb),
            ],
            translations: vec![V3::new(0.0, 0.0, 100.0), V3::new(5.0, 0.0, 110.0)],
            moves: true,
        };
        let idle = std::sync::Arc::new(Jba {
            length: 1.0,
            fps: 1.0,
            frames: 2,
            bones: vec![
                track("Pelvis", 0.0, 10.0),
                track("Chest", 5.0, -5.0),
                track("Neck1", 2.0, -2.0),
                track("Head", -3.0, 3.0),
            ],
            root_motion: RootMotion::default(),
        });
        let walk = idle.clone();
        let idle_bone = viewer::model::match_bones(&skeleton, &idle);
        let walk_bone = viewer::model::match_bones(&skeleton, &walk);
        let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
            &skeleton, &idle, &idle_bone, 0.0,
        ));
        let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
        std::sync::Arc::new(AnimationSet {
            folder: "bmnnew".into(),
            rig: "bmnnew".into(),
            anim_path: None,
            actions: None,
            skeleton: std::sync::Arc::new(skeleton),
            compiled,
            idle: idle.clone(),
            walk: walk.clone(),
            run: walk.clone(),
            walk_back: walk.clone(),
            run_back: walk,
            idle_bone,
            walk_bone: walk_bone.clone(),
            run_bone: walk_bone.clone(),
            walk_back_bone: walk_bone.clone(),
            run_back_bone: walk_bone,
            rest_joint_transforms,
            base_inverse_binds,
        })
    }

    #[test]
    fn aim_twist_counter_rotates_in_action_mode() {
        let mut g = make_test_game();
        g.world = sim::demo::demo_world().0;
        g.facing = 0.4;
        g.loco_bearing = 0.8;
        g.body_yaw = g.facing + g.loco_bearing;
        g.rig.mode = play::camera::Mode::Action;
        g.rig.yaw = g.facing;
        assert!((aim_twist(&g) - 0.8).abs() < 1e-5);
        // In the first person view the other styles do the same.
        g.rig.mode = play::camera::Mode::Classic;
        assert_eq!(aim_twist(&g), 0.0);
        g.rig.into_head = 1.0;
        assert!((aim_twist(&g) - 0.8).abs() < 1e-5);
        g.rig.into_head = 0.0;
        g.rig.mode = play::camera::Mode::Action;
        // An enemy who is only near the crosshair changes nothing.
        set_target(&mut g, EntityId(10));
        g.soft.current = Some(EntityId(10));
        assert_eq!(chosen_target(&g), None);
        assert!((aim_twist(&g) - 0.8).abs() < 1e-5);
    }

    #[test]
    fn a_gun_aimed_by_hand_follows_the_camera_and_not_the_target() {
        let mut g = make_test_game();
        g.world = sim::demo::demo_world().0;
        g.rig.mode = play::camera::Mode::Action;
        g.rig.yaw = 0.3;
        g.body_yaw = 0.1;
        let foe = g.world.units.iter().find(|u| u.id != PLAYER).unwrap().id;
        g.soft.current = Some(foe);
        g.soft.locked = true;
        let me = g.world.units.iter_mut().find(|u| u.id == PLAYER).unwrap();
        me.target = Some(foe);
        me.aiming = true;
        // The chest turns by the 0.2 between the body and the camera.
        assert!((aim_twist(&g) + 0.2).abs() < 1e-5);
    }

    fn set_target(g: &mut Game, target: EntityId) {
        let me = g.world.units.iter_mut().find(|u| u.id == PLAYER).unwrap();
        me.target = Some(target);
    }

    #[test]
    fn head_and_chest_turn_only_to_a_target_the_player_chose() {
        let mut g = make_test_game();
        g.world = sim::demo::demo_world().0;
        // This enemy stands to the player's right, at a yaw of 1.25.
        let foe = EntityId(13);
        set_target(&mut g, foe);
        g.soft.current = Some(foe);
        g.rig.mode = play::camera::Mode::Action;
        g.rig.yaw = 0.1;
        assert_eq!(chosen_target(&g), None);
        assert!((aim_twist(&g) + 0.1).abs() < 1e-5);
        g.soft.locked = true;
        assert_eq!(chosen_target(&g), Some(foe));
        let locked = aim_twist(&g);
        assert!(locked < -0.2, "{locked}");
        // In the classic camera the player's own target counts.
        g.rig.mode = play::camera::Mode::Classic;
        g.soft.current = None;
        g.soft.locked = false;
        assert_eq!(chosen_target(&g), Some(foe));
        assert_eq!(aim_twist(&g), locked);
        // A dead target and the player themselves do not.
        let unit = g.world.units.iter_mut().find(|u| u.id == foe).unwrap();
        unit.hp = 0;
        assert_eq!(chosen_target(&g), None);
        set_target(&mut g, PLAYER);
        assert_eq!(chosen_target(&g), None);
    }

    /// The character turns with the mouse there, and the game's camera, which
    /// the chest and the head follow in Action mode, stays where it was.
    #[test]
    fn the_character_faces_ahead_in_the_character_creator() {
        let mut g = make_test_game();
        g.world = sim::demo::demo_world().0;
        g.rig.mode = play::camera::Mode::Action;
        g.rig.yaw = 0.0;
        g.facing = 2.5;
        g.body_yaw = 2.5;
        g.soft.current = Some(EntityId(13));
        g.soft.locked = true;
        assert_eq!(chosen_target(&g), Some(EntityId(13)));
        assert_ne!(aim_twist(&g), 0.0);
        g.creating = true;
        assert_eq!(chosen_target(&g), None);
        assert_eq!(aim_twist(&g), 0.0);
        g.soft.locked = false;
        assert_eq!(aim_twist(&g), 0.0);
    }

    /// A body whose gun points along +Z from the right hand, as the shooting
    /// clips hold it. `chest1` says whether the skeleton has that bone.
    fn gun_body(chest1: bool) -> (viewer::model::CompiledSkeleton, Vec<Transform>, usize) {
        let mut names = vec![
            ("Pelvis", None, Vec3::new(0.0, 1.0, 0.0)),
            ("LowerBack", Some("Pelvis"), Vec3::new(0.0, 1.1, 0.0)),
            ("Chest", Some("LowerBack"), Vec3::new(0.0, 1.2, 0.0)),
        ];
        if chest1 {
            names.push(("Chest1", Some("Chest"), Vec3::new(0.0, 1.3, 0.0)));
        }
        let under = if chest1 { "Chest1" } else { "Chest" };
        names.extend([
            ("Chest2", Some(under), Vec3::new(0.0, 1.4, 0.0)),
            ("Neck", Some("Chest2"), Vec3::new(0.0, 1.55, 0.0)),
            ("Head", Some("Neck"), Vec3::new(0.0, 1.65, 0.0)),
            ("RightWeapon", Some("Chest2"), Vec3::new(-0.1, 1.45, 0.4)),
            ("LeftHip", Some("Pelvis"), Vec3::new(0.1, 0.95, 0.0)),
        ]);
        let at = |name: &str| names.iter().position(|(n, _, _)| *n == name);
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: names
                .iter()
                .map(|(name, parent, _)| Bone {
                    name: (*name).into(),
                    parent: parent.and_then(at).map(|i| i as u32),
                    local: ID,
                    inverse_bind: ID,
                })
                .collect(),
            attachments: vec![],
        };
        let places = names
            .iter()
            .map(|(_, _, place)| Transform::from_translation(*place))
            .collect();
        let weapon = at("RightWeapon").unwrap();
        (
            viewer::model::CompiledSkeleton::new(&skeleton),
            places,
            weapon,
        )
    }

    const SHOULDER: Vec3 = Vec3::new(0.0, 1.4, 0.0);
    const FRAME: f32 = 1.0 / 60.0;

    /// The world direction of the gun of a body that faces `body_yaw`.
    fn gun_points(aim: &GunAim, chest1: bool, body_yaw: f32) -> Vec3 {
        let (compiled, mut places, weapon) = gun_body(chest1);
        if let Some(pose) = aim.pose() {
            gun_aim_transforms_compiled(&compiled, &mut places, pose);
        }
        Quat::from_rotation_y(body_yaw) * places[weapon].rotation * Vec3::Z
    }

    fn degrees_between(a: Vec3, b: Vec3) -> f32 {
        a.angle_between(b).to_degrees()
    }

    fn crosshair_at(point: Vec3) -> Option<viewer::state::Crosshair> {
        Some(viewer::state::Crosshair {
            point,
            way: Vec3::ZERO,
            surface: true,
            body: None,
        })
    }

    /// Runs the aim for a second at a fixed goal.
    fn settle(aim: &mut GunAim, body_yaw: f32, goal: Option<GunGoal>) {
        for _ in 0..60 {
            aim.step(FRAME, body_yaw, goal);
        }
    }

    #[test]
    fn the_gun_points_at_the_crosshair() {
        let mut g = make_test_game();
        for chest1 in [true, false] {
            for point in [
                Vec3::new(0.0, 1.4, 10.0),
                Vec3::new(0.0, 9.0, 8.0),
                Vec3::new(0.0, -5.0, 6.0),
                // The chest is turned as well as tilted here.
                Vec3::new(8.0, 7.0, 3.0),
                Vec3::new(-8.0, -4.0, 2.0),
            ] {
                g.crosshair = crosshair_at(point);
                let mut aim = GunAim::default();
                // Nothing is fired. The gun follows the crosshair all the same.
                let goal = aim.goal(&g, FRAME, SHOULDER, 0.0, false, None);
                assert!(goal.is_some_and(|goal| !goal.firing));
                settle(&mut aim, 0.0, goal);
                let off = degrees_between(gun_points(&aim, chest1, 0.0), point - SHOULDER);
                assert!(off < 2.0, "{point} is {off} degrees off");
                assert!(aim.pose().unwrap().turn.abs() < 1e-3);
            }
        }
    }

    #[test]
    fn the_legs_and_the_hips_stay_when_only_the_chest_turns() {
        let (compiled, rest, _) = gun_body(true);
        let mut places = rest.clone();
        let gun = GunPose {
            weight: 1.0,
            twist: 1.0,
            turn: 0.0,
            pitch: 0.5,
        };
        gun_aim_transforms_compiled(&compiled, &mut places, gun);
        for bone in ["Pelvis", "LeftHip"] {
            let at = compiled.index_of(bone).unwrap();
            assert_eq!(places[at], rest[at], "{bone}");
        }
        // The neck and the head turn with the chest and no further.
        let weapon = places[compiled.right_weapon.unwrap()].rotation;
        let head = places[compiled.head.unwrap()].rotation;
        assert!(weapon.angle_between(head) < 1e-3);
    }

    #[test]
    fn the_guns_tilt_and_an_idle_twist_have_limits() {
        let mut aim = GunAim::default();
        let up = GunGoal {
            yaw: 0.0,
            pitch: 1.5,
            firing: false,
        };
        settle(&mut aim, 0.0, Some(up));
        assert!((aim.pose().unwrap().pitch.to_degrees() - 75.0).abs() < 0.5);
        // A gun that does not fire never turns the drawn body.
        let behind = GunGoal {
            yaw: 2.5,
            pitch: 0.0,
            firing: false,
        };
        let mut aim = GunAim::default();
        settle(&mut aim, 0.0, Some(behind));
        let pose = aim.pose().unwrap();
        assert!((pose.twist.to_degrees() - 90.0).abs() < 0.5, "{pose:?}");
        assert!(pose.turn.abs() < 0.01, "{pose:?}");
    }

    #[test]
    fn a_point_too_close_leaves_the_gun_to_the_camera() {
        let camera = Vec3::new(0.0, -0.5, 1.0).normalize();
        // This point is at the player's back, 0.5 m away.
        let near = SHOULDER + Vec3::new(0.0, 0.0, -0.5);
        let (yaw, pitch) = gun_direction(SHOULDER, near, Some(camera), 0.3);
        assert!(yaw.abs() < 1e-4);
        assert!((pitch - (-0.5f32).atan2(1.0)).abs() < 1e-4);
        let far = SHOULDER + Vec3::new(3.0, 0.0, 0.0);
        let (yaw, pitch) = gun_direction(SHOULDER, far, Some(camera), 0.3);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4 && pitch.abs() < 1e-4);
    }

    #[test]
    fn a_player_who_turns_while_firing_keeps_the_gun_on_the_target() {
        let g = make_test_game();
        assert!(g.crosshair.is_none());
        let target = Vec3::new(0.0, 1.2, 12.0);
        for way in [1.0f32, -1.0] {
            let mut aim = GunAim::default();
            let mut body_yaw = 0.0f32;
            // Two whole turns at 200 degrees a second.
            for frame in 0..216 {
                body_yaw += way * 200f32.to_radians() * FRAME;
                let goal = aim.goal(&g, FRAME, SHOULDER, body_yaw, true, Some(target));
                aim.step(FRAME, body_yaw, goal);
                let pose = aim.pose().unwrap();
                assert!(pose.twist.abs() <= GUN_TWIST_LIMIT + 1e-4, "{pose:?}");
                if frame > 20 {
                    let off = degrees_between(gun_points(&aim, true, body_yaw), target - SHOULDER);
                    assert!(off < 3.0, "frame {frame} is {off} degrees off");
                }
            }
        }
    }

    #[test]
    fn a_target_right_behind_does_not_flip_the_chest() {
        let mut aim = GunAim::default();
        let behind = |degrees: f32| {
            Some(GunGoal {
                yaw: degrees.to_radians(),
                pitch: 0.0,
                firing: true,
            })
        };
        settle(&mut aim, 0.0, behind(170.0));
        assert!(aim.twist > 1.5);
        for frame in 0..120 {
            let side = if frame % 2 == 0 { 175.0 } else { 185.0 };
            aim.step(FRAME, 0.0, behind(side));
            assert!(aim.twist > 1.5, "frame {frame}: {aim:?}");
        }
        // The chest changes sides at 205 degrees. The gun does not move while
        // it does.
        settle(&mut aim, 0.0, behind(204.0));
        assert!(aim.twist > 1.5);
        let before = gun_points(&aim, true, 0.0);
        for _ in 0..30 {
            aim.step(FRAME, 0.0, behind(206.0));
            assert!(degrees_between(gun_points(&aim, true, 0.0), before) < 3.0);
        }
        assert!(aim.twist < -1.5, "{aim:?}");
    }

    #[test]
    fn the_body_eases_back_after_the_last_shot() {
        let g = make_test_game();
        let target = Vec3::new(3.0, 1.2, -8.0);
        let mut aim = GunAim::default();
        for _ in 0..60 {
            let goal = aim.goal(&g, FRAME, SHOULDER, 0.0, true, Some(target));
            aim.step(FRAME, 0.0, goal);
        }
        assert!(aim.drawn_turn() > 0.5);
        // The gun stays on the target for 0.3 seconds, and nothing jumps.
        let mut last = gun_points(&aim, true, 0.0);
        for frame in 1..=120 {
            let goal = aim.goal(&g, FRAME, SHOULDER, 0.0, false, None);
            // The hold ends with frame 18, give or take a rounding error.
            if frame != 18 {
                assert_eq!(goal.is_some(), frame < 18, "frame {frame}");
            }
            aim.step(FRAME, 0.0, goal);
            let now = gun_points(&aim, true, 0.0);
            assert!(degrees_between(last, now) < 25.0, "frame {frame}");
            last = now;
        }
        assert_eq!(aim.pose(), None);
        assert_eq!(last, Vec3::Z);
    }

    #[test]
    fn a_player_who_does_not_fire_without_a_crosshair_keeps_the_usual_pose() {
        let g = make_test_game();
        let mut aim = GunAim::default();
        let foe = Some(Vec3::new(0.0, 1.0, 5.0));
        assert_eq!(aim.goal(&g, FRAME, SHOULDER, 0.0, false, foe), None);
        aim.step(FRAME, 0.0, None);
        assert_eq!(aim.pose(), None);
    }

    #[test]
    fn only_attacks_with_the_gun_count_as_shots() {
        let id = play::AbilityId;
        let mut g = make_test_game();
        let mut shot = sim::AbilityDef::instant(id(9_001), 100, 3_000);
        shot.attack = sim::resolve::Attack::Ranged;
        let mut stab = sim::AbilityDef::instant(id(9_002), 100, 3_000);
        stab.attack = sim::resolve::Attack::Melee;
        let mut dart = sim::AbilityDef::instant(id(9_003), 100, 3_000);
        dart.attack = sim::resolve::Attack::Tech;
        g.world.abilities = vec![shot, stab, dart];
        assert!(shoots_the_gun(&g.world, id(9_001)));
        assert!(!shoots_the_gun(&g.world, id(9_002)));
        // No script of this tech attack launches anything.
        assert!(!shoots_the_gun(&g.world, id(9_003)));
        assert!(!shoots_the_gun(&g.world, id(9_004)));
        assert!(player_shoots(&g, Some(id(9_001))));
    }

    #[test]
    fn the_legs_step_for_the_hips_while_the_drawn_body_turns() {
        let mut g = make_test_game();
        g.facing = 0.2;
        g.body_yaw = 0.2;
        assert_eq!(legs_facing(&g, 0.0), 0.2);
        // The hips face right behind, so a player who runs forward backpedals.
        let hips = legs_facing(&g, std::f32::consts::PI);
        let weights = locomotion_weights((0.2f32.sin(), 0.2f32.cos()), hips, true);
        assert_eq!(weights[Gait::RunBack.index()], 1.0);
    }

    #[test]
    fn only_the_players_attacks_go_to_the_free_point() {
        let shot = viewer::state::FreeShot {
            point: Vec3::new(1.0, 2.0, 3.0),
            surface: false,
        };
        let id = play::AbilityId;
        let mut g = make_test_game();
        let mut heal = sim::AbilityDef::instant(id(2), 100, 3_000);
        heal.heal = Some(sim::Heal {
            coefficient: 1.0,
            standard_health: 1.0,
            share: (0.1, 0.1),
        });
        let mut leap = sim::AbilityDef::instant(id(3), 100, 3_000);
        leap.leap = true;
        g.world.abilities = vec![
            sim::AbilityDef::instant(id(1), 100, 3_000),
            heal,
            leap,
            sim::AbilityDef::instant(id(4), 0, 3_000),
        ];
        assert_eq!(driven::free_shot(&g, PLAYER, id(1)), None);
        g.free_shot = Some(shot);
        assert_eq!(driven::free_shot(&g, PLAYER, id(1)), Some(shot));
        for other in 2..=4 {
            assert_eq!(driven::free_shot(&g, PLAYER, id(other)), None, "{other}");
        }
        let foe = EntityId(PLAYER.0 + 1);
        assert_eq!(driven::free_shot(&g, foe, id(1)), None);
        assert_eq!(driven::free_attack(&g, Some(id(1))), Some(shot));
        assert_eq!(driven::free_attack(&g, Some(id(2))), None);
        // Damage over time alone makes an attack too.
        let mut poison = sim::AbilityDef::instant(id(5), 0, 3_000);
        poison.periodic = Some(sim::PeriodicEffect {
            tick_amount: 100,
            interval_ms: 1_000,
            duration_ms: 6_000,
            is_heal: false,
        });
        g.world.abilities.push(poison);
        assert_eq!(driven::free_shot(&g, PLAYER, id(5)), Some(shot));
    }

    #[test]
    fn an_attack_along_the_crosshair_is_drawn_at_the_unit_it_struck() {
        let id = play::AbilityId;
        let mut g = make_test_game();
        let near = EntityId(PLAYER.0 + 1);
        assert_eq!(driven::struck_now(&g, Some(id(1))), None);
        g.struck_along = Some((id(1), near));
        assert_eq!(driven::struck_now(&g, Some(id(1))), Some(near));
        // Another ability goes to the player's own target again.
        assert_eq!(driven::struck_now(&g, Some(id(2))), None);
    }

    fn make_test_game() -> Game {
        Game {
            world: sim::World::default(),
            rotation: play::rotation::Priority::default(),
            mapper: input::Mapper::default(),
            rig: play::camera::Rig::default(),
            soft: play::targeting::Soft::default(),
            repeat: play::repeat::Repeater::default(),
            queue: play::queue::Queue::default(),
            style: Default::default(),
            tactical: Default::default(),
            queued: vec![],
            movement: (0.0, 0.0),
            frame: input::Frame::default(),
            facing: 0.0,
            sprinting: false,
            walking: false,
            holster: false,
            sit: false,
            talk_left: false,
            talk_tail: vec![],
            scene: Default::default(),
            escape: false,
            autorun: false,
            focus_target: None,
            camera_height: play::camera::HeightSmoother::default(),
            camera_boom: play::camera::BoomState::default(),
            hover: None,
            interactables: vec![],
            object_scripts: Default::default(),
            interact_channel: None,
            item_cast: None,
            combat_log_file: None,
            steer_keys: Default::default(),
            steered: false,
            turn_rate: 0.0,
            log: vec![],
            caption: String::new(),
            talk: None,
            respawn: vec![],
            alignment_flash: vec![],
            defeat: None,
            revive_choice: None,
            holocall: None,
            holocall_caller: None,
            talk_object: None,
            object_use: None,
            return_to: [0, 0, 0],
            med_centers: vec![],
            orbit: false,
            mouse_steer: false,
            mouse_run: false,
            zoom_target: 4.0,
            body_yaw: 0.0,
            loco_bearing: 0.0,
            npcs: vec![],
            foe_names: Default::default(),
            companion_records: Default::default(),
            overlay_requests: vec![],
            overlay_preload: vec![],
            foe_records: Default::default(),
            foe_respawns: Default::default(),
            foe_died_at: Default::default(),
            corpse_loot: Default::default(),
            loot_request: None,
            interact_target: None,
            answer_call: false,
            player_level: 1,
            player_xp: 0,
            player_xp_needed: 0,
            player_rested_xp: 0,
            player_is_resting: false,
            player_rested_ready: false,
            progress_toon: None,
            used_object: None,
            destroyed_objects: Default::default(),
            destroyed_spots: vec![],
            stats_level: 0,
            kit_level: 0,
            area_level_cap: None,
            area_level_floor: None,
            foe_spawners: Default::default(),
            npc_attitudes: Default::default(),
            phased_units: vec![],
            foe_levels: Default::default(),
            foe_toughness: Default::default(),
            bar: vec![],
            bar_layout: vec![],
            wheel_places: Default::default(),
            bar_keys: vec![],
            hud_pointer: false,
            hud_clicks: vec![],
            hud_cancel_effects: vec![],
            basic: play::AbilityId(0),
            known: vec![],
            ground_aim: None,
            ground_point: None,
            ground_last_press: None,
            player_weapons: None,
            interact: false,
            picked_npc: None,
            menu: viewer::options::Menu::default(),
            flash_hud: false,
            flash_prefs_open: false,
            flash_window_open: false,
            hud_hidden: false,
            creating: false,
            attack_charge: Default::default(),
            action_bars: Default::default(),
            action_bar_pool: vec![],
            action_fov_kick: Default::default(),
            aim_zoom: Default::default(),
            weapon_feel: Default::default(),
            reticle_bloom: 0.0,
            cover_mark: None,
            ability_wheel: Default::default(),
            action_camera_shake: 0.0,
            action_camera_shake_phase: 0.0,
            action_hitstop_secs: 0.0,
            action_reticle_pulse: 0.0,
            action_soft_aim_yaw: None,
            action_weapon_drawn: false,
            action_double_tap: Default::default(),
            action_ground_held: None,
            action_telegraphs: vec![],
            action_suspicious_until: 0,
            free_shot: None,
            crosshair: None,
            struck_along: None,
        }
    }

    fn make_cloth_84_fixture(vertex_rows: usize) -> (Model, Cloth) {
        const CLOTH_BONES: usize = 84;
        let mut bone_names = vec!["Root".to_string(), "Pelvis".to_string()];
        for i in 0..CLOTH_BONES {
            bone_names.push(format!("newtonparticle{i:02}"));
        }
        let bone_name_hashes = bone_names.iter().map(|n| fnv1a_lower(n)).collect();

        let mut cloth_bones = Vec::with_capacity(CLOTH_BONES);
        let mut particles = Vec::with_capacity(CLOTH_BONES);
        let mut edges = Vec::new();
        for i in 0..CLOTH_BONES {
            let strand = i / 6;
            let seg = i % 6;
            let parent_name_idx = if seg == 0 { 1 } else { (2 + i - 1) as u32 };
            let y_off = 0.08 - (seg as f32) * 0.015;
            let x_off = (strand as f32 - 6.5) * 0.01;
            cloth_bones.push(ClothBone {
                bone_to_parent_rot: [0.0, 0.0, 0.0, 1.0],
                bone_to_parent_trans: if seg == 0 {
                    [x_off, y_off, 0.0]
                } else {
                    [0.0, -0.015, 0.0]
                },
                root_to_bone_rot: [0.0, 0.0, 0.0, 1.0],
                root_to_bone_trans: [-x_off, -(0.1 + y_off), 0.0],
                rest_dir_local: [0.0, -1.0, 0.0],
                start_particle: i as i32,
                end_particle: if seg + 1 < 6 { (i + 1) as i32 } else { -1 },
                bone_name_idx: (2 + i) as u32,
                parent_name_idx,
            });
            particles.push(Particle {
                damping: 0.1,
                movement_force_factor: 0.5,
                bone_name_idx: (2 + i) as u32,
                inv_sim_weight: if seg == 0 { 1.0 } else { 0.0 },
                is_pinned: seg == 0,
                is_fully_simulated: seg != 0,
                collider_mask: 0,
            });
            if seg > 0 {
                edges.push(Edge {
                    node1: (i - 1) as u32,
                    node2: i as u32,
                    rest_length: 0.015,
                    max_length: 0.02,
                    spring_strength: 1.0,
                    weight_mode: 0,
                    min_length: 0.01,
                });
            }
        }

        let clo = Cloth {
            gravity: [0.0, -0.98, 0.0],
            flags: 0,
            lod_scale: 1.0,
            lod_dist_sq: [0.0; 4],
            bone_names,
            bone_name_hashes,
            cloth_bones,
            particles,
            init_positions: None,
            collidable_particles: vec![],
            edges,
            colliders: vec![],
            angle_constraints: vec![],
            triangles: vec![],
        };

        let cols = 12usize;
        let rows = vertex_rows.max(2);
        let mut vertices = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let bone = ((r * cols + c) % CLOTH_BONES) as u8;
                vertices.push(Vertex {
                    position: [c as f32 * 0.01, 0.1 - r as f32 * 0.01, 0.02],
                    normal: [0.0, 0.0, 1.0],
                    uv: [[c as f32 / cols as f32, r as f32 / rows as f32]; 3],
                    bones: [bone, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                });
            }
        }
        let mut indices = Vec::with_capacity((rows - 1) * (cols - 1) * 6);
        for r in 0..(rows - 1) {
            for c in 0..(cols - 1) {
                let i0 = (r * cols + c) as u16;
                let i1 = i0 + 1;
                let i2 = i0 + cols as u16;
                let i3 = i2 + 1;
                indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
            }
        }
        let model_bones: Vec<String> = (0..CLOTH_BONES)
            .map(|i| format!("newtonparticle{i:02}"))
            .collect();
        let model = Model {
            kind: Kind::Cloth,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "robe_skirt_cloth".into(),
                vertex_size: 24,
                vertices,
                indices,
                pieces: vec![],
                bones: model_bones,
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        (model, clo)
    }

    fn make_grid_mesh(
        name: &str,
        bone_names: Vec<String>,
        cols: usize,
        rows: usize,
        unweighted_mod: usize,
    ) -> Model {
        let mut vertices = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let unweighted = unweighted_mod > 0 && idx % unweighted_mod == 1;
                let b0 = (idx % bone_names.len()) as u8;
                let b1 = ((idx + 1) % bone_names.len()) as u8;
                vertices.push(Vertex {
                    position: [c as f32 * 0.02, r as f32 * 0.02, 0.01 * (c % 3) as f32],
                    normal: [0.0, 0.0, 1.0],
                    uv: [[c as f32 / cols as f32, r as f32 / rows as f32]; 3],
                    bones: [b0, b1, 0, 0],
                    weights: if unweighted {
                        [0.0; 4]
                    } else {
                        [0.7, 0.3, 0.0, 0.0]
                    },
                    ..Default::default()
                });
            }
        }
        let mut indices = Vec::with_capacity((rows - 1) * (cols - 1) * 6);
        for r in 0..(rows - 1) {
            for c in 0..(cols - 1) {
                let i0 = (r * cols + c) as u16;
                let i1 = i0 + 1;
                let i2 = i0 + cols as u16;
                let i3 = i2 + 1;
                indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
            }
        }
        let total_faces = (indices.len() / 3) as u32;
        let half = total_faces / 2;
        Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: name.into(),
                vertex_size: 24,
                vertices,
                indices,
                pieces: vec![
                    Piece {
                        first_face: 0,
                        faces: half,
                        material: Some(0),
                        bounds: Default::default(),
                    },
                    Piece {
                        first_face: half,
                        faces: total_faces - half,
                        material: Some(1),
                        bounds: Default::default(),
                    },
                ],
                bones: bone_names,
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        }
    }

    fn assert_meshes_bit_identical(a: &Mesh, b: &Mesh) {
        assert_eq!(a.indices(), b.indices(), "indices mismatch");
        assert_eq!(
            a.attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|v| v.as_float3()),
            b.attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|v| v.as_float3()),
            "positions mismatch"
        );
        assert_eq!(
            a.attribute(Mesh::ATTRIBUTE_NORMAL)
                .and_then(|v| v.as_float3()),
            b.attribute(Mesh::ATTRIBUTE_NORMAL)
                .and_then(|v| v.as_float3()),
            "normals mismatch"
        );
        match (
            a.attribute(Mesh::ATTRIBUTE_UV_0),
            b.attribute(Mesh::ATTRIBUTE_UV_0),
        ) {
            (
                Some(bevy::mesh::VertexAttributeValues::Float32x2(va)),
                Some(bevy::mesh::VertexAttributeValues::Float32x2(vb)),
            ) => assert_eq!(va, vb, "uv0 mismatch"),
            (None, None) => {}
            _ => panic!("uv0 presence/format mismatch"),
        }
        match (
            a.attribute(Mesh::ATTRIBUTE_TANGENT),
            b.attribute(Mesh::ATTRIBUTE_TANGENT),
        ) {
            (
                Some(bevy::mesh::VertexAttributeValues::Float32x4(va)),
                Some(bevy::mesh::VertexAttributeValues::Float32x4(vb)),
            ) => assert_eq!(va, vb, "tangent mismatch"),
            (None, None) => {}
            _ => panic!("tangent presence/format mismatch"),
        }
        match (
            a.attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
            b.attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
        ) {
            (
                Some(bevy::mesh::VertexAttributeValues::Uint16x4(va)),
                Some(bevy::mesh::VertexAttributeValues::Uint16x4(vb)),
            ) => assert_eq!(va, vb, "joint index mismatch"),
            (None, None) => {}
            _ => panic!("joint index mismatch"),
        }
        match (
            a.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
            b.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
        ) {
            (
                Some(bevy::mesh::VertexAttributeValues::Float32x4(va)),
                Some(bevy::mesh::VertexAttributeValues::Float32x4(vb)),
            ) => assert_eq!(va, vb, "joint weight mismatch"),
            (None, None) => {}
            _ => panic!("joint weight mismatch"),
        }
        let ba: Vec<_> = a
            .skinned_mesh_bounds()
            .map(|sb| {
                sb.iter()
                    .map(|(&j, &box3)| (j, box3.center, box3.half_size))
                    .collect()
            })
            .unwrap_or_default();
        let bb: Vec<_> = b
            .skinned_mesh_bounds()
            .map(|sb| {
                sb.iter()
                    .map(|(&j, &box3)| (j, box3.center, box3.half_size))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(ba, bb, "skinned_mesh_bounds mismatch");
    }

    #[test]
    fn viewer_model_skinned_gpu_parity_with_cpu_skin() {
        let skeleton = make_test_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);
        let extra = std::collections::HashMap::from([("newtonparticle00".to_string(), 20usize)]);
        // Test both all-weighted and unweighted-nearest paths.
        let weighted_model = make_grid_mesh(
            "armor_all_weighted",
            vec!["Root".into(), "Chest".into(), "Neck1".into()],
            8,
            8,
            0,
        );
        let unweighted_model = make_grid_mesh(
            "hair_with_unweighted",
            vec!["Head".into(), "Neck1".into(), "newtonparticle00".into()],
            10,
            10,
            4,
        );
        for model in [&weighted_model, &unweighted_model] {
            let cpu = viewer::model::skinned_with(model, &skeleton, &extra);
            let gpu = viewer::model::skinned_gpu_with_compiled(model, &compiled, &extra);
            assert_eq!(cpu.len(), gpu.len());
            for (c, g) in cpu.iter().zip(&gpu) {
                assert_eq!(c.group, g.group);
                assert!(g.has_skin);
                assert_meshes_bit_identical(&c.mesh, &g.mesh);
                let Some(bevy::mesh::VertexAttributeValues::Uint16x4(ji)) =
                    g.mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
                else {
                    panic!("missing joint index");
                };
                let Some(bevy::mesh::VertexAttributeValues::Float32x4(jw)) =
                    g.mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)
                else {
                    panic!("missing joint weight");
                };
                let mut expected_bones: Vec<u16> = ji
                    .iter()
                    .zip(jw)
                    .flat_map(|(j, w)| (0..4).filter_map(move |s| (w[s] > 0.0).then_some(j[s])))
                    .collect();
                expected_bones.sort_unstable();
                expected_bones.dedup();
                assert_eq!(g.used_bones, expected_bones);
            }
        }
    }

    #[test]
    fn animation_set_precomputed_rest_and_inverse_binds_match_legacy() {
        let skeleton = make_test_skeleton();
        let set = make_test_animation_set(skeleton);
        let legacy_rest = viewer::model::joint_transforms(&viewer::model::pose_world(
            &set.skeleton,
            &set.idle,
            &set.idle_bone,
            0.0,
        ));
        let legacy_inv = viewer::model::inverse_bindposes(&set.skeleton);
        assert_eq!(set.rest_joint_transforms.len(), legacy_rest.len());
        for (a, b) in set.rest_joint_transforms.iter().zip(&legacy_rest) {
            assert!((a.translation - b.translation).length() < 1e-6);
            assert!(a.rotation.angle_between(b.rotation) < 1e-6);
            assert!((a.scale - b.scale).length() < 1e-6);
        }
        assert_eq!(set.base_inverse_binds.len(), legacy_inv.len());
        for (a, b) in set.base_inverse_binds.iter().zip(&legacy_inv) {
            assert!(a.abs_diff_eq(*b, 1e-6));
        }
    }

    #[test]
    fn bind_skins_per_world_cache_reuses_handles_and_evicts_dead_or_removed() {
        let set_a = make_test_animation_set(make_test_skeleton());
        let set_b = make_test_animation_set(make_test_skeleton());

        let spawn_non_cloth_body =
            |world: &mut World, set: &std::sync::Arc<AnimationSet>| -> Entity {
                let piece = world
                    .spawn((Transform::IDENTITY, Visibility::Inherited))
                    .id();
                let joints: Vec<Entity> = (0..set.skeleton.skeleton.len())
                    .map(|_| {
                        world
                            .spawn((
                                Transform::IDENTITY,
                                Visibility::Inherited,
                                GlobalTransform::IDENTITY,
                            ))
                            .id()
                    })
                    .collect();
                let root = world
                    .spawn((Transform::IDENTITY, Visibility::Inherited))
                    .id();
                world.entity_mut(root).insert(SkinnedBody {
                    set: set.clone(),
                    joints: joints.clone(),
                    active_joints: joints.into_iter().enumerate().collect(),
                    helper_joint: None,
                    pieces: vec![piece],
                    speaks: false,
                    body_type: "bmn".into(),
                    spawner: None,
                    weights: idle_weights(),
                    phase: 0.0,
                    aim: 0.0,
                    cutscene_anim: Default::default(),
                    weapon: None,
                    weapon_color: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    ranged_weapon: None,
                    weapon_homes: vec![],
                    stowed: false,
                    stow_wait: 0.0,
                    melee_pieces: vec![],
                    ranged_pieces: vec![],
                    weapon_drawn: false,
                    melee_sound_type: None,
                    melee_offhand_sound_type: None,
                    ranged_sound_type: None,
                    ranged_offhand_sound_type: None,
                    placement: Transform::IDENTITY,
                    head_pieces: vec![],
                    helmet_pieces: vec![],
                    helmet_hidden: false,
                    look_at_target: None,
                    look_at_yaw: 0.0,
                    look_at_pitch: 0.0,
                    inverse_bind: set.base_inverse_binds.clone(),
                    cloth: vec![],
                    snap_cloth_only: false,
                    cloth_skipped_secs: 0.0,
                    scratch: Default::default(),
                    posed_once: false,
                    shadow_culled: false,
                    last_reported_weapon: None,
                    last_aabb: None,
                });
                piece
            };

        let mut world1 = World::new();
        world1.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched1 = Schedule::default();
        sched1.add_systems(bind_skins);

        let p1 = spawn_non_cloth_body(&mut world1, &set_a);
        let p2 = spawn_non_cloth_body(&mut world1, &set_a);
        sched1.run(&mut world1);
        world1.flush();

        let h1 = world1
            .get::<bevy::mesh::skinning::SkinnedMesh>(p1)
            .unwrap()
            .inverse_bindposes
            .clone();
        let h2 = world1
            .get::<bevy::mesh::skinning::SkinnedMesh>(p2)
            .unwrap()
            .inverse_bindposes
            .clone();
        assert_eq!(
            h1.id(),
            h2.id(),
            "non-cloth bodies in same World must share handle"
        );
        assert_eq!(
            world1
                .resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
                .len(),
            1
        );

        // Second independent World must create its own valid handle.
        let mut world2 = World::new();
        world2.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched2 = Schedule::default();
        sched2.add_systems(bind_skins);
        let p_w2 = spawn_non_cloth_body(&mut world2, &set_a);
        sched2.run(&mut world2);
        world2.flush();
        let h_w2 = world2
            .get::<bevy::mesh::skinning::SkinnedMesh>(p_w2)
            .unwrap()
            .inverse_bindposes
            .clone();
        assert!(
            world2
                .resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
                .contains(h_w2.id())
        );

        // Evict handle from world1 Assets and drop a transient AnimationSet; bind_skins must recover.
        world1
            .resource_mut::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .remove(h1.id());
        let p3 = spawn_non_cloth_body(&mut world1, &set_a);
        let p4 = spawn_non_cloth_body(&mut world1, &set_b);
        sched1.run(&mut world1);
        world1.flush();
        let h3 = world1
            .get::<bevy::mesh::skinning::SkinnedMesh>(p3)
            .unwrap()
            .inverse_bindposes
            .clone();
        let h4 = world1
            .get::<bevy::mesh::skinning::SkinnedMesh>(p4)
            .unwrap()
            .inverse_bindposes
            .clone();
        assert_ne!(h3.id(), h1.id());
        let assets1 =
            world1.resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        assert!(assets1.contains(h3.id()));
        assert!(assets1.contains(h4.id()));

        // Drop set_b and spawn set_a again: dead Weak entry is pruned cleanly.
        drop(set_b);
        let p5 = spawn_non_cloth_body(&mut world1, &set_a);
        sched1.run(&mut world1);
        world1.flush();
        let h5 = world1
            .get::<bevy::mesh::skinning::SkinnedMesh>(p5)
            .unwrap()
            .inverse_bindposes
            .clone();
        assert_eq!(h5.id(), h3.id());
    }

    #[test]
    fn prepared_npc_geometry_parity_84_cloth_joints_player_head_and_dedup() {
        let tmp = std::env::temp_dir().join(format!("openhero-m1-parity-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&tmp).unwrap();

        let set = make_test_animation_set(make_test_skeleton());
        let (cloth_model, clo) = make_cloth_84_fixture(8);
        let chest_model = make_grid_mesh(
            "chest_armor",
            vec!["Root".into(), "Chest".into(), "Pelvis".into()],
            8,
            8,
            0,
        );
        // NPC head referencing Chest and RightCollar, which tails_follow_the_neck rewrites to Neck1.
        let head_model = make_grid_mesh(
            "head_nautolan",
            vec!["Head".into(), "Chest".into(), "RightCollar".into()],
            6,
            6,
            0,
        );
        let mut saber_model =
            make_grid_mesh("lightsaber_hilt", vec!["RightWeapon".into()], 4, 4, 0);
        saber_model.meshes[0].bones.clear();
        for v in &mut saber_model.meshes[0].vertices {
            v.weights = [0.0; 4];
        }
        saber_model.attachments.push(Attachment {
            name: "fx_saber".into(),
            bone: String::new(),
            matrix: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.02, 0.0, 1.0,
            ],
        });
        saber_model.attachments.push(Attachment {
            name: "fx_clash".into(),
            bone: String::new(),
            matrix: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.12, 0.0, 1.0,
            ],
        });

        let chest_path = "/resources/art/dynamic/chest/armor_a01.gr2".to_string();
        let robe_path = "/resources/art/dynamic/robe/skirt_a01.gr2".to_string();
        let head_path = "/resources/art/dynamic/head/head_nautolan_bfa_non_a01.gr2".to_string();
        let saber_path = "/resources/art/dynamic/weapon/saber_a01.gr2".to_string();

        let mut prefetched_models = std::collections::HashMap::new();
        prefetched_models.insert(
            chest_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: chest_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            robe_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: cloth_model,
                cloth: Some(clo),
            }),
        );
        prefetched_models.insert(
            head_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: head_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            saber_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: saber_model,
                cloth: None,
            }),
        );

        let look = AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "chest".into(),
                        model: 1,
                        mesh: chest_path.clone(),
                        material: None,
                        overrides: vec![],
                        attachments: vec![robe_path.clone()],
                        skin_group: None,
                    },
                    Part {
                        slot: "head".into(),
                        model: 2,
                        mesh: head_path.clone(),
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: true,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes {
                melee: Some(saber_path.clone()),
                melee_fx_spec: Some("all_lightsaber_dynamic".into()),
                melee_hue: Some("BLUE".into()),
                melee_weapon_color: Some("blue".into()),
                ..Default::default()
            },
            weapon_materials: vec![],
            prefetched_models,
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let spawner_a = Spawner {
            name: "spn_a".into(),
            path: "spn_a".into(),
            fqn: "npc.test.a".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0, 0.0, 0.0],
            rotation: JQuat::IDENTITY,
        };
        let spawner_b = Spawner {
            name: "spn_b".into(),
            path: "spn_b".into(),
            fqn: "npc.test.b".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [10.0, 0.0, 0.0],
            rotation: JQuat::IDENTITY,
        };

        // 1. Legacy path
        let mut world_legacy = World::new();
        world_legacy.init_resource::<Assets<Mesh>>();
        world_legacy.init_resource::<Assets<StandardMaterial>>();
        world_legacy.init_resource::<Assets<Image>>();
        world_legacy.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut game_legacy = make_test_game();
        let mut lib_legacy =
            viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let mut cache_legacy = OutfitMeshCache::default();
        let mut sets_legacy =
            std::collections::HashMap::from([("bmn".to_string(), Some(set.clone()))]);
        let mut clip_names = None;
        let mut placed_legacy = vec![];
        let mut aliases_legacy = std::collections::HashMap::new();

        let legacy_root = world_legacy.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    let out = dress_area_npc_cached(
                        &mut commands,
                        &mut game_legacy,
                        &install,
                        &viewer::talk::PrototypeCatalog::default(),
                        &spawner_a,
                        Some(&look),
                        &mut sets_legacy,
                        &mut clip_names,
                        &mut placed_legacy,
                        &mut aliases_legacy,
                        &mut lib_legacy,
                        &mut cache_legacy,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    );
                    match out {
                        DressAreaOutcome::Spawned(e) => e,
                        other => panic!("expected Spawned, got {other:?}"),
                    }
                })
            })
        });
        world_legacy.flush();
        let mut sched_legacy = Schedule::default();
        sched_legacy.add_systems(bind_skins);
        sched_legacy.run(&mut world_legacy);
        world_legacy.flush();

        // 2. Prepared path (concurrent miss simulation: two workers built with empty keys)
        let empty_keys = std::collections::HashSet::new();
        let prepared_a = prepare_npc_geometry_with_set(&install, &look, set.clone(), &empty_keys);
        let prepared_b = prepare_npc_geometry_with_set(&install, &look, set.clone(), &empty_keys);

        let mut world_prep = World::new();
        world_prep.init_resource::<Assets<Mesh>>();
        world_prep.init_resource::<Assets<StandardMaterial>>();
        world_prep.init_resource::<Assets<Image>>();
        world_prep.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut game_prep = make_test_game();
        let mut lib_prep = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let mut cache_prep = OutfitMeshCache::default();
        let mut sets_prep = std::collections::HashMap::new();
        let mut placed_prep = vec![];
        let mut aliases_prep = std::collections::HashMap::new();

        let prep_root_a = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    match dress_area_npc_prepared(
                        &mut commands,
                        &mut game_prep,
                        &install,
                        &spawner_a,
                        &look,
                        prepared_a,
                        &mut sets_prep,
                        &mut placed_prep,
                        &mut aliases_prep,
                        &mut lib_prep,
                        &mut cache_prep,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    ) {
                        DressAreaOutcome::Spawned(e) => e,
                        other => panic!("expected Spawned, got {other:?}"),
                    }
                })
            })
        });
        world_prep.flush();
        let meshes_after_a = world_prep.resource::<Assets<Mesh>>().len();

        // Verify `#player` cache key was registered for NPC head on player outfit.
        let expected_head_key = (set.rig.clone(), format!("{head_path}#player"));
        assert!(
            cache_prep.mesh_keys().contains(&expected_head_key),
            "expected #player suffix cache key for NPC head"
        );

        // Dress second concurrent worker result: must reuse cached non-cloth meshes without adding duplicate non-cloth Mesh assets!
        let prep_root_b = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    match dress_area_npc_prepared(
                        &mut commands,
                        &mut game_prep,
                        &install,
                        &spawner_b,
                        &look,
                        prepared_b,
                        &mut sets_prep,
                        &mut placed_prep,
                        &mut aliases_prep,
                        &mut lib_prep,
                        &mut cache_prep,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    ) {
                        DressAreaOutcome::Spawned(e) => e,
                        other => panic!("expected Spawned, got {other:?}"),
                    }
                })
            })
        });
        world_prep.flush();
        let meshes_after_b = world_prep.resource::<Assets<Mesh>>().len();
        // Only the 1 cloth mesh + 2 weapon submeshes should have been added for B;
        // chest (2 submeshes) and head (2 submeshes) must NOT be duplicated!
        assert_eq!(
            meshes_after_b - meshes_after_a,
            3,
            "expected only cloth(1)+weapon(2) added on concurrent miss dedup, got {}",
            meshes_after_b - meshes_after_a
        );

        let mut sched_prep = Schedule::default();
        sched_prep.add_systems(bind_skins);
        sched_prep.run(&mut world_prep);
        world_prep.flush();

        // Verify parity between legacy and prepared SkinnedBody + meshes + 84-cloth-joint simulation.
        let body_leg = world_legacy.get::<SkinnedBody>(legacy_root).unwrap();
        let body_prep = world_prep.get::<SkinnedBody>(prep_root_a).unwrap();
        let body_prep_b = world_prep.get::<SkinnedBody>(prep_root_b).unwrap();
        assert_eq!(body_leg.joints.len(), 20 + 84);
        assert_eq!(body_prep.joints.len(), 20 + 84);
        assert_eq!(body_leg.inverse_bind.len(), 20 + 84);
        assert_eq!(body_prep.inverse_bind.len(), 20 + 84);
        for (a, b) in body_leg.inverse_bind.iter().zip(&body_prep.inverse_bind) {
            assert!(a.abs_diff_eq(*b, 1e-6));
        }
        assert_eq!(body_prep.cloth.len(), 1);
        assert_eq!(body_prep.cloth[0].joints.len(), 84);
        assert_eq!(body_leg.pieces.len(), body_prep.pieces.len());

        let leg_meshes = world_legacy.resource::<Assets<Mesh>>();
        let prep_meshes = world_prep.resource::<Assets<Mesh>>();
        for (idx, (&el, &ep)) in body_leg.pieces.iter().zip(&body_prep.pieces).enumerate() {
            let ml = leg_meshes
                .get(world_legacy.get::<Mesh3d>(el).unwrap().0.id())
                .unwrap();
            let mp = prep_meshes
                .get(world_prep.get::<Mesh3d>(ep).unwrap().0.id())
                .unwrap();
            assert_meshes_bit_identical(ml, mp);
            assert!(
                world_prep
                    .get::<bevy::mesh::skinning::SkinnedMesh>(ep)
                    .is_some(),
                "piece {idx} missing SkinnedMesh"
            );
            assert!(
                world_prep
                    .get::<bevy::camera::visibility::DynamicSkinnedMeshBounds>(ep)
                    .is_none(),
                "piece {idx} should use shared SkinnedBody Aabb rather than DynamicSkinnedMeshBounds"
            );
        }
        // Check that player head's Chest/RightCollar weights were remapped to Neck1 (6).
        let neck1_idx = set.compiled.index_of("Neck1").unwrap() as u16;
        let chest_idx = set.compiled.index_of("Chest").unwrap() as u16;
        let collar_idx = set.compiled.index_of("RightCollar").unwrap() as u16;
        let head_piece_handle = world_prep
            .get::<Mesh3d>(body_prep.head_pieces[0])
            .unwrap()
            .0
            .id();
        let head_mesh = prep_meshes.get(head_piece_handle).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Uint16x4(head_joints)) =
            head_mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
        else {
            panic!();
        };
        assert!(head_joints.iter().flatten().any(|&j| j == neck1_idx));
        assert!(
            !head_joints
                .iter()
                .flatten()
                .any(|&j| j == chest_idx || j == collar_idx)
        );

        // Verify spawner A and B share non-cloth Mesh handles.
        assert_eq!(
            world_prep
                .get::<Mesh3d>(body_prep.pieces[0])
                .unwrap()
                .0
                .id(),
            world_prep
                .get::<Mesh3d>(body_prep_b.pieces[0])
                .unwrap()
                .0
                .id(),
        );

        // 3. Verify worker skips non-cloth meshes when cached_mesh_keys is populated.
        let cached_keys = cache_prep.mesh_keys();
        let prepared_cached =
            prepare_npc_geometry_with_set(&install, &look, set.clone(), &cached_keys);
        assert!(matches!(
            prepared_cached.parts[0].pieces[0],
            PreparedPiece::Cached { .. }
        ));
        assert!(matches!(
            prepared_cached.parts[0].pieces[1],
            PreparedPiece::Built {
                cache_key: None,
                ..
            }
        ));
        assert!(matches!(
            prepared_cached.parts[1].pieces[0],
            PreparedPiece::Cached { npc_head: true, .. }
        ));

        // A look of which only the weapon can be drawn is no body.
        let mut held_only = look.clone();
        held_only.outfit.parts.clear();
        let only_weapon =
            prepare_npc_geometry_with_set(&install, &held_only, set.clone(), &empty_keys);
        assert!(!only_weapon.parts.is_empty(), "the weapon itself is there");
        let placed_before = placed_prep.len();
        let outcomes = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    [
                        dress_area_npc_prepared(
                            &mut commands,
                            &mut game_prep,
                            &install,
                            &spawner_a,
                            &held_only,
                            only_weapon,
                            &mut sets_prep,
                            &mut placed_prep,
                            &mut aliases_prep,
                            &mut lib_prep,
                            &mut cache_prep,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            false,
                        ),
                        dress_area_npc_cached(
                            &mut commands,
                            &mut game_prep,
                            &install,
                            &viewer::talk::PrototypeCatalog::default(),
                            &spawner_a,
                            Some(&held_only),
                            &mut sets_prep,
                            &mut clip_names,
                            &mut placed_prep,
                            &mut aliases_prep,
                            &mut lib_prep,
                            &mut cache_prep,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            false,
                        ),
                    ]
                })
            })
        });
        assert_eq!(outcomes, [DressAreaOutcome::Failed; 2]);
        assert_eq!(placed_prep.len(), placed_before);

        // 4. Verify OutfitMeshCache caches BoundCloth on synchronous calls.
        let mut sync_cache = OutfitMeshCache::default();
        let mut sync_lib = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let cloth_assets_1 = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|_world, mut images: Mut<Assets<Image>>| {
                    outfit_assets_cached_with_models(
                        &install,
                        &look.outfit,
                        &set,
                        look.skin,
                        look.skin_palette,
                        &look.dyes,
                        &look.face,
                        Some(&look.prefetched_models),
                        &mut sync_lib,
                        &mut sync_cache,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                })
            })
        });
        assert_eq!(sync_cache.cloth_len(), 1);
        let cloth_assets_2 = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|_world, mut images: Mut<Assets<Image>>| {
                    outfit_assets_cached_with_models(
                        &install,
                        &look.outfit,
                        &set,
                        look.skin,
                        look.skin_palette,
                        &look.dyes,
                        &look.face,
                        Some(&look.prefetched_models),
                        &mut sync_lib,
                        &mut sync_cache,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                })
            })
        });
        assert_eq!(sync_cache.cloth_len(), 1);
        assert_eq!(cloth_assets_1.cloth[0].cloth, cloth_assets_2.cloth[0].cloth);

        // The player's models made on a worker dress into the same meshes and
        // cloth as ones built here, and none is left to build here.
        let mut before = MadeMeshes::default();
        let made = PreparedModels::build(&install, &mut look.clone(), &set, &mut before);
        assert_eq!(made.pieces.len(), 3, "chest, its cloth, and head");
        // The next look builds none of them again, unless a cloth joint one
        // of them holds has moved.
        let again = PreparedModels::build(&install, &mut look.clone(), &set, &mut before);
        assert!(again.pieces.is_empty());
        assert_eq!(again.cloth.len(), 1);
        // Another skeleton gets its own, though the clip folder is the same.
        let mut other = (*set).clone();
        other.rig.push_str("_b");
        let other = PreparedModels::build(&install, &mut look.clone(), &other, &mut before);
        assert_eq!(other.pieces.len(), 3);
        // One of the first skeleton's, as `before` holds the other's too.
        let (moved, joints) = before
            .pieces
            .iter_mut()
            .find(|((rig, _), joints)| *rig == set.rig && joints.iter().any(Option::is_some))
            .expect("the cloth hangs from its own joints");
        joints.iter_mut().flatten().for_each(|at| *at += 1);
        let moved = moved.clone();
        let rebuilt = PreparedModels::build(&install, &mut look.clone(), &set, &mut before);
        assert_eq!(rebuilt.pieces.keys().collect::<Vec<_>>(), [&moved]);
        // A part whose own model is missing is left out, its cloth too.
        let mut broken = look.clone();
        broken.outfit.parts[0].mesh = "/resources/missing.gr2".into();
        let without = PreparedModels::build(&install, &mut broken, &set, &mut Default::default());
        assert_eq!(without.pieces.len(), 1, "only the head");
        assert!(without.cloth.is_empty());
        let mut dress = |made: PreparedModels,
                         models: &ReadModels,
                         meshes: &mut Assets<Mesh>,
                         cache: &mut OutfitMeshCache| {
            let made_models = made.give(meshes, cache);
            let handed = meshes.len();
            let assets = outfit_assets_cached_with_models(
                &install,
                &look.outfit,
                &set,
                look.skin,
                look.skin_palette,
                &look.dyes,
                &look.face,
                Some(if made_models.is_empty() {
                    models
                } else {
                    &made_models
                }),
                &mut sync_lib,
                cache,
                meshes,
                &mut Assets::<StandardMaterial>::default(),
                &mut Assets::<Image>::default(),
            );
            (assets, handed)
        };
        let (mut here_meshes, mut ahead_meshes) = (Assets::default(), Assets::default());
        let (here, _) = dress(
            PreparedModels::default(),
            &look.prefetched_models,
            &mut here_meshes,
            &mut OutfitMeshCache::default(),
        );
        let none = ReadModels::new();
        let mut cache = OutfitMeshCache::default();
        let (ahead, handed) = dress(made, &none, &mut ahead_meshes, &mut cache);
        assert_eq!(ahead_meshes.len(), here_meshes.len());
        assert_eq!(ahead_meshes.len(), handed, "no mesh is left");
        // The next look wears the very same meshes, and still has its cloth.
        let (next, _) = dress(again, &none, &mut ahead_meshes, &mut cache);
        assert_eq!(ahead_meshes.len(), handed, "nothing is built or added");
        assert_eq!(next.cloth[0].joints, here.cloth[0].joints);
        assert_eq!(next.cloth_inverse_binds, here.cloth_inverse_binds);
        assert_eq!(next.parts.len(), ahead.parts.len());
        for (a, b) in next.parts.iter().zip(&ahead.parts) {
            assert_eq!(a.pieces.len(), b.pieces.len());
            for (a, b) in a.pieces.iter().zip(&b.pieces) {
                assert_eq!(a.mesh, b.mesh);
            }
        }
        // A cloth mesh whose joints have moved is not worn.
        for (joints, _) in cache.cloth_pieces.values_mut() {
            joints.iter_mut().flatten().for_each(|at| *at += 1);
        }
        let _ = dress(
            PreparedModels::default(),
            &look.prefetched_models,
            &mut ahead_meshes,
            &mut cache,
        );
        assert_eq!(ahead_meshes.len(), handed + 1, "the cloth is built here");

        assert_eq!(ahead.cloth_inverse_binds, here.cloth_inverse_binds);
        assert_eq!(ahead.cloth.len(), 1);
        assert_eq!(ahead.cloth[0].joints, here.cloth[0].joints);
        assert_eq!(ahead.cloth[0].cloth, here.cloth[0].cloth);
        assert_eq!(ahead.parts.len(), here.parts.len());
        for (a, b) in ahead.parts.iter().zip(&here.parts) {
            assert_eq!(a.pieces.len(), b.pieces.len());
            for (a, b) in a.pieces.iter().zip(&b.pieces) {
                assert_meshes_bit_identical(
                    ahead_meshes.get(a.mesh.as_ref().unwrap()).unwrap(),
                    here_meshes.get(b.mesh.as_ref().unwrap()).unwrap(),
                );
            }
        }

        // 5. Verify ClothInstance::step parity between legacy and prepared paths.
        let mut leg_sim = world_legacy
            .get_mut::<SkinnedBody>(legacy_root)
            .unwrap()
            .cloth
            .pop()
            .unwrap()
            .sim;
        let mut prep_sim = world_prep
            .get_mut::<SkinnedBody>(prep_root_a)
            .unwrap()
            .cloth
            .pop()
            .unwrap()
            .sim;
        let world_pose = viewer::model::pose_world(&set.skeleton, &set.idle, &set.idle_bone, 0.0);
        let mut leg_mats = Vec::new();
        let mut prep_mats = Vec::new();
        for _ in 0..4 {
            leg_sim.step(
                &world_pose,
                swtor_physics::cloth::Quat::IDENTITY,
                swtor_physics::cloth::Vec3::ZERO,
                1.0 / 60.0,
                Some(5.0),
            );
            prep_sim.step(
                &world_pose,
                swtor_physics::cloth::Quat::IDENTITY,
                swtor_physics::cloth::Vec3::ZERO,
                1.0 / 60.0,
                Some(5.0),
            );
            leg_sim.joint_matrices_metres_into(&world_pose, &mut leg_mats);
            prep_sim.joint_matrices_metres_into(&world_pose, &mut prep_mats);
            assert_eq!(leg_mats.len(), 84);
            assert_eq!(prep_mats.len(), 84);
            for (a, b) in leg_mats.iter().zip(&prep_mats) {
                let ta = viewer::model::cloth_joint_transform(a);
                let tb = viewer::model::cloth_joint_transform(b);
                assert!((ta.translation - tb.translation).length() < 1e-6);
                assert!(ta.rotation.angle_between(tb.rotation) < 1e-6);
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn m1_prepared_vs_legacy_main_thread_timing() {
        let tmp = std::env::temp_dir().join(format!("openhero-m1-bench-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&tmp).unwrap();

        let set = make_test_animation_set(make_test_skeleton());
        let (cloth_model, clo) = make_cloth_84_fixture(48);
        let chest_model = make_grid_mesh(
            "chest_heavy",
            vec![
                "Root".into(),
                "Chest".into(),
                "Pelvis".into(),
                "Neck".into(),
            ],
            36,
            36,
            0,
        );
        let legs_model = make_grid_mesh(
            "legs_heavy",
            vec!["Root".into(), "Pelvis".into()],
            24,
            24,
            0,
        );
        let head_model =
            make_grid_mesh("head_heavy", vec!["Head".into(), "Neck1".into()], 24, 24, 5);

        let chest_path = "/resources/art/dynamic/chest/heavy_a01.gr2".to_string();
        let legs_path = "/resources/art/dynamic/leg/heavy_a01.gr2".to_string();
        let robe_path = "/resources/art/dynamic/robe/heavy_cloth_a01.gr2".to_string();
        let head_path = "/resources/art/dynamic/head/heavy_a01.gr2".to_string();

        let mut prefetched_models = std::collections::HashMap::new();
        prefetched_models.insert(
            chest_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: chest_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            legs_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: legs_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            robe_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: cloth_model,
                cloth: Some(clo),
            }),
        );
        prefetched_models.insert(
            head_path.clone(),
            std::sync::Arc::new(PrefetchedGr2 {
                model: head_model,
                cloth: None,
            }),
        );

        let look = AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "chest".into(),
                        model: 1,
                        mesh: chest_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![robe_path],
                        skin_group: None,
                    },
                    Part {
                        slot: "leg".into(),
                        model: 2,
                        mesh: legs_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    Part {
                        slot: "head".into(),
                        model: 3,
                        mesh: head_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models,
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let spawner = Spawner {
            name: "spn_bench".into(),
            path: "spn_bench".into(),
            fqn: "npc.bench".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0, 0.0, 0.0],
            rotation: JQuat::IDENTITY,
        };

        // Measure legacy cold main-thread dress + bind_skins.
        let mut world_leg = World::new();
        world_leg.init_resource::<Assets<Mesh>>();
        world_leg.init_resource::<Assets<StandardMaterial>>();
        world_leg.init_resource::<Assets<Image>>();
        world_leg.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched_leg = Schedule::default();
        sched_leg.add_systems(bind_skins);
        let mut game_leg = make_test_game();
        let mut lib_leg = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let mut cache_leg = OutfitMeshCache::default();
        let mut sets_leg =
            std::collections::HashMap::from([("bmn".to_string(), Some(set.clone()))]);
        let mut clip_names = None;
        let mut placed_leg = vec![];
        let mut aliases_leg = std::collections::HashMap::new();

        let leg_t0 = std::time::Instant::now();
        let leg_out = world_leg.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    dress_area_npc_cached(
                        &mut commands,
                        &mut game_leg,
                        &install,
                        &viewer::talk::PrototypeCatalog::default(),
                        &spawner,
                        Some(&look),
                        &mut sets_leg,
                        &mut clip_names,
                        &mut placed_leg,
                        &mut aliases_leg,
                        &mut lib_leg,
                        &mut cache_leg,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    )
                })
            })
        });
        world_leg.flush();
        sched_leg.run(&mut world_leg);
        world_leg.flush();
        let legacy_ms = leg_t0.elapsed().as_secs_f64() * 1000.0;
        assert!(matches!(leg_out, DressAreaOutcome::Spawned(_)));

        // Measure prepared off-thread build vs main-thread dress + bind_skins.
        let worker_t0 = std::time::Instant::now();
        let prepared_cold = prepare_npc_geometry_with_set(
            &install,
            &look,
            set.clone(),
            &std::collections::HashSet::new(),
        );
        let worker_ms = worker_t0.elapsed().as_secs_f64() * 1000.0;

        let mut world_prep = World::new();
        world_prep.init_resource::<Assets<Mesh>>();
        world_prep.init_resource::<Assets<StandardMaterial>>();
        world_prep.init_resource::<Assets<Image>>();
        world_prep.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched_prep = Schedule::default();
        sched_prep.add_systems(bind_skins);
        let mut game_prep = make_test_game();
        let mut lib_prep = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let mut cache_prep = OutfitMeshCache::default();
        let mut sets_prep = std::collections::HashMap::new();
        let mut placed_prep = vec![];
        let mut aliases_prep = std::collections::HashMap::new();

        let main_cold_t0 = std::time::Instant::now();
        let prep_out = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    dress_area_npc_prepared(
                        &mut commands,
                        &mut game_prep,
                        &install,
                        &spawner,
                        &look,
                        prepared_cold,
                        &mut sets_prep,
                        &mut placed_prep,
                        &mut aliases_prep,
                        &mut lib_prep,
                        &mut cache_prep,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    )
                })
            })
        });
        world_prep.flush();
        sched_prep.run(&mut world_prep);
        world_prep.flush();
        let main_cold_ms = main_cold_t0.elapsed().as_secs_f64() * 1000.0;
        assert!(matches!(prep_out, DressAreaOutcome::Spawned(_)));

        // Measure cache-hit repeat NPC.
        let cached_keys = cache_prep.mesh_keys();
        let prepared_warm =
            prepare_npc_geometry_with_set(&install, &look, set.clone(), &cached_keys);
        let spawner_warm = Spawner {
            name: "spn_bench_2".into(),
            position: [20.0, 0.0, 0.0],
            ..spawner
        };
        let main_warm_t0 = std::time::Instant::now();
        let warm_out = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut commands = world.commands();
                    dress_area_npc_prepared(
                        &mut commands,
                        &mut game_prep,
                        &install,
                        &spawner_warm,
                        &look,
                        prepared_warm,
                        &mut sets_prep,
                        &mut placed_prep,
                        &mut aliases_prep,
                        &mut lib_prep,
                        &mut cache_prep,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        true,
                    )
                })
            })
        });
        world_prep.flush();
        sched_prep.run(&mut world_prep);
        world_prep.flush();
        let main_warm_ms = main_warm_t0.elapsed().as_secs_f64() * 1000.0;
        assert!(matches!(warm_out, DressAreaOutcome::Spawned(_)));

        eprintln!(
            "m1_bench (84-cloth-joint + multi-part NPC): legacy main={legacy_ms:.3} ms, worker={worker_ms:.3} ms, prepared cold main={main_cold_ms:.3} ms, prepared warm main={main_warm_ms:.3} ms"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore]
    fn live_npc_tier002_and_gnarls_timing() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live NPC timing: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = viewer::talk::PrototypeCatalog::new(&install);
        let npc_names = catalog.names_starting_with("npc.");
        let targets = [
            "tier002",
            "trainer_class_knight_gnarls",
            "trainer_class_consular_gnarls",
        ];
        for needle in targets {
            let Some(fqn) = npc_names
                .iter()
                .find(|n| n.to_ascii_lowercase().contains(needle))
                .cloned()
            else {
                eprintln!("live_npc_bench: no npc.* matching {needle:?}");
                continue;
            };
            let spawner = Spawner {
                name: format!("live_{needle}"),
                path: format!("live_{needle}"),
                fqn: fqn.clone(),
                kind: SpawnerKind::Creature,
                encounter: None,
                encounter_instance: None,
                idle: None,
                position: [0.0, 0.0, 0.0],
                rotation: JQuat::IDENTITY,
            };
            let mut look = match read_area_look(&install, &catalog, &spawner) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("live_npc_bench: {fqn} read_area_look failed: {e}");
                    continue;
                }
            };
            prefetch_look_models(&install, &mut look);
            let jobs = look.material_jobs();
            let mat_libs_leg: Vec<swtor_world::materials::Library> =
                decode_look_materials(&install, &jobs)
                    .into_iter()
                    .map(|(l, _)| l)
                    .collect();
            let skins_leg = prepare_look_skins(&install, &look, &[], &Default::default());
            let prebuilt_imgs_leg = viewer::materials::prebuild_images(&mat_libs_leg);

            let mat_libs_prep: Vec<swtor_world::materials::Library> =
                decode_look_materials(&install, &jobs)
                    .into_iter()
                    .map(|(l, _)| l)
                    .collect();
            let skins_prep = prepare_look_skins(&install, &look, &[], &Default::default());
            let prebuilt_imgs_prep = viewer::materials::prebuild_images(&mat_libs_prep);

            let mut world_leg = World::new();
            world_leg.init_resource::<Assets<Mesh>>();
            world_leg.init_resource::<Assets<StandardMaterial>>();
            world_leg.init_resource::<Assets<Image>>();
            world_leg.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
            let mut sched_leg = Schedule::default();
            sched_leg.add_systems(bind_skins);
            let mut game_leg = make_test_game();
            let mut lib_leg =
                viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
            lib_leg.absorb_with_images(mat_libs_leg, prebuilt_imgs_leg);
            lib_leg.add_prepared(skins_leg);
            let mut cache_leg = OutfitMeshCache::default();
            let mut sets_leg = std::collections::HashMap::new();
            let mut clip_names = None;
            let mut placed_leg = vec![];
            let mut aliases_leg = std::collections::HashMap::new();
            let _ = body_set(
                &install,
                &mut game_leg,
                &mut sets_leg,
                &mut clip_names,
                &look.outfit.body_type,
            );

            let t_leg = std::time::Instant::now();
            let leg_out = world_leg.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
                world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                    world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                        let mut commands = world.commands();
                        dress_area_npc_cached(
                            &mut commands,
                            &mut game_leg,
                            &install,
                            &catalog,
                            &spawner,
                            Some(&look),
                            &mut sets_leg,
                            &mut clip_names,
                            &mut placed_leg,
                            &mut aliases_leg,
                            &mut lib_leg,
                            &mut cache_leg,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            true,
                        )
                    })
                })
            });
            world_leg.flush();
            sched_leg.run(&mut world_leg);
            world_leg.flush();
            let leg_ms = t_leg.elapsed().as_secs_f64() * 1000.0;
            assert!(matches!(leg_out, DressAreaOutcome::Spawned(_)), "{fqn}");

            let set = sets_leg
                .get(&look.outfit.body_type)
                .and_then(|s| s.as_ref())
                .unwrap()
                .clone();
            let t_worker = std::time::Instant::now();
            let prepared = prepare_npc_geometry_with_set(
                &install,
                &look,
                set.clone(),
                &std::collections::HashSet::new(),
            );
            let worker_ms = t_worker.elapsed().as_secs_f64() * 1000.0;
            let cloth_joints: usize = prepared.cloth.iter().map(|c| c.joints.len()).sum();

            let mut world_prep = World::new();
            world_prep.init_resource::<Assets<Mesh>>();
            world_prep.init_resource::<Assets<StandardMaterial>>();
            world_prep.init_resource::<Assets<Image>>();
            world_prep.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
            let mut sched_prep = Schedule::default();
            sched_prep.add_systems(bind_skins);
            let mut game_prep = make_test_game();
            let mut lib_prep =
                viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
            lib_prep.absorb_with_images(mat_libs_prep, prebuilt_imgs_prep);
            lib_prep.add_prepared(skins_prep);
            let mut cache_prep = OutfitMeshCache::default();
            let mut sets_prep = std::collections::HashMap::new();
            let mut placed_prep = vec![];
            let mut aliases_prep = std::collections::HashMap::new();

            let t_prep = std::time::Instant::now();
            let prep_out = world_prep.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
                world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                    world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                        let mut commands = world.commands();
                        dress_area_npc_prepared(
                            &mut commands,
                            &mut game_prep,
                            &install,
                            &spawner,
                            &look,
                            prepared,
                            &mut sets_prep,
                            &mut placed_prep,
                            &mut aliases_prep,
                            &mut lib_prep,
                            &mut cache_prep,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            true,
                        )
                    })
                })
            });
            world_prep.flush();
            sched_prep.run(&mut world_prep);
            world_prep.flush();
            let prep_ms = t_prep.elapsed().as_secs_f64() * 1000.0;
            assert!(matches!(prep_out, DressAreaOutcome::Spawned(_)), "{fqn}");

            eprintln!(
                "live_npc_bench ({fqn}, cloth_joints={cloth_joints}): legacy_main={leg_ms:.3} ms | worker={worker_ms:.3} ms, prepared_main={prep_ms:.3} ms"
            );
        }
    }

    #[test]
    fn prepare_look_skins_matches_dress_part_shapes_for_hair_slot_skinb() {
        fn make_dds(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
            let mut out = vec![0u8; 128];
            out[0..4].copy_from_slice(b"DDS ");
            out[4..8].copy_from_slice(&124u32.to_le_bytes());
            out[12..16].copy_from_slice(&height.to_le_bytes());
            out[16..20].copy_from_slice(&width.to_le_bytes());
            out[76..80].copy_from_slice(&32u32.to_le_bytes());
            out[88..92].copy_from_slice(&32u32.to_le_bytes());
            for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
                .iter()
                .enumerate()
            {
                out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
            }
            let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
            for _ in 0..width * height {
                out.extend_from_slice(&bgra);
            }
            out
        }

        fn make_install(
            dir: &std::path::Path,
            diffuse_rgba: [u8; 4],
            pal_rgba: [u8; 4],
        ) -> tor_vfs::Install {
            let skinb_mat = b"<Material><Derived>SkinB</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\horns_d</value></input>\
                <input><semantic>GlossMap</semantic><type>texture</type><value>\\art\\horns_s</value></input>\
                <input><semantic>PaletteMap</semantic><type>texture</type><value>\\art\\horns_pal</value></input>\
                <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\\art\\horns_pm</value></input>\
                </Material>";
            let garment_mat = b"<Material><Derived>Garment</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\horns_d</value></input>\
                </Material>";
            let hairc_mat = b"<Material><Derived>HairC</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\horns_d</value></input>\
                </Material>";
            let diffuse = make_dds(4, 4, diffuse_rgba);
            let gloss = make_dds(4, 4, [128, 128, 128, 255]);
            let pal = make_dds(2, 2, pal_rgba);
            let pm = make_dds(2, 2, [255, 0, 0, 255]);

            let files: &[(&str, &[u8], bool)] = &[
                ("/resources/art/horns_skinb.mat", skinb_mat, false),
                ("/resources/art/band_garment.mat", garment_mat, false),
                ("/resources/art/hair_hairc.mat", hairc_mat, false),
                ("/resources/art/horns_d.dds", &diffuse, false),
                ("/resources/art/horns_s.dds", &gloss, false),
                ("/resources/art/horns_pal.dds", &pal, false),
                ("/resources/art/horns_pm.dds", &pm, false),
            ];
            std::fs::create_dir_all(dir.join("Assets")).unwrap();
            let built: Vec<_> = files
                .iter()
                .map(|(p, d, z)| (tor_vfs::hash::file_hash(p), *d, *z))
                .collect();
            std::fs::write(
                dir.join("Assets/main_test_1.tor"),
                tor_vfs::myp::build(&built),
            )
            .unwrap();
            let install = tor_vfs::Install::open(dir).unwrap();
            install.set_override_dir(None);
            install
        }

        let base_tmp =
            std::env::temp_dir().join(format!("openhero-hair-skinb-{}", std::process::id()));
        let worker_dir = base_tmp.join("worker");
        let main_dir = base_tmp.join("main");
        let _ = std::fs::remove_dir_all(&base_tmp);
        let install_worker = make_install(&worker_dir, [220, 40, 40, 255], [255, 140, 120, 170]);
        let install_main = make_install(&main_dir, [10, 200, 10, 255], [255, 20, 240, 40]);

        let mut dyes = std::collections::HashMap::new();
        dyes.insert(
            "hair".to_string(),
            viewer::materials::Dye::colours([40, 30, 20], [80, 60, 40]),
        );
        let look = AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "hair".into(),
                        model: 1,
                        mesh: "/resources/art/horns.gr2".into(),
                        material: Some("/resources/art/horns_skinb.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    Part {
                        slot: "hair".into(),
                        model: 2,
                        mesh: "/resources/art/band.gr2".into(),
                        material: Some("/resources/art/band_garment.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    Part {
                        slot: "hair".into(),
                        model: 3,
                        mesh: "/resources/art/hair.gr2".into(),
                        material: Some("/resources/art/hair_hairc.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    // Same SkinB material in `hand` slot (hair: None, skin_by_shader: false):
                    // `done` must keep both entries distinct.
                    Part {
                        slot: "hand".into(),
                        model: 4,
                        mesh: "/resources/art/hand.gr2".into(),
                        material: Some("/resources/art/horns_skinb.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: Some(fmt_swtor::mat::SurfacePalette {
                hue: 0.25,
                saturation: 0.6,
                brightness: 0.05,
                contrast: 1.0,
                ..Default::default()
            }),
            dyes,
            face: FaceLayers::default(),
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models: Default::default(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        // Painted from what the look's materials were decoded into: the other
        // install has none of the files, so nothing can be read again.
        let decoded = decode_look_materials(&install_worker, &look.material_jobs());
        let empty_dir = base_tmp.join("empty");
        std::fs::create_dir_all(empty_dir.join("Assets")).unwrap();
        std::fs::write(
            empty_dir.join("Assets/main_test_1.tor"),
            tor_vfs::myp::build(&[]),
        )
        .unwrap();
        let install_empty = tor_vfs::Install::open(&empty_dir).unwrap();
        install_empty.set_override_dir(None);
        let none_built = Default::default();
        assert!(prepare_look_skins(&install_empty, &look, &[], &none_built).is_empty());
        let skins = prepare_look_skins(
            &install_empty,
            &look,
            decoded.iter().map(|(library, _)| library),
            &none_built,
        );
        assert_eq!(
            skins.len(),
            2,
            "expected PreparedSkin for both hair-slot SkinB and hand-slot SkinB, skipping Garment/HairC"
        );

        let dress_part_base_bytes = |install: &tor_vfs::Install,
                                     part: &Part,
                                     prepared: Vec<viewer::materials::PreparedSkin>|
         -> Vec<u8> {
            let mut lib = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
            lib.add_prepared(prepared);
            let mut materials = Assets::<StandardMaterial>::default();
            let mut images = Assets::<Image>::default();
            let mut untextured = None;
            let mut mat_ms = 0.0;
            let shapes = vec![PieceMesh {
                mesh: Handle::default(),
                has_skin: true,
                group: None,
                used_bones: vec![],
                lod: None,
            }];
            let out = dress_part_shapes(
                install,
                part,
                shapes,
                look.skin,
                look.skin_palette,
                &look.dyes,
                &look.face,
                &mut lib,
                &mut materials,
                &mut images,
                &mut untextured,
                &mut mat_ms,
            );
            let mat = materials.get(&out.pieces[0].material).unwrap();
            let tex = mat.base_color_texture.as_ref().unwrap();
            images.get(tex).unwrap().data.as_ref().unwrap().clone()
        };

        let worker_hair_bytes =
            dress_part_base_bytes(&install_worker, &look.outfit.parts[0], vec![]);
        let main_unprepared_hair_bytes =
            dress_part_base_bytes(&install_main, &look.outfit.parts[0], vec![]);
        assert_ne!(worker_hair_bytes, main_unprepared_hair_bytes);

        let mut lib_prepared =
            viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        lib_prepared.add_prepared(skins);
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut untextured = None;
        let mut mat_ms = 0.0;
        let hair_out = dress_part_shapes(
            &install_main,
            &look.outfit.parts[0],
            vec![PieceMesh {
                mesh: Handle::default(),
                has_skin: true,
                group: None,
                used_bones: vec![],
                lod: None,
            }],
            look.skin,
            look.skin_palette,
            &look.dyes,
            &look.face,
            &mut lib_prepared,
            &mut materials,
            &mut images,
            &mut untextured,
            &mut mat_ms,
        );
        let hand_out = dress_part_shapes(
            &install_main,
            &look.outfit.parts[3],
            vec![PieceMesh {
                mesh: Handle::default(),
                has_skin: true,
                group: None,
                used_bones: vec![],
                lod: None,
            }],
            look.skin,
            look.skin_palette,
            &look.dyes,
            &look.face,
            &mut lib_prepared,
            &mut materials,
            &mut images,
            &mut untextured,
            &mut mat_ms,
        );

        let hair_tex = materials
            .get(&hair_out.pieces[0].material)
            .unwrap()
            .base_color_texture
            .as_ref()
            .unwrap();
        let hand_tex = materials
            .get(&hand_out.pieces[0].material)
            .unwrap()
            .base_color_texture
            .as_ref()
            .unwrap();
        assert_eq!(
            images.get(hair_tex).unwrap().data.as_ref().unwrap(),
            &worker_hair_bytes,
            "hair-slot SkinB must hit PreparedSkin without main-thread skin painting"
        );
        assert_eq!(
            images.get(hand_tex).unwrap().data.as_ref().unwrap(),
            &worker_hair_bytes,
            "hand-slot SkinB must also hit its own PreparedSkin without deduplication collision"
        );

        // A second look in the same skins has nothing left to paint, and
        // neither has one whose materials are built.
        let mut painted = Default::default();
        assert!(!LookSkins::of(&look, &mut painted).is_empty());
        assert!(LookSkins::of(&look, &mut painted).is_empty());
        let built = lib_prepared.built_skins();
        assert!(prepare_look_skins(&install_worker, &look, &[], &built).is_empty());
        let mut other = look.clone();
        other.skin_palette.as_mut().unwrap().hue = 0.5;
        assert_eq!(
            prepare_look_skins(&install_worker, &other, &[], &built).len(),
            2,
            "another skin colour is still painted"
        );

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    /// A look decoded and painted on workers, then dressed against an install
    /// that holds no files. Whatever the main thread had to read for itself
    /// would be missing from the result.
    #[test]
    fn a_look_made_ahead_is_dressed_without_reading_and_uses_the_gpu_palette() {
        // A 4 x 4 `DXT5` texture of opaque red.
        let mut red = vec![0u8; 128];
        red[0..4].copy_from_slice(b"DDS ");
        red[4] = 124;
        red[12] = 4;
        red[16] = 4;
        red[76] = 32;
        red[80] = 4;
        red[84..88].copy_from_slice(b"DXT5");
        red.extend([255, 255, 0, 0, 0, 0, 0, 0, 0, 0xF8, 0, 0xF8, 0, 0, 0, 0]);
        let material = |derived: &str| {
            let maps = [
                ("DiffuseMap", "c_d"),
                ("GlossMap", "c_s"),
                ("PaletteMap", "c_h"),
                ("PaletteMaskMap", "c_m"),
            ]
            .map(|(semantic, map)| {
                format!(
                    "<input><semantic>{semantic}</semantic><type>texture</type>\
                     <value>\\art\\{map}</value></input>"
                )
            });
            format!(
                "<Material><Derived>{derived}</Derived><AlphaMode>None</AlphaMode>{}</Material>",
                maps.concat()
            )
        };
        let (skin, garment) = (material("SkinB"), material("Garment"));
        let files: &[(&str, &[u8])] = &[
            ("/resources/art/head.mat", skin.as_bytes()),
            ("/resources/art/hand.mat", skin.as_bytes()),
            ("/resources/art/robe.mat", garment.as_bytes()),
            ("/resources/art/twilek.mat", garment.as_bytes()),
            ("/resources/art/wrap.mat", garment.as_bytes()),
            ("/resources/art/c_d.dds", &red),
            ("/resources/art/c_s.dds", &red),
            ("/resources/art/c_h.dds", &red),
            ("/resources/art/c_m.dds", &red),
            ("/resources/art/face.dds", &red),
        ];
        let base = std::env::temp_dir().join(format!("openhero-look-ahead-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let open = |name: &str, files: &[(&str, &[u8])]| {
            let dir = base.join(name);
            std::fs::create_dir_all(dir.join("Assets")).unwrap();
            let built: Vec<_> = files
                .iter()
                .map(|(path, bytes)| (tor_vfs::hash::file_hash(path), *bytes, false))
                .collect();
            std::fs::write(
                dir.join("Assets/main_test_1.tor"),
                tor_vfs::myp::build(&built),
            )
            .unwrap();
            let install = tor_vfs::Install::open(&dir).unwrap();
            install.set_override_dir(None);
            install
        };
        let install = open("full", files);
        let empty = open("empty", &[]);

        let part = |slot: &str, name: &str| Part {
            slot: slot.into(),
            model: 1,
            mesh: format!("/resources/art/{name}.gr2"),
            material: Some(format!("/resources/art/{name}.mat")),
            overrides: vec![],
            attachments: vec![],
            skin_group: None,
        };
        let look = AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    part("head", "head"),
                    part("hand", "hand"),
                    part("chest", "robe"),
                    part("hair", "twilek"),
                    // A garment in a skin slot is worn as skin.
                    part("hand", "wrap"),
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: Some([63, 106, 109]),
            skin_palette: Some(fmt_swtor::mat::SurfacePalette {
                hue: 0.45,
                saturation: 0.7,
                contrast: 1.0,
                ..Default::default()
            }),
            dyes: std::collections::HashMap::from([(
                "chest".to_string(),
                viewer::materials::Dye::colours([20, 30, 40], [50, 60, 70]),
            )]),
            face: FaceLayers {
                complexion: Some("/resources/art/face.dds".into()),
                ..Default::default()
            },
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models: Default::default(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let made = decode_look_materials(&install, &look.material_jobs());
        let painted = paint_looks(
            &empty,
            &[LookSkins::of(&look, &mut Default::default())],
            &made,
        );
        assert!(
            painted.is_empty(),
            "a head's pixels are still to be decoded"
        );
        let painted = paint_looks(
            &install,
            &[LookSkins::of(&look, &mut Default::default())],
            &made,
        );
        assert_eq!(painted.len(), 2, "the head and the garment worn as skin");

        let mut library = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        library.absorb_gpu_images(viewer::materials::prebuild_gpu_images(
            made.iter().map(|(made, _)| made),
        ));
        let images = viewer::materials::prebuild_images(made.iter().map(|(made, _)| made));
        library.absorb_with_images(made.into_iter().map(|(made, _)| made).collect(), images);
        library.add_prepared(painted);
        let read = library.textures_read();

        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let (mut untextured, mut material_ms) = (None, 0.0);
        let palettes: Vec<bool> = look
            .outfit
            .parts
            .iter()
            .map(|part| {
                let shape = PieceMesh {
                    mesh: Handle::default(),
                    has_skin: true,
                    group: None,
                    used_bones: vec![],
                    lod: None,
                };
                let out = dress_part_shapes(
                    &empty,
                    part,
                    vec![shape],
                    look.skin,
                    look.skin_palette,
                    &look.dyes,
                    &look.face,
                    &mut library,
                    &mut materials,
                    &mut images,
                    &mut untextured,
                    &mut material_ms,
                );
                let piece = &out.pieces[0];
                let material = materials.get(&piece.material).unwrap();
                assert!(material.base_color_texture.is_some(), "{}", part.mesh);
                piece.palette.is_some()
            })
            .collect();
        // The head and the garment worn as skin were painted by a worker, so
        // the shader must not paint them again. It paints all the others.
        assert_eq!(palettes, [false, true, true, true, false]);
        assert!(untextured.is_none());
        assert_eq!(library.textures_read(), read, "nothing is decoded again");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn twilek_hair_slot_garment_tints_lekku_with_skin_color() {
        fn make_dds_pixels(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
            let mut out = vec![0u8; 128];
            out[0..4].copy_from_slice(b"DDS ");
            out[4..8].copy_from_slice(&124u32.to_le_bytes());
            out[12..16].copy_from_slice(&height.to_le_bytes());
            out[16..20].copy_from_slice(&width.to_le_bytes());
            out[76..80].copy_from_slice(&32u32.to_le_bytes());
            out[88..92].copy_from_slice(&32u32.to_le_bytes());
            for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
                .iter()
                .enumerate()
            {
                out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
            }
            for rgba in pixels {
                out.extend_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
            }
            out
        }

        let dir =
            std::env::temp_dir().join(format!("openhero-twilek-lekku-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("resources/art")).unwrap();
        let twilek_mat = b"<Material><Derived>Garment</Derived><AlphaMode>None</AlphaMode>\
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\twilek_d</value></input>\
            <input><semantic>GlossMap</semantic><type>texture</type><value>\\art\\twilek_s</value></input>\
            <input><semantic>PaletteMap</semantic><type>texture</type><value>\\art\\twilek_pal</value></input>\
            <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\\art\\twilek_pm</value></input>\
            </Material>";
        std::fs::write(
            dir.join("resources/art/hair_twilek_non_a03.mat"),
            twilek_mat,
        )
        .unwrap();
        std::fs::write(dir.join("resources/art/band_plain.mat"), twilek_mat).unwrap();
        std::fs::write(
            dir.join("resources/art/twilek_d.dds"),
            make_dds_pixels(2, 1, &[[180, 150, 130, 255], [40, 40, 45, 255]]),
        )
        .unwrap();
        std::fs::write(
            dir.join("resources/art/twilek_s.dds"),
            make_dds_pixels(2, 1, &[[128, 128, 128, 255], [128, 128, 128, 255]]),
        )
        .unwrap();
        std::fs::write(
            dir.join("resources/art/twilek_pal.dds"),
            make_dds_pixels(2, 1, &[[200, 140, 140, 200], [40, 40, 45, 200]]),
        )
        .unwrap();
        std::fs::write(
            dir.join("resources/art/twilek_pm.dds"),
            make_dds_pixels(2, 1, &[[255, 0, 0, 255], [0, 0, 0, 255]]),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        install.set_override_dir(Some(dir.clone()));

        let twilek_part = viewer::appearance::Part {
            slot: "hair".into(),
            model: 1,
            mesh: "/resources/art/hair_twilek_bfa_non_a03.gr2".into(),
            material: Some("/resources/art/hair_twilek_non_a03.mat".into()),
            overrides: vec![],
            attachments: vec![],
            skin_group: None,
        };
        let band_part = viewer::appearance::Part {
            slot: "hair".into(),
            model: 2,
            mesh: "/resources/art/band.gr2".into(),
            material: Some("/resources/art/band_plain.mat".into()),
            overrides: vec![],
            attachments: vec![],
            skin_group: None,
        };

        let mut dyes = std::collections::HashMap::new();
        dyes.insert(
            "hair".to_string(),
            viewer::materials::Dye::colours([60, 50, 40], [20, 20, 20]),
        );
        let skin_pal = fmt_swtor::mat::SurfacePalette {
            hue: 0.45,
            saturation: 0.7,
            brightness: -0.1,
            contrast: 1.0,
            ..Default::default()
        };

        let dress_bytes = |part: &viewer::appearance::Part| -> Vec<u8> {
            let mut lib = viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
            let mut materials = Assets::<StandardMaterial>::default();
            let mut images = Assets::<Image>::default();
            let mut untextured = None;
            let mut mat_ms = 0.0;
            let out = dress_part_shapes(
                &install,
                part,
                vec![PieceMesh {
                    mesh: Handle::default(),
                    has_skin: true,
                    group: None,
                    used_bones: vec![],
                    lod: None,
                }],
                Some([63, 106, 109]),
                Some(skin_pal),
                &dyes,
                &viewer::materials::FaceLayers::default(),
                &mut lib,
                &mut materials,
                &mut images,
                &mut untextured,
                &mut mat_ms,
            );
            let mat = materials.get(&out.pieces[0].material).unwrap();
            let tex = mat.base_color_texture.as_ref().unwrap();
            images.get(tex).unwrap().data.as_ref().unwrap().clone()
        };

        let twilek_bytes = dress_bytes(&twilek_part);
        let band_bytes = dress_bytes(&band_part);
        // Pixel 0 (mask red=255): Twi'lek lekku must be tinted differently from untinted Garment.
        assert_ne!(&twilek_bytes[0..4], &band_bytes[0..4]);
        // Pixel 1 (mask=0): unmasked headband must remain untouched.
        assert_eq!(&twilek_bytes[4..8], &band_bytes[4..8]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn viewer_model_skinned_gpu_overflow_bones_and_empty_unweighted_edge_cases() {
        let skeleton = make_test_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);

        // Empty model (0 vertices, 0 indices)
        let empty_model = Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "empty".into(),
                vertex_size: 24,
                vertices: vec![],
                indices: vec![],
                pieces: vec![],
                bones: vec![],
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        assert!(
            viewer::model::skinned_gpu_with_compiled(&empty_model, &compiled, &Default::default())
                .is_empty()
        );

        // All-unweighted mesh must be skipped by both skinned_with and skinned_gpu_with_compiled
        let mut all_unweighted = make_grid_mesh("unweighted", vec!["Root".into()], 4, 4, 0);
        for v in &mut all_unweighted.meshes[0].vertices {
            v.weights = [0.0; 4];
        }
        assert!(
            viewer::model::skinned_with(&all_unweighted, &skeleton, &Default::default()).is_empty()
        );
        assert!(
            viewer::model::skinned_gpu_with_compiled(
                &all_unweighted,
                &compiled,
                &Default::default()
            )
            .is_empty()
        );

        // >= 1024 bone indices (overflow path beyond [u64; 16]) + partial unweighted vertices + UV_1 / UV_2
        let bone_names = vec![
            "Root".to_string(),
            "overflow_1023".to_string(),
            "overflow_1024".to_string(),
            "overflow_1025".to_string(),
            "overflow_65535".to_string(),
        ];
        let extra = std::collections::HashMap::from([
            ("overflow_1023".to_string(), 1023usize),
            ("overflow_1024".to_string(), 1024usize),
            ("overflow_1025".to_string(), 1025usize),
            ("overflow_65535".to_string(), 65535usize),
        ]);
        let mut overflow_model = make_grid_mesh("overflow_cloth", bone_names, 6, 6, 5);
        // Put high bone indices in submesh 1 only (keeping submesh 0 on Root + 1023)
        // and populate distinct UV_1 / UV_2 coordinates.
        for (idx, v) in overflow_model.meshes[0].vertices.iter_mut().enumerate() {
            v.uv[1] = [0.25 + idx as f32 * 0.01, 0.5];
            v.uv[2] = [0.75, 0.25 + idx as f32 * 0.01];
            if idx < 18 {
                v.bones = [0, 1, 0, 0];
            } else {
                v.bones = [4, 2, 3, 1];
                if v.weights[0] > 0.0 {
                    v.weights = [0.25, 0.25, 0.25, 0.25];
                }
            }
        }
        let cpu = viewer::model::skinned_with(&overflow_model, &skeleton, &extra);
        let gpu = viewer::model::skinned_gpu_with_compiled(&overflow_model, &compiled, &extra);
        assert_eq!(cpu.len(), 2);
        assert_eq!(gpu.len(), 2);
        for (c, g) in cpu.iter().zip(&gpu) {
            assert_meshes_bit_identical(&c.mesh, &g.mesh);
            assert!(g.mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some());
            assert!(
                g.mesh
                    .attribute(viewer::animated_uv::ATTRIBUTE_UV_2)
                    .is_some()
            );
            let Some(bevy::mesh::VertexAttributeValues::Uint16x4(ji)) =
                g.mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
            else {
                panic!();
            };
            let Some(bevy::mesh::VertexAttributeValues::Float32x4(jw)) =
                g.mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)
            else {
                panic!();
            };
            let mut expected: Vec<u16> = ji
                .iter()
                .zip(jw)
                .flat_map(|(j, w)| (0..4).filter_map(move |s| (w[s] > 0.0).then_some(j[s])))
                .collect();
            expected.sort_unstable();
            expected.dedup();
            assert_eq!(g.used_bones, expected);
        }
        assert!(
            gpu[1].used_bones.contains(&1023)
                && gpu[1].used_bones.contains(&1024)
                && gpu[1].used_bones.contains(&1025)
                && gpu[1].used_bones.contains(&65535),
            "overflow bones missing from used_bones: {:?}",
            gpu[1].used_bones
        );
    }

    #[test]
    fn bind_skins_rapid_drop_realloc_remove_across_worlds() {
        let mut world_a = World::new();
        world_a.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched_a = Schedule::default();
        sched_a.add_systems(bind_skins);

        let mut world_b = World::new();
        world_b.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut sched_b = Schedule::default();
        sched_b.add_systems(bind_skins);

        let spawn_body =
            |world: &mut World, set: &std::sync::Arc<AnimationSet>, extra_cloth: usize| -> Entity {
                let piece = world
                    .spawn((Transform::IDENTITY, Visibility::Inherited))
                    .id();
                let joints: Vec<Entity> = (0..set.skeleton.skeleton.len() + extra_cloth)
                    .map(|_| {
                        world
                            .spawn((
                                Transform::IDENTITY,
                                Visibility::Inherited,
                                GlobalTransform::IDENTITY,
                            ))
                            .id()
                    })
                    .collect();
                let mut inverse_bind = set.base_inverse_binds.clone();
                inverse_bind.resize(
                    set.base_inverse_binds.len() + extra_cloth,
                    bevy::math::Mat4::IDENTITY,
                );
                let root = world
                    .spawn((Transform::IDENTITY, Visibility::Inherited))
                    .id();
                world.entity_mut(root).insert(SkinnedBody {
                    set: set.clone(),
                    joints: joints.clone(),
                    active_joints: joints.into_iter().enumerate().collect(),
                    helper_joint: None,
                    pieces: vec![piece],
                    speaks: false,
                    body_type: "bmn".into(),
                    spawner: None,
                    weights: idle_weights(),
                    phase: 0.0,
                    aim: 0.0,
                    cutscene_anim: Default::default(),
                    weapon: None,
                    weapon_color: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    ranged_weapon: None,
                    weapon_homes: vec![],
                    stowed: false,
                    stow_wait: 0.0,
                    melee_pieces: vec![],
                    ranged_pieces: vec![],
                    weapon_drawn: false,
                    melee_sound_type: None,
                    melee_offhand_sound_type: None,
                    ranged_sound_type: None,
                    ranged_offhand_sound_type: None,
                    placement: Transform::IDENTITY,
                    head_pieces: vec![],
                    helmet_pieces: vec![],
                    helmet_hidden: false,
                    look_at_target: None,
                    look_at_yaw: 0.0,
                    look_at_pitch: 0.0,
                    inverse_bind,
                    cloth: vec![],
                    snap_cloth_only: false,
                    cloth_skipped_secs: 0.0,
                    scratch: Default::default(),
                    posed_once: false,
                    shadow_culled: false,
                    last_reported_weapon: None,
                    last_aabb: None,
                });
                piece
            };

        for cycle in 0..32 {
            let set = make_test_animation_set(make_test_skeleton());
            let p_a1 = spawn_body(&mut world_a, &set, 0);
            let p_a2 = spawn_body(&mut world_a, &set, 0);
            let p_ac = spawn_body(&mut world_a, &set, 84);
            let p_b1 = spawn_body(&mut world_b, &set, 0);
            sched_a.run(&mut world_a);
            world_a.flush();
            sched_b.run(&mut world_b);
            world_b.flush();

            let h_a1 = world_a
                .get::<bevy::mesh::skinning::SkinnedMesh>(p_a1)
                .unwrap()
                .inverse_bindposes
                .clone();
            let h_a2 = world_a
                .get::<bevy::mesh::skinning::SkinnedMesh>(p_a2)
                .unwrap()
                .inverse_bindposes
                .clone();
            let h_ac = world_a
                .get::<bevy::mesh::skinning::SkinnedMesh>(p_ac)
                .unwrap()
                .inverse_bindposes
                .clone();
            let h_b1 = world_b
                .get::<bevy::mesh::skinning::SkinnedMesh>(p_b1)
                .unwrap()
                .inverse_bindposes
                .clone();

            assert_eq!(
                h_a1.id(),
                h_a2.id(),
                "cycle {cycle}: non-cloth handles must match in world_a"
            );
            assert_ne!(
                h_a1.id(),
                h_ac.id(),
                "cycle {cycle}: cloth body must not share non-cloth bindposes"
            );
            {
                let assets_a =
                    world_a.resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
                let assets_b =
                    world_b.resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
                assert_eq!(
                    assets_a.get(h_a1.id()).unwrap().len(),
                    set.base_inverse_binds.len()
                );
                assert_eq!(
                    assets_a.get(h_ac.id()).unwrap().len(),
                    set.base_inverse_binds.len() + 84
                );
                assert_eq!(
                    assets_b.get(h_b1.id()).unwrap().len(),
                    set.base_inverse_binds.len()
                );
            }

            if cycle % 2 == 0 {
                world_a
                    .resource_mut::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
                    .remove(h_a1.id());
                let p_a3 = spawn_body(&mut world_a, &set, 0);
                sched_a.run(&mut world_a);
                world_a.flush();
                let h_a3 = world_a
                    .get::<bevy::mesh::skinning::SkinnedMesh>(p_a3)
                    .unwrap()
                    .inverse_bindposes
                    .clone();
                assert_ne!(h_a3.id(), h_a1.id());
                assert!(
                    world_a
                        .resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
                        .contains(h_a3.id())
                );
            }
            drop(set);
        }
    }

    #[test]
    fn prepare_look_skins_matches_dress_part_shapes_across_slots_and_face_layers() {
        fn make_dds(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
            let mut out = vec![0u8; 128];
            out[0..4].copy_from_slice(b"DDS ");
            out[4..8].copy_from_slice(&124u32.to_le_bytes());
            out[12..16].copy_from_slice(&height.to_le_bytes());
            out[16..20].copy_from_slice(&width.to_le_bytes());
            out[76..80].copy_from_slice(&32u32.to_le_bytes());
            out[88..92].copy_from_slice(&32u32.to_le_bytes());
            for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
                .iter()
                .enumerate()
            {
                out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
            }
            let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
            for _ in 0..width * height {
                out.extend_from_slice(&bgra);
            }
            out
        }

        fn make_install(
            dir: &std::path::Path,
            skin_rgba: [u8; 4],
            scar_rgba: [u8; 4],
        ) -> tor_vfs::Install {
            let skinb_head = b"<Material><Derived>SkinB</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\skin_d</value></input>\
                <input><semantic>RotationMap1</semantic><type>texture</type><value>\\art\\skin_n</value></input>\
                <input><semantic>PaletteMap</semantic><type>texture</type><value>\\art\\skin_pal</value></input>\
                <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\\art\\skin_pm</value></input>\
                </Material>";
            let eye_mat = b"<Material><Derived>Eye</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\eye_d</value></input>\
                </Material>";
            let garment_mat = b"<Material><Derived>Garment</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\armor_d</value></input>\
                </Material>";
            let hairc_mat = b"<Material><Derived>HairC</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\hair_d</value></input>\
                </Material>";
            let skin_d = make_dds(4, 4, skin_rgba);
            let skin_n = make_dds(4, 4, [0, 128, 255, 128]);
            let pal = make_dds(2, 2, [200, 150, 120, 255]);
            let pm = make_dds(2, 2, [255, 0, 0, 255]);
            let layer_comp = make_dds(4, 4, [180, 140, 110, 64]);
            let layer_cosm = make_dds(4, 4, [200, 40, 80, 96]);
            let layer_scar = make_dds(4, 4, scar_rgba);
            let layer_paint = make_dds(4, 4, [20, 20, 180, 80]);
            let eye_d = make_dds(4, 4, [40, 120, 220, 255]);
            let armor_d = make_dds(4, 4, [100, 100, 110, 255]);
            let hair_d = make_dds(4, 4, [160, 120, 60, 255]);

            let files: &[(&str, &[u8], bool)] = &[
                ("/resources/art/head_skin.mat", skinb_head, false),
                ("/resources/art/hand_skin.mat", skinb_head, false),
                ("/resources/art/bare_skin.mat", skinb_head, false),
                ("/resources/art/eye.mat", eye_mat, false),
                ("/resources/art/chest_armor.mat", garment_mat, false),
                ("/resources/art/beard_hairc.mat", hairc_mat, false),
                ("/resources/art/skin_d.dds", &skin_d, false),
                ("/resources/art/skin_n.dds", &skin_n, false),
                ("/resources/art/skin_pal.dds", &pal, false),
                ("/resources/art/skin_pm.dds", &pm, false),
                ("/resources/art/layer_comp.dds", &layer_comp, false),
                ("/resources/art/layer_cosm.dds", &layer_cosm, false),
                ("/resources/art/layer_scar.dds", &layer_scar, false),
                ("/resources/art/layer_paint.dds", &layer_paint, false),
                ("/resources/art/eye_d.dds", &eye_d, false),
                ("/resources/art/armor_d.dds", &armor_d, false),
                ("/resources/art/hair_d.dds", &hair_d, false),
            ];
            std::fs::create_dir_all(dir.join("Assets")).unwrap();
            let built: Vec<_> = files
                .iter()
                .map(|(p, d, z)| (tor_vfs::hash::file_hash(p), *d, *z))
                .collect();
            std::fs::write(
                dir.join("Assets/main_test_1.tor"),
                tor_vfs::myp::build(&built),
            )
            .unwrap();
            let install = tor_vfs::Install::open(dir).unwrap();
            install.set_override_dir(None);
            install
        }

        let base_tmp =
            std::env::temp_dir().join(format!("openhero-look-skins-all-{}", std::process::id()));
        let worker_dir = base_tmp.join("worker");
        let main_dir = base_tmp.join("main");
        let _ = std::fs::remove_dir_all(&base_tmp);
        let install_worker = make_install(&worker_dir, [210, 150, 120, 255], [140, 160, 140, 200]);
        let install_main = make_install(&main_dir, [10, 240, 10, 255], [20, 20, 20, 200]);

        let dyes = std::collections::HashMap::from([
            (
                "chest".to_string(),
                viewer::materials::Dye::colours([20, 30, 40], [50, 60, 70]),
            ),
            (
                "hair".to_string(),
                viewer::materials::Dye::colours([90, 60, 30], [110, 80, 40]),
            ),
            (
                "facehair".to_string(),
                viewer::materials::Dye::colours([15, 25, 35], [45, 55, 65]),
            ),
            (
                "eyes".to_string(),
                viewer::materials::Dye::colours([10, 100, 200], [10, 100, 200]),
            ),
        ]);

        let look = AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    // head with eye override + face layers
                    Part {
                        slot: "head".into(),
                        model: 1,
                        mesh: "/resources/art/head.gr2".into(),
                        material: Some("/resources/art/head_skin.mat".into()),
                        overrides: vec![(1, "/resources/art/eye.mat".into())],
                        attachments: vec![],
                        skin_group: None,
                    },
                    // hand
                    Part {
                        slot: "hand".into(),
                        model: 2,
                        mesh: "/resources/art/hand.gr2".into(),
                        material: Some("/resources/art/hand_skin.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    // chest with bare-skin override group 1
                    Part {
                        slot: "chest".into(),
                        model: 3,
                        mesh: "/resources/art/chest.gr2".into(),
                        material: Some("/resources/art/chest_armor.mat".into()),
                        overrides: vec![(1, "/resources/art/bare_skin.mat".into())],
                        attachments: vec![],
                        skin_group: Some(fmt_swtor::appearance::SkinGroup::both(1)),
                    },
                    // facehair non-cyber (uses hair dye)
                    Part {
                        slot: "facehair".into(),
                        model: 4,
                        mesh: "/resources/art/beard.gr2".into(),
                        material: Some("/resources/art/beard_hairc.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    // facehair cyber (uses facehair slot dye, NOT hair dye)
                    Part {
                        slot: "facehair".into(),
                        model: 5,
                        mesh: "/resources/art/cyber_beard.gr2".into(),
                        material: Some("/resources/art/chest_armor.mat".into()),
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: Some([220, 175, 145]),
            skin_palette: None,
            dyes,
            face: viewer::appearance::FaceLayers {
                complexion: Some("/resources/art/layer_comp.dds".into()),
                cosmetics: Some("/resources/art/layer_cosm.dds".into()),
                scar: Some("/resources/art/layer_scar.dds".into()),
                facepaint: Some("/resources/art/layer_paint.dds".into()),
            },
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models: Default::default(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let skins = prepare_look_skins(&install_worker, &look, &[], &Default::default());
        assert_eq!(
            skins.len(),
            3,
            "expected head, hand, and chest bare-skin PreparedSkins"
        );

        let mut lib_worker_ref =
            viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        let mut lib_main_prepared =
            viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
        lib_main_prepared.add_prepared(skins);

        let mut mats_ref = Assets::<StandardMaterial>::default();
        let mut imgs_ref = Assets::<Image>::default();
        let mut mats_prep = Assets::<StandardMaterial>::default();
        let mut imgs_prep = Assets::<Image>::default();

        // Check head (group 0 = skin + face layers + scar; group 1 = eyes),
        // hand (group 0 = skin without face layers),
        // chest (group 0 = armor; group 1 = bare skin without dye).
        let checks: &[(usize, Option<u32>, bool)] = &[
            (0, Some(0), true),
            (0, Some(1), false),
            (1, Some(0), true),
            (2, Some(0), false),
            (2, Some(1), true),
            (3, Some(0), false),
            (4, Some(0), false),
        ];
        for &(part_idx, group, expect_skin_hit) in checks {
            let part = &look.outfit.parts[part_idx];
            let mut untextured = None;
            let mut mat_ms = 0.0;
            let out_ref = dress_part_shapes(
                &install_worker,
                part,
                vec![PieceMesh {
                    mesh: Handle::default(),
                    has_skin: true,
                    group,
                    used_bones: vec![],
                    lod: None,
                }],
                look.skin,
                look.skin_palette,
                &look.dyes,
                &look.face,
                &mut lib_worker_ref,
                &mut mats_ref,
                &mut imgs_ref,
                &mut untextured,
                &mut mat_ms,
            );
            let out_prep = dress_part_shapes(
                &install_main,
                part,
                vec![PieceMesh {
                    mesh: Handle::default(),
                    has_skin: true,
                    group,
                    used_bones: vec![],
                    lod: None,
                }],
                look.skin,
                look.skin_palette,
                &look.dyes,
                &look.face,
                &mut lib_main_prepared,
                &mut mats_prep,
                &mut imgs_prep,
                &mut untextured,
                &mut mat_ms,
            );
            let mat_ref = mats_ref.get(&out_ref.pieces[0].material).unwrap();
            let mat_prep = mats_prep.get(&out_prep.pieces[0].material).unwrap();
            assert_eq!(out_ref.pieces[0].is_eye, out_prep.pieces[0].is_eye);
            if expect_skin_hit {
                let b_ref = imgs_ref
                    .get(mat_ref.base_color_texture.as_ref().unwrap())
                    .unwrap()
                    .data
                    .as_ref()
                    .unwrap();
                let b_prep = imgs_prep
                    .get(mat_prep.base_color_texture.as_ref().unwrap())
                    .unwrap()
                    .data
                    .as_ref()
                    .unwrap();
                assert_eq!(
                    b_ref, b_prep,
                    "part {part_idx} group {group:?} diffuse must hit PreparedSkin"
                );
                if let (Some(n_ref), Some(n_prep)) =
                    (&mat_ref.normal_map_texture, &mat_prep.normal_map_texture)
                {
                    assert_eq!(
                        imgs_ref.get(n_ref).unwrap().data,
                        imgs_prep.get(n_prep).unwrap().data,
                        "part {part_idx} group {group:?} normal/scar must match"
                    );
                }
            } else {
                // Non-skin groups (eyes, armor, hair, cyber facehair) use install_main's own textures
                assert_eq!(mat_ref.base_color, mat_prep.base_color);
            }
        }

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn drawn_for_show_ownership_between_saber_blades_and_holster_weapons() {
        use swtor_world::clipset::{Stance, Weapon};

        // Driven + DrawnForShow outside conversation: saber_blades lights, holster_weapons skips.
        assert!(driven_saber_lit(Stance::Normal, false, true));
        assert!(!holster_owns_body(true, false));

        // Driven without DrawnForShow outside conversation and not in combat: saber_blades extinguishes, holster_weapons skips.
        assert!(!driven_saber_lit(Stance::Normal, false, false));
        assert!(driven_saber_lit(
            Stance::Combat(Weapon::Saber),
            false,
            false
        ));
        assert!(!holster_owns_body(true, false));

        // Driven during conversation: holster_weapons owns it (saber_blades returns early on game.talk.is_some()).
        assert!(holster_owns_body(true, true));

        // Non-driven + DrawnForShow: holster_weapons owns it.
        assert!(holster_owns_body(false, false));
    }

    /// A world with the weapon systems in the order the program runs them.
    fn weapon_world() -> (World, Schedule) {
        let mut world = World::new();
        world.insert_resource(make_test_game());
        world.init_resource::<Time>();
        world.init_resource::<driven::CombatSoundQueue>();
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                placed_idle::hold_idle_weapons,
                keep_scene_weapons,
                saber_blades,
                stow_weapons,
                holster_weapons,
                end_hums_of_gone_bodies,
            )
                .chain(),
        );
        (world, schedule)
    }

    /// An actor with a lightsaber, dressed as the program dresses one, with a
    /// hand and a hip to put it on. Answers the body, the blade's anchor, the
    /// hand and the hip.
    fn dress_saber_actor(world: &mut World, name: &str, id: u32) -> [Entity; 4] {
        let set = make_test_animation_set(make_test_skeleton());
        let root = world
            .spawn((
                Transform::IDENTITY,
                Visibility::Inherited,
                fx::FxId(EntityId(id)),
            ))
            .id();
        let blade = OutfitPiece {
            weapon_fx: Some(WeaponFxSpec {
                fx_spec: "all_lightsaber_dynamic".into(),
                hue_name: None,
                weapon_color: "red".into(),
                hand: "RIGHT",
                point: "fx_saber".into(),
                saber: true,
                other_hilt: false,
                tuning: None,
            }),
            mesh: None,
            has_skin: false,
            used_bones: vec![],
            lod: None,
            material: Handle::default(),
            is_eye: false,
            shader: None,
            palette: None,
            transform: Transform::IDENTITY,
        };
        let outfit = OutfitAssets {
            parts: vec![OutfitPart {
                slot: "mainhand".into(),
                pieces: vec![blade],
                weapon: Some(swtor_world::clipset::Weapon::Saber),
                on_back: false,
                stow: None,
                muzzle: None,
                weapon_attachments: vec![],
                weapon_color: None,
            }],
            notes: vec![],
            cloth: vec![],
            cloth_inverse_binds: vec![],
        };
        attach_outfit(
            &mut world.commands(),
            &set,
            root,
            outfit,
            false,
            ("bmn", Some(name)),
        );
        world.flush();
        let [hand, hip] = [(); 2].map(|()| world.spawn((Transform::IDENTITY, ChildOf(root))).id());
        let mut body = world.get_mut::<SkinnedBody>(root).unwrap();
        let anchor = body.melee_pieces[0];
        body.weapon_homes = vec![(anchor, hand, hip)];
        [root, anchor, hand, hip]
    }

    fn set_talk(world: &mut World, name: Option<&str>) {
        let talk = name.map(|name| viewer::state::Talk {
            walk: viewer::talk::Walk::new(fmt_swtor::cnv::Conversation::default(), 0),
            selected: 0,
            lit_at: None,
            name: name.into(),
            bank: None,
            voiced: None,
            voice: Default::default(),
            unvoiced: 0.0,
            stop_voice: false,
            speakers: Default::default(),
            speaker_fqns: Default::default(),
            lines: Default::default(),
            wheel_lines: Default::default(),
            generic: Default::default(),
            generic_bank: None,
            class: String::new(),
            female: false,
            director: None,
            film: None,
            shot: None,
            framed: None,
            npc: None,
            npc_position: None,
            faced: None,
            held: false,
        });
        world.resource_mut::<Game>().talk = talk;
    }

    fn blade_lit(world: &World, anchor: Entity) -> bool {
        world.get::<driven::WeaponFxAnchor>(anchor).unwrap().lit
    }

    /// The hums started (`true`) and stopped (`false`) since the last call.
    fn hums(world: &mut World) -> Vec<bool> {
        std::mem::take(&mut world.resource_mut::<driven::CombatSoundQueue>().0)
            .iter()
            .map(|event| event.start_loop.is_some())
            .collect()
    }

    fn idle_clip() -> std::sync::Arc<fmt_swtor::jba::Jba> {
        std::sync::Arc::new(fmt_swtor::jba::Jba {
            length: 4.0,
            fps: 30.0,
            frames: 121,
            bones: vec![],
            root_motion: Default::default(),
        })
    }

    #[test]
    fn an_idle_holds_its_weapon_until_it_ends() {
        use swtor_world::idles::IdleWeaponKind;
        let (mut world, mut schedule) = weapon_world();
        let [npc, anchor, hand, hip] = dress_saber_actor(&mut world, "guard", 7);
        world
            .entity_mut(npc)
            .insert(placed_idle::IdleWeapon::new(IdleWeaponKind::Melee));
        // Without the clip the saber stays on the hip.
        schedule.run(&mut world);
        assert_eq!(world.get::<ChildOf>(anchor).unwrap().parent(), hip);

        let idle = |world: &mut World| {
            let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
            body.cutscene_anim
                .set_placed_idle(idle_clip(), vec![], true, 0.0);
        };
        idle(&mut world);
        schedule.run(&mut world);
        assert_eq!(world.get::<ChildOf>(anchor).unwrap().parent(), hand);
        assert!(blade_lit(&world, anchor));
        // An idle that goes on through a conversation keeps it.
        set_talk(&mut world, Some("cnv.intro"));
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));

        let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
        body.cutscene_anim.clear_posture();
        schedule.run(&mut world);
        assert_eq!(world.get::<ChildOf>(anchor).unwrap().parent(), hip);
        assert!(!blade_lit(&world, anchor));
    }

    #[test]
    fn an_npc_that_notices_a_foe_keeps_its_idles_weapon_until_it_fights() {
        use swtor_world::clipset::{Stance, Weapon};
        use swtor_world::idles::IdleWeaponKind;
        let (mut world, mut schedule) = weapon_world();
        let [npc, saber, hand, _] = dress_saber_actor(&mut world, "guard", 7);
        let set = world.get::<SkinnedBody>(npc).unwrap().set.clone();
        let id = EntityId(7);
        let mut unit = sim::Unit::new(id, 100, [0; 3], true);
        unit.target = Some(PLAYER);
        world.resource_mut::<Game>().world.units.push(unit);
        world.entity_mut(npc).insert((
            Body(id),
            placed_idle::IdleWeapon::new(IdleWeaponKind::Melee),
            driven::Driven::new_for_test(&set, Weapon::Saber, 7),
        ));
        let held = |world: &World| {
            let idle = world.get::<placed_idle::IdleWeapon>(npc).unwrap();
            idle.held()
        };
        // It holds nothing for a fight when it was not in its idle.
        schedule.run(&mut world);
        assert!(!held(&world));

        let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
        body.cutscene_anim
            .set_placed_idle(idle_clip(), vec![], true, 0.0);
        schedule.run(&mut world);
        let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
        body.cutscene_anim.clear_posture();
        schedule.run(&mut world);
        assert!(held(&world));
        assert_eq!(world.get::<ChildOf>(saber).unwrap().parent(), hand);

        // The foe is gone before the first blow.
        world
            .resource_mut::<Game>()
            .world
            .units
            .last_mut()
            .unwrap()
            .target = None;
        schedule.run(&mut world);
        assert!(!held(&world));
        let driver = &world.get::<driven::Driven>(npc).unwrap().driver;
        assert_eq!(driver.stance(), Stance::Normal);
    }

    #[test]
    fn an_idle_with_the_gun_hides_the_saber_of_a_body_with_both() {
        use swtor_world::idles::IdleWeaponKind;
        let (mut world, mut schedule) = weapon_world();
        let [npc, saber, ..] = dress_saber_actor(&mut world, "guard", 7);
        let gun = world.spawn((Visibility::Hidden, ChildOf(npc))).id();
        world
            .entity_mut(npc)
            .insert(placed_idle::IdleWeapon::new(IdleWeaponKind::Ranged));
        let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
        body.ranged_pieces = vec![gun];
        body.cutscene_anim
            .set_placed_idle(idle_clip(), vec![], true, 0.0);
        let seen = |world: &World| {
            [saber, gun].map(|p| world.get::<Visibility>(p) != Some(&Visibility::Hidden))
        };
        schedule.run(&mut world);
        assert_eq!(seen(&world), [false, true]);
        assert!(!blade_lit(&world, saber));
        // The end of a conversation shows the saber again.
        world.entity_mut(saber).insert(Visibility::Inherited);
        world.entity_mut(gun).insert(Visibility::Hidden);
        schedule.run(&mut world);
        assert_eq!(seen(&world), [false, true]);

        let mut body = world.get_mut::<SkinnedBody>(npc).unwrap();
        body.cutscene_anim.clear_posture();
        schedule.run(&mut world);
        assert_eq!(seen(&world), [true, false]);
    }

    #[test]
    fn an_actor_dressed_during_a_talk_waits_for_the_scene_to_draw() {
        let (mut world, mut schedule) = weapon_world();
        set_talk(&mut world, Some("cnv.intro"));
        schedule.run(&mut world);

        let [old, anchor, hand, hip] = dress_saber_actor(&mut world, "harkun", 7);
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        assert!(world.get::<SkinnedBody>(old).unwrap().stowed);
        assert_eq!(world.get::<ChildOf>(anchor).unwrap().parent(), hip);
        assert!(hums(&mut world).is_empty());

        // The scene draws after the body appeared.
        world.get_mut::<SkinnedBody>(old).unwrap().weapon_drawn = true;
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));
        assert_eq!(world.get::<ChildOf>(anchor).unwrap().parent(), hand);
        assert_eq!(hums(&mut world), [true]);

        // Another of the same name keeps its own weapon put away.
        let [_, twin, ..] = dress_saber_actor(&mut world, "harkun", 8);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor) && !blade_lit(&world, twin));

        // The scene drew before this body appeared: it stands for the old one.
        world.entity_mut(old).despawn();
        let [new, anchor, ..] = dress_saber_actor(&mut world, "harkun", 7);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor) && !blade_lit(&world, twin));
        assert_eq!(hums(&mut world), [true], "a new hum replaces the old one");

        // The scene puts it away, and a later body does not draw it again.
        world.get_mut::<SkinnedBody>(new).unwrap().weapon_drawn = false;
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        world.entity_mut(new).despawn();
        let [_, anchor, ..] = dress_saber_actor(&mut world, "harkun", 7);
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
    }

    #[test]
    fn a_talk_opens_with_every_weapon_put_away() {
        let (mut world, mut schedule) = weapon_world();
        let [root, anchor, ..] = dress_saber_actor(&mut world, "harkun", 7);
        // The end of the last conversation leaves this set.
        world.get_mut::<SkinnedBody>(root).unwrap().weapon_drawn = true;
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        // This one opens after the cutscene stage of its first frame has run.
        set_talk(&mut world, Some("cnv.intro"));
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        assert!(hums(&mut world).is_empty());

        // A drawn weapon is put away with the conversation, and what one
        // conversation drew is not drawn in the next.
        world.get_mut::<SkinnedBody>(root).unwrap().weapon_drawn = true;
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));
        set_talk(&mut world, None);
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        set_talk(&mut world, Some("cnv.next"));
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
    }

    #[test]
    fn a_hidden_or_despawned_actor_leaves_no_blade_and_no_hum() {
        let (mut world, mut schedule) = weapon_world();
        set_talk(&mut world, Some("cnv.intro"));
        let [root, anchor, ..] = dress_saber_actor(&mut world, "harkun", 7);
        world.get_mut::<SkinnedBody>(root).unwrap().weapon_drawn = true;
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));
        hums(&mut world);

        // The scene can hide the whole actor, or only the weapon.
        for hide in [root, anchor] {
            let effect = world.spawn_empty().id();
            world
                .get_mut::<driven::WeaponFxAnchor>(anchor)
                .unwrap()
                .active_fx = Some(effect);
            world
                .get_mut::<driven::WeaponFxAnchor>(anchor)
                .unwrap()
                .tuning_fx = Some(effect);
            world.entity_mut(hide).insert(Visibility::Hidden);
            schedule.run(&mut world);
            let blade = world.get::<driven::WeaponFxAnchor>(anchor).unwrap();
            assert!(!blade.lit && blade.hidden);
            assert!(blade.active_fx.is_none() && blade.tuning_fx.is_none());
            assert_eq!(hums(&mut world), [false]);
            schedule.run(&mut world);
            assert!(hums(&mut world).is_empty());

            world.entity_mut(hide).insert(Visibility::Inherited);
            schedule.run(&mut world);
            let blade = world.get::<driven::WeaponFxAnchor>(anchor).unwrap();
            assert!(blade.lit && !blade.hidden);
            assert_eq!(hums(&mut world), [true]);
        }

        world.entity_mut(root).despawn();
        schedule.run(&mut world);
        assert!(world.get_entity(anchor).is_err());
        assert_eq!(hums(&mut world), [false]);
    }

    #[test]
    fn a_fighter_hidden_and_shown_again_has_its_blade_back() {
        use swtor_physics::driver::{Request, Sets};
        let (mut world, mut schedule) = weapon_world();
        let set = make_test_animation_set(make_test_skeleton());
        let [root, anchor, ..] = dress_saber_actor(&mut world, "fighter", 7);
        let mut fighter =
            driven::Driven::new_for_test(&set, swtor_world::clipset::Weapon::Saber, 1);
        let none = |_: &str| None;
        fighter
            .driver
            .request(Request::EnterCombat, &Sets::default(), &none);
        world.entity_mut(root).insert(fighter);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));

        world.entity_mut(root).insert(Visibility::Hidden);
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        world.entity_mut(root).insert(Visibility::Inherited);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));
        assert_eq!(hums(&mut world), [true, false, true]);

        // `viewer_fx` took the blade away late in the last frame, and the body
        // is shown again before the weapon systems run.
        world
            .get_mut::<driven::WeaponFxAnchor>(anchor)
            .unwrap()
            .hidden = true;
        schedule.run(&mut world);
        let blade = world.get::<driven::WeaponFxAnchor>(anchor).unwrap();
        assert!(blade.lit && !blade.hidden);
        assert_eq!(hums(&mut world), [true], "it is lit again");

        // A talk puts the weapon away, and the fight goes on after it.
        set_talk(&mut world, Some("cnv.intro"));
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
        set_talk(&mut world, None);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));

        // A weapon drawn for show is lit without a fight.
        let [shown, anchor, ..] = dress_saber_actor(&mut world, "style", 9);
        world.entity_mut(shown).insert(DrawnForShow);
        schedule.run(&mut world);
        assert!(blade_lit(&world, anchor));
        world.entity_mut(shown).insert(Visibility::Hidden);
        schedule.run(&mut world);
        assert!(!blade_lit(&world, anchor));
    }

    /// The model of a weapon with one triangle for each material. `points` are
    /// its named points, with their height in the model's units.
    fn weapon_model(materials: &[&str], points: &[(&str, f32)]) -> Model {
        let vertex = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        };
        let triangles = materials.len() as u16;
        Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "weapon".into(),
                vertex_size: 24,
                vertices: vec![vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)],
                indices: (0..triangles).flat_map(|_| [0, 1, 2]).collect(),
                pieces: (0..u32::from(triangles))
                    .map(|at| Piece {
                        first_face: at,
                        faces: 1,
                        material: Some(at),
                        bounds: Default::default(),
                    })
                    .collect(),
                bones: vec![],
            }],
            materials: materials.iter().map(|m| m.to_string()).collect(),
            skeleton: vec![],
            attachments: points
                .iter()
                .map(|(name, y)| {
                    let mut matrix = bevy::math::Mat4::IDENTITY.to_cols_array();
                    matrix[13] = *y;
                    Attachment {
                        name: name.to_string(),
                        bone: String::new(),
                        matrix,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn a_prepared_weapon_keeps_its_named_points() {
        let model = weapon_model(&["hilt"], &[("fx_saber", 1.0), ("fx_clash", 6.0)]);
        let fx = Some(("all_lightsaber_dynamic", Some("LTBLUE"), "blue"));
        let part = prepare_weapon_part("a/saber_test.gr2", "mainhand", fx, &model).unwrap();
        let turn = weapon_turn_for_slot("mainhand");
        assert_eq!(part.weapon_attachments, weapon_attachments(&model, turn));
        let names: Vec<&str> = part
            .weapon_attachments
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, ["fx_saber", "fx_clash"]);
        // The body has the name of the hue, as one dressed the other way has.
        assert_eq!(part.weapon_color.as_deref(), Some("LTBLUE"));
    }

    #[test]
    fn a_weapon_without_a_blade_has_one_effect_for_all_of_it() {
        let turn = weapon_turn_for_slot("mainhand");
        let anchors = |path: &str, points: &[(&str, f32)]| {
            let model = weapon_model(&["metal"], points);
            let fx = Some(("test", None, "blue"));
            weapon_anchors(path, "mainhand", fx, &model, turn)
        };
        let gun = anchors("a/blaster_test.gr2", &[("fx_muzzle", 1.0)]);
        assert_eq!(gun.len(), 1);
        assert!(!gun[0].0.on_blade() && !gun[0].0.saber);
        let staff = [
            ("fx_saber_01", 1.0),
            ("fx_clash_01", 6.0),
            ("fx_saber_02", -1.0),
            ("fx_clash_02", -6.0),
        ];
        let staff = anchors("a/dualsaber_test.gr2", &staff);
        assert_eq!(staff.len(), 2);
        assert!(staff.iter().all(|(fx, _)| fx.on_blade() && fx.saber));
        let none = weapon_anchors(
            "a/blaster_test.gr2",
            "ranged",
            None,
            &weapon_model(&["metal"], &[]),
            turn,
        );
        assert!(none.is_empty(), "a weapon without an effect has no anchor");
    }

    #[test]
    fn each_part_of_a_weapon_has_its_own_material() {
        let model = weapon_model(&["grip", "glow"], &[]);
        let path = |name| fmt_swtor::mat::install_path(name);
        assert_ne!(path("grip"), path("glow"));
        let part = prepare_weapon_part("a/blaster_test.gr2", "ranged", None, &model).unwrap();
        let materials: Vec<Option<String>> = part
            .pieces
            .into_iter()
            .map(|piece| match piece {
                PreparedPiece::Weapon { material, .. } => material,
                _ => panic!("a weapon has only weapon pieces"),
            })
            .collect();
        assert_eq!(materials, [path("grip"), path("glow")]);
    }

    #[test]
    fn a_body_carries_the_weapons_of_both_hands_and_no_others() {
        let mut weapons = WeaponMeshes {
            melee: Some("a/saber_one.gr2".into()),
            melee_offhand: Some("a/saber_two.gr2".into()),
            melee_offhand_fx_spec: Some("off_fx".into()),
            melee_offhand_hue: Some("RED".into()),
            ranged_offhand: Some("a/blaster_two.gr2".into()),
            ranged_offhand_fx_spec: Some("gun_fx".into()),
            ..Default::default()
        };
        let held: Vec<_> = held_weapons(&weapons, false)
            .into_iter()
            .map(|h| {
                (
                    h.slot,
                    h.path,
                    h.ranged,
                    h.fx.map(|(spec, hue, _)| (spec, hue)),
                )
            })
            .collect();
        assert_eq!(
            held,
            [
                ("mainhand", "a/saber_one.gr2", false, None),
                (
                    "offhand",
                    "a/saber_two.gr2",
                    false,
                    Some(("off_fx", Some("RED")))
                ),
                ("offhand", "a/blaster_two.gr2", true, Some(("gun_fx", None))),
            ]
        );
        weapons.melee_offhand = None;
        weapons.ranged_offhand = None;
        assert_eq!(held_weapons(&weapons, false).len(), 1);
    }

    /// A body with one piece for each of the weapons.
    fn armed(
        world: &mut World,
        weapons: &[(&str, swtor_world::clipset::Weapon, Option<WeaponFxSpec>)],
    ) -> Entity {
        let set = make_test_animation_set(make_test_skeleton());
        let root = world
            .spawn((
                Transform::IDENTITY,
                Visibility::Inherited,
                fx::FxId(EntityId(7)),
            ))
            .id();
        let part =
            |(slot, kind, fx): &(&str, swtor_world::clipset::Weapon, Option<WeaponFxSpec>)| {
                OutfitPart {
                    slot: slot.to_string(),
                    pieces: vec![OutfitPiece {
                        weapon_fx: fx.clone(),
                        mesh: fx.is_none().then(Handle::default),
                        has_skin: false,
                        used_bones: vec![],
                        lod: None,
                        material: Handle::default(),
                        is_eye: false,
                        shader: None,
                        palette: None,
                        transform: Transform::IDENTITY,
                    }],
                    weapon: Some(*kind),
                    on_back: false,
                    stow: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    weapon_color: None,
                }
            };
        let outfit = OutfitAssets {
            parts: weapons.iter().map(part).collect(),
            notes: vec![],
            cloth: vec![],
            cloth_inverse_binds: vec![],
        };
        attach_outfit(
            &mut world.commands(),
            &set,
            root,
            outfit,
            false,
            ("bmn", Some("armed")),
        );
        world.flush();
        root
    }

    #[test]
    fn an_offhand_gun_goes_with_the_gun_before_it() {
        use swtor_world::clipset::Weapon;
        let mut world = World::new();
        let counts = |world: &mut World, weapons: &[(&str, Weapon, Option<WeaponFxSpec>)]| {
            let root = armed(world, weapons);
            let body = world.get::<SkinnedBody>(root).unwrap();
            (body.melee_pieces.len(), body.ranged_pieces.len())
        };
        let pistol = |slot| (slot, Weapon::Pistol, None);
        // A record can name the same two pistols as its melee and its ranged
        // weapons.
        let both = ["mainhand", "offhand", "ranged", "offhand"].map(pistol);
        assert_eq!(counts(&mut world, &both), (2, 2));
        assert_eq!(counts(&mut world, &both[2..]), (0, 2));
        let sabers = [
            ("mainhand", Weapon::Saber, None),
            ("offhand", Weapon::Saber, None),
            pistol("ranged"),
        ];
        assert_eq!(counts(&mut world, &sabers), (2, 1));
    }

    #[test]
    fn a_drawn_gun_has_its_effect_and_no_hum() {
        use swtor_world::clipset::Weapon;
        let (mut world, mut schedule) = weapon_world();
        let glow = WeaponFxSpec {
            fx_spec: "test".into(),
            hue_name: None,
            weapon_color: "blue".into(),
            hand: "RIGHT",
            point: String::new(),
            saber: false,
            other_hilt: false,
            tuning: None,
        };
        let root = armed(&mut world, &[("ranged", Weapon::Rifle, Some(glow))]);
        let gun = world.get::<SkinnedBody>(root).unwrap().ranged_pieces[0];
        schedule.run(&mut world);
        assert!(!blade_lit(&world, gun));
        world.entity_mut(root).insert(DrawnForShow);
        schedule.run(&mut world);
        assert!(blade_lit(&world, gun));
        assert!(hums(&mut world).is_empty());
        world.entity_mut(root).remove::<DrawnForShow>();
        schedule.run(&mut world);
        assert!(!blade_lit(&world, gun));
        assert!(hums(&mut world).is_empty());
    }

    /// An effect with two sounds. Each is a loop when it names what ends it.
    fn sounding(gate: &str, sounds: [&str; 2]) -> swtor_combat_data::fx::ResolvedFx {
        let [one, two] = sounds.map(|sound| {
            format!(
                "<e><f name='_fxName'>s</f><f name='_fxResourceName'>{sound}</f>\
                 <f name='_fxWhenToStart'>ONFXSTART</f>{gate}</e>"
            )
        });
        let xml = format!(
            "<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData>\
             <node id='0'><f name='_fx3DSoundList'>{one}{two}</f></node>\
             </marshalData></nodeWClasses>"
        );
        swtor_combat_data::fx::resolve_with("test", |path| {
            path.ends_with("/test.fxspec")
                .then(|| xml.clone().into_bytes())
        })
        .expect("the test effect")
    }

    #[test]
    fn a_weapon_put_away_keeps_only_what_shows_without_a_condition() {
        let kept = at_rest(sounding("", ["Play_a,Stop_a", "Play_b"])).expect("the loop");
        assert_eq!(kept.sounds.len(), 1);
        assert_eq!(kept.sounds[0].audio_start_event, "Play_a");
        assert!(at_rest(sounding("", ["Play_a", "Play_b"])).is_none());
        let on = "<f name='_fxCheckDynData'>true</f>\
                  <f name='_fxStartIF'><k>ON</k><e>TRUE</e></f>";
        assert!(at_rest(sounding(on, ["Play_a,Stop_a", "Play_b"])).is_none());
    }

    #[test]
    fn a_body_has_one_holster_for_each_weapon() {
        let stow = |bone: &str| {
            Some(swtor_world::appearance::WeaponStow {
                worn_fx: Some(("holster".into(), bone.into())),
                ..Default::default()
            })
        };
        let gun = Some("a/blaster_test.gr2".to_string());
        // The same two guns are in the melee and in the ranged fields.
        let weapons = WeaponMeshes {
            melee: gun.clone(),
            melee_stow: stow("right"),
            ranged: gun.clone(),
            ranged_stow: stow("right"),
            ranged_offhand: gun.clone(),
            ranged_offhand_stow: stow("left"),
            // A hand without a weapon has no holster.
            melee_offhand_stow: stow("back"),
            ..Default::default()
        };
        let worn = WornHolsters::of(&weapons).unwrap();
        let bones: Vec<&str> = worn.0.iter().map(|h| h.bone.as_str()).collect();
        assert_eq!(bones, ["right", "left"]);
        assert!(WornHolsters::of(&WeaponMeshes::default()).is_none());
    }

    /// The effects that weapons and holsters started and that still play.
    fn weapon_effects(world: &mut World) -> Vec<Entity> {
        world
            .query_filtered::<(Entity, &fx::PendingFxSpawn), Without<fx::FxStopNow>>()
            .iter(world)
            .map(|(entity, _)| entity)
            .collect()
    }

    #[test]
    fn live_a_gun_put_away_shows_its_glow_once_it_is_seen() {
        use swtor_world::clipset::Weapon;
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let files = (&install, fx::hue_table(&install));
        assert!(resting_fx(files, "all_lightsaber_dynamic", Some("RED")).is_none());
        let spec = "mtx/assaultcannon_high38_a01_v01";
        assert!(resting_fx(files, spec, None).is_some());

        let (mut world, mut schedule) = weapon_world();
        world.insert_resource(SharedInstall(std::sync::Arc::new(install)));
        let glow = WeaponFxSpec {
            fx_spec: spec.into(),
            hue_name: None,
            weapon_color: "blue".into(),
            hand: "RIGHT",
            point: String::new(),
            saber: false,
            other_hilt: false,
            tuning: None,
        };
        let body = armed(&mut world, &[("ranged", Weapon::Cannon, Some(glow))]);
        let gun = world.get::<SkinnedBody>(body).unwrap().ranged_pieces[0];
        world.entity_mut(gun).insert(InheritedVisibility::HIDDEN);
        schedule.run(&mut world);
        assert!(weapon_effects(&mut world).is_empty(), "nobody sees it");
        world.entity_mut(gun).insert(InheritedVisibility::VISIBLE);
        schedule.run(&mut world);
        let first = weapon_effects(&mut world);
        assert_eq!(first.len(), 1);
        schedule.run(&mut world);
        assert_eq!(weapon_effects(&mut world), first, "it starts only once");
        assert!(!blade_lit(&world, gun));
        // Drawing the gun puts the whole effect in its place.
        world.entity_mut(body).insert(DrawnForShow);
        schedule.run(&mut world);
        let drawn = weapon_effects(&mut world);
        assert_eq!(drawn.len(), 1);
        assert_ne!(drawn, first);
    }

    #[test]
    fn live_a_holster_is_worn_while_the_body_is_shown() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = viewer::talk::PrototypeCatalog::with_abilities(&install);
        let row = catalog
            .weapon_row(&install, "mtx_blaster_mtx51_westar19")
            .expect("the row of the Westar pistol");
        let (fx_spec, bone) = row.worn_fx.clone().expect("its holster");
        let files = (&install, fx::hue_table(&install));
        let fx = resting_fx(files, &fx_spec, None).expect("the holster's effect");
        let moved = worn_on((*fx).clone(), &bone);
        assert!(!moved.models.is_empty());
        let on_body = |m: &&swtor_combat_data::fx::ResolvedModel| {
            m.place.attach == swtor_combat_data::fx::NodeRef::Caster
        };
        assert!(moved.models.iter().any(|m| on_body(&m)));
        for model in moved.models.iter().filter(on_body) {
            assert_eq!(model.place.attach_bones, [bone.as_str()]);
        }

        let mut world = World::new();
        world.insert_resource(SharedInstall(std::sync::Arc::new(install)));
        let mut schedule = Schedule::default();
        schedule.add_systems(wear_holsters);
        let worn = WornHolsters(vec![Holster {
            fx_spec,
            bone,
            hue_name: None,
        }]);
        let body = world.spawn((worn, InheritedVisibility::VISIBLE)).id();
        for _ in 0..3 {
            schedule.run(&mut world);
            assert_eq!(weapon_effects(&mut world).len(), 1);
        }
        world.entity_mut(body).insert(InheritedVisibility::HIDDEN);
        schedule.run(&mut world);
        assert!(weapon_effects(&mut world).is_empty());
        // Shown in this frame, which Bevy has not worked out yet.
        world.entity_mut(body).insert(Visibility::Inherited);
        world.entity_mut(body).insert(InheritedVisibility::HIDDEN);
        schedule.run(&mut world);
        assert_eq!(weapon_effects(&mut world).len(), 1);
        world.entity_mut(body).insert(Visibility::Hidden);
        schedule.run(&mut world);
        assert!(weapon_effects(&mut world).is_empty());
        world.entity_mut(body).insert(Visibility::Inherited);
        schedule.run(&mut world);
        assert_eq!(weapon_effects(&mut world).len(), 1);
        world.entity_mut(body).despawn();
        schedule.run(&mut world);
        assert!(weapon_effects(&mut world).is_empty());
    }

    /// A line `seconds` long whose face holds the first wrinkle bone 0.9 cm
    /// along x, and `fc_unused_0` 2 cm up from its rest.
    fn test_line(seconds: f32) -> swtor_world::face::SpokenLine {
        use fmt_swtor::facefx::{Actor, Anim, Bone, Curve, Key, LINEAR, MasterBone, Node};
        let still = [1.0, 0.0, 0.0, 0.0];
        let bone = |name: &str, rest: [f32; 3], moved: [f32; 3], weight: f32| MasterBone {
            reference: Bone {
                name: name.into(),
                position: rest,
                rotation: still,
                scale: [1.0; 3],
            },
            conjugate: still,
            index: 0,
            weight,
            poses: vec![(
                0,
                Bone {
                    name: name.into(),
                    position: moved,
                    rotation: still,
                    scale: [0.0; 3],
                },
            )],
        };
        let key = |time: f32| Key {
            time,
            value: 1.0,
            ..Key::default()
        };
        swtor_world::face::SpokenLine {
            actor: Actor {
                bones: vec![
                    bone("Chest", [0.0; 3], [50.0, 0.0, 0.0], 0.0),
                    bone("fc_unused_0", [0.0, 5.0, 0.0], [0.0, 2.0, 0.0], 1.0),
                    bone("fc_wrinkle1", [0.0; 3], [0.9, 0.0, 0.0], 1.0),
                ],
                nodes: vec![Node {
                    kind: 4,
                    name: "frown".into(),
                    max: 1.0,
                    one_over_max: 1.0,
                    ..Node::default()
                }],
                ..Actor::default()
            },
            anim: Anim {
                name: "test".into(),
                curves: vec![Curve {
                    node: "frown".into(),
                    interpolation: LINEAR,
                    keys: vec![key(0.0), key(seconds)],
                }],
                ..Anim::default()
            },
            fxe: String::new(),
        }
    }

    /// A body of `set` with one wrinkled head piece, standing in `world`.
    fn spawn_wrinkled_body(world: &mut World, set: &std::sync::Arc<AnimationSet>) -> Entity {
        let piece = world
            .spawn((
                Transform::IDENTITY,
                viewer::skin::AnimatedWrinkles::default(),
            ))
            .id();
        let joints: Vec<Entity> = (0..set.skeleton.skeleton.len())
            .map(|_| world.spawn(Transform::IDENTITY).id())
            .collect();
        world
            .spawn((
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                Visibility::Visible,
                WrinkledHead {
                    pieces: vec![piece],
                    shown: [Vec4::ZERO; 2],
                },
                SkinnedBody {
                    set: set.clone(),
                    joints: joints.clone(),
                    active_joints: joints.iter().copied().enumerate().collect(),
                    helper_joint: None,
                    pieces: vec![piece],
                    speaks: false,
                    body_type: "bmn".into(),
                    spawner: None,
                    weights: idle_weights(),
                    phase: 0.0,
                    aim: 0.0,
                    cutscene_anim: Default::default(),
                    weapon: None,
                    weapon_color: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    ranged_weapon: None,
                    weapon_homes: vec![],
                    stowed: false,
                    stow_wait: 0.0,
                    melee_pieces: vec![],
                    ranged_pieces: vec![],
                    weapon_drawn: false,
                    melee_sound_type: None,
                    melee_offhand_sound_type: None,
                    ranged_sound_type: None,
                    ranged_offhand_sound_type: None,
                    placement: Transform::IDENTITY,
                    head_pieces: vec![piece],
                    helmet_pieces: vec![],
                    helmet_hidden: false,
                    look_at_target: None,
                    look_at_yaw: 0.0,
                    look_at_pitch: 0.0,
                    inverse_bind: set.base_inverse_binds.clone(),
                    cloth: vec![],
                    snap_cloth_only: false,
                    cloth_skipped_secs: 0.0,
                    scratch: Default::default(),
                    posed_once: false,
                    shadow_culled: false,
                    last_reported_weapon: None,
                    last_aabb: None,
                },
            ))
            .id()
    }

    #[test]
    fn a_far_body_keeps_its_shadow_only_beside_a_casting_lamp() {
        let sq = |metres: f32| metres * metres;
        assert!(!too_far_to_cast(false, sq(57.0)));
        assert!(too_far_to_cast(false, sq(59.0)));
        // Between the two limits the answer of the frame before stays.
        assert!(too_far_to_cast(true, sq(55.0)));
        assert!(!too_far_to_cast(false, sq(55.0)));
        assert!(!too_far_to_cast(true, sq(51.0)));

        let lamps = [(Vec3::new(70.0, 4.0, 0.0), 8.0), (Vec3::ZERO, 2.0)];
        assert!(near_casting_lamp(&lamps, Vec3::new(75.0, 0.0, 0.0)));
        assert!(!near_casting_lamp(&lamps, Vec3::new(90.0, 0.0, 0.0)));
        assert!(!near_casting_lamp(&[], Vec3::ZERO));
    }

    #[test]
    fn several_bodies_speak_at_once_each_on_its_own_clock() {
        let mut skeleton = make_test_skeleton();
        for name in ["fc_wrinkle1", "fc_wrinkle2", "fc_wrinkle3"] {
            skeleton.skeleton.push(Bone {
                name: name.into(),
                parent: Some(7),
                local: ID,
                inverse_bind: ID,
            });
        }
        let set = make_test_animation_set(skeleton);
        assert!(
            !set.compiled.keep_joint_bones[20],
            "a wrinkle bone needs no joint entity"
        );
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.init_resource::<CutsceneState>();
        world.init_resource::<ClipClock>();
        world.init_resource::<driven::ClipBank>();
        world.init_resource::<driven::Asks>();
        world.init_resource::<driven::PlayerLocked>();
        world.init_resource::<Walk>();
        world.init_resource::<driven::Bolts>();
        world.init_resource::<driven::CombatSoundQueue>();
        world.init_resource::<driven::DefeatRagdolls>();
        let [short, long, quiet] = [(); 3].map(|()| spawn_wrinkled_body(&mut world, &set));
        world
            .entity_mut(short)
            .insert(FacePlayback::new(test_line(1.0), 0.0));
        world
            .entity_mut(long)
            .insert(FacePlayback::new(test_line(60.0), 0.5));

        let mut schedule = Schedule::default();
        schedule.add_systems(animate_skinned_bodies);
        let mut run = |world: &mut World, frames: usize| {
            for _ in 0..frames {
                world
                    .resource_mut::<Time>()
                    .advance_by(std::time::Duration::from_millis(100));
                schedule.run(world);
            }
        };
        // The first wrinkle amount, and how far the face lifts its bone.
        let shown = |world: &World, body: Entity| {
            let body = world.get::<SkinnedBody>(body).unwrap();
            let wrinkles = world
                .get::<viewer::skin::AnimatedWrinkles>(body.pieces[0])
                .unwrap()
                .amounts();
            let lift = body
                .scratch
                .local
                .get(14)
                .map_or(0.0, |bone| bone.translation.y - 0.005);
            (wrinkles[0].x, lift)
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;

        // One frame in, the new line has faded in by 0.4. The line that
        // began half a second ago is whole.
        run(&mut world, 1);
        let (wrinkle, lift) = shown(&world, short);
        assert!(near(wrinkle, 0.36), "{wrinkle}");
        assert!((lift - 0.0008).abs() < 1e-5, "{lift}");
        assert!(near(shown(&world, long).0, 0.9));
        assert_eq!(shown(&world, quiet).0, 0.0, "nobody else frowns");

        // Past its end the short line's last pose fades out.
        run(&mut world, 7);
        assert!(near(shown(&world, short).0, 0.9));
        run(&mut world, 5);
        let fading = shown(&world, short).0;
        assert!(fading > 0.05 && fading < 0.85, "{fading}");
        run(&mut world, 5);
        assert!(world.get::<FacePlayback>(short).is_none());
        assert_eq!(shown(&world, short).0, 0.0);
        assert!(near(shown(&world, long).0, 0.9), "the other speaks on");

        // A second line on the same body takes the first one's place.
        world
            .entity_mut(long)
            .insert(FacePlayback::new(test_line(60.0), 0.0));
        run(&mut world, 1);
        assert!(near(shown(&world, long).0, 0.36));

        // A line that is cut fades out from where it is.
        run(&mut world, 5);
        stop_scene_faces(&mut world);
        run(&mut world, 2);
        let cut = shown(&world, long).0;
        assert!(near(cut, 0.9 * 0.6), "{cut}");
        run(&mut world, 4);
        assert!(world.get::<FacePlayback>(long).is_none());
        assert_eq!(shown(&world, long).0, 0.0);
    }

    /// Nobody can tell who says the first line before its scene has been read.
    /// The voice waits for that as well (`viewer_talk::speak`), so the lips
    /// must not be ahead of it afterwards.
    #[test]
    fn a_line_that_waited_for_its_scene_moves_the_lips_from_its_start() {
        use fmt_swtor::cnv::{Conversation, Node};
        let tmp = std::env::temp_dir().join(format!("openhero-lips-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("Assets")).unwrap();
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.insert_resource(CutsceneState {
            active: true,
            conversation: "cnv.test".into(),
            loading: true,
            ..default()
        });
        world.insert_resource(AreaMaterials {
            install: std::sync::Arc::new(tor_vfs::Install::open(&tmp).unwrap()),
            library: viewer::materials::Library::with_budget(0),
            reported: 0,
            enabled: false,
            draw_distance: 0.0,
            prop_budget: 0,
            decode_budget: 0,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        });
        let set = make_test_animation_set(make_test_skeleton());
        let player = spawn_wrinkled_body(&mut world, &set);
        world
            .entity_mut(player)
            .insert((Body(PLAYER), Visibility::Inherited));
        world.get_mut::<SkinnedBody>(player).unwrap().body_type = "bfn".into();
        // A line of the player's own, whose face a worker has read.
        let mut ready = PreloadedFaceLines::default();
        ready.lines.insert(
            ("cnv.test".into(), 1, "bfn".into(), true),
            Ok(test_line(60.0)),
        );
        world.insert_resource(ready);
        set_talk(&mut world, Some("cnv.test"));
        let talk = world.resource_mut::<Game>().into_inner();
        let talk = talk.talk.as_mut().unwrap();
        let line = Node {
            id: 1,
            line: Some(("str.cnv.test".into(), 5)),
            ..Default::default()
        };
        talk.walk = viewer::talk::Walk::new(
            Conversation {
                nodes: vec![line],
                root: vec![1],
                ..Default::default()
            },
            1,
        );

        let mut schedule = Schedule::default();
        schedule.add_systems(lip_sync);
        let mut run = |world: &mut World| {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(100));
            schedule.run(world);
        };
        for _ in 0..10 {
            run(&mut world);
            assert!(world.get::<FacePlayback>(player).is_none());
        }
        world.resource_mut::<CutsceneState>().loading = false;
        run(&mut world);
        let face = world.get::<FacePlayback>(player).expect("the line's face");
        assert_eq!(face.clock, 0.0);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_actor_begins_its_clip_when_the_scene_begins() {
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.init_resource::<CutsceneState>();
        world.init_resource::<ClipClock>();
        world.init_resource::<driven::ClipBank>();
        world.init_resource::<driven::Asks>();
        world.init_resource::<driven::PlayerLocked>();
        world.init_resource::<Walk>();
        world.init_resource::<driven::Bolts>();
        world.init_resource::<driven::CombatSoundQueue>();
        world.init_resource::<driven::DefeatRagdolls>();
        let set = make_test_animation_set(make_test_skeleton());
        let actor = spawn_wrinkled_body(&mut world, &set);
        set_talk(&mut world, Some("cnv.intro"));
        let hold = |world: &mut World, held: bool| {
            let mut game = world.resource_mut::<Game>();
            game.talk.as_mut().unwrap().held = held;
        };
        hold(&mut world, true);
        let mut body = world.get_mut::<SkinnedBody>(actor).unwrap();
        let clip = ActiveGesture::new(idle_clip(), vec![], 0.0, false);
        body.cutscene_anim.play(clip);

        let mut schedule = Schedule::default();
        schedule.add_systems(animate_skinned_bodies);
        let mut run = |world: &mut World, frames: usize| {
            for _ in 0..frames {
                world
                    .resource_mut::<Time>()
                    .advance_by(std::time::Duration::from_millis(50));
                schedule.run(world);
            }
            let body = world.get::<SkinnedBody>(actor).unwrap();
            let clip = body.cutscene_anim.gesture.as_ref().unwrap();
            (clip.weight, clip.time)
        };
        assert_eq!(run(&mut world, 20), (1.0, 0.0));
        hold(&mut world, false);
        let (weight, time) = run(&mut world, 4);
        assert!(weight == 1.0 && (time - 0.2).abs() < 1e-4, "{time}");
    }

    #[test]
    fn a_background_face_is_not_cut_with_the_scene() {
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.init_resource::<CutsceneState>();
        let background = world
            .spawn(FacePlayback::background(test_line(60.0), 0.0))
            .id();
        let scene = world.spawn(FacePlayback::new(test_line(60.0), 0.0)).id();
        let ended = |world: &World, e: Entity| world.get::<FacePlayback>(e).unwrap().ended;

        // No conversation is open, which cuts a scene's faces every frame.
        let mut schedule = Schedule::default();
        schedule.add_systems(lip_sync);
        schedule.run(&mut world);
        assert!(ended(&world, scene));
        assert!(!ended(&world, background));

        stop_scene_faces(&mut world);
        assert!(!ended(&world, background));
        world.get_mut::<FacePlayback>(background).unwrap().stop();
        assert!(ended(&world, background), "its own talk can cut it");
    }

    #[cfg(unix)]
    #[test]
    fn a_speaking_face_allocates_nothing_per_frame() {
        let mut face = FacePlayback::new(test_line(60.0), 0.0);
        let scope = crate::m3_alloc_guard::Scope::start();
        for _ in 0..50 {
            face.step(0.016, None);
            face.pose();
        }
        assert_eq!(scope.counts(), (0, 0));
    }

    /// Lana Beniko says a line of a season scene, on her own body type with
    /// the installed game's skeleton, FaceFX actor and head material.
    #[test]
    fn live_line_moves_the_head_and_its_wrinkles() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let text = install
            .read("/resources/art/shaders/materials/bfn_lanabeniko_a02_v01.mat")
            .expect("her head's material")
            .expect("read");
        let maps = fmt_swtor::mat::Material::read(&String::from_utf8_lossy(&text))
            .expect("a material")
            .wrinkles()
            .expect("wrinkle maps");
        assert!(maps.mask.is_some());
        assert_eq!((maps.mult1, maps.mult2), ([0.0; 4], [0.0; 4]));

        let set = body_type_set(&install, "", "bfn").expect("her body type");
        let compiled = &set.compiled;
        assert!(compiled.wrinkle_bones.is_some());
        let line = swtor_world::face::spoken_line_for(
            &install,
            "cnv.exp.seasons.01.ep_03.scene_02_lana_beniko",
            20,
            "bfn",
            "jedi_knight",
            false,
        )
        .expect("the line's face");
        let length = line.length();
        assert!(length > 4.6, "{length}");

        let at = |name: &str| compiled.index_of(name).expect("a face bone");
        let (jaw, head) = (at("fc_jaw"), at("Head"));
        let mut face = FacePlayback::new(line, 0.0);
        let mut scratch = viewer::model::PoseScratch::default();
        let mut most = [Vec4::ZERO; 2];
        let (mut jaw_most, mut head_most) = (0.0f32, 0.0f32);
        let mut late = [Vec4::ZERO; 2];
        let steps = (length / 0.1) as usize;
        for step in 1..=steps {
            assert!(face.step(0.1, None));
            face.pose();
            let phase = (step as f32 * 0.1 / set.idle.length) % 1.0;
            pose_blended_local_into(&set, &idle_weights(), phase, &mut scratch);
            let body = scratch.local.clone();
            finish_local_pose_into(
                compiled,
                &set.skeleton,
                &mut scratch,
                0.0,
                None,
                Some(face.face()),
                false,
            );
            let turn = |bone: usize| {
                body[bone]
                    .rotation
                    .angle_between(scratch.local[bone].rotation)
                    .to_degrees()
            };
            let (jaw_turn, head_turn) = (turn(jaw), turn(head));
            jaw_most = jaw_most.max(jaw_turn);
            head_most = head_most.max(head_turn);
            let now = viewer::model::wrinkle_amounts(compiled, &scratch.local);
            for (most, now) in most.iter_mut().zip(now) {
                *most = Vec4::max(*most, now.abs());
            }
            if step == 45 {
                late = now;
            }
            if step % 5 == 0 {
                println!(
                    "{:.1} s: wrinkles {:.2} {:.2}, jaw {jaw_turn:.1}, head {head_turn:.1} degrees",
                    step as f32 * 0.1,
                    now[0],
                    now[1]
                );
            }
        }
        println!("most: wrinkles {most:?}, jaw {jaw_most:.1}, head {head_most:.1} degrees");
        // Her forehead and cheeks fold as she speaks.
        assert!(most[0].max_element() > 0.5, "{most:?}");
        assert!(late[0].length() > 0.5, "{late:?}");
        assert!(jaw_most > 1.0, "{jaw_most}");
        assert!(head_most > 0.1, "{head_most}");

        // The line over, the face fades and the body's own pose is left.
        let mut frames = 0;
        while face.step(0.1, None) {
            frames += 1;
            assert!(frames < 12);
        }
        assert!(frames >= 4, "{frames}");
    }

    #[test]
    fn off_screen_frustum_culling_stays_active_above_256_bodies() {
        let skel = make_test_skeleton();
        let set = make_test_animation_set(skel);
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.init_resource::<CutsceneState>();
        world.init_resource::<ClipClock>();
        world.init_resource::<driven::ClipBank>();
        world.init_resource::<driven::Asks>();
        world.init_resource::<driven::PlayerLocked>();
        world.init_resource::<Walk>();
        world.init_resource::<driven::Bolts>();
        world.init_resource::<driven::CombatSoundQueue>();
        world.init_resource::<driven::DefeatRagdolls>();

        const COUNT: usize = 300;
        let mut roots = Vec::with_capacity(COUNT);
        let mut sample_joints = Vec::with_capacity(COUNT);
        for _ in 0..COUNT {
            let piece = world
                .spawn((
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    ViewVisibility::HIDDEN,
                ))
                .id();
            let joints: Vec<Entity> = (0..set.skeleton.skeleton.len())
                .map(|_| {
                    world
                        .spawn((
                            Transform::IDENTITY,
                            Visibility::Inherited,
                            GlobalTransform::IDENTITY,
                        ))
                        .id()
                })
                .collect();
            let root = world
                .spawn((
                    Transform::IDENTITY,
                    GlobalTransform::IDENTITY,
                    Visibility::Visible,
                    SkinnedBody {
                        set: set.clone(),
                        joints: joints.clone(),
                        active_joints: joints.iter().copied().enumerate().collect(),
                        helper_joint: None,
                        pieces: vec![piece],
                        speaks: false,
                        body_type: "bmn".into(),
                        spawner: None,
                        weights: idle_weights(),
                        phase: 0.0,
                        aim: 0.0,
                        cutscene_anim: Default::default(),
                        weapon: None,
                        weapon_color: None,
                        muzzle: None,
                        weapon_attachments: vec![],
                        ranged_weapon: None,
                        weapon_homes: vec![],
                        stowed: false,
                        stow_wait: 0.0,
                        melee_pieces: vec![],
                        ranged_pieces: vec![],
                        weapon_drawn: false,
                        melee_sound_type: None,
                        melee_offhand_sound_type: None,
                        ranged_sound_type: None,
                        ranged_offhand_sound_type: None,
                        placement: Transform::IDENTITY,
                        head_pieces: vec![],
                        helmet_pieces: vec![],
                        helmet_hidden: false,
                        look_at_target: None,
                        look_at_yaw: 0.0,
                        look_at_pitch: 0.0,
                        inverse_bind: set.base_inverse_binds.clone(),
                        cloth: vec![],
                        snap_cloth_only: false,
                        cloth_skipped_secs: 0.0,
                        scratch: Default::default(),
                        posed_once: false,
                        shadow_culled: false,
                        last_reported_weapon: None,
                        last_aabb: None,
                    },
                ))
                .id();
            roots.push(root);
            sample_joints.push(joints[0]);
        }

        let mut schedule = Schedule::default();
        schedule.add_systems(animate_skinned_bodies);

        // Frame 1: every body gets its initial pose (`posed_once` flips true).
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.016));
        schedule.run(&mut world);
        assert!(
            roots
                .iter()
                .all(|&r| world.get::<SkinnedBody>(r).unwrap().posed_once),
            "every body must mark posed_once on its first frame"
        );

        // Sentinel-mark every joint transform; Frame 2 must keep all 300 hidden
        // bodies culled instead of resetting posed_once past 256 bodies.
        let sentinel = Vec3::new(123.0, 456.0, 789.0);
        for &j in &sample_joints {
            world.get_mut::<Transform>(j).unwrap().translation = sentinel;
        }
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.016));
        schedule.run(&mut world);
        let reposed = sample_joints
            .iter()
            .filter(|&&j| world.get::<Transform>(j).unwrap().translation != sentinel)
            .count();
        assert_eq!(
            reposed, 0,
            "off-screen bodies above 256 must remain culled on subsequent frames"
        );
    }

    #[test]
    fn combat_ik_aim_pitch_foot_grounding_and_facial_expressions() {
        use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};
        use swtor_physics::driver::{CombatExpression, CombatFacialState};

        let mk = |name: &str, parent: Option<u32>, pos: [f32; 3]| Bone {
            name: name.to_string(),
            parent,
            local: bevy::math::Mat4::from_translation(Vec3::from_array(pos) * 10.0)
                .to_cols_array_2d(),
            inverse_bind: bevy::math::Mat4::IDENTITY.to_cols_array_2d(),
        };
        let skel = Model {
            kind: Kind::Skeleton,
            meshes: Vec::new(),
            skeleton: vec![
                mk("Pelvis", None, [0.0, 0.95, 0.0]),
                mk("LowerBack", Some(0), [0.0, 0.18, 0.0]),
                mk("Chest", Some(1), [0.0, 0.25, 0.0]),
                mk("Neck", Some(2), [0.0, 0.16, 0.0]),
                mk("Head", Some(3), [0.0, 0.12, 0.0]),
                mk("Jaw", Some(4), [0.0, -0.05, 0.06]),
                mk("BrowLeft", Some(4), [0.03, 0.04, 0.08]),
                mk("LeftHip", Some(0), [0.11, -0.05, 0.0]),
                mk("LeftKnee", Some(7), [0.0, -0.42, 0.02]),
                mk("LeftAnkle", Some(8), [0.0, -0.40, -0.02]),
                mk("RightHip", Some(0), [-0.11, -0.05, 0.0]),
                mk("RightKnee", Some(10), [0.0, -0.42, 0.02]),
                mk("RightAnkle", Some(11), [0.0, -0.40, -0.02]),
            ],
            attachments: Vec::new(),
            materials: Vec::new(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
        };
        let compiled = viewer::model::CompiledSkeleton::new(&skel);
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(&skel, &compiled.rest_local, &mut world_mats);
        let mut base_places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut base_places);

        // 1. Ranged torso aim-pitch tilts Chest/Head without moving Pelvis.
        let mut pitched = base_places.clone();
        aim_pitch_transforms_compiled(&compiled, &mut pitched, -0.35);
        assert!(
            pitched[0]
                .translation
                .abs_diff_eq(base_places[0].translation, 1e-5),
            "pelvis must stay fixed under torso aim pitch"
        );
        assert!(
            pitched[4].rotation.angle_between(base_places[4].rotation) > 0.05,
            "head/torso should tilt under aim pitch"
        );

        // 2. Foot grounding IK shifts ankles and applies slope rotation.
        let mut grounded = base_places.clone();
        foot_ik_transforms_compiled(&compiled, &mut grounded, 0.10, -0.05, 0.15, 0.05);
        assert!(
            grounded[0].translation.y < base_places[0].translation.y - 0.04,
            "pelvis drops for lower foot so legs do not over-extend"
        );
        assert!(
            grounded[9].translation.y > grounded[12].translation.y + 0.05,
            "left ankle should sit higher than right ankle"
        );

        // 3. Combat facial expressions rotate Jaw/Brow for Pain and leave Neutral unchanged.
        let mut neutral = base_places.clone();
        combat_facial_transforms_compiled(&compiled, &mut neutral, CombatFacialState::default());
        assert_eq!(neutral[5].rotation, base_places[5].rotation);

        let mut pain = base_places.clone();
        combat_facial_transforms_compiled(
            &compiled,
            &mut pain,
            CombatFacialState {
                expression: CombatExpression::Pain,
                intensity: 0.9,
            },
        );
        assert!(pain[5].rotation.angle_between(base_places[5].rotation) > 0.1);
        assert!(pain[6].rotation.angle_between(base_places[6].rotation) > 0.1);
    }

    #[test]
    fn despawned_body_leaves_no_active_ragdoll() {
        use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};
        let mk = |name: &str, parent: Option<u32>, pos: [f32; 3]| Bone {
            name: name.to_string(),
            parent,
            local: bevy::math::Mat4::from_translation(Vec3::from_array(pos) * 10.0)
                .to_cols_array_2d(),
            inverse_bind: bevy::math::Mat4::IDENTITY.to_cols_array_2d(),
        };
        let skel = Model {
            kind: Kind::Skeleton,
            meshes: Vec::new(),
            skeleton: vec![
                mk("Pelvis", None, [0.0, 0.95, 0.0]),
                mk("LowerBack", Some(0), [0.0, 0.17, 0.0]),
                mk("Chest", Some(1), [0.0, 0.26, 0.0]),
                mk("Neck", Some(2), [0.0, 0.16, 0.0]),
                mk("Head", Some(3), [0.0, 0.12, 0.0]),
                mk("LeftShoulder", Some(2), [0.20, 0.06, 0.0]),
                mk("LeftElbow", Some(5), [0.26, -0.04, 0.0]),
                mk("LeftHand", Some(6), [0.24, -0.02, 0.0]),
                mk("RightShoulder", Some(2), [-0.20, 0.06, 0.0]),
                mk("RightElbow", Some(8), [-0.26, -0.04, 0.0]),
                mk("RightHand", Some(9), [-0.24, -0.02, 0.0]),
                mk("LeftHip", Some(0), [0.11, -0.05, 0.0]),
                mk("LeftKnee", Some(11), [0.0, -0.42, 0.02]),
                mk("LeftAnkle", Some(12), [0.0, -0.40, -0.02]),
                mk("RightHip", Some(0), [-0.11, -0.05, 0.0]),
                mk("RightKnee", Some(14), [0.0, -0.42, 0.02]),
                mk("RightAnkle", Some(15), [0.0, -0.40, -0.02]),
            ],
            attachments: Vec::new(),
            materials: Vec::new(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
        };
        let set = make_test_animation_set(skel);
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(make_test_game());
        world.init_resource::<CutsceneState>();
        world.init_resource::<ClipClock>();
        world.init_resource::<driven::ClipBank>();
        world.init_resource::<driven::Asks>();
        world.init_resource::<driven::PlayerLocked>();
        world.init_resource::<Walk>();
        world.init_resource::<driven::Bolts>();
        world.init_resource::<driven::CombatSoundQueue>();
        world.init_resource::<driven::DefeatRagdolls>();

        let who = EntityId(77);
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(
            &set.skeleton,
            &set.compiled.rest_local,
            &mut world_mats,
        );
        let mut places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut places);
        world
            .resource_mut::<driven::DefeatRagdolls>()
            .spawn_for_defeat(
                who,
                "test_skel",
                &set.compiled,
                &set.skeleton,
                true,
                Transform::IDENTITY,
                &places,
                Vec3::ZERO,
                Vec3::ZERO,
            )
            .expect("ragdoll must spawn");
        assert_eq!(world.resource::<driven::DefeatRagdolls>().count(), 1);

        let joints: Vec<Entity> = (0..set.skeleton.skeleton.len())
            .map(|_| {
                world
                    .spawn((
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        GlobalTransform::IDENTITY,
                    ))
                    .id()
            })
            .collect();
        let body_entity = world
            .spawn((
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                Visibility::Visible,
                Body(who),
                SkinnedBody {
                    set: set.clone(),
                    joints: joints.clone(),
                    active_joints: joints.iter().copied().enumerate().collect(),
                    helper_joint: None,
                    pieces: vec![],
                    speaks: false,
                    body_type: "bmn".into(),
                    spawner: None,
                    weights: idle_weights(),
                    phase: 0.0,
                    aim: 0.0,
                    cutscene_anim: Default::default(),
                    weapon: None,
                    weapon_color: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    ranged_weapon: None,
                    weapon_homes: vec![],
                    stowed: false,
                    stow_wait: 0.0,
                    melee_pieces: vec![],
                    ranged_pieces: vec![],
                    weapon_drawn: false,
                    melee_sound_type: None,
                    melee_offhand_sound_type: None,
                    ranged_sound_type: None,
                    ranged_offhand_sound_type: None,
                    placement: Transform::IDENTITY,
                    head_pieces: vec![],
                    helmet_pieces: vec![],
                    helmet_hidden: false,
                    look_at_target: None,
                    look_at_yaw: 0.0,
                    look_at_pitch: 0.0,
                    inverse_bind: set.base_inverse_binds.clone(),
                    cloth: vec![],
                    snap_cloth_only: false,
                    cloth_skipped_secs: 0.0,
                    scratch: Default::default(),
                    posed_once: false,
                    shadow_culled: false,
                    last_reported_weapon: None,
                    last_aabb: None,
                },
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(animate_skinned_bodies);

        // With the body entity present, the ragdoll remains active.
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.016));
        schedule.run(&mut world);
        assert!(world.resource::<driven::DefeatRagdolls>().is_active(who));
        assert_eq!(world.resource::<driven::DefeatRagdolls>().count(), 1);

        // Despawn the body entity; the next frame prunes the orphaned ragdoll.
        world.despawn(body_entity);
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.016));
        schedule.run(&mut world);
        assert!(!world.resource::<driven::DefeatRagdolls>().is_active(who));
        assert_eq!(world.resource::<driven::DefeatRagdolls>().count(), 0);
    }

    #[test]
    fn combat_head_turning_converges_in_two_seconds() {
        use swtor_physics::driver::{CombatParameters, Driver, Motion, Sets};
        use swtor_world::clipset::Weapon;

        let skel = make_test_skeleton();
        let set = make_test_animation_set(skel);
        let mut body = SkinnedBody {
            set: set.clone(),
            joints: vec![],
            active_joints: vec![],
            helper_joint: None,
            pieces: vec![],
            speaks: false,
            body_type: "bmn".into(),
            spawner: None,
            weights: idle_weights(),
            phase: 0.0,
            aim: 0.0,
            cutscene_anim: Default::default(),
            weapon: None,
            weapon_color: None,
            muzzle: None,
            weapon_attachments: vec![],
            ranged_weapon: None,
            weapon_homes: vec![],
            stowed: false,
            stow_wait: 0.0,
            melee_pieces: vec![],
            ranged_pieces: vec![],
            weapon_drawn: false,
            melee_sound_type: None,
            melee_offhand_sound_type: None,
            ranged_sound_type: None,
            ranged_offhand_sound_type: None,
            placement: Transform::IDENTITY,
            head_pieces: vec![],
            helmet_pieces: vec![],
            helmet_hidden: false,
            look_at_target: None,
            look_at_yaw: 0.0,
            look_at_pitch: 0.0,
            inverse_bind: set.base_inverse_binds.clone(),
            cloth: vec![],
            snap_cloth_only: false,
            cloth_skipped_secs: 0.0,
            scratch: Default::default(),
            posed_once: false,
            shadow_culled: false,
            last_reported_weapon: None,
            last_aabb: None,
        };

        let sets = Sets::default();
        let none = |_: &str| None;
        let mut driver = Driver::new(Weapon::Rifle, 10);
        driver.set_combat_params(CombatParameters {
            target_bearing_deg: 60.0,
            target_pitch_deg: -20.0,
            has_target: true,
            in_combat: true,
            ..Default::default()
        });

        let dt = 1.0 / 60.0;
        let mut expected = (0.0_f32, 0.0_f32);
        let mut has_look_at = false;
        for _ in 0..120 {
            let pose = driver.step(dt, Motion::default(), &sets, &none);
            expected = (pose.ik.head_look_yaw, pose.ik.head_look_pitch);
            has_look_at = step_head_look_at(&mut body, dt, None, Some(expected));
        }

        assert!(has_look_at, "combat head look-at must be active");
        assert!(expected.0 > 0.1 && expected.1 > 0.05);
        assert!(
            body.look_at_yaw >= expected.0 * 0.98,
            "yaw should reach >= 98% of clamped angle (got {}, expected {})",
            body.look_at_yaw,
            expected.0
        );
        assert!(
            body.look_at_pitch >= expected.1 * 0.98,
            "pitch should reach >= 98% of clamped angle (got {}, expected {})",
            body.look_at_pitch,
            expected.1
        );

        // Explicit/cutscene look target takes priority over combat target.
        body.look_at_yaw = 0.0;
        body.look_at_pitch = 0.0;
        for _ in 0..120 {
            let _ = step_head_look_at(&mut body, dt, Some((-0.4, 0.1)), Some(expected));
        }
        assert!(
            body.look_at_yaw <= -0.4 * 0.98,
            "cutscene/explicit look target must override combat target (got {})",
            body.look_at_yaw
        );
    }

    #[test]
    fn stance_change_after_idle_blends_from_last_idle_pose() {
        use swtor_physics::driver::Motion;
        use swtor_world::clipset::Weapon;

        let tmp = std::env::temp_dir().join(format!("openhero_oh05_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("empty temp install must open");

        let skel = make_test_skeleton();
        let set = make_test_animation_set(skel);
        let mut bank = driven::ClipBank::default();
        let mut drv = driven::Driven::new_for_test(&set, Weapon::Saber, 1);

        let dt = 1.0 / 60.0;
        let weights = idle_weights();
        let mut phase = 0.0_f32;
        let len = set.idle.length.max(0.001);

        // Idle for 2 seconds; Driven::apply is skipped because no layers are active.
        for _ in 0..120 {
            let _ = drv.step(dt, Motion::default(), None, &mut bank, &install, &set);
            assert!(
                !drv.has_active_layers(),
                "idle body with no active layers must remain eligible for shared pose cache"
            );
            phase = (phase + dt / len) % 1.0;
            drv.record_movement(weights, phase);
        }

        let mut last_idle_scratch = viewer::model::PoseScratch::default();
        pose_blended_local_into(&set, &weights, phase, &mut last_idle_scratch);

        // Transition to combat stance; first blended pose must match the last idle pose.
        drv.ask(driven::Ask::Fight, &mut bank, &install, &set);
        let next_set = drv.step(dt, Motion::default(), None, &mut bank, &install, &set);
        assert!(
            drv.has_active_layers(),
            "stance change must activate fade layer"
        );

        let mut blended_scratch = viewer::model::PoseScratch::default();
        let next_phase = (phase + dt / next_set.idle.length.max(0.001)) % 1.0;
        pose_blended_local_into(&next_set, &weights, next_phase, &mut blended_scratch);
        drv.apply(&mut blended_scratch.local, &mut bank, &install, &next_set);

        assert_eq!(blended_scratch.local.len(), last_idle_scratch.local.len());
        for (i, (got, want)) in blended_scratch
            .local
            .iter()
            .zip(last_idle_scratch.local.iter())
            .enumerate()
        {
            assert!(
                got.translation.abs_diff_eq(want.translation, 1e-4),
                "bone {i} translation mismatch: got {:?}, want {:?}",
                got.translation,
                want.translation
            );
            assert!(
                got.rotation.dot(want.rotation).abs() > 1.0 - 1e-5,
                "bone {i} rotation mismatch: got {:?}, want {:?}",
                got.rotation,
                want.rotation
            );
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn death_without_clip_activates_driven_layers() {
        use swtor_physics::driver::{Motion, Request, Sets};
        use swtor_world::clipset::Weapon;

        let tmp =
            std::env::temp_dir().join(format!("openhero_oh12_death_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("empty temp install must open");

        let skel = make_test_skeleton();
        let set = make_test_animation_set(skel);
        let mut bank = driven::ClipBank::default();
        let mut drv = driven::Driven::new_for_test(&set, Weapon::Saber, 1);

        let empty_sets = Sets::default();
        let none = |_: &str| None;
        drv.driver.request(
            Request::Die {
                on_back: true,
                clip: None,
            },
            &empty_sets,
            &none,
        );
        let _ = drv.step(
            1.0 / 60.0,
            Motion::default(),
            None,
            &mut bank,
            &install,
            &set,
        );
        assert!(
            drv.has_active_layers(),
            "body with no death clip must still activate driven pose path for ragdoll"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn idle_fighter_with_facial_expression_activates_driven_layers() {
        use swtor_physics::driver::Motion;
        use swtor_world::clipset::Weapon;

        let tmp =
            std::env::temp_dir().join(format!("openhero_oh12_facial_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("empty temp install must open");

        let skel = make_test_skeleton();
        let set = make_test_animation_set(skel);
        let mut bank = driven::ClipBank::default();
        let mut drv = driven::Driven::new_for_test(&set, Weapon::Rifle, 2);

        drv.driver.trigger_hit_flinch(0.5);
        let _ = drv.step(
            1.0 / 60.0,
            Motion::default(),
            None,
            &mut bank,
            &install,
            &set,
        );
        assert!(
            drv.has_active_layers(),
            "idle fighter with facial expression must activate driven pose path"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn two_skeletons_with_same_folder_keep_own_stance_sets_and_clips() {
        use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};
        use swtor_physics::driver::Motion;
        use swtor_world::clipset::Weapon;

        let tmp = std::env::temp_dir().join(format!(
            "openhero_oh13_skel_key_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("empty temp install must open");

        let mk_bone = |name: &str, parent: Option<u32>, pos: [f32; 3]| Bone {
            name: name.to_string(),
            parent,
            local: bevy::math::Mat4::from_translation(Vec3::from_array(pos) * 10.0)
                .to_cols_array_2d(),
            inverse_bind: bevy::math::Mat4::IDENTITY.to_cols_array_2d(),
        };
        let skel_a = make_test_skeleton();
        let skel_b = Model {
            kind: Kind::Skeleton,
            meshes: Vec::new(),
            skeleton: vec![
                mk_bone("Pelvis", None, [0.0, 1.0, 0.0]),
                mk_bone("Spine", Some(0), [0.0, 0.3, 0.0]),
                mk_bone("Chest", Some(1), [0.0, 0.3, 0.0]),
                mk_bone("Head", Some(2), [0.0, 0.25, 0.0]),
            ],
            attachments: Vec::new(),
            materials: Vec::new(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
        };

        let mut set_a = (*make_test_animation_set(skel_a.clone())).clone();
        set_a.folder = "humanoid/bmnnew".to_string();
        let set_a = std::sync::Arc::new(set_a);

        let mut set_b = (*make_test_animation_set(skel_b.clone())).clone();
        set_b.folder = "humanoid/bmnnew".to_string();
        let set_b = std::sync::Arc::new(set_b);

        let mut bank = driven::ClipBank::default();
        bank.insert_test_clip(
            "humanoid/bmnnew",
            &skel_a,
            "cb_idle_1",
            driven::Loaded {
                clip: (*set_a.idle).clone(),
                bones: vec![Some(0)],
                strike: None,
                fires: vec![],
                events: vec![],
            },
        );
        bank.insert_test_clip(
            "humanoid/bmnnew",
            &skel_b,
            "cb_idle_1",
            driven::Loaded {
                clip: (*set_b.idle).clone(),
                bones: vec![Some(0), Some(1)],
                strike: None,
                fires: vec![],
                events: vec![],
            },
        );

        let hit_a = bank
            .clip(&install, "humanoid/bmnnew", &skel_a, "cb_idle_1")
            .expect("clip for skeleton A");
        let hit_b = bank
            .clip(&install, "humanoid/bmnnew", &skel_b, "cb_idle_1")
            .expect("clip for skeleton B");
        assert_eq!(hit_a.bones.len(), 1);
        assert_eq!(hit_b.bones.len(), 2);

        let mut drv_a = driven::Driven::new_for_test(&set_a, Weapon::Saber, 1);
        let mut drv_b = driven::Driven::new_for_test(&set_b, Weapon::Saber, 2);
        drv_a.ask(driven::Ask::Fight, &mut bank, &install, &set_a);
        drv_b.ask(driven::Ask::Fight, &mut bank, &install, &set_b);

        let out_a = drv_a.step(
            1.0 / 60.0,
            Motion::default(),
            None,
            &mut bank,
            &install,
            &set_a,
        );
        let out_b = drv_b.step(
            1.0 / 60.0,
            Motion::default(),
            None,
            &mut bank,
            &install,
            &set_b,
        );
        assert_eq!(out_a.skeleton.skeleton.len(), skel_a.skeleton.len());
        assert_eq!(out_b.skeleton.skeleton.len(), skel_b.skeleton.len());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn encounter_spawners_1_42m_apart_are_not_deduplicated_while_ambient_spawners_deduplicate() {
        let mut game = make_test_game();
        let outfit = viewer::appearance::Outfit {
            body_type: "bmn".to_string(),
            parts: vec![viewer::appearance::Part {
                slot: "chest".to_string(),
                model: 1,
                mesh: "art/armor/flesh_raider.gr2".to_string(),
                material: None,
                overrides: Vec::new(),
                attachments: Vec::new(),
                skin_group: None,
            }],
            no_index: Vec::new(),
            unresolved: Vec::new(),
            player: false,
        };
        let encounter = Some(swtor_world::spawners::EncounterSlot {
            fqn: "enc.location.tython.callef_flesh_raiders".to_string(),
            slot: "PREDATOR_B".to_string(),
        });
        let enc_a = Spawner {
            name: "predator_1".to_string(),
            path: "predator_1".to_string(),
            fqn: "enc.location.tython.callef_flesh_raiders".to_string(),
            kind: SpawnerKind::Creature,
            encounter: encounter.clone(),
            encounter_instance: Some(1),
            idle: None,
            position: [0.0, 0.0, 0.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let enc_b = Spawner {
            name: "predator_2".to_string(),
            position: [1.42, 0.0, 0.0],
            ..enc_a.clone()
        };

        let mut placed = Vec::new();
        let mut aliases = std::collections::HashMap::new();
        let look_a = dedup_look(&mut game, &enc_a, &outfit, false, &placed, &mut aliases)
            .expect("first encounter spawner spawns");
        placed.push((look_a, Vec3::from(enc_a.position), enc_a.name.clone()));

        // Encounter spawner 1.42 m away must not be deduplicated (neither via allow_dedup=false nor true).
        assert!(dedup_look(&mut game, &enc_b, &outfit, false, &placed, &mut aliases).is_some());
        assert!(dedup_look(&mut game, &enc_b, &outfit, true, &placed, &mut aliases).is_some());
        assert!(aliases.is_empty());

        // Ambient non-combat spawner 1.42 m away with identical appearance still deduplicates.
        let ambient_a = Spawner {
            name: "ambient_1".to_string(),
            path: "ambient_1".to_string(),
            fqn: "spn.location.tython.ambient_guard_1".to_string(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [10.0, 0.0, 0.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let ambient_b = Spawner {
            name: "ambient_2".to_string(),
            position: [11.42, 0.0, 0.0],
            ..ambient_a.clone()
        };
        let amb_look = dedup_look(&mut game, &ambient_a, &outfit, true, &placed, &mut aliases)
            .expect("first ambient spawner spawns");
        placed.push((
            amb_look,
            Vec3::from(ambient_a.position),
            ambient_a.name.clone(),
        ));
        assert!(dedup_look(&mut game, &ambient_b, &outfit, true, &placed, &mut aliases).is_none());
        assert_eq!(
            aliases.get("ambient_2").map(String::as_str),
            Some("ambient_1")
        );
    }

    #[test]
    fn adaptive_cloth_lod0_caps_npcs_and_preserves_player() {
        use swtor_physics::cloth::ClothLod;
        let mut entries = Vec::new();
        // Index 0: player at 25 m (still keeps Lod0).
        entries.push((true, true, Some(25.0)));
        // Indices 1..=16: NPCs at 2 m .. 17 m.
        for i in 1..=16 {
            entries.push((false, true, Some(i as f32 + 1.0)));
        }
        // Index 17: NPC at 25 m (beyond 18 m, cannot get Lod0 even if slots were open).
        entries.push((false, true, Some(25.0)));

        let lods = compute_adaptive_cloth_min_lods(&entries);
        assert_eq!(lods[0], ClothLod::Lod0);
        assert_eq!(
            lods[1..=4].iter().filter(|&&l| l == ClothLod::Lod0).count(),
            MAX_NPC_CLOTH_LOD0
        );
        assert_eq!(
            lods[5..=12]
                .iter()
                .filter(|&&l| l == ClothLod::Lod1)
                .count(),
            MAX_NPC_CLOTH_LOD1
        );
        assert!(lods[13..=17].iter().all(|&l| l == ClothLod::Lod2));
    }

    #[test]
    fn cloth_joints_follow_the_body_at_60_fps_on_every_detail_level() {
        use swtor_physics::cloth::*;
        let particle = |bone_idx: usize, pinned: bool| ClothParticleDef {
            bone_idx,
            damping: 0.2,
            movement_force_factor: 0.5,
            inv_sim_weight: if pinned { 1.0 } else { 0.0 },
            is_pinned: pinned,
            is_fully_simulated: !pinned,
            collider_mask: 0,
        };
        let identity = GlamMat4::IDENTITY.to_cols_array_2d();
        let bone = |name: &str, parent_idx: usize, y: f32| AttachedBone {
            name: name.into(),
            parent_idx,
            bone_to_parent: PoseTransform {
                rot: swtor_physics::cloth::Quat::IDENTITY,
                pos: swtor_physics::cloth::Vec3::new(0.0, y, 0.0),
            },
            inverse_bind_metres: identity,
        };
        let bound = BoundCloth {
            def: ClothDef {
                gravity: swtor_physics::cloth::Vec3::new(0.0, -2.5, 0.0),
                lod_scale: 0.01,
                has_custom_lod_distances: false,
                lod_dist_sq: [-1.0; 4],
                bones: vec![ClothBoneDef {
                    bone_idx: 1,
                    rest_dir_local: swtor_physics::cloth::Vec3::NEG_Y,
                    start_particle: Some(0),
                    end_particle: Some(1),
                }],
                particles: vec![particle(1, true), particle(2, false)],
                collidable_particles: vec![],
                edges: vec![ClothEdgeDef {
                    node1: 0,
                    node2: 1,
                    rest_length: 0.02,
                    min_length: 0.015,
                    max_length: 0.025,
                    spring_strength: 4.0,
                    weight_mode: 0,
                }],
                colliders: vec![],
                angle_constraints: vec![],
                triangles: vec![],
            },
            attached_bones: vec![bone("cloth_0", 0, 0.0), bone("cloth_1", 1, -0.02)],
            base_bone_count: 1,
        };
        for min_lod in [ClothLod::Lod0, ClothLod::Lod1, ClothLod::Lod2] {
            let mut job = ClothStepJob {
                entity: Entity::PLACEHOLDER,
                cloth: vec![ClothRun {
                    sim: ClothInstance::new(bound.clone()),
                    joints: vec![],
                }],
                world_mats: vec![identity],
                world_rot: swtor_physics::cloth::Quat::IDENTITY,
                world_pos: swtor_physics::cloth::Vec3::ZERO,
                dt: 1.0 / 60.0,
                cam_dist: None,
                cloth_physics: true,
                is_player: false,
                min_lod,
                matrices: vec![Vec::new()],
            };
            // The body rises 1 cm a frame. A step is due at least every
            // second frame, so the pinned joint is never further behind.
            for frame in 0..30 {
                let height = frame as f32 * 0.01;
                job.world_mats[0][3][1] = height;
                step_cloth_job(&mut job);
                assert_eq!(job.matrices[0].len(), 2, "{min_lod:?} frame {frame}");
                let behind = height - job.matrices[0][0][3][1];
                assert!(
                    (-1e-3..=0.011).contains(&behind),
                    "{min_lod:?} frame {frame}: the joint is {behind} m behind"
                );
            }
        }
    }

    #[test]
    fn merge_keeps_models_with_different_detail_levels_apart() {
        let mut meshes = Assets::<Mesh>::default();
        let mut mesh = |bone: u16| {
            let mut m = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::default(),
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            );
            m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
            m.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_INDEX,
                bevy::mesh::VertexAttributeValues::Uint16x4(vec![[bone, 0, 0, 0]; 3]),
            );
            m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 3]);
            m.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            meshes.add(m)
        };
        let material = Handle::<StandardMaterial>::default();
        let mut part = |slot: &str, levels: &[u32]| OutfitPart {
            slot: slot.into(),
            pieces: levels
                .iter()
                .map(|&level| OutfitPiece {
                    weapon_fx: None,
                    mesh: Some(mesh(1)),
                    has_skin: true,
                    used_bones: vec![1],
                    lod: Some((level, 2)),
                    material: material.clone(),
                    is_eye: false,
                    shader: None,
                    palette: None,
                    transform: Transform::IDENTITY,
                })
                .collect(),
            weapon: None,
            on_back: false,
            stow: None,
            muzzle: None,
            weapon_attachments: vec![],
            weapon_color: None,
        };
        let mut parts = vec![
            part("chest", &[0, 1, 2]),
            part("leg", &[0, 2]),
            part("boot", &[0, 1, 2]),
        ];
        let sets = lod_level_sets(&parts);
        assert_eq!(sets[0], sets[2]);
        assert_ne!(sets[0][0], sets[1][0]);
        merge_compatible_pieces(&mut parts, 1, 16, &mut meshes, None);
        // The legs have no middle level, so they stay whole: merged by level,
        // they would vanish at the distance that shows the middle one.
        assert!(parts[1].pieces.iter().all(|p| p.mesh.is_some()));
        assert!(parts[0].pieces.iter().all(|p| p.mesh.is_some()));
        assert!(parts[2].pieces.iter().all(|p| p.mesh.is_none()));
    }

    #[test]
    fn merge_compatible_pieces_shares_cached_mesh_across_twenty_npcs_and_frees_when_dropped() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<Mesh>().init_asset::<StandardMaterial>();

        let make_skinned = |x: f32, bone: u16| {
            let mut m = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::default(),
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
            );
            m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
            m.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_INDEX,
                bevy::mesh::VertexAttributeValues::Uint16x4(vec![[bone, 0, 0, 0]; 3]),
            );
            m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 3]);
            m.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            m
        };

        let (src_a, src_b, mat, base_count) = {
            let world = app.world_mut();
            let src_a = world
                .resource_mut::<Assets<Mesh>>()
                .add(make_skinned(0.0, 1));
            let src_b = world
                .resource_mut::<Assets<Mesh>>()
                .add(make_skinned(2.0, 3));
            let mat = world
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial::default());
            let base_count = world.resource::<Assets<Mesh>>().len();
            (src_a, src_b, mat, base_count)
        };
        let mut cache = OutfitMeshCache::default();

        let make_parts = || {
            vec![
                OutfitPart {
                    slot: "chest".into(),
                    pieces: vec![OutfitPiece {
                        weapon_fx: None,
                        mesh: Some(src_a.clone()),
                        has_skin: true,
                        used_bones: vec![1],
                        lod: Some((0, 1)),
                        material: mat.clone(),
                        is_eye: false,
                        shader: None,
                        palette: None,
                        transform: Transform::IDENTITY,
                    }],
                    weapon: None,
                    on_back: false,
                    stow: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    weapon_color: None,
                },
                OutfitPart {
                    slot: "leg".into(),
                    pieces: vec![OutfitPiece {
                        weapon_fx: None,
                        mesh: Some(src_b.clone()),
                        has_skin: true,
                        used_bones: vec![3],
                        lod: Some((0, 1)),
                        material: mat.clone(),
                        is_eye: false,
                        shader: None,
                        palette: None,
                        transform: Transform::IDENTITY,
                    }],
                    weapon: None,
                    on_back: false,
                    stow: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    weapon_color: None,
                },
            ]
        };

        let mut merged_ids = Vec::new();
        let mut live_handles = Vec::new();
        {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            for _ in 0..20 {
                let mut parts = make_parts();
                merge_compatible_pieces(
                    &mut parts,
                    0x1234,
                    16,
                    &mut meshes,
                    Some(&mut cache.merged),
                );
                let merged = parts[0].pieces[0].mesh.clone().expect("merged mesh");
                assert!(parts[1].pieces[0].mesh.is_none());
                assert_eq!(parts[0].pieces[0].used_bones, vec![1, 3]);
                merged_ids.push(merged.id());
                live_handles.push(merged);
            }
            // All 20 NPCs share the single merged mesh.
            assert_eq!(meshes.len(), base_count + 1);
        }
        assert!(merged_ids.iter().all(|&id| id == merged_ids[0]));

        // Dropping all strong handles frees the merged mesh (weak cache does not leak it).
        let first_id = merged_ids[0];
        drop(live_handles);
        app.update();
        assert!(!app.world().resource::<Assets<Mesh>>().contains(first_id));

        // A subsequent NPC re-merges cleanly.
        let mut parts = make_parts();
        {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            merge_compatible_pieces(&mut parts, 0x1234, 16, &mut meshes, Some(&mut cache.merged));
            assert!(parts[0].pieces[0].mesh.is_some());
            assert_eq!(meshes.len(), base_count + 1);
            // Another skeleton's merge drops the entries of freed meshes.
            drop(parts);
        }
        app.update();
        let mut parts = make_parts();
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        merge_compatible_pieces(&mut parts, 0x5678, 16, &mut meshes, Some(&mut cache.merged));
        assert_eq!(cache.merged.len(), 1);
    }

    #[test]
    fn update_character_lods_uses_nearest_finer_level_and_main_camera_distance() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(make_test_game());
        app.add_systems(Update, update_character_lods);

        let set = make_test_animation_set(make_test_skeleton());
        let (lod0, lod2, cam_entity) = {
            let world = app.world_mut();
            let lod0 = world.spawn(Visibility::Inherited).id();
            let lod2 = world.spawn(Visibility::Hidden).id();
            let cam_entity = world
                .spawn((
                    Camera::default(),
                    GlobalTransform::from_xyz(0.0, 0.0, 25.0),
                    viewer::MainCamera,
                ))
                .id();
            world.spawn((
                SkinnedBody {
                    set: set.clone(),
                    joints: vec![],
                    active_joints: vec![],
                    helper_joint: None,
                    pieces: vec![lod0, lod2],
                    speaks: false,
                    body_type: "bmn".into(),
                    spawner: None,
                    weights: idle_weights(),
                    phase: 0.0,
                    aim: 0.0,
                    cutscene_anim: Default::default(),
                    weapon: None,
                    weapon_color: None,
                    muzzle: None,
                    weapon_attachments: vec![],
                    ranged_weapon: None,
                    weapon_homes: vec![],
                    stowed: false,
                    stow_wait: 0.0,
                    melee_pieces: vec![],
                    ranged_pieces: vec![],
                    weapon_drawn: false,
                    melee_sound_type: None,
                    melee_offhand_sound_type: None,
                    ranged_sound_type: None,
                    ranged_offhand_sound_type: None,
                    placement: Transform::IDENTITY,
                    head_pieces: vec![],
                    helmet_pieces: vec![],
                    helmet_hidden: false,
                    look_at_target: None,
                    look_at_yaw: 0.0,
                    look_at_pitch: 0.0,
                    inverse_bind: set.base_inverse_binds.clone(),
                    cloth: vec![],
                    snap_cloth_only: false,
                    cloth_skipped_secs: 0.0,
                    scratch: Default::default(),
                    posed_once: false,
                    shadow_culled: false,
                    last_reported_weapon: None,
                    last_aabb: None,
                },
                SkinnedBodyLods {
                    pieces: vec![(lod0, 0, 2), (lod2, 2, 2)],
                    piece_groups: vec![0, 0],
                    active_lod: Some(0),
                    last_helmet_hidden: false,
                },
                Visibility::Inherited,
                Transform::IDENTITY,
            ));
            (lod0, lod2, cam_entity)
        };

        // At 25 m (desired_base == 1), LOD 1 is missing so lod0 (nearest finer) stays visible.
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(lod0),
            Some(&Visibility::Inherited)
        );
        assert_eq!(
            app.world().get::<Visibility>(lod2),
            Some(&Visibility::Hidden)
        );

        // Move MainCamera to 45 m (desired_base == 2): lod2 becomes visible.
        *app.world_mut()
            .get_mut::<GlobalTransform>(cam_entity)
            .unwrap() = GlobalTransform::from_xyz(0.0, 0.0, 45.0);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(lod0),
            Some(&Visibility::Hidden)
        );
        assert_eq!(
            app.world().get::<Visibility>(lod2),
            Some(&Visibility::Inherited)
        );

        // A conversation's end shows every helmet piece, so it asks for the
        // levels to be chosen again even though nothing else changed.
        *app.world_mut().get_mut::<Visibility>(lod0).unwrap() = Visibility::Inherited;
        app.world_mut()
            .query::<&mut SkinnedBodyLods>()
            .single_mut(app.world_mut())
            .unwrap()
            .refresh(false);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(lod0),
            Some(&Visibility::Hidden)
        );
        assert_eq!(
            app.world().get::<Visibility>(lod2),
            Some(&Visibility::Inherited)
        );
    }
}
