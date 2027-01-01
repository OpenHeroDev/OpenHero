//! NPC faces: an NPC record's `npp.` appearance, its head slot, and the
//! mesh and materials the head's index names in the player's install.
//!
//! The appearance and its head are [`fmt_swtor::appearance`]'s: one record
//! for an NPC, the player character and a restyle override alike. This
//! module only knows how to find an NPC's in the object database and to
//! read the index the install keeps.

use std::collections::{BTreeSet, HashMap};

use crate::catalog::PrototypeCatalog;
use crate::materials::{Dye, Paint};
use crate::spawners::{Spawner, SpawnerKind};
use fmt_swtor::appearance::{self, Appearance, Index, Names};
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known;

pub use fmt_swtor::appearance::{Colours, Head, Outfit, Part, head_from};

/// The largest side a head's texture is decoded at. A conversation camera
/// fills the screen with one head, and only one or two maps are on screen
/// at a time, so a head's map is worth eight times a prop's.
pub const HEAD_MAX_SIDE: u32 = 1024;

/// An animated placeable's model: the body type its skeleton names
/// (`repdropship` for `repdropship_skeleton`), its skinned mesh and its
/// material, as install paths. A `plc.` record names a `dyn.` record, which
/// names a character spec (`.mag`) as a creature's does: the Jedi Knight's
/// arrival dropship (`plc.generic.vehicle.cinematic.rep_dropship`) has a
/// 42-bone skeleton and its clips under `anim/placeable/repdropship`. The
/// last value is the scale the `dyn.` record draws it at (0.75 for that
/// dropship), 1 when it names none.
pub fn placeable_rig(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &str,
) -> Result<(String, String, Option<String>, f32), String> {
    placeable_rig_placed(install, catalog, record).map(|(b, m, mat, s, _, _)| (b, m, mat, s))
}

/// [`placeable_rig`] with the `dyn.` record's own offset (metres) and turn
/// (degrees, pitch yaw roll) of the visual from where the placeable stands:
/// the Bounty Hunter's transport is drawn half a turn round and 50 m aside.
#[allow(clippy::type_complexity)]
pub fn placeable_rig_placed(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &str,
) -> Result<(String, String, Option<String>, f32, [f32; 3], [f32; 3]), String> {
    let first_text = |fields: &Fields, test: &dyn Fn(&str) -> bool| -> Option<String> {
        fn walk(v: &Value, test: &dyn Fn(&str) -> bool) -> Option<String> {
            match v {
                Value::Str(s) if test(s) => Some(s.clone()),
                Value::Object(fields) => fields.iter().find_map(|f| walk(&f.value, test)),
                Value::List(items) => items.iter().find_map(|i| walk(i, test)),
                Value::Map(entries) => entries.iter().find_map(|(_, v)| walk(v, test)),
                _ => None,
            }
        }
        fields.fields.iter().find_map(|f| walk(&f.value, test))
    };
    let plc = catalog.fields_by_name(install, record)?;
    let dyn_name = first_text(&plc, &|s| s.starts_with("dyn."))
        .ok_or_else(|| format!("{record}: names no dyn. record"))?;
    let dynamic = catalog.fields_by_name(install, &dyn_name)?;
    let row = rig_row(&dynamic.fields).unwrap_or(&dynamic.fields);
    let spec_path = first_text(&dynamic, &|s| s.to_ascii_lowercase().ends_with(".mag"))
        .ok_or_else(|| format!("{dyn_name}: names no character spec"))?;
    let path = format!(
        "/resources/{}",
        spec_path.replace('\\', "/").trim_start_matches('/')
    );
    let bytes = install
        .read(&path)
        .ok_or_else(|| format!("{path}: not in the install"))?
        .map_err(|e| e.to_string())?;
    let spec = fmt_swtor::charspec::read(&bytes)?;
    let body_type = spec
        .skeleton
        .trim()
        .trim_end_matches(".gr2")
        .trim_end_matches("_skeleton")
        .to_ascii_lowercase();
    let mesh = spec
        .parts
        .get("Mesh")
        .ok_or_else(|| format!("{path}: no Mesh"))?
        .replace('\\', "/");
    // One material per material group of the mesh, space-separated (the
    // Imperial shuttle names `…troop_transport_01 …troop_transport_02`).
    let materials: Vec<String> = spec
        .parts
        .get("Material")
        .map(|m| {
            m.split_whitespace()
                .map(|name| {
                    format!(
                        "resources/art/shaders/materials/{}.mat",
                        name.to_ascii_lowercase()
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let material = materials.first().cloned();
    PLACEABLE_GROUP_MATERIALS.lock().ok().map(|mut held| {
        held.get_or_insert_with(Default::default)
            .insert(record.to_string(), materials.clone())
    });
    let scale = find_vec3(row, DYN_SCALE).map_or(1.0, |v| v[0]).max(0.01);
    // Its clips: the spec's own folder, whose networks are named after its
    // prefix when it keeps no `anim_library.mph` (the Bounty Hunter's
    // transport: `neuheavyutilityship/repdropship_action.mph`), else the
    // folder its prefix names.
    if let (Some(folder), Some(prefix)) =
        (spec.anim_folder_path(), spec.anim_network_prefix.as_deref())
    {
        crate::clips::set_network_prefix(&folder, prefix);
    }
    let own = spec
        .anim_folder_path()
        .filter(|f| crate::clips::library(install, f).is_some());
    let network = spec.anim_network_prefix.as_deref().and_then(|prefix| {
        let kind = spec.anim_folder_path()?;
        let parent = kind.trim_end_matches('/').rsplit_once('/')?.0.to_string();
        let folder = format!("{parent}/{}", prefix.trim().to_ascii_lowercase());
        crate::clips::library(install, &folder)
            .is_some()
            .then_some(folder)
    });
    if let Some(folder) = own.or(network) {
        crate::clips::set_body_folder(&body_type, &folder);
    }
    let offset = find_vec3(row, DYN_OFFSET).unwrap_or([0.0; 3]);
    let turn = find_vec3(row, DYN_TURN).unwrap_or([0.0; 3]);
    Ok((
        body_type,
        format!("resources/{}", mesh.trim_start_matches('/')),
        material,
        scale,
        offset,
        turn,
    ))
}

/// Each animated placeable's material per mesh group, by record, as its
/// spec lists them ([`placeable_rig`] keeps the first as the part's own).
static PLACEABLE_GROUP_MATERIALS: std::sync::Mutex<Option<HashMap<String, Vec<String>>>> =
    std::sync::Mutex::new(None);

/// The materials a placeable's spec gives its mesh groups, group 0 first.
pub fn placeable_group_materials(record: &str) -> Vec<String> {
    PLACEABLE_GROUP_MATERIALS
        .lock()
        .ok()
        .and_then(|held| held.as_ref().and_then(|m| m.get(record).cloned()))
        .unwrap_or_default()
}

/// A `dyn.` record's visual offset and turn from its placeable.
const DYN_OFFSET: u64 = 0x4000_0004_950f_6075;
const DYN_TURN: u64 = 0x4000_0004_950f_6076;

/// The scale a `dyn.` record's visual is drawn at (`[0.75, 0.75, 0.75]` on
/// the cinematic dropship).
const DYN_SCALE: u64 = 0x4000_0004_950f_6077;

/// The row of a `dyn.` record's list that names a character spec. Each row has
/// an offset, a turn and a scale of its own. The rows before the rig's can be
/// effects: the cruiser outside the Esseles's bridge comes after its blaster
/// bolts.
fn rig_row(fields: &[Field]) -> Option<&[Field]> {
    let is_spec =
        |v: &Value| matches!(v, Value::Str(s) if s.to_ascii_lowercase().ends_with(".mag"));
    if fields.iter().any(|f| is_spec(&f.value)) {
        return Some(fields);
    }
    fields.iter().find_map(|f| match &f.value {
        Value::Object(inner) => rig_row(inner),
        Value::List(items) => items.iter().find_map(|item| match item {
            Value::Object(inner) => rig_row(inner),
            _ => None,
        }),
        _ => None,
    })
}

fn find_vec3(fields: &[Field], id: u64) -> Option<[f32; 3]> {
    fields.iter().find_map(|f| match &f.value {
        Value::Vec3(v) if f.id == id => Some(*v),
        Value::Object(inner) => find_vec3(inner, id),
        Value::List(items) => items.iter().find_map(|i| match i {
            Value::Object(inner) => find_vec3(inner, id),
            _ => None,
        }),
        _ => None,
    })
}

/// An NPC's appearance, read from the record a spawner's data names. A record
/// that lists several looks, or several choices for a slot, gives this
/// placement one of them ([`Spawner::roll`]).
pub fn appearance_for_spawner(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    spawner: &crate::spawners::Spawner,
) -> Result<Appearance, String> {
    sized_appearance_for_spawner(install, catalog, spawner).map(|(appearance, _)| appearance)
}

/// As [`appearance_for_spawner`], with the size that the NPC is drawn at
/// ([`look_size`]).
pub fn sized_appearance_for_spawner(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    spawner: &crate::spawners::Spawner,
) -> Result<(Appearance, f32), String> {
    // The spawner's own record holds no appearance. The NPC record its rows
    // spawn does, so each spawned record is tried in row order.
    let mut first_problem = None;
    let seed = spawner.roll();
    for (name, mut record) in catalog.spawned_records(install, spawner)? {
        choose_look(&mut record, seed);
        match appearance_of(install, catalog, &record, Some(seed)) {
            Ok(appearance) => {
                let size = look_size(&record, catalog.species_sizes(install));
                return Ok((appearance, size));
            }
            Err(problem) => {
                first_problem.get_or_insert(format!("{name}: {problem}"));
            }
        }
    }
    Err(first_problem.unwrap_or_else(|| "spawner spawns no record".to_string()))
}

/// A record's appearance, by name: `npc.…` or `npp.…`. Where the record gives
/// several choices, this is the first of each.
pub fn appearance_for_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    name: &str,
) -> Result<Appearance, String> {
    record_appearance(install, catalog, name, None)
}

/// As [`appearance_for_record`], for one character among many that share the
/// record. `seed` decides which of the record's choices it gets.
pub fn appearance_for_record_seeded(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    name: &str,
    seed: u64,
) -> Result<Appearance, String> {
    record_appearance(install, catalog, name, Some(seed))
}

fn record_appearance(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    name: &str,
    seed: Option<u64>,
) -> Result<Appearance, String> {
    let mut record = catalog.fields_by_name(install, name)?;
    if name.starts_with("npp.") {
        let lookup = CatalogLookup { install, catalog };
        let base = Appearance::read_seeded(&record, &lookup, seed)?;
        return Ok(apply_npp_looks(install, name, base));
    }
    if let Some(seed) = seed {
        choose_look(&mut record, seed);
    }
    appearance_of(install, catalog, &record, seed)
}

/// The size that an NPC's record draws its first look at, 1 being the size of
/// its body type. It is the look's own size times the size of its species.
/// The size of each species is in `chrSpeciesScalePrototype`.
///
/// SWTOR draws the NPC at this size in the world and in conversations. The
/// stages are made for it: the cameras that film a tall or a short speaker
/// aim at the height of that speaker's head.
pub fn look_size(record: &Fields, species: &known::SpeciesTable) -> f32 {
    let look = record.fields.iter().find_map(|f| match &f.value {
        Value::List(looks) if f.id == NPC_EQUIPMENT => looks.iter().find_map(|look| match look {
            Value::Object(fields) => Some(fields),
            _ => None,
        }),
        _ => None,
    });
    let Some(look) = look else { return 1.0 };
    let value = |id: u64| look.iter().find(|f| f.id == id).map(|f| &f.value);
    // A look that stores 0 has no size of its own.
    let own = match value(known::NPC_SCALE_ADJUSTMENT) {
        Some(Value::Float(size)) if *size > 0.0 => *size,
        _ => 1.0,
    };
    let of_species = match value(known::NPC_SPECIE_SCALE) {
        Some(Value::Int(id) | Value::Enum(id)) => species.by_id(*id).map_or(1.0, |s| s.scale),
        _ => 1.0,
    };
    let size = own * of_species;
    if size.is_finite() && size > 0.0 {
        size
    } else {
        1.0
    }
}

/// [`look_size`] of an `npc.` record, by name. It is 1 for every other record
/// and for one that cannot be read.
pub fn size_for_record(install: &tor_vfs::Install, catalog: &PrototypeCatalog, name: &str) -> f32 {
    if !name.starts_with("npc.") {
        return 1.0;
    }
    catalog.fields_by_name(install, name).map_or(1.0, |record| {
        look_size(&record, catalog.species_sizes(install))
    })
}

/// The number of the choice between whole looks. The choices of the slots use
/// the numbers of the slot types, which are small.
const WHOLE_LOOK: u64 = 0x100;

/// Keeps one of the looks that an `npc.` record lists, and drops the others.
/// A look is a body, an `npp.` record and weapons. Every look that names an
/// `npp.` record is as likely as the others. A record with fewer than two of
/// them stays as it is.
///
/// SWTOR's server chooses the look and sends its number, so an even chance is
/// inferred.
fn choose_look(record: &mut Fields, seed: u64) {
    let Some(looks) = record.fields.iter_mut().find_map(|f| match &mut f.value {
        Value::List(looks) if f.id == NPC_EQUIPMENT => Some(looks),
        _ => None,
    }) else {
        return;
    };
    let named: Vec<usize> = looks
        .iter()
        .enumerate()
        .filter(|(_, look)| {
            matches!(look, Value::Object(fields) if fields.iter().any(|f| {
                f.id == LOOK_NPP
                    && match &f.value {
                        Value::Str(name) => name.starts_with("npp."),
                        Value::Ref(id) | Value::Ref2(id) => *id != 0,
                        _ => false,
                    }
            }))
        })
        .map(|(at, _)| at)
        .collect();
    if named.len() < 2 {
        return;
    }
    let chosen = looks.swap_remove(named[appearance::pick(seed, WHOLE_LOOK, named.len())]);
    *looks = vec![chosen];
}

/// A record's head, by name: `npc.…` or `npp.…`.
pub fn head_for_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    name: &str,
) -> Result<Head, String> {
    head_of(install, &appearance_for_record(install, catalog, name)?)
}

/// The equipment fields an `npc.` record carries: one entry per body type,
/// and each entry names a melee item and a ranged item.
const NPC_EQUIPMENT: u64 = 0x4000_0008_2de6_de61;
const EQUIP_BODY: u64 = 0x4000_0008_2de6_de58;
/// The `npp.` record of an entry.
const LOOK_NPP: u64 = 0x4000_000a_731c_d8bf;
const EQUIP_MELEE: u64 = 0x4000_0009_f512_9c77;
const EQUIP_MELEE_OFFHAND: u64 = 0x4000_0009_f512_9c78;
const EQUIP_RANGED: u64 = 0x4000_0009_f512_9c79;
const EQUIP_RANGED_OFFHAND: u64 = 0x4000_0009_f512_9c7a;

/// The weapon meshes an equipment entry names. A record usually gives one
/// real item and an `itm.npc.unarmed` placeholder in the other field.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WeaponMeshes {
    pub melee: Option<String>,
    pub melee_offhand: Option<String>,
    pub ranged: Option<String>,
    pub ranged_offhand: Option<String>,
    /// The blade colour a lightsaber item names. `None` for any other weapon.
    pub blade: Option<[f32; 3]>,
    /// The blade colour for an offhand lightsaber, when carried.
    pub blade_offhand: Option<[f32; 3]>,
    /// The weapon's `.fxspec` (such as `all_lightsaber_dynamic`).
    pub melee_fx_spec: Option<String>,
    /// The offhand weapon's `.fxspec`.
    pub melee_offhand_fx_spec: Option<String>,
    /// The hue name in `fxhuecolors.tbl` for the mainhand weapon.
    pub melee_hue: Option<String>,
    /// The hue name in `fxhuecolors.tbl` for the offhand weapon.
    pub melee_offhand_hue: Option<String>,
    /// One of the 7 `WeaponColor` texture buckets (`red`..`white`).
    pub melee_weapon_color: Option<String>,
    /// One of the 7 `WeaponColor` texture buckets for the offhand weapon.
    pub melee_offhand_weapon_color: Option<String>,
    /// The hue name in `fxhuecolors.tbl` for the bolts of the gun, or of the
    /// offhand gun when only that one has a colour.
    pub ranged_hue: Option<String>,
    /// The `.fxspec` of the gun, and that of the offhand gun. It draws the
    /// glowing and the moving parts of the gun. Its shots have effects of
    /// their own.
    pub ranged_fx_spec: Option<String>,
    pub ranged_offhand_fx_spec: Option<String>,
    /// The hue name for each gun's own effect.
    pub ranged_fx_hue: Option<String>,
    pub ranged_offhand_fx_hue: Option<String>,
    /// GOM `itmSoundType` for the mainhand melee weapon.
    pub melee_sound_type: Option<String>,
    /// GOM `itmSoundType` for the offhand melee weapon.
    pub melee_offhand_sound_type: Option<String>,
    /// GOM `itmSoundType` for the mainhand ranged weapon.
    pub ranged_sound_type: Option<String>,
    /// GOM `itmSoundType` for the offhand ranged weapon.
    pub ranged_offhand_sound_type: Option<String>,
    /// Where each weapon is stowed out of combat.
    pub melee_stow: Option<WeaponStow>,
    pub melee_offhand_stow: Option<WeaponStow>,
    pub ranged_stow: Option<WeaponStow>,
    pub ranged_offhand_stow: Option<WeaponStow>,
}

/// Where a weapon is stowed out of combat, from its row of
/// `itmAppearanceDatatable`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WeaponStow {
    /// The socket's bone. `None` when the row says `NONE`.
    pub socket: Option<String>,
    /// The weapon's place in the socket's frame, in the model's units.
    pub offset: [f32; 3],
    /// Its turn there, in degrees.
    pub rotation: [f32; 3],
    /// Its size there, 1 being the size in the hand.
    pub scale: [f32; 3],
    /// The effect of its holster or scabbard and the bone that is worn on. A
    /// body wears it as long as it has the weapon, also while the weapon is in
    /// the hand.
    pub worn_fx: Option<(String, String)>,
}

impl WeaponStow {
    /// Reads a table row for the main hand or the off hand. `None` when the
    /// row names no bone at all.
    ///
    /// `socket_saber` and `socket_pistol` name a pair of sockets. A saber in
    /// the right hand hangs on the left hip, and a pistol in the right hand on
    /// the right hip.
    pub fn from_row(
        row: &fmt_swtor::gom::outfits::WeaponAppearanceEntry,
        off_hand: bool,
    ) -> Option<Self> {
        let own = row.bone_name.as_deref();
        let bone = if off_hand {
            row.offhand_bone_name.as_deref().or(own)
        } else {
            own
        }?
        .to_ascii_lowercase();
        let socket = match (bone.as_str(), off_hand) {
            ("none", _) => None,
            ("socket_saber", false) => Some("socket_saber_left".to_string()),
            ("socket_saber", true) => Some("socket_saber_right".to_string()),
            ("socket_pistol", false) => Some("socket_pistol_right".to_string()),
            ("socket_pistol", true) => Some("socket_pistol_left".to_string()),
            _ => Some(bone),
        };
        Some(Self {
            socket,
            offset: row.stowed_offset,
            rotation: row.stowed_rotation,
            scale: row.stowed_scale.map(|s| 1.0 + s),
            worn_fx: if off_hand {
                row.offhand_worn_fx.clone()
            } else {
                row.worn_fx.clone()
            },
        })
    }

    /// Whether the weapon is not drawn at all while it is stowed. Such a row
    /// has a scale of -100, and most have a twin named `_show` without it.
    pub fn hidden(&self) -> bool {
        self.scale.iter().any(|s| *s <= 0.0)
    }
}

/// Where an item's weapon is stowed ([`WeaponStow`]), if the appearance
/// table has a row for it.
pub fn weapon_stow_from_item(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item: u64,
    off_hand: bool,
) -> Option<WeaponStow> {
    let (_, fields) = catalog.fields_and_name_by_id(install, item).ok()?;
    let spec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields).weapon_appearance_spec?;
    let row = catalog.weapon_row(install, &spec)?;
    WeaponStow::from_row(&row, off_hand)
}

