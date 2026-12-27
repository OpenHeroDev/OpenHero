//! The character creator's model: which faces, colours and hair the
//! player may choose for a body type and species, the draft being made, and
//! the saved look it becomes. No drawing here, so it is tested without a
//! window; the viewer draws [`Creator::lines`] and feeds [`Creator::nav`].
//!
//! **Where the choices come from.** Every face part sits in an
//! `art/dynamic/<slot>/index.xml` in the install. Each asset there lists the
//! body types it fits (`<Bodytypes>`) and the species it belongs to, as
//! `Race` values under `<Filters>`, `<Identities>` and `<Tags>`. The creator
//! offers an asset when it fits the chosen body type and names the chosen
//! species. Heads are narrowed further to the player heads by their names
//! (see [`is_player_head`]).
//!
//! [verify] SWTOR's own creator has its own tables of which head goes with
//! which species and which colours each species may take. Those tables have
//! not been found in the install yet, so this is the closest reading of
//! the index files rather than the game's own lists. A species whose tags
//! name nothing in a slot is offered every asset of the body type instead,
//! and the screen says so.
//!
//! **What the player wears.** A new character wears the game's own
//! undersuit, from the `appdefaultparts` table (one model per gear slot for
//! men and one for women), or the gear of one of the records the viewer
//! lists, which keeps their dyes.
//!
//! **The result** is a [`Record`]: a `body` line and one `slot` line per
//! choice, the same saved-look text a restyle uses, so the viewer dresses
//! the player from it the way it dresses any NPC.

use fmt_swtor::appearance::{Record, Slot};
use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::mat::{Element, read_xml};

/// One of the eight body types, by its code and the creator's name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyType {
    pub code: &'static str,
    pub label: &'static str,
}

/// The body types in the order SWTOR's creator numbers them: four female
/// bodies, then four male bodies, each from slim to heavy.
pub const BODY_TYPES: [BodyType; 8] = [
    BodyType {
        code: "bfs",
        label: "Female, body type 1",
    },
    BodyType {
        code: "bfn",
        label: "Female, body type 2",
    },
    BodyType {
        code: "bfa",
        label: "Female, body type 3",
    },
    BodyType {
        code: "bfb",
        label: "Female, body type 4",
    },
    BodyType {
        code: "bms",
        label: "Male, body type 1",
    },
    BodyType {
        code: "bmn",
        label: "Male, body type 2",
    },
    BodyType {
        code: "bma",
        label: "Male, body type 3",
    },
    BodyType {
        code: "bmf",
        label: "Male, body type 4",
    },
];

/// A playable species: its name, the words its player heads are named
/// with (`head_<word>_<body type>_…`), and the `Race` values its other parts
/// are tagged with. A tag matches when it is one of these or starts with one
/// and an underscore, so `chiss` also takes `chiss_african`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Species {
    pub label: &'static str,
    pub heads: &'static [&'static str],
    pub races: &'static [&'static str],
}

/// The species the creator offers: SWTOR's playable species. Cyborgs are
/// humans with implants, which are attachments this first creator does not
/// offer yet.
pub const SPECIES: [Species; 13] = [
    Species {
        label: "Human",
        heads: &["human"],
        races: &["human", "caucasian", "african", "asian"],
    },
    Species {
        label: "Zabrak",
        heads: &["zabrakimp", "zabrakrep"],
        races: &["zabrak", "zabrakimp", "zabrakrep"],
    },
    Species {
        label: "Mirialan",
        heads: &["mirialan"],
        races: &["mirialan"],
    },
    Species {
        label: "Miraluka",
        heads: &["miralukan"],
        races: &["miralukan"],
    },
    Species {
        label: "Rattataki",
        heads: &["rattataki"],
        races: &["rattataki"],
    },
    Species {
        label: "Chiss",
        heads: &["chiss"],
        races: &["chiss"],
    },
    Species {
        label: "Sith Pureblood",
        heads: &["bloodsith"],
        races: &["sith", "bloodsith"],
    },
    Species {
        label: "Twi'lek",
        heads: &["twilek"],
        races: &["twilek"],
    },
    Species {
        label: "Cathar",
        heads: &["cathar"],
        races: &["cathar"],
    },
    Species {
        label: "Togruta",
        heads: &["pctogruta", "togruta"],
        races: &["pctogruta", "togruta"],
    },
    Species {
        label: "Nautolan",
        heads: &["nautolan", "pcnautolan"],
        races: &["pcnautolan", "nautolan"],
    },
    Species {
        label: "Near-Human",
        heads: &["human", "voss"],
        races: &[
            "human",
            "caucasian",
            "african",
            "asian",
            "chiss",
            "mirialan",
            "miralukan",
            "rattataki",
            "sith",
            "bloodsith",
            "zabrak",
            "zabrakimp",
            "zabrakrep",
            "voss",
        ],
    },
    Species {
        label: "Alien",
        heads: &[],
        races: &["alien"],
    },
];

/// Reads all species names and visual scale multipliers dynamically from the
/// install's `chrSpeciesScalePrototype` GOM table.
pub fn species_table(
    install: &tor_vfs::Install,
    catalog: &crate::catalog::PrototypeCatalog,
) -> Option<fmt_swtor::gom::known::SpeciesTable> {
    let fields = catalog
        .fields_by_name(install, fmt_swtor::gom::known::CHR_SPECIES_SCALE_PROTOTYPE)
        .ok()?;
    let table = fmt_swtor::gom::known::SpeciesTable::from_fields(&fields);
    (!table.entries.is_empty()).then_some(table)
}

/// The face parts the creator offers, each one appearance slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Head,
    SkinColour,
    Complexion,
    EyeColour,
    Hair,
    HairColour,
    FacialHair,
    Beard,
    Cybernetics,
    FacePaint,
    Scars,
}

/// Every part, in the order the screen lists them.
pub const PARTS: [Part; 11] = [
    Part::Head,
    Part::SkinColour,
    Part::Complexion,
    Part::EyeColour,
    Part::Hair,
    Part::HairColour,
    Part::FacialHair,
    Part::Beard,
    Part::Cybernetics,
    Part::FacePaint,
    Part::Scars,
];

impl Part {
    /// The appearance slot the part fills. It is also the part's index
    /// folder, except for implants and separate beards: their slots are
    /// `cybernetics` and `beard`, and the game keeps them in the facial hair
    /// index ([`fmt_swtor::appearance::index_folder`]).
    pub fn slot(self) -> &'static str {
        match self {
            Part::Head => "head",
            Part::SkinColour => "skincolor",
            Part::Complexion => "complexion",
            Part::EyeColour => "eyecolor",
            Part::Hair => "hair",
            Part::HairColour => "haircolor",
            Part::FacialHair => "facehair",
            Part::Beard => "beard",
            Part::Cybernetics => "cybernetics",
            Part::FacePaint => "facepaint",
            Part::Scars => "age",
        }
    }

    /// The name the screen shows.
    pub fn label(self) -> &'static str {
        match self {
            Part::Head => "Head",
            Part::SkinColour => "Skin colour",
            Part::Complexion => "Complexion",
            Part::EyeColour => "Eye colour",
            Part::Hair => "Hair",
            Part::HairColour => "Hair colour",
            Part::FacialHair => "Facial hair",
            Part::Beard => "Beards",
            Part::Cybernetics => "Cybernetics",
            Part::FacePaint => "Face paint",
            Part::Scars => "Scars",
        }
    }

    /// The name the screen shows for `species`, using species-appropriate
    /// terms such as horns, headbands, jewelry, tattoos, or lekku patterns.
    pub fn label_for(self, species: &Species) -> &'static str {
        match (self, species.label) {
            (Part::Hair, "Zabrak") => "Horns",
            (Part::Hair, "Twi'lek") => "Headband",
            (Part::Hair, "Togruta") => "Montrals",
            (Part::FacialHair, "Togruta" | "Nautolan" | "Rattataki" | "Sith Pureblood") => {
                "Jewelry"
            }
            (Part::FacialHair, "Miraluka") => "Mask",
            (Part::FacePaint, "Togruta") => "Lekku pattern",
            (Part::FacePaint, "Cathar") => "Fur pattern",
            (Part::FacePaint, "Nautolan") => "Patterns",
            (Part::FacePaint, "Twi'lek") => "Lekku / makeup",
            (Part::FacePaint, "Zabrak" | "Mirialan" | "Rattataki") => "Tattoos",
            _ => self.label(),
        }
    }

    /// A part the character may go without. A head and the three colours
    /// are always chosen.
    pub fn optional(self) -> bool {
        !matches!(
            self,
            Part::Head | Part::SkinColour | Part::EyeColour | Part::HairColour
        )
    }

    fn position(self) -> usize {
        PARTS.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// One asset from a slot's index: its id, its name, the body types it fits,
/// the species it names and, for a mesh, its material ids.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Asset {
    pub id: u32,
    /// The index's `<ArtName>`, such as `head_chiss_bfn_non_a03`.
    pub name: String,
    /// The `<Bodytypes>` it lists. An empty list fits every body.
    pub body_types: Vec<String>,
    /// Every `Race` value under its filters, identities and tags, lower case.
    pub races: Vec<String>,
    /// The ids of its materials, in the index's order. A head's materials
    /// are its variants.
    pub materials: Vec<u32>,
    /// A colour's place in the game's colour order (`ColorSortOrder`).
    pub order: Option<u32>,
    /// The ids of its attachments, the extra models it is built with: a
    /// ponytail, a beard's chops and goatee, or the pieces of an implant.
    /// Some assets are made only of these.
    pub attachments: Vec<u32>,
}

impl Asset {
    fn fits(&self, body: &str) -> bool {
        self.body_types.is_empty() || self.body_types.iter().any(|b| b == body)
    }

    fn names_species(&self, species: &Species) -> bool {
        self.races.iter().any(|race| {
            species.races.iter().any(|want| {
                race == want
                    || race
                        .strip_prefix(want)
                        .is_some_and(|rest| rest.starts_with('_'))
            })
        })
    }
}

/// Reads every `<Asset>` of an `index.xml`.
pub fn read_assets(xml: &str) -> Result<Vec<Asset>, String> {
    let root = read_xml(xml).map_err(|e| e.to_string())?;
    let mut out = vec![];
    collect_assets(&root, &mut out);
    Ok(out)
}

fn collect_assets(element: &Element, out: &mut Vec<Asset>) {
    if element.name.eq_ignore_ascii_case("Asset") {
        if let Some(asset) = asset_of(element) {
            out.push(asset);
        }
        return;
    }
    for child in &element.children {
        collect_assets(child, out);
    }
}

