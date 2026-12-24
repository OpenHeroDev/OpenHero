//! SWTOR's own character creator: the game's `bwaui_character_create`
//! movie (Game Mode, Allegiance, Origin and style, then Customize and a
//! name) over the creator's preview, as Create on character select opens it.
//!
//! The movie asks the game for what to offer and tells it what was picked.
//! Its questions are answered on the HUD's own thread as it asks them
//! ([`flash_hud::set_answerer`]), because it asks again straight after a
//! pick, in the same frame: the styles after a class, the sliders after a
//! species. What it offers is read from the install:
//!
//! - the game modes and the origins' lines and descriptions from the
//!   creator's string table (`str/gui/charactercreate`), the origins' and
//!   styles' names from `str/gui/classnames` and the styles' descriptions
//!   from `str/gui/classdescriptions`;
//! - each style's three disciplines from their `dis.*` records (name,
//!   role, and the short line such as "Heal + Ranged" in
//!   `str/gui/disciplines`);
//! - each origin's species, their order and pictures from
//!   `chrBackgroundTablePrototype`;
//! - the sliders from the creator model's parts (`swtor_world::creator`).
//!
//! The preview, its outfit and the saved look are the creator screen's
//! ([`crate::creator`]); this module drives its model from the movie and
//! frames it per page. Play saves the look, adds the character to
//! character select's list under the name typed, and starts them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use bevy::prelude::*;
use flash_hud::Value;
use swtor_world::creator::{PARTS, Part, SPECIES, View};
use swtor_world::pcs::{Draft, Sliders};

use crate::flash::Overlay;
use crate::{Game, MainCamera, creator};
use swtor_world::cutscene::{ActorPose, CameraShot, WorldStage};

/// The movie's pages (`CharacterCreateDataProvider.CCSSTATE_*`).
const GAME_MODE: u32 = 1;
const ALLEGIANCE: u32 = 2;
const ORIGIN: u32 = 3;
const CUSTOMIZE: u32 = 4;

/// The genders (`CHR_GENDER_*`).
const MALE: u32 = 1;
const FEMALE: u32 = 2;

/// The factions (`GUI_FACTION_*`).
const REPUBLIC: u32 = 2;
const EMPIRE: u32 = 3;

/// The game modes (`GAMEMODE_*`): the full campaign and the two Venture
/// difficulties. The Boosted Start is 80, and needs a token only SWTOR's
/// store sells.
const CAMPAIGN: u32 = 1;
#[allow(dead_code)]
const CLASSIC: u32 = 2;
#[allow(dead_code)]
const EXPERT: u32 = 3;
#[allow(dead_code)]
const BOOSTED: u32 = 80;

/// Whether this run is the creator.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Counts the times the creator has opened this run. Its systems keep what
/// they last showed and sent, and start again when it changes.
static SESSION: AtomicU32 = AtomicU32::new(0);

/// Whether the creator opened again since `seen` (which is brought up to
/// date): the caller forgets what it kept.
fn new_session(seen: &mut u32) -> bool {
    let now = SESSION.load(Ordering::Relaxed);
    let changed = *seen != now;
    *seen = now;
    changed
}

/// Opens SWTOR's creator in this run, from nothing: no picks, no crawl
/// waiting. The caller loads the front end and starts the creator's movie.
pub(crate) fn activate() {
    if let Ok(mut p) = PICKS.lock() {
        *p = None;
    }
    if let Ok(mut i) = INBOX.lock() {
        i.clear();
    }
    if let Ok(mut c) = CRAWL.lock() {
        *c = None;
    }
    CRAWLING.store(false, Ordering::Relaxed);
    ZOOM.store(false, Ordering::Relaxed);
    TURN.store_f32(0.0);
    SESSION.fetch_add(1, Ordering::Relaxed);
    ACTIVE.store(true, Ordering::Relaxed);
    // The install is read off the main thread while the area loads.
    std::thread::spawn(|| {
        data();
    });
    flash_hud::set_answerer(answer);
}

/// Leaves the creator: its screen closes and the movie's calls are no
/// longer answered here.
pub(crate) fn deactivate(world: &mut World) {
    ACTIVE.store(false, Ordering::Relaxed);
    CRAWLING.store(false, Ordering::Relaxed);
    if let Ok(mut i) = INBOX.lock() {
        i.clear();
    }
    flash_hud::clear_answerer();
    world.remove_resource::<creator::CreatorRequest>();
    world.remove_resource::<creator::CreatorScreen>();
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.creating = false;
    }
}

/// One origin story, as the movie lists it. Its texts are entries of the
/// creator's string table: the origin's name, its line ("FREELANCE CAPTAIN
/// FOR THE REPUBLIC"), its description and its "YOU ARE A: ..." header.
struct Origin {
    key: &'static str,
    /// Its rows in `chrBackgroundTablePrototype` (`bgd.<this>.<species>`).
    backgrounds: &'static str,
    faction: u32,
    icon: &'static str,
    /// Whether its styles are the tech ones (else the Force ones).
    tech: bool,
    /// String ids: name, line, description, "you are".
    text: [u64; 4],
    /// Its name as a class ("Jedi Knight") in `gui.classnames`.
    name: u64,
}

/// The origins in the movie's order, Republic first.
const ORIGINS: [Origin; 8] = [
    Origin {
        key: "jedi_knight",
        backgrounds: "jedi_knight",
        faction: REPUBLIC,
        icon: "jediknight",
        tech: false,
        text: [0x1c1, 0x1c2, 0x1c3, 0x1fe],
        name: 5,
    },
    Origin {
        key: "jedi_wizard",
        backgrounds: "jedi_wizard",
        faction: REPUBLIC,
        icon: "jediconsular",
        tech: false,
        text: [0x1c4, 0x1c5, 0x1c6, 0x1ff],
        name: 6,
    },
    Origin {
        key: "smuggler",
        backgrounds: "smuggler",
        faction: REPUBLIC,
        icon: "smuggler",
        tech: true,
        text: [0x1ca, 0x1cb, 0x1cc, 0x200],
        name: 7,
    },
    Origin {
        key: "trooper",
        backgrounds: "trooper",
        faction: REPUBLIC,
        icon: "trooper",
        tech: true,
        text: [0x1c7, 0x1c8, 0x1c9, 0x204],
        name: 8,
    },
    Origin {
        key: "sith_warrior",
        backgrounds: "sith_warrior",
        faction: EMPIRE,
        icon: "sithwarrior",
        tech: false,
        text: [0x1cd, 0x1ce, 0x1cf, 0x206],
        name: 1,
    },
    Origin {
        key: "sith_sorcerer",
        backgrounds: "sith_inquisitor",
        faction: EMPIRE,
        icon: "sithsorcerer",
        tech: false,
        text: [0x1d0, 0x1d1, 0x1d2, 0x1d9],
        name: 2,
    },
    Origin {
        key: "bounty_hunter",
        backgrounds: "bounty_hunter",
        faction: EMPIRE,
        icon: "bountyhunter",
        tech: true,
        text: [0x1d3, 0x1d4, 0x1d5, 0x207],
        name: 3,
    },
    Origin {
        key: "spy",
        backgrounds: "agent",
        faction: EMPIRE,
        icon: "spy",
        tech: true,
        text: [0x1d6, 0x1d7, 0x1d8, 0x1da],
        name: 4,
    },
];

/// One combat style (advanced class): its `dis.<key>.*` disciplines, the
/// origin it belongs to, its icon and its entry in both `gui.classnames`
/// and `gui.classdescriptions`.
struct Style {
    key: &'static str,
    origin: &'static str,
    icon: &'static str,
    text: u64,
}

/// The styles, two per origin, each origin's in the order its own two are
/// offered.
const STYLES: [Style; 16] = [
    Style {
        key: "guardian",
        origin: "jedi_knight",
        icon: "guardian",
        text: 500,
    },
    Style {
        key: "sentinel",
        origin: "jedi_knight",
        icon: "sentinel",
        text: 501,
    },
    Style {
        key: "sage",
        origin: "jedi_wizard",
        icon: "sage",
        text: 600,
    },
    Style {
        key: "shadow",
        origin: "jedi_wizard",
        icon: "shadow",
        text: 601,
    },
    Style {
        key: "gunslinger",
        origin: "smuggler",
        icon: "gunslinger",
        text: 700,
    },
    Style {
        key: "scoundrel",
        origin: "smuggler",
        icon: "scoundrel",
        text: 701,
    },
    Style {
        key: "commando",
        origin: "trooper",
        icon: "commando",
        text: 800,
    },
    Style {
        key: "specialist",
        origin: "trooper",
        icon: "vanguard",
        text: 801,
    },
    Style {
        key: "juggernaut",
        origin: "sith_warrior",
        icon: "juggernaut",
        text: 101,
    },
    Style {
        key: "marauder",
        origin: "sith_warrior",
        icon: "marauder",
        text: 100,
    },
    Style {
        key: "sorcerer",
        origin: "sith_sorcerer",
        icon: "sorcerer",
        text: 201,
    },
    Style {
        key: "assassin",
        origin: "sith_sorcerer",
        icon: "assassin",
        text: 200,
    },
    Style {
        key: "mercenary",
        origin: "bounty_hunter",
        icon: "mercenary",
        text: 300,
    },
    Style {
        key: "powertech",
        origin: "bounty_hunter",
        icon: "powertech",
        text: 301,
    },
    Style {
        key: "sniper",
        origin: "spy",
        icon: "sniper",
        text: 400,
    },
    Style {
        key: "operative",
        origin: "spy",
        icon: "operative",
        text: 401,
    },
];

/// The id the movie knows an origin by: its place in [`ORIGINS`] from 1.
fn origin_id(i: usize) -> u32 {
    i as u32 + 1
}

/// The id the movie knows a style by: its place in [`STYLES`] from 101.
fn style_id(i: usize) -> u32 {
    i as u32 + 101
}

fn origin_by_id(id: u32) -> Option<usize> {
    (id as usize).checked_sub(1).filter(|i| *i < ORIGINS.len())
}

fn style_by_id(id: u32) -> Option<usize> {
    (id as usize).checked_sub(101).filter(|i| *i < STYLES.len())
}

/// The styles an origin may take, its own two first: every tech style for
/// a tech origin, every Force style for a Force one, as SWTOR offers them.
fn styles_for(origin: usize) -> Vec<usize> {
    let o = &ORIGINS[origin];
    let order = |s: &Style| {
        let at = ORIGINS.iter().position(|x| x.key == s.origin).unwrap_or(0);
        // Its own first, then the others from the Empire's side round.

        if at == origin {
            0
        } else {
            1 + (at + ORIGINS.len() - 4) % ORIGINS.len()
        }
    };
    let mut list: Vec<usize> = (0..STYLES.len())
        .filter(|&i| {
            ORIGINS
                .iter()
                .find(|x| x.key == STYLES[i].origin)
                .is_some_and(|x| x.tech == o.tech)
        })
        .collect();
    list.sort_by_key(|&i| (order(&STYLES[i]), i));
    list
}

/// A discipline as the Origin page lists it.
#[derive(Clone)]
struct Discipline {
    name: String,
    /// 2 heal, 3 tank, 4 damage (`dis` records' role).
    role: i64,
    /// "Heal + Ranged" and the like.
    line: String,
}

/// A species an origin may be, from `chrBackgroundTablePrototype`.
#[derive(Clone)]
struct Background {
    /// The table's key for the row, the id the movie gets.
    id: u32,
    /// `human`, `zabrak_rep`, ... (the row's name after the origin).
    species: String,
    /// Its picture under `gfx/icons/larger/`.
    image: String,
    order: i64,
    /// Its sliders for a man and for a woman: `pcs.` record ids
    /// (`chrBgDataMalePCS`, `chrBgDataFemalePCS`).
    pcs: [u64; 2],
    /// Its random-name generators for a man and for a woman
    /// (`chrBgRandomNamePerGender`).
    names: [u64; 2],
    /// Its name ("Twi'lek"): an entry of `gui.backgroundnames`.
    name: u32,
    /// Whether the origin has it only through an unlock.
    unlock: bool,
}

/// What the movie is offered, read once from the install.
#[derive(Default)]
struct Data {
    strings: HashMap<u64, String>,
    disciplines: HashMap<&'static str, Vec<Discipline>>,
    /// By the origin's `backgrounds` key, in order.
    backgrounds: HashMap<String, Vec<Background>>,
    /// The gear each origin is shown in (`ccsAppearanceTablePrototype`),
    /// by origin key.
    gear: HashMap<String, Vec<fmt_swtor::appearance::Slot>>,
    /// The weapon item each style is shown with, by style key.
    styles: HashMap<String, StylePreview>,
}

static DATA: OnceLock<Data> = OnceLock::new();

fn data() -> &'static Data {
    DATA.get_or_init(load)
}