impl WeaponMeshes {
    /// Whether the equipment fills an off-hand weapon slot.
    pub fn dual_wielding(&self) -> bool {
        self.melee_offhand.is_some() || self.ranged_offhand.is_some()
    }
}

/// The field a lightsaber item keeps its crystal colour in.
const ITEM_COLOUR: u64 = 0x4000_03d3_13ce_5520;

/// The weapon meshes a spawner's record gives `body_type`, read from the
/// items its equipment entry names.
pub fn weapon_meshes_for_spawner(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    spawner: &Spawner,
    body_type: &str,
) -> WeaponMeshes {
    let Ok(records) = catalog.spawned_records(install, spawner) else {
        return WeaponMeshes::default();
    };
    let held = |record: &Fields| {
        let weapons = weapon_meshes_for_record(install, catalog, record, body_type);
        (weapons.melee.is_some() || weapons.ranged.is_some()).then_some(weapons)
    };
    // The weapons belong to the look that `appearance_for_spawner` chose. A
    // look without any takes those of another look.
    let seed = spawner.roll();
    records
        .iter()
        .find_map(|(_, record)| {
            let mut chosen = record.clone();
            choose_look(&mut chosen, seed);
            held(&chosen).or_else(|| held(record))
        })
        .unwrap_or_default()
}

/// The mesh path of the ranged weapon a spawner's record gives `body_type`.
pub fn weapon_mesh_for_spawner(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    spawner: &Spawner,
    body_type: &str,
) -> Option<String> {
    weapon_meshes_for_spawner(install, catalog, spawner, body_type).ranged
}