fn asset_of(element: &Element) -> Option<Asset> {
    let id = element.child_text("ID")?.parse::<u32>().ok()?;
    let name = element
        .child_text("ArtName")
        .unwrap_or("")
        .to_ascii_lowercase();
    let body_types = element
        .child("Bodytypes")
        .map(|list| {
            list.children
                .iter()
                .map(|b| b.text.trim().to_ascii_lowercase())
                .filter(|b| !b.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut races = vec![];
    for group in ["Filters", "Identities", "Tags"] {
        let Some(list) = element.child(group) else {
            continue;
        };
        for item in &list.children {
            if item
                .attribute("name")
                .is_some_and(|n| n.eq_ignore_ascii_case("Race"))
                && let Some(value) = item.attribute("value")
            {
                let value = value.trim().to_ascii_lowercase();
                if !value.is_empty() && !races.contains(&value) {
                    races.push(value);
                }
            }
        }
    }
    let materials = element
        .child("Materials")
        .map(|list| {
            let mut usable: Vec<(bool, u32)> = list
                .children
                .iter()
                .filter_map(|m| {
                    let mat_id = m.attribute("id")?.trim().parse::<u32>().ok()?;
                    let mat_name = m.attribute("name").unwrap_or("").trim();
                    if mat_name.eq_ignore_ascii_case("DO NOT USE") {
                        return None;
                    }
                    Some((is_hidden_asset(mat_name), mat_id))
                })
                .collect();
            usable.sort_by_key(|(npc, _)| *npc);
            let out: Vec<u32> = usable.into_iter().map(|(_, id)| id).collect();
            if out.is_empty() {
                list.children
                    .iter()
                    .filter_map(|m| m.attribute("id")?.trim().parse::<u32>().ok())
                    .collect()
            } else {
                out
            }
        })
        .unwrap_or_default();
    let attachments = element
        .child("Attachments")
        .map(|list| {
            list.children
                .iter()
                .filter_map(|a| a.attribute("id")?.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default();
    let order = element
        .child("CustomData")
        .and_then(|data| data.child("Data"))
        .and_then(|data| data.attribute("ColorSortOrder"))
        .and_then(|text| text.trim().parse::<u32>().ok());
    Some(Asset {
        id,
        name,
        body_types,
        races,
        materials,
        order,
        attachments,
    })
}

/// Whether a head is one the player may choose: a head named
/// `head_<species word>_<body type>_<rest>`. Three kinds of rest count:
///
/// - A player variant: the rest starts with `non`, `pc` or a human
///   ethnicity and ends in a variant number (`_a03`, `_b01`).
/// - A story character's head, named for them (`head_human_bfn_lana_a02`),
///   also ending in a variant number.
/// - A child's or an infected head (`head_human_bfa_child_a01`,
///   `head_human_bfn_infected_npc01_rakghoul`), whatever its ending.
///
/// Other heads marked `npc` are left out.
pub fn is_player_head(name: &str, species: &Species, body: &str) -> bool {
    let Some(rest) = name.strip_prefix("head_") else {
        return false;
    };
    let Some(rest) = species.heads.iter().find_map(|word| {
        rest.strip_prefix(word)
            .and_then(|r| r.strip_prefix('_'))
            .and_then(|r| r.strip_prefix(body))
            .and_then(|r| r.strip_prefix('_'))
    }) else {
        return false;
    };
    let words: Vec<&str> = rest.split('_').collect();
    if words.iter().any(|word| is_child_or_infected(word)) {
        return true;
    }
    let first = words.first().copied().unwrap_or("");
    let player = ["non", "pc", "caucasian", "african", "asian"].contains(&first);
    let story = STORY_NAMES.iter().any(|story| first.starts_with(story));
    if !(player || story) || words.iter().any(|word| word.starts_with("npc")) {
        return false;
    }
    let last = words.last().copied().unwrap_or("");
    let mut chars = last.chars();
    matches!(chars.next(), Some('a'..='e')) && last.len() == 3 && chars.all(|c| c.is_ascii_digit())
}

/// Story characters whose own heads and face parts sit in the install's
/// player lists, named for them (`comp_human_lana_a02v01_u` is Lana
/// Beniko's complexion, `scar_human_non_theron01_u` is Theron Shan's
/// scar). Players may choose them. The list was taken from every asset the
/// creator could offer on the 12-02-2026 install. Both spellings of
/// Andronikos Revel are kept, because the assets spell him "andronikus" and
/// his companion record "andronikos".
const STORY_NAMES: [&str; 22] = [
    "andronikos",
    "andronikus",
    "doc",
    "huntmaster",
    "jace",
    "jorgan",
    "kephess",
    "koth",
    "lana",
    "lresso",
    "mako",
    "malora",
    "nadia",
    "quinn",
    "qyzen",
    "revan",
    "riggs",
    "senya",
    "shae",
    "theron",
    "torian",
    "vector",
];

/// Whether a word of a name marks a child or one of the infected (the
/// rakghoul plague). Players may choose these assets.
fn is_child_or_infected(word: &str) -> bool {
    ["child", "infected", "rakghoul"]
        .iter()
        .any(|mark| word.starts_with(mark))
}

/// Whether an asset belongs to a story character, a child or one of the
/// infected. These are offered, after the ordinary assets.
pub fn is_special_asset(name: &str) -> bool {
    name.to_ascii_lowercase().split(['_', '-']).any(|word| {
        is_child_or_infected(word) || STORY_NAMES.iter().any(|story| word.starts_with(story))
    })
}

/// Whether an asset is not a player's choice: the game's own test assets
/// (`test`, `donotuse`), and assets marked `npc` unless they are also a
/// child's or an infected one. Each word of the name is compared with its
/// trailing number taken off, so `npc02` counts. Names are split at
/// underscores and hyphens (`test-donotusehair_…`).
pub fn is_hidden_asset(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(['_', '-'])
        .map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit()))
        .collect();
    if words.iter().any(|word| ["test", "donotuse"].contains(word)) {
        return true;
    }
    words.contains(&"npc") && !words.iter().any(|word| is_child_or_infected(word))
}

/// Whether a facial hair asset is a cybernetic implant: a word of its name
/// starts with `cyber` (`facehair_human_non_african_sw_cyber01`). The game
/// keeps implants in the facial hair index; the creator offers them in a
/// row of their own, to every species.
pub fn is_cybernetic(name: &str) -> bool {
    name.to_ascii_lowercase()
        .split(['_', '-'])
        .any(|word| word.starts_with("cyber"))
}

fn is_alien_head(name: &str) -> bool {
    if name == "face_smhelmet29_archetype_med_sm_mtx19" {
        return true;
    }
    let Some(rest) = name.strip_prefix("head_") else {
        return false;
    };
    if is_hidden_asset(name) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if lower.split(['_', '-']).any(|w| {
        matches!(
            w,
            "cyber" | "czerka" | "joiner" | "daichyura" | "uan" | "corpse" | "zombie"
        )
    }) {
        return false;
    }
    if name == "head_bms_rikan_a01" {
        return true;
    }
    let is_playable = SPECIES.iter().any(|sp| {
        sp.heads
            .iter()
            .any(|word| rest.strip_prefix(word).is_some_and(|r| r.starts_with('_')))
    });
    let is_bt_prefixed = BODY_TYPES.iter().any(|bt| {
        rest.strip_prefix(bt.code)
            .is_some_and(|r| r.starts_with('_'))
    });
    !is_playable && !is_bt_prefixed
}

fn locate_for_asset(install: &tor_vfs::Install, path: &str, body_types: &[String]) -> bool {
    if !path.contains("[bt]") && !path.contains("[gen]") {
        return install.locate(path).is_some();
    }
    if body_types.is_empty() {
        return BODY_TYPES.iter().any(|bt| {
            install
                .locate(&fmt_swtor::appearance::for_body_type(path, bt.code))
                .is_some()
        });
    }
    body_types.iter().any(|bt| {
        install
            .locate(&fmt_swtor::appearance::for_body_type(path, bt))
            .is_some()
    })
}

/// How many assets named for a species a list needs before the creator
/// offers only those.
const NAMED_ENOUGH: usize = 4;

/// Whether an asset's name has one of the species' words as a whole word
/// (`comp_twilek_non_c01_f` for a Twi'lek).
fn names_word(name: &str, species: &Species) -> bool {
    name.split('_')
        .any(|word| species.heads.contains(&word) || species.races.contains(&word))
}

/// One undersuit piece from `appdefaultparts`: a gear slot and its model
/// and material for men and for women.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undersuit {
    pub slot: String,
    pub male: (u32, Option<u32>),
    pub female: (u32, Option<u32>),
}

/// Reads the `appdefaultparts` table. Its rows are lists of five values,
/// and a second field maps each column's name (`slot`, `model_male`,
/// `model_female`, `material_male`, `material_female`) to its place in a
/// row, counted from 1. The fields are found by their shape rather than
/// their ids, so a patch that renumbers them still reads.
pub fn read_undersuit(fields: &Fields) -> Vec<Undersuit> {
    let mut columns: Vec<(String, usize)> = vec![];
    let mut rows: Option<&Vec<Value>> = None;
    for field in &fields.fields {
        match &field.value {
            Value::Map(entries) => {
                let named: Vec<(String, usize)> = entries
                    .iter()
                    .filter_map(|(k, v)| match (k, v) {
                        (Value::Str(name), Value::Int(at)) => {
                            Some((name.to_string(), usize::try_from(*at).ok()?))
                        }
                        _ => None,
                    })
                    .collect();
                if named.iter().any(|(n, _)| n == "model_male") {
                    columns = named;
                }
            }
            Value::List(items)
                if !items.is_empty() && items.iter().all(|row| matches!(row, Value::List(_))) =>
            {
                rows = Some(items);
            }
            _ => {}
        }
    }
    let column = |name: &str| {
        columns
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, at)| at.saturating_sub(1))
    };
    let (Some(slot), Some(mm), Some(mf)) =
        (column("slot"), column("model_male"), column("model_female"))
    else {
        return vec![];
    };
    let (am, af) = (column("material_male"), column("material_female"));
    let mut out = vec![];
    for row in rows.into_iter().flatten() {
        let Value::List(cells) = row else { continue };
        let text = |at: usize| match cells.get(at) {
            Some(Value::Str(s)) => Some(s.to_string()),
            _ => None,
        };
        let number = |at: Option<usize>| match at.and_then(|at| cells.get(at)) {
            Some(Value::Int(n)) | Some(Value::Enum(n)) => u32::try_from(*n).ok(),
            Some(Value::Str(s)) => s.trim().parse::<u32>().ok(),
            _ => None,
        };
        let (Some(name), Some(male), Some(female)) =
            (text(slot), number(Some(mm)), number(Some(mf)))
        else {
            continue;
        };
        let material = |at| number(at).filter(|m| *m != 0 && *m != u32::MAX);
        out.push(Undersuit {
            slot: fmt_swtor::appearance::slot_name(&name),
            male: (male, material(am)),
            female: (female, material(af)),
        });
    }
    out
}

/// What the player wears below the face: a name and its gear slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outfit {
    pub label: String,
    /// Gear slots for men and for women. They differ only for the
    /// undersuit; a record's gear fits either, since gear indexes fill in
    /// the body type themselves.
    pub male: Vec<Slot>,
    pub female: Vec<Slot>,
}