/// `gui.classnames` and `gui.classdescriptions`' ids for entry `n`.
const CLASS_NAMES: u64 = 0x0002_f85f_0000_0000;
const CLASS_TEXTS: u64 = 0x0002_f85d_0000_0000;
/// `gui.backgroundnames`' id for entry `n`.
const BG_LABELS: u64 = 0x0002_f855_0000_0000;
/// The creator string table's id for entry `n`.
const CC_TABLE: u64 = 0x0002_f85a_0000_0000;
/// `dis` records: their short line's string id.
const DIS_LINE: u64 = 0x4000_0044_b8f3_9070;
/// `chrBackgroundTablePrototype`: its rows, and each row's name, picture
/// and place in its origin's list.
const BG_ROWS: u64 = 0x4000_000a_a784_5fbc;
const BG_NAME: u64 = 0x4000_000a_cd1d_9e37;
const BG_IMAGE: u64 = 0x4000_000d_6ec8_4fff;
const BG_ORDER: u64 = 0x4000_000f_cc98_c617;
const BG_MALE_PCS: u64 = 0x4000_000a_a784_5fbe;
const BG_FEMALE_PCS: u64 = 0x4000_000a_a784_5fbf;
const BG_LABEL: u64 = 0x4000_000a_a784_5fc2;
const BG_UNLOCK: u64 = 0x4000_004c_3da1_db40;
const BG_NAMES: u64 = 0x4000_0010_86c7_4167;
/// `ccsAppearanceTablePrototype`: per level, each class's preview gear
/// (`ipp.` items) and each style's preview weapon (an `itm.`).
const CCS_GEAR: u64 = 0x4000_03d2_5d30_9b72;
const CCS_WEAPONS: u64 = 0x4000_03d2_5d30_9b73;
const CCS_GEAR_LIST: u64 = 0x4000_004e_3a07_f509;
const CCS_WEAPON_ITEM: u64 = 0x4000_004e_3a07_f50a;
const CCS_OFFHAND_ITEM: u64 = 0x4000_004e_3a07_f50b;
const CCS_EPP_PER_GENDER: u64 = 0x4000_004e_3a07_f50c;
const CCS_ROTATION: u64 = 0x4000_03d2_6817_2270;

/// How a style is shown on the Origin page (`ccsAdvancedClassAppearanceMap`):
/// its weapons (`ccsMainhand`, `ccsOffhand`), how far the character turns
/// (`ccsCharacterRotation`, degrees) and the script it plays per gender
/// (`ccsEppPerGender`).
#[derive(Clone, Debug, Default)]
struct StylePreview {
    main: Option<u64>,
    off: Option<u64>,
    rotation: Option<f32>,
    epp: [Option<u64>; 2],
}

