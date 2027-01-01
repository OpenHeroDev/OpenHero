//! New items from addons: a package's `items/*.txt` (`docs/MODS.md` §4.6).
//!
//! An item here is one the game does not have. It gets a record name of its
//! own, `itm.addon.<addon id>.<item name>`, and ids made from that name, so
//! the same addon gives the same item on every machine and in every save.
//! This crate holds no record schema: it reads the text, and
//! `swtor_world::new_items` turns an item into the record the game's readers
//! expect.
//!
//! ```text
//! item chest
//! name Robe of the Example
//! slot chest
//! quality artifact
//! armor adaptive
//! icon my_robe
//! model art/dynamic/chest/model/chest_myrobe_[bt].gr2
//! material art/shaders/materials/myrobe_cloth.mat
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::overlay::{Problem, txt_files};
use crate::overrides::Row;

/// What every new item's record name starts with.
pub const PREFIX: &str = "itm.addon.";

/// The top byte of a new item's record id. The game's own record ids start
/// with `0xe0`, and its field ids with `0x40`.
const ITEM_TAG: u64 = 0x8d << 56;
/// The top byte of the id of a new item's appearance record.
const LOOK_TAG: u64 = 0x8e << 56;
/// Set in the model and attachment numbers of new items. The game's own are
/// below four million.
const MODEL_TAG: u32 = 0x4000_0000;

/// Where a new item is worn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Head,
    Chest,
    Hands,
    Waist,
    Legs,
    Feet,
    Wrists,
}

impl Slot {
    const NAMES: [(&'static str, Self); 7] = [
        ("head", Self::Head),
        ("chest", Self::Chest),
        ("hands", Self::Hands),
        ("waist", Self::Waist),
        ("legs", Self::Legs),
        ("feet", Self::Feet),
        ("wrists", Self::Wrists),
    ];

    /// The appearance slot, whose name is also its folder in `art/dynamic`.
    pub fn art(self) -> &'static str {
        match self {
            Self::Head => "face",
            Self::Chest => "chest",
            Self::Hands => "hand",
            Self::Waist => "waist",
            Self::Legs => "leg",
            Self::Feet => "boot",
            Self::Wrists => "bracer",
        }
    }
}

/// An item's quality, which colours its name.
const QUALITIES: [(&str, i64); 7] = [
    ("cheap", 1),
    ("standard", 2),
    ("premium", 3),
    ("prototype", 4),
    ("artifact", 5),
    ("custom", 6),
    ("legendary", 7),
];

/// The weight of a piece of armour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Armor {
    Adaptive,
    Light,
    Medium,
    Heavy,
}

impl Armor {
    const NAMES: [(&'static str, Self); 4] = [
        ("adaptive", Self::Adaptive),
        ("light", Self::Light),
        ("medium", Self::Medium),
        ("heavy", Self::Heavy),
    ];
}

/// One new item. A field that is `None` keeps what the item it is made
/// `like` has, or a plain default.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewItem {
    /// The addon it comes from.
    pub addon: String,
    /// `itm.addon.<addon id>.<item name>`, lower case.
    pub record: String,
    /// The id of its item record.
    pub id: u64,
    /// The id of its appearance record.
    pub look: u64,
    /// Its model number in its slot's list of models.
    pub model_id: u32,
    /// The name players see.
    pub name: String,
    /// The game item whose record it starts from: a record name, or an id
    /// written `0x…`.
    pub like: Option<String>,
    pub slot: Option<Slot>,
    pub quality: Option<i64>,
    /// The level it needs, which is also the level its armour is worked out
    /// for.
    pub level: Option<i64>,
    pub rating: Option<i64>,
    pub value: Option<i64>,
    pub armor: Option<Armor>,
    /// A picture in `/resources/gfx/icons/`, without `.dds`.
    pub icon: Option<String>,
    /// The worn mesh, with `[bt]` where the body type goes.
    pub model: Option<String>,
    /// The material on all of the mesh, and on its attachments. A group with
    /// no material here or in `groups` is drawn plain: the names inside a
    /// worn mesh are not files.
    pub material: Option<String>,
    /// Materials for single groups of the mesh, by group number.
    pub groups: Vec<(u32, String)>,
    /// The mesh's group that shows the wearer's own skin.
    pub skin: Option<u32>,
    /// Further meshes worn with it, and their numbers in the slot's list.
    pub attachments: Vec<(u32, String)>,
    /// The mesh of a weapon made `like` one of the game's.
    pub weapon: Option<String>,
}