/// The gear slots an outfit may carry. Everything else in a record (its
/// face, hair and colours) belongs to that character, not to the clothes.
pub const GEAR_SLOTS: [&str; 7] = ["chest", "leg", "boot", "hand", "waist", "bracer", "face"];

impl Outfit {
    /// The undersuit outfit, from [`read_undersuit`]'s rows.
    pub fn undersuit(rows: &[Undersuit]) -> Option<Self> {
        if rows.is_empty() {
            return None;
        }
        let slot = |name: &str, (model, material): (u32, Option<u32>)| Slot {
            slot: name.to_string(),
            model,
            material,
            attachments: vec![],
            hues: vec![],
        };
        Some(Self {
            label: "Undersuit".into(),
            male: rows.iter().map(|r| slot(&r.slot, r.male)).collect(),
            female: rows.iter().map(|r| slot(&r.slot, r.female)).collect(),
        })
    }

    /// The gear a whole appearance wears, keeping its dyes. The helmet
    /// (`face`) is left out, so the new face shows.
    pub fn from_appearance(label: &str, slots: &[Slot]) -> Self {
        let gear: Vec<Slot> = slots
            .iter()
            .filter(|s| GEAR_SLOTS.contains(&s.slot.as_str()) && s.slot != "face")
            .cloned()
            .collect();
        Self {
            label: label.to_string(),
            male: gear.clone(),
            female: gear,
        }
    }

    fn slots_for(&self, body: &str) -> &[Slot] {
        if body.starts_with("bf") {
            &self.female
        } else {
            &self.male
        }
    }
}

/// Every asset the creator chooses from: one list per part, as the
/// install's indexes give them.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub parts: Vec<Vec<Asset>>,
}

impl Catalog {
    /// Reads each part's index from the install. A part whose index is
    /// missing or broken is named in the answer and left empty.
    pub fn read(install: &tor_vfs::Install) -> (Self, Vec<String>) {
        let mut problems = vec![];
        let parts = PARTS
            .iter()
            .map(|part| {
                let path = fmt_swtor::appearance::index_path(part.slot());
                let xml = match install.read(&path) {
                    Some(Ok(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
                    Some(Err(e)) => {
                        problems.push(format!("{path}: {e}"));
                        return vec![];
                    }
                    None => {
                        problems.push(format!("{path} is not in the install"));
                        return vec![];
                    }
                };
                let root = match read_xml(&xml) {
                    Ok(root) => root,
                    Err(e) => {
                        problems.push(format!("{path}: {e}"));
                        return vec![];
                    }
                };
                let mut assets = vec![];
                collect_assets(&root, &mut assets);
                if *part == Part::Head {
                    let index = fmt_swtor::appearance::Index::read_element("head", &root);
                    // Drop heads or variants whose mesh or material is missing
                    // from the archives, so the creator never offers a flat
                    // untextured face.
                    assets.retain_mut(|asset| {
                        let Some(mesh) = index.mesh(asset.id) else {
                            return false;
                        };
                        let candidate_bts: Vec<String> = if asset.body_types.is_empty() {
                            BODY_TYPES.iter().map(|bt| bt.code.to_string()).collect()
                        } else {
                            asset.body_types.clone()
                        };
                        let valid_bts: Vec<String> = candidate_bts
                            .into_iter()
                            .filter(|bt| {
                                let mesh_ok = if mesh.contains("[bt]") || mesh.contains("[gen]") {
                                    install
                                        .locate(&fmt_swtor::appearance::for_body_type(&mesh, bt))
                                        .is_some()
                                } else {
                                    install.locate(&mesh).is_some()
                                };
                                mesh_ok
                                    && asset.materials.iter().any(|&mat_id| {
                                        index.material(asset.id, Some(mat_id)).is_some_and(|mat| {
                                            if mat.contains("[bt]") || mat.contains("[gen]") {
                                                install
                                                    .locate(&fmt_swtor::appearance::for_body_type(
                                                        &mat, bt,
                                                    ))
                                                    .is_some()
                                            } else {
                                                install.locate(&mat).is_some()
                                            }
                                        })
                                    })
                            })
                            .collect();
                        if valid_bts.is_empty() {
                            return false;
                        }
                        asset.body_types = valid_bts;
                        asset.materials.retain(|&mat_id| {
                            index.material(asset.id, Some(mat_id)).is_some_and(|mat| {
                                locate_for_asset(install, &mat, &asset.body_types)
                            })
                        });
                        !asset.materials.is_empty()
                    });
                    // Include the Cartel Market Pyke Syndicate helmet from
                    // `face/index.xml` as an Alien head option when present.
                    let face_path = fmt_swtor::appearance::index_path("face");
                    if let Some(Ok(face_bytes)) = install.read(&face_path)
                        && let Ok(face_root) = read_xml(&String::from_utf8_lossy(&face_bytes))
                    {
                        let face_index =
                            fmt_swtor::appearance::Index::read_element("face", &face_root);
                        let mut face_assets = vec![];
                        collect_assets(&face_root, &mut face_assets);
                        for mut asset in face_assets {
                            if asset.name != "face_smhelmet29_archetype_med_sm_mtx19" {
                                continue;
                            }
                            let Some(mesh) = face_index.mesh(asset.id) else {
                                continue;
                            };
                            let candidate_bts: Vec<String> = if asset.body_types.is_empty() {
                                BODY_TYPES.iter().map(|bt| bt.code.to_string()).collect()
                            } else {
                                asset.body_types.clone()
                            };
                            let valid_bts: Vec<String> = candidate_bts
                                .into_iter()
                                .filter(|bt| {
                                    let mesh_ok = if mesh.contains("[bt]") || mesh.contains("[gen]")
                                    {
                                        install
                                            .locate(&fmt_swtor::appearance::for_body_type(
                                                &mesh, bt,
                                            ))
                                            .is_some()
                                    } else {
                                        install.locate(&mesh).is_some()
                                    };
                                    mesh_ok
                                        && asset.materials.iter().any(|&mat_id| {
                                            face_index.material(asset.id, Some(mat_id)).is_some_and(
                                                |mat| {
                                                    if mat.contains("[bt]") || mat.contains("[gen]")
                                                    {
                                                        install
                                                        .locate(
                                                            &fmt_swtor::appearance::for_body_type(
                                                                &mat, bt,
                                                            ),
                                                        )
                                                        .is_some()
                                                    } else {
                                                        install.locate(&mat).is_some()
                                                    }
                                                },
                                            )
                                        })
                                })
                                .collect();
                            if !valid_bts.is_empty() {
                                asset.body_types = valid_bts;
                                asset.materials.retain(|&mat_id| {
                                    face_index
                                        .material(asset.id, Some(mat_id))
                                        .is_some_and(|mat| {
                                            locate_for_asset(install, &mat, &asset.body_types)
                                        })
                                });
                                if !asset.materials.is_empty() {
                                    assets.push(asset);
                                }
                            }
                        }
                    }
                }
                assets
            })
            .collect();
        (Self { parts }, problems)
    }

    fn assets(&self, part: Part) -> &[Asset] {
        self.parts
            .get(part.position())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The assets a part offers a body type and species, in the order the
    /// screen steps through them, and whether the species' own tags named
    /// any (false means every asset of the body type is offered instead).
    pub fn options(&self, part: Part, body: &str, species: &Species) -> (Vec<usize>, bool) {
        let assets = self.assets(part);
        let fitting = |keep: &dyn Fn(&Asset) -> bool| -> Vec<usize> {
            let mut picked: Vec<usize> = assets
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    a.fits(body)
                        && !is_hidden_asset(&a.name)
                        && match part {
                            Part::FacialHair | Part::Beard => !is_cybernetic(&a.name),
                            Part::Cybernetics => is_cybernetic(&a.name),
                            _ => true,
                        }
                        && keep(a)
                })
                .map(|(i, _)| i)
                .collect();
            // Story characters', children's and the infected's assets come
            // after the ordinary ones, so a list starts on a player's look.
            picked.sort_by(|a, b| {
                let (a, b) = (&assets[*a], &assets[*b]);
                (is_special_asset(&a.name), a.order, &a.name).cmp(&(
                    is_special_asset(&b.name),
                    b.order,
                    &b.name,
                ))
            });
            picked.dedup_by(|a, b| assets[*a].id == assets[*b].id);
            picked
        };
        if part == Part::Head {
            let heads = if species.label == "Alien" {
                fitting(&|a| is_alien_head(&a.name))
            } else {
                fitting(&|a| is_player_head(&a.name, species, body))
            };
            return (heads, true);
        }
        if part == Part::Beard {
            if species.label != "Miraluka" {
                return (vec![], true);
            }
            let human = &SPECIES[0];
            let own = fitting(&|a| a.names_species(human) || names_word(&a.name, human));
            let named: Vec<usize> = own
                .iter()
                .copied()
                .filter(|i| names_word(&assets[*i].name, human))
                .collect();
            return (
                if named.len() >= NAMED_ENOUGH {
                    named
                } else {
                    own
                },
                true,
            );
        }
        if species.label == "Alien"
            && matches!(
                part,
                Part::Complexion
                    | Part::Hair
                    | Part::HairColour
                    | Part::FacialHair
                    | Part::Beard
                    | Part::Cybernetics
            )
        {
            return (vec![], true);
        }
        let own = fitting(&|a| a.names_species(species) || names_word(&a.name, species));
        if species.label == "Near-Human" {
            if part == Part::Complexion {
                let filtered = own
                    .into_iter()
                    .filter(|&i| {
                        let n = &assets[i].name;
                        n.starts_with("comp_human_")
                            || n.starts_with("comp_non_")
                            || n.starts_with("comp_lana_")
                            || n.starts_with("comp_zabrak_")
                            || n.starts_with("comp_rattataki_")
                            || n.starts_with("comp_sith_")
                    })
                    .collect();
                return (filtered, true);
            }
            if part == Part::Hair {
                let filtered = own
                    .into_iter()
                    .filter(|&i| {
                        let n = &assets[i].name;
                        !n.contains("zabrak") && !n.contains("horn")
                    })
                    .collect();
                return (filtered, true);
            }
            return (own, true);
        }
        // Tags are generous: a human's skin colour list is tagged for a
        // dozen species. When at least [`NAMED_ENOUGH`] of the tagged assets
        // are named for the species itself (`skincolor_human_…`), only those
        // are offered. Fewer than that is usually one odd asset, and the
        // tags are the better list.
        let named: Vec<usize> = own
            .iter()
            .copied()
            .filter(|i| names_word(&assets[*i].name, species))
            .collect();
        if part == Part::Complexion && species.label == "Zabrak" {
            let mut list = if named.len() >= NAMED_ENOUGH {
                named
            } else {
                own
            };
            let (human, _) = self.options(Part::Complexion, body, &SPECIES[0]);
            for idx in human {
                let id = assets[idx].id;
                if !list.iter().any(|&existing| assets[existing].id == id) {
                    list.push(idx);
                }
            }
            return (list, true);
        }
        if part == Part::FacialHair && matches!(species.label, "Zabrak" | "Mirialan") {
            let mut list = if named.len() >= NAMED_ENOUGH {
                named
            } else {
                own
            };
            let (human, _) = self.options(Part::FacialHair, body, &SPECIES[0]);
            for idx in human {
                let id = assets[idx].id;
                if !list.iter().any(|&existing| assets[existing].id == id) {
                    list.push(idx);
                }
            }
            return (list, true);
        }
        if named.len() >= NAMED_ENOUGH {
            return (named, true);
        }
        if own.is_empty() {
            if species.label == "Alien" {
                (fitting(&|_| true), false)
            } else {
                (vec![], true)
            }
        } else {
            (own, true)
        }
    }
}

/// The screen's rows, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Body,
    Species,
    Part(Part),
    HeadVariant,
    Outfit,
    View,
    Randomise,
    Save,
    Cancel,
}