fn load() -> Data {
    let mut data = Data::default();
    let Some(root) = tor_vfs::Install::find() else {
        return data;
    };
    let Ok(install) = tor_vfs::Install::open(&root) else {
        return data;
    };
    for table in [
        "gui.charactercreate",
        "gui.classnames",
        "gui.classdescriptions",
        "gui.backgroundnames",
        "gui.disciplines",
        "pcs",
    ] {
        if let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path("en-us", table))
            && let Ok(entries) = fmt_swtor::stb::read(&bytes)
        {
            for e in entries {
                data.strings.insert(e.id, e.text.to_string());
            }
        }
    }
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    // Names and roles as the class roster reads them; each record's short
    // line ("Heal + Ranged") from the record itself.
    let roster = swtor_world::classes::ClassRoster::load(&install, &catalog, "en-us");
    let mut lines: HashMap<String, String> = HashMap::new();
    for (_, name, fields) in catalog.records_starting_with(&install, "dis.") {
        for f in &fields.fields {
            use fmt_swtor::gom::fields::Value as V;
            let id = match (f.id, &f.value) {
                (DIS_LINE, V::Ref(id) | V::Ref2(id)) => *id,
                (DIS_LINE, V::Int(id)) => *id as u64,
                _ => continue,
            };
            lines.insert(
                name.clone(),
                data.strings.get(&id).cloned().unwrap_or_default(),
            );
        }
    }
    for style in &STYLES {
        let prefix = format!("dis.{}.", style.key);
        let mut list: Vec<Discipline> = roster
            .disciplines
            .iter()
            .filter(|d| d.fqn.starts_with(&prefix))
            .map(|d| Discipline {
                name: d.display_name.clone(),
                role: d.role.unwrap_or(4),
                line: lines.get(&d.fqn).cloned().unwrap_or_default(),
            })
            .collect();
        // Tanks, then healers, then damage, as the game lists them.
        list.sort_by_key(|d| match d.role {
            3 => 0,
            2 => 1,
            _ => 2,
        });
        data.disciplines.insert(style.key, list);
    }
    if let Ok(fields) = catalog.fields_by_name(&install, "chrBackgroundTablePrototype") {
        use fmt_swtor::gom::fields::Value as V;
        for f in &fields.fields {
            let (BG_ROWS, V::Map(rows)) = (f.id, &f.value) else {
                continue;
            };
            for (key, row) in rows {
                let (V::Int(id), V::Object(row)) = (key, row) else {
                    continue;
                };
                let mut name = String::new();
                let mut bg = Background {
                    id: *id as u32,
                    species: String::new(),
                    image: String::new(),
                    order: 99,
                    pcs: [0, 0],
                    names: [0, 0],
                    name: 0,
                    unlock: false,
                };
                for f in row {
                    match (f.id, &f.value) {
                        (BG_NAME, V::Str(s)) => name = s.clone(),
                        (BG_IMAGE, V::Str(s)) => bg.image = s.clone(),
                        (BG_ORDER, V::Int(n)) => bg.order = *n,
                        (BG_LABEL, V::Int(n)) => bg.name = *n as u32,
                        (BG_UNLOCK, V::Int(_)) => bg.unlock = true,
                        (BG_MALE_PCS, V::Ref(id) | V::Ref2(id)) => bg.pcs[0] = *id,
                        (BG_FEMALE_PCS, V::Ref(id) | V::Ref2(id)) => bg.pcs[1] = *id,
                        (BG_NAMES, V::Map(by_gender)) => {
                            for (g, id) in by_gender {
                                if let (V::Enum(g @ 1..=2), V::Ref(id) | V::Ref2(id)) = (g, id) {
                                    bg.names[(*g - 1) as usize] = *id;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // bgd.<origin>.<species>
                let mut parts = name.splitn(3, '.');
                let (Some("bgd"), Some(origin), Some(species)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                bg.species = species.to_string();
                // The other side's Zabrak, whose row names no unlock.
                bg.unlock |= matches!(species, "zabrak_rep" | "zabrak_imp");
                data.backgrounds
                    .entry(origin.to_string())
                    .or_default()
                    .push(bg);
            }
        }
        for list in data.backgrounds.values_mut() {
            list.sort_by_key(|b| (b.order, b.id));
        }
        if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
            for (origin, list) in &data.backgrounds {
                let rows: Vec<String> = list
                    .iter()
                    .map(|b| format!("{} (pcs {}/{})", b.species, b.pcs[0], b.pcs[1]))
                    .collect();
                eprintln!("character creator: {origin}: {}", rows.join(", "));
            }
        }
    }
    read_preview_gear(&install, &catalog, &mut data);
    if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
        let mut keys: Vec<_> = data.styles.keys().collect();
        keys.sort();
        for k in keys {
            let st = &data.styles[k];
            let name = |id: Option<u64>| {
                id.and_then(|id| {
                    catalog
                        .fields_and_name_by_id(&install, id)
                        .ok()
                        .map(|(n, _)| n)
                })
            };
            eprintln!(
                "character creator: {k}: ccsMainhand {:?}, ccsOffhand {:?}, ccsCharacterRotation {:?}",
                name(st.main),
                name(st.off),
                st.rotation
            );
        }
    }
    eprintln!(
        "character creator: {} origins' gear, {} styles' previews",
        data.gear.len(),
        data.styles.len()
    );
    if let Ok(mut source) = SOURCE.lock() {
        *source = Some((install, catalog));
    }
    eprintln!(
        "character creator: {} strings, {} styles' disciplines, {} origins' species",
        data.strings.len(),
        data.disciplines.values().filter(|d| !d.is_empty()).count(),
        data.backgrounds.len()
    );
    data
}

/// Reads the level-1 preview gear and weapons from
/// `ccsAppearanceTablePrototype`, keyed by the class records they name.
fn read_preview_gear(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    data: &mut Data,
) {
    use fmt_swtor::gom::fields::Value as V;
    let Ok(fields) = catalog.fields_by_name(install, "ccsAppearanceTablePrototype") else {
        return;
    };
    let name_of = |id: i64| {
        catalog
            .fields_and_name_by_id(install, id as u64)
            .ok()
            .map(|(name, _)| name)
    };
    for f in &fields.fields {
        let V::Map(levels) = &f.value else { continue };
        let Some(V::Map(classes)) = levels
            .iter()
            .find(|(k, _)| matches!(k, V::Int(1)))
            .map(|(_, v)| v)
        else {
            continue;
        };
        for (key, entry) in classes {
            let (V::Int(id), V::Object(entry)) = (key, entry) else {
                continue;
            };
            let Some(name) = name_of(*id) else { continue };
            match f.id {
                CCS_GEAR => {
                    let Some(key) = name.strip_prefix("class.pc.") else {
                        continue;
                    };
                    let mut slots = vec![];
                    for e in entry {
                        let (CCS_GEAR_LIST, V::List(items)) = (e.id, &e.value) else {
                            continue;
                        };
                        for item in items {
                            let (V::Ref(ipp) | V::Ref2(ipp)) = item else {
                                continue;
                            };
                            if let Ok((_, ipp)) = catalog.fields_and_name_by_id(install, *ipp)
                                && let Some(slot) = fmt_swtor::appearance::slot_record(&ipp)
                            {
                                slots.push(slot);
                            }
                        }
                    }
                    data.gear.insert(key.to_string(), slots);
                }
                CCS_WEAPONS => {
                    let Some(key) = name.strip_prefix("class.pc.advanced.") else {
                        continue;
                    };
                    let key = if key == "force_wizard" { "sage" } else { key };
                    let mut preview = StylePreview::default();
                    for e in entry {
                        match (e.id, &e.value) {
                            (CCS_WEAPON_ITEM, V::Ref(item) | V::Ref2(item)) => {
                                preview.main = Some(*item)
                            }
                            (CCS_OFFHAND_ITEM, V::Ref(item) | V::Ref2(item)) => {
                                preview.off = Some(*item)
                            }
                            (CCS_ROTATION, V::Int(d)) => preview.rotation = Some(*d as f32),
                            (CCS_EPP_PER_GENDER, V::Map(by_gender)) => {
                                for (g, epp) in by_gender {
                                    if let (V::Enum(g @ 1..=2), V::Ref(id) | V::Ref2(id)) = (g, epp)
                                    {
                                        preview.epp[(*g - 1) as usize] = Some(*id);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    data.styles.insert(key.to_string(), preview);
                }
                _ => {}
            }
        }
    }
}

/// The install and its catalog, kept from [`load`] for the slider records.
static SOURCE: Mutex<Option<(tor_vfs::Install, swtor_world::catalog::PrototypeCatalog)>> =
    Mutex::new(None);

/// A `pcs.` record's sliders, read once.
fn pcs_sliders(id: u64) -> Option<Sliders> {
    static READ: Mutex<Option<HashMap<u64, Sliders>>> = Mutex::new(None);
    if let Some(found) = READ.lock().ok()?.as_ref().and_then(|m| m.get(&id)).cloned() {
        return Some(found);
    }
    data();
    let sliders = {
        let source = SOURCE.lock().ok()?;
        let (install, catalog) = source.as_ref()?;
        let (name, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
        let mut sliders = Sliders::read(&fields);
        if name.ends_with(".female.nautolan") {
            add_npc_heads(install, &mut sliders, "nautolan");
        }
        sliders
    };
    if sliders.bodies.is_empty() {
        return None;
    }
    READ.lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .insert(id, sliders.clone());
    Some(sliders)
}

/// Offers the heads only NPCs of a species wear (`head_<species>_<body>_non_*`
/// in the head index, every variant of each) beside SWTOR's own. The
/// female Nautolan's is `head_nautolan_bfa_non_a01` (Thea's, and some sixty
/// other NPCs'), made for body type 3 only: a body of the same sex that has
/// no NPC head of its own is offered the others', so every body type can
/// wear it.
fn add_npc_heads(install: &tor_vfs::Install, sliders: &mut Sliders, species: &str) {
    let Ok(index) = swtor_world::appearance::head_index(install) else {
        return;
    };
    let bodies: Vec<String> = sliders.bodies.iter().map(|b| b.code.clone()).collect();
    let heads_for = |body: &str| -> Vec<&fmt_swtor::appearance::IndexEntry> {
        let stem = format!("head_{species}_{body}_non_");
        let mut heads: Vec<&fmt_swtor::appearance::IndexEntry> = index
            .entries
            .iter()
            .filter(|e| {
                e.mesh
                    .replace('\\', "/")
                    .rsplit('/')
                    .next()
                    .is_some_and(|file| file.to_ascii_lowercase().starts_with(&stem))
            })
            .collect();
        heads.sort_by(|a, b| a.mesh.cmp(&b.mesh));
        heads
    };
    // The sex a body code is for: `bfa` is female, `bmn` male.
    let sex = |body: &str| body.chars().nth(1);
    for body in &bodies {
        let mut heads = heads_for(body);
        if heads.is_empty() {
            heads = bodies
                .iter()
                .filter(|other| *other != body && sex(other) == sex(body))
                .flat_map(|other| heads_for(other))
                .collect();
        }
        for head in heads {
            for (material, _) in &head.materials {
                sliders.add_head(
                    body,
                    fmt_swtor::appearance::Slot {
                        slot: "head".into(),
                        model: head.model,
                        material: Some(*material),
                        attachments: vec![],
                        hues: vec![],
                    },
                );
            }
        }
    }
}

/// A string by its full id, from the tables [`load`] read.
fn string(id: u64) -> Option<String> {
    data().strings.get(&id).map(|t| t.trim().to_string())
}

fn text(n: u64) -> String {
    data()
        .strings
        .get(&(CC_TABLE | n))
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The upstream species a background row is, and whether it is a cyborg
/// (a human with implants).
fn species_of(key: &str) -> (usize, bool) {
    let label = match key {
        "human" | "cyborg" => "Human",
        k if k.starts_with("zabrak") => "Zabrak",
        "sith" => "Sith Pureblood",
        "twilek" => "Twi'lek",
        "chiss" => "Chiss",
        "rattataki" => "Rattataki",
        "mirialan" => "Mirialan",
        "miralukan" => "Miraluka",
        "cathar" => "Cathar",
        "togruta" => "Togruta",
        "nautolan" => "Nautolan",
        _ => "Human",
    };
    (
        SPECIES.iter().position(|s| s.label == label).unwrap_or(0),
        key == "cyborg",
    )
}

/// One slider on the Customize page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slider {
    index: u32,
    label: String,
    /// From 1.
    value: u32,
    ticks: u32,
    /// Kept as it is by Randomize.
    locked: bool,
}

/// What has been picked so far, shared with the HUD's thread.
#[derive(Clone, Debug)]
struct Picks {
    page: u32,
    mode: u32,
    faction: u32,
    origin: usize,
    style: usize,
    gender: u32,
    /// The background row's id.
    background: u32,
    sliders: Vec<Slider>,
}

impl Default for Picks {
    fn default() -> Self {
        Self {
            page: ALLEGIANCE,
            mode: CAMPAIGN,
            // One is picked from the start: the movie only lets Next be pressed
            // on a page opened with a faction.
            faction: REPUBLIC,
            origin: 0,
            style: 0,
            gender: MALE,
            background: 0,
            sliders: vec![],
        }
    }
}

static PICKS: Mutex<Option<Picks>> = Mutex::new(None);

/// The picks so far. A species the origin does not offer (none chosen yet)
/// reads as the origin's first, as the movie shows it selected.
fn picks() -> Picks {
    let mut p = PICKS
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .unwrap_or_default();
    let list = backgrounds(p.origin);
    if !list.iter().any(|b| b.id == p.background)
        && let Some(first) = list.first()
    {
        p.background = first.id;
        with_picks(|q| q.background = first.id);
    }
    p
}

fn with_picks(f: impl FnOnce(&mut Picks)) {
    if let Ok(mut slot) = PICKS.lock() {
        f(slot.get_or_insert_with(Picks::default));
    }
}

fn backgrounds(origin: usize) -> Vec<Background> {
    data()
        .backgrounds
        .get(ORIGINS[origin].backgrounds)
        .cloned()
        .unwrap_or_default()
}

/// Picks an origin: its first own style, and the first species it offers
/// unless the one chosen is offered too.
fn choose_origin(p: &mut Picks, origin: usize) {
    p.origin = origin;
    p.faction = ORIGINS[origin].faction;
    p.style = styles_for(origin)[0];
    let list = backgrounds(origin);
    let species = list
        .iter()
        .find(|b| b.id == p.background)
        .map(|b| b.species.clone());
    p.background = species
        .and_then(|s| list.iter().find(|b| b.species == s))
        .or(list.first())
        .map_or(0, |b| b.id);
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => Some(*n),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn s(v: impl Into<String>) -> Value {
    Value::String(v.into())
}

fn n(v: impl Into<f64>) -> Value {
    Value::Number(v.into())
}

/// Answers the movie's questions, and notes its picks at once so the
/// question that follows a pick is answered for it.
fn answer(name: &str, args: &[Value]) -> Option<Value> {
    let first = number(args.first()).map(|v| v as u32);
    match name {
        // The two buttons' factions, the Republic's first.
        "cmdGetFactionsInfo" => Some(Value::List(vec![n(REPUBLIC), n(EMPIRE)])),
        "cmdGetGendersInfo" => Some(Value::List(vec![
            n(picks().gender),
            n(MALE),
            Value::Bool(true),
            n(FEMALE),
            Value::Bool(true),
        ])),
        // Where the creator is, as the movie starts.
        "ccsGetGuiCCSState" => Some(Value::List(state(&picks()))),
        // The modes: number, name, text, picture and whether the account
        // may not play it. The movie leaves out the first, which its own
        // Full Campaign button stands for.
        // The Venture modes (Classic and Expert) are not offered for now.
        "getsGameDifficultyModes" => Some(Value::List(vec![
            n(CAMPAIGN),
            s(text(0x217)),
            s(""),
            s("cnq_missions_1"),
            Value::Bool(false),
        ])),
        "getsBoostCount" => Some(n(0)),
        // The buttons that open the game's store, which there is none of:
        // kind, id, owner, state (7 not shown), tooltip, text and colour.
        "getsBoostDeeplinkForSystem" | "getsSubscriberDeeplinkForSystem" => {
            Some(Value::List(vec![
                n(3),
                n(0),
                n(0),
                n(7),
                s(""),
                s(""),
                n(1),
            ]))
        }
        "cmdSetGameMode" => {
            // Only the full campaign can be started for now. The movie still
            // lists a Boosted Start of its own, on a page no longer shown.
            if first == Some(CAMPAIGN) {
                with_picks(|p| p.mode = CAMPAIGN);
            }
            None
        }
        "cmdSetFaction" => {
            let faction = first.filter(|f| matches!(*f, REPUBLIC | EMPIRE))?;
            with_picks(|p| {
                if ORIGINS[p.origin].faction != faction {
                    let origin = ORIGINS
                        .iter()
                        .position(|o| o.faction == faction)
                        .unwrap_or(0);
                    choose_origin(p, origin);
                }
                p.faction = faction;
            });
            None
        }
        "cmdSetClass" => {
            if let Some(origin) = first.and_then(origin_by_id) {
                with_picks(|p| {
                    if p.origin != origin {
                        choose_origin(p, origin);
                    }
                });
            }
            None
        }
        "cmdSetAdvClass" => {
            if let Some(style) = first.and_then(style_by_id) {
                with_picks(|p| p.style = style);
            }
            None
        }
        "cmdSetGender" => {
            if let Some(g) = first.filter(|g| matches!(*g, MALE | FEMALE)) {
                with_picks(|p| p.gender = g);
            }
            None
        }
        "cmdSetBackground" => {
            if let Some(id) = first {
                with_picks(|p| p.background = id);
            }
            None
        }
        "getsOriginData" => {
            let p = picks();
            let mut out = vec![];
            for (i, o) in ORIGINS
                .iter()
                .enumerate()
                .filter(|(_, o)| o.faction == p.faction)
            {
                // id, picture, entitled, name; then the text at the right:
                // "You are a: ...", name, line and description.
                out.extend([
                    n(origin_id(i)),
                    s(o.icon),
                    Value::Bool(true),
                    s(string(CLASS_NAMES | o.name).unwrap_or_default()),
                    s(text(o.text[3])),
                    s(text(o.text[0])),
                    s(text(o.text[1])),
                    s(text(o.text[2])),
                ]);
            }
            Some(Value::List(out))
        }
        "getsStyleData" => {
            let p = picks();
            let mut out = vec![];
            for i in styles_for(p.origin) {
                let st = &STYLES[i];
                out.extend([
                    n(style_id(i)),
                    s(string(CLASS_NAMES | st.text).unwrap_or_default()),
                    s(st.icon),
                    s(string(CLASS_TEXTS | st.text).unwrap_or_default()),
                ]);
                let list = data().disciplines.get(st.key).cloned().unwrap_or_default();
                for k in 0..3 {
                    let d = list.get(k).cloned().unwrap_or(Discipline {
                        name: String::new(),
                        role: 4,
                        line: String::new(),
                    });
                    out.extend([s(d.name), s(""), n(d.role as f64), s(d.line)]);
                }
                out.push(n(0));
            }
            Some(Value::List(out))
        }
        "cmdGetBackgroundsInfo" => {
            let p = picks();
            let mut out = vec![n(p.background)];
            for b in backgrounds(p.origin) {
                let name = string(BG_LABELS | u64::from(b.name)).unwrap_or_default();
                // Lock bits: 1 the character may be one, 2 through an unlock.
                let lock = if b.unlock { 3 } else { 1 };
                out.extend([n(b.id), n(b.name), s(b.image.clone()), n(lock), s(name)]);
            }
            Some(Value::List(out))
        }
        "getsCCSSliderSelections" => {
            let mut out = vec![];
            for sl in picks().sliders {
                // index, label, value, locked, one block of plain ticks:
                // type, ticks, locked, block and tick colours (none: the
                // movie's own).
                out.extend([
                    n(sl.index),
                    s(sl.label),
                    n(sl.value),
                    Value::Bool(sl.locked),
                    n(1),
                ]);
                out.extend([
                    n(1),
                    n(sl.ticks),
                    Value::Bool(false),
                    Value::Null,
                    Value::Null,
                ]);
            }
            Some(Value::List(out))
        }
        "cmdGetRandomName" => Some(s(species_name_roll().unwrap_or_else(random_name))),
        _ => None,
    }
}

/// The creator's state as the movie reads it: faction, origin, style,
/// species, gender, game mode and page.
fn state(p: &Picks) -> Vec<Value> {
    vec![
        n(p.faction),
        n(origin_id(p.origin)),
        n(style_id(p.style)),
        n(p.background),
        n(p.gender),
        n(p.mode),
        n(p.page),
    ]
}

/// What is wrong with a name, as an entry of the creator's string table:
/// the rules its messages state. `None` for a good one.
fn name_fault(name: &str) -> Option<u64> {
    let letters: Vec<char> = name.chars().collect();
    let count = |c: char| letters.iter().filter(|x| **x == c).count();
    let edge = |c: Option<&char>| matches!(c, Some('-' | '\''));
    if letters.len() < 3 {
        Some(0x85)
    } else if letters.len() > 15 {
        Some(0x86)
    } else if !letters
        .iter()
        .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | ' '))
    {
        Some(0x84)
    } else if edge(letters.first()) || edge(letters.last()) {
        Some(0x81)
    } else if count('-') > 1 {
        Some(0x82)
    } else if count('\'') > 1 {
        Some(0x83)
    } else if count(' ') > 1 {
        Some(0x1ad)
    } else if name.split(' ').any(|part| part.chars().count() < 3) {
        Some(0x1ae)
    } else if letters.windows(3).any(|w| {
        w[0].to_lowercase().eq(w[1].to_lowercase()) && w[1].to_lowercase().eq(w[2].to_lowercase())
    }) {
        Some(0x93)
    } else {
        None
    }
}

/// Tells the player what is wrong with the name they typed, in the movie's
/// own dialog.
fn name_error(overlay: Option<&Overlay>, fault: u64) {
    eprintln!("character creator: name refused: {}", text(fault));
    let Some(overlay) = overlay else { return };
    // Title, message, then each button: text, command, how many values go
    // with it; then modal, and whether closing presses the last button.
    // The dialogs answer with their number: the movie's own function, not an
    // event, opens one.
    overlay.thread.invoke_function(
        "displayErrorDialog",
        vec![
            s("loc:311:dialog"),
            s(text(fault)),
            s(text(0x1aa)),
            s("ccsNameErrorRead"),
            n(0),
            s(""),
            s(""),
            n(0),
            Value::Bool(true),
            Value::Bool(false),
        ],
    );
}

/// A name from the chosen species' and gender's own generator.
fn species_name_roll() -> Option<String> {
    static READ: Mutex<Option<HashMap<u64, swtor_world::names::Generator>>> = Mutex::new(None);
    let p = picks();
    let row = backgrounds(p.origin)
        .into_iter()
        .find(|b| b.id == p.background)?;
    let id = row.names[usize::from(p.gender == FEMALE)];
    if id == 0 {
        return None;
    }
    let cached = READ.lock().ok()?.as_ref().and_then(|m| m.get(&id)).cloned();
    let generator = match cached {
        Some(g) => g,
        None => {
            let g = {
                let source = SOURCE.lock().ok()?;
                let (install, catalog) = source.as_ref()?;
                let (name, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
                if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
                    eprintln!(
                        "character creator: names from {name} ({} for {})",
                        row.species,
                        if p.gender == FEMALE { "her" } else { "him" }
                    );
                }
                swtor_world::names::Generator::read(&fields)
            };
            READ.lock()
                .ok()?
                .get_or_insert_with(HashMap::new)
                .insert(id, g.clone());
            g
        }
    };
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(7, |d| d.as_nanos() as u64);
    // A name the movie takes (3 to 15 letters); a few tries for one.
    (0..16)
        .filter_map(|i| generator.name(seed.wrapping_add(i * 0x9e37_79b9)))
        .find(|n| {
            let c: Vec<char> = n.to_lowercase().chars().collect();
            (3..=15).contains(&c.len()) && !c.windows(3).any(|w| w[0] == w[1] && w[1] == w[2])
        })
}

/// A name in SWTOR's style: two or three syllables, capitalised.
fn random_name() -> String {
    const START: [&str; 18] = [
        "Ka", "Ve", "Tho", "Ri", "Sa", "Dar", "Ze", "Mo", "Ny", "Ar", "Jas", "Ke", "Lu", "Vo",
        "Ta", "Xa", "Re", "Qu",
    ];
    const MID: [&str; 12] = [
        "ra", "le", "vi", "do", "ne", "sha", "ri", "ka", "ta", "lo", "mi", "ve",
    ];
    const END: [&str; 12] = [
        "n", "th", "x", "ra", "s", "k", "l", "ne", "r", "ya", "vik", "an",
    ];
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(7, |d| d.as_nanos() as u64);
    let mut x = seed | 1;
    let mut next = |m: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % m as u64) as usize
    };
    let mut name = START[next(START.len())].to_string();
    if next(2) == 0 {
        name.push_str(MID[next(MID.len())]);
    }
    name.push_str(END[next(END.len())]);
    name
}

/// Decides, at the top of `main`, whether this run is the creator
/// (`OPENHERO_CHARCREATE=1`, as Create on character select restarts):
/// the preview needs an area's install, so it loads the shown character's
/// ship, far above which the creator's studio stands.
pub(crate) fn prepare(_ship: &str) -> bool {
    let on = viewer::run_env::var("OPENHERO_CHARCREATE").is_ok_and(|v| v.trim() == "1");
    if !on {
        return false;
    }
    // SWTOR's own front end: the backdrops and stages the creator
    // films are placed in it (`char_create_backdrop`, `faction_select`).
    viewer::run_env::set("OPENHERO_AREA", FRONT_END_AREA);
    // The creator dresses its own character; the area need not bring one.
    viewer::run_env::set("OPENHERO_PLAYER", "none");
    viewer::run_env::remove("OPENHERO_STORY");
    activate();
    flash_hud::use_root(flash_hud::CHARACTER_CREATE_ROOT);
    eprintln!("character creator: SWTOR's creator");
    true
}

/// The movie's commands, for [`act`].
static INBOX: Mutex<Vec<(String, Vec<Value>)>> = Mutex::new(Vec::new());

/// Called by the HUD's command loop with each command it does not know.
pub(crate) fn take_command(name: &str, args: &[Value]) -> bool {
    if !active() {
        return false;
    }
    if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
        eprintln!("character creator: movie sends {name} {args:?}");
    }
    let ours = name.starts_with("ccs") || name.starts_with("cmdSet") || name.starts_with("cmdFr");
    if ours && let Ok(mut inbox) = INBOX.lock() {
        inbox.push((name.to_string(), args.to_vec()));
    }
    ours
}

/// Asks for the creator screen once, so the preview is built as soon as
/// the area is in.
pub(crate) fn open(mut commands: Commands, mut seen: Local<u32>) {
    if active() && new_session(&mut seen) {
        commands.insert_resource(creator::CreatorRequest);
    }
}

/// The body type for a gender, keeping the build (slim to heavy) chosen.
fn body_for(gender: u32, build: usize) -> usize {
    let base = if gender == FEMALE { 0 } else { 4 };
    base + build.min(3)
}

/// The sliders the Customize page shows for the draft: the body type, then
/// each part the species has options for.
fn sliders(model: &swtor_world::creator::Creator) -> Vec<Slider> {
    let mut out = vec![Slider {
        index: 0,
        label: "BODY TYPE".into(),
        value: (model.body % 4) as u32 + 1,
        ticks: 4,
        locked: false,
    }];
    for (i, part) in PARTS.iter().enumerate() {
        let count = model.part_count(*part);
        // Implants are only for cyborgs, as SWTOR offers them.
        let cyborg = picks_cyborg();
        if count < 2 || (*part == Part::Cybernetics && !cyborg) {
            continue;
        }
        out.push(Slider {
            index: i as u32 + 1,
            label: part.label_for(model.species_now()).to_uppercase(),
            value: model.pick(*part) as u32 + 1,
            ticks: count as u32,
            locked: false,
        });
    }
    out
}

/// The slider record for the movie's picks: the species row's, for the
/// gender chosen.
fn pcs_for(p: &Picks) -> Option<u64> {
    let b = backgrounds(p.origin)
        .into_iter()
        .find(|b| b.id == p.background)?;
    let id = b.pcs[usize::from(p.gender == FEMALE)];
    (id != 0).then_some(id)
}

/// The Customize page's sliders for a draft on SWTOR's slider record, with
/// the record's own names (a Twi'lek's hair is "Lekku").
fn draft_sliders(d: &Draft, locked: &[String]) -> Vec<Slider> {
    d.sliders()
        .iter()
        .enumerate()
        .map(|(i, sl)| {
            let label = match sl.slot.as_str() {
                "body" => text(0x12),
                slot => d
                    .sliders
                    .names
                    .get(slot)
                    .and_then(|id| string(*id))
                    .unwrap_or_else(|| slot.to_string()),
            };
            Slider {
                index: i as u32,
                label: label.to_uppercase(),
                value: sl.pick as u32 + 1,
                ticks: sl.count as u32,
                locked: locked.contains(&sl.slot),
            }
        })
        .collect()
}

/// Dresses the preview in the draft's look and the outfit being shown.
fn show(screen: &mut creator::CreatorScreen, d: &Draft, now: f32) {
    let female = d.body().is_some_and(|b| b.code.starts_with("bf"));
    let gear = screen
        .model
        .outfits
        .get(screen.model.outfit)
        .map(|o| {
            if female {
                o.female.clone()
            } else {
                o.male.clone()
            }
        })
        .unwrap_or_default();
    let record = d.record(&gear);
    if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
        eprintln!(
            "character creator: dressing {:?} in {} slot(s)",
            record.body,
            record.slots.len()
        );
    }
    screen.record_override = Some(record);
    screen.touch(now);
}

fn picks_cyborg() -> bool {
    let p = picks();
    backgrounds(p.origin)
        .iter()
        .find(|b| b.id == p.background)
        .is_some_and(|b| b.species == "cyborg")
}

/// Brings the model in line with the movie's picks: gender (as the body
/// type), species, implants for a cyborg. Answers whether anything
/// changed.
fn apply_picks(model: &mut swtor_world::creator::Creator, p: &Picks) -> bool {
    let mut changed = false;
    let female = model.body < 4;
    if female != (p.gender == FEMALE) {
        model.set_body(body_for(p.gender, model.body % 4));
        changed = true;
    }
    if let Some(b) = backgrounds(p.origin).iter().find(|b| b.id == p.background) {
        let (species, cyborg) = species_of(&b.species);
        if species != model.species {
            model.set_species(species);
            changed = true;
        }
        let implants = model.pick(Part::Cybernetics) > 0;
        if cyborg != implants {
            model.set_pick(Part::Cybernetics, usize::from(cyborg));
            changed = true;
        }
    }
    changed
}

/// Acts on the movie's commands: turns pages, applies picks to the draft,
/// moves the sliders, randomises, and on Play saves and starts the new
/// character.
#[allow(clippy::too_many_arguments)]
pub(crate) fn act(
    mut game: ResMut<Game>,
    overlay: Option<Res<Overlay>>,
    mut screen: Option<ResMut<creator::CreatorScreen>>,
    time: Res<Time>,
    mut synced: Local<Option<(u32, u32, u32, usize, usize)>>,
    mut faces: Local<Option<(u64, Draft)>>,
    mut commands: Commands,
    mut audio: ResMut<Assets<AudioSource>>,
    mut voice: Local<Option<Entity>>,
    mut seen: Local<u32>,
    mut locked: Local<Vec<String>>,
) {
    if !active() {
        return;
    }
    if new_session(&mut seen) {
        (*synced, *faces, *voice) = (None, None, None);
        locked.clear();
    }
    let inbox: Vec<(String, Vec<Value>)> = INBOX
        .lock()
        .map(|mut i| std::mem::take(&mut *i))
        .unwrap_or_default();
    let now = time.elapsed_secs();
    let mut refresh = false;
    for (name, args) in inbox {
        let first = number(args.first());
        match name.as_str() {
            // The first page would choose between the campaign, a Boosted
            // Start and the Venture modes. Only the campaign is offered, so
            // the creator opens on the second.
            "ccsGuiOnIsReady" => go_to(overlay.as_deref(), ALLEGIANCE),
            // Next (true) or Back; Back on the first page is Exit.
            "ccsUpdateState" => {
                let page = picks().page;
                if first == Some(1.0) {
                    go_to(overlay.as_deref(), (page + 1).min(CUSTOMIZE));
                } else if page <= ALLEGIANCE {
                    commands.queue(|world: &mut World| crate::charselect::creator_to_select(world));
                } else {
                    go_to(overlay.as_deref(), page - 1);
                }
            }
            // A slider's padlock: the slider, then whether it is locked.
            "ccsSliderLockChanged" => {
                let (Some(index), Some((_, d))) = (first, faces.as_ref()) else {
                    continue;
                };
                if let Some(sl) = d.sliders().get(index as usize) {
                    locked.retain(|slot| *slot != sl.slot);
                    if number(args.get(1)) == Some(1.0) {
                        locked.push(sl.slot.clone());
                    }
                    // The movie already shows it; the list is not sent again.
                    with_picks(|p| p.sliders = draft_sliders(d, &locked));
                }
            }
            "ccsRequestCancel" => {
                commands.queue(|world: &mut World| crate::charselect::creator_to_select(world));
            }
            // A slider moved: the value (from 1), then the slider.
            "cmdFrSliderChanged" | "ccsSliderChanged" | "ccsBodyTypeSliderChanged" => {
                let (value, index) = match name.as_str() {
                    "ccsBodyTypeSliderChanged" => (first, Some(0.0)),
                    _ => (first, number(args.get(1))),
                };
                let (Some(value), Some(index), Some(screen)) =
                    (value, index, screen.as_deref_mut())
                else {
                    continue;
                };
                let pick = (value as usize).saturating_sub(1);
                if let Some((_, d)) = faces.as_mut() {
                    // SWTOR's sliders: the movie's index is the place in
                    // the list it was given.
                    if let Some(sl) = d.sliders().get(index as usize) {
                        d.set(&sl.slot.clone(), pick);
                    }
                    show(screen, d, now);
                } else if index as usize == 0 {
                    screen.model.set_body(body_for(picks().gender, pick));
                } else if let Some(part) = PARTS.get(index as usize - 1) {
                    screen.model.set_pick(*part, pick);
                }
                screen.touch(now);
                refresh = true;
            }
            "ccsCustomRandom" => {
                if let (Some(screen), Some((_, d))) = (screen.as_deref_mut(), faces.as_mut()) {
                    d.reseed(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(7, |t| t.as_nanos() as u64),
                    );
                    let kept: Vec<_> = d
                        .sliders()
                        .into_iter()
                        .filter(|sl| locked.contains(&sl.slot))
                        .collect();
                    d.randomise();
                    for sl in kept {
                        d.set(&sl.slot, sl.pick);
                    }
                    show(screen, d, now);
                    refresh = true;
                } else if let Some(screen) = screen.as_deref_mut() {
                    screen.model.randomise();
                    let p = picks();
                    apply_picks(&mut screen.model, &p);
                    screen.touch(now);
                    refresh = true;
                }
            }
            // The movie says how far: 0.3 a click of the arrows, 0.05 a
            // frame while the character is dragged (`ROTATE_SPEED`).
            "ccsRotate" => {
                let by = first.unwrap_or(0.0) as f32;
                TURN.store_f32((TURN.load_f32() + by).rem_euclid(std::f32::consts::TAU));
                if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
                    eprintln!(
                        "character creator: turned by {by}, now {:.2} rad",
                        TURN.load_f32()
                    );
                }
            }
            "ccsZoomIn" | "ccsZoomOut" => ZOOM.store(name == "ccsZoomIn", Ordering::Relaxed),
            // Play Voice: one of the class's lines in the chosen gender's
            // voice, from `cnv.misc.system.ccs_lines`.
            "ccsPlaySoundSample" => {
                if let Some(old) = voice.take() {
                    commands.entity(old).try_despawn();
                }
                match voice_sample(&picks()) {
                    Some((line, ogg)) => {
                        eprintln!("character creator: voice {line}");
                        let source = audio.add(AudioSource { bytes: ogg.into() });
                        *voice = Some(
                            commands
                                .spawn((AudioPlayer::new(source), PlaybackSettings::DESPAWN))
                                .id(),
                        );
                    }
                    None => game.log.push("character creator: no voice sample".into()),
                }
            }
            "ccsCheckAndPlay" => {
                let name = match args.first() {
                    Some(Value::String(s)) => s.trim().to_string(),
                    _ => String::new(),
                };
                if let Some(fault) = name_fault(&name) {
                    name_error(overlay.as_deref(), fault);
                    continue;
                }
                if crate::charselect::name_taken(&name) {
                    name_error(overlay.as_deref(), 0x87);
                    continue;
                }
                let Some(screen) = screen.as_deref() else {
                    continue;
                };
                let p = picks();
                let class = ORIGINS[p.origin].key;
                let look = match faces.as_ref() {
                    Some((_, d)) => screen
                        .record_override
                        .clone()
                        .unwrap_or_else(|| d.record(&[])),
                    None => screen.model.record(),
                }
                .write();
                // The new character is listed now; the class's opening
                // crawl plays before their game starts, as in SWTOR.
                match crate::charselect::create_toon(
                    &name,
                    class,
                    STYLES[p.style].key,
                    p.mode,
                    &look,
                ) {
                    Ok(id) => {
                        if let Ok(mut c) = CRAWL.lock() {
                            *c = Some((id, class));
                        }
                    }
                    Err(e) => game.log.push(format!("character creator: {e}")),
                }
            }
            _ => {}
        }
    }
    // Picks made in the movie (gender, species, origin, style) reach the
    // draft.
    if let Some(screen) = screen.as_deref_mut() {
        let p = picks();
        let key = (p.gender, p.background, p.page, p.origin, p.style);
        if *synced != Some(key) {
            let turned = synced.is_none_or(|k| k.2 != p.page);
            *synced = Some(key);
            if apply_picks(&mut screen.model, &p) {
                screen.touch(now);
            }
            if dress_for(&mut screen.model, &mut game, &p) {
                screen.touch(now);
            }
            // SWTOR's own sliders for this origin, species and gender: a
            // new draft when the record changes, keeping the build.
            let want = pcs_for(&p);
            if want != faces.as_ref().map(|(id, _)| *id) {
                let build = faces.as_ref().map(|(_, d)| d.body);
                *faces = want.and_then(|id| pcs_sliders(id).map(|s| (id, Draft::new(s))));
                if let Some((_, d)) = faces.as_mut() {
                    if let Some(build) = build {
                        d.set("body", build);
                    }
                    // A new face each time, as SWTOR shows one.
                    d.reseed(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(7, |t| t.as_nanos() as u64),
                    );
                    d.randomise();
                }
            }
            if let Some((_, d)) = faces.as_ref() {
                show(screen, d, now);
            }
            // Each page starts with the character on its mark's facing.
            // The zoom stays as it is: only Customize films it, and the
            // movie's zoom button keeps its own state across pages.
            if turned {
                TURN.store_f32(0.0);
            }
            screen.model.view = if p.page == CUSTOMIZE {
                View::Face
            } else {
                View::Body
            };
            screen.hidden = p.page < ORIGIN;
            refresh = true;
        }
        // Without SWTOR's stages, the character faces the camera, turned
        // only by the movie's rotate buttons.
        if screen.shot.is_none() {
            game.facing = (screen.yaw + std::f32::consts::PI + TURN.load_f32())
                .rem_euclid(std::f32::consts::TAU);
        }
        let now_sliders = match faces.as_ref() {
            Some((_, d)) => draft_sliders(d, &locked),
            None => sliders(&screen.model),
        };
        if now_sliders != p.sliders {
            with_picks(|p| p.sliders = now_sliders);
            refresh = true;
        }
        if refresh
            && p.page == CUSTOMIZE
            && let Some(overlay) = overlay.as_deref()
        {
            overlay.thread.invoke("ccsSetSliders", vec![]);
        }
    }
}

/// Dresses the draft in its origin's preview gear and its style's weapon,
/// as SWTOR shows a class. Answers whether anything changed.
fn dress_for(model: &mut swtor_world::creator::Creator, game: &mut Game, p: &Picks) -> bool {
    let mut changed = false;
    let origin = ORIGINS[p.origin].key;
    let label = format!("{origin} preview gear");
    if let Some(slots) = data().gear.get(origin).filter(|s| !s.is_empty()) {
        let at = match model.outfits.iter().position(|o| o.label == label) {
            Some(at) => at,
            None => {
                model
                    .outfits
                    .push(swtor_world::creator::Outfit::from_appearance(&label, slots));
                model.outfits.len() - 1
            }
        };
        if model.outfit != at {
            model.outfit = at;
            changed = true;
        }
    }
    let style = STYLES[p.style].key;
    // The style's own weapons, the off-hand one when it has one.
    let weapon = data().styles.get(style).and_then(|s| {
        let main = s.main?;
        Some(match s.off {
            Some(off) => format!("item:{main}+{off}"),
            None => format!("item:{main}"),
        })
    });
    // Customize shows them with empty hands and nothing on their back.
    let weapon = if p.page == CUSTOMIZE {
        Some("none".to_string())
    } else {
        weapon
    };
    if weapon.is_some() && game.player_weapons != weapon {
        game.player_weapons = weapon;
        changed = true;
    }
    changed
}

/// SWTOR's front-end area, "Character Selection": the class ships' rooms,
/// and the creator's backdrops and stages.
pub(crate) const FRONT_END_AREA: &str = "livecontent/systemgenerated/3758002374";

/// The creator's stages (`ccsStagesPrototype`, level 1): the faction page's,
/// and the Origin and Customize stage of each faction.
struct Stages {
    /// Whether they stand where the front-end area places them (else
    /// anchored at the studio, each moved to the preview).
    in_place: bool,
    faction: Option<WorldStage>,
    main: [Option<WorldStage>; 2],
}

/// Whether the creator's stages stand in the front end's own rooms, rather
/// than in the empty studio.
pub(crate) fn stage_in_place() -> bool {
    stages().in_place
}

fn stages() -> &'static Stages {
    static STAGES: OnceLock<Stages> = OnceLock::new();
    STAGES.get_or_init(|| {
        data();
        // Where the front end places them; else anchored at the studio.
        let placed = SOURCE
            .lock()
            .ok()
            .and_then(|s| {
                s.as_ref().and_then(|(install, _)| {
                    swtor_world::cutscene::area_stages(install, FRONT_END_AREA).ok()
                })
            })
            .unwrap_or_default();
        let read = |name: &str| -> Option<WorldStage> {
            let source = SOURCE.lock().ok()?;
            let (install, catalog) = source.as_ref()?;
            let (fqn, stage) = catalog.stage(install, name)?;
            if let Some(at) = placed.iter().find(|p| p.fqn.eq_ignore_ascii_case(name)) {
                return Some(WorldStage::from_placed(at, stage));
            }
            Some(WorldStage::anchored_at(
                fqn,
                stage,
                ActorPose {
                    position: creator::STUDIO_ORIGIN.to_array(),
                    facing: [0.0, 0.0, 1.0],
                },
            ))
        };
        let in_place = placed
            .iter()
            .any(|p| p.fqn.starts_with("stg.charselect.create_grey_backdrop"));
        eprintln!(
            "character creator: {} placed stage(s) in the front end",
            placed.len()
        );
        Stages {
            in_place,
            faction: read("stg.charselect.create_grey_backdrop"),
            main: [
                read("stg.charselect.create_grey_backdrop_republic"),
                read("stg.charselect.create_grey_backdrop_imperial"),
            ],
        }
    })
}

/// A stage moved so an actor mark stands where the preview does.
fn at_studio(stage: &WorldStage, mark: &str) -> Option<WorldStage> {
    if stages().in_place {
        return Some(stage.clone());
    }
    let at = stage.actor_pose(mark)?.position;
    let studio = creator::STUDIO_ORIGIN.to_array();
    let mut moved = stage.clone();
    for i in 0..3 {
        moved.origin[i] += studio[i] - at[i];
    }
    Some(moved)
}

/// What a page films: the camera, where the character faces, and how long the
/// camera takes to get there (`ccsStageDetail` `PosLerpTime`, `FovLerpTime`).
#[derive(Clone, Copy, Debug)]
struct PageShot {
    shot: CameraShot,
    facing: Option<[f32; 3]>,
    /// Where the character stands: the page's mark.
    stand: Option<Vec3>,
    move_time: f32,
    fov_time: f32,
}

/// The camera mark for a page: the faction page's own, Origin's CAM1 on the
/// gender's mark, and on Customize CAM2 (him) or CAM5 (her) zoomed out,
/// CAM3 or CAM4 zoomed in.
fn page_shot(p: &Picks, zoomed: bool) -> Option<PageShot> {
    let female = p.gender == FEMALE;
    let (stage, mark, camera, move_time) = match p.page {
        GAME_MODE | ALLEGIANCE => (stages().faction.as_ref()?, "PC1", "CAM1", 1.45),
        CUSTOMIZE => {
            let stage = stages().main[usize::from(p.faction == EMPIRE)].as_ref()?;
            let camera = match (female, zoomed) {
                (false, false) => "CAM2",
                (true, false) => "CAM5",
                (false, true) => "CAM3",
                (true, true) => "CAM4",
            };
            (stage, if female { "NPC4" } else { "NPC3" }, camera, 0.25)
        }
        _ => {
            let stage = stages().main[usize::from(p.faction == EMPIRE)].as_ref()?;
            (stage, if female { "NPC2" } else { "NPC1" }, "CAM1", 0.25)
        }
    };
    let stage = at_studio(stage, mark)?;
    let shot = stage.camera_shot(camera)?;
    let numbers = stage
        .stage
        .camera(camera)
        .map(|m| m.numbers.clone())
        .unwrap_or_default();
    if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
        eprintln!(
            "character creator: page {} films {camera} on {mark}: eye {:?}, look {:?}, fov {}, depth of field {numbers:?}",
            p.page, shot.eye, shot.rotation, shot.fov_degrees
        );
    }
    let pose = stage.actor_pose(mark);
    let facing = (p.page >= ORIGIN).then(|| pose.map(|a| a.facing)).flatten();
    let stand = pose.map(|a| Vec3::from(a.position));
    Some(PageShot {
        shot,
        facing,
        stand,
        move_time,
        fov_time: 1.325,
    })
}

/// The camera gliding from one mark to the next.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    from: CameraShot,
    to: PageShot,
    started: f32,
}