/// The weapon meshes `body_type` wears in `record`. The record keeps one
/// equipment entry per body type; an entry that names no matching body type
/// still counts when nothing else names one.
pub fn weapon_meshes_for_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &Fields,
    body_type: &str,
) -> WeaponMeshes {
    let Some(list) = record.fields.iter().find(|field| field.id == NPC_EQUIPMENT) else {
        return WeaponMeshes::default();
    };
    let Value::List(entries) = &list.value else {
        return WeaponMeshes::default();
    };
    let mut matched = None;
    let mut fallback = None;
    for entry in entries {
        let Value::Object(inner) = entry else {
            continue;
        };
        if item_ref(inner, EQUIP_MELEE).is_none() && item_ref(inner, EQUIP_RANGED).is_none() {
            continue;
        }
        let body = inner
            .iter()
            .find(|field| field.id == EQUIP_BODY)
            .and_then(|field| match &field.value {
                Value::Str(name) => Some(name.as_str()),
                _ => None,
            });
        if body.is_some_and(|name| name.eq_ignore_ascii_case(body_type)) {
            matched = Some(inner);
            break;
        }
        fallback.get_or_insert(inner);
    }
    let Some(inner) = matched.or(fallback) else {
        return WeaponMeshes::default();
    };
    let melee_item = item_ref(inner, EQUIP_MELEE);
    let melee = melee_item.and_then(|item| weapon_mesh_from_item(install, catalog, item));
    let is_main_saber = melee.as_deref().is_some_and(|path| path.contains("saber"));
    let (melee_fx_spec, melee_hue, melee_weapon_color) = melee_item
        .map(|item| weapon_fx_from_item(install, catalog, item, is_main_saber))
        .unwrap_or((None, None, None));
    let blade = is_main_saber
        .then(|| melee_item.and_then(|item| saber_blade_colour(install, catalog, item)))
        .flatten();
    let melee_off_item = item_ref(inner, EQUIP_MELEE_OFFHAND);
    // Some records put an item in the off hand that is not to be seen.
    let offhand_mesh = |item: Option<u64>| {
        let item = item.filter(|item| !weapon_is_unseen(install, catalog, *item))?;
        weapon_mesh_from_item(install, catalog, item)
    };
    let melee_offhand = offhand_mesh(melee_off_item);
    let is_off_saber = melee_offhand
        .as_deref()
        .is_some_and(|path| path.contains("saber"));
    let (melee_offhand_fx_spec, off_hue, off_wc) = melee_off_item
        .map(|item| weapon_fx_from_item(install, catalog, item, is_off_saber))
        .unwrap_or((None, None, None));
    let melee_offhand_hue = off_hue.or_else(|| is_off_saber.then(|| melee_hue.clone()).flatten());
    let melee_offhand_weapon_color =
        off_wc.or_else(|| is_off_saber.then(|| melee_weapon_color.clone()).flatten());
    let blade_offhand = is_off_saber
        .then(|| {
            melee_off_item
                .and_then(|item| saber_blade_colour(install, catalog, item))
                .or(blade)
        })
        .flatten();
    let ranged_item = item_ref(inner, EQUIP_RANGED);
    let ranged_off_item = item_ref(inner, EQUIP_RANGED_OFFHAND);
    let melee_sound_type =
        melee_item.and_then(|item| weapon_sound_type_from_item(install, catalog, item));
    let melee_offhand_sound_type =
        melee_off_item.and_then(|item| weapon_sound_type_from_item(install, catalog, item));
    let ranged_sound_type =
        ranged_item.and_then(|item| weapon_sound_type_from_item(install, catalog, item));
    let ranged_offhand_sound_type =
        ranged_off_item.and_then(|item| weapon_sound_type_from_item(install, catalog, item));
    let gun_fx = |item: Option<u64>| {
        item.map(|item| weapon_fx_from_item(install, catalog, item, false))
            .unwrap_or_default()
    };
    let (ranged_fx_spec, ranged_fx_hue, _) = gun_fx(ranged_item);
    let (ranged_offhand_fx_spec, ranged_offhand_fx_hue, _) = gun_fx(ranged_off_item);
    let ranged_hue = ranged_fx_hue
        .clone()
        .or_else(|| ranged_offhand_fx_hue.clone());
    let stow = |item: Option<u64>, off_hand: bool| {
        weapon_stow_from_item(install, catalog, item?, off_hand)
    };
    WeaponMeshes {
        melee_stow: stow(melee_item, false),
        melee_offhand_stow: stow(melee_off_item.or(melee_item), true),
        ranged_stow: stow(ranged_item, false),
        ranged_offhand_stow: stow(ranged_off_item.or(ranged_item), true),
        melee,
        melee_offhand,
        ranged: ranged_item.and_then(|item| weapon_mesh_from_item(install, catalog, item)),
        ranged_offhand: offhand_mesh(ranged_off_item),
        blade,
        blade_offhand,
        melee_fx_spec,
        melee_offhand_fx_spec,
        melee_hue,
        melee_offhand_hue,
        melee_weapon_color,
        melee_offhand_weapon_color,
        ranged_hue,
        ranged_fx_spec,
        ranged_offhand_fx_spec,
        ranged_fx_hue,
        ranged_offhand_fx_hue,
        melee_sound_type,
        melee_offhand_sound_type,
        ranged_sound_type,
        ranged_offhand_sound_type,
    }
}

/// Reads an `itm.*` record's `itmSoundType` string (falling back to its
/// `ipp.*` `vo_sound_type_override` if `itmSoundType` is absent).
pub fn weapon_sound_type_from_item(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item: u64,
) -> Option<String> {
    let (_, fields) = catalog.fields_and_name_by_id(install, item).ok()?;
    let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
    if let Some(st) = rec
        .sound_type
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .cloned()
    {
        return Some(st);
    }
    let ipp_id = rec.appearance_for_class(None)?;
    let (_, ipp_fields) = catalog.fields_and_name_by_id(install, ipp_id).ok()?;
    let ipp = fmt_swtor::gom::known::ItemAppearanceRecord::from_fields(&ipp_fields);
    ipp.vo_sound_type_override.filter(|s| !s.trim().is_empty())
}

/// The name of the weapon colour an item has itself: the colour written on the
/// item, else the one its colour number stands for. `None` for an item without
/// a colour of its own.
fn item_weapon_colour(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    fields: &Fields,
) -> Option<String> {
    let mut number = None;
    for field in &fields.fields {
        match (field.id, &field.value) {
            (fmt_swtor::gom::known::ITM_APP_COLOR_DEF_WEAPON_COLOR, Value::Str(s))
                if !s.is_empty() =>
            {
                return Some(s.clone());
            }
            (ITEM_COLOUR, Value::Int(v) | Value::Enum(v)) => number = Some(*v),
            _ => {}
        }
    }
    weapon_colour_name(install, catalog, number?)
}

/// The name in `fxhuecolors.tbl` of a colour number. The numbers count the rows
/// of `itmAppearanceColorsPrototype` from 1. Row 1 stands for no colour, and
/// the rows of dyes have no weapon colour.
fn weapon_colour_name(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    number: i64,
) -> Option<String> {
    use fmt_swtor::gom::outfits::AppColorsTable;
    static TABLE: std::sync::OnceLock<AppColorsTable> = std::sync::OnceLock::new();
    if TABLE.get().is_none()
        && let Ok(fields) = catalog.fields_by_name(install, "itmAppearanceColorsPrototype")
    {
        let table = AppColorsTable::from_fields(&fields);
        if !table.defs.is_empty() {
            let _ = TABLE.set(table);
        }
    }
    match TABLE.get() {
        Some(table) => table.by_bit(number)?.weapon_color.clone(),
        None => plain_colour_name(number).map(str::to_string),
    }
}

/// The blade colour a lightsaber item names, from its hue's name.
fn saber_blade_colour(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item: u64,
) -> Option<[f32; 3]> {
    let (_, fields) = catalog.fields_and_name_by_id(install, item).ok()?;
    let name = item_weapon_colour(install, catalog, &fields)?;
    saber_colour_from_name(&name).or_else(|| saber_colour_from_name(weapon_color_bucket(&name)))
}

/// Maps a GOM `itmAppColorDefWeaponColor` name (such as `"RED"`, `"BLUE"`,
/// `"CYAN"`, `"MAGENTA"`, `"WHITE"`, `"SILVER"`, `"MINT_GREEN"`) to an RGB
/// blade colour.
pub fn saber_colour_from_name(name: &str) -> Option<[f32; 3]> {
    let key = name.trim().to_ascii_uppercase();
    Some(match key.as_str() {
        "CYAN" | "BLUE_CYAN" | "TEAL" | "LTBLUE" => [0.25, 0.85, 1.0],
        "RED" | "BLOOD_RED" | "CRIMSON" => [1.0, 0.15, 0.12],
        "BLUE" | "DERELICT_PURPLE_BLUE" | "FARMHAND_BLUE" => [0.25, 0.45, 1.0],
        "ORANGE" | "BURNT_ORANGE" | "COPPER" => [1.0, 0.5, 0.12],
        "YELLOW" | "GOLD" | "AMBER" => [1.0, 0.85, 0.2],
        "GREEN" | "MINT_GREEN" | "VIRIDIAN" => [0.2, 0.9, 0.3],
        "PURPLE" | "VIOLET" | "AMETHYST" => [0.65, 0.3, 1.0],
        "MAGENTA" | "PINK" | "HOT_PINK" | "LTRED" => [1.0, 0.25, 0.75],
        "WHITE" | "SILVER" => [0.95, 0.97, 1.0],
        "BLACK" | "BLACK_CORE" => [0.15, 0.15, 0.18],
        _ => return None,
    })
}

/// The hue names of the first colour numbers, for an install whose colour
/// table cannot be read.
fn plain_colour_name(number: i64) -> Option<&'static str> {
    Some(match number {
        2 => "RED",
        3 => "BLUE",
        4 => "ORANGE",
        5 => "YELLOW",
        6 => "GREEN",
        7 => "PURPLE",
        8 => "WHITE",
        9 => "LTBLUE",
        10 => "LTRED",
        11 => "BLACK",
        _ => return None,
    })
}

/// Maps an item's `itmAppColorDefWeaponColor` or `fxHueColor` name to one of
/// SWTOR's seven `SpecifyTexturePerWeaponColor` / `SpecifyTrailTexturePerWeaponColor`
/// texture buckets (`red`, `orange`, `yellow`, `green`, `blue`, `purple`, `white`).
pub fn weapon_color_bucket(name: &str) -> &'static str {
    let key = name.trim().to_ascii_uppercase();
    if key.contains("RED") || key.contains("CRIMSON") || key.contains("SCARLET") {
        "red"
    } else if key.contains("ORANGE") || key.contains("COPPER") || key.contains("FIRE") {
        "orange"
    } else if key.contains("YELLOW") || key.contains("GOLD") || key.contains("AMBER") {
        "yellow"
    } else if key.contains("GREEN") || key.contains("MINT") || key.contains("VIRIDIAN") {
        "green"
    } else if key.contains("PURPLE")
        || key.contains("VIOLET")
        || key.contains("AMETHYST")
        || key.contains("MAGENTA")
        || key.contains("PINK")
    {
        "purple"
    } else if key.contains("BLUE")
        || key.contains("CYAN")
        || key.contains("TEAL")
        || key.contains("INDIGO")
    {
        "blue"
    } else {
        "white"
    }
}

/// Whether the install has the `.fxspec` file of this name.
pub fn fx_file_exists(install: &tor_vfs::Install, name: &str) -> bool {
    fmt_swtor::fxspec::normalize_fx_path(
        &format!("{}.fxspec", name.trim_end_matches(".fxspec")),
        "/resources/art/fx/fxspec",
    )
    .and_then(|path| install.read_hash_prefix(tor_vfs::hash::game_path_hash(&path), 4))
    .is_some_and(|read| read.is_ok())
}