pub const ROWS: [Row; 19] = [
    Row::Body,
    Row::Species,
    Row::Part(Part::Head),
    Row::HeadVariant,
    Row::Part(Part::SkinColour),
    Row::Part(Part::Complexion),
    Row::Part(Part::EyeColour),
    Row::Part(Part::Hair),
    Row::Part(Part::HairColour),
    Row::Part(Part::FacialHair),
    Row::Part(Part::Beard),
    Row::Part(Part::Cybernetics),
    Row::Part(Part::FacePaint),
    Row::Part(Part::Scars),
    Row::Outfit,
    Row::View,
    Row::Randomise,
    Row::Save,
    Row::Cancel,
];

/// A move on the screen, from the keyboard or a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
}

/// What a move did, for the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing the character wears changed.
    Stay,
    /// The look changed: the viewer dresses the preview again.
    Changed,
    /// The camera's framing changed.
    Reframed,
    /// The player chose Save: the viewer writes [`Creator::record`].
    Save,
    /// The player left without saving.
    Cancel,
}

/// How the camera frames the character while the creator is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Face,
    Body,
}

/// The draft character and the screen's cursor.
#[derive(Debug, Clone)]
pub struct Creator {
    pub catalog: Catalog,
    pub outfits: Vec<Outfit>,
    pub body: usize,
    pub species: usize,
    /// Per part, the place in that part's options. For an optional part, 0
    /// is "none" and the options start at 1.
    pub picks: [usize; PARTS.len()],
    /// The head's material, as a place in its material list.
    pub variant: usize,
    pub outfit: usize,
    pub view: View,
    pub cursor: usize,
    pub note: String,
    seed: u64,
    /// Face picks and variant at the last clean state (open or race swap),
    /// used to detect whether the player made face changes before switching
    /// races.
    face_baseline: ([usize; PARTS.len()], usize),
    /// A pending race change waiting for confirmation when the player has
    /// unsaved face customizations.
    pub pending_species: Option<usize>,
    /// Cached per-part options for `(body_idx, species_idx)` so UI redraws do
    /// not re-filter and re-sort every part on every frame.
    #[allow(clippy::type_complexity)]
    options_cache: Option<((usize, usize), [(Vec<usize>, bool); PARTS.len()])>,
}

impl Creator {
    /// A creator with the first body type and species and every part on
    /// its first option. `outfits` is what may be worn; the undersuit, if
    /// the install has one, should be first.
    pub fn new(catalog: Catalog, outfits: Vec<Outfit>) -> Self {
        let mut creator = Self {
            catalog,
            outfits,
            body: 1,
            species: 0,
            picks: [0; PARTS.len()],
            variant: 0,
            outfit: 0,
            view: View::Face,
            cursor: 0,
            note: String::new(),
            seed: 0x9e37_79b9_7f4a_7c15,
            face_baseline: ([0; PARTS.len()], 0),
            pending_species: None,
            options_cache: None,
        };
        creator.refresh_options_cache();
        creator.reset_face();
        creator
    }

    fn cache_key(&self) -> (usize, usize) {
        (self.body % BODY_TYPES.len(), self.species % SPECIES.len())
    }

    fn refresh_options_cache(&mut self) {
        let key = self.cache_key();
        if self.options_cache.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let body = BODY_TYPES[key.0].code;
        let species = &SPECIES[key.1];
        let lists = std::array::from_fn(|i| self.catalog.options(PARTS[i], body, species));
        self.options_cache = Some((key, lists));
    }

    /// Resets all face customizations to the default face for the current
    /// body type and species.
    fn reset_face(&mut self) {
        self.picks = [0; PARTS.len()];
        // Mandatory parts start on their first option; optional ones on
        // "none", except hair and complexion, which every face has.
        for part in [Part::Hair, Part::Complexion] {
            self.picks[part.position()] = 1;
        }
        self.variant = 0;
        self.clamp();
        self.face_baseline = (self.picks, self.variant);
    }

    /// Whether any face part or head variant has changed since the creator
    /// opened or last switched races.
    pub fn has_face_changes(&self) -> bool {
        (self.picks, self.variant) != self.face_baseline
    }

    fn species_prompt(target: usize) -> String {
        format!(
            "Changing race to {} will reset your face customizations. \
             Press Enter (or A) to confirm, or Esc (or B) to cancel.",
            SPECIES[target].label
        )
    }

    fn apply_species(&mut self, next: usize) {
        self.species = next;
        self.pending_species = None;
        self.refresh_options_cache();
        self.reset_face();
        if self.options_cached(Part::Head).0.is_empty() {
            self.note = format!(
                "The install has no player heads for a {} {}.",
                self.species_now().label,
                self.body_type().label.to_lowercase()
            );
        }
    }

    pub fn body_type(&self) -> &BodyType {
        &BODY_TYPES[self.body % BODY_TYPES.len()]
    }

    pub fn species_now(&self) -> &Species {
        &SPECIES[self.species % SPECIES.len()]
    }

    /// Borrows the cached options when `(body, species)` matches the cache, or
    /// computes them on demand if public fields were mutated directly.
    fn options_cached(&self, part: Part) -> (std::borrow::Cow<'_, [usize]>, bool) {
        if self.species_now().label == "Alien" && matches!(part, Part::Hair | Part::HairColour) {
            let bothan = self
                .chosen(Part::Head)
                .is_some_and(|h| h.name.starts_with("head_bothan_"));
            if bothan {
                let (list, own) = self
                    .catalog
                    .options(part, self.body_type().code, &SPECIES[0]);
                return (std::borrow::Cow::Owned(list), own);
            }
            return (std::borrow::Cow::Borrowed(&[][..]), true);
        }
        let key = self.cache_key();
        if let Some((cached_key, lists)) = &self.options_cache
            && *cached_key == key
        {
            let (ref list, own) = lists[part.position()];
            return (std::borrow::Cow::Borrowed(list.as_slice()), own);
        }
        let (list, own) = self
            .catalog
            .options(part, self.body_type().code, self.species_now());
        (std::borrow::Cow::Owned(list), own)
    }

    /// The options a part offers the current body and species.
    pub fn options(&self, part: Part) -> (Vec<usize>, bool) {
        let (list, own) = self.options_cached(part);
        (list.into_owned(), own)
    }