impl Glide {
    fn at(&self, now: f32) -> CameraShot {
        let t = now - self.started;
        let moved = self
            .from
            .lerp(self.to.shot, t / self.to.move_time.max(0.01));
        let zoomed = self.from.lerp(self.to.shot, t / self.to.fov_time.max(0.01));
        CameraShot {
            fov_degrees: zoomed.fov_degrees,
            ..moved
        }
    }
}

/// The way a character faces, as the game's facing angle.
fn facing_angle(dir: [f32; 3]) -> f32 {
    dir[0].atan2(-dir[2])
}

/// Films the creator from SWTOR's stage marks: a glide to each page's (and
/// each gender's and zoom's) camera, with its depth of field, the character
/// on the mark's facing and turned by the movie's rotate buttons.
#[allow(clippy::too_many_arguments)]
/// The quad [`scene_tint`] multiplies the scene with.
#[derive(Component)]
pub(crate) struct SceneTint;

/// Multiplies the 3D frame by the movie's own multiply shapes, as Scaleform
/// drawn over the game's frame does: hovering a faction on the Allegiance
/// page fades in a full-screen blue or red at half strength
/// (`mc_factionSelect.screenTint`), which darkens the other side. A quad
/// just in front of the camera, blended `Multiply`, stands in for it; the
/// movie's factor is in gamma space, as Bevy's sRGB colour is.
#[allow(clippy::type_complexity)]
pub(crate) fn scene_tint(
    mut commands: Commands,
    cameras: Query<Entity, With<MainCamera>>,
    mut quads: Query<(&MeshMaterial3d<StandardMaterial>, &mut Visibility), With<SceneTint>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !active() {
        return;
    }
    let factor = flash_hud::multiply_tint();
    let Ok((material, mut shown)) = quads.single_mut() else {
        let Ok(camera) = cameras.single() else { return };
        let quad = commands
            .spawn((
                Mesh3d(meshes.add(Rectangle::new(4.0, 4.0))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: Color::WHITE,
                    unlit: true,
                    alpha_mode: AlphaMode::Multiply,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                })),
                Transform::from_xyz(0.0, 0.0, -0.25),
                Visibility::Hidden,
                SceneTint,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        commands.entity(camera).add_child(quad);
        return;
    };
    let Some([r, g, b]) = factor else {
        *shown = Visibility::Hidden;
        return;
    };
    *shown = Visibility::Inherited;
    if let Some(mut m) = materials.get_mut(&material.0) {
        m.base_color = Color::srgb(r, g, b);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn film(
    _commands: Commands,
    mut game: ResMut<Game>,
    mut screen: Option<ResMut<creator::CreatorScreen>>,
    _cameras: Query<Entity, With<MainCamera>>,
    time: Res<Time>,
    mut glide: Local<Option<Glide>>,
    mut aimed: Local<Option<(u32, u32, u32, bool)>>,
    mut logged_facing: Local<Option<usize>>,
    mut seen: Local<u32>,
    mut turned: Local<f32>,
) {
    let (true, Some(screen)) = (active(), screen.as_deref_mut()) else {
        return;
    };
    if new_session(&mut seen) {
        (*glide, *aimed, *logged_facing) = (None, None, None);
        *turned = 0.0;
    }
    *turned = ease_turn(*turned, TURN.load_f32(), time.delta_secs());
    let p = picks();
    let now = time.elapsed_secs();
    let view = ZOOM.load(Ordering::Relaxed);
    let key = (p.page, p.gender, p.faction, view);
    if *aimed != Some(key)
        && let Some(target) = page_shot(&p, view)
    {
        *aimed = Some(key);
        let from = glide.map_or(target.shot, |g| g.at(now));
        *glide = Some(Glide {
            from,
            to: target,
            started: now,
        });
    }
    if let Some(g) = glide.as_ref() {
        let shot = g.at(now);
        if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
            let since = now - g.started;
            if since <= 2.0 && (since * 4.0).floor() != ((since - time.delta_secs()) * 4.0).floor()
            {
                eprintln!(
                    "character creator: glide {since:.2} s: fov {:.1}, eye {:?}",
                    shot.fov_degrees, shot.eye
                );
            }
        }
        let turn = viewer::model::bevy_turn(shot.rotation);
        screen.stand = g.to.stand.filter(|_| stages().in_place);
        screen.shot = Some((
            Transform::from_translation(Vec3::from(shot.eye)).with_rotation(turn),
            shot.fov_degrees,
        ));
        if let Some(facing) = g.to.facing {
            game.facing =
                (facing_angle(facing) + style_turn(&p) + *turned).rem_euclid(std::f32::consts::TAU);
            if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() && *logged_facing != Some(p.style) {
                *logged_facing = Some(p.style);
                let to_camera = g.to.stand.map(|at| Vec3::from(g.to.shot.eye) - at);
                eprintln!(
                    "character creator: {} faces {:.0} deg (mark {:.0}, style {:.0}); camera lies at {:?} deg",
                    STYLES[p.style].key,
                    game.facing.to_degrees(),
                    facing_angle(facing).to_degrees(),
                    style_turn(&p).to_degrees(),
                    to_camera.map(|d| facing_angle(d.to_array()).to_degrees().round())
                );
            }
        }
    }
}

/// The turn drawn this frame on its way from `shown` to `asked`, the short
/// way round. The movie turns the character 30 times a second in steps, and
/// this spreads each step over the frames drawn between them. The rate is
/// ours: it trails a steady turn by a twentieth of a second.
fn ease_turn(shown: f32, asked: f32, dt: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    const RATE: f32 = 20.0;
    let left = (asked - shown + PI).rem_euclid(TAU) - PI;
    (shown + left * (1.0 - (-RATE * dt).exp())).rem_euclid(TAU)
}

/// How far the Origin page turns the character from the camera for its
/// style (`ccsCharacterRotation`, 40° to 130°), toward the screen's right:
/// SWTOR's Operative (40°) aims his rifle that way.
fn style_turn(p: &Picks) -> f32 {
    if p.page != ORIGIN {
        return 0.0;
    }
    data()
        .styles
        .get(STYLES[p.style].key)
        .and_then(|s| s.rotation)
        .map_or(0.0, |d| -d.to_radians() * turn_sign())
}

/// Which way a positive style turn goes (`OPENHERO_CCS_TURN_SIGN=-1` to
/// compare).
fn turn_sign() -> f32 {
    std::env::var("OPENHERO_CCS_TURN_SIGN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0)
}

/// Whether Customize is zoomed in (the movie's zoom button and wheel).
static ZOOM: AtomicBool = AtomicBool::new(false);

/// How far the movie's rotate buttons have turned the character, radians.
struct TurnCell(std::sync::atomic::AtomicU32);
impl TurnCell {
    fn load_f32(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    fn store_f32(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
}
static TURN: TurnCell = TurnCell(std::sync::atomic::AtomicU32::new(0));

/// One of the creator's voice lines (`cnv.misc.system.ccs_lines`: five per
/// class, for a man and a woman), as Ogg, picked at random.
fn voice_sample(p: &Picks) -> Option<(String, Vec<u8>)> {
    let suffix = format!(
        "_{}_{}.wem",
        ORIGINS[p.origin].key,
        if p.gender == FEMALE { "f" } else { "m" }
    );
    let (name, wem) = {
        let source = SOURCE.lock().ok()?;
        let (install, _) = source.as_ref()?;
        let bank = install
            .read(&fmt_swtor::cnv::voice_bank_path(
                "en-us",
                "cnv.misc.system.ccs_lines",
            ))?
            .ok()?;
        let sounds = fmt_swtor::acb::read(&bank).ok()?;
        let lines: Vec<_> = sounds
            .iter()
            .filter(|s| s.name.ends_with(&suffix))
            .collect();
        let roll = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        let line = lines.get(roll % lines.len().max(1))?;
        (line.name.to_string(), line.bytes.to_vec())
    };
    Some((name, fmt_swtor::wwise::to_ogg(&wem).ok()?))
}

/// Shows a page of the movie.
fn go_to(overlay: Option<&Overlay>, page: u32) {
    let mut p = picks();
    p.page = page;
    with_picks(|q| q.page = page);
    if let Some(overlay) = overlay {
        overlay.thread.invoke("ccsUpdateCCState", state(&p));
    }
}

/// The mouse wheel over the character (not over the movie's own lists) goes
/// to the movie too, which zooms Customize's camera with it.
pub(crate) fn wheel(
    overlay: Option<Res<Overlay>>,
    game: Option<Res<crate::Game>>,
    scroll: Res<bevy::input::mouse::AccumulatedMouseScroll>,
) {
    let Some(overlay) = overlay else { return };
    if !active() || scroll.delta.y == 0.0 || game.is_some_and(|g| g.hud_pointer) {
        return;
    }
    overlay
        .thread
        .mouse(flash_hud::Mouse::Wheel(f64::from(scroll.delta.y)));
}

/// Passes the keyboard to the movie while the creator is open, so a name
/// can be typed into its name field.
pub(crate) fn typing(
    overlay: Option<Res<Overlay>>,
    mut typed: MessageReader<bevy::input::keyboard::KeyboardInput>,
) {
    use bevy::input::ButtonState;
    use bevy::input::keyboard::Key;
    let Some(overlay) = overlay.filter(|_| active()) else {
        typed.clear();
        return;
    };
    for input in typed.read() {
        if input.state != ButtonState::Pressed {
            continue;
        }
        let typing = match &input.logical_key {
            Key::Backspace => Some(flash_hud::Typing::Backspace),
            Key::Delete => Some(flash_hud::Typing::Delete),
            Key::ArrowLeft => Some(flash_hud::Typing::Left),
            Key::ArrowRight => Some(flash_hud::Typing::Right),
            Key::Enter => Some(flash_hud::Typing::Enter),
            Key::Space => Some(flash_hud::Typing::Char(' ')),
            Key::Character(text) => {
                for c in text.chars().filter(|c| !c.is_control()) {
                    overlay.thread.type_text(flash_hud::Typing::Char(c));
                }
                None
            }
            _ => None,
        };
        if let Some(typing) = typing {
            overlay.thread.type_text(typing);
        }
    }
}

/// `OPENHERO_CCS_SCRIPT`: steps for a run with no one at it, separated by
/// `;`: `wait:<seconds>`, `click:<x>,<y>` (as shares of the HUD's width and
/// height), `type:<text>`, `back:<n>` (Backspace n times), `shot:<file.png>`
/// and `quit`. It starts once the preview is
/// built, and how the creator is checked headless.
pub(crate) fn script(
    mut commands: Commands,
    overlay: Option<Res<Overlay>>,
    screen: Option<Res<creator::CreatorScreen>>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
    mut state: Local<(usize, f32, bool)>,
    mut drag: Local<Option<(f64, f64, f64, f64, usize, usize)>>,
) {
    let Ok(text) = std::env::var("OPENHERO_CCS_SCRIPT") else {
        return;
    };
    let (Some(overlay), Some(_)) = (overlay, screen) else {
        return;
    };
    let now = time.elapsed_secs();
    // A drag in progress moves on a step each frame, then lets go.
    if let Some((x0, y0, x1, y1, frames, done)) = *drag {
        let t = (done + 1) as f64 / frames as f64;
        let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
        if done + 1 >= frames {
            overlay
                .thread
                .mouse(flash_hud::Mouse::Up { x, y, right: false });
            *drag = None;
        } else {
            *drag = Some((x0, y0, x1, y1, frames, done + 1));
        }
        return;
    }
    let (step, until, started) = &mut *state;
    if !*started {
        *started = true;
        *until = now + 2.0;
        eprintln!(
            "character creator script: HUD {}x{}",
            overlay.size.0, overlay.size.1
        );
    }
    if now < *until {
        return;
    }
    let steps: Vec<&str> = text
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let Some(cmd) = steps.get(*step) else { return };
    *step += 1;
    let (verb, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
    eprintln!("character creator script: {cmd}");
    match verb {
        "wait" => *until = now + arg.parse::<f32>().unwrap_or(1.0),
        // `wheel:up` or `wheel:down`: the mouse wheel over the character.
        "wheel" => overlay
            .thread
            .mouse(flash_hud::Mouse::Wheel(if arg == "up" {
                1.0
            } else {
                -1.0
            })),
        "click" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 2 {
                let (x, y) = (
                    v[0] * f64::from(overlay.size.0),
                    v[1] * f64::from(overlay.size.1),
                );
                overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Down { x, y, right: false });
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Up { x, y, right: false });
            }
            *until = now + 0.5;
        }
        // `drag:x0,y0,x1,y1,frames`: held down at the first point and moved
        // to the second over that many frames, as a hand drags.
        "drag" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 5 {
                let (w, h) = (f64::from(overlay.size.0), f64::from(overlay.size.1));
                let (x0, y0, x1, y1) = (v[0] * w, v[1] * h, v[2] * w, v[3] * h);
                let frames = v[4].max(1.0) as usize;
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Move { x: x0, y: y0 });
                overlay.thread.mouse(flash_hud::Mouse::Down {
                    x: x0,
                    y: y0,
                    right: false,
                });
                *drag = Some((x0, y0, x1, y1, frames, 0));
            }
            *until = now + 0.1;
        }
        "hover" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 2 {
                let (x, y) = (
                    v[0] * f64::from(overlay.size.0),
                    v[1] * f64::from(overlay.size.1),
                );
                overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
            }
            *until = now + 0.5;
        }
        // `movie:<call>,<number>,...`: a call as if the movie made it
        // (`movie:cmdFrSliderChanged,3,0` moves the first slider to 3).
        "movie" => {
            let mut parts = arg.split(',').map(str::trim);
            if let Some(call) = parts.next().filter(|c| !c.is_empty()) {
                let args: Vec<Value> = parts
                    .filter_map(|v| v.parse().ok())
                    .map(Value::Number)
                    .collect();
                answer(call, &args);
                take_command(call, &args);
            }
            *until = now + 0.5;
        }
        // `style:<key>`: a combat style, as its tile would pick it
        // (`style:powertech`).
        "style" => {
            if let Some(i) = STYLES.iter().position(|st| st.key == arg) {
                with_picks(|p| p.style = i);
            }
            *until = now + 0.5;
        }
        // `ask:<call>,<number>,...`: what the host answers the movie's
        // call, logged (`ask:cmdGetRandomName`).
        "ask" => {
            let mut parts = arg.split(',').map(str::trim);
            if let Some(call) = parts.next().filter(|c| !c.is_empty()) {
                let args: Vec<Value> = parts
                    .filter_map(|v| v.parse().ok())
                    .map(Value::Number)
                    .collect();
                eprintln!(
                    "character creator script: {call} answers {:?}",
                    answer(call, &args)
                );
            }
            *until = now + 0.5;
        }
        // `crawl:<origin key>`: the origin's opening crawl, for no saved
        // character (to watch it without making one).
        "crawl" => {
            if let Some(o) = ORIGINS.iter().find(|o| o.key == arg)
                && let Ok(mut c) = CRAWL.lock()
            {
                *c = Some((u32::MAX, o.key));
            }
            *until = now + 0.5;
        }
        // `species:<key>`: the current origin's row for that species, as
        // its tile would pick it (`species:nautolan`).
        "species" => {
            let p = picks();
            if let Some(bg) = backgrounds(p.origin).iter().find(|b| b.species == arg) {
                let args = [Value::Number(f64::from(bg.id))];
                answer("cmdSetBackground", &args);
                take_command("cmdSetBackground", &args);
            }
            *until = now + 0.5;
        }
        "type" => {
            for c in arg.chars() {
                overlay.thread.type_text(flash_hud::Typing::Char(c));
            }
            *until = now + 0.5;
        }
        "back" => {
            for _ in 0..arg.parse::<usize>().unwrap_or(1) {
                overlay.thread.type_text(flash_hud::Typing::Backspace);
            }
            *until = now + 0.5;
        }
        "shot" => {
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(
                    std::path::PathBuf::from(arg),
                ));
            *until = now + 0.25;
        }
        "quit" => {
            exit.write(AppExit::Success);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::creator::BODY_TYPES;

    /// The game's own creator movie on its Customize page: the wheel over the
    /// character and the zoom button each ask for the face camera once.
    #[test]
    #[ignore = "reads the installed game"]
    fn the_wheel_and_the_button_zoom_to_the_face() {
        let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
        activate();
        flash_hud::use_root(flash_hud::CHARACTER_CREATE_ROOT);
        let mut hud = flash_hud::FlashHud::new_root(
            install,
            1280,
            720,
            None,
            flash_hud::CHARACTER_CREATE_ROOT,
        )
        .unwrap();
        fn run(hud: &mut flash_hud::FlashHud, ticks: usize) -> Vec<String> {
            let mut said = vec![];
            for _ in 0..ticks {
                hud.tick(std::time::Duration::from_secs_f32(1.0 / 30.0));
                said.extend(hud.take_commands().into_iter().map(|(name, _)| name));
            }
            said
        }
        let zooms = |said: Vec<String>| -> Vec<String> {
            said.into_iter()
                .filter(|n| n.starts_with("ccsZoom"))
                .collect()
        };
        for _ in 0..20 {
            if run(&mut hud, 15).iter().any(|n| n == "ccsGuiOnIsReady") {
                break;
            }
        }
        for page in [GAME_MODE, ALLEGIANCE, ORIGIN, CUSTOMIZE] {
            with_picks(|p| p.page = page);
            hud.invoke("ccsUpdateCCState", state(&picks()));
            run(&mut hud, 60);
        }
        hud.mouse(flash_hud::Mouse::Move { x: 640.0, y: 360.0 });
        run(&mut hud, 2);
        for (lines, asked) in [(1.0, "ccsZoomIn"), (-1.0, "ccsZoomOut")] {
            hud.mouse(flash_hud::Mouse::Wheel(lines));
            assert_eq!(zooms(run(&mut hud, 3)), [asked], "the wheel by {lines}");
        }
        let button = hud
            .inspect_ui(Some("btnZoom"))
            .into_iter()
            .find(|e| e.path.ends_with("btnZoom"))
            .expect("the zoom button");
        let (x, y) = (
            button.x + button.width / 2.0,
            button.y + button.height / 2.0,
        );
        for asked in ["ccsZoomIn", "ccsZoomOut"] {
            hud.mouse(flash_hud::Mouse::Move { x, y });
            run(&mut hud, 3);
            hud.mouse(flash_hud::Mouse::Down { x, y, right: false });
            run(&mut hud, 3);
            hud.mouse(flash_hud::Mouse::Up { x, y, right: false });
            assert_eq!(zooms(run(&mut hud, 6)), [asked], "the zoom button");
        }
        // Both genders of both factions have a nearer camera to go to.
        for faction in [REPUBLIC, EMPIRE] {
            for gender in [MALE, FEMALE] {
                let mut p = picks();
                (p.page, p.faction, p.gender) = (CUSTOMIZE, faction, gender);
                // How much height the camera sees at the character.
                let seen = |zoomed: bool| {
                    let at = page_shot(&p, zoomed).expect("a camera");
                    let away = Vec3::from(at.shot.eye) - at.stand.unwrap();
                    2.0 * away.with_y(0.0).length() * (at.shot.fov_degrees.to_radians() / 2.0).tan()
                };
                let (near, far) = (seen(true), seen(false));
                assert!(
                    near < 1.2 && far > 1.5,
                    "{faction} {gender}: {near} m, {far} m"
                );
            }
        }
    }

    #[test]
    fn a_dragged_character_never_turns_back() {
        use std::f32::consts::{PI, TAU};
        for fps in [30.0, 60.0, 144.0, 400.0_f32] {
            let (mut asked, mut shown, mut ticks) = (6.0_f32, 6.0_f32, 0.0_f32);
            for frame in 1..(fps * 3.0) as usize {
                // The movie's own step for a drag, 30 times a second.
                while ticks < frame as f32 / fps {
                    asked = (asked + 0.05).rem_euclid(TAU);
                    ticks += 1.0 / 30.0;
                }
                let next = ease_turn(shown, asked, 1.0 / fps);
                let by = (next - shown + PI).rem_euclid(TAU) - PI;
                assert!(by > 0.0 && by < 0.1, "{fps} fps: turned by {by}");
                shown = next;
            }
            let left = (asked - shown + PI).rem_euclid(TAU) - PI;
            assert!(left < 0.13, "{fps} fps: {left} behind");
        }
    }

    #[test]
    fn every_combat_style_is_a_kit_of_its_own_class() {
        for style in &STYLES {
            let (loadout, discipline) = crate::charselect::kit_of_style(style.key)
                .unwrap_or_else(|| panic!("{} has no kit", style.key));
            let li = input::options::LOADOUTS
                .iter()
                .position(|(k, _)| *k == loadout)
                .unwrap();
            let d = input::options::DISCIPLINES[li]
                .iter()
                .find(|d| d.key == discipline)
                .unwrap();
            assert_eq!(d.advanced, style.key);
        }
        // A Jedi Knight who picked Sorcerer fights as an Inquisitor's Sorcerer.
        let (loadout, _) = crate::charselect::kit_of_style("sorcerer").unwrap();
        assert_eq!(loadout, "sith_inquisitor");
    }

    #[test]
    fn a_tech_origin_offers_every_tech_style_its_own_first() {
        let smuggler = ORIGINS.iter().position(|o| o.key == "smuggler").unwrap();
        let list: Vec<&str> = styles_for(smuggler)
            .iter()
            .map(|&i| STYLES[i].key)
            .collect();
        assert_eq!(list.len(), 8);
        assert_eq!(&list[..2], ["gunslinger", "scoundrel"]);
        assert!(list.contains(&"operative") && list.contains(&"mercenary"));
        assert!(!list.contains(&"guardian"));
    }

    #[test]
    fn a_force_origin_offers_the_force_styles() {
        let warrior = ORIGINS
            .iter()
            .position(|o| o.key == "sith_warrior")
            .unwrap();
        let list: Vec<&str> = styles_for(warrior).iter().map(|&i| STYLES[i].key).collect();
        assert_eq!(&list[..2], ["juggernaut", "marauder"]);
        assert_eq!(list.len(), 8);
        assert!(list.contains(&"sage"));
    }

    #[test]
    fn the_state_is_the_seven_values_the_movie_reads() {
        let mut p = Picks::default();
        assert_eq!(
            state(&p),
            [
                n(REPUBLIC),
                n(1),
                n(101),
                n(0),
                n(MALE),
                n(CAMPAIGN),
                n(ALLEGIANCE)
            ]
        );
        p.faction = EMPIRE;
        p.origin = 7;
        p.style = style_by_id(115).unwrap();
        p.background = 40;
        p.mode = EXPERT;
        p.page = CUSTOMIZE;
        assert_eq!(
            state(&p),
            [
                n(EMPIRE),
                n(8),
                n(115),
                n(40),
                n(MALE),
                n(EXPERT),
                n(CUSTOMIZE)
            ]
        );
    }

    #[test]
    fn the_second_faction_button_is_the_empire_s() {
        assert_eq!(
            answer("cmdGetFactionsInfo", &[]),
            Some(Value::List(vec![n(REPUBLIC), n(EMPIRE)]))
        );
    }

    #[test]
    fn only_the_full_campaign_is_offered() {
        let Some(Value::List(modes)) = answer("getsGameDifficultyModes", &[]) else {
            panic!("no modes");
        };
        // The five values the movie reads for each mode, for one mode.
        assert_eq!(modes.len(), 5);
        assert_eq!(modes[0], n(CAMPAIGN));
        assert_eq!(modes[4], Value::Bool(false));
        for mode in [CLASSIC, EXPERT, BOOSTED] {
            answer("cmdSetGameMode", &[n(mode)]);
            assert_eq!(picks().mode, CAMPAIGN);
        }
    }

    #[test]
    fn a_name_keeps_the_creator_s_rules() {
        for good in ["Vekra", "Ka'ra", "Jo-ann", "Ben Kenobi", "Zoë"] {
            assert_eq!(name_fault(good), None, "{good}");
        }
        for (bad, why) in [
            ("", 0x85),
            ("Al", 0x85),
            ("Abcdefghijklmnop", 0x86),
            ("R2d2", 0x84),
            ("'Kara", 0x81),
            ("Kara-", 0x81),
            ("Ka-ra-ka", 0x82),
            ("Ka'ra'ka", 0x83),
            ("Kara Kar Kaa", 0x1ad),
            ("Al Kenobi", 0x1ae),
            ("Kaaara", 0x93),
        ] {
            assert_eq!(name_fault(bad), Some(why), "{bad}");
        }
    }

    #[test]
    fn ids_round_trip() {
        for i in 0..ORIGINS.len() {
            assert_eq!(origin_by_id(origin_id(i)), Some(i));
        }
        for i in 0..STYLES.len() {
            assert_eq!(style_by_id(style_id(i)), Some(i));
        }
        assert_eq!(origin_by_id(0), None);
        assert_eq!(style_by_id(100), None);
    }

    #[test]
    fn a_body_type_keeps_its_build_across_genders() {
        assert_eq!(BODY_TYPES[body_for(MALE, 1)].code, "bmn");
        assert_eq!(BODY_TYPES[body_for(FEMALE, 1)].code, "bfn");
        assert_eq!(BODY_TYPES[body_for(FEMALE, 9)].code, "bfb");
    }

    #[test]
    fn a_random_name_is_one_capitalised_word() {
        let name = random_name();
        assert!(name.len() >= 3, "{name}");
        assert!(name.chars().next().unwrap().is_uppercase());
        assert!(name.chars().all(char::is_alphabetic));
    }
}