/// Resolves a weapon item's `.fxspec`, `fxhuecolors.tbl` hue name, and
/// `WeaponColor` texture bucket.
///
/// The effect is the item's own, else its row's in the weapon appearance
/// table, else its `ipp.*` record's. An effect whose file the install does not
/// have is passed over, and a lightsaber with none left has the standard
/// blade. The colour is the item's own, else the row's, else the record's.
pub fn weapon_fx_from_item(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item: u64,
    is_saber: bool,
) -> (Option<String>, Option<String>, Option<String>) {
    let Ok((_, fields)) = catalog.fields_and_name_by_id(install, item) else {
        return (
            is_saber.then(|| "all_lightsaber_dynamic".to_string()),
            None,
            None,
        );
    };
    let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
    let ipp = rec
        .appearance_for_class(None)
        .and_then(|id| catalog.fields_and_name_by_id(install, id).ok())
        .map(|(_, f)| fmt_swtor::gom::known::ItemAppearanceRecord::from_fields(&f));

    let row = rec
        .weapon_appearance_spec
        .as_deref()
        .and_then(|spec| catalog.weapon_row(install, spec));

    let fx_spec = [
        rec.fx_spec,
        row.as_ref().and_then(|r| r.fx_spec.clone()),
        ipp.as_ref().and_then(|i| i.fx_spec.clone()),
    ]
    .into_iter()
    .flatten()
    .find(|name| fx_file_exists(install, name))
    .or_else(|| is_saber.then(|| "all_lightsaber_dynamic".to_string()));

    let hue_name = item_weapon_colour(install, catalog, &fields)
        .or_else(|| row.as_ref().and_then(|r| r.default_color.clone()))
        .or_else(|| ipp.and_then(|i| i.fx_default_color));

    let bucket = hue_name
        .as_deref()
        .map(|n| weapon_color_bucket(n).to_string());
    (fx_spec, hue_name, bucket)
}

/// The mesh path of the ranged weapon `body_type` wears in `record`.
pub fn weapon_mesh_for_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &Fields,
    body_type: &str,
) -> Option<String> {
    weapon_meshes_for_record(install, catalog, record, body_type).ranged
}

/// An item's id in an equipment entry.
fn item_ref(fields: &[Field], id: u64) -> Option<u64> {
    fields
        .iter()
        .find(|field| field.id == id)
        .and_then(|field| match &field.value {
            Value::Ref(id) | Value::Ref2(id) => Some(*id),
            _ => None,
        })
}

/// Resolves an `itm.*` record's `ipp.*` item appearance prototype (preferring
/// a class-specific `itmAppearanceSpecByPlayerClass` entry when `class_id` is
/// supplied) and returns its decoded [`fmt_swtor::gom::known::ItemAppearanceRecord`].
pub fn item_appearance_for_item(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item_id: u64,
    class_id: Option<u64>,
) -> Option<(String, fmt_swtor::gom::known::ItemAppearanceRecord)> {
    let (_, item_fields) = catalog.fields_and_name_by_id(install, item_id).ok()?;
    let item = fmt_swtor::gom::known::ItemRecord::from_fields(&item_fields);
    let ipp_id = item.appearance_for_class(class_id)?;
    let (ipp_name, ipp_fields) = catalog.fields_and_name_by_id(install, ipp_id).ok()?;
    Some((
        ipp_name,
        fmt_swtor::gom::known::ItemAppearanceRecord::from_fields(&ipp_fields),
    ))
}

/// The install's colour schemes (`colorscheme/index.xml`), read once per
/// version of the file.
fn cached_colour_schemes(
    install: &tor_vfs::Install,
) -> Option<std::sync::Arc<fmt_swtor::rules::ColorSchemeIndex>> {
    type Cached = (
        tor_vfs::ContentKey,
        Option<std::sync::Arc<fmt_swtor::rules::ColorSchemeIndex>>,
    );
    static CACHE: std::sync::Mutex<Option<Cached>> = std::sync::Mutex::new(None);
    const PATH: &str = "/resources/art/dynamic/colorscheme/index.xml";
    let key = install.content_key(tor_vfs::hash::game_path_hash(PATH))?;
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, index)) = cache.as_ref()
        && *at == key
    {
        return index.clone();
    }
    let index = install
        .read(PATH)
        .and_then(Result::ok)
        .map(|bytes| std::sync::Arc::new(fmt_swtor::rules::parse_color_scheme_index(&bytes)));
    *cache = Some((key, index.clone()));
    index
}

/// The gear slot an `ipp.*` item appearance puts on, in the colours the item
/// is made in: the two hues its colour scheme gives that slot, else the hues
/// the record names itself.
pub fn item_appearance_slot(
    install: &tor_vfs::Install,
    fields: &fmt_swtor::gom::fields::Fields,
) -> Option<fmt_swtor::appearance::Slot> {
    let mut slot = appearance::slot_record(fields)?;
    let scheme = fmt_swtor::gom::known::ItemAppearanceRecord::from_fields(fields)
        .color_scheme
        .and_then(|id| u32::try_from(id).ok())
        .filter(|id| *id != 0);
    if let Some(id) = scheme
        && let Some(schemes) = cached_colour_schemes(install)
        && let Some(of_slot) = schemes.get(id).and_then(|s| s.slot(&slot.slot))
        && (of_slot.primary.is_some() || of_slot.secondary.is_some())
    {
        slot.hues = vec![
            of_slot.primary.unwrap_or(HUE_KEEP),
            of_slot.secondary.unwrap_or(HUE_KEEP),
        ];
    }
    Some(slot)
}

/// The mesh path a weapon appearance name (`cbtWeaponAppearanceSpec`) gives,
/// if the install has it.
pub fn weapon_mesh_of_spec(install: &tor_vfs::Install, spec: &str) -> Option<String> {
    // A weapon from an addon names its mesh itself.
    if let Some(item) = install.new_item(spec) {
        let mesh = format!("/resources{}", item.weapon.as_deref()?);
        return install.has_file(&mesh).then_some(mesh);
    }
    mesh_stems(spec)
        .into_iter()
        .map(|stem| format!("/resources/art/dynamic/weapon/model/{stem}.gr2"))
        .find(|path| install.has_file(path))
}

/// Whether an item's row in the weapon appearance table says that it has no
/// model, as the row of `itm.npc.invisible.saber_blue` does.
fn weapon_is_unseen(install: &tor_vfs::Install, catalog: &PrototypeCatalog, item: u64) -> bool {
    let row = || {
        let (_, fields) = catalog.fields_and_name_by_id(install, item).ok()?;
        let spec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields).weapon_appearance_spec?;
        catalog.weapon_row(install, &spec)
    };
    row().is_some_and(|row| names_no_model(&row))
}

fn names_no_model(row: &fmt_swtor::gom::outfits::WeaponAppearanceEntry) -> bool {
    row.model
        .as_deref()
        .is_some_and(|model| model.trim().eq_ignore_ascii_case("none"))
}

/// The install path of the model a row of the weapon appearance table names.
fn row_model_path(row: &fmt_swtor::gom::outfits::WeaponAppearanceEntry) -> Option<String> {
    let model = row.model.as_deref()?.trim().replace('\\', "/");
    let model = model.trim_start_matches('/').to_ascii_lowercase();
    let model = model.strip_prefix("resources/").unwrap_or(&model);
    model
        .ends_with(".gr2")
        .then(|| format!("/resources/{model}"))
}

/// The mesh path an item names, if the install has it. The model in the
/// item's row of the weapon appearance table (`cbtWeaponAppearanceSpec`) comes
/// first, then the model that has the row's own name. Only when neither is in
/// the install are the item's remaining string fields tried.
pub fn weapon_mesh_from_item(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    item: u64,
) -> Option<String> {
    let (_, fields) = catalog.fields_and_name_by_id(install, item).ok()?;
    let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
    if let Some(spec) = rec.weapon_appearance_spec
        && let Some(path) = catalog
            .weapon_row(install, &spec)
            .and_then(|row| row_model_path(&row))
            .filter(|path| install.has_file(path))
            .or_else(|| weapon_mesh_of_spec(install, &spec))
    {
        return Some(path);
    }
    let mut strings = Vec::new();
    for field in &fields.fields {
        collect_strings(&field.value, &mut strings);
    }
    for name in strings {
        for stem in mesh_stems(&name) {
            let path = format!("/resources/art/dynamic/weapon/model/{stem}.gr2");
            if install.has_file(&path) {
                return Some(path);
            }
        }
    }
    None
}

/// Every string a value holds, at any depth.
fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Str(text) => out.push(text.clone()),
        Value::List(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Map(items) => items.iter().for_each(|(key, value)| {
            collect_strings(key, out);
            collect_strings(value, out);
        }),
        Value::Object(fields) => fields
            .iter()
            .for_each(|field| collect_strings(&field.value, out)),
        _ => {}
    }
}

/// The mesh file stems an item's name could mean. A model name may carry the
/// `mtx_weapon_` prefix the material names use, dots instead of underscores,
/// and a version written without its underscore (`a01v02`). The stem is the
/// name the model file has.
fn mesh_stems(name: &str) -> Vec<String> {
    let lower = name.to_ascii_lowercase();
    if lower.contains('/') || lower.contains(' ') {
        return Vec::new();
    }
    let mut bases = vec![lower.clone()];
    if let Some(rest) = lower.strip_prefix("mtx_weapon_") {
        bases.push(rest.to_string());
    }
    if let Some(rest) = lower.strip_prefix("mtx_") {
        bases.push(rest.to_string());
    }
    let mut stems = Vec::new();
    for base in bases {
        let dotted = base.replace('.', "_");
        for stem in [base, dotted] {
            for stem in [Some(stem.clone()), version_underscore(&stem)]
                .into_iter()
                .flatten()
            {
                if !stems.contains(&stem) {
                    stems.push(stem);
                }
            }
        }
    }
    stems
}

/// `rifle_mtx22_a01v02` -> `rifle_mtx22_a01_v02`, when the version has no
/// underscore of its own.
fn version_underscore(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    for at in (1..bytes.len().saturating_sub(2)).rev() {
        if bytes[at] == b'v' && bytes[at - 1].is_ascii_digit() && bytes[at + 1].is_ascii_digit() {
            return Some(format!("{}_v{}", &stem[..at], &stem[at + 1..]));
        }
    }
    None
}

/// The heads an area's creature spawners resolve to, each spawner name
/// tried once, and the ones that do not resolve named with the reason. The
/// viewer's log and `tor coverage` report the same list, so what a run
/// cannot wear is named in both.
pub struct Heads {
    /// Creature spawners placed, including the ones that resolve to no head.
    pub placed: usize,
    /// Each resolved spawner's name and head.
    pub resolved: Vec<(String, Head)>,
    /// Spawners that resolved to nothing, and why.
    pub unresolved: BTreeSet<String>,
}

/// Resolve every creature spawner's head, once per distinct spawner name.
/// A head index the install does not have is the caller's to report: pass
/// `None` and nothing resolves rather than guessing at a mesh.
pub fn creature_heads(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    index: Option<&Index>,
    spawners: &[Spawner],
) -> Heads {
    let creatures: Vec<&Spawner> = spawners
        .iter()
        .filter(|spawner| spawner.kind == SpawnerKind::Creature)
        .collect();
    let mut heads = Heads {
        placed: creatures.len(),
        resolved: vec![],
        unresolved: BTreeSet::new(),
    };
    let Some(index) = index else {
        return heads;
    };
    let mut tried: BTreeSet<&str> = BTreeSet::new();
    for spawner in creatures {
        if !tried.insert(spawner.name.as_str()) {
            continue;
        }
        let head = appearance_for_spawner(install, catalog, spawner)
            .and_then(|appearance| head_from(&appearance, index));
        match head {
            Ok(head) => heads.resolved.push((spawner.name.clone(), head)),
            Err(e) => {
                heads.unresolved.insert(format!("{}: {e}", spawner.name));
            }
        }
    }
    heads
}