impl NewItem {
    /// Whether it has a worn look of its own.
    pub fn has_look(&self) -> bool {
        self.model.is_some() || !self.attachments.is_empty()
    }
}

/// Every new item of the addons that are on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewItems {
    /// In load order.
    items: Vec<Arc<NewItem>>,
    by_record: HashMap<String, usize>,
    /// Item ids and appearance ids.
    by_id: HashMap<u64, usize>,
}

impl NewItems {
    pub fn iter(&self) -> impl Iterator<Item = &Arc<NewItem>> {
        self.items.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// By record name, in any case.
    pub fn named(&self, record: &str) -> Option<&Arc<NewItem>> {
        let at = self.by_record.get(record).or_else(|| {
            record
                .bytes()
                .any(|b| b.is_ascii_uppercase())
                .then(|| self.by_record.get(&record.to_ascii_lowercase()))
                .flatten()
        })?;
        self.items.get(*at)
    }

    /// Whether `id` can be a new item's, without looking it up.
    pub(crate) fn owns(id: u64) -> bool {
        matches!(id & (0xff << 56), ITEM_TAG | LOOK_TAG)
    }

    /// By the id of its item record or of its appearance record.
    pub fn with_id(&self, id: u64) -> Option<&Arc<NewItem>> {
        self.items.get(*self.by_id.get(&id)?)
    }

    /// Adds `item`, unless a number of its own is already another item's.
    pub fn add(&mut self, item: NewItem) -> Result<(), String> {
        let clash = self.items.iter().find(|old| {
            old.record == item.record
                || old.id == item.id
                || old.look == item.look
                || old.model_id == item.model_id
        });
        if let Some(old) = clash {
            return Err(if old.record == item.record {
                format!("there is already an item named {}", item.record)
            } else {
                format!(
                    "{} gets the same number as {}; rename one of them",
                    item.record, old.record
                )
            });
        }
        let at = self.items.len();
        self.by_record.insert(item.record.clone(), at);
        self.by_id.insert(item.id, at);
        self.by_id.insert(item.look, at);
        self.items.push(Arc::new(item));
        Ok(())
    }

    /// The items that are in only one of two sets, or differ between them.
    pub(crate) fn changed(&self, other: &Self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (a, b) in [(self, other), (other, self)] {
            for item in &a.items {
                if b.named(&item.record) != Some(item) && !out.contains(&item.record) {
                    out.push(item.record.clone());
                }
            }
        }
        out
    }
}

/// One `items/*.txt` file, read.
#[derive(Debug, Default)]
pub struct Parsed {
    pub file: PathBuf,
    /// Each item, and the line it starts on.
    pub items: Vec<(usize, NewItem)>,
    pub problems: Vec<Problem>,
}

/// A package's `items/`, read, and the rows that fold into its number.
#[derive(Debug, Default)]
pub struct Scan {
    pub files: Vec<Parsed>,
    pub rows: Vec<Row>,
}

/// Reads every `.txt` file in a package's `items/`, by file name.
pub fn scan(dir: &Path, addon: &str) -> Scan {
    let mut out = Scan::default();
    for file in txt_files(dir) {
        let name = file.file_name().unwrap_or(file.as_os_str());
        let hash = crate::hash::file_hash(&format!("/items/{}", name.to_string_lossy()));
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                out.rows.push((
                    hash,
                    text.len() as u32,
                    crate::overrides::fnv32(text.as_bytes()),
                ));
                out.files.push(parse(&file, addon, &text));
            }
            Err(e) => {
                out.rows.push((hash, 0, crate::overrides::fnv32(&[])));
                out.files.push(Parsed {
                    file,
                    items: vec![],
                    problems: vec![Problem {
                        line: 0,
                        message: format!("cannot be read ({e})"),
                    }],
                });
            }
        }
    }
    out
}