/// What the Origin page is showing of a style's script: when it started,
/// and the effects and sounds still to start, by their time.
#[derive(Default)]
pub(crate) struct Showing {
    key: Option<(usize, u32)>,
    /// The body the moves are on: a new one (dressed again) gets them too.
    body: Option<Entity>,
    started: f32,
    events: Vec<(f32, Cue)>,
    /// Every effect cue of the script, to start again on a new body.
    effects: Vec<(f32, Cue)>,
    moves: Vec<Move>,
    /// Active preview `FxInstance` entities spawned for the current style.
    spawned_fx: Vec<Entity>,
}

fn stop_preview_fx(commands: &mut Commands, spawned: &mut Vec<Entity>) {
    for ent in spawned.drain(..) {
        commands
            .entity(ent)
            .try_insert(viewer_bodies::fx::FxStopNow);
    }
}

type Move = (
    String,
    std::sync::Arc<fmt_swtor::jba::Jba>,
    Vec<Option<usize>>,
);

/// Puts the moves on a body: each after the last, a closing idle held.
fn perform(anim: &mut viewer_bodies::CutsceneAnim, moves: &[Move]) {
    anim.clear();
    let last = moves.len().saturating_sub(1);
    for (i, (action, clip, bone_map)) in moves.iter().enumerate() {
        if i == last && action.to_ascii_lowercase().contains("idle") {
            anim.set_posture(clip.clone(), bone_map.clone(), false, &Default::default());
        } else {
            anim.enqueue(viewer_bodies::ActiveGesture::new(
                clip.clone(),
                bone_map.clone(),
                0.0,
                false,
            ));
        }
    }
}