/// The first few of `items`, and how many are left out, for a log or report
/// line that names what could not be resolved instead of dropping it.
pub fn listed(items: &BTreeSet<String>) -> String {
    const SHOWN: usize = 5;
    let shown: Vec<&str> = items.iter().take(SHOWN).map(String::as_str).collect();
    let more = items.len().saturating_sub(shown.len());
    if more == 0 {
        shown.join(", ")
    } else {
        format!("{} ({more} more)", shown.join(", "))
    }
}

/// Process-wide thread-safe cache of parsed `art/dynamic/<slot>/index.xml`,
/// colour tables, dye palettes, and face layer maps keyed by each file's
/// `tor_vfs::ContentKey` (hash + CRC + size), so mods, overrides, and synthetic
/// test installs automatically invalidate without `PathBuf` allocations.
#[derive(Default)]
struct AppearanceXmlCache {
    slots: HashMap<tor_vfs::ContentKey, Option<std::sync::Arc<Index>>>,
    /// The same with the models of addons' new items, for the set of items
    /// they were made from.
    with_new_items: HashMap<tor_vfs::ContentKey, WithNewItems>,
    colours: HashMap<tor_vfs::ContentKey, Option<std::sync::Arc<Colours>>>,
    dye_palettes: HashMap<tor_vfs::ContentKey, Option<fmt_swtor::mat::SurfacePalette>>,
    gom_palettes: HashMap<String, Option<fmt_swtor::mat::SurfacePalette>>,
    face_xml: HashMap<tor_vfs::ContentKey, Option<std::sync::Arc<String>>>,
    hide_rules: HashMap<tor_vfs::ContentKey, Option<std::sync::Arc<fmt_swtor::rules::TestRules>>>,
}

type WithNewItems = (
    std::sync::Arc<tor_vfs::items::NewItems>,
    std::sync::Arc<Index>,
);

fn xml_cache() -> &'static std::sync::RwLock<AppearanceXmlCache> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<AppearanceXmlCache>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(AppearanceXmlCache::default()))
}

/// The index of the models for `slot`: the game's, and those of new items.
fn cached_slot_index(install: &tor_vfs::Install, slot: &str) -> Option<std::sync::Arc<Index>> {
    let path = appearance::index_path(slot);
    let key = install.content_key(tor_vfs::hash::game_path_hash(&path))?;
    let games = game_slot_index(install, slot, &path, key)?;
    let Some(items) = install.new_items() else {
        return Some(games);
    };
    if let Ok(guard) = xml_cache().read()
        && let Some((made_from, index)) = guard.with_new_items.get(&key)
        && std::sync::Arc::ptr_eq(made_from, &items)
    {
        return Some(index.clone());
    }
    let mut index = (*games).clone();
    let folder = appearance::index_folder(slot);
    let index = if crate::new_items::add_models(&mut index, folder, &items) {
        std::sync::Arc::new(index)
    } else {
        games
    };
    if let Ok(mut guard) = xml_cache().write() {
        guard.with_new_items.insert(key, (items, index.clone()));
    }
    Some(index)
}

fn game_slot_index(
    install: &tor_vfs::Install,
    slot: &str,
    path: &str,
    key: tor_vfs::ContentKey,
) -> Option<std::sync::Arc<Index>> {
    if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.slots.get(&key)
    {
        return cached.clone();
    }
    let folder_name = appearance::index_folder(slot);
    let parsed = install.read(path).and_then(Result::ok).and_then(|xml| {
        let folder = format!("resources/art/dynamic/{folder_name}");
        Index::read(&folder, &String::from_utf8_lossy(&xml))
            .ok()
            .map(std::sync::Arc::new)
    });
    if let Ok(mut guard) = xml_cache().write() {
        guard.slots.insert(key, parsed.clone());
    }
    parsed
}

/// The rules for which worn pieces hide others: a closed helmet hides the
/// hair, a raised hood the hair, and so on. `None` when the install has none.
fn cached_hide_rules(
    install: &tor_vfs::Install,
) -> Option<std::sync::Arc<fmt_swtor::rules::TestRules>> {
    const PATH: &str = "resources/art/dynamic/testrules.rul";
    let key = install.content_key(tor_vfs::hash::game_path_hash(PATH))?;
    if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.hide_rules.get(&key)
    {
        return cached.clone();
    }
    let parsed = install
        .read(PATH)
        .and_then(Result::ok)
        .and_then(|xml| fmt_swtor::rules::TestRules::parse(&xml).ok())
        .map(std::sync::Arc::new);
    if let Ok(mut guard) = xml_cache().write() {
        guard.hide_rules.insert(key, parsed.clone());
    }
    parsed
}

/// Applies `testrules.rul` slot-hides-slot and attachment-hiding rules to
/// `outfit` using the worn `.gr2` filenames.
pub fn apply_slot_hide_rules(install: &tor_vfs::Install, outfit: &mut Outfit) {
    if let Some(rules) = cached_hide_rules(install) {
        rules.hide_pieces(outfit);
    }
}

fn cached_colour_table(install: &tor_vfs::Install, slot: &str) -> Option<std::sync::Arc<Colours>> {
    let folder = format!("resources/art/dynamic/{slot}");
    let path = format!("{folder}/index.xml");
    let key = install.content_key(tor_vfs::hash::game_path_hash(&path))?;
    if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.colours.get(&key)
    {
        return cached.clone();
    }
    let parsed = install.read(&path).and_then(Result::ok).and_then(|xml| {
        Colours::read(&folder, &String::from_utf8_lossy(&xml))
            .ok()
            .map(std::sync::Arc::new)
    });
    if let Ok(mut guard) = xml_cache().write() {
        guard.colours.insert(key, parsed.clone());
    }
    parsed
}

/// The head index the install keeps: model ids to head meshes and their
/// materials. Cached once per install rather than re-parsed per NPC.
pub fn head_index(install: &tor_vfs::Install) -> Result<Index, String> {
    cached_slot_index(install, "head")
        .map(|arc| (*arc).clone())
        .ok_or_else(|| "resources/art/dynamic/head/index.xml is not in the install".into())
}

/// The head an appearance's head slot names, read through the head index.
pub fn head_of(install: &tor_vfs::Install, appearance: &Appearance) -> Result<Head, String> {
    let index = cached_slot_index(install, "head")
        .ok_or_else(|| "resources/art/dynamic/head/index.xml is not in the install".to_string())?;
    if let Ok(head) = appearance::head_from(appearance, &index) {
        return Ok(head);
    }
    if let Some(face_index) = cached_slot_index(install, "face")
        && let Ok(head) = appearance::head_from(appearance, &face_index)
    {
        return Ok(head);
    }
    appearance::head_from(appearance, &index)
}

/// One slot's index from the install (`resources/art/dynamic/<slot>/
/// index.xml`), when the install has one. A colour slot has none: it shifts
/// a texture rather than naming a mesh.
pub fn slot_index(install: &tor_vfs::Install, slot: &str) -> Option<Index> {
    cached_slot_index(install, slot).map(|arc| (*arc).clone())
}

/// A whole look assembled from every slot's own index, each index cached once
/// per install. Slots with no index and models an index cannot name
/// are reported in the outfit, never guessed at.
pub fn outfit_for_appearance(install: &tor_vfs::Install, appearance: &Appearance) -> Outfit {
    let mut indexes = Vec::new();
    let mut seen = BTreeSet::new();
    for slot in &appearance.slots {
        if !seen.insert(appearance::index_folder(&slot.slot)) {
            continue;
        }
        if let Some(index) = cached_slot_index(install, &slot.slot) {
            indexes.push((*index).clone());
        }
    }
    // Alien heads sourced from `face/index.xml` (such as the Pyke Syndicate
    // helmet) carry `slot == "head"` and need the `face` index loaded too.
    if let Some(head_slot) = appearance.slot("head")
        && !seen.contains("face")
        && !indexes
            .iter()
            .any(|index| index.slot() == "head" && index.entry(head_slot.model).is_some())
        && let Some(face_index) = cached_slot_index(install, "face")
    {
        indexes.push((*face_index).clone());
    }
    let mut outfit = appearance::outfit_from(appearance, &indexes);
    own_body_materials(install, &mut outfit);
    // Last, so a hidden head has already lent the body its skin.
    apply_slot_hide_rules(install, &mut outfit);
    outfit
}

/// A model made for one body type names it in its file
/// (`head_nautolan_bfa_non_a01.gr2`). Worn on another body, its `[bt]`
/// materials are filled with the wearer's body and can name files the game
/// never made (`head_nautolan_bfs_…`); those take the model's own body's
/// instead. A material the wearer's body has is kept.
fn own_body_materials(install: &tor_vfs::Install, outfit: &mut Outfit) {
    const CODES: [&str; 8] = ["bfs", "bfn", "bfa", "bfb", "bms", "bmn", "bma", "bmf"];
    let wearer = outfit.body_type.to_ascii_lowercase();
    if !CODES.contains(&wearer.as_str()) {
        return;
    }
    let swap = |path: &str, made_for: &str| -> Option<String> {
        if install.has_file(path) {
            return None;
        }
        let lower = path.to_ascii_lowercase();
        let (folder, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
        let words: Vec<&str> = file.split(['_', '.']).collect();
        if !words.contains(&wearer.as_str()) {
            return None;
        }
        let mut swapped = String::new();
        let mut rest = file;
        // Each `_bfs_` or `_bfs.` word, not a longer word that holds it.
        while let Some(at) = rest.find(wearer.as_str()) {
            let before = rest[..at].chars().last();
            let after = rest[at + wearer.len()..].chars().next();
            let word =
                before.is_none_or(|c| c == '_') && after.is_some_and(|c| c == '_' || c == '.');
            swapped.push_str(&rest[..at]);
            swapped.push_str(if word { made_for } else { &wearer });
            rest = &rest[at + wearer.len()..];
        }
        swapped.push_str(rest);
        let full = if folder.is_empty() {
            swapped
        } else {
            format!("{folder}/{swapped}")
        };
        install.has_file(&full).then_some(full)
    };
    for part in &mut outfit.parts {
        let file = part
            .mesh
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let stem = file.split('.').next().unwrap_or("");
        let Some(made_for) = stem
            .split('_')
            .find_map(|w| CODES.iter().copied().find(|c| *c == w))
        else {
            continue;
        };
        if made_for == wearer {
            continue;
        }
        if let Some(material) = part.material.as_deref()
            && let Some(own) = swap(material, made_for)
        {
            part.material = Some(own);
        }
        for (_, path) in &mut part.overrides {
            if let Some(own) = swap(path, made_for) {
                *path = own;
            }
        }
    }
}

/// A record's whole look, by name: `npc.…` or `npp.…`.
pub fn outfit_for_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    name: &str,
) -> Result<Outfit, String> {
    Ok(outfit_for_appearance(
        install,
        &appearance_for_record(install, catalog, name)?,
    ))
}

/// A colour slot's table from the install (`resources/art/dynamic/<slot>/
/// index.xml`): every colour the slot can name, with the colour each paints.
/// A colour slot carries no mesh, which is why its index is not one.
pub fn colour_table(install: &tor_vfs::Install, slot: &str) -> Option<Colours> {
    cached_colour_table(install, slot).map(|arc| (*arc).clone())
}

/// The skin colour an appearance's `skincolor` slot names, as sRGB bytes. A
/// head's colour map is painted in one neutral tone and the game paints the
/// character's own skin over it, so this is the colour a face is drawn in.
pub fn skin_colour(install: &tor_vfs::Install, appearance: &Appearance) -> Option<[u8; 3]> {
    let id = appearance.slot("skincolor")?.model;
    cached_colour_table(install, "skincolor")?.get(id)
}