/// Reads one file's items. A line that cannot be read is a problem and is
/// skipped. An item that cannot be worn or held at all is left out.
pub fn parse(file: &Path, addon: &str, text: &str) -> Parsed {
    let mut out = Parsed {
        file: file.to_path_buf(),
        ..Default::default()
    };
    let mut open: Option<(usize, NewItem)> = None;
    // The lines of an item whose name was refused are not the last item's.
    let mut skipping = false;
    for (at, raw) in text.lines().enumerate() {
        let line = at + 1;
        let raw = raw.trim_start_matches('\u{feff}').trim();
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        let (key, rest) = raw
            .split_once(char::is_whitespace)
            .map_or((raw, ""), |(k, v)| (k, v.trim()));
        // A name can hold any character, so only it keeps a `#`.
        let value = if key == "name" {
            rest
        } else {
            rest.split('#').next().unwrap_or("").trim()
        };
        let mut problem = |message: String| out.problems.push(Problem { line, message });
        if value.is_empty() {
            problem(format!("{key} needs a value"));
            skipping |= key == "item";
            continue;
        }
        if key == "item" {
            if let Some(done) = open.take() {
                finish(&mut out, done);
            }
            let fine = value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            skipping = !fine;
            if !fine {
                out.problems.push(Problem {
                    line,
                    message: format!(
                        "item name {value} can only use lower-case letters, digits and _"
                    ),
                });
                continue;
            }
            open = Some((line, NewItem::new(addon, value)));
            continue;
        }
        if skipping {
            continue;
        }
        let Some((_, item)) = &mut open else {
            problem(format!("{key} comes before any `item` line"));
            continue;
        };
        if let Err(message) = item.set(key, value) {
            problem(message);
        }
    }
    if let Some(done) = open.take() {
        finish(&mut out, done);
    }
    out
}

fn finish(out: &mut Parsed, (line, item): (usize, NewItem)) {
    let message = if item.like.is_none() && item.slot.is_none() {
        "needs a `slot` line, or a `like` line that names a game item"
    } else if item.like.is_none() && item.model.is_none() {
        "needs a `model` line, or a `like` line that names a game item"
    } else if item.has_look() && item.slot.is_none() {
        "has a mesh, so it needs a `slot` line that says where it is worn"
    } else if item.model.is_none()
        && (item.material.is_some() || !item.groups.is_empty() || item.skin.is_some())
    {
        "has a `material` or `skin` line, so it needs the `model` line they are for"
    } else if item.weapon.is_some() && item.like.is_none() {
        "is a weapon, so it needs a `like` line that names a game weapon"
    } else {
        out.items.push((line, item));
        return;
    };
    out.problems.push(Problem {
        line,
        message: format!("{} {message}; it is left out", item.record),
    });
}

/// A number for a name, which every machine makes the same.
fn model_number(name: &str) -> u32 {
    MODEL_TAG | (crate::hash::file_hash(name) as u32 & (MODEL_TAG - 1))
}

fn one_of<T: Copy>(value: &str, names: &[(&'static str, T)], what: &str) -> Result<T, String> {
    names
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, found)| *found)
        .ok_or_else(|| {
            let all: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
            format!("{value} is not {what}; use {}", all.join(", "))
        })
}

fn number(value: &str, most: i64) -> Result<i64, String> {
    value
        .parse::<i64>()
        .ok()
        .filter(|n| (0..=most).contains(n))
        .ok_or_else(|| format!("{value} is not a whole number from 0 to {most}"))
}