#[derive(Clone)]
enum Cue {
    Fx(String),
    Sound(String),
}

/// Plays a style's preview on the Origin page as SWTOR does
/// (`ccsEppPerGender` → `epp.combat_styles.<style>`): its moves one after
/// another (the stance, the signature move), the last held as the pose; its
/// effects on the character and its sounds (the style's intro) as their
/// steps start.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
/// The unseen point a style preview casts at ([`preview`]).
#[derive(Component)]
pub(crate) struct PreviewTarget;

/// Its effect id: one no unit or cutscene actor uses.
const PREVIEW_TARGET: play::EntityId = play::EntityId(u32::MAX / 2 + 7);

/// How far in front of the character it stands, in metres.
const PREVIEW_REACH: f32 = 5.0;

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview(
    mut commands: Commands,
    screen: Option<Res<creator::CreatorScreen>>,
    mut bodies: Query<(
        Entity,
        &viewer_bodies::Body,
        &mut viewer_bodies::SkinnedBody,
    )>,
    mut gestures: ResMut<viewer_bodies::GestureCache>,
    mut builder: Option<ResMut<viewer_bodies::TestBodyBuilder>>,
    mut sounds: ResMut<viewer_bodies::fx::FxSoundQueue>,
    time: Res<Time>,
    mut showing: Local<Showing>,
    places: Query<&GlobalTransform>,
    mut aims: Query<&mut Transform, With<PreviewTarget>>,
    mut aim: Local<Option<Entity>>,
    mut seen: Local<u32>,
) {
    let (true, Some(screen)) = (active(), screen) else {
        return;
    };
    if new_session(&mut seen) {
        stop_preview_fx(&mut commands, &mut showing.spawned_fx);
        *showing = Showing::default();
        *aim = None;
    }
    let p = picks();
    let now = time.elapsed_secs();
    let Some((entity, _, mut body)) = bodies.iter_mut().find(|(_, b, _)| b.0 == sim::demo::PLAYER)
    else {
        return;
    };
    if p.page != ORIGIN {
        stop_preview_fx(&mut commands, &mut showing.spawned_fx);
        showing.body = None;
        if showing.key.take().is_some() {
            body.cutscene_anim.clear();
            commands
                .entity(entity)
                .remove::<viewer_bodies::DrawnForShow>();
        }
        return;
    }
    let key = (p.style, p.gender);
    if showing.key == Some(key) && showing.body != Some(entity) {
        // Dressed again (a new weapon): the same moves on the new body,
        // from the start, and its effects with them (they were on the old
        // body's bones, which went with it). The sounds have played.
        stop_preview_fx(&mut commands, &mut showing.spawned_fx);
        showing.body = Some(entity);
        commands.entity(entity).insert(viewer_bodies::DrawnForShow);
        perform(&mut body.cutscene_anim, &showing.moves);
        showing.started = now;
        showing.events = showing.effects.clone();
    }
    if showing.key != Some(key) {
        stop_preview_fx(&mut commands, &mut showing.spawned_fx);
        showing.body = Some(entity);
        showing.key = Some(key);
        showing.started = now;
        showing.events.clear();
        body.cutscene_anim.clear();
        // The style's weapons in hand, a saber lit, as SWTOR shows a style.
        commands.entity(entity).insert(viewer_bodies::DrawnForShow);
        let Some(epp) = data()
            .styles
            .get(STYLES[p.style].key)
            .and_then(|s| s.epp[usize::from(p.gender == FEMALE)])
        else {
            return;
        };
        let Ok(source) = SOURCE.lock() else { return };
        let Some((install, catalog)) = source.as_ref() else {
            return;
        };
        let Ok((name, fields)) = catalog.fields_and_name_by_id(install, epp) else {
            return;
        };
        let script = fmt_swtor::gom::epp::read(&fields.fields);
        let body_code = screen
            .record_override
            .as_ref()
            .and_then(|r| r.body.clone())
            .unwrap_or_else(|| screen.model.body_type().code.to_string());
        let table = swtor_world::actions::cached_table_for_body(install, &body_code);
        let played = table
            .as_deref()
            .map(|t| swtor_world::actions::join(&script, t, None))
            .unwrap_or_default();
        // An action that names a network state plays the clip the body's
        // own networks pick for a saber in the combat stance (the screen's
        // weapon, inferred).
        let anim_path = body.set.anim_path.clone();
        let mut network_inputs = swtor_world::actions::ActionInputs::default();
        network_inputs
            .set("Weapon", "Saber")
            .set("Stance", "Combat")
            .set("Posture", "Posture_Upright")
            .set("BrainState", "Lucid");
        let folder = body.set.folder.clone();
        let skeleton = body.set.skeleton.clone();
        let mut local_names = None;
        let names = builder
            .as_deref_mut()
            .map(|b| &mut b.clip_names)
            .unwrap_or(&mut local_names);
        // Each move after the last, its step starting when it does.
        let mut at = 0.0;
        let mut step_start: HashMap<usize, f32> = HashMap::new();
        // Each clip played and when it starts, to time the steps its notes
        // trigger.
        let mut played_at: Vec<(String, f32)> = vec![];
        let mut moves = vec![];
        for (i, action) in script.actions.iter().enumerate() {
            if action.overlay {
                continue;
            }
            let mut candidates: Vec<String> = vec![];
            if let Some(p) = played.get(i).filter(|p| p.action == action.action) {
                candidates.extend(p.clip().map(str::to_string));
            }
            candidates.push(action.action.clone());
            if let (Some(t), Some(path)) = (table.as_deref(), anim_path.as_deref()) {
                candidates.extend(swtor_world::actions::action_clips(
                    install,
                    path,
                    t,
                    &action.action,
                    &network_inputs,
                ));
            }
            let Some((name, clip, bone_map)) = candidates.iter().find_map(|c| {
                viewer_bodies::load_gesture_clip(
                    &mut gestures,
                    install,
                    names,
                    &folder,
                    &skeleton,
                    c,
                )
                .map(|(clip, map)| (c.clone(), clip, map))
            }) else {
                continue;
            };
            step_start.entry(action.step).or_insert(at);
            played_at.push((name, at));
            at += clip.length.max(0.1);
            moves.push((action.action.clone(), clip, bone_map));
        }
        let last = moves.len().saturating_sub(1);
        perform(&mut body.cutscene_anim, &moves);
        showing.moves = moves;
        // Effects and sounds start with their step; a step with no move of
        // its own starts with the latest one before it.
        let when = |step: usize| -> f32 {
            (1..=step)
                .rev()
                .find_map(|s| step_start.get(&s).copied())
                .unwrap_or(0.0)
        };
        // A step its trigger starts begins when the clip playing then
        // reaches that note (the Sorcerer's lightning leaves the hand when
        // the cast clip's note 12 says, not as the cast begins).
        let noted = |trigger: Option<u32>| -> Option<f32> {
            let id = trigger.filter(|&t| t != 0)?;
            played_at.iter().find_map(|(clip, start)| {
                crate::armory::clip_trigger_times(install, std::slice::from_ref(clip), id)
                    .first()
                    .map(|offset| start + offset)
            })
        };
        for fx in &script.effects {
            let t = noted(fx.trigger).unwrap_or_else(|| when(fx.step));
            // A sound dummy plays the start event of its resolved sound node,
            // the same node an ability's script would play.
            if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                let dummy =
                    swtor_world::fx::resolve_sound_dummy(install, &fx.fx, false, &fx.params);
                for node in dummy.iter().flat_map(|d| d.sounds.iter()) {
                    let event = node.audio_start_event.trim();
                    if !event.is_empty() {
                        showing.events.push((t, Cue::Sound(event.to_string())));
                    }
                }
            } else {
                showing.events.push((t, Cue::Fx(fx.fx.clone())));
            }
        }
        showing.effects = showing
            .events
            .iter()
            .filter(|(_, c)| matches!(c, Cue::Fx(_)))
            .cloned()
            .collect();
        eprintln!(
            "character creator: {name} ({epp}) plays {} move(s), {} cue(s) over {at:.1} s",
            last + 1,
            showing.events.len()
        );
    }
    // Start what is due.
    let elapsed = now - showing.started;
    let due: Vec<Cue> = {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut showing.events)
            .into_iter()
            .partition(|(t, _)| *t <= elapsed);
        showing.events = later;
        due.into_iter().map(|(_, c)| c).collect()
    };
    if due.is_empty() {
        return;
    }
    let Ok(source) = SOURCE.lock() else { return };
    let Some((install, _)) = source.as_ref() else {
        return;
    };
    for cue in due {
        match cue {
            // The preview's own sounds, heard as the interface's are.
            Cue::Sound(event) => sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                start_event: event,
                stop_event: String::new(),
                gain: 1.0,
                fade_in: 0.0,
                fade_out: 0.0,
                is_3d: false,
                world_pos: None,
                source_entity: None,
                min_distance: 8.0,
                max_distance: 45.0,
                cutoff_distance: 55.0,
                volume_outside_cones: 1.0,
                delay: 0.0,
                always_play: true,
                owner: None,
            }),
            Cue::Fx(fx) => match swtor_world::fx::resolve(install, &fx, false) {
                Some(resolved) => {
                    eprintln!(
                        "character creator: effect {fx}: {} emitter(s), {} model(s), {} light(s), {} arc(s)",
                        resolved.emitters.len(),
                        resolved.models.len(),
                        resolved.lights.len(),
                        resolved.lightning.len()
                    );
                    if std::env::var_os("OPENHERO_CCS_DEBUG").is_some() {
                        for z in &resolved.lightning {
                            eprintln!(
                                "  arc {}: from {:?} to {:?} start {:?}+{}",
                                z.name,
                                z.place.attach,
                                z.place.bolt_end,
                                z.when_to_start,
                                z.start_delay,
                            );
                        }
                    }
                    // What it casts at: a point a few metres in front of
                    // the character (an arc's far end, a bolt's landing).
                    if let Ok(root) = places.get(entity) {
                        let (_, turn, feet) = root.to_scale_rotation_translation();
                        let ahead = (turn * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
                        let at = Transform::from_translation(feet + ahead * PREVIEW_REACH);
                        match aim.and_then(|e| aims.get_mut(e).ok()) {
                            Some(mut t) => *t = at,
                            None => {
                                *aim = Some(
                                    commands
                                        .spawn((
                                            at,
                                            viewer_bodies::fx::FxId(PREVIEW_TARGET),
                                            PreviewTarget,
                                        ))
                                        .id(),
                                );
                            }
                        }
                    }
                    let fx_ent = viewer_bodies::fx::spawn_actor_fx_at(
                        &mut commands,
                        resolved,
                        sim::demo::PLAYER,
                        PREVIEW_TARGET,
                    );
                    showing.spawned_fx.push(fx_ent);
                }
                None => eprintln!("character creator: effect {fx} did not resolve"),
            },
        }
    }
}