/// The authored HSbc palette record for an appearance's `skincolor` slot, when
/// the install (or a mod) ships the `<Palette>` XML file named by
/// `skincolor/index.xml`.
pub fn skin_palette(
    install: &tor_vfs::Install,
    appearance: &Appearance,
) -> Option<fmt_swtor::mat::SurfacePalette> {
    let id = appearance.slot("skincolor")?.model;
    let table = cached_colour_table(install, "skincolor")?;
    dye_palette(install, &table, id)
}

/// The authored HSbc palette record for an appearance's `skincolor` slot,
/// checking loose `<Palette>` XML overrides first and then the install's
/// compiled `dynamic.skincolor.<art_name>` GOM prototype in `catalog`.
pub fn skin_palette_with_catalog(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    appearance: &Appearance,
) -> Option<fmt_swtor::mat::SurfacePalette> {
    let id = appearance.slot("skincolor")?.model;
    let table = cached_colour_table(install, "skincolor")?;
    dye_palette_with_catalog(install, catalog, &table, "skincolor", id)
}

/// A hue id that leaves its half of the garment in the material's own
/// colours. The game has no such id: it is OpenHero's own, for a garment
/// dyed in one half only.
pub const HUE_KEEP: u32 = u32::MAX;

/// The top byte that marks a hue id as a colour the player mixed, with the
/// colour's sRGB bytes below it. The game's hue ids are far smaller.
const HUE_CUSTOM: u32 = 0x8000_0000;

/// The hue id of a colour the player mixed.
pub fn custom_hue([r, g, b]: [u8; 3]) -> u32 {
    HUE_CUSTOM | u32::from_be_bytes([0, r, g, b])
}

/// The colour a hue id carries itself, when the player mixed it.
pub fn custom_hue_colour(id: u32) -> Option<[u8; 3]> {
    let [top, r, g, b] = id.to_be_bytes();
    (top == 0x80).then_some([r, g, b])
}

/// The dye a slot's two hue ids name: the primary's colour and then the
/// secondary's, or the primary again when the slot names only one. A
/// [`HUE_KEEP`] half stays undyed. `None` when neither hue gives a colour.
pub fn dye_of(table: &Colours, hues: &[u32]) -> Option<Dye> {
    let colour = |id: u32| custom_hue_colour(id).or_else(|| table.get(id));
    let first = *hues.first()?;
    let second = hues.get(1).copied();
    if first == HUE_KEEP {
        let secondary = colour(second?)?;
        return Some(Dye(secondary, secondary, [Paint::Keep, Paint::Colour]));
    }
    let primary = colour(first)?;
    if second == Some(HUE_KEEP) {
        return Some(Dye(primary, primary, [Paint::Colour, Paint::Keep]));
    }
    let secondary = second.and_then(colour).unwrap_or(primary);
    Some(Dye::colours(primary, secondary))
}

/// The numbers of the colour `id` names in `table`, read from the file the
/// table names for it. `None` when the table names no file for it or the
/// install does not have the file.
pub fn dye_palette(
    install: &tor_vfs::Install,
    table: &Colours,
    id: u32,
) -> Option<fmt_swtor::mat::SurfacePalette> {
    let path = table.file(id)?;
    let key = install.content_key(tor_vfs::hash::game_path_hash(path))?;
    if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.dye_palettes.get(&key)
    {
        return *cached;
    }
    let parsed = install.read(path).and_then(Result::ok).and_then(|bytes| {
        fmt_swtor::appearance::read_dye_palette(&String::from_utf8_lossy(&bytes))
    });
    if let Ok(mut guard) = xml_cache().write() {
        guard.dye_palettes.insert(key, parsed);
    }
    parsed
}

/// The authored [`fmt_swtor::mat::SurfacePalette`] for `id` in `table`:
/// checks loose `<Palette>` XML files first (for mod overrides and
/// `garmenthue` XMLs), then decodes the compiled `dynamic.<slot>.<stem>`
/// prototype from `catalog`.
pub fn dye_palette_with_catalog(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    table: &Colours,
    slot: &str,
    id: u32,
) -> Option<fmt_swtor::mat::SurfacePalette> {
    if let Some(xml) = dye_palette(install, table, id) {
        return Some(xml);
    }
    let stem = table.art_name(id).map(str::to_string).or_else(|| {
        let file = table.file(id)?;
        let name = file.rsplit(['/', '\\']).next()?;
        Some(
            name.strip_suffix(".xml")
                .unwrap_or(name)
                .to_ascii_lowercase(),
        )
    })?;
    let fqn = format!("dynamic.{}.{stem}", slot.to_ascii_lowercase());
    if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.gom_palettes.get(&fqn)
    {
        return *cached;
    }
    let parsed = catalog
        .fields_by_name(install, &fqn)
        .ok()
        .and_then(|fields| fmt_swtor::gom::known::surface_palette_from_fields(&fields));
    if let Ok(mut guard) = xml_cache().write() {
        guard.gom_palettes.insert(fqn, parsed);
    }
    parsed
}

/// The dyes an appearance's garment slots name, by our slot name (`chest`,
/// `leg`, …). Each hue is an entry in the install's `garmenthue` table, and
/// a garment with both is painted in its primary and secondary colours.
pub fn garment_dyes(install: &tor_vfs::Install, appearance: &Appearance) -> HashMap<String, Dye> {
    garment_dyes_inner(install, None, appearance)
}

/// [`garment_dyes`] with GOM prototype fallback for hues without loose XMLs.
pub fn garment_dyes_with_catalog(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    appearance: &Appearance,
) -> HashMap<String, Dye> {
    garment_dyes_inner(install, Some(catalog), appearance)
}

fn garment_dyes_inner(
    install: &tor_vfs::Install,
    catalog: Option<&PrototypeCatalog>,
    appearance: &Appearance,
) -> HashMap<String, Dye> {
    let mut dyes = HashMap::new();
    let Some(table) = cached_colour_table(install, "garmenthue") else {
        return dyes;
    };
    let read_pal = |id: u32| match catalog {
        Some(cat) => dye_palette_with_catalog(install, cat, &table, "garmenthue", id),
        None => dye_palette(install, &table, id),
    };
    for slot in &appearance.slots {
        if let Some(mut dye) = dye_of(&table, &slot.hues) {
            // The game paints a garment with each hue's own numbers. A
            // garment with one hue wears it as both.
            // A colour the player mixed has none, and is worked out.
            let own = slot
                .hues
                .iter()
                .any(|id| *id == HUE_KEEP || custom_hue_colour(*id).is_some());
            let numbers = |id: u32| {
                custom_hue_colour(id)
                    .is_none()
                    .then(|| read_pal(id))
                    .flatten()
            };
            let primary = slot.hues.first().and_then(|id| numbers(*id));
            let secondary = match slot.hues.get(1) {
                Some(id) => numbers(*id),
                None => primary,
            };
            if own {
                for (paint, palette) in dye.2.iter_mut().zip([primary, secondary]) {
                    if *paint != Paint::Keep {
                        *paint = Paint::of(palette);
                    }
                }
            } else if let (Some(primary), Some(secondary)) = (primary, secondary) {
                dye.2 = [Paint::Authored(primary), Paint::Authored(secondary)];
            }
            dyes.insert(slot.slot.clone(), dye);
        }
    }
    dyes
}

/// The colour a character's own colour slot names (`haircolor`, `eyecolor`),
/// as a dye with that colour as both of its hues. When the install (or a mod)
/// ships an authored `<Palette>` XML for that entry, its HSbc and specular
/// numbers are attached directly.
pub fn colour_dye(install: &tor_vfs::Install, appearance: &Appearance, slot: &str) -> Option<Dye> {
    colour_dye_inner(install, None, appearance, slot)
}

/// [`colour_dye`] with compiled GOM prototype palette lookup from `catalog`.
pub fn colour_dye_with_catalog(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    appearance: &Appearance,
    slot: &str,
) -> Option<Dye> {
    colour_dye_inner(install, Some(catalog), appearance, slot)
}

fn colour_dye_inner(
    install: &tor_vfs::Install,
    catalog: Option<&PrototypeCatalog>,
    appearance: &Appearance,
    slot: &str,
) -> Option<Dye> {
    let id = appearance.slot(slot)?.model;
    let table = cached_colour_table(install, slot)?;
    let authored = match catalog {
        Some(cat) => dye_palette_with_catalog(install, cat, &table, slot, id),
        None => dye_palette(install, &table, id),
    };
    let colour = table.get(id).unwrap_or([128, 128, 128]);
    if table.get(id).is_none() && authored.is_none() {
        return None;
    }
    Some(Dye::with_palettes(
        colour,
        colour,
        authored.map(|pal| [pal, pal]),
    ))
}

/// The dyes a whole look wears: its garments' (see [`garment_dyes`]), the
/// `hair` slot in the record's hair colour, and under the key `eyes` the
/// colour the head's eyeball material is painted in.
pub fn look_dyes(install: &tor_vfs::Install, appearance: &Appearance) -> HashMap<String, Dye> {
    look_dyes_inner(install, None, appearance)
}

/// [`look_dyes`] with compiled GOM prototype palette lookup from `catalog` for
/// hair, eyes, and garments.
pub fn look_dyes_with_catalog(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    appearance: &Appearance,
) -> HashMap<String, Dye> {
    look_dyes_inner(install, Some(catalog), appearance)
}

fn look_dyes_inner(
    install: &tor_vfs::Install,
    catalog: Option<&PrototypeCatalog>,
    appearance: &Appearance,
) -> HashMap<String, Dye> {
    let mut dyes = garment_dyes_inner(install, catalog, appearance);
    if let Some(dye) = colour_dye_inner(install, catalog, appearance, "haircolor") {
        dyes.insert("hair".to_string(), dye);
    }
    if let Some(dye) = colour_dye_inner(install, catalog, appearance, "eyecolor") {
        // Palette 1 is the iris and palette 2 is the sclera. Passing the iris
        // colour for both painted the whites of the eyes the iris colour.
        let authored = dye
            .palettes()
            .map(|[iris, _]| [iris, fmt_swtor::mat::SurfacePalette::default()]);
        dyes.insert(
            "eyes".to_string(),
            Dye::with_palettes(dye.0, [235, 232, 228], authored),
        );
    }
    dyes
}

/// The texture files a face's paint layers come from: the `complexion`
/// slot's map (eyebrows, blush, lip and lid shading, multiplied into the
/// skin), the `cosmetics` slot's map (lipstick, eyeshadow, and blush,
/// alpha-blended in gamma space), the `facepaint` slot's map (makeup or
/// tattoos, alpha-blended over the skin in gamma space), and the `age` slot's
/// map (a scar or the lines of age, which shades the skin with `FlushTone` and
/// bends its normals). Each is an install path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FaceLayers {
    pub complexion: Option<String>,
    pub cosmetics: Option<String>,
    pub facepaint: Option<String>,
    pub scar: Option<String>,
}

impl FaceLayers {
    pub fn is_empty(&self) -> bool {
        self.complexion.is_none()
            && self.cosmetics.is_none()
            && self.facepaint.is_none()
            && self.scar.is_none()
    }
}