/// A game file's path as its indexes write it: from the resources folder,
/// with a slash in front.
fn art_path(value: &str, extension: &str) -> Result<String, String> {
    let path = value.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_start_matches('/');
    let path = path.strip_prefix("resources/").unwrap_or(path);
    if path.split('/').any(|part| part == ".." || part.is_empty()) {
        return Err(format!("{value} is not a path inside the game's files"));
    }
    if !path.ends_with(extension) {
        return Err(format!("{value} must be a {extension} file"));
    }
    Ok(format!("/{path}"))
}

impl NewItem {
    fn new(addon: &str, name: &str) -> Self {
        let record = format!("{PREFIX}{}.{name}", addon.to_ascii_lowercase());
        let low = |name: &str| crate::hash::file_hash(name) & 0x00ff_ffff_ffff_ffff;
        Self {
            addon: addon.to_string(),
            id: ITEM_TAG | low(&record),
            look: LOOK_TAG | low(&record),
            model_id: model_number(&record),
            name: name.replace('_', " "),
            record,
            ..Default::default()
        }
    }

    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "name" => self.name = value.replace('\t', " "),
            "like" => {
                let value = value.to_ascii_lowercase();
                let id = value
                    .strip_prefix("0x")
                    .is_some_and(|hex| u64::from_str_radix(hex, 16).is_ok());
                if value.starts_with(PREFIX) || !(id || value.starts_with("itm.")) {
                    return Err(format!("{value} is not one of the game's items"));
                }
                self.like = Some(value);
            }
            "slot" => self.slot = Some(one_of(value, &Slot::NAMES, "a slot")?),
            "quality" => self.quality = Some(one_of(value, &QUALITIES, "a quality")?),
            "armor" => self.armor = Some(one_of(value, &Armor::NAMES, "an armor weight")?),
            "level" => self.level = Some(number(value, 80)?),
            "rating" => self.rating = Some(number(value, 10_000)?),
            "value" => self.value = Some(number(value, 1_000_000_000)?),
            "icon" => {
                let icon = value.to_ascii_lowercase();
                let icon = icon.strip_suffix(".dds").unwrap_or(&icon);
                // Saves keep an outfit's icons as single words.
                if icon.contains(|c: char| c.is_whitespace() || c == '/' || c == '\\') {
                    return Err(format!(
                        "{value} must be a file name in gfx/icons, without spaces"
                    ));
                }
                self.icon = Some(icon.to_string());
            }
            "model" => self.model = Some(art_path(value, ".gr2")?),
            "weapon" => self.weapon = Some(art_path(value, ".gr2")?),
            "material" => match value.split_once(char::is_whitespace) {
                None => self.material = Some(art_path(value, ".mat")?),
                Some((group, file)) => {
                    let group = number(group, 255)? as u32;
                    let file = art_path(file.trim(), ".mat")?;
                    self.groups.retain(|(at, _)| *at != group);
                    self.groups.push((group, file));
                }
            },
            "skin" => self.skin = Some(number(value, 255)? as u32),
            "attach" => {
                let file = art_path(value, ".gr2")?;
                let id = model_number(&file);
                if self.attachments.iter().all(|(at, _)| *at != id) {
                    self.attachments.push((id, file));
                }
            }
            _ => return Err(format!("{key} is not a line an item can have")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEST: &str = "# The set.
item chest
name Robe #1 of the Example
slot chest        # worn here
quality artifact
armor adaptive
level 80
icon My_Robe_Chest.dds
model resources\\art\\dynamic\\chest\\model\\Chest_Robe_[bt].gr2
material 1 art/shaders/materials/robe_trim.mat
skin 2
attach /art/dynamic/chest/model/cape_robe_[bt].gr2
attach /art/dynamic/chest/model/cape_robe_[bt].gr2
";

    fn read(text: &str) -> Parsed {
        parse(Path::new("items/a.txt"), "Robe-Set", text)
    }

    #[test]
    fn an_item_is_read_whole() {
        let got = read(CHEST);
        assert!(got.problems.is_empty(), "{:?}", got.problems);
        let (line, item) = &got.items[0];
        assert_eq!(*line, 2);
        assert_eq!(item.record, "itm.addon.robe-set.chest");
        assert_eq!(item.name, "Robe #1 of the Example");
        assert_eq!(item.slot, Some(Slot::Chest));
        assert_eq!((item.quality, item.level), (Some(5), Some(80)));
        assert_eq!(item.armor, Some(Armor::Adaptive));
        assert_eq!(item.icon.as_deref(), Some("my_robe_chest"));
        assert_eq!(
            item.model.as_deref(),
            Some("/art/dynamic/chest/model/chest_robe_[bt].gr2")
        );
        assert_eq!(item.groups.len(), 1);
        assert_eq!(item.skin, Some(2));
        assert_eq!(item.attachments.len(), 1);
    }

    #[test]
    fn numbers_come_from_the_name_and_stay_clear_of_the_games() {
        let one = NewItem::new("set", "chest");
        assert_eq!(one, NewItem::new("SET", "chest").with_addon("set"));
        let two = NewItem::new("set", "legs");
        assert_ne!(
            (one.id, one.look, one.model_id),
            (two.id, two.look, two.model_id)
        );
        assert_eq!(one.id >> 56, 0x8d);
        assert_eq!(one.look >> 56, 0x8e);
        assert!(one.model_id >= 0x4000_0000 && one.model_id < 0x8000_0000);
    }

    impl NewItem {
        fn with_addon(mut self, addon: &str) -> Self {
            self.addon = addon.into();
            self
        }
    }

    #[test]
    fn a_bad_line_is_named_and_the_rest_still_counts() {
        let got = read(
            "slot chest\nitem a\nslot belly\nslot legs\nmodel ../x.gr2\nmodel a/b.gr2\nglow 3\nquality\n",
        );
        let lines: Vec<usize> = got.problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [1, 3, 5, 7, 8]);
        assert_eq!(got.items.len(), 1);
        assert_eq!(got.items[0].1.slot, Some(Slot::Legs));
    }