/// A new character waiting for their class's opening crawl: their id and
/// class.
static CRAWL: Mutex<Option<(u32, &'static str)>> = Mutex::new(None);

/// Set while an opening crawl plays.
static CRAWLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether an opening crawl is playing: the front end's theme waits.
pub(crate) fn crawling() -> bool {
    CRAWLING.load(Ordering::Relaxed)
}

/// The crawl each origin opens with (`Movies/en-us/<x>_intro.bik`).
fn crawl_file(class: &str) -> &'static str {
    match class {
        "jedi_knight" => "jk_intro",
        "jedi_wizard" => "jc_intro",
        "smuggler" => "sm_intro",
        "trooper" => "tr_intro",
        "sith_warrior" => "sw_intro",
        "sith_sorcerer" => "si_intro",
        "bounty_hunter" => "bh_intro",
        _ => "ia_intro",
    }
}

/// The opening crawl on screen.
pub(crate) struct Crawl {
    toon: u32,
    movie: movie::StreamingMovie,
    image: Handle<Image>,
    node: Entity,
    /// The soundtrack being decoded, then playing.
    sound: Option<std::sync::mpsc::Receiver<Option<Vec<u8>>>>,
    player: Option<Entity>,
    /// When the picture started (once the sound was ready, so they agree).
    started: Option<f32>,
    shown: usize,
    /// When a frame last came, to tell the end from a slow decoder.
    last_frame: f32,
}