/// The texture a face slot (`complexion`, `facepaint`, `age`) names. Those
/// slots carry no mesh. Their `index.xml` lists each id with one
/// `<BaseFile>`, the texture the game paints onto the head.
pub fn face_layer(
    install: &tor_vfs::Install,
    appearance: &Appearance,
    slot: &str,
) -> Option<String> {
    let id = appearance.slot(slot)?.model;
    let path = format!("resources/art/dynamic/{slot}/index.xml");
    let key = install.content_key(tor_vfs::hash::game_path_hash(&path))?;
    let xml = if let Ok(guard) = xml_cache().read()
        && let Some(cached) = guard.face_xml.get(&key)
    {
        cached.clone()
    } else {
        let loaded = install
            .read(&path)
            .and_then(Result::ok)
            .map(|b| std::sync::Arc::new(String::from_utf8_lossy(&b).into_owned()));
        if let Ok(mut guard) = xml_cache().write() {
            guard.face_xml.insert(key, loaded.clone());
        }
        loaded
    }?;
    base_file_of(&xml, id)
}

/// The `<BaseFile>` of the asset with `<ID>id</ID>` in an `index.xml`, as an
/// install path (the file names it from `/art/...`).
fn base_file_of(xml: &str, id: u32) -> Option<String> {
    let at = xml.find(&format!("<ID>{id}</ID>"))?;
    let rest = &xml[at..];
    let end_of_asset = rest.find("</Asset>").unwrap_or(rest.len());
    let asset = &rest[..end_of_asset];
    let start = asset.find("<BaseFile>")? + "<BaseFile>".len();
    let stop = asset[start..].find("</BaseFile>")? + start;
    let file = asset[start..stop].trim().replace('\\', "/");
    if file.is_empty() {
        return None;
    }
    let file = file.trim_start_matches('/');
    Some(if file.starts_with("resources/") {
        file.to_string()
    } else {
        format!("resources/{file}")
    })
}

/// The paint layers an appearance's face wears.
pub fn face_layers(install: &tor_vfs::Install, appearance: &Appearance) -> FaceLayers {
    FaceLayers {
        complexion: face_layer(install, appearance, "complexion"),
        cosmetics: face_layer(install, appearance, "cosmetics"),
        facepaint: face_layer(install, appearance, "facepaint"),
        scar: face_layer(install, appearance, "age"),
    }
}

/// The material one of a model's groups draws with: the override that names
/// it, else the short `-1` override for the model's second group, else the
/// part's own material. Every `.gr2` names its groups `default` and
/// `defaultMirror`, and `-1` is the second of those: a head keeps its
/// eyeballs there, and a creature its second skin. Both windows read the
/// same rule, so a look is drawn with the same materials in each.
pub fn chosen_material<'a>(
    group: Option<u32>,
    overrides: &'a [(i32, String)],
    default: Option<&'a str>,
) -> Option<&'a str> {
    group
        .and_then(|at| overrides.iter().find(|(index, _)| *index == at as i32))
        .or_else(|| {
            group
                .filter(|at| *at == 1)
                .and_then(|_| overrides.iter().find(|(index, _)| *index < 0))
        })
        .map(|(_, path)| path.as_str())
        .or(default)
}

/// An `npc.` record's appearance: the `npp.` spec it names, read. When the
/// record names a companion's gear-less base (`…naked` or `…_naked`), the
/// same character's default dressed look is the sibling `npp.` without that
/// suffix. The game dresses that base with the companion's equipped gear,
/// which a record on its own does not carry, so the sibling is the closest
/// look the viewer can draw without an inventory. A sibling of another body
/// type, or one that does not read, leaves the base in place.
fn apply_npp_looks(install: &tor_vfs::Install, name: &str, base: Appearance) -> Appearance {
    let layers = install.overlays();
    let matching: Vec<&tor_vfs::overlay::Layer> = layers
        .iter()
        .filter(|l| l.record.eq_ignore_ascii_case(name) && !l.looks.is_empty())
        .collect();
    if matching.is_empty() {
        return base;
    }
    struct NoFields;
    impl tor_vfs::overlay::Record for NoFields {
        fn get(&self, _: &tor_vfs::overlay::FieldPath) -> Option<tor_vfs::overlay::Value> {
            None
        }
        fn set(
            &mut self,
            _: &tor_vfs::overlay::FieldPath,
            _: &tor_vfs::overlay::Value,
        ) -> Result<(), String> {
            Ok(())
        }
        fn add(
            &mut self,
            _: &tor_vfs::overlay::FieldPath,
            _: &tor_vfs::overlay::Value,
        ) -> Result<(), String> {
            Ok(())
        }
        fn remove(
            &mut self,
            _: &tor_vfs::overlay::FieldPath,
            _: &tor_vfs::overlay::Value,
        ) -> Result<(), String> {
            Ok(())
        }
    }
    let (plan, _) = tor_vfs::overlay::Plan::build(name, &matching, &NoFields);
    let packages = install.looks();
    let (applied, _) = crate::looks::apply(&base, &plan, &packages);
    applied
}

fn appearance_of(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &Fields,
    seed: Option<u64>,
) -> Result<Appearance, String> {
    let (name, npp) = npp_record(install, catalog, record)?;
    let lookup = CatalogLookup { install, catalog };
    let base = Appearance::read_seeded(&npp, &lookup, seed).map_err(|e| format!("{name}: {e}"))?;
    if let Some(dressed) = dressed_name(&name)
        && let Ok(fields) = catalog.fields_by_name(install, &dressed)
        && let Ok(appearance) = Appearance::read_seeded(&fields, &lookup, seed)
        && appearance.body_type == base.body_type
    {
        return Ok(apply_npp_looks(install, &dressed, appearance));
    }
    Ok(apply_npp_looks(install, &name, base))
}

/// The default dressed look that stands in for a gear-less companion base:
/// the `npp.` name with `naked` or `_naked` removed. `None` when the name
/// does not end that way.
fn dressed_name(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix("_naked")
        .or_else(|| name.strip_suffix("naked"))?;
    (!stem.is_empty() && !stem.ends_with('.')).then(|| stem.to_string())
}

/// The `npp.` record an `npc.` record names, by name or by id.
fn npp_record(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &Fields,
) -> Result<(String, Fields), String> {
    for field in &record.fields {
        match &field.value {
            Value::Str(name) if name.starts_with("npp.") => {
                let fields = catalog.fields_by_name(install, name)?;
                return Ok((name.clone(), fields));
            }
            Value::Ref(id) | Value::Ref2(id) => {
                if let Some(npp) = npp_by_id(install, catalog, *id) {
                    return Ok(npp);
                }
            }
            Value::Int(id) | Value::Enum(id) => {
                let Ok(id) = u64::try_from(*id) else {
                    continue;
                };
                if let Some(npp) = npp_by_id(install, catalog, id) {
                    return Ok(npp);
                }
            }
            _ => {}
        }
    }
    // Most NPC records keep the link one level down instead: a list of
    // appearance entries, each an object holding the body type (`bfn`),
    // a scale and a reference to the `npp.` record. Kira Carsen's record
    // on the Jedi Knight's ship is one. Inside nested values only names
    // and references are followed, never plain numbers, so the search
    // does not look up every integer a record holds.
    let mut nested = Vec::new();
    for field in &record.fields {
        nested_links(&field.value, 0, &mut nested);
    }
    for link in nested {
        match link {
            Value::Str(name) => {
                let fields = catalog.fields_by_name(install, name)?;
                return Ok((name.clone(), fields));
            }
            Value::Ref(id) | Value::Ref2(id) => {
                if let Some(npp) = npp_by_id(install, catalog, *id) {
                    return Ok(npp);
                }
            }
            _ => {}
        }
    }
    Err("record names no npp appearance".into())
}

/// The `npp.` names and every reference found inside a field's lists,
/// objects and maps, in the order they are stored. A top-level value is
/// not itself collected, because [`npp_record`] has already checked it.
/// The search goes at most four levels down.
fn nested_links<'a>(value: &'a Value, depth: usize, out: &mut Vec<&'a Value>) {
    if depth > 4 {
        return;
    }
    let mut visit = |inner: &'a Value| {
        match inner {
            Value::Str(name) if name.starts_with("npp.") => out.push(inner),
            Value::Ref(_) | Value::Ref2(_) => out.push(inner),
            _ => {}
        }
        nested_links(inner, depth + 1, out);
    };
    match value {
        Value::List(items) => items.iter().for_each(&mut visit),
        Value::Object(fields) => fields.iter().for_each(|f| visit(&f.value)),
        Value::Map(entries) => entries.iter().for_each(|(_, v)| visit(v)),
        _ => {}
    }
}

/// The `npp.` record an id names, from the catalog's index by id or, when
/// that misses, from the prototype the install keeps under that id.
fn npp_by_id(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    id: u64,
) -> Option<(String, Fields)> {
    // Plain integer fields (levels, flags, counts) are far below the GOM
    // object ID space (>= 0xe000_0000_0000_0000); skip them without probing VFS.
    if id < 0xe000_0000_0000_0000 {
        return None;
    }
    if let Some(name) = catalog.name_by_id(install, id) {
        if !name.starts_with("npp.") {
            return None;
        }
        return catalog
            .fields_by_name(install, &name)
            .ok()
            .map(|fields| (name, fields));
    }
    let (name, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
    name.starts_with("npp.").then_some((name, fields))
}

/// The object database as [`Names`]: slot types are references to
/// `appSlot…` objects, and slot entries can be references too.
struct CatalogLookup<'a> {
    install: &'a tor_vfs::Install,
    catalog: &'a PrototypeCatalog,
}