    #[test]
    fn an_item_that_cannot_be_worn_is_left_out() {
        for text in [
            "item a\nname A",
            "item a\nslot chest",
            "item a\nlike itm.gen.x\nmodel a/b.gr2",
            "item a\nlike itm.addon.set.b",
            "item a\nslot chest\nmodel a/b.gr2\nweapon a/c.gr2",
            "item a\nslot chest\nattach a/b.gr2",
            "item a\nlike itm.gen.x\nmaterial a/b.mat",
        ] {
            let got = read(text);
            assert!(got.items.is_empty(), "{text}");
            assert!(!got.problems.is_empty(), "{text}");
        }
        // The lines under a refused name do not change the item before it.
        let got = read("item a\nlike itm.gen.x\nname A\nitem B C\nname B\n");
        assert_eq!(got.items.len(), 1);
        assert_eq!(got.items[0].1.name, "A");
        // An item can be a game item under another name.
        assert!(read("item a\nlike 0xe000000000000001").problems.is_empty());
    }

    #[test]
    fn a_set_finds_its_items_and_refuses_a_second_of_one_name() {
        let mut set = NewItems::default();
        let item = read(CHEST).items.remove(0).1;
        assert_eq!(set.add(item.clone()), Ok(()));
        assert!(set.add(item.clone()).is_err());
        assert_eq!(set.named("itm.addon.Robe-Set.chest").unwrap().id, item.id);
        assert_eq!(set.with_id(item.look).unwrap().record, item.record);
        assert!(set.named("itm.addon.robe-set.legs").is_none());
        // A change to an item, and an item added or taken away, is a change.
        assert_eq!(set.changed(&NewItems::default()), [item.record.clone()]);
        let mut other = NewItems::default();
        other
            .add(NewItem {
                quality: Some(3),
                ..item.clone()
            })
            .unwrap();
        assert_eq!(set.changed(&other), [item.record]);
        assert!(set.changed(&set.clone()).is_empty());
    }
}