/// Plays a new character's class crawl full screen, then starts their
/// game. Escape skips it; with no `ffmpeg`, or no movie, the game
/// starts at once.
#[allow(clippy::too_many_arguments)]
pub(crate) fn crawl(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut audio: ResMut<Assets<AudioSource>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut playing: Local<Option<Crawl>>,
    sounding: Query<Entity, With<AudioPlayer>>,
    mut music: ResMut<viewer_music::MusicPlayer>,
) {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let now = time.elapsed_secs();
    if playing.is_none() {
        let Some((toon, class)) = CRAWL.lock().ok().and_then(|mut c| c.take()) else {
            return;
        };
        let path = tor_vfs::Install::find().map(|root| {
            root.join("Movies")
                .join("en-us")
                .join(format!("{}.bik", crawl_file(class)))
        });
        let started = path
            .as_deref()
            .filter(|p| p.is_file())
            .map(movie::StreamingMovie::start);
        let movie = match started {
            Some(Ok(m)) => {
                // The crawl plays alone, as in the game: the creator's
                // theme and any preview sound stop, and the theme stays
                // off while it runs (`crawling`).
                CRAWLING.store(true, Ordering::Relaxed);
                let mut stopped = 0;
                for e in &sounding {
                    commands.entity(e).try_despawn();
                    stopped += 1;
                }
                eprintln!(
                    "character creator: the crawl stops {stopped} other sound(s) and the music"
                );
                music.active = None;
                music.zone_tracks.clear();
                music.resume_zone = false;
                m
            }
            other => {
                eprintln!("character creator: no crawl ({:?})", other.map(|r| r.err()));
                crate::charselect::play_id(&mut commands, toon);
                return;
            }
        };
        let path = path.expect("checked above");
        eprintln!(
            "character creator: crawl {} ({}x{})",
            path.display(),
            movie.width,
            movie.height
        );
        let image = images.add(Image::new_fill(
            Extent3d {
                width: movie.width,
                height: movie.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0, 0, 0, 255],
            TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        ));
        let node = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::BLACK),
                GlobalZIndex(i32::MAX - 1),
            ))
            .with_children(|p| {
                p.spawn((
                    ImageNode::new(image.clone()),
                    Node {
                        height: Val::Percent(100.0),
                        aspect_ratio: Some(movie.width as f32 / movie.height as f32),
                        ..default()
                    },
                ));
            })
            .id();
        // The soundtrack, as Ogg Vorbis, on a worker.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = std::process::Command::new(movie::ffmpeg::program("ffmpeg"))
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args(["-vn", "-c:a", "libvorbis", "-q:a", "5", "-f", "ogg", "-"])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output();
            let _ = tx.send(
                out.ok()
                    .filter(|o| o.status.success() && !o.stdout.is_empty())
                    .map(|o| o.stdout),
            );
        });
        *playing = Some(Crawl {
            toon,
            movie,
            image,
            node,
            sound: Some(rx),
            player: None,
            started: None,
            shown: 0,
            last_frame: now,
        });
        return;
    }
    let Some(c) = playing.as_mut() else { return };
    // The sound starts the clock; a movie with none starts after a moment.
    if c.started.is_none() {
        let ready = match c.sound.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(ogg)) => {
                if let Some(ogg) = ogg {
                    let source = audio.add(AudioSource { bytes: ogg.into() });
                    c.player = Some(
                        commands
                            .spawn((AudioPlayer::new(source), PlaybackSettings::DESPAWN))
                            .id(),
                    );
                }
                true
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => true,
            _ => now - c.last_frame > 20.0,
        };
        if ready {
            c.sound = None;
            c.started = Some(now);
            c.last_frame = now;
        } else {
            return;
        }
    }
    let started = c.started.unwrap_or(now);
    let fps = c.movie.rate.0 as f32 / c.movie.rate.1.max(1) as f32;
    let due = ((now - started) * fps) as usize;
    let mut latest: Option<Vec<u8>> = None;
    while c.shown <= due {
        let Some(frame) = c.movie.try_next_frame() else {
            break;
        };
        latest = Some(frame.to_vec());
        c.shown += 1;
        c.last_frame = now;
    }
    if let Some(rgba) = latest
        && let Some(mut img) = images.get_mut(&c.image)
    {
        img.data = Some(rgba);
    }
    // Only Escape skips, as in SWTOR (a click or Space does not), once the
    // crawl has shown a moment (a window gaining focus can report a press).
    let skipped = now - started > 1.0 && keys.just_pressed(KeyCode::Escape);
    if skipped {
        eprintln!("character creator: crawl skip by Escape");
    }
    let ended = c.shown > 0 && now - c.last_frame > 2.0;
    if skipped || ended {
        eprintln!(
            "character creator: crawl {} after {} frame(s)",
            if skipped { "skipped" } else { "ended" },
            c.shown
        );
        let toon = c.toon;
        commands.entity(c.node).despawn();
        if let Some(p) = c.player {
            commands.entity(p).try_despawn();
        }
        *playing = None;
        CRAWLING.store(false, Ordering::Relaxed);
        crate::charselect::play_id(&mut commands, toon);
    }
}