    fn chosen_from<'a>(&'a self, part: Part, options: &[usize]) -> Option<&'a Asset> {
        let pick = self.picks[part.position()];
        let at = if part.optional() {
            pick.checked_sub(1)?
        } else {
            pick
        };
        let index = *options.get(at)?;
        self.catalog.assets(part).get(index)
    }

    /// The asset a part has chosen, if any.
    pub fn chosen(&self, part: Part) -> Option<&Asset> {
        let (options, _) = self.options_cached(part);
        self.chosen_from(part, &options)
    }

    /// Keeps every pick inside its options after the body type or species
    /// changed the lists.
    fn clamp(&mut self) {
        self.refresh_options_cache();
        for part in PARTS {
            let count = self.options_cached(part).0.len() + usize::from(part.optional());
            let pick = &mut self.picks[part.position()];
            if count == 0 {
                *pick = 0;
            } else if *pick >= count {
                *pick = count - 1;
            }
        }
        let variants = self.chosen(Part::Head).map_or(0, |a| a.materials.len());
        if self.variant >= variants.max(1) {
            self.variant = 0;
        }
        if self.outfit >= self.outfits.len().max(1) {
            self.outfit = 0;
        }
    }

    fn step_part(&mut self, part: Part, by: isize) {
        self.refresh_options_cache();
        let count = self.options_cached(part).0.len() + usize::from(part.optional());
        if count == 0 {
            self.note = format!(
                "The install has no {} for a {} {}.",
                part.label().to_lowercase(),
                self.species_now().label,
                self.body_type().label.to_lowercase()
            );
            return;
        }
        let pick = &mut self.picks[part.position()];
        *pick = (*pick as isize + by).rem_euclid(count as isize) as usize;
        if part == Part::Head {
            self.variant = 0;
            if self.species_now().label == "Alien" {
                self.clamp();
            }
        }
    }

    /// One move. Up and down move the cursor; left and right change the
    /// row's value; Select runs the action rows; Back cancels.
    pub fn nav(&mut self, m: Move) -> Outcome {
        let by: isize = match m {
            Move::Left => -1,
            Move::Right => 1,
            _ => 0,
        };
        if let Some(target) = self.pending_species {
            match m {
                Move::Select => {
                    self.note.clear();
                    self.apply_species(target);
                    return Outcome::Changed;
                }
                Move::Back | Move::Up | Move::Down => {
                    self.pending_species = None;
                    self.note.clear();
                    return Outcome::Stay;
                }
                Move::Left | Move::Right => {
                    let next = (target as isize + by).rem_euclid(SPECIES.len() as isize) as usize;
                    if next == self.species {
                        self.pending_species = None;
                        self.note.clear();
                    } else {
                        self.pending_species = Some(next);
                        self.note = Self::species_prompt(next);
                    }
                    return Outcome::Stay;
                }
            }
        }
        let row = ROWS[self.cursor];
        match m {
            Move::Up => {
                self.cursor = (self.cursor + ROWS.len() - 1) % ROWS.len();
                return Outcome::Stay;
            }
            Move::Down => {
                self.cursor = (self.cursor + 1) % ROWS.len();
                return Outcome::Stay;
            }
            Move::Back => return Outcome::Cancel,
            Move::Select => {
                return match row {
                    Row::Randomise => {
                        self.randomise();
                        Outcome::Changed
                    }
                    Row::Save => Outcome::Save,
                    Row::Cancel => Outcome::Cancel,
                    Row::View => self.nav(Move::Right),
                    _ => Outcome::Stay,
                };
            }
            Move::Left | Move::Right => {}
        }
        self.note.clear();
        match row {
            Row::Body => {
                self.body =
                    (self.body as isize + by).rem_euclid(BODY_TYPES.len() as isize) as usize;
            }
            Row::Species => {
                let next = (self.species as isize + by).rem_euclid(SPECIES.len() as isize) as usize;
                if next == self.species {
                    return Outcome::Stay;
                }
                if self.has_face_changes() {
                    self.pending_species = Some(next);
                    self.note = Self::species_prompt(next);
                    return Outcome::Stay;
                }
                self.apply_species(next);
                return Outcome::Changed;
            }
            Row::Part(part) => self.step_part(part, by),
            Row::HeadVariant => {
                let count = self.chosen(Part::Head).map_or(0, |a| a.materials.len());
                if count < 2 {
                    self.note = "This head has only one variant.".into();
                    return Outcome::Stay;
                }
                self.variant = (self.variant as isize + by).rem_euclid(count as isize) as usize;
            }
            Row::Outfit => {
                if self.outfits.is_empty() {
                    self.note = "No outfits could be read from the install.".into();
                    return Outcome::Stay;
                }
                self.outfit =
                    (self.outfit as isize + by).rem_euclid(self.outfits.len() as isize) as usize;
            }
            Row::View => {
                self.view = match self.view {
                    View::Face => View::Body,
                    View::Body => View::Face,
                };
                return Outcome::Reframed;
            }
            Row::Randomise | Row::Save | Row::Cancel => return Outcome::Stay,
        }
        self.clamp();
        if matches!(row, Row::Body | Row::Species) && self.options_cached(Part::Head).0.is_empty() {
            self.note = format!(
                "The install has no player heads for a {} {}.",
                self.species_now().label,
                self.body_type().label.to_lowercase()
            );
        }
        Outcome::Changed
    }

    /// Sets the body type (a place in [`BODY_TYPES`]), keeping every pick
    /// inside the new body's options, as a step of the body row does.
    pub fn set_body(&mut self, body: usize) {
        self.body = body % BODY_TYPES.len();
        self.clamp();
    }

    /// Sets the species (a place in [`SPECIES`]) at once, starting from its
    /// default face: for a screen that asks before it calls this.
    pub fn set_species(&mut self, species: usize) {
        let species = species % SPECIES.len();
        if species != self.species {
            self.apply_species(species);
        }
    }

    /// How many choices a part has for the current body and species,
    /// counting "none" for a part the character may go without.
    pub fn part_count(&self, part: Part) -> usize {
        self.options_cached(part).0.len() + usize::from(part.optional())
    }

    /// The part's choice, as a place among [`Creator::part_count`]'s.
    pub fn pick(&self, part: Part) -> usize {
        self.picks[part.position()]
    }

    /// Chooses a part's option by its place among [`Creator::part_count`]'s;
    /// a place past the end takes the last.
    pub fn set_pick(&mut self, part: Part, pick: usize) {
        self.refresh_options_cache();
        let count = self.part_count(part);
        if count == 0 {
            return;
        }
        self.picks[part.position()] = pick.min(count - 1);
        if part == Part::Head {
            self.variant = 0;
            if self.species_now().label == "Alien" {
                self.clamp();
            }
        }
    }

    /// A random face for the current body type and species: every part,
    /// the head's variant and the outfit stay within their options.
    pub fn randomise(&mut self) {
        self.refresh_options_cache();
        for part in PARTS {
            // Implants are a deliberate choice, so a random face has none.
            if part == Part::Cybernetics {
                self.picks[part.position()] = 0;
                continue;
            }
            let count = self.options_cached(part).0.len() + usize::from(part.optional());
            if count > 0 {
                self.picks[part.position()] = (self.next_random() % count as u64) as usize;
            }
        }
        // A head is never left out.
        let variants = self.chosen(Part::Head).map_or(0, |a| a.materials.len());
        self.variant = if variants > 0 {
            (self.next_random() % variants as u64) as usize
        } else {
            0
        };
        self.note = "A random face for this body type and species.".into();
    }

    /// Seeds the random face, so a run can start somewhere other than the
    /// same face every time.
    pub fn reseed(&mut self, seed: u64) {
        self.seed = seed | 1;
    }

    fn next_random(&mut self) -> u64 {
        // xorshift64*: plenty for picking a face.
        let mut x = self.seed;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// The saved look the draft describes: the body type, every chosen
    /// part and the outfit's gear.
    pub fn record(&self) -> Record {
        let body = self.body_type().code;
        let mut slots = vec![];
        for part in PARTS {
            let Some(asset) = self.chosen(part) else {
                continue;
            };
            let material = if part == Part::Head {
                asset
                    .materials
                    .get(self.variant)
                    .or(asset.materials.first())
                    .copied()
            } else {
                None
            };
            slots.push(Slot {
                slot: part.slot().to_string(),
                model: asset.id,
                material,
                attachments: asset.attachments.clone(),
                hues: vec![],
            });
        }
        if let Some(outfit) = self.outfits.get(self.outfit) {
            slots.extend(outfit.slots_for(body).iter().cloned());
        }
        Record {
            key: Some("player".into()),
            body: Some(body.to_string()),
            slots,
            removals: vec![],
        }
    }

    /// Takes a saved look's choices back into the draft, so the creator
    /// opens on the character the player already made. Parts the look does
    /// not name, or that the current lists do not offer, keep their picks.
    pub fn load(&mut self, record: &Record) {
        if let Some(body) = &record.body
            && let Some(at) = BODY_TYPES.iter().position(|b| b.code == body)
        {
            self.body = at;
        }
        // The species is the one whose player heads include the saved head.
        if let Some(head) = record.slots.iter().find(|s| s.slot == "head") {
            let body = self.body_type().code;
            let assets = self.catalog.assets(Part::Head);
            if let Some(asset) = assets.iter().find(|a| a.id == head.model)
                && let Some(at) = SPECIES
                    .iter()
                    .position(|s| is_player_head(&asset.name, s, body))
            {
                self.species = at;
            }
        }
        self.refresh_options_cache();
        for part in PARTS {
            let Some(slot) = record.slots.iter().find(|s| s.slot == part.slot()) else {
                if part.optional() {
                    self.picks[part.position()] = 0;
                }
                continue;
            };
            let found = {
                let (options, _) = self.options_cached(part);
                let assets = self.catalog.assets(part);
                options
                    .iter()
                    .position(|i| assets[*i].id == slot.model)
                    .map(|at| {
                        let variant = if part == Part::Head
                            && let Some(material) = slot.material
                        {
                            Some(
                                assets[options[at]]
                                    .materials
                                    .iter()
                                    .position(|m| *m == material)
                                    .unwrap_or(0),
                            )
                        } else {
                            None
                        };
                        (at, variant)
                    })
            };
            if let Some((at, variant)) = found {
                self.picks[part.position()] = at + usize::from(part.optional());
                if let Some(variant) = variant {
                    self.variant = variant;
                }
            }
        }
        // The outfit whose gear the look wears, when it is one of the list.
        let gear: Vec<&Slot> = record
            .slots
            .iter()
            .filter(|s| GEAR_SLOTS.contains(&s.slot.as_str()))
            .collect();
        let body = self.body_type().code;
        if let Some(at) = self.outfits.iter().position(|o| {
            let wanted = o.slots_for(body);
            wanted.len() == gear.len() && wanted.iter().zip(&gear).all(|(a, b)| a == *b)
        }) {
            self.outfit = at;
        }
        self.clamp();
        self.face_baseline = (self.picks, self.variant);
        self.pending_species = None;
    }

    /// The screen as text lines, the cursor's row marked with `>`.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![];
        for (i, row) in ROWS.iter().enumerate() {
            let mark = if i == self.cursor { ">" } else { " " };
            let text = match row {
                Row::Body => format!("{:<14}< {} >", "Body type", self.body_type().label),
                Row::Species => format!("{:<14}< {} >", "Species", self.species_now().label),
                Row::Part(part) => {
                    let (options, own) = self.options_cached(*part);
                    let pick = self.picks[part.position()];
                    let shown = match self.chosen_from(*part, &options) {
                        Some(asset) => {
                            let at = pick + usize::from(!part.optional());
                            format!(
                                "{} of {}  {}",
                                at,
                                options.len(),
                                short_name(&asset.name, *part)
                            )
                        }
                        None if options.is_empty() => "(none in the install)".into(),
                        None => format!("none  ({} to choose from)", options.len()),
                    };
                    let any = if own { "" } else { "  (any species)" };
                    format!("{:<14}< {shown} >{any}", part.label_for(self.species_now()))
                }
                Row::HeadVariant => {
                    let count = self.chosen(Part::Head).map_or(0, |a| a.materials.len());
                    if count > 1 {
                        format!("{:<14}< {} of {count} >", "Head variant", self.variant + 1)
                    } else {
                        format!("{:<14}  only one", "Head variant")
                    }
                }
                Row::Outfit => format!(
                    "{:<14}< {} >",
                    "Outfit",
                    self.outfits
                        .get(self.outfit)
                        .map_or("(none)", |o| o.label.as_str())
                ),
                Row::View => format!(
                    "{:<14}< {} >",
                    "Camera",
                    match self.view {
                        View::Face => "Face",
                        View::Body => "Whole body",
                    }
                ),
                Row::Randomise => "Random face".into(),
                Row::Save => "Save and play this character".into(),
                Row::Cancel => "Cancel".into(),
            };
            out.push(format!("{mark} {text}"));
        }
        out
    }
}