impl Names for CatalogLookup<'_> {
    fn name(&self, id: u64) -> Option<String> {
        self.catalog.name_by_id(self.install, id)
    }

    fn fields(&self, id: u64) -> Option<Vec<Field>> {
        self.catalog
            .fields_and_name_by_id(self.install, id)
            .ok()
            .map(|(_, fields)| fields.fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Colours {
        Colours {
            folder: "resources/art/dynamic/garmenthue".into(),
            by_id: vec![(10, [200, 30, 40]), (11, [20, 40, 90])],
            files: Vec::new(),
            names: Vec::new(),
        }
    }

    #[test]
    fn an_offhand_weapon_mesh_means_dual_wielding() {
        let single = WeaponMeshes {
            melee: Some("main".into()),
            ..Default::default()
        };
        assert!(!single.dual_wielding());
        let melee = WeaponMeshes {
            melee_offhand: Some("off".into()),
            ..single
        };
        assert!(melee.dual_wielding());
        let ranged = WeaponMeshes {
            ranged_offhand: Some("off".into()),
            ..Default::default()
        };
        assert!(ranged.dual_wielding());
    }

    #[test]
    fn a_plain_colour_number_has_a_hue_and_a_blade_colour() {
        // 1 stands for no colour.
        assert_eq!(plain_colour_name(1), None);
        assert_eq!(plain_colour_name(2), Some("RED"));
        assert_eq!(plain_colour_name(8), Some("WHITE"));
        assert_eq!(plain_colour_name(9), Some("LTBLUE"));
        for number in 2..=11 {
            let name = plain_colour_name(number).expect("a name");
            assert!(saber_colour_from_name(name).is_some(), "{name}");
        }
    }

    #[test]
    fn live_weapon_items_have_their_colour_and_their_model() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = PrototypeCatalog::with_abilities(&install);
        // The catalog holds these by their ids only.
        let [cyan, black, invisible] = [
            0xe000_e2c8_a61a_6790,
            0xe000_04fc_1ac2_be71,
            0xe000_8b86_a148_1b54,
        ];
        for (item, name, hue) in [
            (cyan, "itm.npc.saber.high10.v01_cyan", "LTBLUE"),
            (black, "itm.npc.saber.high10.v02_black", "BLACK"),
        ] {
            let (_, colour, _) = weapon_fx_from_item(&install, &catalog, item, true);
            assert_eq!(colour.as_deref(), Some(hue), "{name}");
            assert!(
                saber_blade_colour(&install, &catalog, item).is_some(),
                "{name}"
            );
        }
        // This one is `itm.npc.invisible.saber_blue_offhand`.
        assert!(weapon_is_unseen(&install, &catalog, invisible));
        assert!(!weapon_is_unseen(&install, &catalog, cyan));
    }

    #[test]
    fn a_weapons_row_names_its_model() {
        let row = |model: &str| fmt_swtor::gom::outfits::WeaponAppearanceEntry {
            model: Some(model.into()),
            ..Default::default()
        };
        let staff = row("\\art\\dynamic\\weapon\\model\\Electrostaff_low01_a01_v01.gr2");
        assert_eq!(
            row_model_path(&staff).as_deref(),
            Some("/resources/art/dynamic/weapon/model/electrostaff_low01_a01_v01.gr2")
        );
        assert!(!names_no_model(&staff));
        assert_eq!(row_model_path(&row("none")), None);
        assert!(names_no_model(&row("none")));
        // A row without the field does not say that there is no model.
        assert!(!names_no_model(&Default::default()));
    }

    #[test]
    fn each_hand_has_its_own_holster_effect() {
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        let row = fmt_swtor::gom::outfits::WeaponAppearanceEntry {
            bone_name: Some("socket_pistol".into()),
            worn_fx: pair("right_holster", "socket_pistol_right"),
            offhand_worn_fx: pair("left_holster", "socket_pistol_left"),
            ..Default::default()
        };
        let worn = |off_hand| WeaponStow::from_row(&row, off_hand).and_then(|s| s.worn_fx);
        assert_eq!(worn(false), row.worn_fx);
        assert_eq!(worn(true), row.offhand_worn_fx);
    }

    #[test]
    fn an_items_name_names_its_mesh() {
        let stems = mesh_stems("mtx_weapon_rifle_mtx22_a01v02");
        assert!(stems.contains(&"rifle_mtx22_a01_v02".to_string()));
        let stems = mesh_stems("blaster.low01.a01_v01");
        assert!(stems.contains(&"blaster_low01_a01_v01".to_string()));
        let stems = mesh_stems("saber.high02.a01_v01");
        assert!(stems.contains(&"saber_high02_a01_v01".to_string()));
        let stems = mesh_stems("weapon.ranged.blaster.normal01");
        assert!(stems.contains(&"weapon_ranged_blaster_normal01".to_string()));
    }

    #[test]
    fn only_a_gearless_name_has_a_dressed_sibling() {
        assert_eq!(
            dressed_name("npp.companion.jedi_knight.kira_carsen_naked").as_deref(),
            Some("npp.companion.jedi_knight.kira_carsen")
        );
        assert_eq!(
            dressed_name("npp.companion.jedi_knight.docnaked").as_deref(),
            Some("npp.companion.jedi_knight.doc")
        );
        assert_eq!(dressed_name("npp.companion.jedi_knight.kira_carsen"), None);
        assert_eq!(dressed_name("npp.naked"), None);
    }

    #[test]
    fn a_slots_two_hues_are_its_primary_and_secondary_dye() {
        assert_eq!(
            dye_of(&table(), &[10, 11]),
            Some(Dye::colours([200, 30, 40], [20, 40, 90]))
        );
        // One hue wears its colour twice.
        assert_eq!(
            dye_of(&table(), &[11]),
            Some(Dye::colours([20, 40, 90], [20, 40, 90]))
        );
        // A missing secondary falls back to the primary, and no hue at all
        // leaves the slot in its art's own colours.
        assert_eq!(
            dye_of(&table(), &[10, 99]),
            Some(Dye::colours([200, 30, 40], [200, 30, 40]))
        );
        assert_eq!(dye_of(&table(), &[]), None);
        assert_eq!(dye_of(&table(), &[99]), None);
    }

    #[test]
    fn a_mixed_colour_and_an_undyed_half_stand_beside_a_palette_hue() {
        let table = table();
        let id = table.by_id[0].0;
        let rgb = table.get(id).unwrap();
        let mixed = custom_hue([1, 2, 3]);
        assert_eq!(custom_hue_colour(mixed), Some([1, 2, 3]));
        assert_eq!(custom_hue_colour(id), None);
        assert_eq!(custom_hue_colour(HUE_KEEP), None);
        assert_eq!(
            dye_of(&table, &[id, mixed]),
            Some(Dye::colours(rgb, [1, 2, 3]))
        );
        assert_eq!(
            dye_of(&table, &[HUE_KEEP, mixed]).unwrap().2,
            [Paint::Keep, Paint::Colour]
        );
        assert_eq!(
            dye_of(&table, &[id, HUE_KEEP]).unwrap().2,
            [Paint::Colour, Paint::Keep]
        );
        assert_eq!(dye_of(&table, &[HUE_KEEP, HUE_KEEP]), None);
    }

    #[test]
    fn a_face_slot_reads_its_base_file() {
        let xml = "<Assets><Asset><ID>7</ID><BaseFile>/art/a.dds</BaseFile></Asset>\
                   <Asset><ID>1003490</ID><ArtName>x</ArtName>\
                   <BaseFile>/art/dynamic/make_up/m_f.dds</BaseFile></Asset></Assets>";
        assert_eq!(
            base_file_of(xml, 1003490).as_deref(),
            Some("resources/art/dynamic/make_up/m_f.dds")
        );
        assert_eq!(base_file_of(xml, 7).as_deref(), Some("resources/art/a.dds"));
        assert_eq!(base_file_of(xml, 8), None);
    }

    #[test]
    fn a_character_gets_one_of_the_looks_with_a_body() {
        let look = |name: &str, body: i64| {
            let field = |id, value| Field { id, kind: 0, value };
            Value::Object(vec![
                field(EQUIP_BODY, Value::Int(body)),
                field(LOOK_NPP, Value::Str(name.into())),
            ])
        };
        let record = |looks: Vec<Value>| Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: NPC_EQUIPMENT,
                kind: 0,
                value: Value::List(looks),
            }],
        };
        let left = |mut record: Fields, seed| {
            choose_look(&mut record, seed);
            let Value::List(looks) = &record.fields[0].value else {
                panic!("the looks are a list");
            };
            looks.clone()
        };
        let all = vec![look("npp.a", 1), look("", 2), look("npp.b", 3)];
        let mut seen = [0, 0];
        for seed in 0..200 {
            let kept = left(record(all.clone()), seed);
            assert_eq!(kept.len(), 1);
            assert_eq!(kept, left(record(all.clone()), seed));
            seen[usize::from(kept[0] == all[2])] += 1;
            assert_ne!(kept[0], all[1], "it names no body");
        }
        assert!(seen.iter().all(|n| *n > 60), "{seen:?}");
        // One look stays, along with what else the list holds.
        assert_eq!(left(record(all[..2].to_vec()), 7), all[..2]);
    }

    #[test]
    fn an_npc_is_drawn_at_its_own_size_times_its_species_size() {
        let field = |id, value| Field { id, kind: 0, value };
        let record = |looks: Vec<Value>| Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![field(NPC_EQUIPMENT, Value::List(looks))],
        };
        let look = |own: f32, species: i64| {
            Value::Object(vec![
                field(known::NPC_SCALE_ADJUSTMENT, Value::Float(own)),
                field(known::NPC_SPECIE_SCALE, Value::Int(species)),
            ])
        };
        let species = known::SpeciesTable {
            entries: vec![known::SpeciesEntry {
                id: 5,
                name: "Weequay".into(),
                scale: 1.05,
            }],
        };
        let size = |looks| look_size(&record(looks), &species);
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} is not {b}");
        near(size(vec![look(1.1, 0)]), 1.1);
        near(size(vec![look(1.0, 5)]), 1.05);
        near(size(vec![look(0.9, 5)]), 0.945);
        // A look without a size is life size, and the first look counts.
        near(size(vec![look(0.0, 5)]), 1.05);
        near(size(vec![look(1.1, 0), look(2.0, 0)]), 1.1);
        near(size(vec![Value::Object(vec![])]), 1.0);
        near(size(vec![]), 1.0);
    }

    /// The marks of these conversations' stages store the size that the stage
    /// was made for, and it is the size of the NPC's record.
    #[test]
    fn live_speakers_have_the_size_their_stages_are_made_for() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = PrototypeCatalog::new(&install);
        for (npc, stage, mark) in [
            (
                "npc.location.flashpoint.republic.act_one.capital.multi.commander_narlock",
                "stg.location.space.republic_transition_flashpoint.narlock_peptalk",
                "NPC4",
            ),
            (
                "npc.location.flashpoint.republic.act_one.capital.multi.security_guard_02",
                "stg.location.space.republic_transition_flashpoint.narlock_peptalk",
                "NPC2",
            ),
            (
                "npc.location.hutta.class.spy.multi.jheeg",
                "stg.location.hutta.class.spy.claim_your_new_identity.jeeg",
                "NPC1",
            ),
            (
                "npc.location.hutta.class.bounty_hunter.settling_accounts.nails",
                "stg.location.hutta.class.bounty_hunter.settling_accounts.nails",
                "NPC1",
            ),
        ] {
            let (_, stage) = catalog.stage(&install, stage).expect(stage);
            let wanted = stage
                .actor(mark)
                .and_then(|m| m.actor_scale)
                .expect("the mark stores a size");
            let size = size_for_record(&install, &catalog, npc);
            assert!((size - wanted).abs() < 1e-3, "{npc}: {size}, not {wanted}");
        }
    }

    #[test]
    fn a_rig_stands_where_its_own_row_puts_it() {
        let field = |id, value| Field { id, kind: 0, value };
        let row = |path: &str, offset: Option<[f32; 3]>, scale: f32| {
            let mut fields = vec![
                field(1, Value::Str(path.into())),
                field(DYN_SCALE, Value::Vec3([scale; 3])),
            ];
            fields.extend(offset.map(|offset| field(DYN_OFFSET, Value::Vec3(offset))));
            Value::Object(fields)
        };
        let record = [field(
            2,
            Value::List(vec![
                row("bolt.fxspec", Some([12.0, 20.0, -176.0]), 1.0),
                row("/art/dynamic/spec/Ship.MAG", None, 20.0),
            ]),
        )];
        let rig = rig_row(&record).expect("the record has a rig");
        assert_eq!(find_vec3(rig, DYN_SCALE), Some([20.0; 3]));
        assert_eq!(find_vec3(rig, DYN_OFFSET), None);
        assert!(rig_row(&[field(2, Value::List(vec![row("a.gr2", None, 1.0)]))]).is_none());
    }

    #[test]
    fn live_ships_of_scenes_keep_their_size_and_place() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = PrototypeCatalog::new(&install);
        let placed = |record: &str| {
            let (_, _, _, scale, offset, turn) =
                placeable_rig_placed(&install, &catalog, record).expect(record);
            (scale, offset, turn)
        };
        // The cruiser outside the Esseles's bridge.
        assert_eq!(
            placed(
                "plc.location.flashpoint.republic.act_one.capital.event.rep_bridge.emperors_glory"
            ),
            (20.0, [0.0; 3], [0.0; 3])
        );
        // The Jedi Knight's dropship.
        let (scale, ..) = placed("plc.generic.vehicle.cinematic.rep_dropship");
        assert_eq!(scale, 0.75);
    }
}