/// An asset's name without the words every option in the list shares: the
/// slot (`head_`), the species and the body type, so `head_chiss_bfn_non_a03`
/// reads `non a03`.
pub fn short_name(name: &str, part: Part) -> String {
    let trimmed = name
        .strip_prefix(part.slot())
        .and_then(|rest| rest.strip_prefix('_'))
        .or_else(|| name.strip_prefix("comp_"))
        .unwrap_or(name);
    let words: Vec<&str> = trimmed
        .split('_')
        .filter(|w| !BODY_TYPES.iter().any(|b| b.code == *w) && *w != "[bt]")
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADS: &str = r#"<Assets>
  <Asset><ID>10</ID><ArtName>head_chiss_bfn_non_a01</ArtName>
    <Materials><Material id="101" name="v1" filename="a.mat" /><Material id="102" name="v2" filename="b.mat" /></Materials>
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes>
    <Filters><Filter name="Race" value="chiss" /></Filters></Asset>
  <Asset><ID>11</ID><ArtName>head_chiss_bfn_non_african_a02</ArtName>
    <Materials><Material id="111" name="v1" filename="a.mat" /></Materials>
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes>
    <Filters><Filter name="Race" value="chiss_african" /></Filters></Asset>
  <Asset><ID>12</ID><ArtName>head_bfn_lana_a01</ArtName>
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes></Asset>
  <Asset><ID>13</ID><ArtName>head_human_bfn_caucasian_a01</ArtName>
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes></Asset>
  <Asset><ID>14</ID><ArtName>head_human_bfn_caucasian_npc01</ArtName>
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes></Asset>
  <Asset><ID>15</ID><ArtName>head_human_bmn_caucasian_a01</ArtName>
    <Bodytypes><Bodytype>bmn</Bodytype></Bodytypes></Asset>
</Assets>"#;

    const HAIR: &str = r#"<Assets>
  <Asset><ID>20</ID><ArtName>hair_chiss_[bt]_non_a01</ArtName>
    <Bodytypes><Bodytype>bfn</Bodytype><Bodytype>bmn</Bodytype></Bodytypes>
    <Tags><Tag name="Race" value="chiss" /></Tags></Asset>
  <Asset><ID>21</ID><ArtName>hair_human_mtx_a01_m</ArtName>
    <Bodytypes><Bodytype>bmn</Bodytype></Bodytypes>
    <Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
</Assets>"#;

    const COLOURS: &str = r#"<Assets>
  <Asset><ID>31</ID><ArtName>skincolor_b</ArtName><Bodytypes /><Identities><Identity name="Race" value="chiss" /></Identities>
    <CustomData><Data RepresentativeColor="0.1,0.2,0.3" ColorSortOrder="002" /></CustomData></Asset>
  <Asset><ID>30</ID><ArtName>skincolor_a</ArtName><Bodytypes /><Identities><Identity name="Race" value="chiss" /></Identities>
    <CustomData><Data RepresentativeColor="0.1,0.2,0.3" ColorSortOrder="001" /></CustomData></Asset>
</Assets>"#;

    fn catalog() -> Catalog {
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::Head.position()] = read_assets(HEADS).unwrap();
        parts[Part::Hair.position()] = read_assets(HAIR).unwrap();
        parts[Part::SkinColour.position()] = read_assets(COLOURS).unwrap();
        Catalog { parts }
    }

    fn chiss() -> &'static Species {
        SPECIES.iter().find(|s| s.label == "Chiss").unwrap()
    }

    #[test]
    fn an_asset_keeps_its_body_types_races_materials_and_order() {
        let heads = read_assets(HEADS).unwrap();
        assert_eq!(heads[0].id, 10);
        assert_eq!(heads[0].body_types, ["bfn"]);
        assert_eq!(heads[0].races, ["chiss"]);
        assert_eq!(heads[0].materials, [101, 102]);
        let colours = read_assets(COLOURS).unwrap();
        assert_eq!(colours[0].order, Some(2));
    }

    #[test]
    fn only_player_heads_of_the_species_and_body_are_offered() {
        let catalog = catalog();
        let (heads, own) = catalog.options(Part::Head, "bfn", chiss());
        let ids: Vec<u32> = heads.iter().map(|i| catalog.parts[0][*i].id).collect();
        assert_eq!(ids, [10, 11]);
        assert!(own);
        let human = &SPECIES[0];
        let (heads, _) = catalog.options(Part::Head, "bfn", human);
        let ids: Vec<u32> = heads.iter().map(|i| catalog.parts[0][*i].id).collect();
        assert_eq!(ids, [13], "the npc head is left out");
        assert!(is_player_head(
            "head_nautolan_bfa_pc_a01",
            &SPECIES[10],
            "bfa"
        ));
    }

    #[test]
    fn a_species_tag_with_a_suffix_still_matches() {
        let asset = Asset {
            races: vec!["chiss_african".into()],
            ..Asset::default()
        };
        assert!(asset.names_species(chiss()));
        let asset = Asset {
            races: vec!["chissy".into()],
            ..Asset::default()
        };
        assert!(!asset.names_species(chiss()));
    }

    #[test]
    fn main_races_only_offer_their_own_options_and_alien_keeps_fallback() {
        let catalog = catalog();
        let cathar = SPECIES.iter().find(|s| s.label == "Cathar").unwrap();
        let (hair, own) = catalog.options(Part::Hair, "bmn", cathar);
        assert!(hair.is_empty());
        assert!(own);
        let alien = SPECIES.iter().find(|s| s.label == "Alien").unwrap();
        let (hair, own) = catalog.options(Part::Hair, "bmn", alien);
        assert!(hair.is_empty());
        assert!(own);
        let (skin, own) = catalog.options(Part::SkinColour, "bmn", alien);
        assert_eq!(skin.len(), 2);
        assert!(!own);
        let (hair, own) = catalog.options(Part::Hair, "bmn", chiss());
        assert_eq!(hair.len(), 1);
        assert!(own);
    }

    #[test]
    fn assets_named_for_the_species_win_over_merely_tagged_ones() {
        let xml = r#"<Assets>
  <Asset><ID>40</ID><ArtName>skincolor_alien_non_h01_p</ArtName><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>41</ID><ArtName>skincolor_human_non_h01_p</ArtName><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>42</ID><ArtName>skincolor_human_non_h02_p</ArtName><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>43</ID><ArtName>skincolor_human_non_h03_p</ArtName><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>44</ID><ArtName>skincolor_human_non_h04_p</ArtName><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
</Assets>"#;
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::SkinColour.position()] = read_assets(xml).unwrap();
        let catalog = Catalog { parts };
        let (colours, own) = catalog.options(Part::SkinColour, "bfn", &SPECIES[0]);
        assert_eq!(colours.len(), 4);
        assert_eq!(
            catalog.parts[Part::SkinColour.position()][colours[0]].id,
            41
        );
        assert!(own);
        // One named asset is not enough to drop the tagged ones.
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::SkinColour.position()] = read_assets(xml).unwrap()[..2].to_vec();
        let catalog = Catalog { parts };
        let (colours, _) = catalog.options(Part::SkinColour, "bfn", &SPECIES[0]);
        assert_eq!(colours.len(), 2);
    }

    #[test]
    fn story_child_and_infected_parts_are_offered_and_npc_and_test_parts_are_not() {
        // Lana's complexion is offered, as a player's choice like any other.
        let xml = r#"<Assets>
  <Asset><ID>50</ID><ArtName>comp_human_lana_a02v01_u</ArtName><Bodytypes><Bodytype>bfn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>51</ID><ArtName>comp_human_non_c01_f</ArtName><Bodytypes><Bodytype>bfn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>52</ID><ArtName>facepaint_human_caucasian_npc02_f</ArtName><Bodytypes><Bodytype>bfn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>53</ID><ArtName>comp_human_non_c02_f</ArtName><Bodytypes><Bodytype>bfn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
</Assets>"#;
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::Complexion.position()] = read_assets(xml).unwrap();
        let catalog = Catalog { parts };
        let (offered, _) = catalog.options(Part::Complexion, "bfn", &SPECIES[0]);
        let ids: Vec<u32> = offered
            .iter()
            .map(|i| catalog.parts[Part::Complexion.position()][*i].id)
            .collect();
        assert_eq!(ids, [51, 53, 50], "Lana's comes after the ordinary ones");

        for name in [
            "facepaint_human_caucasian_npc02_f",
            "hair_cathar_bmn_npc_a01_hair",
            "test-donotusehair_pctogruta_non_a01_v02",
        ] {
            assert!(is_hidden_asset(name), "{name}");
        }
        for name in [
            "scar_human_non_theron01_u",
            "hair_bfn_malora_a01",
            "hair_human_bma_child_a01",
            "tattoo_twilek_cc_infected01_f",
            "comp_human_non_a01c01_u",
            "makeup_human_non_c01_f",
            "comp_cathar_cc_c01_m",
        ] {
            assert!(!is_hidden_asset(name), "{name}");
        }

        // Heads follow the same rule.
        let human = &SPECIES[0];
        for head in [
            "head_human_bfn_lana_a02",
            "head_human_bfn_revanevil_a01",
            "head_human_bfa_child_a01",
            "head_human_bfn_infected_npc01",
            "head_human_bfn_infected_npc01_rakghoul",
        ] {
            let body = &head[11..14];
            assert!(is_player_head(head, human, body), "{head}");
        }
        assert!(!is_player_head(
            "head_human_bfn_caucasian_npc01",
            human,
            "bfn"
        ));
    }

    #[test]
    fn implants_have_their_own_row_for_every_species() {
        let heads = r#"<Assets>
  <Asset><ID>13</ID><ArtName>head_chiss_bmn_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Materials><Material id="70" /></Materials></Asset>
</Assets>"#;
        let facehair = r#"<Assets>
  <Asset><ID>60</ID><ArtName>facehair_chiss_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="chiss" /></Tags>
    <Attachments><Attachment id="160" name="chops" filename="/art/dynamic/facehair/model/a01_chops.gr2" /><Attachment id="161" name="goatee" filename="/art/dynamic/facehair/model/a01_goatee.gr2" /></Attachments></Asset>
  <Asset><ID>61</ID><ArtName>facehair_human_caucasian_sm_cyber01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="chiss" /></Tags>
    <Attachments><Attachment id="162" name="top" filename="/art/dynamic/facehair/model/cyber01_top.gr2" /></Attachments></Asset>
</Assets>"#;
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::Head.position()] = read_assets(heads).unwrap();
        parts[Part::FacialHair.position()] = read_assets(facehair).unwrap();
        parts[Part::Cybernetics.position()] = read_assets(facehair).unwrap();
        let mut c = Creator::new(Catalog { parts }, vec![]);
        c.species = SPECIES.iter().position(|s| s.label == "Chiss").unwrap();
        c.body = BODY_TYPES.iter().position(|b| b.code == "bmn").unwrap();
        c.clamp();
        let ids = |c: &Creator, part: Part| -> Vec<u32> {
            let (offered, _) = c.options(part);
            offered
                .iter()
                .map(|i| c.catalog.parts[part.position()][*i].id)
                .collect()
        };
        assert_eq!(ids(&c, Part::FacialHair), [60]);
        assert_eq!(ids(&c, Part::Cybernetics), [61]);

        // A beard and an implant are worn together, each in its own slot,
        // with every attachment it is built from.
        c.picks[Part::FacialHair.position()] = 1;
        c.picks[Part::Cybernetics.position()] = 1;
        let record = c.record();
        let slot = |name: &str| record.slots.iter().find(|s| s.slot == name).unwrap();
        assert_eq!(slot("facehair").model, 60);
        assert_eq!(slot("facehair").attachments, [160, 161]);
        assert_eq!(slot("cybernetics").model, 61);
        assert_eq!(slot("cybernetics").attachments, [162]);
        c.picks[Part::Cybernetics.position()] = 0;
        c.load(&record);
        assert_eq!(c.chosen(Part::Cybernetics).map(|a| a.id), Some(61));

        // A random face never adds implants.
        for seed in 1..20 {
            c.reseed(seed);
            c.randomise();
            assert!(c.chosen(Part::Cybernetics).is_none());
        }
    }

    #[test]
    fn colours_follow_the_games_colour_order() {
        let catalog = catalog();
        let (colours, _) = catalog.options(Part::SkinColour, "bfn", chiss());
        let ids: Vec<u32> = colours
            .iter()
            .map(|i| catalog.parts[Part::SkinColour.position()][*i].id)
            .collect();
        assert_eq!(ids, [30, 31]);
    }

    fn creator() -> Creator {
        let outfits = vec![
            Outfit::undersuit(&[Undersuit {
                slot: "chest".into(),
                male: (500, None),
                female: (600, Some(7)),
            }])
            .unwrap(),
        ];
        let mut c = Creator::new(catalog(), outfits);
        c.species = SPECIES.iter().position(|s| s.label == "Chiss").unwrap();
        c.body = BODY_TYPES.iter().position(|b| b.code == "bfn").unwrap();
        c.reset_face();
        c
    }

    #[test]
    fn the_record_names_the_body_each_part_and_the_outfit() {
        let mut c = creator();
        c.variant = 1;
        let record = c.record();
        assert_eq!(record.body.as_deref(), Some("bfn"));
        let head = record.slots.iter().find(|s| s.slot == "head").unwrap();
        assert_eq!((head.model, head.material), (10, Some(102)));
        let chest = record.slots.iter().find(|s| s.slot == "chest").unwrap();
        assert_eq!((chest.model, chest.material), (600, Some(7)));
        let hair = record.slots.iter().find(|s| s.slot == "hair").unwrap();
        assert_eq!(hair.model, 20);
        assert!(record.slots.iter().all(|s| s.slot != "facepaint"));
        let parsed = fmt_swtor::appearance::parse(&record.write()).unwrap();
        assert_eq!(parsed, record);
    }

    #[test]
    fn stepping_a_part_wraps_and_an_optional_part_can_be_none() {
        let mut c = creator();
        c.cursor = ROWS
            .iter()
            .position(|r| *r == Row::Part(Part::Hair))
            .unwrap();
        assert!(c.chosen(Part::Hair).is_some());
        assert_eq!(c.nav(Move::Right), Outcome::Changed);
        assert!(c.chosen(Part::Hair).is_none(), "past the last is none");
        c.nav(Move::Right);
        assert_eq!(c.chosen(Part::Hair).unwrap().id, 20);
        c.nav(Move::Left);
        c.nav(Move::Left);
        assert_eq!(
            c.chosen(Part::Hair).unwrap().id,
            20,
            "left wraps the same way"
        );
    }

    #[test]
    fn changing_species_resets_to_default_and_prompts_when_face_changed() {
        let mut c = creator();
        c.cursor = ROWS.iter().position(|r| *r == Row::Species).unwrap();

        // Without face changes, swapping race switches immediately and resets to default.
        assert_eq!(c.nav(Move::Right), Outcome::Changed);
        assert_eq!(c.species_now().label, "Sith Pureblood");
        assert!(c.chosen(Part::Head).is_none());
        assert!(c.note.contains("no player heads"), "{}", c.note);

        // Swapping back to Chiss starts at Chiss's default face.
        assert_eq!(c.nav(Move::Left), Outcome::Changed);
        assert_eq!(c.species_now().label, "Chiss");
        assert_eq!(c.chosen(Part::Head).unwrap().id, 10);
        assert_eq!(c.chosen(Part::Hair).unwrap().id, 20);

        // After making face changes, swapping race warns before resetting.
        c.picks[Part::Head.position()] = 1;
        c.picks[Part::Hair.position()] = 0;
        c.variant = 1;
        assert!(c.has_face_changes());
        assert_eq!(c.nav(Move::Right), Outcome::Stay);
        assert_eq!(c.species_now().label, "Chiss");
        assert!(
            c.note.contains("reset your face customizations"),
            "{}",
            c.note
        );

        // Cancelling keeps the current race and customizations.
        assert_eq!(c.nav(Move::Back), Outcome::Stay);
        assert_eq!(c.species_now().label, "Chiss");
        assert_eq!(c.chosen(Part::Head).unwrap().id, 11);
        assert!(c.chosen(Part::Hair).is_none());
        assert_eq!(c.variant, 1);

        // Confirming switches race and clears all face customizations back to default.
        assert_eq!(c.nav(Move::Right), Outcome::Stay);
        assert_eq!(c.nav(Move::Select), Outcome::Changed);
        assert_eq!(c.species_now().label, "Sith Pureblood");
        assert!(!c.has_face_changes());
        assert_eq!(c.variant, 0);

        assert_eq!(c.nav(Move::Left), Outcome::Changed);
        assert_eq!(c.species_now().label, "Chiss");
        assert_eq!(c.chosen(Part::Head).unwrap().id, 10);
        assert_eq!(c.chosen(Part::Hair).unwrap().id, 20);
        assert_eq!(c.variant, 0);
    }

    #[test]
    fn a_saved_look_loads_back_into_the_draft() {
        let mut c = creator();
        c.picks[Part::Head.position()] = 1;
        c.picks[Part::Hair.position()] = 0;
        let record = c.record();
        let mut fresh = creator();
        fresh.species = 0;
        fresh.body = 0;
        fresh.load(&record);
        assert_eq!(fresh.body_type().code, "bfn");
        assert_eq!(fresh.species_now().label, "Chiss");
        assert_eq!(fresh.chosen(Part::Head).unwrap().id, 11);
        assert!(fresh.chosen(Part::Hair).is_none());
        assert_eq!(fresh.record(), record);
    }

    #[test]
    fn a_screen_can_set_the_body_and_each_pick_directly() {
        let mut c = creator();
        let heads = c.part_count(Part::Head);
        assert_eq!(heads, 2);
        c.set_pick(Part::Head, 1);
        assert_eq!(c.pick(Part::Head), 1);
        assert_eq!(c.chosen(Part::Head).unwrap().id, 11);
        // A place past the end takes the last; hair counts its "none".
        c.set_pick(Part::Head, 9);
        assert_eq!(c.pick(Part::Head), heads - 1);
        assert_eq!(c.part_count(Part::Hair), c.options(Part::Hair).0.len() + 1);
        c.set_pick(Part::Hair, 0);
        assert!(c.chosen(Part::Hair).is_none());
        c.set_body(c.body + BODY_TYPES.len());
        assert!(c.pick(Part::Head) < c.part_count(Part::Head).max(1));
    }

    #[test]
    fn randomising_stays_inside_the_options() {
        let mut c = creator();
        for seed in 1..40 {
            c.reseed(seed);
            c.randomise();
            assert!(c.chosen(Part::Head).is_some());
            let heads = c.chosen(Part::Head).unwrap().materials.len();
            assert!(c.variant < heads.max(1));
        }
    }

    #[test]
    fn the_screen_marks_the_cursor_and_names_each_choice() {
        let mut c = creator();
        let lines = c.lines();
        assert_eq!(lines.len(), ROWS.len());
        assert!(lines[0].starts_with("> Body type"), "{}", lines[0]);
        assert!(lines[2].contains("1 of 2  chiss non a01"), "{}", lines[2]);
        c.nav(Move::Down);
        assert!(c.lines()[1].starts_with("> Species"));
        assert_eq!(c.nav(Move::Up), Outcome::Stay);
        c.cursor = ROWS.iter().position(|r| *r == Row::Save).unwrap();
        assert_eq!(c.nav(Move::Select), Outcome::Save);
        assert_eq!(c.nav(Move::Back), Outcome::Cancel);
    }

    #[test]
    fn short_names_drop_the_slot_and_body_type() {
        assert_eq!(
            short_name("head_chiss_bfn_non_a03", Part::Head),
            "chiss non a03"
        );
        assert_eq!(
            short_name("hair_chiss_[bt]_non_a01", Part::Hair),
            "chiss non a01"
        );
        assert_eq!(
            short_name("comp_cathar_cc_c01_m", Part::Complexion),
            "cathar cc c01 m"
        );
    }

    #[test]
    fn the_undersuit_table_reads_by_its_column_names() {
        use fmt_swtor::gom::fields::Field;
        let row = |slot: &str, mm: i64, mf: i64| {
            Value::List(vec![
                Value::Str(slot.into()),
                Value::Int(mm),
                Value::Int(mf),
                Value::Int(0),
                Value::Int(3),
            ])
        };
        let columns = Value::Map(vec![
            (Value::Str("slot".into()), Value::Int(1)),
            (Value::Str("model_male".into()), Value::Int(2)),
            (Value::Str("model_female".into()), Value::Int(3)),
            (Value::Str("material_male".into()), Value::Int(4)),
            (Value::Str("material_female".into()), Value::Int(5)),
        ]);
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                Field {
                    id: 1,
                    kind: 7,
                    value: Value::List(vec![row("chest", 11, 12), row("appSlotBoot", 21, 22)]),
                },
                Field {
                    id: 2,
                    kind: 8,
                    value: columns,
                },
            ],
        };
        let rows = read_undersuit(&fields);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].slot, "chest");
        assert_eq!(rows[0].male, (11, None));
        assert_eq!(rows[0].female, (12, Some(3)));
        assert_eq!(rows[1].slot, "boot");
    }

    #[test]
    fn alien_species_accepts_non_playable_heads_and_rejects_playable_and_npc() {
        assert!(is_alien_head("head_duros_bmn_non_a01"));
        assert!(is_alien_head("head_rakata_bma_non_a01"));
        assert!(is_alien_head("head_rodian_bfa_non_a01"));
        assert!(!is_alien_head("head_human_bmn_caucasian_a01"));
        assert!(!is_alien_head("head_bfn_lana_a01"));
        assert!(!is_alien_head("head_duros_bmn_npc01"));
    }

    #[test]
    fn species_labels_and_untagged_name_matches_are_shown() {
        let togruta = SPECIES.iter().find(|s| s.label == "Togruta").unwrap();
        let zabrak = SPECIES.iter().find(|s| s.label == "Zabrak").unwrap();
        let twilek = SPECIES.iter().find(|s| s.label == "Twi'lek").unwrap();
        assert_eq!(Part::Hair.label_for(zabrak), "Horns");
        assert_eq!(Part::FacePaint.label_for(zabrak), "Tattoos");
        assert_eq!(Part::FacialHair.label_for(togruta), "Jewelry");
        assert_eq!(Part::FacePaint.label_for(togruta), "Lekku pattern");
        assert_eq!(Part::Hair.label_for(twilek), "Headband");

        let hair = r#"<Assets>
  <Asset><ID>99</ID><ArtName>hair_twilek_non_a09</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes></Asset>
</Assets>"#;
        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::Hair.position()] = read_assets(hair).unwrap();
        let catalog = Catalog { parts };
        let (opts, own) = catalog.options(Part::Hair, "bmn", twilek);
        assert!(own);
        assert_eq!(opts.len(), 1);
    }

    #[test]
    fn polish_round_bothan_hair_zabrak_comp_beards_near_human_and_pyke() {
        let heads = r#"<Assets>
  <Asset><ID>1</ID><ArtName>head_duros_bmn_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes></Asset>
  <Asset><ID>2</ID><ArtName>head_bothan_bmn_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes></Asset>
  <Asset><ID>3</ID><ArtName>face_smhelmet29_archetype_med_sm_mtx19</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes></Asset>
</Assets>"#;
        let hair = r#"<Assets>
  <Asset><ID>10</ID><ArtName>hair_human_bmn_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>11</ID><ArtName>hair_human_bmn_a02</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>12</ID><ArtName>hair_zabrak_bmn_horn_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="zabrak" /></Tags></Asset>
</Assets>"#;
        let hair_colour = r#"<Assets>
  <Asset><ID>20</ID><ArtName>haircolor_human_01</ArtName><Bodytypes /><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
  <Asset><ID>21</ID><ArtName>haircolor_human_02</ArtName><Bodytypes /><Tags><Tag name="Race" value="caucasian" /></Tags></Asset>
</Assets>"#;
        let comp = r#"<Assets>
  <Asset><ID>30</ID><ArtName>comp_zabrak_non_c01_m</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="zabrak" /></Tags></Asset>
  <Asset><ID>301</ID><ArtName>comp_zabrak_non_c02_m</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="zabrak" /></Tags></Asset>
  <Asset><ID>302</ID><ArtName>comp_zabrak_non_c03_m</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="zabrak" /></Tags></Asset>
  <Asset><ID>303</ID><ArtName>comp_zabrak_non_c04_m</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="zabrak" /></Tags></Asset>
  <Asset><ID>31</ID><ArtName>comp_human_non_c01_m</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="human" /><Tag name="Race" value="zabrak" /></Tags></Asset>
  <Asset><ID>32</ID><ArtName>comp_non_non_none_u</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
  <Asset><ID>33</ID><ArtName>comp_lana_cc_non_f</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
  <Asset><ID>34</ID><ArtName>comp_rattataki_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="rattataki" /></Tags></Asset>
  <Asset><ID>35</ID><ArtName>comp_sith_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="sith" /></Tags></Asset>
  <Asset><ID>36</ID><ArtName>comp_chagrian_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
  <Asset><ID>37</ID><ArtName>comp_devaronian_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
  <Asset><ID>38</ID><ArtName>comp_moncalamari_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
  <Asset><ID>39</ID><ArtName>comp_pctogruta_non_c01</ArtName><Bodytypes /><Tags><Tag name="Race" value="human" /></Tags></Asset>
</Assets>"#;
        let facehair = r#"<Assets>
  <Asset><ID>40</ID><ArtName>facehair_miralukan_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype><Bodytype>bfn</Bodytype></Bodytypes><Tags><Tag name="Race" value="miralukan" /></Tags></Asset>
  <Asset><ID>41</ID><ArtName>facehair_human_non_a01</ArtName><Bodytypes><Bodytype>bmn</Bodytype></Bodytypes><Tags><Tag name="Race" value="human" /></Tags></Asset>
</Assets>"#;

        let mut parts = vec![vec![]; PARTS.len()];
        parts[Part::Head.position()] = read_assets(heads).unwrap();
        parts[Part::Hair.position()] = read_assets(hair).unwrap();
        parts[Part::HairColour.position()] = read_assets(hair_colour).unwrap();
        parts[Part::Complexion.position()] = read_assets(comp).unwrap();
        parts[Part::FacialHair.position()] = read_assets(facehair).unwrap();
        parts[Part::Beard.position()] = read_assets(facehair).unwrap();
        let catalog = Catalog { parts };

        // 1. Bothan head in Alien exposes Hair + HairColour; non-Bothan hides them.
        assert!(is_alien_head("face_smhelmet29_archetype_med_sm_mtx19"));
        let alien_idx = SPECIES.iter().position(|s| s.label == "Alien").unwrap();
        let mut creator = Creator::new(catalog.clone(), vec![]);
        creator.set_body(5); // bmn
        creator.set_species(alien_idx);
        // Pick 0 is head_bothan_bmn_non_a01 or head_duros_bmn_non_a01 (sorted by name: face_smhelmet29, head_bothan, head_duros).
        let bothan_pick = creator
            .options(Part::Head)
            .0
            .iter()
            .position(|&i| catalog.parts[Part::Head.position()][i].id == 2)
            .unwrap();
        let duros_pick = creator
            .options(Part::Head)
            .0
            .iter()
            .position(|&i| catalog.parts[Part::Head.position()][i].id == 1)
            .unwrap();
        creator.set_pick(Part::Head, duros_pick);
        assert_eq!(creator.part_count(Part::Hair), 1);
        assert_eq!(creator.part_count(Part::HairColour), 0);
        creator.set_pick(Part::Head, bothan_pick);
        assert_eq!(creator.part_count(Part::Hair), 3);
        assert_eq!(creator.part_count(Part::HairColour), 2);
        creator.set_pick(Part::Hair, 2);
        creator.set_pick(Part::Head, duros_pick);
        assert_eq!(creator.pick(Part::Hair), 0);

        // 2. Zabrak gets human complexions appended & deduplicated after Zabrak's own.
        let zabrak = SPECIES.iter().find(|s| s.label == "Zabrak").unwrap();
        let (z_comp, _) = catalog.options(Part::Complexion, "bmn", zabrak);
        let z_ids: Vec<u32> = z_comp
            .iter()
            .map(|&i| catalog.parts[Part::Complexion.position()][i].id)
            .collect();
        assert_eq!(&z_ids[..4], &[30, 301, 302, 303]);
        assert!(z_ids[4..].contains(&31));
        assert_eq!(z_ids.iter().filter(|&&id| id == 31).count(), 1);

        // 3. Zabrak and Mirialan get human beards in FacialHair on male body types only;
        //    Miraluka keeps only masks in FacialHair and gets human beards on the separate Beard slider.
        for label in ["Zabrak", "Mirialan"] {
            let sp = SPECIES.iter().find(|s| s.label == label).unwrap();
            let (male_fh, _) = catalog.options(Part::FacialHair, "bmn", sp);
            assert!(
                male_fh
                    .iter()
                    .any(|&i| catalog.parts[Part::FacialHair.position()][i].id == 41),
                "{label} male should offer human beard"
            );
            let (female_fh, _) = catalog.options(Part::FacialHair, "bfn", sp);
            assert!(
                !female_fh
                    .iter()
                    .any(|&i| catalog.parts[Part::FacialHair.position()][i].id == 41),
                "{label} female should not offer male-only human beard"
            );
        }
        let miraluka = SPECIES.iter().find(|s| s.label == "Miraluka").unwrap();
        let (miraluka_masks, _) = catalog.options(Part::FacialHair, "bmn", miraluka);
        let mask_ids: Vec<u32> = miraluka_masks
            .iter()
            .map(|&i| catalog.parts[Part::FacialHair.position()][i].id)
            .collect();
        assert_eq!(
            mask_ids,
            [40],
            "Miraluka FacialHair should contain only masks"
        );
        let (miraluka_beards_m, _) = catalog.options(Part::Beard, "bmn", miraluka);
        let beard_ids_m: Vec<u32> = miraluka_beards_m
            .iter()
            .map(|&i| catalog.parts[Part::Beard.position()][i].id)
            .collect();
        assert_eq!(
            beard_ids_m,
            [41],
            "Miraluka male Beard should offer human beards"
        );
        let (miraluka_beards_f, _) = catalog.options(Part::Beard, "bfn", miraluka);
        assert!(
            miraluka_beards_f.is_empty(),
            "Miraluka female Beard should be empty"
        );

        // 4. Near-Human complexions filter out non-human-UV entries.
        let near_human = SPECIES.iter().find(|s| s.label == "Near-Human").unwrap();
        let (nh_comp, _) = catalog.options(Part::Complexion, "bmn", near_human);
        let nh_ids: Vec<u32> = nh_comp
            .iter()
            .map(|&i| catalog.parts[Part::Complexion.position()][i].id)
            .collect();
        assert_eq!(nh_ids, [31, 32, 34, 35, 30, 301, 302, 303, 33]);

        // 5. Near-Human hair excludes Zabrak horns.
        let (nh_hair, _) = catalog.options(Part::Hair, "bmn", near_human);
        let nh_hair_ids: Vec<u32> = nh_hair
            .iter()
            .map(|&i| catalog.parts[Part::Hair.position()][i].id)
            .collect();
        assert_eq!(nh_hair_ids, [10, 11]);
    }
}
